import json
from pathlib import Path


VERSION = 1
MAX_RESPONSE_BYTES = 8 * 1024 * 1024
MAX_REQUEST_BYTES = 8 * 1024 * 1024


class PluginError(Exception):
    """An error message suitable for the command palette."""


def read_request(stdin):
    line = stdin.readline(MAX_REQUEST_BYTES + 1)
    if not line:
        return None
    if len(line) > MAX_REQUEST_BYTES or not line.endswith(b"\n"):
        raise ValueError("请求超过大小限制或缺少换行")
    request = json.loads(line.decode("utf-8"))
    if not isinstance(request, dict) or type(request.get("version")) is not int:
        raise ValueError("请求格式无效")
    if request["version"] != VERSION:
        raise ValueError("协议版本不受支持")
    for field in ("requestId", "commandId", "query"):
        if not isinstance(request.get(field), str):
            raise ValueError(f"{field} 必须是字符串")
    if not request["requestId"] or not request["commandId"]:
        raise ValueError("请求 ID 和命令 ID 不能为空")
    attachments = request.get("attachments")
    if not isinstance(attachments, list):
        raise ValueError("attachments 必须是列表")
    for attachment in attachments:
        if not isinstance(attachment, dict):
            raise ValueError("附件格式无效")
        kind = attachment.get("kind")
        if kind == "text" and isinstance(attachment.get("text"), str):
            continue
        path = attachment.get("path")
        if kind in ("file", "image") and isinstance(path, str) and Path(path).is_absolute():
            continue
        raise ValueError("附件类型或内容无效")
    return request


class Reporter:
    def __init__(self, request_id, output):
        self.request_id = request_id
        self.output = output

    def progress(self, message):
        self._send("progress", "message", message)

    def result(self, text):
        self._send("result", "text", text)

    def error(self, message):
        self._send("error", "message", message)

    def _send(self, kind, field, value):
        if not isinstance(value, str):
            raise PluginError("插件消息必须是文本。")
        payload = {"requestId": self.request_id, "type": kind, field: value}
        line = (json.dumps(payload, ensure_ascii=False) + "\n").encode("utf-8")
        if len(line) > MAX_RESPONSE_BYTES:
            raise PluginError("插件输出过大。请缩小输入后重试。")
        self.output.write(line)
        self.output.flush()
