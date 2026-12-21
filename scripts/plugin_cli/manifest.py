"""Static checks shared by directory previews and archived payloads."""

import ast
import json
import math
import re
import sys
import tomllib
from pathlib import Path, PurePosixPath
from urllib.parse import urlsplit

from jsonschema import Draft202012Validator
from pydantic_core import SchemaError, SchemaValidator
from semver import Version

ROOT = Path(__file__).resolve().parents[2]
SCHEMA = json.loads((ROOT / "docs/plugin.schema.json").read_bytes())
VALIDATOR = Draft202012Validator(SCHEMA)
RESERVED = {item["id"] for item in json.loads((ROOT / "plugins/bundled.json").read_bytes())}
APP = Version.parse(tomllib.loads((ROOT / "Cargo.toml").read_text("utf-8"))["package"]["version"])


def unique_object(items):
    obj = {}
    for key, value in items:
        if key in obj:
            raise ValueError(f"JSON 重名字段 {key}")
        obj[key] = value
    return obj


def decode(data, name):
    try:
        return json.loads(
            data.decode("utf-8"), object_pairs_hook=unique_object, parse_constant=finite, parse_float=finite
        )
    except (ValueError, RecursionError) as error:
        raise ValueError(f"{name} 无效 JSON，{error}") from error


def finite(text):
    value = float(text)
    if not math.isfinite(value):
        raise ValueError("数值必须有限")
    return value


def check_id(name):
    if not re.fullmatch(SCHEMA["properties"]["id"]["pattern"], name) or name in RESERVED:
        raise ValueError(f"id 无效或已由内置插件保留 {name}")


def check_settings(fields):
    keys, names = set(), set()
    for i, field in enumerate(fields):
        key, kind, env = field["key"].lower(), field["type"], field.get("env")
        if key in keys:
            raise ValueError(f"settings[{i}].key 重复")
        keys.add(key)
        if env and (
            env in names
            or env.startswith("PYTHON")
            or env in {"PATH", "TEMP", "TMP", "SYSTEMROOT", "WINDIR", "COMSPEC"}
        ):
            raise ValueError(f"settings[{i}].env 重复或保留")
        names.add(env)
        options = [o["value"] for o in field.get("options", [])]
        if len(set(options)) != len(options):
            raise ValueError(f"settings[{i}].options 重复")
        if ("min" in field or "max" in field) and (
            kind != "number" or field.get("min", -float("inf")) > field.get("max", float("inf"))
        ):
            raise ValueError(f"settings[{i}] 数值范围无效")
        if "maxLength" in field and kind not in ("string", "secret", "textarea"):
            raise ValueError(f"settings[{i}].maxLength 仅适用于文本")
        if "default" not in field:
            continue
        value = field["default"]
        match kind:
            case "select":
                valid = value in options
            case "multiselect":
                valid = (
                    isinstance(value, list)
                    and all(v in options for v in value)
                    and len(set(value)) == len(value)
                    and (value or not field.get("required"))
                )
            case "number":
                valid = type(value) in (float, int) and field.get("min", value) <= value <= field.get(
                    "max", value
                )
            case "boolean":
                valid = isinstance(value, bool)
            case _:
                valid = (
                    isinstance(value, str)
                    and "\0" not in value
                    and len(value) <= field.get("maxLength", sys.maxsize)
                    and (kind == "textarea" or not re.search(r"[\r\n]", value))
                    and (value.strip() or not field.get("required"))
                )
        if not valid:
            raise ValueError(f"settings[{i}].default 无效")


