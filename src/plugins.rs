mod python;
#[cfg(test)]
mod tests;

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::Deserialize;

use crate::search::pinyin_forms;

pub use python::{Task, TaskEvent};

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
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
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
        }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CommandId {
    plugin: String,
    command: String,
}

impl CommandId {
    pub fn usage_key(&self) -> String {
        format!("command:{}/{}", self.plugin, self.command)
    }

    pub(crate) fn is_translation(&self) -> bool {
        self.plugin == "translation"
    }

    pub(crate) fn is_color_preview(&self) -> bool {
        self.plugin == "utilities" && self.command == "color"
    }
}

pub struct Command<'a> {
    pub id: CommandId,
    pub title: &'a str,
    pub description: &'a str,
    pub trigger: Trigger,
    pub is_fallback: bool,
    pub uses_keyword: bool,
}

impl Command<'_> {
    pub fn matches_title(&self, normalized_query: &str) -> bool {
        self.title.to_lowercase() == normalized_query
            || matches_pinyin(self.title, normalized_query, false)
    }
}

#[derive(Default)]
pub struct Registry {
    plugins: Vec<Plugin>,
}

struct Plugin {
    manifest: Manifest,
    entry: PathBuf,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    id: String,
    runtime: Runtime,
    entry: PathBuf,
    commands: Vec<Declaration>,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Runtime {
    Python,
}

#[derive(Clone, Copy, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    #[default]
    Invoke,
    Responsive,
}

#[derive(Deserialize)]
struct Declaration {
    id: String,
    title: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    trigger: Trigger,
    #[serde(rename = "match")]
    rules: Rules,
}

#[derive(Deserialize)]
struct Rules {
    #[serde(default)]
    attachments: AttachmentRule,
    query: QueryRule,
}

#[derive(Default, Deserialize)]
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

#[derive(Deserialize)]
#[serde(tag = "mode", rename_all = "lowercase")]
enum QueryRule {
    Any,
    Empty,
    Exact { values: Vec<String> },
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
    pub fn load(root: &Path) -> (Self, Vec<String>) {
        let mut errors = Vec::new();
        let entries = match fs::read_dir(root) {
            Ok(entries) => entries,
            Err(error) => {
                return (
                    Self::default(),
                    vec![format!("{}: {error}", root.display())],
                );
            }
        };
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
            match Plugin::load(&directory) {
                Ok(plugin) if ids.insert(plugin.manifest.id.clone()) => plugins.push(plugin),
                Ok(plugin) => errors.push(format!(
                    "{}: 插件 ID 重复 ({})",
                    directory.display(),
                    plugin.manifest.id
                )),
                Err(error) => errors.push(format!("{}: {error}", directory.display())),
            }
        }
        (Self { plugins }, errors)
    }

    pub fn matching(&self, query: &str, attachments: &[&Attachment]) -> Vec<Command<'_>> {
        let query = query.trim().to_lowercase();
        let mut matches: Vec<_> = self
            .plugins
            .iter()
            .flat_map(|plugin| {
                let query = &query;
                plugin.manifest.commands.iter().filter_map(move |command| {
                    command
                        .rules
                        .matches(&command.title, query, attachments)
                        .then(|| Command {
                            id: CommandId {
                                plugin: plugin.manifest.id.clone(),
                                command: command.id.clone(),
                            },
                            title: &command.title,
                            description: &command.description,
                            trigger: command.trigger,
                            is_fallback: matches!(command.rules.query, QueryRule::Language { .. }),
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
        ctx: eframe::egui::Context,
    ) -> Result<Task, String> {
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
        let inputs: Vec<_> = attachments.iter().collect();
        if !command
            .rules
            .matches(&command.title, &query.trim().to_lowercase(), &inputs)
        {
            return Err("当前附件或输入已不符合命令条件。".into());
        }
        match plugin.manifest.runtime {
            Runtime::Python => {
                python::start(plugin.entry.clone(), id.command, query, attachments, ctx)
            }
        }
    }
}

impl Plugin {
    fn load(directory: &Path) -> Result<Self, String> {
        let manifest: Manifest = serde_json::from_slice(
            &fs::read(directory.join("plugin.json")).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        if manifest.schema_version != 1 || !valid_id(&manifest.id) || manifest.commands.is_empty() {
            return Err("插件版本、ID 或命令列表无效。".into());
        }
        let mut ids = HashSet::new();
        for command in &manifest.commands {
            if !valid_id(&command.id)
                || !ids.insert(&command.id)
                || command.title.trim().is_empty()
                || !command.rules.valid()
            {
                return Err(format!("命令声明无效 ({})。", command.id));
            }
        }
        if !manifest
            .entry
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
        {
            return Err("入口必须是插件目录内的相对路径。".into());
        }
        let directory = directory
            .canonicalize()
            .map_err(|error| error.to_string())?;
        let entry = directory
            .join(&manifest.entry)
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
        Ok(Self { manifest, entry })
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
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
                QueryRule::Exact { values } | QueryRule::Prefix { values } => {
                    !values.is_empty() && values.iter().all(|value| !value.trim().is_empty())
                }
                QueryRule::Keyword { values } => {
                    !values.is_empty()
                        && values
                            .iter()
                            .all(|value| value.split_whitespace().count() == 1)
                }
                QueryRule::Characters { allowed } => !allowed.trim().is_empty(),
                QueryRule::Any | QueryRule::Empty | QueryRule::Language { .. } => true,
            }
    }

    fn matches(&self, title: &str, query: &str, attachments: &[&Attachment]) -> bool {
        let rule = &self.attachments;
        attachments.len() >= rule.min
            && rule.max.is_none_or(|max| attachments.len() <= max)
            && (rule.app_ids.is_empty() || !attachments.is_empty())
            && attachments.iter().all(|&item| {
                (rule.kinds.is_empty() || rule.kinds.contains(&item.kind()))
                    // The current attachment sources never supply a running application.
                    && rule.app_ids.is_empty()
                    && (rule.extensions.is_empty() || matches!(item, Attachment::File(path)
                        if path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext|
                            rule.extensions.iter().any(|declared| ext.eq_ignore_ascii_case(&declared[1..])))))
            })
            && match &self.query {
                QueryRule::Any => true,
                QueryRule::Empty => query.is_empty(),
                QueryRule::Exact { values } => values.iter().any(|value| query == value.trim().to_lowercase())
                    || matches_pinyin(title, query, false)
                    || values.iter().any(|value| matches_pinyin(value, query, false)),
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
    let write = || -> std::io::Result<()> {
        use std::io::Write;

        let directory =
            crate::platform::data_dir().ok_or_else(|| std::io::Error::other("找不到数据目录"))?;
        fs::create_dir_all(&directory)?;
        let mut log = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(directory.join("plugins.log"))?;
        writeln!(log, "{}", messages.join("\n"))
    };
    if let Err(error) = write() {
        eprintln!("无法写入插件日志：{error}\n{}", messages.join("\n"));
    }
}
