# /// script
# requires-python = ">=3.12"
# dependencies = ["packaging==25.0", "jsonschema==4.26.0", "semver==3.0.4", "pydantic-core==2.50.5"]
# ///
"""Run via uv run scripts/test_plugin_cli.py without installing tools into the Worker."""

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
import warnings
import zipfile
from pathlib import Path
from unittest.mock import patch

from plugin_cli import archive, payload
from plugin_cli.manifest import ROOT, manifest


class DeveloperTools(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="B1 中文 ")
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name)
        self.root = self.base / "sample"
        shutil.copytree(ROOT / "examples/uppercase", self.root)
        self.path = self.root / "plugin.json"
        self.doc = json.loads(self.path.read_bytes())

    def save(self, **updates):
        self.doc.update(updates)
        self.path.write_bytes(json.dumps(self.doc).encode())

    def cli(self, *args, ok=True):
        result = subprocess.run(
            [sys.executable, "-X", "utf8", ROOT / "scripts/aurix_plugin.py", *args],
            cwd=self.base,
            check=False,
            capture_output=True,
            encoding="utf-8",
            timeout=30,
        )
        self.assertEqual(result.returncode == 0, ok, result.stderr)
        self.assertNotIn("Traceback", result.stderr)
        return result.stdout if ok else result.stderr

    def pack(self):
        return archive.pack(self.root, *payload.directory(self.root))[0]

    def test_webview_payload(self):
        (self.root / "ui").mkdir()
        (self.root / "ui/index.html").write_text('<script src="app.js"></script>')
        (self.root / "ui/app.js").write_text("void 0")
        self.doc.pop("backend")
        self.doc["commands"][0].pop("trigger")
        web = {"kind": "webview", "mode": "detached", "entry": "ui/index.html"}
        self.save(frontend=web, resources=["ui/app.js"])
        _, files = archive.verify(self.pack())
        self.assertEqual(set(files), {"plugin.json", "ui/index.html", "ui/app.js"})
        for style in ("default", "minimal", "custom"):
            self.save(frontend=web | {"style": style})
            self.assertEqual(payload.directory(self.root)[0]["frontend"]["style"], style)
        for style in (None, "legacy", "night", 0, False):
            self.save(frontend=web | {"style": style})
            with self.subTest(style=style), self.assertRaises(ValueError):
                payload.directory(self.root)
        for change in ({"methods": ["run"]}, {"mode": "embedded"}, {"entry": "../index.html"}):
            self.save(frontend=web | change)
            with self.assertRaises(ValueError):
                payload.directory(self.root)
        for path in ("ui", "ui/index.html", "ui/../main.py", "ui/secret.js", "ui/a.py"):
            self.save(frontend=web, resources=[path])
            with self.assertRaises(ValueError):
                payload.directory(self.root)

    def test_locked_offline_wheels(self):
        from b3_fixtures import sample
        from plugin_cli.download import download

        self.doc["backend"]["requirements"] = "requirements.txt"
        self.save()
        (self.root / "main.py").write_text("import shared_demo\ndef run(*args): return shared_demo.VALUE")
        files = sample("1.0")
        (self.root / "requirements.txt").write_bytes(files["requirements.txt"])
        (self.root / "wheels").mkdir()
        with self.assertRaisesRegex(ValueError, "缺少 Wheel"):
            self.pack()
        name = next(k for k in files if k.startswith("wheels/"))
        (self.root / name).write_bytes(files[name])
        with patch("plugin_cli.download.fetch", side_effect=AssertionError):
            download(self.root)
            archive.verify(self.pack())
        self.assertIn("1.0", self.cli("dev", self.root, "--trust"))
        (self.root / name).write_bytes(b"broken")
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.pack()

    def test_wheel_policy(self):
        from b3_fixtures import sample
        from plugin_cli.payload import wheels

        for member in ("../outside.py", "CON.txt", "a:b", "hook.pth", "fake.pyd", "json.py", "xl_tools_runtime/x.py",
                       "mod.data/scripts/evil.py", "sitecustomize.py", "sub/path.cmd", "a\\b.py"):
            with self.subTest(member=member), self.assertRaises(ValueError):
                wheels.validate(sample("1.0", member=member))
        for extra in ("Requires-Python: >=4", "Requires-Dist: absent", "Requires-Dist: shared-demo>4",
                      "Requires-Dist: other @ https://example.invalid"):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                wheels.validate(sample("1.0", extra))
        wheels.validate(sample("1.0", 'Requires-Dist: absent; extra == "optional"'))
        native = sample("1.0", tag="cp312-cp312-win_amd64")
        wheels.validate(native, target=(3, 12, 10))
        for files in (native, sample("1.0", tag="cp314-cp314-win_arm64")):
            with self.assertRaisesRegex(ValueError, "ABI"):
                wheels.validate(files, target=(3, 14, 10))
        lock = sample("1.0")["requirements.txt"]
        for bad in (lock + lock, lock.replace(b"==", b">="), b"-r other.txt", b"demo==1"):
            with self.assertRaises(ValueError):
                wheels.pins(bad)

    def test_cache_reuse_and_repair(self):
        from b3_fixtures import sample
        from plugin_cli.payload import wheels

        cache = self.base / "cache"
        (self.root / "wheels").mkdir()
        for name, data in sample("1.0").items():
            (self.root / name).write_bytes(data)
        wheels.prepare(self.root, cache)
        module = next(cache.glob("*/shared_demo.py"))
        with patch.object(wheels.tempfile, "TemporaryDirectory", side_effect=AssertionError):
            wheels.prepare(self.root, cache)
        module.write_bytes(b"broken")
        wheels.prepare(self.root, cache)
        self.assertIn(b"1.0", module.read_bytes())

    def test_controlled_download(self):
        from b3_fixtures import sample
        from plugin_cli.download import download

        files = sample("1.0")
        (self.root / "requirements.txt").write_bytes(files["requirements.txt"])
        path, data = next((k, v) for k, v in files.items() if k.startswith("wheels/"))
        record = {"filename": Path(path).name, "digests": {"sha256": hashlib.sha256(data).hexdigest()},
                  "packagetype": "bdist_wheel", "url": "https://files.pythonhosted.org.example.invalid/x"}
        with patch("plugin_cli.download.build_opener") as opener:
            opener.return_value.open.side_effect = TimeoutError()
            with self.assertRaisesRegex(ValueError, "中断"):
                download(self.root)
        with patch("plugin_cli.download.fetch", return_value=json.dumps({"urls": [record]})) as fetch:
            with self.assertRaisesRegex(ValueError, "未找到"):
                download(self.root)
            self.assertEqual(fetch.call_count, 1)
        record["url"] = "https://files.pythonhosted.org/x"
        index = json.dumps({"urls": [record]})
        with patch("plugin_cli.download.fetch", side_effect=[index, b"bad", index, data]):
            with self.assertRaisesRegex(ValueError, "摘要"):
                download(self.root)
            self.assertFalse((self.root / path).exists())
            download(self.root)
            self.assertEqual((self.root / path).read_bytes(), data)

    def test_shared_host_fixtures(self):
        for case in json.loads((ROOT / "src/plugins/fixtures/invalid.json").read_bytes()):
            data = json.loads(self.path.read_bytes())
            cursor = data
            *parts, key = case["path"].split(".")
            for part in parts:
                cursor = cursor[int(part) if part.isdigit() else part]
            cursor[key] = case["value"]
            with self.subTest(case=case), self.assertRaises(ValueError):
                manifest(json.dumps(data).encode())

    def test_published_examples(self):
        for name in ("uppercase", "local-translate", "panel-demo", "live-form", "web-tools"):
            source = ROOT / "examples" / name
            root = self.base / name
            shutil.copytree(source, root, ignore=shutil.ignore_patterns("dist", "__pycache__"))
            doc, files = payload.directory(root)
            target, _ = archive.pack(root, doc, files)
            self.assertEqual(archive.verify(target), (doc, files))

    def test_window_bindings(self):
        data = (ROOT / "examples/web-tools/plugin.json").read_bytes()
        for key, value in (("window", "unknown"), ("route", "//host"), ("route", "/../file"),
                           ("route", "/json?x"), ("route", "/json#x"), ("route", "/path/")):
            doc = json.loads(data)
            doc["commands"][0][key] = value
            with self.subTest(value=value), self.assertRaises(ValueError):
                manifest(json.dumps(doc).encode())
        doc = json.loads(data)
        doc["windows"][1]["id"] = "json"
        with self.assertRaisesRegex(ValueError, "重复"):
            manifest(json.dumps(doc).encode())
        doc.pop("windows")
        with self.assertRaises(ValueError):
            manifest(json.dumps(doc).encode())

    def test_webview_templates_roundtrip(self):
        for template in ("webview", "webview-python"):
            name = "sample-" + template
            self.cli("create", name, "--template", template)
            root = self.base / name
            doc, files = payload.directory(root)
            self.assertEqual(doc["id"], name)
            self.assertEqual(doc["commands"][0]["keywords"], [name])
            self.assertEqual("backend" in doc, template == "webview-python")
            self.assertEqual(doc["frontend"]["style"], "default")
            self.assertIn("ui/index.html", files)
            self.assertIn("WebView", self.cli("dev", name))
            self.cli("pack", name)
            package = root / "dist" / f"{name}-0.1.0.aurix"
            self.assertEqual(archive.verify(package), (doc, files))
            self.cli("create", name, "--template", template, ok=False)
            self.assertEqual(payload.directory(root), (doc, files))

    def test_templates_and_direct_dev(self):
        self.cli("create", "demo")
        self.cli("create", "demo", ok=False)
        self.cli("create", "translation", ok=False)
        self.cli("create", "../bad", ok=False)
        self.assertIn("HELLO WORLD", self.cli("dev", "demo", "--trust", "--input", "hello world"))
        self.cli("create", "table", "--template", "form")
        self.assertIn('"type": "view"', self.cli("dev", "table", "--trust"))
        self.assertFalse((self.base / "demo/dist").exists())

    def test_direct_dev_passes_structured_params_and_raw_input(self):
        (self.root / "main.py").write_text(
            'def run(command_id, attachments, input, params, progress):\n'
            '    return params["mode"] + "|" + input\n'
        )
        args = ("dev", "sample", "--trust", "--input", "  first second  ", "--params")
        self.assertIn("encode|  first second  ", self.cli(*args, '{"mode":"encode"}'))
        for value in ("[]", "null", "not JSON", '{"mode":1,"mode":2}'):
            with self.subTest(value=value):
                self.assertIn("--params", self.cli(*args, value, ok=False))

    def test_command_features_match_schema(self):
        rules = self.doc["commands"][0]["match"]
        rules.update(features=["number", "unit_expression"], fallback=False)
        self.save()
        self.assertEqual(manifest(self.path.read_bytes()), self.doc)
        for changes in ({"features": []}, {"features": ["unknown"]}, {"features": ["text", "text"]},
                        {"features": "english"}, {"fallback": 1}):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.doc["commands"][0]["match"] = rules | changes
                manifest(json.dumps(self.doc).encode())

    def test_static_operations_never_execute(self):
        (self.root / "main.py").write_text(
            'from pathlib import Path\nPath(__file__).with_name("ran").touch()\n'
        )
        self.cli("validate", "sample")
        self.cli("dev", "sample")
        self.assertIn("checksums.json", self.cli("pack", "sample", "--dry-run"))
        self.assertFalse((self.root / "dist").exists())
        self.cli("pack", "sample")
        self.cli("validate", "sample/dist/uppercase-1.0.0.aurix")
        self.assertFalse((self.root / "ran").exists())

    def test_reproducible_and_exact(self):
        assets = self.root / "assets"
        assets.mkdir()
        (assets / "测试.txt").write_bytes(b"hello")
        (self.root / "icon.png").write_bytes(b"sample")
        (self.root / "helper.py").write_bytes(b"import math")
        (self.root / "main.py").write_bytes(b"import helper")
        (self.root / ".env").write_bytes(b"synthetic")
        (self.root / "notes.txt").write_bytes(b"not selected")
        self.save(resources=["assets", "helper.py"], icon="icon.png", version="1.2.0-rc.1+build")
        first = self.pack()
        self.assertEqual(first.name, "uppercase-1.2.0-rc.1+build.aurix")
        self.assertEqual(self.pack(), first)
        other = self.base / "second"
        shutil.copytree(self.root, other, ignore=shutil.ignore_patterns("dist"))
        os.utime(other / "main.py", (1000, 1000))
        second, sha = archive.pack(other, *payload.directory(other))
        self.assertEqual(first.read_bytes(), second.read_bytes())
        self.assertEqual(sha, hashlib.sha256(first.read_bytes()).hexdigest())
        with zipfile.ZipFile(first) as z:
            self.assertEqual(
                z.namelist(),
                sorted(
                    ["assets/测试.txt", "main.py", "helper.py", "icon.png", "plugin.json", "checksums.json"]
                ),
            )
            self.assertEqual(z.read("plugin.json"), self.path.read_bytes())
            self.assertEqual(
                json.loads(z.read("checksums.json")),
                {
                    name: hashlib.sha256((self.root / name).read_bytes()).hexdigest()
                    for name in z.namelist()
                    if name != "checksums.json"
                },
            )
        (self.root / "main.py").write_bytes(b"print(1)")
        with self.assertRaisesRegex(ValueError, "同版本"):
            self.pack()
        self.assertEqual(first.read_bytes(), second.read_bytes())

    def test_rejects_paths_and_private_files(self):
        for path in (
            ".env",
            "assets/.env.prod",
            "assets/credentials.json",
            "token.txt",
            "secrets.json",
            "plugin-data/prefs.json",
            "settings.json",
            "__pycache__/main.pyc",
            "venv/foo.py",
            "checksums.json",
            "aux.txt",
            "C:/bad.txt",
            "../outside.txt",
            "a/../b",
            "a//b",
            "assets/a.txt.",
            "id_rsa",
            "script.exe",
            "wheels/a.whl",
            "a\\b.py",
            "key.pem",
        ):
            with self.subTest(path=path), self.assertRaises(ValueError):
                payload.check_file(path)
        self.save(resources=["assets"])
        (self.root / "assets").mkdir()
        (self.root / "assets/.env").write_bytes(b"synthetic")
        with self.assertRaisesRegex(ValueError, "凭据"):
            self.pack()

    def test_invalid_manifest_and_code(self):
        for changes in [
            {"version": "1.0.0-01"},
            {"minAppVersion": "999.0.0"},
            {"resources": ["main.py"]},
            {"resources": ["missing"]},
            {"icon": "missing.png"},
            {"commands": self.doc["commands"] * 2},
            {"commands": [{"title": "bad", "id": "bad", "match": {"query": "(?=bad)"}}]},
            {"settings": [{"type": "number", "label": "N", "key": "n", "default": "abc"}]},
        ]:
            self.path.write_bytes(json.dumps(self.doc | changes).encode())
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                self.pack()
        self.save()
        for source in [
            b"import thirdparty",
            b"from not_in_package import f",
            b"def broken(",
            b'__import__("thirdparty")',
        ]:
            (self.root / "main.py").write_bytes(source)
            with self.assertRaises(ValueError):
                self.pack()
        (self.root / "main.py").unlink()
        with self.assertRaisesRegex(ValueError, "main.py"):
            self.pack()
        self.path.write_bytes(b'{"id":"a","id":"b"}')
        with self.assertRaisesRegex(ValueError, "重名"):
            self.pack()

    def test_directory_icons_and_links(self):
        assets = self.root / "assets"
        assets.mkdir()
        icon = assets / "icon.png"
        icon.write_bytes(b"image")
        self.save(resources=["assets"], icon="assets/icon.png")
        archive.verify(self.pack())
        os.link(icon, self.base / "outside.png")
        with self.assertRaisesRegex(ValueError, "链接"):
            self.pack()

    def test_size_and_count(self):
        for key in ("MAX_ARCHIVE", "MAX_EXPANDED", "MAX_FILES", "MAX_MANIFEST"):
            with self.subTest(key=key), patch.object(payload, key, 1), self.assertRaises(ValueError):
                self.pack()

    def test_collision_and_tampering(self):
        target = self.pack()
        contents = target.read_bytes()
        for data in (contents[:-10], contents + b"tail", contents.replace(b"upper()", b"lower()")):
            target.write_bytes(data)
            with self.assertRaises((ValueError, zipfile.BadZipFile)):
                archive.verify(target)
        for name in ("main.py", "../bad.txt", "extra.txt", "MAIN.py", "secret.txt"):
            target.write_bytes(contents)
            with warnings.catch_warnings(), zipfile.ZipFile(target, "a") as z:
                warnings.simplefilter("ignore", UserWarning)
                z.writestr(name, b"x")
            with self.assertRaises(ValueError):
                archive.verify(target)
        for names in [("A/a.txt", "a/b.txt"), ("é.txt", "e\u0301.txt")]:
            doc, files = payload.directory(self.root)
            doc["resources"] = list(names)
            files.update(dict.fromkeys(names, b""))
            with self.assertRaisesRegex(ValueError, "重名"):
                payload.check_payload(doc, files)


if __name__ == "__main__":
    unittest.main()
