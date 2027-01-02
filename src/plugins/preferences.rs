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
    migration_version: u32,
}

#[derive(Default, Clone, PartialEq)]
pub struct State {
    path: PathBuf,
    source: String,
    source_changed: bool,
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

pub(super) fn purge_installed(id: &str, directory: &Path) -> Result<(), String> {
    let bytes = match fs::read(directory.join("settings.json")) {
        Ok(b) => b,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let saved: Saved = serde_json::from_slice(&bytes).map_err(|_| "配置损坏，请先修复后清除")?;
    if saved.source != "installed" {
        return Err("禁止清除其他来源的配置".into());
    }
    for (key, version) in saved.secrets {
        Credential::new(id, &key, &version).delete()?;
    }
    Ok(())
}

impl State {
    pub(super) fn load(m: &Manifest, source: Source, dir: &Path, data: Option<&Path>) -> Self {
        let source = if source == Source::BuiltIn {
            "builtin".to_owned()
        } else if source == Source::Installed {
            "installed".to_owned()
        } else {
            format!("{source:?}:{}", dir.display())
        };
        let mut state = Self {
            source: source.clone(),
            ..Default::default()
        };
        state.saved.source = source.clone();
        if source == "installed" {
            state.saved.grants.insert("execute".into());
        }
        if source == "builtin" || source == "installed" {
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
                Ok(_) => {
                    state.source_changed = true;
                    state.error = Some("同 ID 插件的来源已改变，原配置未授权。".into());
                }
                Err(_) => state.error = Some("配置文件损坏，请修复或确认恢复默认。".into()),
            },
            Err(_) => state.error = Some("无法读取插件配置。".into()),
        }
        state
    }
    pub(super) fn origin(&self) -> &str {
        &self.source
    }
    pub fn has_secret(&self, key: &str) -> bool {
        self.saved.secrets.contains_key(key)
    }
    pub fn migrated(&self) -> bool {
        self.saved.migration_version >= 1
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
        if self.source_changed {
            return Err("请先备份并移走原来源的设置文件。".into());
        }
        if self.error.is_some() && !d.reset {
            return Err("配置异常，请先修复或恢复默认。".into());
        }
        if d.migrate && self.migrated() {
            return Ok(());
        }
        let mut next = self.clone();
        next.error = None;
        let mut saved = Saved {
            source: self.source.clone(),
            migration_version: if m.id == "translation" { 1 } else { 0 },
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
    pub fn redact_diagnostics(&self, text: &str) -> String {
        if text.is_empty() {
            return String::new();
        }
        let mut masks = Payload::default();
        for plugin in &self.plugins {
            for (key, version) in &plugin.prefs.saved.secrets {
                let Ok(secret) = Credential::new(&plugin.manifest.id, key, version).read() else {
                    return "无法读取脱敏所需的凭据，已隐藏日志。".into();
                };
                masks.sensitive.push(secret);
            }
        }
        masks.redact(text)
    }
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
        if draft.migrate && p.prefs.migrated() {
            return Ok(());
        }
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
    let mut other = State::load(&m, Source::Development, tmp.path(), Some(tmp.path()));
    assert!(
        other
            .commit(
                &m,
                Draft {
                    reset: true,
                    ..Default::default()
                },
                config::atomic_write
            )
            .is_err()
    );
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

#[test]
fn a3_translation_migration_is_idempotent_and_corruption_is_local() {
    let temp = python::TaskFiles::for_test();
    let root = resource_root().unwrap().join("plugins");
    let (mut registry, _) = Registry::load(&root);
    let translation = registry
        .plugins
        .iter_mut()
        .find(|p| p.manifest.id == "translation")
        .unwrap();
    let state = || {
        State::load(
            &translation.manifest,
            Source::BuiltIn,
            &root,
            Some(temp.path()),
        )
    };
    let mut prefs = state();
    let mut draft = prefs.draft(&translation.manifest.settings);
    Legacy {
        volcano: Some("synthetic-fire".into()),
        azure: Some("synthetic-azure".into()),
        region: Some("west".into()),
    }
    .apply(&mut draft);
    prefs
        .commit(&translation.manifest, draft.clone(), config::atomic_write)
        .unwrap();
    let result = state().payload(&translation.manifest).unwrap();
    assert_eq!(result.settings["azureRegion"], "west");
    assert_eq!(result.settings["azureKey"], "synthetic-azure");
    assert!(result.environment.is_empty());
    let mut clear = prefs.draft(&translation.manifest.settings);
    assert!(clear.edits.is_empty());
    clear.clear.extend(["volcanoKey".into(), "azureKey".into()]);
    prefs
        .commit(&translation.manifest, clear, config::atomic_write)
        .unwrap();
    let before = fs::read(&prefs.path).unwrap();
    prefs
        .commit(&translation.manifest, draft, config::atomic_write)
        .unwrap();
    assert_eq!(before, fs::read(&prefs.path).unwrap());
    assert!(state().migrated() && !state().has_secret("azureKey"));
    fs::write(&prefs.path, "{").unwrap();
    translation.prefs = state();
    assert!(
        registry
            .authorize(&registry.command_id("translation", "translate"))
            .is_err()
    );
    assert!(
        registry
            .authorize(&registry.command_id("calculator", "calculate"))
            .is_ok()
    );
}

#[test]
#[ignore = "requires Python and Windows credential manager"]
fn a3_workers_receive_only_their_own_settings() {
    use std::time::Duration;
    let temp = python::TaskFiles::for_test();
    let root = temp.path().join("plugins");
    fs::create_dir(&root).unwrap();
    let mut sources = vec![];
    for id in ["left", "right"] {
        let path = temp.path().join(id);
        fs::create_dir(&path).unwrap();
        fs::write(path.join("plugin.json"),serde_json::json!({"id":id,"version":"1.0.0","name":id,"backend":{"runtime":"python","entry":"main.py"},"settings":[{"key":"token","type":"secret","label":"Token","required":true,"env":"SERVICE_TOKEN"}],"permissions":["network"],"commands":[{"id":"check","title":"Check","trigger":"responsive","match":{"query":".+"}}]}).to_string()).unwrap();
        fs::write(
            path.join("main.py"),
            r#"
import os
from xl_tools_runtime import get_settings,get_setting
from xl_tools_runtime.protocol import PluginError
def run(command_id,attachments,input,params,progress):
    token=get_setting('token')
    assert token=='synthetic-'+input and len(get_settings())==1
    assert 'AURIX_DATA_DIR' not in os.environ and 'AURIX_A3_UNRELATED' not in os.environ
    assert os.getenv('SERVICE_TOKEN')==(token if input=='left' else None)
    try: get_settings()['token']='changed'
    except TypeError: pass
    else: raise AssertionError()
    print(token)
    progress(str(os.getpid()))
    raise PluginError('failure '+token)
"#,
        )
        .unwrap();
        sources.push((Source::Development, path));
    }
    let (mut r, errors) = Registry::load_sources(&root, UiRegistry::built_in(), sources);
    assert!(errors.is_empty(), "{errors:?}");
    for p in &mut r.plugins {
        p.prefs = State::load(
            &p.manifest,
            Source::Development,
            temp.path(),
            Some(temp.path()),
        )
    }
    assert!(
        r.matching("test", &[], None)
            .iter()
            .all(|c| !c.auto_preview)
    );
    let save = |r: &mut Registry, id: &str| {
        let mut d = Draft::default();
        d.edits.insert("token".into(), format!("synthetic-{id}"));
        d.grants.insert("execute".into());
        d.grants.insert("network".into());
        if id == "left" {
            d.mappings.insert("token".into(), "SERVICE_TOKEN".into());
        }
        r.save_preferences(id, r.revision(), d).unwrap();
    };
    let invoke = |r: &Registry, id: &str| {
        let t = r
            .preview(
                r.command_id(id, "check"),
                id.into(),
                serde_json::json!({}),
                vec![],
                None,
                Default::default(),
            )
            .unwrap();
        let receive = || t.events.recv_timeout(Duration::from_secs(8)).unwrap();
        let TaskEvent::Progress(pid) = receive() else {
            panic!("missing worker progress")
        };
        assert!(matches!(receive(),TaskEvent::Error(e) if e=="failure [密钥已隐藏]"));
        pid
    };
    for id in ["left", "right"] {
        assert!(r.authorize(&r.command_id(id, "check")).is_err());
        save(&mut r, id);
    }
    let left = invoke(&r, "left");
    let right = invoke(&r, "right");
    save(&mut r, "left");
    assert_ne!(left, invoke(&r, "left"));
    assert_eq!(right, invoke(&r, "right"));
    let mut revoked = Draft::default();
    revoked.grants.insert("execute".into());
    r.save_preferences("left", r.revision(), revoked).unwrap();
    assert!(r.authorize(&r.command_id("left", "check")).is_err());
    assert_eq!(
        r.redact_diagnostics("synthetic-left synthetic-right"),
        "[密钥已隐藏] [密钥已隐藏]"
    );
    for id in ["left", "right"] {
        r.save_preferences(
            id,
            r.revision(),
            Draft {
                reset: true,
                ..Default::default()
            },
        )
        .unwrap();
        let path = plugin_log(&crate::platform::data_dir().unwrap(), id);
        let log = diagnostics_tail(&path).unwrap();
        assert!(log.contains("[密钥已隐藏]") && !log.contains("synthetic-"));
    }
}
