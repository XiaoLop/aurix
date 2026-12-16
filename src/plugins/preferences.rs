use super::*;
use serde_json::Value;

pub const PERMISSIONS: &[&str] = &[
    "network",
    "clipboard.read",
    "clipboard.write",
    "files.read",
    "files.write",
    "storage",
    "notification",
    "window",
];

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Type {
    String,
    Textarea,
    Boolean,
    Number,
    Select,
    Multiselect,
    Secret,
}

#[derive(Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Field {
    pub key: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: Type,
    #[serde(default)]
    pub required: bool,
    pub default: Option<Value>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub max_length: Option<usize>,
    #[serde(default)]
    pub options: Vec<Choice>,
    pub env: Option<String>,
}
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Choice {
    pub label: String,
    pub value: String,
}

impl Field {
    pub fn check(&self, v: &Value) -> Result<(), String> {
        let option = |v: &Value| self.options.iter().any(|o| v == &o.value);
        let valid = match self.kind {
            Type::Boolean => v.is_boolean(),
            Type::Number => v.as_f64().is_some_and(|n| {
                n.is_finite() && self.min.is_none_or(|x| n >= x) && self.max.is_none_or(|x| n <= x)
            }),
            Type::String | Type::Textarea | Type::Secret => v.as_str().is_some_and(|s| {
                !s.contains('\0')
                    && (!self.required || !s.trim().is_empty())
                    && self.max_length.is_none_or(|n| s.chars().count() <= n)
                    && (self.kind == Type::Textarea || !s.contains(['\n', '\r']))
                    && (self.kind != Type::Secret || s.len() <= 2560)
            }),
            Type::Select => option(v),
            Type::Multiselect => v.as_array().is_some_and(|items| {
                (!self.required || !items.is_empty())
                    && items
                        .iter()
                        .enumerate()
                        .all(|(i, x)| option(x) && !items[..i].contains(x))
            }),
        };
        if valid {
            Ok(())
        } else {
            Err(format!("{} 的值不符合类型、选项或范围要求。", self.label))
        }
    }
}

pub(super) fn validate(fields: &[Field], permissions: &[String]) -> Result<(), String> {
    let mut keys = HashSet::new();
    let mut names = HashSet::new();
    for (i, p) in permissions.iter().enumerate() {
        if !PERMISSIONS.contains(&p.as_str()) || permissions[..i].contains(p) {
            return Err(format!("permissions[{i}]: 未知或重复权限"));
        }
    }
    for (i, f) in fields.iter().enumerate() {
        let error = |msg: &str| format!("settings[{i}].{msg}");
        if !valid_id(&f.key) || f.key.len() > 64 || !keys.insert(f.key.to_ascii_lowercase()) {
            return Err(error("key: 无效或重复"));
        }
        if f.label.trim().is_empty() {
            return Err(error("label: 不能为空"));
        }
        if f.min.zip(f.max).is_some_and(|(a, b)| a > b)
            || ((f.min.is_some() || f.max.is_some()) && f.kind != Type::Number)
        {
            return Err(error("min/max: 数值范围无效"));
        }
        if f.max_length.is_some()
            && (!matches!(f.kind, Type::String | Type::Textarea | Type::Secret)
                || f.max_length == Some(0))
        {
            return Err(error("maxLength: 无效长度"));
        }
        if matches!(f.kind, Type::Select | Type::Multiselect) == f.options.is_empty()
            || f.options.iter().enumerate().any(|(i, o)| {
                o.label.trim().is_empty()
                    || o.value.trim().is_empty()
                    || f.options[..i].iter().any(|a| a.value == o.value)
            })
        {
            return Err(error("options: 缺少、重复或不适用的选项"));
        }
        if let Some(v) = &f.default {
            if f.kind == Type::Secret || f.check(v).is_err() {
                return Err(error("default: 无效默认值或密钥默认值"));
            }
        }
        if let Some(name) = &f.env {
            if !name.starts_with(|c: char| c.is_ascii_uppercase())
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                || !names.insert(name)
                || name.starts_with("PYTHON")
                || matches!(
                    name.as_str(),
                    "PATH" | "SYSTEMROOT" | "TEMP" | "TMP" | "WINDIR" | "COMSPEC"
                )
            {
                return Err(error("env: 请使用唯一的业务环境变量名"));
            }
        }
    }
    Ok(())
}

#[test]
fn a3_field_rules() {
    let parse = |s: &str| serde_json::from_str::<Vec<Field>>(s).unwrap();
    let fields = parse(
        r#"[{"key":"b","type":"boolean","label":"开关","required":true,"default":false},{"key":"n","type":"number","label":"数量","required":true,"default":0,"min":0,"max":4},{"key":"tags","label":"标签","type":"multiselect","options":[{"label":"一","value":"one"}]}]"#,
    );
    validate(&fields, &[]).unwrap();
    assert!(fields[1].check(&Value::from(5)).is_err());
    assert!(fields[2].check(&serde_json::json!(["one", "one"])).is_err());
    assert!(
        validate(
            &parse(r#"[{"type":"secret","key":"x","label":"X","default":"bad"}]"#),
            &[]
        )
        .is_err()
    );
    assert!(validate(&fields, &["unknown".into()]).is_err());
}
