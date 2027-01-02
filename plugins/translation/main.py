import json
import os
import unicodedata
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import Request, urlopen
from uuid import uuid4

from xl_tools_runtime import get_setting
from xl_tools_runtime.protocol import PluginError


ENDPOINT = "https://openspeech.bytedance.com/api/v3/machine_translation/matx_translate"
API_KEY_ENV = "AURIX_VOLCENGINE_API_KEY"
AZURE_ENDPOINT = "https://api.cognitive.microsofttranslator.com/translate"
TARGETS = {"auto", "zh", "en", "ja", "ko"}


def run(command_id, attachments, input, params, progress):
    return translate(
        command_id, attachments, input, params.get("service", "volcengine"), params.get("target", "auto"), progress,
    )


def on_action(command_id, attachments, input, params, action, reporter):
    if action["actionId"] != "translate":
        raise PluginError("未知的翻译动作。")
    fields = action["fields"]
    return translate(
        command_id, attachments, input, fields.get("service"), fields.get("target"), reporter.progress,
    )


def translate(command_id, attachments, query, service, target, progress):
    if command_id != "translate" or attachments or not query.strip():
        raise PluginError("请输入要翻译的文字。")
    return translate_text(query, service, target, progress)["translation"]


def translate_rpc(params, reporter):
    if not isinstance(params, dict) or not all(
        isinstance(params.get(field), str) for field in ("source", "target", "service")
    ):
        raise PluginError("翻译参数无效。")
    return translate_text(params["source"], params["service"], params["target"], reporter.progress)


def configured_services(_params, _reporter):
    services = []
    if get_setting("volcanoKey", os.environ.get(API_KEY_ENV, os.environ.get("XL_TOOLS_VOLCENGINE_API_KEY", ""))).strip():
        services.append({"value": "volcengine", "label": "火山引擎"})
    if get_setting("azureKey", os.environ.get("AURIX_AZURE_TRANSLATOR_KEY", "")).strip():
        services.append({"value": "azure", "label": "Azure Translator"})
    return services


METHODS = {"translate": translate_rpc, "configured_services": configured_services}


def translate_text(query, service, target, progress):
    if not query.strip():
        raise PluginError("请输入要翻译的文字。")
    if target not in TARGETS:
        raise PluginError("请选择受支持的目标语种。")

    if service == "volcengine":
        api_key = get_setting("volcanoKey", os.environ.get(API_KEY_ENV, os.environ.get("XL_TOOLS_VOLCENGINE_API_KEY", ""))).strip()
        if not api_key:
            raise PluginError("请在 AURIX 设置与工具中心填写火山引擎翻译 API Key。")
        progress("正在使用火山引擎翻译…")

        def request(language, source=None):
            result = request_translation(api_key, query, language, source_language=source)
            return result.get("translation"), result.get("detected_source_language")
    elif service == "azure":
        api_key = get_setting("azureKey", os.environ.get("AURIX_AZURE_TRANSLATOR_KEY", "")).strip()
        region = get_setting("azureRegion", os.environ.get("AURIX_AZURE_TRANSLATOR_REGION", "")).strip()
        if not api_key:
            raise PluginError("请在插件设置中填写 Azure Translator Key（旧配置名 AURIX_AZURE_TRANSLATOR_KEY）。")
        progress("正在使用 Azure Translator 翻译…")

        def request(language, source=None):
            return request_azure_translation(api_key, region, query, language, source_language=source)
    else:
        raise PluginError("请选择受支持的翻译服务。")

    if target != "auto":
        translation, detected = request(target)
        return {
            "translation": checked_translation(translation),
            "sourceLanguage": detected if isinstance(detected, str) and detected.strip() else None,
            "targetLanguage": target,
        }

    # Choose a likely target for the first request, then use the detected source language.
    has_han = any(
        unicodedata.name(char, "").startswith(("CJK UNIFIED IDEOGRAPH-", "CJK COMPATIBILITY IDEOGRAPH-"))
        for char in query
    )
    target = "en" if has_han else "zh"
    translation, detected = request(target)
    if not isinstance(detected, str) or not detected.strip():
        raise PluginError("翻译服务未能识别原文语种，请手动选择目标语种。")

    target_for_source = "en" if detected.lower().split("-", 1)[0] == "zh" else "zh"
    if target != target_for_source:
        translation, _ = request(target_for_source, detected)
    return {
        "translation": checked_translation(translation),
        "sourceLanguage": detected,
        "targetLanguage": target_for_source,
    }


def checked_translation(translation):
    if not isinstance(translation, str) or not translation.strip():
        raise PluginError("翻译服务响应中缺少译文。")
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


def request_azure_translation(api_key, region, query, target, *, source_language=None):
    params = {"api-version": "3.0", "to": "zh-Hans" if target == "zh" else target}
    if source_language:
        params["from"] = source_language
    request = Request(
        f"{AZURE_ENDPOINT}?{urlencode(params)}",
        data=json.dumps([{"Text": query}], ensure_ascii=False).encode("utf-8"),
        headers={"Content-Type": "application/json; charset=UTF-8"},
        method="POST",
    )
    request.add_unredirected_header("Ocp-Apim-Subscription-Key", api_key)
    if region:
        request.add_unredirected_header("Ocp-Apim-Subscription-Region", region)
    try:
        with urlopen(request, timeout=15) as response:
            result = json.load(response)
    except HTTPError as error:
        error.close()
        if error.code in (401, 403):
            raise PluginError("Azure Translator 鉴权失败，请检查密钥、资源区域和权限。") from error
        if error.code == 429:
            raise PluginError("Azure Translator 请求过于频繁，请稍后重试。") from error
        raise PluginError(f"Azure Translator 请求失败（HTTP {error.code}）。") from error
    except OSError as error:
        raise PluginError("无法连接 Azure Translator 或请求超时，请检查网络后重试。") from error
    except ValueError as error:
        raise PluginError("Azure Translator 返回了无法读取的响应。") from error

    try:
        item = result[0]
        return item["translations"][0]["text"], item.get("detectedLanguage", {}).get("language")
    except (IndexError, KeyError, TypeError, AttributeError) as error:
        raise PluginError("Azure Translator 响应中缺少译文。") from error
