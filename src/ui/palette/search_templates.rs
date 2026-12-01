use std::{
    collections::{HashMap, HashSet},
    fs,
    io::ErrorKind,
    path::Path,
};

use serde::Deserialize;
use url::{Url, form_urlencoded};

const CONFIG_FILE: &str = "search-templates.json";
const PLACEHOLDER: &str = "{query}";

pub(super) struct SearchTemplates {
    shortcuts: HashMap<String, Template>,
}

pub(super) struct SearchMatch {
    pub prefix: String,
    pub title: String,
    pub url: String,
}

struct Template {
    label: String,
    url: String,
}

#[derive(Deserialize)]
struct ConfiguredTemplate {
    prefix: String,
    label: Option<String>,
    url: String,
}

impl Default for SearchTemplates {
    fn default() -> Self {
        let shortcuts = [
            ("gh", "GitHub", "https://github.com/search?q={query}"),
            ("bd", "百度", "https://www.baidu.com/s?wd={query}"),
        ]
        .into_iter()
        .map(|(prefix, label, url)| {
            (
                prefix.into(),
                Template {
                    label: label.into(),
                    url: url.into(),
                },
            )
        })
        .collect();
        Self { shortcuts }
    }
}

impl SearchTemplates {
    pub fn load(directory: &Path) -> Result<Self, String> {
        let file = directory.join(CONFIG_FILE);
        let mut templates = Self::default();
        let source = match fs::read_to_string(&file) {
            Ok(source) => source,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(templates),
            Err(error) => return Err(format!("无法读取 {}：{error}", file.display())),
        };
        let configured: Vec<ConfiguredTemplate> =
            serde_json::from_str(source.trim_start_matches('\u{feff}'))
                .map_err(|error| format!("{CONFIG_FILE} 格式无效：{error}"))?;
        let mut seen = HashSet::new();
        for entry in configured {
            let prefix = entry.prefix.trim().to_ascii_lowercase();
            if prefix.is_empty()
                || !prefix
                    .bytes()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
            {
                return Err(format!(
                    "{CONFIG_FILE} 的指令前缀须使用字母、数字、连字符或下划线：{}",
                    entry.prefix
                ));
            }
            if !seen.insert(prefix.clone()) {
                return Err(format!("{CONFIG_FILE} 中有重复的指令前缀：{prefix}"));
            }
            let url = entry.url.trim();
            if !valid_template(url) {
                return Err(format!(
                    "{CONFIG_FILE} 的 {prefix} 须使用包含 {PLACEHOLDER} 的 HTTP 或 HTTPS 模板，关键词放在域名之后。"
                ));
            }
            let label = entry
                .label
                .as_deref()
                .map(str::trim)
                .filter(|label| !label.is_empty())
                .unwrap_or(&prefix);
            templates.shortcuts.insert(
                prefix.clone(),
                Template {
                    label: label.into(),
                    url: url.into(),
                },
            );
        }
        Ok(templates)
    }

    pub fn matching(&self, query: &str) -> Option<SearchMatch> {
        let (prefix, keyword) = query.trim().split_once(char::is_whitespace)?;
        let prefix = prefix.to_ascii_lowercase();
        let keyword = keyword.trim();
        let template = self.shortcuts.get(&prefix)?;
        let encoded = form_urlencoded::byte_serialize(keyword.as_bytes())
            .collect::<String>()
            .replace('+', "%20");
        let url = Url::parse(&template.url.replace(PLACEHOLDER, &encoded)).ok()?;
        Some(SearchMatch {
            prefix,
            title: format!("在 {} 搜索「{keyword}」", template.label),
            url: url.to_string(),
        })
    }
}

fn valid_template(template: &str) -> bool {
    let Some((_, after_scheme)) = template.split_once("://") else {
        return false;
    };
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    if authority.is_empty() || authority.contains(PLACEHOLDER) || !template.contains(PLACEHOLDER) {
        return false;
    }
    Url::parse(&template.replace(PLACEHOLDER, "aurix-preview"))
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https") && url.has_host())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_templates_match_complete_prefixes_and_encode_the_entire_keyword() {
        let templates = SearchTemplates::default();
        assert_eq!(
            templates.matching("GH rust & egui").unwrap().url,
            "https://github.com/search?q=rust%20%26%20egui",
        );
        assert_eq!(
            templates.matching("bd 合成数据").unwrap().url,
            "https://www.baidu.com/s?wd=%E5%90%88%E6%88%90%E6%95%B0%E6%8D%AE",
        );
        assert!(templates.matching("gh  ").is_none());
        assert!(templates.matching("ghost tool").is_none());
    }

    #[test]
    fn validation_requires_a_static_http_destination_and_a_query_placeholder() {
        assert!(valid_template("https://search.example.test/find?q={query}"));
        assert!(valid_template("http://search.example.test/find/{query}"));
        assert!(!valid_template("https://{query}.example.test/"));
        assert!(!valid_template("https://search.example.test/find"));
        assert!(!valid_template("file:///windows/{query}"));
    }
}
