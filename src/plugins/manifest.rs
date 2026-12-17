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
            if key == "keywords" && val.as_array().is_some_and(Vec::is_empty) {
                return Err(format!("{field}: 关键词列表不能为空"));
            }
            if field == "backend.requirements" && val != "requirements.txt" {
                return Err("backend.requirements: 仅允许 requirements.txt".into());
            }
            if path == "backend" && v["runtime"] != "python" && key != "runtime"
                || path == "frontend" && v["kind"] != "native_rust" && key != "kind"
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
