import io
import json
import unittest
from unittest.mock import patch

from xl_tools_runtime.__main__ import dispatch
from xl_tools_runtime.protocol import PluginError, Reporter, read_request


def request(**changes):
    value = {
        "version": 1,
        "requestId": "1",
        "commandId": "example",
        "attachments": [],
        "query": "",
        "type": "rpc",
        "method": "echo",
        "params": {"message": "你好"},
    }
    value.update(changes)
    return value


def read(value):
    return read_request(io.BytesIO((json.dumps(value) + "\n").encode()))


class RuntimeRpcTests(unittest.TestCase):
    def test_request_requires_identifier_and_json_params(self):
        self.assertEqual(read(request(params=None))["params"], None)
        self.assertEqual(read(request(params=[1, "你好"]))["params"], [1, "你好"])
        for name in ("bad.name", "1bad", "", None):
            with self.subTest(name=name), self.assertRaises(ValueError):
                read(request(method=name))
        missing = request()
        del missing["params"]
        with self.assertRaises(ValueError):
            read(missing)
        with self.assertRaises(ValueError):
            read(request(params=float("nan")))

    def test_router_only_dispatches_exported_methods_and_preserves_legacy_run(self):
        def echo(params, reporter):
            reporter.progress("处理中")
            reporter.stream(params["message"])
            reporter.stream({"part": 2})
            return {"received": params}

        plugin = {"METHODS": {"echo": echo}, "run": lambda _id, _inputs, query, _progress: query}
        output = io.BytesIO()
        reporter = Reporter("1", output)
        reporter.rpc_result(dispatch(plugin, request(), reporter))
        frames = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual([item["type"] for item in frames], ["progress", "stream", "stream", "rpcResult"])
        self.assertEqual(frames[1]["chunk"], "你好")
        self.assertEqual(frames[3]["data"], {"received": {"message": "你好"}})
        with self.assertRaises(PluginError):
            dispatch(plugin, request(method="run"), reporter)
        self.assertEqual(dispatch(plugin, request(type="invoke", query="legacy"), reporter), "legacy")

    def test_reporter_rejects_unsupported_or_oversized_rpc_output(self):
        reporter = Reporter("1", io.BytesIO())
        with self.assertRaises(PluginError):
            reporter.rpc_result(object())
        with patch("xl_tools_runtime.protocol.MAX_RESPONSE_BYTES", 128), self.assertRaises(PluginError):
            reporter.stream("汉" * 128)
