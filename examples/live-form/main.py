from xl_tools_runtime import get_setting
from xl_tools_runtime.protocol import PluginError


FRUITS = ("apple", "apricot", "banana", "grape", "mango", "orange", "pear")
CHANGE = {"actionId": "filter", "debounceMs": 250}


def panel(query="", case=None):
    if case is None:
        case = "sensitive" if get_setting("caseSensitive", False) else "insensitive"
    needle = query if case == "sensitive" else query.casefold()
    matches = [fruit for fruit in FRUITS if needle in fruit]
    return {
        "title": "实时筛选示例",
        "controls": [{
            "type": "card", "id": "card", "padding": 12, "gap": 8,
            "children": [
                {"type": "row", "id": "fields", "gap": 8, "children": [
                    {"type": "column", "id": "column-query", "weight": 2, "children": [
                        {"type": "input", "id": "query", "label": "关键词", "value": query, "onChange": CHANGE},
                    ]},
                    {"type": "column", "id": "column-case", "children": [
                        {"type": "select", "id": "case", "label": "大小写", "value": case, "onChange": CHANGE,
                         "options": [{"value": "insensitive", "label": "忽略"}, {"value": "sensitive", "label": "区分"}]},
                    ]},
                ]},
                {"type": "scrollArea", "id": "results", "children": [
                    {"type": "text", "id": "matches", "tone": "accent", "monospace": True,
                     "spans": [{"text": " · ".join(matches) or "无匹配项"}]},
                ]},
            ],
        }],
        "actions": [{"id": "reset", "label": "重置"}],
    }


def run_panel(_command, _attachments, _input, _params, reporter):
    reporter.view(panel())


def on_action(_command, _attachments, _input, _params, action, reporter):
    if action["actionId"] == "reset":
        reporter.view(panel())
    elif action["actionId"] == "filter":
        fields = action["fields"]
        reporter.view(panel(fields.get("query", ""), fields.get("case", "insensitive")))
    else:
        raise PluginError("未知筛选动作。")
