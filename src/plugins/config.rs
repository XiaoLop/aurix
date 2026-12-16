use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) const API_KEY: &str = "AURIX_VOLCENGINE_API_KEY";
const LEGACY_API_KEY: &str = "XL_TOOLS_VOLCENGINE_API_KEY";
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

    pub fn legacy(&self) -> io::Result<Legacy> {
        let user = read_optional(self.write_path())?;
        let bundled = read_optional(&self.bundled_file)?;
        Ok(Legacy::resolve(&user, &bundled, |name| {
            std::env::var(name).ok()
        }))
    }
    #[cfg(test)]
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

    #[cfg(test)]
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
}

#[derive(Default)]
pub struct Legacy {
    pub volcano: Option<String>,
    pub azure: Option<String>,
    pub region: Option<String>,
}
impl Legacy {
    pub fn configured(&self) -> bool {
        [&self.volcano, &self.azure]
            .into_iter()
            .flatten()
            .any(|v| !v.trim().is_empty())
    }
    fn resolve(user: &str, bundled: &str, env: impl Fn(&str) -> Option<String>) -> Self {
        let read = |name: &str| {
            env(name)
                .or_else(|| value(user, name).map(str::to_owned))
                .or_else(|| value(bundled, name).map(str::to_owned))
        };
        Self {
            volcano: value(user, API_KEY)
                .map(str::to_owned)
                .or_else(|| read(API_KEY))
                .or_else(|| read(LEGACY_API_KEY)),
            azure: read("AURIX_AZURE_TRANSLATOR_KEY"),
            region: read("AURIX_AZURE_TRANSLATOR_REGION"),
        }
    }
    pub fn present(&self) -> bool {
        self.volcano.is_some() || self.azure.is_some() || self.region.is_some()
    }
    pub fn apply(&self, d: &mut super::preferences::Draft) {
        for (key, value) in [("volcanoKey", &self.volcano), ("azureKey", &self.azure)] {
            if let Some(v) = value {
                if v.trim().is_empty() {
                    d.clear.insert(key.into());
                } else {
                    d.edits.insert(key.into(), v.clone());
                }
            }
        }
        if let Some(region) = &self.region {
            d.values.insert("azureRegion".into(), region.clone().into());
        }
        d.migrate = true;
    }
    pub fn redact(&self, text: &str) -> String {
        [&self.volcano, &self.azure]
            .into_iter()
            .flatten()
            .filter(|v| !v.is_empty())
            .fold(text.to_owned(), |s, v| s.replace(v, "[密钥已隐藏]"))
    }
}
#[test]
fn a3_legacy_precedence_and_empty() {
    let x = Legacy::resolve(
        "AURIX_VOLCENGINE_API_KEY=\nAURIX_AZURE_TRANSLATOR_REGION=local",
        "AURIX_VOLCENGINE_API_KEY=ignored",
        |k| Some(format!("env-{k}")),
    );
    assert_eq!(x.volcano.as_deref(), Some(""));
    assert_eq!(
        x.region.as_deref(),
        Some("env-AURIX_AZURE_TRANSLATOR_REGION")
    );
    let x = Legacy::resolve(
        "XL_TOOLS_VOLCENGINE_API_KEY=old",
        "AURIX_AZURE_TRANSLATOR_KEY=az",
        |_| None,
    );
    assert_eq!(x.volcano.as_deref(), Some("old"));
    assert_eq!(x.azure.as_deref(), Some("az"));
    assert!(!x.redact("old az").contains("old"));
}

pub(super) fn read_optional(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        result => result,
    }
}

fn assignment(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once('=')?;
    Some((name.trim(), value.trim()))
}

pub(super) fn value<'a>(source: &'a str, key: &str) -> Option<&'a str> {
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

#[cfg(test)]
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

pub(super) fn atomic_write(path: &Path, content: &[u8]) -> io::Result<()> {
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
}
