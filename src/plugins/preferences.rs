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

use super::vault::Credential;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Saved {
    source: String,
    values: BTreeMap<String, Value>,
    secrets: BTreeMap<String, String>,
    grants: BTreeSet<String>,
    mappings: BTreeMap<String, String>,
    migrated: bool,
}

#[derive(Default, Clone, PartialEq)]
pub struct State {
    path: PathBuf,
    source: String,
    saved: Saved,
    pub error: Option<String>,
}

#[derive(Clone, Default)]
pub struct Draft {
    pub values: BTreeMap<String, Value>,
    pub edits: BTreeMap<String, String>,
    pub clear: BTreeSet<String>,
    pub grants: BTreeSet<String>,
    pub mappings: BTreeMap<String, String>,
    pub reset: bool,
    pub migrate: bool,
}

#[derive(Default, PartialEq, Eq, Clone, Serialize)]
pub(super) struct Payload {
    pub settings: BTreeMap<String, Value>,
    pub environment: BTreeMap<String, String>,
    #[serde(skip)]
    pub sensitive: Vec<String>,
}
impl Payload {
    pub fn redact(&self, text: &str) -> String {
        self.sensitive
            .iter()
            .filter(|s| !s.is_empty())
            .fold(text.to_owned(), |s, key| s.replace(key, "[密钥已隐藏]"))
    }
}

impl State {
    pub(super) fn load(m: &Manifest, source: Source, dir: &Path, data: Option<&Path>) -> Self {
        let source = if source == Source::BuiltIn {
            "builtin".to_owned()
        } else {
            format!("{source:?}:{}", dir.display())
        };
        let mut state = Self {
            source: source.clone(),
            ..Default::default()
        };
        state.saved.source = source.clone();
        if source == "builtin" {
            state.saved.grants.extend(m.permissions.iter().cloned())
        }
        let Some(data) = data else {
            state.error = Some("无法定位插件数据目录。".into());
            return state;
        };
        state.path = data.join("plugin-data").join(&m.id).join("settings.json");
        match fs::read(&state.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Ok(bytes) => match serde_json::from_slice::<Saved>(&bytes) {
                Ok(saved) if saved.source == source => state.saved = saved,
                Ok(_) => state.error = Some("同 ID 插件的来源已改变，原配置未授权。".into()),
                Err(_) => state.error = Some("配置文件损坏，请修复或确认恢复默认。".into()),
            },
            Err(_) => state.error = Some("无法读取插件配置。".into()),
        }
        state
    }
    pub fn has_secret(&self, key: &str) -> bool {
        self.saved.secrets.contains_key(key)
    }
    pub fn migrated(&self) -> bool {
        self.saved.migrated
    }
    pub fn draft(&self, fields: &[Field]) -> Draft {
        let mut draft = Draft {
            grants: self.saved.grants.clone(),
            mappings: self.saved.mappings.clone(),
            ..Default::default()
        };
        for f in fields {
            if f.kind != Type::Secret
                && let Some(value) = self.saved.values.get(&f.key).or(f.default.as_ref())
            {
                draft.values.insert(f.key.clone(), value.clone());
            }
        }
        draft
    }
    fn check(&self, m: &Manifest, require: bool) -> Result<(), String> {
        if let Some(e) = &self.error {
            return Err(e.clone());
        }
        for f in &m.settings {
            if f.kind == Type::Secret {
                if require && f.required && !self.has_secret(&f.key) {
                    return Err(format!("请在插件设置中填写{}。", f.label));
                }
            } else if let Some(v) = self.saved.values.get(&f.key).or(f.default.as_ref()) {
                f.check(v)?
            } else if require && f.required {
                return Err(format!("请在插件设置中填写{}。", f.label));
            }
        }
        Ok(())
    }
    pub(super) fn ready(&self, m: &Manifest) -> Result<(), String> {
        self.check(m, true)?;
        if m.permissions.iter().any(|p| !self.saved.grants.contains(p)) {
            return Err("请在插件设置中确认所需权限。".into());
        }
        if self.source != "builtin" && !self.saved.grants.contains("execute") {
            return Err("请先在插件设置中确认此来源的代码执行权限。".into());
        }
        Ok(())
    }
    pub(super) fn allows(&self, m: &Manifest, p: &str) -> bool {
        self.ready(m).is_ok()
            && m.permissions.iter().any(|s| s == p)
            && self.saved.grants.contains(p)
    }
    pub(super) fn payload(&self, m: &Manifest) -> Result<Payload, String> {
        self.ready(m)?;
        let mut result = Payload::default();
        for f in &m.settings {
            let v = if f.kind == Type::Secret {
                let Some(version) = self.saved.secrets.get(&f.key) else {
                    continue;
                };
                let secret = Credential::new(&m.id, &f.key, version).read()?;
                result.sensitive.push(secret.clone());
                Value::String(secret)
            } else {
                let Some(v) = self.saved.values.get(&f.key).or(f.default.as_ref()) else {
                    continue;
                };
                v.clone()
            };
            if let Some(name) = &f.env
                && self.saved.mappings.get(&f.key) == Some(name)
            {
                result.environment.insert(
                    name.clone(),
                    v.as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| v.to_string()),
                );
            }
            result.settings.insert(f.key.clone(), v);
        }
        result.sensitive.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Ok(result)
    }
    fn commit(
        &mut self,
        m: &Manifest,
        d: Draft,
        write: impl FnOnce(&Path, &[u8]) -> io::Result<()>,
    ) -> Result<(), String> {
        if self.path.as_os_str().is_empty() {
            return Err("无法定位插件数据目录。".into());
        }
        if self.error.is_some() && !d.reset {
            return Err("配置异常，请先修复或恢复默认。".into());
        }
        if d.migrate && self.saved.migrated {
            return Ok(());
        }
        let mut next = self.clone();
        next.error = None;
        let mut saved = Saved {
            source: self.source.clone(),
            migrated: self.saved.migrated || m.id == "translation",
            ..Default::default()
        };
        let mut staged = vec![];
        if !d.reset {
            saved.grants = d
                .grants
                .into_iter()
                .filter(|p| p == "execute" || m.permissions.contains(p))
                .collect();
            for f in &m.settings {
                let k = &f.key;
                if let Some(name) = &f.env
                    && d.mappings.get(k) == Some(name)
                {
                    saved.mappings.insert(k.clone(), name.clone());
                }
                if f.kind != Type::Secret {
                    if let Some(v) = d.values.get(k) {
                        f.check(v)?;
                        saved.values.insert(k.clone(), v.clone());
                    }
                } else if !d.clear.contains(k) {
                    if let Some(value) = d.edits.get(k).filter(|s| !s.is_empty()) {
                        f.check(&Value::String(value.clone()))?;
                        let version = format!(
                            "{}-{}",
                            std::process::id(),
                            std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_nanos()
                        );
                        staged.push((Credential::new(&m.id, k, &version), value));
                        saved.secrets.insert(k.clone(), version);
                    } else if let Some(version) = self.saved.secrets.get(k) {
                        saved.secrets.insert(k.clone(), version.clone());
                    }
                }
            }
        } else if self.source == "builtin" {
            saved.grants.extend(m.permissions.iter().cloned())
        }
        next.saved = saved;
        next.check(m, !d.reset)?;
        let bytes = serde_json::to_vec_pretty(&next.saved).map_err(|_| "无法编码配置")?;
        fs::create_dir_all(self.path.parent().unwrap()).map_err(|e| e.to_string())?;
        let result = (|| -> Result<(), String> {
            for (cred, value) in &staged {
                cred.write(value)?;
                if cred.read()? != **value {
                    return Err("凭据写入校验失败".into());
                }
            }
            write(&self.path, &bytes).map_err(|e| format!("保存失败：{e}"))
        })();
        if let Err(e) = result {
            for (cred, _) in staged {
                cred.remove()
            }
            return Err(e);
        }
        for (k, v) in &self.saved.secrets {
            if next.saved.secrets.get(k) != Some(v) {
                Credential::new(&m.id, k, v).remove()
            }
        }
        *self = next;
        Ok(())
    }
}

