use super::*;
use package::{Package, digest};
use serde::Serialize;
use std::{collections::BTreeMap, io::Write};
pub(super) mod package;
#[cfg(test)]
mod tests;

type Result<T, E = String> = std::result::Result<T, E>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
struct Pointer {
    active: Option<Release>,
    previous: Option<Release>,
    #[serde(default)]
    cleanup: Vec<String>,
    #[serde(default)]
    purge: bool,
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Release {
    version: String,
    sha: String,
    origin: String,
    permissions: Vec<String>,
    files: BTreeMap<String, String>,
}

pub struct Preview {
    package: Package,
    pub origin: String,
    pub current: Option<String>,
    pub old_permissions: Vec<String>,
    pub retained: bool,
    before: Pointer,
}
impl Preview {
    pub fn id(&self) -> &str {
        &self.package.manifest.id
    }
    pub fn name(&self) -> &str {
        &self.package.manifest.name
    }
    pub fn version(&self) -> &str {
        &self.package.manifest.version
    }
    pub fn wheels(&self) -> impl Iterator<Item = &str> {
        self.package
            .files
            .keys()
            .filter_map(|p| p.strip_prefix("wheels/"))
    }
    pub fn sha(&self) -> &str {
        &self.package.sha
    }
    pub fn permissions(&self) -> &[String] {
        &self.package.manifest.permissions
    }
    pub fn old_origin(&self) -> Option<&str> {
        self.before.active.as_ref().map(|r| r.origin.as_str())
    }
}

#[derive(Clone)]
pub struct Store {
    data: PathBuf,
}
impl Store {
    pub fn new(data: PathBuf) -> Self {
        Self { data }
    }
    fn state(&self, id: &str) -> PathBuf {
        self.data.join("plugin-state").join(format!("{id}.json"))
    }
    fn versions(&self, id: &str) -> PathBuf {
        self.data.join("plugins").join(id).join("versions")
    }
    fn stage(&self, id: &str) -> PathBuf {
        self.data.join("plugin-staging").join(id)
    }
    fn runtime(&self, id: &str, version: &str) -> PathBuf {
        self.data.join("plugin-runtime").join(id).join(version)
    }
    fn user(&self, id: &str) -> PathBuf {
        self.data.join("plugin-data").join(id)
    }
    fn safe(&self, path: &Path) -> Result<()> {
        let relative = path.strip_prefix(&self.data).map_err(err)?;
        check_path(&self.data, relative)
    }
    fn lock(&self, id: &str) -> Result<fs::File> {
        if !aurix_plugin_sdk::valid_plugin_id(id) || BUNDLED.iter().any(|p| p.id == id) {
            return Err("无效或保留的插件 ID".into());
        }
        let path = self.state(id).with_extension("lock");
        self.safe(&path)?;
        fs::create_dir_all(path.parent().unwrap()).map_err(err)?;
        let file = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(path)
            .map_err(err)?;
        file.try_lock()
            .map_err(|_| "插件正在安装或更新，请稍后再试".to_string())?;
        Ok(file)
    }
    fn read(&self, id: &str) -> Result<Pointer> {
        let path = self.state(id);
        self.safe(&path)?;
        let bytes = match fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Pointer::default()),
            Err(e) => return Err(err(e)),
        };
        let pointer: Pointer = serde_json::from_slice(&bytes).map_err(err)?;
        for v in pointer
            .active
            .iter()
            .chain(&pointer.previous)
            .map(|r| &r.version)
            .chain(&pointer.cleanup)
        {
            semver::Version::parse(v).map_err(err)?;
        }
        Ok(pointer)
    }
    fn write(&self, id: &str, p: &Pointer) -> Result<()> {
        config::atomic_write(&self.state(id), &serde_json::to_vec(p).map_err(err)?).map_err(err)
    }
    fn remove_dir(&self, path: &Path) -> Result<()> {
        self.safe(path)?;
        if path.try_exists().map_err(err)? {
            fs::remove_dir_all(path).map_err(err)?;
        }
        Ok(())
    }
    fn cleanup(&self, id: &str, p: &mut Pointer) -> Result<()> {
        if !p.cleanup.is_empty() {
            self.remove_dir(&self.stage(id))?;
        }
        if p.purge && p.active.is_none() {
            let user = self.user(id);
            self.safe(&user.join("settings.json"))?;
            preferences::purge_installed(id, &user)?;
            self.remove_dir(&user)?;
            p.purge = false;
        }
        for v in &p.cleanup {
            if !p.active.iter().chain(&p.previous).any(|r| &r.version == v) {
                self.remove_dir(&self.versions(id).join(v))?;
                self.remove_dir(&self.runtime(id, v))?;
            }
        }
        p.cleanup.clear();
        Ok(())
    }
    fn recover(&self, id: &str) -> Result<Pointer> {
        let mut p = self.read(id)?;
        let dirty = !p.cleanup.is_empty() || p.purge;
        self.cleanup(id, &mut p)?;
        if dirty {
            self.write(id, &p)?;
        }
        Ok(p)
    }
    pub fn preview(&self, path: &Path) -> Result<Preview> {
        let package = Package::open(path)?;
        let m = &package.manifest;
        // Read the atomic snapshot without competing with startup recovery.
        let before = self.read(&m.id)?;
        let current = before.active.as_ref().map(|r| r.version.clone());
        if let Some(old) = &before.active {
            let cmp = semver::Version::parse(&m.version)
                .map_err(err)?
                .cmp_precedence(&semver::Version::parse(&old.version).map_err(err)?);
            if cmp.is_eq() && package.sha == old.sha {
                return Err("此版本与摘要已安装，无需重复导入".into());
            }
            if !cmp.is_gt() {
                return Err("同版本内容不同或版本过低，请提升版本或使用回退".into());
            }
        }
        if before
            .previous
            .as_ref()
            .is_some_and(|r| r.version == m.version && r.sha != package.sha)
        {
            return Err("保留版本摘要不同，请更新版本号".into());
        }
        let old_permissions = before
            .active
            .as_ref()
            .map(|r| r.permissions.clone())
            .unwrap_or_default();
        let retained = self.user(&m.id).exists();
        Ok(Preview {
            package,
            current,
            old_permissions,
            retained,
            before,
            origin: path.display().to_string(),
        })
    }
    fn verified(&self, id: &str, release: &Release) -> Result<PathBuf> {
        let dir = self.versions(id).join(&release.version);
        self.safe(&dir)?;
        let mut files = BTreeMap::new();
        fn walk(
            root: &Path,
            dir: &Path,
            expected: &BTreeMap<String, String>,
            files: &mut BTreeMap<String, String>,
        ) -> Result<()> {
            for item in fs::read_dir(dir).map_err(err)? {
                let path = item.map_err(err)?.path();
                let meta = path.symlink_metadata().map_err(err)?;
                if manifest::is_link(&meta) {
                    return Err("版本目录包含链接".into());
                }
                if meta.is_dir() {
                    walk(root, &path, expected, files)?;
                } else {
                    let name = path
                        .strip_prefix(root)
                        .map_err(err)?
                        .to_string_lossy()
                        .replace('\\', "/");
                    if !expected.contains_key(&name)
                        || !meta.is_file()
                        || meta.len() > 100 * 1024 * 1024
                    {
                        return Err(format!("未登记的文件 {name}"));
                    }
                    files.insert(name, digest(&fs::read(path).map_err(err)?));
                }
            }
            Ok(())
        }
        walk(&dir, &dir, &release.files, &mut files)?;
        if files != release.files {
            return Err("版本文件损坏或已改变".into());
        }
        let plugin = Plugin::load_record(&dir, &UiRegistry::built_in(), &mut None)?;
        if plugin.manifest.id != id
            || plugin.manifest.version != release.version
            || !(matches!(plugin.manifest.backend, Backend::Python { .. })
                || matches!(plugin.manifest.frontend, Frontend::Webview { .. })
                    && matches!(plugin.manifest.backend, Backend::None))
            || matches!(plugin.manifest.frontend, Frontend::NativeRust { .. })
        {
            return Err("版本与安装记录不符".into());
        }
        if matches!(
            plugin.manifest.backend,
            Backend::Python {
                requirements: Some(_),
                ..
            }
        ) {
            let cache = self.runtime(id, &release.version);
            self.safe(&cache)?;
            python::prepare_packages(&dir, &cache, &release.sha)?;
        }
        Ok(dir)
    }
    pub fn install(&self, preview: Preview) -> Result<String> {
        self.commit(preview, |_| Ok(()))
    }
    pub(super) fn commit(&self, preview: Preview, checkpoint: impl Fn(&str) -> Result<()>) -> Result<String> {
        let id = preview.id();
        let _lock = self.lock(id)?;
        let old = self.recover(id)?;
        if old.active != preview.before.active || old.previous != preview.before.previous {
            return Err("安装状态已改变，请重新导入".into());
        }
        let m = &preview.package.manifest;
        let release = Release {
            version: m.version.clone(),
            sha: preview.package.sha.clone(),
            origin: preview.origin.clone(),
            permissions: m.permissions.clone(),
            files: preview
                .package
                .files
                .iter()
                .map(|(k, v)| (k.clone(), digest(v)))
                .collect(),
        };
        let stage = self.stage(id);
        let versions = self.versions(id);
        let dest = versions.join(&release.version);
        self.safe(&stage)?;
        self.safe(&dest)?;
        self.safe(&self.user(id).join("settings.json"))?;
        let prefs = preferences::State::load(m, Source::Installed, &dest, Some(&self.data));
        if let Some(error) = prefs.error {
            return Err(error);
        }
        if dest.try_exists().map_err(err)?
            && !old
                .previous
                .as_ref()
                .is_some_and(|r| r.version == release.version)
        {
            return Err("目标版本目录已存在，拒绝覆盖".into());
        }
        if stage.try_exists().map_err(err)? {
            return Err("暂存目录已存在，拒绝覆盖".into());
        }
        let mut journal = old.clone();
        journal.cleanup.push(release.version.clone());
        self.write(id, &journal)?;
        let action = || -> Result<()> {
            fs::create_dir_all(stage.parent().unwrap()).map_err(err)?;
            fs::create_dir(&stage).map_err(err)?;
            for (name, data) in &preview.package.files {
                let target = stage.join(name);
                fs::create_dir_all(target.parent().unwrap()).map_err(err)?;
                let mut file = fs::File::create_new(target).map_err(err)?;
                file.write_all(data)
                    .and_then(|_| file.sync_all())
                    .map_err(err)?;
                checkpoint("stage")?;
            }
            Plugin::load_record(&stage, &UiRegistry::built_in(), &mut None)?;
            fs::create_dir_all(&versions).map_err(err)?;
            if old.previous.as_ref().is_some_and(|r| {
                r == &release || (r.version == release.version && r.sha == release.sha)
            }) {
                self.remove_dir(&stage)?;
            } else {
                fs::rename(&stage, &dest).map_err(err)?;
            }
            checkpoint("before")?;
            self.verified(id, &release)?;
            let mut next = Pointer {
                active: Some(release.clone()),
                previous: old.active.clone(),
                cleanup: old.previous.iter().map(|r| r.version.clone()).collect(),
                purge: false,
            };
            self.write(id, &next)?;
            checkpoint("after")?;
            if let Err(e) =
                checkpoint("register").and_then(|_| self.verified(id, &release).map(drop))
            {
                self.write(id, &journal)?;
                return Err(e);
            }
            if self.cleanup(id, &mut next).is_ok() {
                let _ = self.write(id, &next);
            }
            Ok(())
        };
        if let Err(e) = action() {
            let _ = self.recover(id);
            return Err(e);
        }
        Ok(format!("已安装 {id} {}", release.version))
    }
    pub fn previous(&self, id: &str) -> Result<(String, String, Vec<String>, String)> {
        let previous = self.read(id)?.previous.ok_or("没有可回退的版本")?;
        Ok((
            previous.version,
            previous.origin,
            previous.permissions,
            previous.sha,
        ))
    }
    pub fn rollback(&self, id: &str, expected: &str) -> Result<String> {
        let _lock = self.lock(id)?;
        let mut p = self.recover(id)?;
        let previous = p.previous.as_ref().ok_or("没有可回退的版本")?;
        if previous.sha != expected {
            return Err("回退目标已改变，请重新确认".into());
        }
        self.verified(id, previous)?;
        std::mem::swap(&mut p.active, &mut p.previous);
        self.write(id, &p)?;
        Ok(format!("已切换到 {id} {}", p.active.unwrap().version))
    }
    pub fn uninstall(&self, id: &str, purge: bool) -> Result<String> {
        let _lock = self.lock(id)?;
        let old = self.recover(id)?;
        if old.active.is_none() {
            return Err("插件尚未安装".into());
        }
        let mut next = Pointer {
            cleanup: old
                .active
                .iter()
                .chain(&old.previous)
                .map(|r| r.version.clone())
                .collect(),
            purge,
            ..Default::default()
        };
        self.write(id, &next)?;
        if let Err(e) = self.cleanup(id, &mut next) {
            return Ok(format!("已停用并卸载，剩余清理将在启动时重试。{e}"));
        }
        self.write(id, &next)?;
        Ok(format!("已卸载 {id}"))
    }
    pub(super) fn sources(
        &self,
        broken: &mut Vec<Discovery>,
    ) -> (Vec<(Source, PathBuf)>, Vec<String>) {
        let mut sources = vec![];
        let mut errors = vec![];
        let dir = self.data.join("plugin-state");
        if let Err(e) = self.safe(&dir) {
            return (sources, vec![e]);
        }
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return (sources, errors),
            Err(e) => return (sources, vec![err(e)]),
        };
        for item in entries.flatten() {
            let name = item.file_name();
            let Some(id) = name.to_str().and_then(|s| s.strip_suffix(".json")) else {
                continue;
            };
            let mut load = || -> Result<Option<PathBuf>> {
                let _lock = self.lock(id)?;
                let p = self.recover(id).or_else(|e| {
                    errors.push(format!("{id} 清理失败 {e}"));
                    self.read(id)
                })?;
                let Some(active) = p.active.as_ref() else {
                    return Ok(None);
                };
                let mut failed = |error: String| {
                    broken.push(Discovery {
                        source: Source::Installed,
                        directory: self.versions(id).join(&active.version),
                        id: Some(id.to_string()),
                        error: Some(error.clone()),
                    });
                    error
                };
                match self.verified(id, active) {
                    Ok(path) => Ok(Some(path)),
                    Err(e) => {
                        let Some(previous) = p.previous.as_ref() else {
                            return Err(failed(e));
                        };
                        let path = self
                            .verified(id, previous)
                            .map_err(|prev| failed(format!("{e}，上一版本也不可用 {prev}")))?;
                        self.write(
                            id,
                            &Pointer {
                                active: Some(previous.clone()),
                                cleanup: vec![active.version.clone()],
                                ..Default::default()
                            },
                        )?;
                        errors.push(format!("{id} 已恢复上一版本，{e}"));
                        Ok(Some(path))
                    }
                }
            };
            match load() {
                Ok(Some(path)) => sources.push((Source::Installed, path)),
                Ok(None) => (),
                Err(e) => errors.push(format!("{id} 安装状态异常 {e}")),
            }
        }
        (sources, errors)
    }
}
