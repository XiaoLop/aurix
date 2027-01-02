//! A single local classification per input. Only the finite feature key is persisted.
use std::sync::LazyLock;

use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde::Deserialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feature {
    Number,
    Timestamp,
    Expression,
    Color,
    Json,
    Url,
    UnitExpression,
    BaseExpression,
    Base64,
    English,
    Chinese,
    Text,
}

impl Feature {
    /// Callers skip empty queries. A timestamp has its own bucket even if all digits.
    pub fn matches(self, declared: Self) -> bool {
        self == declared || declared == Self::Text
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Timestamp => "timestamp",
            Self::Expression => "expression",
            Self::Color => "color",
            Self::Json => "json",
            Self::Url => "url",
            Self::UnitExpression => "unit_expression",
            Self::BaseExpression => "base_expression",
            Self::Base64 => "base64",
            Self::English => "english",
            Self::Chinese => "chinese",
            Self::Text => "text",
        }
    }
}

pub fn language(input: &str) -> Feature {
    let mut latin = false;
    for c in input.chars() {
        if matches!(c, '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{2FA1F}' | '\u{30000}'..='\u{323AF}')
        {
            return Feature::Chinese;
        }
        latin |= c.is_ascii_alphabetic() || matches!(c, 'Ａ'..='Ｚ' | 'ａ'..='ｚ');
    }
    if latin {
        Feature::English
    } else {
        Feature::Text
    }
}

pub fn classify(input: &str) -> Feature {
    use Feature::*;
    let s = input.trim();
    if s.is_empty() || s.len() > 64 * 1024 {
        return language(s);
    }
    // JSON scalars that are numbers belong to the numeric tools, never the formatter.
    if (s.starts_with(['{', '[', '"']) || matches!(s, "true" | "false" | "null"))
        && serde_json::from_str::<serde::de::IgnoredAny>(s).is_ok()
    {
        return Json;
    }
    if crate::files::web_url(s).is_some() {
        return Url;
    }
    if color(s) {
        return Color;
    }
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if matches!(digits.len(), 10 | 13) && digits.bytes().all(|b| b.is_ascii_digit()) {
        return Timestamp;
    }
    if s.as_bytes().get(4) == Some(&b'-') && s.as_bytes().get(7) == Some(&b'-') && iso_date(s) {
        return Timestamp;
    }
    if DECIMAL
        .find(digits)
        .is_some_and(|m| m.end() == digits.len())
    {
        return Number;
    }
    if unit_expression(s) {
        return UnitExpression;
    }
    if base_expression(s) {
        return BaseExpression;
    }
    if expression(s) {
        return Expression;
    }
    if s.len().is_multiple_of(4)
        && s.is_ascii()
        && let Ok(bytes) = STANDARD.decode(s)
        && let Ok(text) = std::str::from_utf8(&bytes)
        && text.chars().all(|c| !c.is_control() || c.is_whitespace())
    {
        return Base64;
    }
    language(s)
}

fn color(s: &str) -> bool {
    if let Some(hex) = s.strip_prefix('#') {
        return matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit());
    }
    static RGB: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)^rgb\(\s*([0-9]{1,3})\s*,\s*([0-9]{1,3})\s*,\s*([0-9]{1,3})\s*\)$")
            .unwrap()
    });
    static HSL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)^hsl\(\s*([0-9]{1,3}(?:\.[0-9]+)?)\s*,\s*([0-9]{1,3}(?:\.[0-9]+)?)%\s*,\s*([0-9]{1,3}(?:\.[0-9]+)?)%\s*\)$",
    ).unwrap()
    });
    if !s.ends_with(')') {
        return false;
    }
    if let Some(rgb) = RGB.captures(s) {
        return (1..=3).all(|i| rgb[i].parse::<u8>().is_ok());
    }
    HSL.captures(s).is_some_and(|hsl| {
        [360., 100., 100.]
            .into_iter()
            .enumerate()
            .all(|(i, limit)| {
                hsl[i + 1]
                    .parse::<f64>()
                    .is_ok_and(|channel| channel <= limit)
            })
    })
}

