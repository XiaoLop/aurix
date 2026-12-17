//! B1 accepts one canonical ZIP layout. Never interpret archive names as paths before validation.
use super::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, io::Read};
use unicode_normalization::UnicodeNormalization;

const MAX: usize = 100 * 1024 * 1024;
const INDEX: &str = "checksums.json";
pub(in crate::plugins) fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

pub(in crate::plugins) struct Package {
    pub manifest: Manifest,
    pub sha: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

fn name_ok(name: &str) -> bool {
    if name.starts_with("ui/")
        && manifest::web_path(name)
        && [".js", ".html", ".css"].iter().any(|s| name.ends_with(s))
    {
        return name_ok(&format!("{}.txt", name.rsplit_once('.').unwrap().0));
    }
    if let Some(file) = name.strip_prefix("wheels/") {
        return file.len() <= 225
            && file.ends_with(".whl")
            && file
                .as_bytes()
                .first()
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
            && file
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_-.+!".contains(&c))
            && file.matches('-').count() >= 4
            && name_ok(&format!("{file}.txt"));
    }
    if name == INDEX || name == "requirements.txt" {
        return true;
    }
    static SENSITIVE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?:^|[._-])(?:secrets?|credentials?|tokens?|passwords?|api[_-]?keys?|private[_-]?keys?|env)(?:[._-]|$)").unwrap()
    });
    let lower = name.to_lowercase();
    if name.encode_utf16().count() > 240
        || !matches!(
            lower.rsplit_once('.').map(|p| p.1),
            Some(
                "py" | "txt"
                    | "md"
                    | "json"
                    | "csv"
                    | "toml"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "webp"
                    | "ico"
                    | "svg"
            )
        )
    {
        return false;
    }
    if name != "plugin.json" && lower.rsplit('/').next() == Some("plugin.json") {
        return false;
    }
    lower.split('/').all(|part| {
        let stem = part.split('.').next().unwrap().trim_end();
        !part.is_empty()
            && !part.starts_with('.')
            && !part.ends_with([' ', '.'])
            && !part.contains(['\\', ':', '*', '?', '"', '<', '>', '|'])
            && !part.chars().any(char::is_control)
            && !matches!(stem, "con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
            && !stem
                .strip_prefix("com")
                .or_else(|| stem.strip_prefix("lpt"))
                .is_some_and(|s| s.chars().count() == 1 && "123456789¹²³".contains(s))
            && !matches!(
                part,
                "checksums.json"
                    | "signature.json"
                    | "signature.sig"
                    | "plugin-data"
                    | "plugin-runtime"
                    | "dist"
                    | "build"
                    | "target"
                    | "venv"
                    | "node_modules"
                    | "__pycache__"
                    | "wheels"
                    | "cache"
                    | "config.json"
                    | "settings.json"
                    | "pyproject.toml"
                    | "pipfile"
            )
            && !["requirements", "id_rsa", "id_ed25519"]
                .iter()
                .any(|p| part.starts_with(p))
            && !part.ends_with(".local.json")
            && !part.ends_with(".local.toml")
            && !SENSITIVE.is_match(part)
    })
}

fn take<'a>(input: &mut &'a [u8], n: usize) -> Result<&'a [u8], String> {
    let (head, tail) = input.split_at_checked(n).ok_or("ZIP 条目截断或大小越界")?;
    *input = tail;
    Ok(head)
}
fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

