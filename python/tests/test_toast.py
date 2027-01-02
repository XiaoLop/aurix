import io
import json
import unittest

from xl_tools_runtime.__main__ import dispatch
from xl_tools_runtime.protocol import Reporter


class ToastTests(unittest.TestCase):
    def test_toast_is_optional_and_rejects_invalid_text(self):
        output = io.BytesIO()
        self.assertFalse(Reporter("1", output).toast.info("hello"))
        toast = Reporter("2", output, can_toast=True).toast
        self.assertFalse(toast.error("  "))
        self.assertFalse(toast.warning("a\nb"))
        self.assertFalse(toast.success("ok", detail="长" * 161))
        self.assertEqual(output.getvalue(), b"")

    def test_panel_and_action_toasts_are_non_terminal(self):
        def panel(command, attachments, text, params, ctx):
            ctx.toast.info("已打开")
            ctx.view({"title": "测试", "controls": []})

        def action(command, attachments, text, params, action, ctx):
            ctx.toast.color("已复制", "#6EE7B7")
            return "done"

        plugin = {"run_panel": panel, "on_action": action}
        request = dict(commandId="run", attachments=[], input="", params={})
        output = io.BytesIO()
        reporter = Reporter("1", output, can_toast=True)
        self.assertEqual(dispatch(plugin, request, reporter), "")
        request.update(type="action", action={})
        self.assertEqual(dispatch(plugin, request, Reporter("2", output, True)), "done")
        messages = [json.loads(line) for line in output.getvalue().splitlines()]
        self.assertEqual([m["type"] for m in messages], ["toast", "view", "toast"])
        self.assertEqual(messages[2], {
            "type": "toast", "requestId": "2",
            "toast": {"kind": "color", "title": "已复制", "detail": "#6EE7B7"},
        })
