use super::*;

pub(super) fn check_icon(root: &Path, icon: &Path) -> Result<(), String> {
    match icon.to_str() {
        Some("builtin:languages" | "builtin:qr" | "builtin:code" | "builtin:terminal") => Ok(()),
        _ => check_path(root, icon),
    }
}

pub(super) fn check_path(root: &Path, path: &Path) -> Result<(), String> {
    let mut current = root.to_owned();
    for part in path.to_string_lossy().split(['/', '\\']) {
        if matches!(part, "" | "." | "..") || part.contains(':') || part.ends_with([' ', '.']) {
            return Err("路径必须是包内相对路径".into());
        }
        current.push(part);
        match current.symlink_metadata() {
            Ok(meta) if is_link(&meta) => return Err("禁止链接跳转".into()),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    Ok(())
}
pub(super) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.is_symlink()
    }
}

pub(super) fn read_manifest(root: &Path, id: &mut Option<String>) -> Result<Manifest, String> {
    if is_link(&root.symlink_metadata().map_err(|e| e.to_string())?) {
        return Err("插件目录不能是链接".into());
    }
    check_path(root, Path::new("plugin.json"))?;
    let bytes = fs::read(root.join("plugin.json")).map_err(|e| e.to_string())?;
    let m = parse(&bytes, id)?;
    let mut resources = std::collections::HashSet::new();
    for (i, name) in m.resources.iter().enumerate() {
        let path = Path::new(name);
        if name.contains('\\') || !resources.insert(name.to_lowercase()) {
            return Err(format!("resources[{i}]: 使用 / 分隔且不能重复"));
        }
        check_path(root, path).map_err(|e| format!("resources[{i}]: {e}"))?;
        if !root.join(path).exists() {
            return Err(format!("resources[{i}]: 缺少资源 {name}"));
        }
    }
    if let Some(icon) = &m.icon {
        check_icon(root, icon).map_err(|e| format!("icon: {e}"))?;
    }
    Ok(m)
}

pub(super) fn parse(bytes: &[u8], id: &mut Option<String>) -> Result<Manifest, String> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    *id = value["id"].as_str().map(String::from);
    validate_structure(&value, "")?;
    let m: Manifest =
        serde_path_to_error::deserialize(&mut serde_json::Deserializer::from_slice(bytes))
            .map_err(|e| {
                let index = e
                    .path()
                    .to_string()
                    .split(['[', ']'])
                    .nth(1)
                    .and_then(|i| i.parse::<usize>().ok());
                let cmd = index
                    .and_then(|i| value["commands"][i]["id"].as_str())
                    .unwrap_or("");
                format!("{} {cmd} {e}，请检查清单字段及宿主兼容性", value["id"])
            })?;
    if let Frontend::Webview {
        entry,
        mode,
        width,
        height,
        methods,
        ..
    } = &m.frontend
    {
        if entry != "ui/index.html"
            || *mode != FrontendMode::Detached
            || width.is_some_and(|w| !(320..=3840).contains(&w))
            || height.is_some_and(|h| !(240..=2160).contains(&h))
        {
            return Err("frontend: WebView 需要 ui/index.html、detached 和有效窗口尺寸".into());
        }
        let mut seen = HashSet::new();
        if methods.len() > 32
            || methods.iter().any(|k| {
                !valid_id(k)
                    || k.len() > 64
                    || !k.as_bytes()[0].is_ascii_alphabetic()
                    || !seen.insert(k)
            })
            || (!methods.is_empty() && !matches!(m.backend, Backend::Python { .. }))
            || matches!(m.backend, Backend::Rust)
        {
            return Err("frontend.methods: 需要 Python 后端和唯一的合法方法名".into());
        }
        for name in &m.resources {
            if (name == "ui" || name.starts_with("ui/")) && (!web_path(name) || name == entry) {
                return Err(format!(
                    "resources: 请逐个声明 ui 下的静态文件，入口自动纳入 {name}"
                ));
            }
        }
    }
    validate_windows(&m)?;
    capability::validate(&m)?;
    preferences::validate(&m.settings, &m.permissions)?;
    if !aurix_plugin_sdk::valid_plugin_id(&m.id) {
        return Err(format!("id: 插件 ID 无效 ({})", m.id));
    }
    if m.name.trim().is_empty() {
        return Err("name: 名称不能为空".into());
    }
    semver::Version::parse(&m.version).map_err(|e| format!("version: {e}"))?;
    if let Some(min) = &m.min_app_version {
        if semver::Version::parse(min)
            .map_err(|e| format!("minAppVersion: {e}"))?
            .cmp_precedence(&semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap())
            .is_gt()
        {
            return Err(format!("minAppVersion: 需要 {min}"));
        }
    }
    if let Some(url) = &m.homepage
        && !url::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.has_host())
    {
        return Err("homepage: 需要 HTTPS URL".into());
    }
    Ok(m)
}

