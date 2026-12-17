"""Canonical B1 ZIP writer and read-only verifier."""

import hashlib
import json
import os
import stat
import tempfile
import zipfile
from pathlib import Path

from . import payload
from .manifest import manifest

INDEX = "checksums.json"


def digest(data):
    return hashlib.sha256(data).hexdigest()


def index(files):
    values = {name: digest(data) for name, data in files.items()}
    return (json.dumps(values, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n").encode()


def entries(files):
    result = {**files, INDEX: index(files)}
    # Stored members, no comments, extras, data descriptors or ZIP64 records.
    size = 22 + sum(76 + 2 * len(name.encode()) + len(data) for name, data in result.items())
    if size > payload.MAX_ARCHIVE or sum(map(len, result.values())) > payload.MAX_EXPANDED:
        raise ValueError("包体或展开大小超限")
    return result


def write(handle, files):
    with zipfile.ZipFile(handle, "w", allowZip64=False) as archive:
        for name, data in sorted(entries(files).items()):
            info = zipfile.ZipInfo(name, (1980, 1, 1, 0, 0, 0))
            info.create_system = 3
            info.external_attr = (stat.S_IFREG | 0o644) << 16
            archive.writestr(info, data)


def verify(path):
    if payload.inspect_path(path).st_size > payload.MAX_ARCHIVE:
        raise ValueError("包体大小超限")
    files = {}
    total = 0
    with zipfile.ZipFile(path) as archive:
        if len(archive.infolist()) > payload.MAX_FILES:
            raise ValueError("文件数量超限")
        for info in archive.infolist():
            name = info.orig_filename
            if name not in (INDEX, "requirements.txt"):
                payload.check_file(name)
            if name in files:
                raise ValueError(f"归档重名 {name}")
            if (
                info.compress_type != zipfile.ZIP_STORED
                or info.compress_size != info.file_size
                or info.flag_bits & ~0x800
                or info.is_dir()
                or name != info.filename
                or stat.S_IFMT(info.external_attr >> 16) not in (0, stat.S_IFREG)
            ):
                raise ValueError(f"不支持的 ZIP 条目 {name}")
            total += info.file_size
            if total > payload.MAX_EXPANDED or (
                name == "plugin.json" and info.file_size > payload.MAX_MANIFEST
            ):
                raise ValueError(f"展开大小超限 {name}")
            files[name] = archive.read(info)
            if len(files[name]) != info.file_size:
                raise ValueError(f"归档条目损坏 {name}")
    if "plugin.json" not in files or INDEX not in files:
        raise ValueError("归档根目录缺少 plugin.json 或 checksums.json")
    supplied = files.pop(INDEX)
    if supplied != index(files):
        raise ValueError("checksums.json 与包内载荷 SHA-256 不一致")
    doc = manifest(files["plugin.json"])
    payload.check_payload(doc, files)
    # Compare the entire archive, including local headers and trailing bytes.
    with tempfile.TemporaryFile() as canonical, path.open("rb") as actual:
        write(canonical, files)
        canonical.seek(0)
        if (
            hashlib.file_digest(canonical, "sha256").digest()
            != hashlib.file_digest(actual, "sha256").digest()
        ):
            raise ValueError("ZIP 元数据或布局与 B1 规范不一致")
    return doc, files


def pack(root, doc, files):
    dist = root / "dist"
    dist.mkdir(exist_ok=True)
    payload.inspect_path(dist)
    target = dist / f"{doc['id']}-{doc['version']}.aurix"
    if len(target.name.encode("utf-16-le")) > 510:
        raise ValueError("发布版本导致归档文件名过长")
    with tempfile.TemporaryDirectory(dir=dist) as stage:
        path = Path(stage) / "payload.zip"
        with path.open("wb") as temp:
            write(temp, files)
        verify(path)
        with path.open("rb") as handle:
            sha = hashlib.file_digest(handle, "sha256").hexdigest()
        if target.exists() or target.is_symlink():
            payload.inspect_path(target)
            with target.open("rb") as handle:
                if hashlib.file_digest(handle, "sha256").hexdigest() != sha:
                    raise ValueError(f"同版本已有不同内容，请更新 version 或移走 {target}")
        else:
            # Publish atomically without replacing a concurrent build.
            if os.name == "nt":
                path.rename(target)
            else:
                os.link(path, target)
        return target, sha