impl Registry {
    pub fn save_preferences(
        &mut self,
        id: &str,
        revision: u64,
        draft: Draft,
    ) -> Result<(), String> {
        if self.read_only || self.revision() != revision {
            return Err("插件已变更，请重新打开配置。".into());
        }
        let p = self
            .plugins
            .iter_mut()
            .find(|p| p.manifest.id == id)
            .ok_or("插件已移除")?;
        p.prefs.commit(&p.manifest, draft, config::atomic_write)?;
        self.refresh_workers(Some(&[id]));
        Ok(())
    }
}

#[test]
fn a3_vault_rollback_and_explicit_clear() {
    let tmp = python::TaskFiles::for_test();
    let m:Manifest=serde_json::from_value(serde_json::json!({"id":"a3-fixture","name":"Test","version":"1.0.0","commands":[],"settings":[{"key":"token","type":"secret","label":"Token"}]})).unwrap();
    let load = || State::load(&m, Source::BuiltIn, tmp.path(), Some(tmp.path()));
    let mut state = load();
    let edit = |token: &str| {
        let mut d = Draft::default();
        d.edits.insert("token".into(), token.into());
        d
    };
    state
        .commit(&m, edit("synthetic-old"), config::atomic_write)
        .unwrap();
    let old = Credential::new(&m.id, "token", &state.saved.secrets["token"]);
    assert!(
        state
            .commit(&m, edit("synthetic-new"), |_, _| Err(io::Error::other(
                "simulated failure"
            )))
            .is_err()
    );
    assert_eq!(
        load().payload(&m).unwrap().settings["token"],
        "synthetic-old"
    );
    assert!(
        !fs::read_to_string(&state.path)
            .unwrap()
            .contains("synthetic")
    );
    state.commit(&m, edit(""), config::atomic_write).unwrap();
    assert_eq!(old.read().unwrap(), "synthetic-old");
    let mut clear = Draft::default();
    clear.clear.insert("token".into());
    state.commit(&m, clear, config::atomic_write).unwrap();
    assert!(old.read().is_err());
    assert!(!load().has_secret("token"));
}
