"""Exercise published examples with the same entry points as a packaged Worker."""
import json
from pathlib import Path
import runpy
import tempfile
import unittest

from test_plugin_baseline import ROOT, worker


def request(process, number, command, **fields):
    body = dict(version=2, requestId=str(number), commandId=command, attachments=[], input="", params={})
    body.update(fields)
    process.stdin.write(json.dumps(body).encode() + b"\n")
    process.stdin.flush()
    messages = []
    while True:
        event = json.loads(process.stdout.readline())
        if event["requestId"] != str(number) or event["type"] == "error":
            raise AssertionError(event)
        messages.append(event)
        if event["type"] in ("result", "rpcResult"):
            return messages


class PluginA4(unittest.TestCase):
    def test_live_form_settings_and_actions(self):
        with tempfile.TemporaryDirectory() as folder:
            env = Path(folder) / ".env"
            env.touch()
            with worker(ROOT / "examples/live-form/main.py", env) as process:
                events = request(process, 1, "filter", configuration={"settings": {"caseSensitive": True}})
                controls = events[0]["view"]["controls"][0]["children"]
                self.assertEqual(controls[0]["children"][1]["children"][0]["value"], "sensitive")
                for index, action, expected in [(2, "filter", "无匹配项"), (3, "reset", "apple")]:
                    events = request(process, index, "filter", type="action", action={
                        "panelId": "main", "actionId": action,
                        "fields": {"query": "APPLE", "case": "sensitive"},
                    })
                    controls = events[0]["view"]["controls"][0]["children"]
                    self.assertIn(expected, controls[1]["children"][0]["spans"][0]["text"])

    def test_local_command_and_rpc_share_configuration(self):
        with tempfile.TemporaryDirectory() as folder:
            env = Path(folder) / ".env"
            env.touch()
            with worker(ROOT / "examples/local-translate/main.py", env) as process:
                events = request(process, 1, "preview", input="hello",
                                 configuration={"settings": {"prefix": "demo"}})
                self.assertEqual(events[-1]["text"], "demo · hello")
                events = request(process, 2, "preview", type="rpc", method="local_echo", params={
                    "source": "测试", "sourceLanguage": "auto", "targetLanguage": "en",
                })
                self.assertEqual([e["type"] for e in events], ["progress", "stream", "rpcResult"])
                self.assertEqual(events[-1]["data"], {"translation": "demo · 测试"})

    def test_installer_plugin_payload(self):
        packaging = runpy.run_path(str(ROOT / "scripts/package_windows.py"))
        with tempfile.TemporaryDirectory() as folder:
            destination = Path(folder) / "plugins"
            packaging["stage_plugins"](destination)
            self.assertEqual({p.name for p in destination.iterdir()},
                             {"calculator", "qrcode", "translation", "utilities"})
            for path in destination.iterdir():
                manifest = json.loads((path / "plugin.json").read_bytes())
                backend = manifest.get("backend", {})
                if backend.get("runtime") == "python":
                    self.assertTrue((path / backend["entry"]).is_file())
                self.assertFalse(list(path.rglob(".env*")))
                self.assertFalse(list(path.rglob("plugin-data")))
