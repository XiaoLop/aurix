"""Select a bounded, portable payload. No directory is included implicitly."""

import re
import stat
import sys
import unicodedata
from pathlib import PurePosixPath

from .manifest import ROOT, check_python, manifest

sys.path.insert(0, str(ROOT / "python"))
from xl_tools_runtime import wheels

TARGET = (3, 14, 10)


def dependency(name):
    return name == "requirements.txt" or bool(re.fullmatch(r"wheels/[a-zA-Z0-9_][a-zA-Z0-9_.+!-]{0,220}\.whl", name))

MAX_FILES = 5000
MAX_EXPANDED = 500 * 1024**2
MAX_ARCHIVE = 100 * 1024**2
MAX_MANIFEST = 1024**2
MAX_PATH = 240
RESERVED = {
    "checksums.json",
    "signature.json",
    "signature.sig",
    "plugin-data",
    "plugin-runtime",
    "dist",
    "build",
    "target",
    "venv",
    "node_modules",
    "__pycache__",
    "wheels",
    "cache",
    "config.json",
    "settings.json",
    "config.local.json",
    "local.settings.json",
    "pyproject.toml",
    "pipfile",
}
SUFFIXES = {".py", ".txt", ".md", ".json", ".csv", ".toml", ".png", ".jpg", ".jpeg", ".webp", ".ico", ".svg"}
DEVICE = re.compile(r"(?:con|prn|aux|nul|conin\$|conout\$|(?:com|lpt)[1-9¹²³])", re.IGNORECASE)
PRIVATE = re.compile(
    r"(?:^|[._-])(?:secrets?|credentials?|tokens?|passwords?|api[_-]?keys?|private[_-]?keys?|env)(?:[._-]|$)",
    re.IGNORECASE,
)


def normalized(name):
    return unicodedata.normalize("NFC", name).casefold()


def check_name(name):
    if len(name.encode("utf-16-le")) > MAX_PATH * 2:
        raise ValueError(f"路径过长 {name}")
    for part in name.split("/"):
        if (
            not part
            or part in (".", "..")
            or part.endswith((" ", "."))
            or re.search(r'[\x00-\x1f<>:"\\|?*]', part)
            or DEVICE.fullmatch(part.split(".")[0].rstrip())
        ):
            raise ValueError(f"越界或无效路径 {name}")
        if (
            part.startswith(".")
            or part.casefold() in RESERVED
            or PRIVATE.search(part)
            or part.casefold().endswith((".local.json", ".local.toml"))
            or part.casefold().startswith(("requirements", "id_rsa", "id_ed25519"))
        ):
            raise ValueError(f"禁止包含凭据、本机配置或保留目录 {name}")


def web_path(name):
    return name == "ui/index.html" or bool(re.fullmatch(
        r"ui/(?:[a-zA-Z0-9_-][a-zA-Z0-9_.-]*/)*[a-zA-Z0-9_-][a-zA-Z0-9_.-]*\.(js|css|png|jpg|jpeg|webp|ico)", name))


def check_file(name):
    if dependency(name) and name.count("-") >= 4:
        check_name(name[7:])
        return
    check_name(name)
    if name != "plugin.json" and PurePosixPath(name).name.casefold() == "plugin.json":
        raise ValueError(f"只允许根目录包含 plugin.json，发现 {name}")
    if PurePosixPath(name).suffix.lower() not in SUFFIXES and not web_path(name):
        raise ValueError(f"不支持的文件类型 {name}")


def declarations(doc):
    required = {"plugin.json"}
    if entry := doc.get("backend", {}).get("entry"):
        required.add(entry)
    if doc.get("frontend", {}).get("kind") == "webview":
        required.add("ui/index.html")
        for name in doc.get("resources", []):
            if (name == "ui" or name.startswith("ui/")) and not web_path(name):
                raise ValueError("请逐个声明 ui 下的静态文件")
    for obj in [doc, *doc["commands"]]:
        if "icon" in obj and not obj["icon"].startswith("builtin:"):
            required.add(obj["icon"])
    for name in sorted(required):
        check_file(name)
    resources = doc.get("resources", [])
    for name in resources:
        check_name(name)
    paths = sorted(required) + resources
    if len({normalized(p) for p in paths}) != len(paths):
        raise ValueError("resources 与入口、图标或其他资源重名")
    # A declared directory may contain an automatically included icon or entry.
    return required, resources


