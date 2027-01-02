"""Exercise content matching payloads through the same v2 worker used by the host."""
from io import BytesIO
import json
from pathlib import Path
import tempfile
import unittest

from test_plugin_a4 import request
from test_plugin_baseline import CALCULATOR, worker
from xl_tools_runtime.protocol import read_request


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
            entry = Path(folder) / "echo.py"
            entry.write_text(
                "def run(command_id, attachments, input, params, progress):\n"
                "    return params.get('prefix', '') + input\n",
                encoding="utf-8",
            )
            with worker(entry, env) as process:
                for index, prefix in enumerate(["A", "B", ""]):
                    params = {"prefix": prefix} if prefix else {}
                    events = request(process, index, "echo", input=" hello ", params=params)
                    self.assertEqual(events[-1]["text"], prefix + " hello ")