fn iso_date(s: &str) -> bool {
    static ISO: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(concat!(
            r"^([0-9]{4})-(0[1-9]|1[0-2])-([0-3][0-9])",
            r"(?:[Tt ](?:[01][0-9]|2[0-3]):[0-5][0-9](?::[0-5][0-9](?:[.,][0-9]+)?)?",
            r"(?:[Zz]|[+-](?:[01][0-9]|2[0-3]):?[0-5][0-9])?)?$",
        ))
        .unwrap()
    });
    let Some(date) = ISO.captures(s) else {
        return false;
    };
    let year = date[1].parse::<u32>().unwrap();
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match &date[2] {
        "02" if leap => 29,
        "02" => 28,
        "04" | "06" | "09" | "11" => 30,
        _ => 31,
    };
    year != 0 && (1..=days).contains(&date[3].parse::<u32>().unwrap())
}

// Match a number at the current cursor, including decimal and exponent notation.
static DECIMAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?").unwrap());

fn unit_expression(s: &str) -> bool {
    static UNITS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i-u)^\s*(°?[a-z]{1,3}?)(?:\s*(?:to|->|→)\s*(°?[a-z]{1,3}))?$").unwrap()
    });
    fn dimension(unit: &str) -> Option<u8> {
        Some(match unit.to_ascii_lowercase().as_str() {
            "mm" | "cm" | "m" | "km" | "in" | "ft" | "yd" | "mi" => 0,
            "mg" | "g" | "kg" | "oz" | "lb" | "t" => 1,
            "ms" | "s" | "min" | "h" | "d" => 2,
            "b" | "kb" | "mb" | "gb" | "kib" | "mib" | "gib" => 3,
            "c" | "f" | "k" | "°c" | "°f" | "°k" => 4,
            _ => return None,
        })
    }
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    let Some(number) = DECIMAL.find(digits) else {
        return false;
    };
    let Some(units) = UNITS.captures(&digits[number.end()..]) else {
        return false;
    };
    let Some(source) = dimension(&units[1]) else {
        return false;
    };
    units
        .get(2)
        .is_none_or(|target| dimension(target.as_str()) == Some(source))
}

fn base_expression(s: &str) -> bool {
    static BASE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i-u)^[+-]?([0-9a-z]{1,256})(?:\s+([0-9]{1,2}))?(?:\s+(?:to|->|→)\s+([0-9]{1,2}))?$",
        )
        .unwrap()
    });
    if !s.contains(char::is_whitespace) && !s.trim_start_matches(['+', '-']).starts_with('0') {
        return false;
    }
    let Some(parts) = BASE.captures(s) else {
        return false;
    };
    let literal = parts[1].to_ascii_lowercase();
    let inferred = match literal.get(..2) {
        Some("0x") => 16,
        Some("0o") => 8,
        Some("0b") => 2,
        _ => 10,
    };
    let source = parts
        .get(2)
        .map_or(inferred, |m| m.as_str().parse::<u32>().unwrap());
    let target = parts
        .get(3)
        .map_or(10, |m| m.as_str().parse::<u32>().unwrap());
    if !(2..=36).contains(&source) || !(2..=36).contains(&target) {
        return false;
    }
    // Do not treat e.g. "report 32" as a request to convert a radix-32 literal.
    if parts.get(3).is_none()
        && inferred == 10
        && (parts.get(2).is_none()
            || !literal.bytes().all(|b| b.is_ascii_hexdigit())
            || !literal.bytes().any(|b| b.is_ascii_alphabetic()))
    {
        return false;
    }
    let digits = if source == inferred && inferred != 10 {
        &literal[2..]
    } else {
        &literal
    };
    !digits.is_empty() && digits.chars().all(|c| c.is_digit(source))
}

