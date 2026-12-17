"""Offline Wheel validator. Never import a payload or invoke a package installer."""

import hashlib
import io
import re
import shutil
import stat
import sys
import sysconfig
import tempfile
import zipfile
from email.parser import BytesParser
from pathlib import Path

from packaging.requirements import Requirement
from packaging.specifiers import SpecifierSet
from packaging.tags import compatible_tags, cpython_tags, parse_tag, sys_tags
from packaging.utils import canonicalize_name, parse_wheel_filename
from packaging.version import Version

LOCK = re.compile(r"([a-zA-Z0-9][a-zA-Z0-9._-]*)==([\w.+!]+) --hash=sha256:([a-f0-9]{64})", re.ASCII)


def pins(data):
    if len(data) > 1024**2:
        raise ValueError("requirements.txt 超限")
    result = {}
    for number, line in enumerate(data.decode("utf-8-sig").splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        match = LOCK.fullmatch(line)
        if not match:
            raise ValueError(f"requirements.txt 第 {number} 行需精确版本和 SHA-256")
        name, version, digest = match.groups()
        key = canonicalize_name(name, validate=True)
        if key in result:
            raise ValueError(f"重复依赖 {key}")
        result[key] = Version(version), digest
    if not 1 <= len(result) <= 128:
        raise ValueError("依赖数量须为 1–128")
    return result


def member(info):
    name = info.orig_filename
    parts = name.removesuffix("/").split("/")
    if (
        len(name) > 240
        or name != info.filename
        or info.flag_bits & 1
        or info.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
        or stat.S_IFMT(info.external_attr >> 16) not in (0, stat.S_IFDIR if info.is_dir() else stat.S_IFREG)
        or any(
            not p
            or p.startswith(".")
            or p.endswith((" ", "."))
            or re.fullmatch(
                r"(?i:con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[1-9¹²³])", p.split(".")[0].rstrip()
            )
            or re.search(r'[\\/:*?"<>|\x00-\x1f]', p)
            for p in parts
        )
        or parts[0].lower().endswith(".data")
        or name.lower().endswith((".pth", ".pyc", ".exe", ".bat", ".cmd", ".ps1"))
    ):
        raise ValueError(f"不安全或不支持的 Wheel 条目 {name}")
    return parts


def validate(files, output=None, target=None, expected=None, overhead=0):
    locked = pins(files["requirements.txt"])
    version = target or sys.version_info[:3]
    minor = version[:2]
    platform = ["win_amd64"]
    tags = (
        set(sys_tags())
        if not target
        else (
            set(cpython_tags(minor, [f"cp{minor[0]}{minor[1]}"], platform))
            | set(compatible_tags(minor, platforms=platform))
        )
    )
    py = ".".join(map(str, version))
    env = {
        "python_version": f"{minor[0]}.{minor[1]}",
        "python_full_version": py,
        "implementation_version": py,
        "sys_platform": "win32",
        "os_name": "nt",
        "platform_system": "Windows",
        "platform_machine": "AMD64",
        "extra": "",
    }
    seen, modules, paths = set(), set(), set()
    prefixes = {}
    size, count = overhead + sum(map(len, files.values())), 0
    for path, data in files.items():
        if not path.startswith("wheels/"):
            continue
        filename = path[7:]
        key, ver, _, wheel_tags = parse_wheel_filename(filename)
        if key in seen or locked.get(key) != (ver, hashlib.sha256(data).hexdigest()):
            raise ValueError(f"{filename} 重复、未锁定或 SHA-256 不符，请重新打包")
        seen.add(key)
        if not tags.intersection(wheel_tags):
            raise ValueError(f"{filename} 与 Python {py} ABI 或架构不兼容，请更换 Wheel")
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            metadata = {}
            for info in archive.infolist():
                count += 1
                size += info.file_size
                if count > 10000 or size > 500 * 1024**2:
                    raise ValueError("Wheel 展开超限")
                parts = member(info)
                if info.is_dir():
                    continue
                name = info.filename
                for i in range(1, len(parts) + 1):
                    prefix = "/".join(parts[:i])
                    identity = (prefix, i == len(parts))
                    if prefixes.setdefault(prefix.casefold(), identity) != identity:
                        raise ValueError(f"Wheel 文件目录或大小写冲突 {name}")
                if name.casefold() in paths:
                    raise ValueError(f"Wheel 路径冲突 {name}")
                paths.add(name.casefold())
                if name.lower().endswith((".pyd", ".dll", ".so")) and all(
                    t.platform == "any" for t in wheel_tags
                ):
                    raise ValueError(f"本机库必须声明目标平台 {name}")
                if parts[0].endswith(".dist-info"):
                    stem = parts[0][:-10].rsplit("-", 1)
                    if len(stem) != 2 or canonicalize_name(stem[0]) != key or Version(stem[1]) != ver:
                        raise ValueError(f"{filename} 元数据目录不匹配")
                    if len(parts) == 2 and parts[1] in ("METADATA", "WHEEL"):
                        if info.file_size > 2**20 or parts[1] in metadata:
                            raise ValueError("Wheel 元数据超限或重复")
                        metadata[parts[1]] = BytesParser().parsebytes(archive.read(info), headersonly=True)
                else:
                    module = parts[0].split(".")[0]
                    if module.lower() in sys.stdlib_module_names | {
                        "xl_tools_runtime",
                        "sitecustomize",
                        "usercustomize",
                    }:
                        raise ValueError(f"禁止覆盖运行时模块 {module}")
                    modules.add(module)
                with archive.open(info) as source:
                    if output:
                        dest = output.joinpath(*parts)
                        dest.parent.mkdir(parents=True, exist_ok=True)
                        with dest.open("xb") as stream:
                            shutil.copyfileobj(source, stream)
                    elif expected is not None:
                        expected[name] = hashlib.file_digest(source, "sha256").hexdigest()
                    else:
                        while source.read(65536):
                            pass
            meta, wheel = metadata.get("METADATA"), metadata.get("WHEEL")
            if (
                meta is None
                or wheel is None
                or wheel.get("Wheel-Version") != "1.0"
                or {t for line in wheel.get_all("Tag", []) for t in parse_tag(line)} != wheel_tags
                or canonicalize_name(meta.get("Name", "")) != key
                or Version(meta.get("Version", "")) != ver
                or not SpecifierSet(meta.get("Requires-Python", "")).contains(py)
            ):
                raise ValueError(f"{filename} 元数据或 Python 版本不匹配")
            for raw in meta.get_all("Requires-Dist", []):
                req = Requirement(raw)
                if req.marker and not req.marker.evaluate(env):
                    continue
                dep = canonicalize_name(req.name)
                if (
                    req.url
                    or req.extras
                    or dep not in locked
                    or not req.specifier.contains(locked[dep][0], prereleases=True)
                ):
                    raise ValueError(f"{key} 间接依赖缺失、冲突或不支持 {req}，请补全离线包")
    if missing := locked.keys() - seen:
        raise ValueError(f"缺少 Wheel {min(missing)}，请补全离线包")
    return modules


def prepare(root, cache):
    files = {"requirements.txt": (root / "requirements.txt").read_bytes()}
    size = sum(item.stat().st_size for item in root.rglob("*") if item.is_file())
    for item in (root / "wheels").iterdir():
        files["wheels/" + item.name] = item.read_bytes()
    # Include non-wheel payload bytes in the combined expansion budget.
    overhead = size - sum(map(len, files.values()))
    cache.mkdir(parents=True, exist_ok=True)
    abi = f"{sys.implementation.cache_tag}-{sysconfig.get_platform()}"
    dest = cache / abi

    def contents(folder):
        result = {}
        for item in folder.rglob("*"):
            if item.is_symlink() or item.is_junction():
                raise ValueError("依赖目录禁止链接")
            if item.is_file():
                with item.open("rb") as stream:
                    result[item.relative_to(folder).as_posix()] = hashlib.file_digest(
                        stream, "sha256"
                    ).hexdigest()
        return result

    if dest.is_symlink() or dest.is_junction():
        raise ValueError("依赖目录禁止链接")
    # On restart, compare the cache directly with the hash-checked archive bytes.
    # Never trust an editable checksum sidecar in the cache itself.
    if dest.is_dir():
        expected = {}
        validate(files, expected=expected, overhead=overhead)
        if contents(dest) == expected:
            return
    with tempfile.TemporaryDirectory(dir=cache) as tmp:
        packages = Path(tmp) / "packages"
        packages.mkdir()
        validate(files, packages, overhead=overhead)
        if dest.exists():
            shutil.rmtree(dest)
        packages.rename(dest)


if __name__ == "__main__":
    try:
        prepare(*map(Path, sys.argv[1:]))
    except Exception as exc:
        sys.exit(f"依赖准备失败，请检查离线包或回退版本。{exc}")
