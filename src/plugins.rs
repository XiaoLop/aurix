mod config;
pub use aurix_plugin_sdk::{panel, valid_id};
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

use crate::{platform::WindowContext, search::pinyin_forms};

use aurix_plugin_sdk::RpcTask;
pub use aurix_plugin_sdk::{PanelTask as Task, TaskEvent};
pub use config::{PluginConfig, diagnostics_tail};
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

    pub fn usage_key(&self) -> String {
        format!("command:{}/{}", self.plugin, self.command)
    }
}

pub struct Command<'a> {
    pub id: CommandId,
    pub title: &'a str,
    pub description: &'a str,
    pub trigger: Trigger,
    pub is_fallback: bool,
    pub is_text_fallback: bool,
    pub uses_keyword: bool,
    pub preview: Option<PreviewKind>,
}

pub struct SlashCommand<'a> {
    pub id: CommandId,
    pub title: &'a str,
    pub description: &'a str,
    pub keywords: &'a [String],
}

impl Command<'_> {
    pub fn matches_title(&self, normalized_query: &str) -> bool {
        self.title.to_lowercase() == normalized_query
            || matches_pinyin(self.title, normalized_query, false)
    }
}

#[derive(Default)]
pub struct Registry {
    root: PathBuf,
    plugins: Vec<Plugin>,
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

#[derive(PartialEq, Eq)]
struct Plugin {
    manifest: Manifest,
    entry: Option<PathBuf>,
    entry_stamp: Option<FileStamp>,
}

#[derive(PartialEq, Eq)]
struct Manifest {
    id: String,
    frontend: Frontend,
    backend: Backend,
    commands: Vec<Declaration>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestFile {
    schema_version: u32,
    id: String,
    runtime: Option<LegacyRuntime>,
    entry: Option<PathBuf>,
    frontend: Option<Frontend>,
    backend: Option<Backend>,
    commands: Vec<Declaration>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum LegacyRuntime {
    Python,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FrontendMode {
    Embedded,
    Detached,
    #[default]
    EmbeddedOrDetached,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Frontend {
    NativeRust {
        #[serde(rename = "uiId")]
        ui_id: String,
        #[serde(default)]
        mode: FrontendMode,
    },
    Declarative,
    None,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(tag = "runtime", rename_all = "snake_case")]
enum Backend {
    Python { entry: PathBuf },
    Rust,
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
struct Declaration {
    #[serde(rename = "quickTool")]
    quick_tool: Option<String>,
    id: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    trigger: Trigger,
    preview: Option<PreviewKind>,
    #[serde(rename = "match")]
    rules: Rules,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Rules {
    #[serde(default)]
    attachments: AttachmentRule,
    query: QueryRule,
}

#[derive(Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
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

#[derive(Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", rename_all = "lowercase")]
enum QueryRule {
    Any,
    Empty,
    Text,
    Exact {
        values: Vec<String>,
        #[serde(default, rename = "allowEmpty")]
        allow_empty: bool,
    },
    Prefix { values: Vec<String> },
    Keyword { values: Vec<String> },
    Characters { allowed: String },
    Language { language: QueryLanguage },
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum QueryLanguage {
    Any,
    Zh,
    En,
}

pub fn english_text(text: &str) -> bool {
    matches!(QueryLanguage::detect(text), Some(QueryLanguage::En))
}
impl QueryLanguage {
    fn detect(query: &str) -> Option<Self> {
        let mut has_latin = false;
        for ch in query.chars() {
            if matches!(
                ch,
                '\u{3400}'..='\u{4DBF}'
                    | '\u{4E00}'..='\u{9FFF}'
                    | '\u{F900}'..='\u{FAFF}'
                    | '\u{20000}'..='\u{2FA1F}'
                    | '\u{30000}'..='\u{323AF}'
            ) {
                return Some(Self::Zh);
            }
            has_latin |= ch.is_ascii_alphabetic() || matches!(ch, 'Ａ'..='Ｚ' | 'ａ'..='ｚ');
        }
        has_latin.then_some(Self::En)
    }
}

impl Registry {
    pub fn command_id(&self, plugin: &str, command: &str) -> CommandId {
        CommandId {
            plugin: plugin.into(),
            command: command.into(),
        }
    }

    pub fn frontend(&self, id: &CommandId) -> Option<(ui_registry::UiFactory, FrontendMode)> {
        let (plugin, _) = self.command(id).ok()?;
        match &plugin.manifest.frontend {
            Frontend::NativeRust { ui_id, mode } => Some((self.ui.factory(ui_id)?, *mode)),
            _ => None,
        }
    }

    #[cfg(test)]
    pub fn preview_kind(&self, id: &CommandId) -> Option<PreviewKind> {
        self.command(id).ok()?.1.preview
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
        match plugin.manifest.backend {
            Backend::Python { .. } => self.workers.rpc(
                plugin,
                &self.root,
                id.command.clone(),
                method.to_owned(),
                params,
                ctx,
            ),
            Backend::Rust => self.ui.call(&id.plugin, method, params, ctx),
            Backend::None => Err("此插件没有后端。".into()),
        }
    }

    pub fn loaded_plugins(&self) -> impl Iterator<Item = (&str, usize)> {
        self.plugins
            .iter()
            .map(|plugin| (plugin.manifest.id.as_str(), plugin.manifest.commands.len()))
    }

    pub fn load(root: &Path) -> (Self, Vec<String>) {
        Self::load_with_ui(root, UiRegistry::built_in())
    }

    pub fn load_with_ui(root: &Path, ui: UiRegistry) -> (Self, Vec<String>) {
        let (plugins, errors) = match Self::scan(root, &ui) {
            Ok(result) => result,
            Err(error) => (Vec::new(), vec![error]),
        };
        (
            Self {
                root: root.to_owned(),
                plugins,
                ui,
                environment: environment_stamps(root),
                ..Self::default()
            },
            errors,
        )
    }

    fn scan(root: &Path, ui: &UiRegistry) -> Result<(Vec<Plugin>, Vec<String>), String> {
        let mut errors = Vec::new();
        let entries = fs::read_dir(root).map_err(|error| format!("{}: {error}", root.display()))?;
        let mut directories = Vec::new();
        for entry in entries {
            match entry.and_then(|entry| Ok((entry.file_type()?, entry.path()))) {
                Ok((kind, path)) if kind.is_dir() => directories.push(path),
                Ok(_) => {}
                Err(error) => errors.push(error.to_string()),
            }
        }
        directories.sort();
        let mut plugins = Vec::new();
        let mut ids = HashSet::new();
        for directory in directories {
            match Plugin::load(&directory, ui) {
                Ok(plugin) if ids.insert(plugin.manifest.id.clone()) => plugins.push(plugin),
                Ok(plugin) => errors.push(format!(
                    "{}: 插件 ID 重复 ({})",
                    directory.display(),
                    plugin.manifest.id
                )),
                Err(error) => errors.push(format!("{}: {error}", directory.display())),
            }
        }
        Ok((plugins, errors))
    }

    pub fn reload(&mut self) -> ReloadReport {
        let report = match Self::scan(&self.root, &self.ui) {
            Ok((plugins, diagnostics)) => {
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
                let environment = environment_stamps(&self.root);
                if self.environment != environment {
                    self.environment = environment;
                    workers.extend(
                        self.plugins
                            .iter()
                            .filter(|plugin| plugin.entry.is_some())
                            .map(|plugin| plugin.manifest.id.clone()),
                    );
                }
                let workers: Vec<_> = workers.iter().map(String::as_str).collect();
                self.refresh_workers(Some(&workers));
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
        };
        log_diagnostics(&report.diagnostics);
        report
    }

    /// Call after committing plugin configuration writes. `None` refreshes all workers.
    pub fn refresh_workers(&mut self, ids: Option<&[&str]>) {
        if ids.is_some_and(|ids| ids.is_empty()) {
            return;
        }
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
        let (_, declaration) = self.command(id).ok()?;
        let entry = declaration.quick_tool.as_deref()?;
        let target = self.command_id(id.plugin(), entry);
        let (_, command) = self.command(&target).ok()?;
        let (_, mode) = self.frontend(&target)?;
        (command.quick_tool.as_deref() == Some(entry)
            && command.rules.attachments.min == 0
            && command.trigger == Trigger::Invoke
            && mode != FrontendMode::Embedded)
            .then(|| format!("{}/{entry}", id.plugin()))
    }

    pub fn tools(&self) -> Vec<(String, String, String)> {
        self.plugins
            .iter()
            .flat_map(|p| {
                p.manifest.commands.iter().filter_map(move |c| {
                    if c.quick_tool.as_ref() != Some(&c.id) {
                        return None;
                    }
                    let key = self.tool_key(&self.command_id(&p.manifest.id, &c.id))?;
                    Some((key, c.title.clone(), c.description.clone()))
                })
            })
            .collect()
    }
    pub fn slash_commands(&self) -> Vec<SlashCommand<'_>> {
        self.plugins
            .iter()
            .flat_map(|plugin| {
                plugin.manifest.commands.iter().filter_map(move |command| {
                    let QueryRule::Keyword { values } = &command.rules.query else {
                        return None;
                    };
                    if command.rules.attachments.min > 0
                        || command.rules.attachments.kinds.contains(&Kind::Window)
                        || !values.iter().any(|value| value.trim().starts_with('/'))
                    {
                        return None;
                    }
                    Some(SlashCommand {
                        id: CommandId {
                            plugin: plugin.manifest.id.clone(),
                            command: command.id.clone(),
                        },
                        title: &command.title,
                        description: &command.description,
                        keywords: values,
                    })
                })
            })
            .collect()
    }

    pub fn matching(
        &self,
        query: &str,
        attachments: &[&Attachment],
        window: Option<&WindowContext>,
    ) -> Vec<Command<'_>> {
        let query = query.trim().to_lowercase();
        let mut matches: Vec<_> = self
            .plugins
            .iter()
            .flat_map(|plugin| {
                let query = &query;
                plugin.manifest.commands.iter().filter_map(move |command| {
                    command
                        .rules
                        .matches(&command.title, query, attachments, window)
                        .then(|| Command {
                            id: CommandId {
                                plugin: plugin.manifest.id.clone(),
                                command: command.id.clone(),
                            },
                            title: &command.title,
                            description: &command.description,
                            trigger: command.trigger,
                            is_fallback: matches!(
                                command.rules.query,
                                QueryRule::Language { .. } | QueryRule::Text
                            ),
                            is_text_fallback: matches!(command.rules.query, QueryRule::Text),
                            preview: command.preview,
                            uses_keyword: matches!(command.rules.query, QueryRule::Keyword { .. }),
                        })
                })
            })
            .collect();
        if !query.is_empty() {
            matches.sort_by_cached_key(|command| !command.matches_title(&query));
        }
        matches
    }

    pub fn start(
        &self,
        id: CommandId,
        query: String,
        attachments: Vec<Attachment>,
        window: Option<&WindowContext>,
        ctx: eframe::egui::Context,
    ) -> Result<Task, String> {
        self.submit(id, query, attachments, window, None, ctx)
    }

    pub fn act(
        &self,
        id: CommandId,
        query: String,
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
        self.submit(id, query, attachments, window, Some(action), ctx)
    }

    fn submit(
        &self,
        id: CommandId,
        query: String,
        mut attachments: Vec<Attachment>,
        window: Option<&WindowContext>,
        action: Option<PanelAction>,
        ctx: eframe::egui::Context,
    ) -> Result<Task, String> {
        let (plugin, command) = self.command(&id)?;
        let inputs: Vec<_> = attachments.iter().collect();
        if !command.rules.matches(
            &command.title,
            &query.trim().to_lowercase(),
            &inputs,
            window,
        ) {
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
                            command_id: id.command,
                            query,
                            attachments,
                            kind: action.map_or(python::RequestKind::Invoke, |action| {
                                python::RequestKind::Action { action }
                            }),
                        },
                        ctx,
                    )
                    .inspect_err(|error| log_diagnostics(&[format!("[{id_for_log}] {error}")]))
            }
            _ => Err("此命令不支持 Python 调用。".into()),
        }
    }
    fn command(&self, id: &CommandId) -> Result<(&Plugin, &Declaration), String> {
        let plugin = self
            .plugins
            .iter()
            .find(|plugin| plugin.manifest.id == id.plugin)
            .ok_or("找不到所选插件。")?;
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

impl Plugin {
    fn load(directory: &Path, ui: &UiRegistry) -> Result<Self, String> {
        let file: ManifestFile = serde_json::from_slice(
            &fs::read(directory.join("plugin.json")).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let (frontend, backend) = match file.schema_version {
            1 => {
                let (Some(LegacyRuntime::Python), Some(entry)) = (file.runtime, file.entry) else {
                    return Err("旧版清单需要 Python runtime 和 entry。".into());
                };
                (Frontend::Declarative, Backend::Python { entry })
            }
            2 => (
                file.frontend.unwrap_or(Frontend::None),
                file.backend.unwrap_or(Backend::None),
            ),
            _ => return Err("插件清单版本不受支持。".into()),
        };
        if let Frontend::NativeRust { ui_id, .. } = &frontend
            && ui.factory(ui_id).is_none()
        {
            return Err(format!("未注册的原生插件 UI：{ui_id}。"));
        }
        if matches!(backend, Backend::Rust) {
            if !ui.has_backend(&file.id) {
                return Err(format!("未注册的 Rust 插件后端：{}。", file.id));
            }
            if !matches!(frontend, Frontend::NativeRust { .. }) {
                return Err("Rust 后端需要原生插件 UI。".into());
            }
        }
        if matches!(frontend, Frontend::None) && matches!(backend, Backend::None) {
            return Err("插件至少需要注册原生 UI 或提供 Python 后端。".into());
        }
        if matches!(frontend, Frontend::Declarative) && !matches!(backend, Backend::Python { .. }) {
            return Err("声明式面板需要 Python 后端。".into());
        }
        let manifest = Manifest {
            id: file.id,
            frontend,
            backend,
            commands: file.commands,
        };
        if !valid_id(&manifest.id) || manifest.commands.is_empty() {
            return Err("插件版本、ID 或命令列表无效。".into());
        }
        let mut ids = HashSet::new();
        for command in &manifest.commands {
            if !valid_id(&command.id)
                || !ids.insert(&command.id)
                || command.title.trim().is_empty()
                || !command.rules.valid()
                || (command.trigger == Trigger::Responsive
                    && (!matches!(manifest.backend, Backend::Python { .. })
                        || matches!(manifest.frontend, Frontend::NativeRust { .. })))
            {
                return Err(format!("命令声明无效 ({})。", command.id));
            }
        }
        let Backend::Python { entry: path } = &manifest.backend else {
            return Ok(Self {
                manifest,
                entry: None,
                entry_stamp: None,
            });
        };
        if !path
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return Err("入口必须是插件目录内的相对路径。".into());
        }
        let directory = directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let entry = directory
            .join(path)
            .canonicalize()
            .map_err(|error| error.to_string())?;
        if !entry.starts_with(&directory)
            || !entry.is_file()
            || entry
                .extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("py"))
        {
            return Err("入口必须是插件目录内的 Python 文件。".into());
        }
        let entry_stamp = file_stamp(&entry);
        Ok(Self {
            manifest,
            entry: Some(entry),
            entry_stamp,
        })
    }
}

impl Rules {
    fn valid(&self) -> bool {
        let rule = &self.attachments;
        rule.max.is_none_or(|max| max >= rule.min)
            && rule
                .extensions
                .iter()
                .all(|ext| ext.starts_with('.') && ext.len() > 1)
            && rule.app_ids.iter().all(|id| !id.trim().is_empty())
            && match &self.query {
                QueryRule::Exact { values, .. } | QueryRule::Prefix { values } => {
                    !values.is_empty() && values.iter().all(|value| !value.trim().is_empty())
                }
                QueryRule::Keyword { values } => {
                    !values.is_empty()
                        && values
                            .iter()
                            .all(|value| value.split_whitespace().count() == 1)
                }
                QueryRule::Characters { allowed } => !allowed.trim().is_empty(),
                QueryRule::Any | QueryRule::Empty | QueryRule::Text | QueryRule::Language { .. } => {
                    true
                }
            }
    }

    fn matches(
        &self,
        title: &str,
        query: &str,
        attachments: &[&Attachment],
        window: Option<&WindowContext>,
    ) -> bool {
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
            && match &self.query {
                QueryRule::Any => true,
                QueryRule::Empty => query.is_empty(),
                QueryRule::Text => query.chars().any(char::is_alphanumeric),
                QueryRule::Exact {
                    values,
                    allow_empty,
                } => {
                    (*allow_empty && query.is_empty())
                        || values.iter().any(|value| query == value.trim().to_lowercase())
                        || matches_pinyin(title, query, false)
                        || values.iter().any(|value| matches_pinyin(value, query, false))
                }
                QueryRule::Prefix { values } => values.iter().any(|value| query.starts_with(&value.trim().to_lowercase()))
                    || matches_pinyin(title, query, false)
                    || values.iter().any(|value| matches_pinyin(value, query, true)),
                QueryRule::Keyword { values } => query.split_whitespace().next().is_some_and(|keyword| {
                    values.iter().any(|value| keyword == value.trim().to_lowercase())
                }),
                QueryRule::Characters { allowed } => !query.is_empty()
                    && query.chars().all(|ch| ch.is_whitespace() || allowed.contains(ch)),
                QueryRule::Language { language: QueryLanguage::Any } => query.chars().any(char::is_alphabetic),
                QueryRule::Language { language } => QueryLanguage::detect(query).as_ref() == Some(language),
            }
    }
}

fn matches_pinyin(name: &str, query: &str, prefix: bool) -> bool {
    pinyin_forms(name).is_some_and(|(full, initials)| {
        [full, initials].iter().any(|form| {
            if prefix {
                query == form
                    || query
                        .strip_prefix(form)
                        .is_some_and(|rest| rest.starts_with(char::is_whitespace))
            } else {
                query == form
            }
        })
    })
}

pub fn log_diagnostics(messages: &[String]) {
    if messages.is_empty() {
        return;
    }
    let path = crate::platform::data_dir().map(|directory| directory.join("plugins.log"));
    log_to(path.as_deref(), messages);
}

fn log_to(path: Option<&Path>, messages: &[String]) {
    let write = || -> io::Result<()> {
        use std::io::Write;

        let path = path.ok_or_else(|| io::Error::other("找不到数据目录"))?;
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)?;
        log.write_all(format!("{}\n", messages.join("\n")).as_bytes())
    };
    if let Err(error) = write() {
        eprintln!("无法写入插件日志：{error}\n{}", messages.join("\n"));
    }
}
