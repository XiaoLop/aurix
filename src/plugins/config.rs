use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) const API_KEY: &str = "AURIX_VOLCENGINE_API_KEY";
const LEGACY_API_KEY: &str = "XL_TOOLS_VOLCENGINE_API_KEY";
const AZURE_API_KEY: &str = "AURIX_AZURE_TRANSLATOR_KEY";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranslationService {
    Volcengine,
    Azure,
}

impl TranslationService {
    pub fn id(self) -> &'static str {
        match self {
            Self::Volcengine => "volcengine",
            Self::Azure => "azure",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Volcengine => "火山引擎",
            Self::Azure => "Azure Translator",
        }
    }
}

pub struct PluginConfig {
    pub(super) user_file: Option<PathBuf>,
    pub(super) bundled_file: PathBuf,
}

impl PluginConfig {
    pub fn new(data_dir: Option<&Path>, resource_root: &Path) -> Self {
        Self {
            user_file: data_dir.map(|path| path.join(".env")),
            bundled_file: resource_root.join(".env"),
        }
    }

    pub fn write_path(&self) -> &Path {
        self.user_file.as_deref().unwrap_or(&self.bundled_file)
    }

    pub(super) fn environment_files(&self) -> Vec<PathBuf> {
        self.user_file
            .iter()
            .filter(|path| **path != self.bundled_file)
            .chain(std::iter::once(&self.bundled_file))
            .cloned()
            .collect()
    }

    pub fn api_key(&self) -> io::Result<String> {
        let user = read_optional(self.write_path())?;
        if let Some(value) = value(&user, API_KEY) {
            return Ok(value.to_owned());
        }
        let program = if self.write_path() == self.bundled_file {
            String::new()
        } else {
            read_optional(&self.bundled_file)?
        };
        Ok(std::env::var(API_KEY)
            .ok()
            .or_else(|| value(&program, API_KEY).map(str::to_owned))
            .or_else(|| std::env::var(LEGACY_API_KEY).ok())
            .or_else(|| {
                value(&user, LEGACY_API_KEY)
                    .or_else(|| value(&program, LEGACY_API_KEY))
                    .map(str::to_owned)
            })
            .unwrap_or_default())
    }

    pub fn save_api_key(&self, key: &str) -> io::Result<()> {
        if key.chars().any(char::is_control) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "密钥不能包含控制字符。",
            ));
        }
        let path = self.write_path();
        let current = read_optional(path)?;
        let updated = update(&current, key.trim());
        if current == updated {
            return Ok(());
        }
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        atomic_write(path, updated.as_bytes())
    }

    pub fn configured_translation_services(&self) -> Vec<TranslationService> {
        self.configured_translation_services_with_env(|key| std::env::var(key).ok())
    }

    fn configured_translation_services_with_env(
        &self,
        mut env_var: impl FnMut(&str) -> Option<String>,
    ) -> Vec<TranslationService> {
        let user = read_optional(self.write_path()).unwrap_or_default();
        let bundled = if self.write_path() == self.bundled_file {
            String::new()
        } else {
            read_optional(&self.bundled_file).unwrap_or_default()
        };
        let has_key = |value: Option<&str>| value.is_some_and(|text| !text.trim().is_empty());

        let volcengine = if let Some(value) = value(&user, API_KEY) {
            !value.trim().is_empty()
        } else if let Some(value) = env_var(API_KEY) {
            !value.trim().is_empty()
        } else if let Some(value) = value(&bundled, API_KEY) {
            !value.trim().is_empty()
        } else if let Some(value) = env_var(LEGACY_API_KEY) {
            !value.trim().is_empty()
        } else {
            has_key(value(&user, LEGACY_API_KEY).or_else(|| value(&bundled, LEGACY_API_KEY)))
        };

        let azure = if let Some(value) = env_var(AZURE_API_KEY) {
            !value.trim().is_empty()
        } else if let Some(value) = value(&user, AZURE_API_KEY) {
            !value.trim().is_empty()
        } else {
            has_key(value(&bundled, AZURE_API_KEY))
        };

        let mut services = Vec::new();
        if volcengine {
            services.push(TranslationService::Volcengine);
        }
        if azure {
            services.push(TranslationService::Azure);
        }
        services
    }
}

pub(super) fn managed_api_key(path: &Path) -> Option<String> {
    value(&read_optional(path).ok()?, API_KEY).map(str::to_owned)
}

pub(super) fn redact_api_key(text: &str, managed: Option<&str>) -> String {
    let mut redacted = text.to_owned();
    for key in [
        managed.map(str::to_owned),
        std::env::var(API_KEY).ok(),
        std::env::var(LEGACY_API_KEY).ok(),
    ]
    .into_iter()
    .flatten()
    .filter(|key| !key.is_empty())
    {
        redacted = redacted.replace(&key, "[密钥已隐藏]");
    }
    redacted
}
fn read_optional(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

fn assignment(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once('=')?;
    Some((name.trim(), value.trim()))
}

fn value<'a>(source: &'a str, key: &str) -> Option<&'a str> {
    let raw = source
        .trim_start_matches('\u{feff}')
        .lines()
        .filter_map(assignment)
        .filter_map(|(name, raw)| (name == key).then_some(raw))
        .last()?;
    if raw.starts_with(['\'', '"']) {
        raw.get(1..raw.len().saturating_sub(1))
            .filter(|_| raw.as_bytes().first() == raw.as_bytes().last())
    } else {
        Some(raw)
    }
}