fn validate_windows(m: &Manifest) -> Result<(), String> {
    let mut ids = HashSet::new();
    if let Some(windows) = &m.windows {
        if windows.is_empty() || !matches!(m.frontend, Frontend::Webview { .. }) {
            return Err("windows: 仅 WebView 支持，至少声明一个窗口".into());
        }
        for (i, w) in windows.iter().enumerate() {
            if !valid_id(&w.id) || !ids.insert(w.id.as_str()) {
                return Err(format!("windows[{i}].id: 无效或重复"));
            }
            if w.title
                .as_ref()
                .is_some_and(|t| t.trim().is_empty() || t.contains('\0'))
            {
                return Err(format!("windows[{i}].title: 无效标题"));
            }
            if w.width.is_some_and(|v| !(320..=3840).contains(&v))
                || w.height.is_some_and(|v| !(240..=2160).contains(&v))
            {
                return Err(format!("windows[{i}]: 无效窗口尺寸"));
            }
        }
    }
    for (i, c) in m.commands.iter().enumerate() {
        if m.windows.is_none() {
            if c.window.is_some() || c.route.is_some() {
                return Err(format!("commands[{i}]: window 和 route 需要声明 windows"));
            }
            continue;
        }
        if !c.window.as_deref().is_some_and(|id| ids.contains(id)) {
            return Err(format!("commands[{i}].window: 缺少窗口或引用不存在"));
        }
        if !c.route.as_deref().is_some_and(|route| {
            route == "/"
                || (route.len() <= 256
                    && route
                        .strip_prefix('/')
                        .is_some_and(|path| path.split('/').all(valid_id)))
        }) {
            return Err(format!("commands[{i}].route: 需要有效的内存路由"));
        }
    }
    Ok(())
}

pub(super) fn web_path(name: &str) -> bool {
    name.starts_with("ui/")
        && name.len() <= 240
        && name.split('/').all(|p| {
            !p.is_empty()
                && !p.starts_with('.')
                && !p.ends_with('.')
                && p.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
        && matches!(
            name.rsplit_once('.').map(|(_, s)| s),
            Some("js" | "css" | "png" | "jpg" | "jpeg" | "webp" | "ico")
        )
        || name == "ui/index.html"
}

pub(super) fn web_assets(root: &Path, m: &Manifest) -> Result<HashMap<String, Vec<u8>>, String> {
    use std::io::Read;
    let mut files = HashMap::new();
    if let Frontend::Webview { entry, .. } = &m.frontend {
        let mut remaining = 16 * 1024 * 1024;
        for name in
            std::iter::once(entry).chain(m.resources.iter().filter(|n| n.starts_with("ui/")))
        {
            check_path(root, Path::new(name))?;
            let mut bytes = Vec::new();
            fs::File::open(root.join(name))
                .and_then(|f| f.take(remaining + 1).read_to_end(&mut bytes))
                .map_err(|e| format!("WebView 资源 {name}: {e}"))?;
            remaining = remaining
                .checked_sub(bytes.len() as u64)
                .ok_or("WebView 资源超过 16 MiB")?;
            if name == entry && bytes.is_empty() {
                return Err("WebView 入口为空".into());
            }
            files.insert(name.clone(), bytes);
        }
    }
    Ok(files)
}

fn validate_structure(v: &serde_json::Value, path: &str) -> Result<(), String> {
    if v.is_null() {
        return Err(format!("{path}: 不接受 null"));
    }
    if let Some(obj) = v.as_object() {
        for (key, val) in obj {
            let field = if path.is_empty() {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            if matches!(key.as_str(), "schemaVersion" | "priority") {
                return Err(format!("{field}: 已移除，请迁移清单"));
            }
            if key == "features"
                && let Some(items) = val.as_array()
                && (items.is_empty()
                    || items
                        .iter()
                        .enumerate()
                        .any(|(i, f)| items[..i].contains(f)))
            {
                return Err(format!("{field}: 特征列表不能为空或重复"));
            }
            if key == "keywords" && val.as_array().is_some_and(Vec::is_empty) {
                return Err(format!("{field}: 关键词列表不能为空"));
            }
            if field == "backend.requirements" && val != "requirements.txt" {
                return Err("backend.requirements: 仅允许 requirements.txt".into());
            }
            if path == "backend" && v["runtime"] != "python" && key != "runtime"
                || path == "frontend"
                    && v["kind"] != "native_rust"
                    && v["kind"] != "webview"
                    && key != "kind"
            {
                return Err(format!("{field}: 当前类型不支持此字段"));
            }
            validate_structure(val, &field)?;
        }
    } else if let Some(items) = v.as_array() {
        for (i, item) in items.iter().enumerate() {
            let field = format!("{path}[{i}]");
            if path.ends_with("keywords") && item.as_str().is_some_and(|s| s.trim().is_empty()) {
                return Err(format!("{field}: 空关键词"));
            }
            validate_structure(item, &field)?;
        }
    }
    Ok(())
}
