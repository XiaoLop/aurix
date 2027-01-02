#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BundledPlugin {
    pub id: String,
    pub default_tool: Option<String>,
}

pub static BUNDLED: std::sync::LazyLock<Vec<BundledPlugin>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../plugins/bundled.json"))
        .expect("invalid bundled plugin list")
});

mod capability;
mod config;
pub mod install;
mod lifecycle;
pub mod preferences;
mod scanner;
mod toast;
mod vault;
pub(crate) mod webview;
pub use scanner::Scanner;
mod manifest;
pub use aurix_plugin_sdk::{panel, valid_id};
use manifest::{check_path, read_manifest};
pub(crate) mod python;
mod ui_registry;
pub use ui_registry::UiRegistry;
#[cfg(test)]
mod tests;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Deserialize;

use crate::{
    platform::WindowContext,
    search::{features::Feature, pinyin_forms, ranking::Tier},
};
use serde_json::Value;

use aurix_plugin_sdk::RpcTask;
pub use aurix_plugin_sdk::{PanelTask as Task, TaskEvent};
pub use config::{Legacy, PluginConfig, diagnostics_tail};
use panel::PanelAction;

pub fn resource_root() -> io::Result<PathBuf> {
    if cfg!(feature = "packaged") {
        let mut directory = std::env::current_exe()?;
        directory.pop();
        Ok(directory)
    } else {
        Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")))
    }
}

#[derive(Clone)]
pub enum Attachment {
    Text(String),
    File(PathBuf),
    Image(Arc<image::RgbaImage>),
    Window(WindowContext),
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Text,
    File,
    Image,
    Window,
}

impl Attachment {
    fn kind(&self) -> Kind {
        match self {
            Self::Text(_) => Kind::Text,
            Self::File(_) => Kind::File,
            Self::Image(_) => Kind::Image,
            Self::Window(_) => Kind::Window,
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CommandId {
    plugin: String,
    command: String,
}

impl CommandId {
    pub fn plugin(&self) -> &str {
        &self.plugin
    }

    pub fn command(&self) -> &str {
        &self.command
    }

    pub fn usage_key(&self) -> String {
        format!("command:{}/{}", self.plugin, self.command)
    }
}

pub struct Command<'a> {
    pub icon: Option<&'a str>,
    pub short_title: Option<&'a str>,
    pub id: CommandId,
    pub title: &'a str,
    pub description: &'a str,
    pub trigger: Trigger,
    pub tier: Tier,
    pub matched_name: bool,
    pub builtin: bool,
    pub auto_preview: bool,
    pub conflict: bool,
    pub preview: Option<PreviewKind>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    allow(
        dead_code,
        reason = "additional trusted roots are supplied by management and installation"
    )
)]
pub enum Source {
    BuiltIn,
    Installed,
    Development,
}

#[derive(Debug)]
pub struct Discovery {
    pub source: Source,
    pub directory: PathBuf,
    pub id: Option<String>,
    pub error: Option<String>,
}
#[derive(Default)]
pub struct Registry {
    provider: Option<capability::Provider>,
    read_only: bool,
    scanned: bool,
    paused: HashSet<String>,
    disabled: HashSet<String>,
    pub discoveries: Vec<Discovery>,
    additional: Vec<(Source, PathBuf)>,
    root: PathBuf,
    plugins: Vec<Plugin>,
    webviews: webview::Panels,
    launcher_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    pending_toast: Arc<std::sync::Mutex<Option<toast::Pending>>>,
    workers: python::WorkerPool,
    revision: u64,
    worker_revisions: HashMap<String, u64>,
    all_workers_revision: u64,
    ui: UiRegistry,
    environment: Vec<(PathBuf, Option<FileStamp>)>,
}

pub struct ReloadReport {
    pub applied: bool,
    pub changed: Vec<String>,
    pub diagnostics: Vec<String>,
}

struct Plugin {
    prefs: preferences::State,
    manifest: Manifest,
    entry: Option<PathBuf>,
    web_assets: Arc<HashMap<String, Vec<u8>>>,
    packages: Option<PathBuf>,
    fingerprint: u64,
}

// A keyword collision is derived from other plugins, not a change to this worker.
impl PartialEq for Plugin {
    fn eq(&self, other: &Self) -> bool {
        self.entry == other.entry
            && self.manifest.id == other.manifest.id
            && self.packages == other.packages
            && self.fingerprint == other.fingerprint
            && self.prefs == other.prefs
    }
}
impl Eq for Plugin {}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    #[serde(default)]
    resources: Vec<String>,
    #[serde(default)]
    capabilities: Vec<capability::Capability>,
    #[serde(default)]
    settings: Vec<preferences::Field>,
    #[serde(default)]
    permissions: Vec<String>,
    id: String,
    name: String,
    version: String,
    description: Option<String>,
    author: Option<String>,
    category: Option<String>,
    icon: Option<PathBuf>,
    homepage: Option<String>,
    min_app_version: Option<String>,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    frontend: Frontend,
    #[serde(default)]
    backend: Backend,
    windows: Option<Vec<WebWindow>>,
    commands: Vec<Declaration>,
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum InstancePolicy {
    #[default]
    Single,
    Multiple,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct WebWindow {
    id: String,
    title: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    resizable: Option<bool>,
    #[serde(default)]
    instance: InstancePolicy,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FrontendMode {
    Embedded,
    Detached,
    #[default]
    EmbeddedOrDetached,
}

#[derive(Clone, Copy, Default, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum WebStyle {
    #[default]
    #[serde(skip_deserializing)]
    Legacy,
    Default,
    Minimal,
    Custom,
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, tag = "kind", rename_all = "snake_case")]
enum Frontend {
    NativeRust {
        #[serde(rename = "uiId")]
        ui_id: String,
        #[serde(default)]
        mode: FrontendMode,
        width: Option<u32>,
        height: Option<u32>,
        resizable: Option<bool>,
    },
    Webview {
        #[serde(default)]
        style: WebStyle,
        entry: String,
        mode: FrontendMode,
        width: Option<u32>,
        height: Option<u32>,
        resizable: Option<bool>,
        #[serde(default)]
        methods: Vec<String>,
    },
    Declarative,
    #[default]
    None,
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, tag = "runtime", rename_all = "snake_case")]
enum Backend {
    Python {
        entry: PathBuf,
        requirements: Option<String>,
        timeout: Option<u64>,
        #[serde(rename = "idleTimeout")]
        idle_timeout: Option<u64>,
    },
    Rust,
    #[default]
    None,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PreviewKind {
    Color,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    #[default]
    Invoke,
    Responsive,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Declaration {
    window: Option<String>,
    route: Option<String>,
    #[serde(rename = "shortTitle")]
    short_title: Option<String>,
    icon: Option<PathBuf>,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(skip)]
    conflict: bool,
    #[serde(rename = "quickTool")]
    quick_tool: Option<String>,
    id: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    trigger: Trigger,
    preview: Option<PreviewKind>,
    #[serde(default, rename = "match")]
    rules: Rules,
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Rules {
    #[serde(default)]
    attachments: AttachmentRule,
    query: Option<Pattern>,
    #[serde(default)]
    features: Vec<Feature>,
    #[serde(default)]
    fallback: bool,
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct AttachmentRule {
    #[serde(default)]
    kinds: Vec<Kind>,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    app_ids: Vec<String>,
    #[serde(default)]
    min: usize,
    max: Option<usize>,
}

struct Pattern(regex::Regex);
impl Eq for Pattern {}
impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.0.as_str() == other.0.as_str()
    }
}
impl<'de> Deserialize<'de> for Pattern {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        if s.trim().is_empty() {
            return Err(serde::de::Error::custom("正则不能为空"));
        }
        regex::Regex::new(&s)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

impl Registry {
    pub fn set_launcher_waker(&mut self, wake: impl Fn() + Send + Sync + 'static) {
        self.launcher_wake = Some(Arc::new(wake));
    }