// Validate the calculator's number/operator sequence without evaluating it or
// invoking Python. An explicit '=' also permits a single constant.
fn expression(s: &str) -> bool {
    let normalized: String;
    let s = if s.is_ascii() {
        s
    } else {
        normalized = s
            .chars()
            .map(|c| match c {
                '０'..='９'
                | '．'
                | '（'
                | '）'
                | '＋'
                | '－'
                | '＊'
                | '／'
                | '％'
                | '＾'
                | '＝'
                | 'Ｅ'
                | 'ｅ' => char::from_u32(c as u32 - 0xfee0).unwrap(),
                '×' => '*',
                '÷' => '/',
                '−' => '-',
                _ => c,
            })
            .collect();
        &normalized
    };
    let mut rest = s.strip_prefix('=').unwrap_or(s).trim_start();
    let mut has_operation = s.starts_with('=');
    let mut need_value = true;
    let mut depth = 0;
    while let Some(&byte) = rest.as_bytes().first() {
        let mut consumed = 1;
        match byte {
            b'(' if need_value => depth += 1,
            b')' if !need_value && depth > 0 => depth -= 1,
            b'+' | b'-' if need_value => has_operation = true,
            b'+' | b'-' | b'*' | b'/' | b'%' | b'^' if !need_value => {
                if rest.starts_with("**") {
                    consumed = 2;
                }
                need_value = true;
                has_operation = true;
            }
            b'0'..=b'9' | b'.' if need_value => {
                let Some(number) = DECIMAL.find(rest) else {
                    return false;
                };
                let n = number.as_str();
                if n.starts_with('0')
                    && n.bytes().all(|b| b.is_ascii_digit())
                    && n.bytes().any(|b| b != b'0')
                {
                    return false;
                }
                consumed = number.end();
                need_value = false;
            }
            _ => return false,
        }
        rest = rest[consumed..].trim_start();
    }
    has_operation && !need_value && depth == 0
}

#[cfg(test)]
mod tests {
    use super::{Feature, Feature::*, classify};

    #[test]
    fn classifies_typed_or_pasted_content_and_serializes_only_declared_categories() {
        for (input, expected) in [
            ("1000", Number),
            (" -1.2e-2 ", Number),
            ("+3", Number),
            ("1700000000", Timestamp),
            ("1700000000123", Timestamp),
            ("2024-02-29T08:30:00.051+08:00", Timestamp),
            ("2023-11-14", Timestamp),
            ("#ff0000", Color),
            ("#F0a", Color),
            ("rgb(0, 0, 255)", Color),
            ("HSL(0, 50.0%, 100%)", Color),
            (r#"{"a":1}"#, Json),
            ("[1, false, null]", Json),
            ("100+200", Expression),
            ("(１＋２)×－３÷.５", Expression),
            ("=42", Expression),
            ("2**3^2", Expression),
            ("-1.2e-2 + 3.0 % 4", Expression),
            ("1/0", Expression),
            ("https://example.com/a?x=1", Url),
            ("www.example.org", Url),
            ("10 km", UnitExpression),
            ("10km", UnitExpression),
            ("10km to mi", UnitExpression),
            ("-4°C→°F", UnitExpression),
            (".5e2kg -> g", UnitExpression),
            ("ff 16 to 10", BaseExpression),
            ("ff 16", BaseExpression),
            ("0xff to 2", BaseExpression),
            ("0xff", BaseExpression),
            ("-0o7", BaseExpression),
            ("1000 to 16", BaseExpression),
            ("aGVsbG8=", Base64),
            ("5L2g5aW9", Base64),
            ("report", English),
            ("微信", Chinese),
            ("翻译", Chinese),
            ("?", Text),
        ] {
            assert_eq!(classify(input), expected, "{input}");
            assert!(expected.matches(Text));
            let decoded = serde_json::from_value::<Feature>(expected.key().into()).unwrap();
            assert_eq!(decoded, expected);
        }
        assert!(!Timestamp.matches(Number));
        assert!(!Number.matches(Timestamp));
    }

    #[test]
    fn rejects_incomplete_or_ambiguous_strong_matches() {
        for (input, invalid) in [
            ("#12", Color),
            ("#abcdefg", Color),
            ("rgb(256,0,0)", Color),
            ("hsl(361,50%,100%)", Color),
            ("hsl(60,100.2%,0%)", Color),
            (r#"{"a":1,}"#, Json),
            ("[1 2]", Json),
            ("1000", Json),
            ("17000000000", Timestamp),
            ("2023-02-29", Timestamp),
            ("2020-01-01T24:00:00Z", Timestamp),
            ("1+", Expression),
            ("2(3)", Expression),
            ("1 + ()", Expression),
            ("e", Expression),
            ("1..2", Expression),
            ("http://", Url),
            ("10 km to kg", UnitExpression),
            ("10 project", UnitExpression),
            ("hello 32", BaseExpression),
            ("0xgg", BaseExpression),
            ("00 1 to 10", BaseExpression),
            ("123 2 to 10", BaseExpression),
            ("123 10 to 37", BaseExpression),
            ("abcd", Base64),
            ("aGVsbG8", Base64),
            ("////", Base64),
        ] {
            assert_ne!(classify(input), invalid, "{input}");
        }
    }
}