fn update(source: &str, key: &str) -> String {
    let contents = source.strip_prefix('\u{feff}').unwrap_or(source);
    let newline = if contents.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut output = String::with_capacity(source.len() + key.len() + API_KEY.len() + 8);
    if source.starts_with('\u{feff}') {
        output.push('\u{feff}');
    }
    let replacement = format!("{API_KEY}=\"{key}\"");
    let mut updated = false;
    for line in contents.split_inclusive('\n') {
        if assignment(line).is_some_and(|(name, _)| name == API_KEY) {
            if !updated {
                output.push_str(&replacement);
                if line.ends_with('\n') {
                    output.push_str(if line.ends_with("\r\n") { "\r\n" } else { "\n" });
                }
                updated = true;
            }
        } else {
            output.push_str(line);
        }
    }
    if !updated {
        if !contents.is_empty() && !contents.ends_with('\n') {
            output.push_str(newline);
        }
        output.push_str(&replacement);
        output.push_str(newline);
    }
    output
}

fn atomic_write(path: &Path, content: &[u8]) -> io::Result<()> {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary = path.with_file_name(format!(".aurix-env-{}-{nonce}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let written = file.write_all(content).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

pub fn diagnostics_tail(path: &Path) -> io::Result<String> {
    const LIMIT: u64 = 64 * 1024;
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(String::new()),
        Err(error) => return Err(error),
    };
    let start = file.metadata()?.len().saturating_sub(LIMIT);
    file.seek(SeekFrom::Start(start))?;
    let mut buffer = Vec::new();
    file.take(LIMIT).read_to_end(&mut buffer)?;
    let text = String::from_utf8_lossy(&buffer);
    let complete = if start == 0 {
        &text
    } else {
        text.split_once('\n').map_or("", |(_, remaining)| remaining)
    };
    let mut lines: Vec<_> = complete.lines().rev().take(100).collect();
    lines.reverse();
    Ok(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_saves_key_and_preserves_other_lines_bom_and_newlines() {
        let root = std::env::temp_dir().join(format!("aurix-plugin-keys-{}", std::process::id()));
        let data = root.join("data");
        let config = PluginConfig::new(Some(&data), &root);
        fs::create_dir_all(&data).unwrap();
        let original = format!(
            "\u{feff}# keep\r\nOTHER=unchanged\r\n{API_KEY}=outdated\r\n{API_KEY}=duplicate\r\n"
        );
        fs::write(config.write_path(), original).unwrap();
        config.save_api_key("synthetic='new#value'").unwrap();
        assert_eq!(config.api_key().unwrap(), "synthetic='new#value'");
        assert_eq!(
            fs::read_to_string(config.write_path()).unwrap(),
            format!("\u{feff}# keep\r\nOTHER=unchanged\r\n{API_KEY}=\"synthetic='new#value'\"\r\n"),
        );
        assert!(config.save_api_key("invalid\nOTHER=changed").is_err());
        assert_eq!(config.api_key().unwrap(), "synthetic='new#value'");
        config.save_api_key("").unwrap();
        assert!(config.api_key().unwrap().is_empty());
        let log = data.join("plugins.log");
        fs::write(
            &log,
            format!(
                "{}\n[translation] synthetic authentication failure\n",
                "x".repeat(100_000)
            ),
        )
        .unwrap();
        assert_eq!(
            diagnostics_tail(&log).unwrap(),
            "[translation] synthetic authentication failure"
        );
        fs::remove_file(log).unwrap();
        fs::remove_file(config.write_path()).unwrap();
        fs::remove_dir(data).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn configured_translation_services_reflect_available_keys_and_precedence() {
        let root = std::env::temp_dir().join(format!(
            "aurix-translation-services-{}",
            std::process::id()
        ));
        let data = root.join("data");
        let config = PluginConfig::new(Some(&data), &root);
        fs::create_dir_all(&data).unwrap();

        assert!(config
            .configured_translation_services_with_env(|_| None)
            .is_empty());

        fs::write(&config.bundled_file, format!("{AZURE_API_KEY}=bundled-az\n")).unwrap();
        assert_eq!(
            config.configured_translation_services_with_env(|_| None),
            vec![TranslationService::Azure]
        );

        config.save_api_key("volc-key").unwrap();
        assert_eq!(
            config.configured_translation_services_with_env(|_| None),
            vec![TranslationService::Volcengine, TranslationService::Azure]
        );

        // User .env clearing Volcengine overrides inherited env var, matching Python worker launch.
        config.save_api_key("").unwrap();
        assert_eq!(
            config.configured_translation_services_with_env(|key| {
                (key == API_KEY).then(|| "inherited-volc".into())
            }),
            vec![TranslationService::Azure]
        );

        fs::remove_file(&config.bundled_file).unwrap();
        fs::remove_file(config.write_path()).unwrap();
        fs::remove_dir(data).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