    pub fn command_id(&self, plugin: &str, command: &str) -> CommandId {
        CommandId {
            plugin: plugin.into(),
            command: command.into(),
        }
    }

    pub fn window_options(&self, id: &CommandId) -> (Option<u32>, Option<u32>, bool) {
        if let Ok((p, _)) = self.command(id)
            && let Frontend::NativeRust {
                width,
                height,
                resizable,
                ..
            } = p.manifest.frontend
        {
            (width, height, resizable.unwrap_or(true))
        } else {
            (None, None, true)
        }
    }
    pub fn frontend(&self, id: &CommandId) -> Option<(ui_registry::UiFactory, FrontendMode)> {
        let (plugin, _) = self.command(id).ok()?;
        match &plugin.manifest.frontend {
            Frontend::NativeRust { ui_id, mode, .. } => Some((self.ui.factory(ui_id)?, *mode)),
            _ => None,
        }
    }

    pub fn allows_panel(&self, id: &CommandId) -> bool {
        self.command(id)
            .is_ok_and(|(plugin, _)| matches!(plugin.manifest.frontend, Frontend::Declarative))
    }

    pub fn call(
        &self,
        id: &CommandId,
        method: &str,
        params: serde_json::Value,
        ctx: eframe::egui::Context,
    ) -> Result<RpcTask, String> {
        let (plugin, _) = self.command(id)?;
        plugin.prefs.ready(&plugin.manifest)?;
        match plugin.manifest.backend {
            Backend::Python { .. } => self.workers.rpc(
                plugin,
                &self.root,
                python::Invocation {
                    command_id: id.command.clone(),
                    input: String::new(),
                    params,
                    attachments: Vec::new(),
                    kind: python::RequestKind::Rpc {
                        method: method.to_owned(),
                    },
                    toast: self.toast_sender(id),
                },
                ctx,
            ),
            Backend::Rust => self
                .ui
                .call(&id.plugin, method, params, ctx, self.toast_sender(id)),
            Backend::None => Err("此插件没有后端。".into()),
        }
    }

