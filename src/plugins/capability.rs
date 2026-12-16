use super::*;
use aurix_plugin_sdk::RpcEvent;
use serde_json::{Value, json};

#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Capability {
    id: String,
    version: u32,
    command: String,
    method: String,
}

pub(super) fn validate(m: &Manifest) -> Result<(), String> {
    for (index, cap) in m.capabilities.iter().enumerate() {
        if index != 0 || cap.id != "text.translate" || cap.version != 1 {
            return Err(format!(
                "capabilities[{index}]: 仅支持单个 text.translate@1"
            ));
        }
        if !matches!(m.backend, Backend::Python { .. })
            || !m.commands.iter().any(|c| c.id == cap.command)
        {
            return Err(format!(
                "capabilities[{index}].command: 需要有效的 Python 命令"
            ));
        }
        if !cap
            .method
            .starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            || !cap
                .method
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return Err(format!("capabilities[{index}].method: 无效 RPC 方法名"));
        }
    }
    Ok(())
}

#[derive(Clone, PartialEq, Deserialize, serde::Serialize)]
pub(super) struct Provider {
    plugin: String,
    origin: String,
    command: String,
    method: String,
}

impl Registry {
    pub fn provides_translation(&self, id: &CommandId) -> bool {
        self.command(id).is_ok_and(|(plugin, command)| {
            plugin.manifest.capabilities.iter().any(|cap| {
                cap.command == command.id || Some(&cap.command) == command.quick_tool.as_ref()
            })
        })
    }

    pub fn providers(&self) -> impl Iterator<Item = (&str, &str)> {
        self.plugins
            .iter()
            .filter(|p| !p.manifest.capabilities.is_empty())
            .map(|p| (p.manifest.id.as_str(), p.manifest.name.as_str()))
    }
    pub(super) fn provider_for(&self, id: &str) -> Result<Provider, String> {
        let p = self
            .enabled_plugins()
            .find(|p| p.manifest.id == id)
            .ok_or("提供者未启用")?;
        let cap = p.manifest.capabilities.first().ok_or("未声明翻译能力")?;
        p.prefs.ready(&p.manifest)?;
        Ok(Provider {
            plugin: id.into(),
            origin: p.prefs.origin().into(),
            command: cap.command.clone(),
            method: cap.method.clone(),
        })
    }
    pub fn selected_provider(&self) -> Option<&str> {
        self.provider.as_ref().map(|p| p.plugin.as_str())
    }
    pub fn translation_route(&self) -> Result<CommandId, &'static str> {
        let unavailable = "已选翻译服务不可用，请在插件与密钥中检查配置、授权或重新选择。";
        let provider = if let Some(saved) = &self.provider {
            let active = self.provider_for(&saved.plugin).map_err(|_| unavailable)?;
            if &active != saved {
                return Err(unavailable);
            }
            active
        } else {
            let mut candidates = self.providers();
            let (id, _) = candidates
                .next()
                .ok_or("没有翻译提供者，仍可复制识别文字。")?;
            let choose = "请在插件与密钥中选择截图翻译提供者。";
            if candidates.next().is_some() {
                return Err(choose);
            }
            let only = self.provider_for(id).map_err(|_| unavailable)?;
            if only.origin != "builtin" {
                return Err(choose);
            }
            only
        };
        Ok(self.command_id(&provider.plugin, &provider.command))
    }
    // Adapt the existing controls without requiring a service-list RPC from providers.
    pub fn translation_call(
        &self,
        id: &CommandId,
        method: &str,
        params: Value,
        ctx: eframe::egui::Context,
    ) -> Result<RpcTask, String> {
        if self.translation_route()? != *id {
            return Err("翻译提供者已变化".into());
        }
        let (plugin, _) = self.command(id)?;
        let manifest = &plugin.manifest;
        let cap = &manifest.capabilities[0];
        let legacy = matches!(&manifest.frontend, Frontend::NativeRust { ui_id, .. } if ui_id == "aurix.translation");
        match method {
            "configured_services" if legacy => self.call(id, method, params, ctx),
            "configured_services" => {
                let (task, tx) = RpcTask::channel("provider-info".into(), ctx);
                tx.send(RpcEvent::Success(
                    json!([{"value":manifest.id,"label":manifest.name}]),
                ));
                Ok(task)
            }
            "translate" => {
                let source = params["source"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or("翻译原文为空")?;
                let target = params["target"]
                    .as_str()
                    .filter(|s| matches!(*s, "auto" | "zh" | "en" | "ja" | "ko"))
                    .ok_or("无效目标语言")?;
                let payload = if legacy {
                    params
                } else {
                    json!({"source":source,"sourceLanguage":"auto","targetLanguage":target})
                };
                self.call(id, &cap.method, payload, ctx)
            }
            _ => Err("不支持的翻译操作".into()),
        }
    }
}

