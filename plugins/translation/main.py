import json
import os
import unicodedata
from urllib.error import HTTPError
from urllib.request import Request, urlopen
from uuid import uuid4

from xl_tools_runtime.protocol import PluginError


ENDPOINT = "https://openspeech.bytedance.com/api/v3/machine_translation/matx_translate"
API_KEY_ENV = "AURIX_VOLCENGINE_API_KEY"


def run(command_id, attachments, query, progress):
    if command_id != "translate" or attachments or not query.strip():
        raise PluginError("请输入要翻译的文字。")

    api_key = os.environ.get(API_KEY_ENV, os.environ.get("XL_TOOLS_VOLCENGINE_API_KEY", "")).strip()
    if not api_key:
        raise PluginError(f"请在项目根目录或 AURIX 安装目录的 .env 中设置 {API_KEY_ENV}。")

    # Choose a likely target for the first request, then use the detected source language.
    has_han = any(
        unicodedata.name(char, "").startswith(("CJK UNIFIED IDEOGRAPH-", "CJK COMPATIBILITY IDEOGRAPH-"))
        for char in query
    )
    target = "en" if has_han else "zh"
    progress("正在使用火山引擎翻译…")
    result = request_translation(api_key, query, target)
    detected = result.get("detected_source_language")
    if not isinstance(detected, str) or not detected.strip():
        raise PluginError("火山引擎未能识别原文语种。")

    target_for_source = "en" if detected.lower().split("-", 1)[0] == "zh" else "zh"
    if target != target_for_source:
        result = request_translation(api_key, query, target_for_source, source_language=detected)

    translation = result.get("translation")
    if not isinstance(translation, str) or not translation.strip():
        raise PluginError("火山引擎响应中缺少译文。")
    return translation


def request_translation(api_key, query, target, *, source_language=None):
    body = {
        "target_language": target,
        "text_list": [query],
    }
    if source_language is not None:
        body["source_language"] = source_language
    request = Request(
        ENDPOINT,
        data=json.dumps(body, ensure_ascii=False).encode("utf-8"),
        headers={
            "Content-Type": "application/json",
            "X-Api-Resource-Id": "volc.speech.mt",
            "X-Api-Request-Id": str(uuid4()),
        },
        method="POST",
    )
    request.add_unredirected_header("X-Api-Key", api_key)

    try:
        with urlopen(request, timeout=15) as response:
            result = json.load(response)
    except HTTPError as error:
        with error:
            if error.code in (401, 403):
                raise PluginError("火山引擎鉴权失败，请检查 API 密钥和机器翻译权限。") from error
            if error.code == 429:
                raise PluginError("火山引擎请求过于频繁，请稍后重试。") from error
            try:
                result = json.load(error)
            except (ValueError, OSError):
                raise PluginError(f"火山引擎请求失败（HTTP {error.code}）。") from error
    except OSError as error:
        raise PluginError("无法连接火山引擎或请求超时，请检查网络后重试。") from error
    except ValueError as error:
        raise PluginError("火山引擎返回了无法读取的响应。") from error

    code = result.get("code") if isinstance(result, dict) else None
    if code == 45000130:
        raise PluginError("原文超过火山引擎的长度限制，请分段翻译。")
    if code != 20000000:
        detail = f"（错误码 {code}）" if isinstance(code, int) else ""
        raise PluginError(f"火山引擎翻译失败{detail}。")

    try:
        item = result["data"]["translation_list"][0]
    except (IndexError, KeyError, TypeError) as error:
        raise PluginError("火山引擎响应中缺少译文。") from error
    if not isinstance(item, dict):
        raise PluginError("火山引擎响应中缺少译文。")
    return item
