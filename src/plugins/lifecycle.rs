use super::*;
use crate::storage::Settings;

const KEY: &str = "plugins.lifecycle";

#[derive(Clone, Default, serde::Serialize, Deserialize)]
struct Preferences {
    #[serde(default)]
    provider: Option<capability::Provider>,
    disabled: HashSet<String>,
    development: Vec<PathBuf>,
}

impl Registry {
    #[cfg(test)]
    pub fn restore(root: &Path, settings: Option<&Settings>) -> (Self, Vec<String>) {
        let (mut r, mut errors) = Self::prepare(root, settings);
        errors.extend(r.reload().diagnostics);
        (r, errors)
    }

    pub fn prepare(root: &Path, settings: Option<&Settings>) -> (Self, Vec<String>) {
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
                let mut registry = Self {
                    root: root.to_owned(),
                    ui: UiRegistry::built_in(),
                    ..Self::default()
                };
                let mut errors = Vec::new();
                registry.read_only = true;
                errors.push(format!("插件状态读取失败，已暂停加载：{error}"));
                return (registry, errors);
            }
        };
        let sources = prefs
            .development
            .into_iter()
            .map(|p| (Source::Development, p))
            .collect();
        let mut registry = Self {
            root: root.to_owned(),
            ui: UiRegistry::built_in(),
            additional: sources,
            ..Self::default()
        };
        let errors = vec![];
        registry.disabled = prefs.disabled;
        registry.provider = prefs.provider;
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
            provider: self.provider.clone(),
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

    pub fn select_provider(
        &mut self,
        settings: Option<&mut Settings>,
        id: &str,
    ) -> Result<(), String> {
        let next = self.provider_for(id)?;
        let old = self.provider.replace(next);
        if let Err(error) = self.persist(settings, &self.disabled, &self.additional) {
            self.provider = old;
            return Err(error);
        }
        self.revision = self.revision.wrapping_add(1);
        Ok(())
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

    #[cfg(test)]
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
        !r.matching("翻译", &[], None)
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

impl Registry {
    pub fn development(
        &mut self,
        settings: Option<&mut Settings>,
        path: PathBuf,
        add: bool,
    ) -> Result<(), String> {
        let mut next = self.additional.clone();
        if add {
            if !path.is_absolute() || !path.join("plugin.json").is_file() {
                return Err("请输入含 plugin.json 的插件绝对目录。".into());
            }
            let path = path.canonicalize().map_err(|e| e.to_string())?;
            if let Some(data) = crate::platform::data_dir() {
                for area in ["plugins", "plugin-state", "plugin-staging", "plugin-data", "plugin-runtime", "webview"] {
                    if let Ok(dir) = data.join(area).canonicalize()
                        && path.starts_with(dir)
                    {
                        return Err("不能关联安装或数据目录".into());
                    }
                }
            }
            if let Ok(m) = read_manifest(&path, &mut None)
                && self
                    .discoveries
                    .iter()
                    .any(|d| d.source == Source::Installed && d.id.as_deref() == Some(&m.id))
            {
                return Err("同 ID 插件已安装，请先卸载".into());
            }
            if next.iter().any(|(_, p)| p == &path) {
                return Err("目录已关联。".into());
            }
            next.push((Source::Development, path));
        } else {
            next.retain(|(s, p)| !(*s == Source::Development && p == &path));
        }
        self.persist(settings, &self.disabled, &next)?;
        self.additional = next;
        if !add {
            if let Some(id) = self
                .discoveries
                .iter()
                .find(|d| {
                    d.directory == path && d.source == Source::Development && d.error.is_none()
                })
                .and_then(|d| d.id.clone())
            {
                self.plugins.retain(|p| p.manifest.id != id);
                self.refresh_workers(Some(&[&id]));
            }
            self.discoveries
                .retain(|d| d.source != Source::Development || d.directory != path);
        }
        Ok(())
    }
}

impl Registry {
    pub fn package_changes_ready(&self) -> bool {
        !self.read_only && self.scanned
    }
    pub fn withdraw_installed(&mut self, id: &str) {
        if self
            .discoveries
            .iter()
            .any(|d| d.source == Source::Installed && d.id.as_deref() == Some(id))
        {
            self.plugins.retain(|p| p.manifest.id != id);
            self.discoveries
                .retain(|d| d.source != Source::Installed || d.id.as_deref() != Some(id));
            self.refresh_workers(Some(&[id]));
        }
    }
    pub fn collect_crashes(&mut self) {
        for id in self.workers.crashed() {
            self.refresh_workers(Some(&[&id]));
            self.paused.insert(id);
            self.update_conflicts();
        }
    }
    pub fn shutdown_ready(&mut self) -> bool {
        self.read_only = true;
        self.ui.retire(None);
        self.workers.retire(None);
        self.webviews.retire(None) && self.workers.stopped()
    }
}

pub struct Details<'a> {
    pub fields: &'a [preferences::Field],
    pub permissions: &'a [String],
    pub prefs: &'a preferences::State,
    pub pending: Option<String>,
    pub name: &'a str,
    pub version: &'a str,
    pub disabled: bool,
    pub paused: bool,
    pub commands: Vec<(&'a str, &'a str, &'a [String], &'a str)>,
}

impl Registry {
    pub fn details(&self, d: &Discovery) -> Option<Details<'_>> {
        if d.error.is_some() {
            return None;
        }
        let id = d.id.as_deref()?;
        let plugin = self.plugins.iter().find(|p| p.manifest.id == id)?;
        let manifest = &plugin.manifest;
        Some(Details {
            fields: &manifest.settings,
            permissions: &manifest.permissions,
            prefs: &plugin.prefs,
            pending: plugin.prefs.ready(manifest).err(),
            name: &manifest.name,
            version: &manifest.version,
            disabled: self.read_only || self.disabled.contains(id),
            paused: self.paused.contains(id),
            commands: manifest
                .commands
                .iter()
                .map(|c| {
                    (
                        c.id.as_str(),
                        c.title.as_str(),
                        c.keywords.as_slice(),
                        c.description.as_str(),
                    )
                })
                .collect(),
        })
    }
}