def manifest(data):
    doc = decode(data, "plugin.json")
    if not isinstance(doc, dict):
        raise ValueError("plugin.json 必须是对象")  # noqa: TRY004
    backend, frontend = doc.get("backend"), doc.get("frontend")
    web = isinstance(frontend, dict) and frontend.get("kind") == "webview"
    if web and "style" in frontend and frontend["style"] not in ("default", "minimal", "custom"):
        raise ValueError("frontend.style 仅支持 default、minimal 或 custom")
    error = next(VALIDATOR.iter_errors(doc), None)
    if error:
        raise ValueError(f"plugin.json {error.json_path} 不符合清单规则 {error.validator}")
    check_id(doc["id"])
    if web:
        if frontend.get("methods") and (not backend or backend["runtime"] != "python"):
            raise ValueError("frontend.methods 需要 Python 后端")
    elif not backend or backend["runtime"] != "python" or (frontend and frontend["kind"] == "native_rust"):
        raise ValueError("仅支持 Python 或独立 WebView")
    for key in ("version", "minAppVersion"):
        if key in doc:
            version = Version.parse(doc[key])
            if max(version.major, version.minor, version.patch) >= 2**64:
                raise ValueError(f"{key} 超出 SemVer 范围")
            if key == "minAppVersion" and version > APP:
                raise ValueError(f"minAppVersion 高于当前宿主 {APP}")
    if "homepage" in doc and not urlsplit(doc["homepage"]).hostname:
        raise ValueError("homepage 缺少主机名")
    windows = set()
    for i, window in enumerate(doc.get("windows", [])):
        if window["id"] in windows or not re.fullmatch(r"[A-Za-z0-9_-]+", window["id"]):
            raise ValueError(f"windows[{i}].id 无效或重复")
        windows.add(window["id"])
    ids = set()
    for i, cmd in enumerate(doc["commands"]):
        if windows and cmd["window"] not in windows:
            raise ValueError(f"commands[{i}].window 找不到窗口")
        if cmd["id"] in ids:
            raise ValueError(f"commands[{i}].id 重复")
        ids.add(cmd["id"])
        if "quickTool" in cmd:
            raise ValueError(f"commands[{i}].quickTool 需要内置原生界面")
        rules = cmd.get("match", {})
        if "query" in rules:
            try:
                SchemaValidator({"type": "str", "pattern": rules["query"]})
            except SchemaError as error:
                raise ValueError(f"commands[{i}].match.query 无效 Rust 正则，{error}") from error
        attachments = rules.get("attachments", {})
        if any("/" in ext or "\\" in ext or ext.strip() != ext for ext in attachments.get("extensions", [])):
            raise ValueError(f"commands[{i}].match.attachments.extensions 包含路径或空白")
        if attachments.get("min", 0) > attachments.get("max", sys.maxsize):
            raise ValueError(f"commands[{i}].match.attachments.max 小于 min")
    for cap in doc.get("capabilities", []):
        if cap["command"] not in ids:
            raise ValueError("capabilities.command 找不到命令")
    check_settings(doc.get("settings", []))
    return doc


def check_python(files, entry, dependencies):
    """Inspect imports without importing the submitted code."""
    base = PurePosixPath(entry).parent
    modules = set()
    for name in files:
        path = PurePosixPath(name)
        if path.suffix.lower() == ".py" and path.is_relative_to(base):
            modules.add(path.relative_to(base).with_suffix("").parts[0])
    allowed = dependencies | modules | sys.stdlib_module_names | {"xl_tools_runtime"}
    for name, data in files.items():
        if not name.lower().endswith(".py"):
            continue
        try:
            tree = ast.parse(data, filename=name)
            compile(tree, name, "exec")
        except SyntaxError as error:
            raise ValueError(f"{name} 第 {error.lineno} 行 Python 语法错误，{error.msg}") from error
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                imports = [alias.name for alias in node.names]
            elif isinstance(node, ast.ImportFrom) and not node.level:
                imports = [node.module]
            elif isinstance(node, ast.Call) and (
                isinstance(node.func, ast.Name)
                and node.func.id == "__import__"
                or isinstance(node.func, ast.Attribute)
                and node.func.attr == "import_module"
            ):
                if (
                    not node.args
                    or not isinstance(node.args[0], ast.Constant)
                    or not isinstance(node.args[0].value, str)
                ):
                    raise ValueError(f"{name} 第 {node.lineno} 行无法静态确定动态导入")
                imports = [node.args[0].value]
            else:
                continue
            for module in imports:
                if module.split(".")[0] not in allowed:
                    raise ValueError(
                        f"{name} 第 {node.lineno} 行缺少 {module}，请声明本地 resources，或锁定第三方依赖"
                    )
