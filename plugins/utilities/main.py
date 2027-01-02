import base64
import binascii
import colorsys
import json
import re
from datetime import datetime, timedelta, timezone
from decimal import Decimal, DecimalException
from urllib.parse import quote, unquote

from xl_tools_runtime.protocol import PluginError


UNITS = {
    symbol: (dimension, Decimal(factor))
    for dimension, ratios in {
        "length": {
            "mm": "0.001", "cm": "0.01", "m": "1", "km": "1000",
            "in": "0.0254", "ft": "0.3048", "yd": "0.9144", "mi": "1609.344",
        },
        "mass": {
            "mg": "0.001", "g": "1", "kg": "1000", "oz": "28.349523125",
            "lb": "453.59237", "t": "1000000",
        },
        "time": {"ms": "0.001", "s": "1", "min": "60", "h": "3600", "d": "86400"},
        "size": {
            "b": "1", "kb": "1000", "mb": "1000000", "gb": "1000000000",
            "kib": "1024", "mib": "1048576", "gib": "1073741824",
        },
    }.items()
    for symbol, factor in ratios.items()
}
TEMPERATURES = {"c", "f", "k"}
DEFAULT_TARGETS = {
    "mm": "in", "cm": "in", "m": "mi", "km": "mi", "in": "cm", "ft": "m", "yd": "m", "mi": "km",
    "mg": "g", "g": "kg", "kg": "lb", "oz": "g", "lb": "kg", "t": "kg",
    "ms": "s", "s": "min", "min": "s", "h": "min", "d": "h",
    "b": "kb", "kb": "mb", "mb": "gb", "gb": "mb", "kib": "mib", "mib": "gib", "gib": "mib",
    "c": "f", "f": "c", "k": "c",
}
UNIT_EXPRESSION = re.compile(
    r"([+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:e[+-]?[0-9]+)?)"
    r"(?:\s*(°?[a-z]{1,3}?)(?:\s*(?:to|->|→)\s*(°?[a-z]{1,3}))?)?",
    re.IGNORECASE | re.ASCII,
)
BASE_EXPRESSION = re.compile(
    r"([+-]?[0-9a-z]+)(?:\s+([0-9]{1,2}))?(?:\s+(?:to|->|→)\s+([0-9]{1,2}))?",
    re.IGNORECASE | re.ASCII,
)
DIGITS = "0123456789abcdefghijklmnopqrstuvwxyz"
EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)
JSON_TOKEN = re.compile(r'"(?:[^"\\]|\\.)*"|[{}\[\],:]|[^\s{}\[\],:]+')
RGB_COLOR = re.compile(r"rgb\(\s*([0-9]{1,3})\s*,\s*([0-9]{1,3})\s*,\s*([0-9]{1,3})\s*\)", re.IGNORECASE)
HSL_COLOR = re.compile(
    r"hsl\(\s*([0-9]{1,3}(?:\.[0-9]+)?)\s*,\s*([0-9]{1,3}(?:\.[0-9]+)?)%"
    r"\s*,\s*([0-9]{1,3}(?:\.[0-9]+)?)%\s*\)",
    re.IGNORECASE,
)


def convert_unit(payload, params):
    match = UNIT_EXPRESSION.fullmatch(payload)
    if not match:
        raise PluginError("请输入数值和单位，例如 10 km to mi。")
    number, source_symbol, target_symbol = match.groups()
    source_symbol = source_symbol or params.get("from")
    if not isinstance(source_symbol, str) or not source_symbol:
        raise PluginError("请选择源单位。")
    source = source_symbol.lower().removeprefix("°")
    target_symbol = target_symbol or params.get("to", DEFAULT_TARGETS.get(source))
    if not isinstance(target_symbol, str) or not target_symbol:
        raise PluginError("不支持该单位，请检查单位符号。")
    target = target_symbol.lower().removeprefix("°")
    try:
        value = Decimal(number)
        if not value.is_finite():
            raise PluginError("请输入有限数值。")
        if source in TEMPERATURES and target in TEMPERATURES:
            if source == "f":
                value = (value - 32) * 5 / 9
            elif source == "k":
                value -= Decimal("273.15")
            if target == "f":
                value = value * 9 / 5 + 32
            elif target == "k":
                value += Decimal("273.15")
        else:
            if source not in UNITS or target not in UNITS:
                raise PluginError("不支持该单位，请检查单位符号。")
            source_dimension, source_factor = UNITS[source]
            target_dimension, target_factor = UNITS[target]
            if source_dimension != target_dimension:
                raise PluginError("源单位和目标单位必须属于同一类别。")
            value = value * source_factor / target_factor
        result = format(value, ".12g") if value else "0"
        return f"{result} {target_symbol}"
    except DecimalException:
        raise PluginError("数值格式无效或超出转换范围。") from None