impl Package {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = fs::File::open(path).map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        if !meta.is_file() || meta.len() > MAX as u64 {
            return Err("请选择不超过 100 MiB 的插件包".into());
        }
        let mut raw = Vec::new();
        file.take(MAX as u64 + 1)
            .read_to_end(&mut raw)
            .map_err(|e| e.to_string())?;
        Self::parse(&raw)
    }
    pub fn parse(raw: &[u8]) -> Result<Self, String> {
        if raw.len() > MAX {
            return Err("包体超过 100 MiB".into());
        }
        let mut input = raw;
        let mut files = BTreeMap::<String, Vec<u8>>::new();
        let mut prefixes = HashMap::new();
        let mut central = Vec::new();
        while input.starts_with(b"PK\x03\x04") {
            if files.len() >= 5000 {
                return Err("文件数量超过 5000".into());
            }
            let offset = (raw.len() - input.len()) as u32;
            let h = take(&mut input, 30)?;
            let size = u32le(&h[18..]) as usize;
            // ZIP_STORED only. Cumulative expansion is bounded by the input length.
            if u16le(&h[4..]) != 20
                || h[8..14] != [0, 0, 0, 0, 33, 0]
                || h[18..22] != h[22..26]
                || u16le(&h[28..]) != 0
            {
                return Err("只支持 B1 无压缩 ZIP，条目格式或展开大小无效".into());
            }
            let bytes = take(&mut input, u16le(&h[26..]) as usize)?;
            let name = std::str::from_utf8(bytes).map_err(|_| "文件名不是 UTF-8")?;
            if u16le(&h[6..]) != if name.is_ascii() { 0 } else { 2048 }
                || !name_ok(name)
                || files.keys().next_back().is_some_and(|s| s.as_str() >= name)
            {
                return Err(format!("文件名非法、重名或顺序错误 {name}"));
            }
            let mut prefix = String::new();
            for part in name.split('/') {
                if !prefix.is_empty() {
                    prefix.push('/')
                };
                prefix.push_str(part);
                let key = prefix.nfc().collect::<String>().to_uppercase();
                if prefixes.entry(key).or_insert_with(|| prefix.clone()) != &prefix
                    || files.contains_key(&prefix)
                {
                    return Err(format!("路径冲突 {name}"));
                }
            }
            if name == "plugin.json" && size > 1024 * 1024 {
                return Err("清单超过 1 MiB".into());
            }
            let data = take(&mut input, size)?;
            if crc32fast::hash(data) != u32le(&h[14..]) {
                return Err(format!("CRC 错误 {name}"));
            }
            files.insert(name.into(), data.to_vec());
            // Rebuild central records from local headers, including Unix regular-file mode.
            central.extend_from_slice(b"PK\x01\x02\x14\x03");
            central.extend_from_slice(&h[4..]);
            central.extend_from_slice(&[0; 6]);
            central.extend_from_slice(&(0o100644u32 << 16).to_le_bytes());
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(bytes);
        }
        let start = raw.len() - input.len();
        if take(&mut input, central.len())? != central
            || input.len() != 22
            || input[..8] != *b"PK\x05\x06\0\0\0\0"
            || u16le(&input[8..]) as usize != files.len()
            || input[8..10] != input[10..12]
            || u32le(&input[12..]) as usize != central.len()
            || u32le(&input[16..]) as usize != start
            || input[20..] != [0, 0]
        {
            return Err("ZIP 目录记录不匹配".into());
        }
        let sums: BTreeMap<_, _> = files
            .iter()
            .filter(|(k, _)| k.as_str() != INDEX)
            .map(|(k, v)| (k, digest(v)))
            .collect();
        let mut expected = serde_json::to_vec(&sums).map_err(|e| e.to_string())?;
        expected.push(b'\n');
        if files.get(INDEX) != Some(&expected) {
            return Err("checksums.json 缺失或 SHA-256 不匹配".into());
        }
        let m = manifest::parse(files.get("plugin.json").ok_or("缺少根清单")?, &mut None)?;
        if BUNDLED.iter().any(|p| p.id == m.id) || matches!(m.frontend, Frontend::NativeRust { .. })
        {
            return Err("禁止覆盖内置插件或绑定原生界面".into());
        }
        let mut required = HashSet::from(["plugin.json", INDEX]);
        let web = matches!(m.frontend, Frontend::Webview { .. });
        if web {
            required.insert("ui/index.html");
        }
        match &m.backend {
            Backend::Python { entry, .. } => {
                required.insert(entry.to_str().ok_or("入口无效")?);
            }
            Backend::None if web => (),
            _ => return Err("安装包只支持 Python 或独立 WebView".into()),
        }
        let mut total = 0;
        for (name, data) in &files {
            if name.starts_with("ui/") && web {
                total += data.len();
                if !manifest::web_path(name)
                    || total > 16 * 1024 * 1024
                    || (name == "ui/index.html" && data.is_empty())
                {
                    return Err(format!("WebView 资源无效或超限 {name}"));
                }
            } else if [".html", ".js", ".css"].iter().any(|s| name.ends_with(s)) {
                return Err("静态页面需要 WebView 前端".into());
            }
        }
        if matches!(
            m.backend,
            Backend::Python {
                requirements: Some(_),
                ..
            }
        ) {
            required.insert("requirements.txt");
            let mut hashes = HashSet::new();
            for (path, data) in &files {
                if path.starts_with("wheels/") {
                    required.insert(path);
                    if !hashes.insert(digest(data)) {
                        return Err("重复 Wheel".into());
                    }
                }
            }
            let lock = files
                .get("requirements.txt")
                .ok_or("缺少 requirements.txt")?;
            if lock.len() > 1024 * 1024 || !(1..=128).contains(&hashes.len()) {
                return Err("锁文件超限或缺少离线 Wheel，请重新打包".into());
            }
            let text = std::str::from_utf8(lock)
                .map_err(err)?
                .trim_start_matches('\u{feff}');
            for line in text
                .lines()
                .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            {
                let (_, hash) = line
                    .split_once(" --hash=sha256:")
                    .ok_or("请锁定版本和 SHA-256")?;
                if !hashes.remove(hash) {
                    return Err("缺少 Wheel 或 SHA-256 不符，请重新打包".into());
                }
            }
            if !hashes.is_empty() {
                return Err("包含未锁定 Wheel".into());
            }
        }
        for icon in m
            .icon
            .iter()
            .chain(m.commands.iter().filter_map(|c| c.icon.as_ref()))
        {
            let name = icon.to_str().ok_or("图标无效")?;
            if !name.starts_with("builtin:") {
                required.insert(name);
            }
        }
        for name in &required {
            if !files.contains_key(*name) {
                return Err(format!("缺少文件 {name}"));
            }
        }
        let resources: HashSet<_> = m.resources.iter().map(String::as_str).collect();
        let mut used = HashSet::new();
        for name in files.keys() {
            let mut declared = false;
            for prefix in name
                .match_indices('/')
                .map(|(i, _)| &name[..i])
                .chain([name.as_str()])
            {
                if resources.contains(prefix) {
                    if name.starts_with("wheels/") || name == "requirements.txt" {
                        return Err("依赖须由 backend.requirements 声明".into());
                    }
                    if declared || required.contains(prefix) {
                        return Err(format!("资源重复 {name}"));
                    }
                    used.insert(prefix);
                    declared = true;
                }
            }
            if !declared && !required.contains(name.as_str()) {
                return Err(format!("未声明文件 {name}"));
            }
        }
        if used.len() != m.resources.len() {
            return Err("resources 缺失或重复".into());
        }
        Ok(Self {
            manifest: m,
            files,
            sha: digest(raw),
        })
    }
}

#[test]
fn b2_windows_names_and_private_files() {
    for name in [
        "../main.py",
        "C:/main.py",
        "aux.txt",
        "a/COM¹.py",
        "api_key.json",
        "private-keys.txt",
        "config.env.py",
        "bad./a.py",
        "main.py:stream.py",
    ] {
        assert!(!name_ok(name), "{name}");
    }
    assert!(name_ok("资源/示例.txt"));
}
