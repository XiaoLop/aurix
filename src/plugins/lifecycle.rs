use super::*;
use crate::storage::Settings;

const KEY: &str = "plugins.lifecycle";

#[derive(Clone, Default, serde::Serialize, Deserialize)]
struct Preferences {
    disabled: HashSet<String>,
    development: Vec<PathBuf>,
}

impl Registry {
    pub fn restore(root: &Path, settings: Option<&Settings>) -> (Self, Vec<String>) {
        let saved = settings
            .ok_or_else(|| io::Error::other("设置数据库不可用"))
            .and_then(|s| s.get(KEY))
            .and_then(|raw| {
                raw.map(|s| serde_json::from_str::<Preferences>(&s).map_err(io::Error::other))
                    .transpose()
            });
        let prefs = match saved {
            Ok(value) => value.unwrap_or_default(),
            Err(error) => {
                let (mut registry, mut errors) = Self::load(root);
                registry.read_only = true;
                registry
                    .disabled
                    .extend(registry.plugins.iter().map(|p| p.manifest.id.clone()));
                errors.push(format!("插件状态读取失败，已暂停加载：{error}"));
                return (registry, errors);
            }
        };
        let sources = prefs
            .development
            .into_iter()
            .map(|p| (Source::Development, p))
            .collect();
        let (mut registry, errors) = Self::load_sources(root, UiRegistry::built_in(), sources);
        registry.disabled = prefs.disabled;
        (registry, errors)
    }

    fn persist(
        &self,
        settings: Option<&mut Settings>,
        disabled: &HashSet<String>,
        sources: &[(Source, PathBuf)],
    ) -> Result<(), String> {
        if self.read_only {
            return Err("无法读取插件状态，请修复设置后重启应用。".into());
        }
        let prefs = Preferences {
            disabled: disabled.clone(),
            development: sources
                .iter()
                .filter(|(s, _)| *s == Source::Development)
                .map(|(_, p)| p.clone())
                .collect(),
        };
        let data = serde_json::to_string(&prefs).map_err(|e| e.to_string())?;
        settings
            .ok_or("设置数据库不可用")?
            .save(&[(KEY, &data)])
            .map_err(|e| e.to_string())
    }

    pub fn toggle(
        &mut self,
        settings: Option<&mut Settings>,
        id: &str,
        enabled: bool,
    ) -> Result<(), String> {
        let mut next = self.disabled.clone();
        if enabled {
            next.remove(id);
        } else {
            next.insert(id.to_owned());
        }
        self.persist(settings, &next, &self.additional)?;
        self.set_enabled(id, enabled);
        Ok(())
    }

    pub fn available(&self, id: &str) -> bool {
        self.enabled_plugins().any(|p| p.manifest.id == id)
    }
}

#[test]
fn a2_disabled_state_is_atomic_and_survives_restart() {
    let temp = python::TaskFiles::for_test();
    let path = temp.path().join("prefs.db");
    let mut settings = Settings::open(path.clone()).unwrap();
    let root = resource_root().unwrap().join("plugins");
    let (mut r, _) = Registry::restore(&root, Some(&settings));
    let id = r.command_id("translation", "translate");
    assert!(r.frontend(&id).is_some());
    assert!(r.toggle(None, "translation", false).is_err());
    assert!(r.available("translation"));
    r.toggle(Some(&mut settings), "translation", false).unwrap();
    assert!(!r.available("translation"));
    assert!(r.frontend(&id).is_none());
    assert!(!r.tools().iter().any(|t| t.0.starts_with("translation/")));
    assert!(
        !r.slash_commands()
            .iter()
            .any(|c| c.id.plugin() == "translation")
    );
    assert!(
        r.call(
            &id,
            "translate",
            serde_json::Value::Null,
            Default::default()
        )
        .is_err()
    );
    drop(settings);
    let (r, _) = Registry::restore(&root, Some(&Settings::open(path).unwrap()));
    assert!(!r.available("translation"));
    assert!(r.available("qrcode"));
}
