"""Build offline integration fixtures, including intentionally invalid updates."""

import hashlib
import io
import json
import sys
import zipfile
from pathlib import Path


def sample(version, extra="", member="shared_demo.py", tag="py3-none-any"):
    stream = io.BytesIO()
    info = f"shared_demo-{version}.dist-info"
    with zipfile.ZipFile(stream, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr(member, f"VALUE = '{version}'\n")
        archive.writestr(f"{info}/WHEEL", f"Wheel-Version: 1.0\nRoot-Is-Purelib: true\nTag: {tag}\n")
        archive.writestr(
            f"{info}/METADATA", f"Metadata-Version: 2.1\nName: shared-demo\nVersion: {version}\n{extra}\n"
        )
    # Windows zipfile normalizes backslashes when writing, so restore the raw test name.
    data = stream.getvalue().replace(member.replace("\\", "/").encode(), member.encode())
    lock = f"shared-demo=={version} --hash=sha256:{hashlib.sha256(data).hexdigest()}\n"
    return {"requirements.txt": lock.encode(), f"wheels/shared_demo-{version}-{tag}.whl": data}


def generate(folder):
    from plugin_cli import archive, payload

    folder.mkdir(parents=True, exist_ok=True)
    for plugin, version, dep, fault in [
        ("one", "1.0.0", "1.0", ""),
        ("two", "1.0.0", "2.0", ""),
        ("one", "2.0.0", "3.0", ""),
        ("one", "3.0.0", "4.0", "missing"),
        ("one", "4.0.0", "4.0", "indirect"),
        ("one", "5.0.0", "4.0", "hash"),
    ]:
        doc = {
            "id": "b3-" + plugin,
            "name": plugin,
            "version": version,
            "backend": {"runtime": "python", "entry": "main.py", "requirements": "requirements.txt"},
            "commands": [{"id": "run", "title": "Run", "match": {"query": ".+"}}],
        }
        files = sample(dep, "Requires-Dist: absent>=1" if fault == "indirect" else "")
        files["main.py"] = b"""import shared_demo, json, xl_tools_runtime, sys
from importlib.util import find_spec
def run(*args):
    assert json.dumps(1) == '1' and callable(xl_tools_runtime.get_settings)
    assert not find_spec('pip') and not find_spec('packaging')
    assert sys.flags.no_site
    return shared_demo.VALUE
"""
        files["json.py"] = files["xl_tools_runtime.py"] = b"raise RuntimeError('shadow')"
        doc["resources"] = ["json.py", "xl_tools_runtime.py"]
        files["plugin.json"] = json.dumps(doc).encode()
        if fault == "missing":
            del files[next(k for k in files if k.startswith("wheels/"))]
        elif fault == "hash":
            files["requirements.txt"] = b"shared-demo==4.0 --hash=sha256:" + b"0" * 64
        elif not fault:
            payload.check_payload(doc, files)
        with (folder / f"{plugin}-{version}.aurix").open("wb") as output:
            archive.write(output, files)


if __name__ == "__main__":
    generate(Path(sys.argv[1]))