#[test]
fn a4_provider_selection_persists_and_never_falls_back() {
    let tmp = python::TaskFiles::for_test();
    let mut db = crate::storage::Settings::open(tmp.path().join("settings.db")).unwrap();
    let root = resource_root().unwrap().join("plugins");
    let (mut r, _) = Registry::restore(&root, Some(&db));
    assert_eq!(r.translation_route().unwrap().plugin(), "translation");
    assert!(r.select_provider(None, "translation").is_err());
    assert!(r.selected_provider().is_none());
    r.select_provider(Some(&mut db), "translation").unwrap();
    r.toggle(Some(&mut db), "translation", false).unwrap();
    let (mut restored, _) = Registry::restore(&root, Some(&db));
    assert_eq!(restored.selected_provider(), Some("translation"));
    assert!(restored.translation_route().is_err());
    restored.set_enabled("translation", true);
    assert!(restored.translation_route().is_ok());
    restored.provider.as_mut().unwrap().method = "old_method".into();
    assert!(restored.translation_route().is_err());
}

#[test]
fn a4_rejects_unknown_protocol_and_missing_command() {
    for (field, bad) in [
        ("version", json!(2)),
        ("id", json!("unknown")),
        ("command", json!("missing")),
        ("method", json!("a.b")),
    ] {
        let mut value: Value =
            serde_json::from_str(include_str!("../../plugins/translation/plugin.json")).unwrap();
        value["capabilities"][0][field] = bad;
        let manifest: Manifest = serde_json::from_value(value).unwrap();
        assert!(validate(&manifest).is_err());
    }
}

#[test]
#[ignore = "requires Python"]
fn a4_development_provider_requires_consent_and_supports_cancellation() {
    use std::time::Duration;
    let root = python::TaskFiles::for_test();
    let example = resource_root().unwrap().join("examples/local-translate");
    let (mut registry, errors) = Registry::load_sources(
        root.path(),
        UiRegistry::built_in(),
        vec![(Source::Development, example.clone())],
    );
    assert!(errors.is_empty(), "{errors:?}");
    let p = &mut registry.plugins[0];
    let tmp = python::TaskFiles::for_test();
    p.prefs =
        preferences::State::load(&p.manifest, Source::Development, &example, Some(tmp.path()));
    let mut db = crate::storage::Settings::open(":memory:".into()).unwrap();
    let id = "local-translate";
    assert!(registry.select_provider(Some(&mut db), id).is_err());
    let mut draft = preferences::Draft::default();
    draft.grants.insert("execute".into());
    draft.values.insert("delay".into(), json!(5));
    draft.values.insert("prefix".into(), json!("demo"));
    registry
        .save_preferences(id, registry.revision(), draft.clone())
        .unwrap();
    assert!(registry.translation_route().is_err());
    registry.select_provider(Some(&mut db), id).unwrap();
    let command = registry.translation_route().unwrap();
    let translate = |r: &Registry| {
        r.translation_call(
            &command,
            "translate",
            json!({"source":"hello","target":"ja"}),
            Default::default(),
        )
        .unwrap()
    };
    let receive = |task: &RpcTask| task.events.recv_timeout(Duration::from_secs(8)).unwrap();
    let task = translate(&registry);
    assert!(matches!(receive(&task), RpcEvent::Progress(_)));
    assert_eq!(
        receive(&task),
        RpcEvent::Stream(json!({"sourceLanguage":"auto","targetLanguage":"ja"}))
    );
    task.cancel();
    assert_eq!(receive(&task), RpcEvent::Cancelled);
    draft.values.insert("delay".into(), json!(0));
    registry
        .save_preferences(id, registry.revision(), draft)
        .unwrap();
    let task = translate(&registry);
    assert!(matches!(receive(&task), RpcEvent::Progress(_)));
    assert!(matches!(receive(&task), RpcEvent::Stream(_)));
    assert_eq!(
        receive(&task),
        RpcEvent::Success(json!({"translation":"demo · hello"}))
    );
    registry.development(Some(&mut db), example, false).unwrap();
    assert!(registry.translation_route().is_err());
}
