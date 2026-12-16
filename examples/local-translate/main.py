"""Offline protocol example. Echo the input without contacting a service."""

from time import sleep

from xl_tools_runtime import get_setting
from xl_tools_runtime.protocol import PluginError


def run(command_id, attachments, query, progress):
    progress("正在本地处理")
    return get_setting("prefix", "本地") + " · " + query.removeprefix("/local ")


def local_echo(params, reporter):
    source = params["source"]
    if not source.strip():
        raise PluginError("请输入要翻译的文字。")
    reporter.progress("本地模拟翻译")
    reporter.stream({"sourceLanguage": params["sourceLanguage"], "targetLanguage": params["targetLanguage"]})
    # Edit the OCR text during this delay to exercise host cancellation.
    sleep(get_setting("delay", 0))
    return {"translation": get_setting("prefix", "本地") + " · " + source}


METHODS = {"local_echo": local_echo}
