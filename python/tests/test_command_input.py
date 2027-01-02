"""Exercise content matching payloads through the same v2 worker used by the host."""
from io import BytesIO
import json
from pathlib import Path
import runpy
import tempfile
import unittest

from test_plugin_a4 import request
from test_plugin_baseline import CALCULATOR, ROOT, worker
from xl_tools_runtime.protocol import PluginError, read_request


UTILITIES = ROOT / "plugins/utilities/main.py"


class CommandProtocol(unittest.TestCase):
    def test_command_input_and_params_are_required_and_rpc_keeps_arbitrary_json(self):
        def read(body):
            return read_request(BytesIO(json.dumps(body).encode() + b"\n"))

        common = dict(version=2, requestId="1", commandId="test", attachments=[])
        valid = dict(common, input="  hello world  ", params={"mode": "encode"})
        self.assertEqual(read(valid), valid)
        for invalid in (
            dict(common, version=1, query="old"), dict(common, query="old", params={}),
            dict(common, input=""), dict(valid, params=None), dict(valid, params=[]),
            dict(valid, input={}), dict(valid, type="action", params=[], action={
                "panelId": "main", "actionId": "reset", "fields": {},
            }),
        ):
            with self.subTest(body=invalid), self.assertRaises(ValueError):
                read(invalid)
        for params in (None, 1, "text", [1, 2], {"enabled": False}):
            rpc = dict(valid, type="rpc", method="echo", params=params)
            self.assertEqual(read(rpc), rpc)

    def test_raw_content_and_per_call_parameters_reach_reused_worker(self):
        with tempfile.TemporaryDirectory() as folder:
            env = Path(folder) / ".env"
            with worker(CALCULATOR, env) as process:
                events = request(process, 1, "calculate", input="100+200")
                self.assertEqual(events[-1]["text"], "300")
            with worker(UTILITIES, env) as process:
                cases = [
                    ("unit", "1000", {"from": "m", "to": "mi"}, "0.621371192237 mi"),
                    ("unit", "1000", {"from": "m", "to": "km"}, "1 km"),
                    ("unit", "10 km to mi", {}, "6.21371192237 mi"),
                    ("unit", "10km to mi", {}, "6.21371192237 mi"),
                    ("unit", "10km", {}, "6.21371192237 mi"),
                    ("unit", "32 °F → °C", {}, "0 °C"),
                    ("unit", "1.5e2cm", {"to": "m"}, "1.5 m"),
                    ("base", "1000", {}, "3e8"),
                    ("base", "ff", {"from": "16", "to": "2"}, "11111111"),
                    ("base", "ff 16 to 10", {}, "255"),
                    ("base", "0xff to 2", {}, "11111111"),
                    ("base", "-ff 16", {}, "-255"),
                    ("base", "0b11", {}, "3"),
                    ("timestamp", "1700000000", {}, "2023-11-14T22:13:20Z"),
                    ("timestamp", "1700000000123", {}, "2023-11-14T22:13:20.123Z"),
                    ("timestamp", "1000", {"unit": "ms"}, "1970-01-01T00:00:01.000Z"),
                    ("timestamp", "2023-11-14T22:13:20.001Z", {"unit": "ms"}, "1700000000001"),
                    ("timestamp", "2023-11-14T22:13:20", {"unit": "s"}, "1700000000"),
                    ("base64", "AURIX", {"mode": "encode"}, "QVVSSVg="),
                    ("base64", "QVVSSVg=", {}, "AURIX"),
                    ("base64", " aGVsbG8=\r\n", {}, "hello"),
                    ("base64", " a\r\n", {"mode": "encode"}, "IGENCg=="),
                    ("base64", "IA==", {"mode": "decode"}, " "),
                    ("url", " 中文 &", {"mode": "encode"}, "%20%E4%B8%AD%E6%96%87%20%26"),
                    ("url", "AURIX%20tools", {"mode": "decode"}, "AURIX tools"),
                    ("json", '{"a":1}', {}, '{\n  "a": 1\n}'),
                    ("json", '{"n":123.4567890123456789,"n":[1,{}]}', {},
                     '{\n  "n": 123.4567890123456789,\n  "n": [\n    1,\n    {}\n  ]\n}'),
                    ("color", "#ff0000", {}, "#FF0000  ·  rgb(255, 0, 0)  ·  hsl(0, 100.0%, 50.0%)"),
                ]
                for index, (command, text, params, expected) in enumerate(cases):
                    with self.subTest(command=command, text=text):
                        events = request(process, index, command, input=text, params=params)
                        self.assertEqual(events[-1]["text"], expected)

    def test_invalid_parameters_and_input_report_plugin_errors(self):
        run = runpy.run_path(str(UTILITIES))["run"]
        for command, text, params in [
            ("unit", "1000", {}), ("unit", "1 m to kg", {}), ("unit", "1", {"from": [], "to": "kg"}),
            ("base", "ff", {"from": "2"}), ("base", "10", {"to": "37"}), ("base", "15.5", {}),
            ("timestamp", "1", {"unit": "h"}), ("timestamp", "2024-02-30", {}),
            ("base64", "AURIX", {"mode": "bad"}), ("url", "%xx", {"mode": "decode"}),
            ("json", '{"a":}', {}), ("color", "rgb(256,0,0)", {}), ("color", "/color #abc", {}),
        ]:
            with self.subTest(command=command, text=text), self.assertRaises(PluginError):
                run(command, [], text, params, None)
