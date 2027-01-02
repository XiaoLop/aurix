import json
import re
from pathlib import Path


VERSION = 2
MAX_RESPONSE_BYTES = 8 * 1024 * 1024
MAX_REQUEST_BYTES = 8 * 1024 * 1024
PANEL_ID = re.compile(r"[A-Za-z0-9_-]+")
RPC_METHOD = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


class PluginError(Exception):
    """An error message suitable for the command palette."""


def reject_non_json_constant(value):
    raise ValueError(f"无效的 JSON 常量：{value}")


def read_request(stdin):
    line = stdin.readline(MAX_REQUEST_BYTES + 1)
    if not line:
        return None
    if len(line) > MAX_REQUEST_BYTES or not line.endswith(b"\n"):
        raise ValueError("请求超过大小限制或缺少换行")
    request = json.loads(line.decode("utf-8"), parse_constant=reject_non_json_constant)
    if not isinstance(request, dict) or type(request.get("version")) is not int:
        raise ValueError("请求格式无效")
    if request["version"] != VERSION:
        raise ValueError("协议版本不受支持")
    for field in ("requestId", "commandId", "input"):
        if not isinstance(request.get(field), str):
            raise ValueError(f"{field} 必须是字符串")
    if not request["requestId"] or not request["commandId"]:
        raise ValueError("请求 ID 和命令 ID 不能为空")
    kind = request.get("type", "invoke")
    if kind != "rpc" and not isinstance(request.get("params"), dict):
        raise ValueError("命令 params 必须是对象")
    if kind == "action":
        action = request.get("action")
        if not isinstance(action, dict):
            raise ValueError("action 必须是对象")
        for name in ("panelId", "actionId"):
            if not isinstance(action.get(name), str) or not PANEL_ID.fullmatch(action[name]):
                raise ValueError(f"无效的 {name}")
        fields = action.get("fields")
        if not isinstance(fields, dict) or len(fields) > 64 or not all(
            PANEL_ID.fullmatch(key) and isinstance(value, str) for key, value in fields.items()
        ):
            raise ValueError("无效的面板字段")
    elif kind == "rpc":
        method = request.get("method")
        if not isinstance(method, str) or not RPC_METHOD.fullmatch(method):
            raise ValueError("无效的 RPC 方法名")
        if "params" not in request:
            raise ValueError("RPC 请求缺少 params")
    elif kind != "invoke":
        raise ValueError("不支持的请求类型")
    attachments = request.get("attachments")
    if not isinstance(attachments, list):
        raise ValueError("attachments 必须是列表")
    for attachment in attachments:
        if not isinstance(attachment, dict):
            raise ValueError("附件格式无效")
        kind = attachment.get("kind")
        if kind == "text" and isinstance(attachment.get("text"), str):
            continue
        if kind == "window" and isinstance(attachment.get("title"), str):
            if "appId" in attachment and (
                attachment["appId"] is None or isinstance(attachment["appId"], str)
            ):
                continue
        path = attachment.get("path")
        if kind in ("file", "image") and isinstance(path, str) and Path(path).is_absolute():
            continue
        raise ValueError("附件类型或内容无效")
    return request


class Toast:
    """Optional desktop feedback. Only the host can grant notification access."""

    def __init__(self, reporter, enabled):
        self._reporter = reporter
        self.enabled = enabled

    def _show(self, kind, title, detail):
        if not self.enabled:
            return False
        if not isinstance(title, str) or not title.strip() or len(title) > 80:
            return False
        if detail is not None and (not isinstance(detail, str) or len(detail) > 160):
            return False
        if re.search(r"[\x00-\x1f\x7f-\x9f]", title + (detail or "")):
            return False
        self._reporter._send("toast", "toast", {"kind": kind, "title": title, "detail": detail})
        return True

    def success(self, title, detail=None):
        return self._show("success", title, detail)

    def info(self, title, detail=None):
        return self._show("info", title, detail)

    def warning(self, title, detail=None):
        return self._show("warning", title, detail)

    def error(self, title, detail=None):
        return self._show("error", title, detail)

    def color(self, title, value):
        return self._show("color", title, value)


class Reporter:
    def __init__(self, request_id, output, can_toast=False):
        self.request_id = request_id
        self.output = output
        self.toast = Toast(self, can_toast)

    def __call__(self, message):
        # Legacy run(..., progress) handlers call their last argument directly.
        self.progress(message)

    def progress(self, message):
        self._send_text("progress", "message", message)

    def view(self, view):
        if not isinstance(view, dict):
            raise PluginError("插件视图必须是对象。")
        self._send("view", "view", view)

    def result(self, text):
        self._send_text("result", "text", text)

    def stream(self, chunk):
        self._send("stream", "chunk", chunk)

    def rpc_result(self, data):
        self._send("rpcResult", "data", data)

    def error(self, message):
        self._send_text("error", "message", message)

    def _send_text(self, kind, field, value):
        if not isinstance(value, str):
            raise PluginError("插件消息必须是文本。")
        self._send(kind, field, value)

    def _send(self, kind, field, value):
        payload = {"requestId": self.request_id, "type": kind, field: value}
        try:
            line = (json.dumps(payload, ensure_ascii=False, allow_nan=False) + "\n").encode("utf-8")
        except (TypeError, ValueError) as error:
            raise PluginError("插件消息包含无法编码的内容。") from error
        if len(line) > MAX_RESPONSE_BYTES:
            raise PluginError("插件输出过大。请缩小输入后重试。")
        self.output.write(line)
        self.output.flush()
