import struct
import time
import zlib

from xl_tools_runtime.protocol import PluginError


def sample_png(mode):
    def chunk(kind, data):
        payload = kind + data
        return struct.pack("!I", len(data)) + payload + struct.pack("!I", zlib.crc32(payload))

    width, height = 120, 48
    color = bytes((74, 167, 226) if mode == "blue" else (83, 208, 153))
    rows = b"".join(
        b"\x00" + color * (x + 60) + bytes((31, 38, 49)) * (60 - x)
        for x in range(-24, 24)
    )
    header = struct.pack("!2I5B", width, height, 8, 2, 0, 0, 0)
    return list(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


def show(reporter, note="示例内容", mode="green", result="可修改表单，然后提交或恢复初始内容。"):
    reporter.view({
        "title": "面板示例",
        "width": 540,
        "height": 510,
        "controls": [
            {"type": "text", "id": "description", "spans": [
                {"text": "状态  ", "strong": True}, {"text": result},
            ]},
            {"type": "input", "id": "note", "label": "备注", "value": note, "multiline": True},
            {"type": "select", "id": "mode", "label": "预览颜色", "value": mode, "options": [
                {"value": "green", "label": "绿色"}, {"value": "blue", "label": "蓝色"},
            ]},
            {"type": "code", "id": "payload", "label": "提交内容", "code": f"note = {note!r}\nmode = {mode!r}"},
            {"type": "image", "id": "sample", "label": "合成图像", "png": sample_png(mode)},
        ],
        "actions": [{"id": "submit", "label": "提交（约 2 秒）"}, {"id": "reset", "label": "恢复初始内容"}],
    })


def run_panel(command_id, attachments, input, params, reporter):
    show(reporter)


def on_action(command_id, attachments, input, params, action, reporter):
    if action["actionId"] == "reset":
        show(reporter)
        return
    fields = action["fields"]
    if action["actionId"] != "submit" or fields.get("mode") not in ("green", "blue"):
        raise PluginError("示例动作或选项无效。")
    reporter.progress("正在处理合成表单…")
    time.sleep(2)
    show(reporter, fields.get("note", ""), fields["mode"], f"面板 {action['panelId']} 已收到提交。")
