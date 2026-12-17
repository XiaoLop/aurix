"""Trusted C1 fixture. No file access, configuration or external services."""
import json
import math
import time

from xl_tools_runtime.protocol import PluginError


def inspect(params, reporter):
    reporter.progress("正在校验 JSON")
    try:
        root = json.loads(params["text"])
    except (ValueError, RecursionError) as exc:
        raise PluginError("JSON 语法错误或嵌套过深") from exc
    pending = [(root, 0)]
    count = 0
    while pending:
        value, depth = pending.pop()
        count += 1
        if count > 2000 or depth > 32:
            raise PluginError("最多支持 2000 个节点和 32 层嵌套")
        if isinstance(value, dict):
            pending.extend((v, depth + 1) for v in value.values())
        elif isinstance(value, list):
            pending.extend((v, depth + 1) for v in value)
        elif isinstance(value, float) and not math.isfinite(value):
            raise PluginError("数值超出范围")
        if count == 1 or count % 50 == 0:
            reporter.stream({"nodes": count})
            if params["slow"]:
                time.sleep(0.35)
    try:
        text = json.dumps(root, ensure_ascii=False, indent=2, allow_nan=False)
        if len(text.encode()) > 48000:
            raise PluginError("格式化结果过大")
    except UnicodeError as exc:
        raise PluginError("无效 Unicode") from exc
    return {"text": text, "nodes": count}


METHODS = {"inspect": inspect}
