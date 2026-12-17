"""Explicit developer-only retrieval of already pinned files. No resolver or redirects."""

import hashlib
import json
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, build_opener

from .payload import MAX_ARCHIVE, dependency, exact_path, inspect_path, wheels


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def fetch(url, limit):
    try:
        with build_opener(NoRedirect).open(url, timeout=20) as response:
            data = response.read(limit + 1)
    except OSError as error:
        raise ValueError("PyPI 下载中断，请重试或手动放入已锁定的离线 Wheel") from error
    if len(data) > limit:
        raise ValueError("下载大小超限")
    return data


def download(root):
    inspect_path(root)
    lock = exact_path(root, "requirements.txt")
    with lock.open("rb") as stream:
        pins = wheels.pins(stream.read(1024**2 + 1))
    folder = root / "wheels"
    folder.mkdir(exist_ok=True)
    inspect_path(folder)
    remaining = MAX_ARCHIVE
    existing = set()
    for item in folder.iterdir():
        remaining -= inspect_path(item).st_size
        if remaining < 0:
            raise ValueError("Wheel 总大小超限")
        with item.open("rb") as stream:
            existing.add(hashlib.file_digest(stream, "sha256").hexdigest())
    for key, (version, digest) in pins.items():
        if digest in existing:
            continue
        index = json.loads(fetch(f"https://pypi.org/pypi/{key}/{version}/json", 4 * 1024**2))
        for file in index["urls"]:
            name, url = file["filename"], file["url"]
            parsed = urlsplit(url)
            if (
                file["digests"]["sha256"] != digest
                or file["packagetype"] != "bdist_wheel"
                or parsed.scheme != "https"
                or parsed.netloc != "files.pythonhosted.org"
                or not dependency("wheels/" + name)
            ):
                continue
            data = fetch(url, remaining)
            if hashlib.sha256(data).hexdigest() != digest:
                raise ValueError(f"{key} 下载摘要不符，请检查锁文件")
            remaining -= len(data)
            with (folder / name).open("xb") as stream:
                stream.write(data)
            break
        else:
            raise ValueError(f"PyPI 未找到匹配 {key} 的锁定 Wheel")