    pub fn set_enabled(&mut self, id: &str, enabled: bool) {
        let changed = if enabled {
            self.disabled.remove(id)
        } else {
            self.disabled.insert(id.to_owned())
        };
        if changed {
            self.refresh_workers(Some(&[id]));
        }
    }
    fn enabled_plugins(&self) -> impl Iterator<Item = &Plugin> {
        self.plugins.iter().filter(|p| {
            !self.read_only
                && !self.paused.contains(&p.manifest.id)
                && !self.disabled.contains(&p.manifest.id)
        })
    }

    #[cfg(test)]
    pub fn load(root: &Path) -> (Self, Vec<String>) {
        Self::load_with_ui(root, UiRegistry::built_in())
    }

    #[cfg(test)]
    pub fn load_with_ui(root: &Path, ui: UiRegistry) -> (Self, Vec<String>) {
        Self::load_sources(root, ui, Vec::new())
    }
    // Only explicit, trusted directories. Installation pointers are resolved by the caller.
    #[cfg(test)]
    pub fn load_sources(
        root: &Path,
        ui: UiRegistry,
        additional: Vec<(Source, PathBuf)>,
    ) -> (Self, Vec<String>) {
        let (plugins, errors, discoveries) = Self::scan(root, &ui, &additional)
            .unwrap_or_else(|error| (vec![], vec![error], vec![]));
        (
            Self {
                additional,
                discoveries,
                root: root.to_owned(),
                plugins,
                ui,
                environment: environment_stamps(root),
                ..Self::default()
            },
            errors,
        )
    }

    fn scan_managed(
        root: &Path,
        ui: &UiRegistry,
        additional: &[(Source, PathBuf)],
    ) -> scanner::Scan {
        let mut broken = Vec::new();
        let (mut sources, mut issues) = crate::platform::data_dir()
            .map(|p| install::Store::new(p).sources(&mut broken))
            .unwrap_or_default();
        sources.extend_from_slice(additional);
        let (plugins, errors, mut records) = Self::scan(root, ui, &sources)?;
        records.extend(broken);
        issues.extend(errors);
        Ok((plugins, issues, records))
    }

    fn scan(
        root: &Path,
        ui: &UiRegistry,
        additional: &[(Source, PathBuf)],
    ) -> Result<(Vec<Plugin>, Vec<String>, Vec<Discovery>), String> {
        let mut errors = Vec::new();
        let entries = fs::read_dir(root).map_err(|error| format!("{}: {error}", root.display()))?;
        let mut directories = Vec::new();
        for entry in entries {
            match entry.and_then(|entry| Ok((entry.file_type()?, entry.path()))) {
                Ok((kind, path)) if kind.is_dir() || kind.is_symlink() => directories.push(path),
                Ok(_) => {}
                Err(error) => errors.push(error.to_string()),
            }
        }
        directories.sort();
        let mut plugins = Vec::new();
        let mut ids = HashSet::new();
        let mut discoveries = Vec::new();
        let mut inputs: Vec<_> = directories
            .into_iter()
            .map(|p| (Source::BuiltIn, p))
            .collect();
        inputs.extend_from_slice(additional);
        inputs.sort_by_key(|(source, _)| match source {
            Source::BuiltIn => 0,
            Source::Installed => 1,
            Source::Development => 2,
        });
        let mut reserved: HashSet<_> = BUNDLED.iter().map(|item| item.id.clone()).collect();
        // Parallelize file I/O only. Resolve identities, conflicts and settings in source order.
        let loaded = scanner::load_records(&inputs, ui);
        for ((source, directory), (id, loaded)) in inputs.into_iter().zip(loaded) {
            let mut record = Discovery {
                source,
                directory: directory.clone(),
                id,
                error: None,
            };
            let result =
                loaded.and_then(|mut plugin| {
                    // A disabled UI capability must never trigger package recovery or rollback.
                    if matches!(plugin.manifest.frontend, Frontend::Webview { .. })
                        && std::env::var_os("AURIX_DISABLE_WEBVIEW").as_deref()
                            == Some(std::ffi::OsStr::new("1"))
                    {
                        return Err("WebView 已关闭，此插件不兼容当前宿主设置".into());
                    }
                    let id = &plugin.manifest.id;

                    if source != Source::BuiltIn && reserved.contains(id) || ids.contains(id) {
                        return Err(format!("id: 插件 ID 重复 ({id})"));
                    }
                    if source == Source::BuiltIn
                        && BUNDLED.iter().any(|item| item.id == *id)
                        && directory.file_name().and_then(|s| s.to_str()) != Some(id.as_str())
                    {
                        return Err(format!("id: 内置插件目录必须与 ID 一致 ({id})"));
                    }
                    if source != Source::BuiltIn
                        && matches!(plugin.manifest.frontend, Frontend::NativeRust { .. })
                    {
                        return Err("frontend.kind: 外部插件不能绑定原生 UI".into());
                    }
                    if matches!(
                        plugin.manifest.backend,
                        Backend::Python {
                            requirements: Some(_),
                            ..
                        }
                    ) {
                        if source != Source::Installed {
                            return Err(
                                "依赖插件请用 aurix-plugin dev --trust 调试或打包后导入".into()
                            );
                        }
                        let data = directory.ancestors().nth(4).ok_or("安装目录无效")?;
                        plugin.packages = Some(
                            data.join("plugin-runtime")
                                .join(id)
                                .join(&plugin.manifest.version),
                        );
                    }
                    ids.insert(id.clone());
                    Ok(plugin)
                });
            if record.source == Source::BuiltIn {
                if let Some(id) = &record.id {
                    reserved.insert(id.to_lowercase());
                }
                if let Some(name) = directory.file_name().and_then(|s| s.to_str()) {
                    reserved.insert(name.to_lowercase());
                }
            }
            match result {
                Ok(mut plugin) => {
                    plugin.prefs = preferences::State::load(
                        &plugin.manifest,
                        source,
                        &directory,
                        crate::platform::data_dir().as_deref(),
                    );
                    plugins.push(plugin)
                }
                Err(error) => {
                    errors.push(format!(
                        "{source:?} {}: {error}",
                        record.directory.display()
                    ));
                    record.error = Some(error);
                }
            }
            discoveries.push(record);
        }
        Self::mark_conflicts(&mut plugins, |_| true);
        Ok((plugins, errors, discoveries))
    }