def convert_base(payload, params):
    match = BASE_EXPRESSION.fullmatch(payload)
    if not match:
        raise PluginError("请输入整数和进制，例如 ff 16 to 10。")
    literal, source, target = match.groups()
    digits = literal.lstrip("+-").lower()
    if len(digits) > 256:
        raise PluginError("进制转换最多支持 256 位数字。")
    def radix(value):
        if not isinstance(value, str) or not re.fullmatch(r"[0-9]{1,2}", value) or not 2 <= int(value) <= len(DIGITS):
            raise PluginError("源进制和目标进制必须在 2 到 36 之间。")
        return int(value)

    inferred = {"0b": "2", "0o": "8", "0x": "16"}.get(digits[:2], "10")
    source = radix(source or params.get("from", inferred))
    target = radix(target or params.get("to", "16" if source == 10 else "10"))
    try:
        value = int(literal, source)
    except ValueError:
        raise PluginError("数值包含源进制不支持的字符。") from None
    if not value:
        return "0"
    sign = "-" if value < 0 else ""
    value = abs(value)
    converted = []
    while value:
        value, remainder = divmod(value, target)
        converted.append(DIGITS[remainder])
    return sign + "".join(reversed(converted))


def convert_timestamp(payload, unit):
    if unit not in (None, "s", "ms"):
        raise PluginError("请选择秒或毫秒。")
    milliseconds = unit == "ms"
    try:
        if re.fullmatch(r"[+-]?[0-9]+", payload):
            value = int(payload)
            if unit is None:
                milliseconds = len(payload.lstrip("+-")) == 13 or abs(value) >= 100_000_000_000
            units = {"milliseconds" if milliseconds else "seconds": value}
            date = EPOCH + timedelta(**units)
            timespec = "milliseconds" if milliseconds else "seconds"
            return date.isoformat(timespec=timespec).replace("+00:00", "Z")
        if payload.endswith("z"):
            payload = payload[:-1] + "Z"
        date = datetime.fromisoformat(payload)
        if date.tzinfo is None:
            date = date.replace(tzinfo=timezone.utc)
        delta = date - EPOCH
        seconds = delta.days * 86400 + delta.seconds
        return str(seconds * 1000 + delta.microseconds // 1000 if milliseconds else seconds)
    except (OverflowError, ValueError):
        raise PluginError("请输入有效的 Unix 时间戳或 ISO 8601 日期时间。") from None


def transcode(text, is_url, operation):
    if operation not in ("encode", "decode"):
        raise PluginError("请选择编码或解码。")
    try:
        if operation == "encode":
            if is_url:
                return quote(text, safe="")
            return base64.b64encode(text.encode("utf-8")).decode("ascii")
        if is_url:
            if re.search(r"%(?![0-9a-fA-F]{2})", text):
                raise ValueError
            return unquote(text, errors="strict")
        return base64.b64decode(text.strip(), validate=True).decode("utf-8")
    except (ValueError, UnicodeError, binascii.Error):
        kind = "URL" if is_url else "Base64"
        raise PluginError(f"{kind} 编码无效，或解码结果不是 UTF-8 文本。") from None


def format_json(payload):
    def invalid_constant(_):
        raise ValueError

    try:
        json.loads(payload, parse_int=str, parse_float=str, parse_constant=invalid_constant)
    except json.JSONDecodeError as error:
        hint = {
            "Expecting property name enclosed in double quotes": "请检查属性名的双引号和逗号。",
            "Expecting ':' delimiter": "属性名后需要冒号。",
            "Expecting ',' delimiter": "请检查逗号或右括号是否缺失。",
            "Expecting value": "请检查是否缺少值或多写了逗号。",
            "Unterminated string starting at": "字符串缺少结束双引号。",
            "Extra data": "请只输入一个 JSON 值。",
        }.get(error.msg, "请检查括号、引号和逗号。")
        raise PluginError(f"JSON 格式无效（第 {error.lineno} 行第 {error.colno} 列）。{hint}") from None
    except (ValueError, RecursionError):
        raise PluginError("JSON 格式无效，请检查括号、引号和逗号。") from None

    # Validate first, then change only whitespace so duplicate keys and numeric precision survive.
    parts = []
    size = indent = 0
    previous = None
    for match in JSON_TOKEN.finditer(payload):
        token = match[0]
        if token in ("}", "]"):
            indent -= 1
        opening = previous in ("{", "[")
        closing = token in ("}", "]")
        if previous == "," or opening != closing:
            parts.append("\n" + "  " * indent)
            size += 1 + 2 * indent
        elif previous == ":":
            parts.append(" ")
            size += 1
        parts.append(token)
        size += len(token)
        if size > 256 * 1024:
            raise PluginError("格式化结果过长，请缩短 JSON。")
        if token in ("{", "["):
            indent += 1
        previous = token
    return "".join(parts)


def convert_color(payload):
    if re.fullmatch(r"#(?:[0-9a-f]{3}|[0-9a-f]{6})", payload, re.IGNORECASE | re.ASCII):
        hex_color = payload[1:]
        if len(hex_color) == 3:
            hex_color = "".join(ch * 2 for ch in hex_color)
        rgb = tuple(int(hex_color[index:index + 2], 16) for index in range(0, 6, 2))
    elif match := RGB_COLOR.fullmatch(payload):
        rgb = tuple(map(int, match.groups()))
        if any(channel > 255 for channel in rgb):
            raise PluginError("RGB 分量必须在 0 到 255 之间。")
    elif match := HSL_COLOR.fullmatch(payload):
        hue, saturation, lightness = map(float, match.groups())
        if hue > 360 or saturation > 100 or lightness > 100:
            raise PluginError("HSL 色相必须在 0 到 360 之间，饱和度和亮度必须在 0% 到 100% 之间。")
        channels = colorsys.hls_to_rgb(hue % 360 / 360, lightness / 100, saturation / 100)
        rgb = tuple(round(channel * 255) for channel in channels)
    else:
        raise PluginError("请输入 #RGB、#RRGGBB、rgb(r, g, b) 或 hsl(h, s%, l%)。")
    red, green, blue = rgb
    hue, lightness, saturation = colorsys.rgb_to_hls(*(channel / 255 for channel in rgb))
    return (
        f"#{red:02X}{green:02X}{blue:02X}  ·  rgb({red}, {green}, {blue})"
        f"  ·  hsl({round(hue * 360) % 360}, {saturation:.1%}, {lightness:.1%})"
    )


def run(command_id, attachments, input, params, progress):
    if attachments:
        return ""
    if len(input) > 64 * 1024:
        raise PluginError("输入过长，请缩短后再试。")
    payload = input.strip()
    match command_id:
        case "unit":
            return convert_unit(payload, params)
        case "base":
            return convert_base(payload, params)
        case "timestamp":
            return convert_timestamp(payload, params.get("unit"))
        case "base64" | "url":
            is_url = command_id == "url"
            return transcode(input, is_url, params.get("mode", "encode" if is_url else "decode"))
        case "json":
            return format_json(payload)
        case "color":
            return convert_color(payload)
    return ""
