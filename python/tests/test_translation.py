import importlib.util
import io
import json
from pathlib import Path
from types import SimpleNamespace
from unittest import TestCase, mock
from urllib.error import HTTPError
from urllib.parse import parse_qs, urlparse

from xl_tools_runtime.protocol import PluginError


entry = Path(__file__).resolve().parents[2] / "plugins" / "translation" / "main.py"
spec = importlib.util.spec_from_file_location("aurix_translation", entry)
translation = importlib.util.module_from_spec(spec)
spec.loader.exec_module(translation)


def response(payload):
    return io.BytesIO(json.dumps(payload).encode("utf-8"))


def volcengine(text, detected=None):
    return response({"code": 20000000, "data": {"translation_list": [
        {"translation": text, "detected_source_language": detected},
    ]}})


class TranslationTests(TestCase):
    def test_rpc_returns_languages_and_lists_only_configured_services(self):
        reporter = mock.Mock()
        settings = {"XL_TOOLS_VOLCENGINE_API_KEY": "fixture", "AURIX_AZURE_TRANSLATOR_KEY": ""}
        with mock.patch.dict(translation.os.environ, settings, clear=True), \
                mock.patch.object(translation, "urlopen", return_value=volcengine("hello", "zh")):
            self.assertEqual(
                translation.METHODS["configured_services"](None, reporter),
                [{"value": "volcengine", "label": "火山引擎"}],
            )
            self.assertEqual(
                translation.METHODS["translate"](
                    {"source": "你好", "target": "en", "service": "volcengine"}, reporter,
                ),
                {"translation": "hello", "sourceLanguage": "zh", "targetLanguage": "en"},
            )

        settings["AURIX_VOLCENGINE_API_KEY"] = ""
        settings["AURIX_AZURE_TRANSLATOR_KEY"] = "fixture"
        with mock.patch.dict(translation.os.environ, settings, clear=True):
            self.assertEqual(
                [choice["value"] for choice in translation.configured_services(None, reporter)],
                ["azure"],
            )

    def action(self, service, target, reporter=None):
        return translation.on_action(
            "translate", [], "Synthetic text", {}, {
                "panelId": "translation-test", "actionId": "translate",
                "fields": {"service": service, "target": target},
            }, reporter or SimpleNamespace(progress=lambda _: None),
        )

    def test_explicit_volcengine_target_is_sent_in_request_body(self):
        with mock.patch.dict(translation.os.environ, {"AURIX_VOLCENGINE_API_KEY": "fixture"}, clear=True), \
                mock.patch.object(translation, "urlopen", return_value=volcengine("合成译文")) as send:
            self.assertEqual(self.action("volcengine", "ja"), "合成译文")
        request = send.call_args.args[0]
        self.assertEqual(request.full_url, translation.ENDPOINT)
        self.assertEqual(json.loads(request.data), {"target_language": "ja", "text_list": ["Synthetic text"]})
        send.assert_called_once()

    def test_switching_to_azure_uses_azure_endpoint_language_and_headers(self):
        settings = {"AURIX_AZURE_TRANSLATOR_KEY": "fixture", "AURIX_AZURE_TRANSLATOR_REGION": "test-region"}
        azure_result = [{"translations": [{"text": "合成译文", "to": "zh-Hans"}]}]
        reporter = mock.Mock()
        with mock.patch.dict(translation.os.environ, settings, clear=True), \
                mock.patch.object(translation, "urlopen", return_value=response(azure_result)) as send:
            self.assertEqual(self.action("azure", "zh", reporter), "合成译文")
        request = send.call_args.args[0]
        url = urlparse(request.full_url)
        self.assertEqual(url.hostname, "api.cognitive.microsofttranslator.com")
        self.assertEqual(parse_qs(url.query), {"api-version": ["3.0"], "to": ["zh-Hans"]})
        self.assertEqual(json.loads(request.data), [{"Text": "Synthetic text"}])
        self.assertEqual(request.get_header("Ocp-apim-subscription-key"), "fixture")
        self.assertEqual(request.get_header("Ocp-apim-subscription-region"), "test-region")
        reporter.progress.assert_called_once_with("正在使用 Azure Translator 翻译…")

    def test_invoke_retries_automatic_translation_using_detected_language(self):
        settings = {"XL_TOOLS_VOLCENGINE_API_KEY": "fixture"}
        results = [volcengine("first", "ja"), volcengine("second")]
        with mock.patch.dict(translation.os.environ, settings, clear=True), \
                mock.patch.object(translation, "urlopen", side_effect=results) as send:
            self.assertEqual(translation.run("translate", [], "漢字", {}, lambda _: None), "second")
        bodies = [json.loads(call.args[0].data) for call in send.call_args_list]
        self.assertEqual([body["target_language"] for body in bodies], ["en", "zh"])
        self.assertEqual(bodies[1]["source_language"], "ja")

    def test_errors_surface_without_falling_back_to_a_different_service(self):
        with mock.patch.dict(translation.os.environ, {}, clear=True), \
                mock.patch.object(translation, "urlopen") as send:
            with self.assertRaisesRegex(PluginError, "AURIX_AZURE_TRANSLATOR_KEY"):
                self.action("azure", "ko")
            with self.assertRaisesRegex(PluginError, "目标语种"):
                self.action("azure", "invalid")
            send.assert_not_called()

        error = HTTPError(translation.AZURE_ENDPOINT, 403, "denied", None, io.BytesIO())
        with mock.patch.dict(translation.os.environ, {"AURIX_AZURE_TRANSLATOR_KEY": "fixture"}, clear=True), \
                mock.patch.object(translation, "urlopen", side_effect=error) as send:
            with self.assertRaisesRegex(PluginError, "鉴权失败"):
                self.action("azure", "en")
            send.assert_called_once()
