use std::{collections::HashSet, fs, io, path::Path};

use serde::Deserialize;
use url::{Url, form_urlencoded};

const CONFIG_FILE: &str = "search-templates.json";
const PLACEHOLDER: &str = "{query}";

pub(super) struct SearchTemplates {
    shortcuts: Vec<(String, Template)>,
}

impl Default for SearchTemplates {
    fn default() -> Self {
        Self {
            shortcuts: vec![(
                "search".into(),
                Template {
                    label: "Bing 网页搜索".into(),
                    url: "https://www.bing.com/search?q={query}".into(),
                },
            )],
        }
    }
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

impl SearchTemplates {
    pub fn entries(&self) -> impl Iterator<Item = (&str, &str, &str)> {
        self.shortcuts
            .iter()
            .map(|(prefix, template)| (prefix.as_str(), template.label.as_str(), template.url.as_str()))
    }

    pub fn load(directory: &Path) -> Result<Self, String> {
        let file = directory.join(CONFIG_FILE);
        let mut templates = Self::default();
        let source = match fs::read_to_string(&file) {
            Ok(source) => source,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(templates),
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
            let template = Template {
                label: label.into(),
                url: url.into(),
            };
            if let Some((_, existing)) = templates.shortcuts.iter_mut().find(|(p, _)| p == &prefix)
            {
                *existing = template;
            } else {
                templates.shortcuts.push((prefix, template));
            }
        }
        Ok(templates)
    }

    pub fn matching(&self, query: &str) -> Option<SearchMatch> {
        let rest = query.trim_start().strip_prefix('/')?;
        let (prefix, keyword) = rest.split_once(char::is_whitespace)?;
        let prefix = prefix.to_ascii_lowercase();
        let keyword = keyword.trim();
        if keyword.is_empty() {
            return None;
        }
        let (_, template) = self.shortcuts.iter().find(|(p, _)| p == &prefix)?;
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
    fn default_templates_provide_search_without_gh_or_bd() {
        let templates = SearchTemplates::default();
        assert_eq!(
            templates.entries().collect::<Vec<_>>(),
            [("search", "Bing 网页搜索", "https://www.bing.com/search?q={query}")]
        );
        assert_eq!(
            templates.matching("/search  当前黄金的价格").unwrap().url,
            "https://www.bing.com/search?q=%E5%BD%93%E5%89%8D%E9%BB%84%E9%87%91%E7%9A%84%E4%BB%B7%E6%A0%BC",
        );
        assert!(templates.matching("/gh rust").is_none());
        assert!(templates.matching("gh rust").is_none());
        assert!(templates.matching("/bd 合成数据").is_none());
        assert!(templates.matching("bd 合成数据").is_none());
        assert!(templates.matching("/search  ").is_none());
    }

    #[test]
    fn configured_templates_match_slash_prefixes_and_encode_the_entire_keyword() {
        let directory = std::env::temp_dir().join(format!(
            "aurix-search-templates-unit-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let config = directory.join(CONFIG_FILE);
        std::fs::write(
            &config,
            r#"[
                {"prefix":"wiki","label":"中文维基百科","url":"https://zh.wikipedia.org/w/index.php?search={query}"},
                {"prefix":"Docs","url":"https://docs.example.test/search?q={query}"}
            ]"#,
        )
        .unwrap();
        let templates = SearchTemplates::load(&directory).unwrap();
        assert_eq!(
            templates.matching("/WIKI 合成 数据 &").unwrap().url,
            "https://zh.wikipedia.org/w/index.php?search=%E5%90%88%E6%88%90%20%E6%95%B0%E6%8D%AE%20%26",
        );
        assert_eq!(
            templates.matching("/docs rust").unwrap().title,
            "在 docs 搜索「rust」",
        );
        assert!(templates.matching("wiki 合成数据").is_none());
        assert!(templates.matching("/wiki  ").is_none());
        assert!(templates.matching("/wikis tool").is_none());

        std::fs::remove_file(config).unwrap();
        std::fs::remove_dir(directory).unwrap();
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