    fn mark_conflicts(plugins: &mut [Plugin], enabled: impl Fn(&str) -> bool) {
        let mut owners: HashMap<String, HashSet<String>> = HashMap::new();
        for p in plugins.iter().filter(|p| enabled(&p.manifest.id)) {
            for c in &p.manifest.commands {
                for k in &c.keywords {
                    owners
                        .entry(k.to_lowercase())
                        .or_default()
                        .insert(p.manifest.id.clone());
                }
            }
        }
        for p in plugins {
            for c in &mut p.manifest.commands {
                c.conflict = c.keywords.iter().any(|k| {
                    owners
                        .get(&k.to_lowercase())
                        .is_some_and(|ids| ids.len() > 1)
                });
            }
        }
    }

    fn update_conflicts(&mut self) {
        Self::mark_conflicts(&mut self.plugins, |id| {
            !self.disabled.contains(id) && !self.paused.contains(id)
        });
    }

    #[cfg(test)]
    pub fn reload(&mut self) -> ReloadReport {
        self.apply_scan(
            Self::scan_managed(&self.root, &self.ui, &self.additional),
            environment_stamps(&self.root),
        )
    }

    fn apply_scan(
        &mut self,
        result: scanner::Scan,
        environment: Vec<(PathBuf, Option<FileStamp>)>,
    ) -> ReloadReport {
        match result {
            Ok((plugins, diagnostics, discoveries)) => {
                self.scanned = true;
                self.discoveries = discoveries;
                let changed: BTreeSet<_> = self
                    .plugins
                    .iter()
                    .filter(|old| !plugins.contains(old))
                    .chain(plugins.iter().filter(|new| !self.plugins.contains(new)))
                    .map(|plugin| plugin.manifest.id.clone())
                    .collect();
                self.plugins = plugins;
                let changed: Vec<_> = changed.into_iter().collect();
                let mut workers: BTreeSet<_> = changed.iter().cloned().collect();

                if self.environment != environment {
                    self.environment = environment;
                    workers.extend(
                        self.plugins
                            .iter()
                            .filter(|plugin| {
                                plugin.manifest.id == "translation" && !plugin.prefs.migrated()
                            })
                            .map(|plugin| plugin.manifest.id.clone()),
                    );
                }
                let workers: Vec<_> = workers.iter().map(String::as_str).collect();
                self.refresh_workers(Some(&workers));
                if !self.disabled.is_empty() || !self.paused.is_empty() {
                    self.update_conflicts();
                }
                ReloadReport {
                    applied: true,
                    changed,
                    diagnostics,
                }
            }
            Err(error) => ReloadReport {
                applied: false,
                changed: Vec::new(),
                diagnostics: vec![error],
            },
        }
    }