def check_payload(doc, files):
    required, resources = declarations(doc)
    web = doc.get("frontend", {}).get("kind") == "webview"
    if web and not files.get("ui/index.html"):
        raise ValueError("缺少 ui/index.html 或入口为空")
    if web and sum(len(data) for name, data in files.items() if name.startswith("ui/")) > 16 * 1024**2:
        raise ValueError("WebView 资源超过 16 MiB")
    for name in files:
        if web and name.startswith("ui/") and not web_path(name):
            raise ValueError(f"WebView 资源无效 {name}")
        if not web and name.endswith((".html", ".css", ".js")):
            raise ValueError("静态页面需要 WebView 前端")
    deps = {name for name in files if dependency(name)}
    modules = set()
    if "requirements" in doc.get("backend", {}):
        if "requirements.txt" not in deps:
            raise ValueError("缺少 requirements.txt")
        required.update(deps)
        modules = wheels.validate(files, target=TARGET)
    elif deps:
        raise ValueError("未声明 backend.requirements")
    for name in sorted(required - files.keys()):
        raise ValueError(f"缺少入口或清单文件 {name}")
    # Track path prefixes too, so A/x and a/y cannot merge on Windows.
    seen = {}
    used = set()
    paths = set(resources)
    for name in files:
        if name != "requirements.txt":
            check_file(name)
        parts = name.split("/")
        matches = 0
        for i in range(1, len(parts) + 1):
            prefix = "/".join(parts[:i])
            if seen.setdefault(normalized(prefix), prefix) != prefix or (prefix != name and prefix in files):
                raise ValueError(f"归一化重名或文件目录冲突 {name}")
            if prefix in paths:
                used.add(prefix)
                matches += 1
        if matches > 1 or (not matches and name not in required):
            raise ValueError(f"未声明或重复纳入资源 {name}")
    if missing := paths - used:
        raise ValueError(f"缺少资源或目录为空 {min(missing)}")
    if entry := doc.get("backend", {}).get("entry"):
        check_python(files, entry, modules)


def inspect_path(path):
    meta = path.lstat()
    if (
        stat.S_ISLNK(meta.st_mode)
        or getattr(meta, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    ):
        raise ValueError(f"禁止链接或重解析点 {path}")
    if stat.S_ISREG(meta.st_mode) and meta.st_nlink > 1:
        raise ValueError(f"禁止多重硬链接 {path}")
    if not stat.S_ISDIR(meta.st_mode) and not stat.S_ISREG(meta.st_mode):
        raise ValueError(f"只允许普通文件和目录 {path}")
    return meta


def exact_path(root, name):
    path = root
    for part in name.split("/"):
        if not any(item.name == part for item in path.iterdir()):
            raise ValueError(f"缺少文件或大小写不符 {name}")
        path = path / part
        inspect_path(path)
    return path


def directory(root):
    inspect_path(root)
    files = {}
    total = 0

    required = set()

    def add(path, name, recursive=False):
        nonlocal total
        if not dependency(name):
            check_name(name)
        meta = inspect_path(path)
        if stat.S_ISDIR(meta.st_mode):
            if not recursive:
                raise ValueError(f"入口或图标必须是文件 {name}")
            for child in path.iterdir():
                add(child, f"{name}/{child.name}", True)
            return
        if name != "requirements.txt":
            check_file(name)
        if name in files:
            if recursive and name in required:
                return
            raise ValueError(f"重复纳入文件 {name}")
        if len(files) + 2 > MAX_FILES:
            raise ValueError(f"文件数量超限 {name}")
        limit = MAX_MANIFEST if name == "plugin.json" else min(MAX_ARCHIVE, MAX_EXPANDED) - total
        if meta.st_size > limit:
            raise ValueError(f"文件或包体大小超限 {name}")
        with path.open("rb") as handle:
            data = handle.read(meta.st_size + 1)
        if len(data) != meta.st_size:
            raise ValueError(f"读取期间文件大小改变 {name}")
        total += len(data)
        files[name] = data

    add(exact_path(root, "plugin.json"), "plugin.json")
    doc = manifest(files["plugin.json"])
    required, resources = declarations(doc)
    for name in sorted(required - {"plugin.json"}):
        add(exact_path(root, name), name)
    for name in resources:
        add(exact_path(root, name), name, True)
    if "requirements" in doc.get("backend", {}):
        add(exact_path(root, "requirements.txt"), "requirements.txt")
        for item in exact_path(root, "wheels").iterdir():
            add(item, "wheels/" + item.name)
    check_payload(doc, files)
    return doc, files