    /// Call after committing plugin configuration writes. `None` refreshes all workers.
    pub fn refresh_workers(&mut self, ids: Option<&[&str]>) {
        if ids.is_some_and(|ids| ids.is_empty()) {
            return;
        }
        self.paused
            .retain(|id| ids.is_some_and(|ids| !ids.contains(&id.as_str())));
        self.update_conflicts();
        self.webviews.retire(ids);
        self.ui.retire(ids);
        self.workers.retire(ids);
        self.revision = self.revision.wrapping_add(1);
        if let Some(ids) = ids {
            for id in ids {
                self.worker_revisions
                    .insert((*id).to_owned(), self.revision);
            }
        } else {
            self.all_workers_revision = self.revision;
            self.worker_revisions.clear();
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn worker_revision(&self, id: &CommandId) -> u64 {
        self.worker_revisions
            .get(&id.plugin)
            .copied()
            .unwrap_or(self.all_workers_revision)
    }

    // Only explicitly opted-in native editors can launch without command input.
    pub fn tool_key(&self, id: &CommandId) -> Option<String> {
        self.authorize(id).ok()?;
        let (_, declaration) = self.command(id).ok()?;
        let entry = declaration.quick_tool.as_deref()?;
        // Targets and window modes are validated before registration.
        Some(format!("{}/{entry}", id.plugin()))
    }

    pub fn command_icon(&self, id: &CommandId) -> Option<&str> {
        let (plugin, command) = self.command(id).ok()?;
        command
            .icon
            .as_ref()
            .or(plugin.manifest.icon.as_ref())?
            .to_str()
    }

    pub fn tools(&self) -> Vec<(String, String, String)> {
        self.enabled_plugins()
            .flat_map(|p| {
                p.manifest.commands.iter().filter_map(move |c| {
                    if c.quick_tool.as_ref() != Some(&c.id) {
                        return None;
                    }
                    let key = self.tool_key(&self.command_id(&p.manifest.id, &c.id))?;
                    Some((
                        key,
                        c.short_title.as_ref().unwrap_or(&c.title).clone(),
                        c.description.clone(),
                    ))
                })
            })
            .collect()
    }
    #[cfg(test)]
    pub fn matching(
        &self,
        query: &str,
        attachments: &[&Attachment],
        window: Option<&WindowContext>,
    ) -> Vec<Command<'_>> {
        let feature = crate::search::features::classify(query);
        self.matching_for(query, feature, attachments, window, None)
    }

    /// A selected tool owns its input until the user leaves that scope.
    pub fn matching_for(
        &self,
        query: &str,
        feature: Feature,
        attachments: &[&Attachment],
        window: Option<&WindowContext>,
        selected: Option<&CommandId>,
    ) -> Vec<Command<'_>> {
        let normalized = query.trim().to_lowercase();
        let mut matches = Vec::new();
        for plugin in self.enabled_plugins() {
            let m = &plugin.manifest;
            // A local plugin copied into the distribution directory is not bundled.
            let builtin =
                plugin.prefs.origin() == "builtin" && BUNDLED.iter().any(|item| item.id == m.id);
            for c in &m.commands {
                if selected.is_some_and(|id| id.plugin != m.id || id.command != c.id)
                    || !c.rules.accepts(attachments, window)
                {
                    continue;
                }
                let attached =
                    !attachments.is_empty() || c.rules.attachments.kinds.contains(&Kind::Window);
                let hit = if selected.is_some() {
                    (!normalized.is_empty() || attached).then_some((Tier::PinnedExact, false))
                } else {
                    c.rank(&m.name, query, &normalized, feature, attached)
                };
                let Some((tier, matched_name)) = hit else {
                    continue;
                };
                let auto_preview = c.trigger == Trigger::Responsive
                    && !matched_name
                    && (selected.is_some() || (builtin && tier != Tier::Fallback))
                    && plugin.prefs.ready(m).is_ok();
                matches.push(Command {
                    icon: c.icon.as_ref().or(m.icon.as_ref()).and_then(|v| v.to_str()),
                    short_title: c.short_title.as_deref(),
                    id: self.command_id(&m.id, &c.id),
                    title: &c.title,
                    description: &c.description,
                    trigger: c.trigger,
                    preview: c.preview,
                    tier: tier.for_plugin(builtin),
                    matched_name,
                    builtin,
                    auto_preview,
                    conflict: c.conflict,
                });
            }
        }
        matches.sort_by(|a, b| {
            (a.tier, &a.id.plugin)
                .cmp(&(b.tier, &b.id.plugin))
                .then_with(|| {
                    if normalized.is_empty() {
                        a.id.command.cmp(&b.id.command)
                    } else {
                        std::cmp::Ordering::Equal
                    }
                })
        });
        matches
    }
    pub fn accepts_attachments(
        &self,
        id: &CommandId,
        attachments: &[&Attachment],
        window: Option<&WindowContext>,
    ) -> bool {
        self.command(id)
            .is_ok_and(|(_, c)| c.rules.accepts(attachments, window))
    }
    pub fn start(
        &self,
        id: CommandId,
        input: String,
        params: Value,
        attachments: Vec<Attachment>,
        window: Option<&WindowContext>,
        ctx: eframe::egui::Context,
    ) -> Result<Task, String> {
        self.submit(
            id,
            input,
            params,
            attachments,
            window,
            python::RequestKind::Invoke,
            ctx,
        )
    }

    pub fn preview(
        &self,
        id: CommandId,
        input: String,
        params: Value,
        attachments: Vec<Attachment>,
        window: Option<&WindowContext>,
        ctx: eframe::egui::Context,
    ) -> Result<Task, String> {
        self.submit(
            id,
            input,
            params,
            attachments,
            window,
            python::RequestKind::Preview,
            ctx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn act(
        &self,
        id: CommandId,
        input: String,
        params: Value,
        attachments: Vec<Attachment>,
        window: Option<&WindowContext>,
        action: PanelAction,
        ctx: eframe::egui::Context,
    ) -> Result<Task, String> {
        if !valid_id(&action.panel_id)
            || !valid_id(&action.action_id)
            || action.fields.len() > 64
            || !action.fields.keys().all(|key| valid_id(key))
        {
            return Err("插件面板动作无效。".into());
        }
        self.submit(
            id,
            input,
            params,
            attachments,
            window,
            python::RequestKind::Action { action },
            ctx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn submit(
        &self,
        id: CommandId,
        input: String,
        params: Value,
        mut attachments: Vec<Attachment>,
        window: Option<&WindowContext>,
        kind: python::RequestKind,
        ctx: eframe::egui::Context,
    ) -> Result<Task, String> {
        let (plugin, command) = self.command(&id)?;
        self.authorize(&id)?;
        if (attachments
            .iter()
            .any(|a| matches!(a, Attachment::File(_) | Attachment::Image(_)))
            && !self.permits(&id, "files.read"))
            || (command.rules.attachments.kinds.contains(&Kind::Window)
                && !self.permits(&id, "window"))
        {
            return Err("插件缺少文件读取或窗口上下文授权。".into());
        }
        let inputs: Vec<_> = attachments.iter().collect();
        // A selected tool may receive a partial value while editing. Feature
        // detection ranks suggestions. Authority and context are rechecked here.
        if !params.is_object()
            || !command.rules.accepts(&inputs, window)
            || (matches!(kind, python::RequestKind::Preview)
                && command.trigger != Trigger::Responsive)
        {
            return Err("当前附件或输入已不符合命令条件。".into());
        }
        if command.rules.attachments.kinds.contains(&Kind::Window)
            && let Some(window) = window
        {
            attachments.push(Attachment::Window(window.clone()));
        }
        match plugin.manifest.backend {
            Backend::Python { .. } => {
                let id_for_log = id.plugin.clone();
                self.workers
                    .start(
                        plugin,
                        &self.root,
                        python::Invocation {
                            toast: if matches!(kind, python::RequestKind::Preview) {
                                Default::default()
                            } else {
                                self.toast_sender(&id)
                            },
                            command_id: id.command,
                            input,
                            params,
                            attachments,
                            kind,
                        },
                        ctx,
                    )
                    .inspect_err(|error| log_diagnostics(&[format!("[{id_for_log}] {error}")]))
            }
            _ => Err("此命令不支持 Python 调用。".into()),
        }
    }
    pub fn authorize(&self, id: &CommandId) -> Result<(), String> {
        let (p, _) = self.command(id)?;
        p.prefs.ready(&p.manifest)
    }
    pub fn permits(&self, id: &CommandId, permission: &str) -> bool {
        self.command(id)
            .is_ok_and(|(p, _)| p.prefs.allows(&p.manifest, permission))
    }
    fn command(&self, id: &CommandId) -> Result<(&Plugin, &Declaration), String> {
        let plugin = self
            .enabled_plugins()
            .find(|plugin| plugin.manifest.id == id.plugin)
            .ok_or("插件已禁用或不可用，请检查插件设置。")?;
        let command = plugin
            .manifest
            .commands
            .iter()
            .find(|command| command.id == id.command)
            .ok_or("找不到所选命令。")?;
        Ok((plugin, command))
    }
}

type FileStamp = (std::time::SystemTime, u64);

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

fn environment_stamps(root: &Path) -> Vec<(PathBuf, Option<FileStamp>)> {
    let data_dir = crate::platform::data_dir();
    let config = PluginConfig::new(data_dir.as_deref(), root.parent().unwrap_or(root));
    config
        .environment_files()
        .into_iter()
        .map(|path| {
            let stamp = file_stamp(&path);
            (path, stamp)
        })
        .collect()
}

impl Manifest {
    fn validate_quick_tool(&self, entry: &str) -> Result<(), &'static str> {
        let Frontend::NativeRust { mode, .. } = &self.frontend else {
            return Err("快捷工具需要原生界面");
        };
        if *mode == FrontendMode::Embedded {
            return Err("快捷工具需要支持独立窗口");
        }
        let target = self
            .commands
            .iter()
            .find(|c| c.id == entry)
            .ok_or("目标命令不存在")?;
        if target.quick_tool.as_deref() != Some(entry) {
            return Err("目标命令的 quickTool 必须指向自身");
        }
        if target.trigger != Trigger::Invoke || !target.rules.accepts(&[], None) {
            return Err("目标必须是允许无附件启动的 invoke 命令");
        }
        Ok(())
    }
}

impl Plugin {
    #[cfg(test)]
    fn load(directory: &Path, ui: &UiRegistry) -> Result<Self, String> {
        Self::load_record(directory, ui, &mut None)
    }
    fn load_record(
        directory: &Path,
        ui: &UiRegistry,
        id: &mut Option<String>,
    ) -> Result<Self, String> {
        let mut manifest = read_manifest(directory, id)?;
        let web_assets = Arc::new(manifest::web_assets(directory, &manifest)?);
        let frontend = &manifest.frontend;
        let backend = &manifest.backend;
        if let Frontend::NativeRust { ui_id, .. } = frontend
            && ui.factory(ui_id).is_none()
        {
            return Err(format!("frontend.uiId: 未注册的原生插件 UI：{ui_id}。"));
        }
        if let Frontend::NativeRust { width, height, .. } = frontend {
            if *width == Some(0) {
                return Err("frontend.width: 宽度必须为正".into());
            }
            if *height == Some(0) {
                return Err("frontend.height: 高度必须为正".into());
            }
        }
        if let Backend::Python {
            timeout,
            idle_timeout,
            ..
        } = backend
        {
            if timeout.is_some_and(|n| !(1..=300).contains(&n)) {
                return Err("backend.timeout: 允许 1–300 秒".into());
            }
            if idle_timeout.is_some_and(|n| n > 1800) {
                return Err("backend.idleTimeout: 允许 0–1800 秒".into());
            }
        }
        if matches!(backend, Backend::Rust) {
            if !ui.has_backend(&manifest.id) {
                return Err(format!(
                    "backend.runtime: 未注册的 Rust 插件后端：{}。",
                    manifest.id
                ));
            }
            if !matches!(frontend, Frontend::NativeRust { .. }) {
                return Err("frontend.kind: Rust 后端需要原生插件 UI。".into());
            }
        }
        if matches!(frontend, Frontend::None) && matches!(backend, Backend::None) {
            return Err("backend.runtime: 插件至少需要注册原生 UI 或提供 Python 后端。".into());
        }
        if matches!(frontend, Frontend::Declarative) && !matches!(backend, Backend::Python { .. }) {
            return Err("frontend.kind: 声明式面板需要 Python 后端。".into());
        }
        for (i, c) in manifest.commands.iter_mut().enumerate() {
            let mut seen = HashSet::new();
            c.keywords.extend(manifest.keywords.iter().cloned());
            for (j, k) in c.keywords.iter_mut().enumerate() {
                *k = k.trim().to_owned();
                if k.is_empty() {
                    return Err(format!("commands[{i}].keywords[{j}]: 空关键词"));
                }
            }
            c.keywords.retain(|k| seen.insert(k.to_lowercase()));
            if let Some(icon) = &c.icon {
                manifest::check_icon(directory, icon)
                    .map_err(|e| format!("commands[{i}].icon: {e}"))?;
            }
        }
        if manifest.commands.is_empty() {
            return Err("commands: 命令列表不能为空。".into());
        }
        let mut ids = HashSet::new();
        for (index, command) in manifest.commands.iter().enumerate() {
            let field = |name: &str, reason: &str| {
                format!("commands[{index}].{name}: {reason} ({})", command.id)
            };
            if command
                .short_title
                .as_ref()
                .is_some_and(|s| s.trim().is_empty())
            {
                return Err(field("shortTitle", "短标题不能为空"));
            }
            if !valid_id(&command.id) {
                return Err(field("id", "命令 ID 无效"));
            }
            if !ids.insert(&command.id) {
                return Err(field("id", "命令 ID 重复"));
            }
            if command.title.trim().is_empty() {
                return Err(field("title", "标题不能为空"));
            }
            let rule = &command.rules.attachments;
            if rule.max.is_some_and(|max| max < rule.min) {
                return Err(field("match.attachments.max", "上限小于下限"));
            }
            if let Some(i) = rule.extensions.iter().position(|ext| {
                !ext.starts_with('.')
                    || ext.len() < 2
                    || ext.contains(['/', '\\'])
                    || ext.trim() != ext
            }) {
                return Err(field(
                    &format!("match.attachments.extensions[{i}]"),
                    "扩展名必须以点开头且不含路径",
                ));
            }
            if let Some(i) = rule.app_ids.iter().position(|id| id.trim().is_empty()) {
                return Err(field(
                    &format!("match.attachments.appIds[{i}]"),
                    "应用 ID 不能为空",
                ));
            }
            if command.trigger == Trigger::Responsive
                && (!matches!(manifest.backend, Backend::Python { .. })
                    || !matches!(manifest.frontend, Frontend::None))
            {
                return Err(field("trigger", "responsive 需要无面板的 Python 后端"));
            }
            if let Some(entry) = &command.quick_tool {
                manifest
                    .validate_quick_tool(entry)
                    .map_err(|reason| field("quickTool", &format!("{reason}，目标为 {entry}")))?;
            }
        }
        let Backend::Python { entry: path, .. } = &manifest.backend else {
            return Ok(Self {
                prefs: Default::default(),
                manifest,
                entry: None,
                web_assets,
                packages: None,
                fingerprint: scanner::fingerprint(directory)?,
            });
        };
        check_path(directory, path).map_err(|e| format!("backend.entry: {e}"))?;
        let entry = directory
            .join(path)
            .canonicalize()
            .map_err(|e| format!("backend.entry: {e}"))?;
        if !entry.is_file()
            || entry
                .extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("py"))
        {
            return Err("backend.entry: 入口必须是 Python 文件".into());
        }

        Ok(Self {
            prefs: Default::default(),
            manifest,
            entry: Some(entry),
            web_assets,
            packages: None,
            fingerprint: scanner::fingerprint(directory)?,
        })
    }
}

impl Rules {
    fn accepts(&self, attachments: &[&Attachment], window: Option<&WindowContext>) -> bool {
        let rule = &self.attachments;
        let wants_window = rule.kinds.contains(&Kind::Window);
        let count = attachments.len() + usize::from(wants_window && window.is_some());
        (!wants_window || window.is_some())
            && count >= rule.min
            && rule.max.is_none_or(|max| count <= max)
            && (rule.app_ids.is_empty()
                || window.is_some_and(|window| rule.app_ids.iter().any(|id| window.matches_app(id))))
            && attachments.iter().all(|&item| {
                (rule.kinds.is_empty() || rule.kinds.contains(&item.kind()))
                    && (rule.extensions.is_empty() || matches!(item, Attachment::File(path)
                        if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext|
                            rule.extensions.iter().any(|declared| ext.eq_ignore_ascii_case(&declared[1..])))))
            })
    }
}

impl Declaration {
    fn rank(
        &self,
        name: &str,
        raw: &str,
        q: &str,
        feature: Feature,
        attached: bool,
    ) -> Option<(Tier, bool)> {
        let fallback = self.rules.fallback || self.rules.features.contains(&Feature::Text);
        if q.is_empty() {
            if self.rules.query.as_ref().is_some_and(|p| p.0.is_match(raw)) {
                return Some((if fallback { Tier::Fallback } else { Tier::Weak }, false));
            }
            return (attached
                && self.rules.query.is_none()
                && self.rules.features.is_empty()
                && self.rules.attachments != AttachmentRule::default())
            .then_some((
                if self.rules.fallback {
                    Tier::Fallback
                } else {
                    Tier::Regular
                },
                false,
            ));
        }
        let mut name_match = false;
        for value in [name, self.title.as_str()]
            .into_iter()
            .chain(self.keywords.iter().map(String::as_str))
        {
            let text = value.to_lowercase();
            let forms = q.is_ascii().then(|| pinyin_forms(value)).flatten();
            if text == q
                || forms
                    .as_ref()
                    .is_some_and(|(full, abbr)| q == full || q == abbr)
            {
                return Some((Tier::PinnedExact, true));
            }
            // A number embedded in a name (e.g. 64 in Base64) is a poor signal.
            name_match |= text.starts_with(q)
                || (!fallback && feature != Feature::Number && text.contains(q))
                || forms.is_some_and(|(full, abbr)| {
                    q.len() >= 2 && (full.starts_with(q) || abbr.starts_with(q))
                });
        }
        let matches_feature = self.rules.features.iter().any(|&f| feature.matches(f));
        let content = if fallback {
            Tier::Fallback
        } else if matches_feature {
            match feature {
                Feature::Number | Feature::Base64 => Tier::Weak,
                Feature::English | Feature::Chinese | Feature::Text => Tier::Fallback,
                _ => Tier::Strong,
            }
        } else {
            Tier::Weak
        };
        let matched =
            matches_feature || self.rules.query.as_ref().is_some_and(|p| p.0.is_match(raw));
        if name_match && (!matched || content >= Tier::Regular) {
            return Some((Tier::Regular, true));
        }
        matched.then_some((content, false))
    }
}

pub fn log_diagnostics(messages: &[String]) {
    if messages.is_empty() {
        return;
    }
    let path = crate::platform::data_dir().map(|directory| directory.join("plugins.log"));
    log_to(path.as_deref(), messages);
}

pub fn plugin_log(data: &Path, id: &str) -> PathBuf {
    data.join("plugin-data")
        .join(id)
        .join("logs")
        .join("runtime.log")
}

fn log_to(path: Option<&Path>, messages: &[String]) {
    let write = || -> io::Result<()> {
        use std::io::Write;

        let path = path.ok_or_else(|| io::Error::other("找不到数据目录"))?;
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = WRITER.lock().unwrap_or_else(|e| e.into_inner());
        const LIMIT: usize = 2 * 1024 * 1024;
        let mut line = messages.join("\n");
        line.truncate(line.floor_char_boundary(LIMIT - 1));
        line.push('\n');
        if path
            .metadata()
            .is_ok_and(|m| m.len() + line.len() as u64 > LIMIT as u64)
        {
            let one = path.with_extension("log.1");
            let two = path.with_extension("log.2");
            if one.exists() {
                fs::rename(&one, two)?;
            }
            fs::rename(path, one)?;
        }
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        log.write_all(line.as_bytes())
    };
    if let Err(error) = write() {
        eprintln!("无法写入插件日志：{error}");
    }
}
