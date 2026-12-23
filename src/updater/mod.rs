mod release;
#[cfg(test)]
mod tests;

use crate::storage::Settings;
use release::{Result, Source};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const DAY: u64 = 86400;
const LAST: &str = "update.last_check";
const ATTEMPT: &str = "update.install_attempt";
const JSON: &str = "update.manifest";
const SIG: &str = "update.signature";
const SKIP: &str = "update.skip";
const AUTO: &str = "update.auto";
const FETCH: &str = "update.download";

pub(crate) enum Request {
    Later,
    Check,
    Download,
    Skip,
    Preferences(bool, bool, bool),
    Install,
}
#[derive(Default, Clone)]
pub(crate) struct State {
    pub message: String,
    pub version: Option<String>,
    pub busy: bool,
    pub downloading: bool,
    pub ready: bool,
    pub auto: bool,
    pub fetch: bool,
    pub progress: f32,

    pub preview: bool,
    pub last: u64,
    pub size: u64,
    pub later: bool,
    pub error: bool,
}

pub struct Updater {
    tx: Sender<Request>,
    state: Arc<Mutex<State>>,
    cancel: Arc<AtomicBool>,
}

// Keep the verified file locked against writes and replacement through CreateProcess.
static INSTALL: Mutex<Option<(PathBuf, File)>> = Mutex::new(None);

fn verified_file(path: &std::path::Path, source: &Source, asset: &release::Asset) -> Result<File> {
    let file = OpenOptions::new().read(true).share_mode(1).open(path)?;
    if file.metadata()?.len() != asset.size {
        return Err("安装包大小不匹配，请重新下载".into());
    }
    let mut data = Vec::with_capacity(asset.size as usize);
    (&file).take(asset.size + 1).read_to_end(&mut data)?;
    source.verify_asset(asset, &data)?;
    Ok(file)
}

pub fn launch_pending() {
    if let Some((path, _lock)) = INSTALL.lock().unwrap().take() {
        if let Err(e) = Command::new(path)
            .args([
                "/SILENT",
                "/NORESTART",
                "/NOCLOSEAPPLICATIONS",
                "/AURIXUPDATE=1",
            ])
            .spawn()
        {
            crate::platform::show_error(&format!("启动更新失败，请重新打开 AURIX。{e}"));
        }
    }
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn delay(last: u64, current: u64, failed: bool) -> Duration {
    let interval = if failed { 15 * 60 } else { DAY };
    let remaining = if last > current {
        0
    } else {
        interval.saturating_sub(current - last)
    };
    Duration::from_secs(remaining.max(30))
}

impl Updater {
    pub fn start(settings: &Settings, wake: impl Fn() + Send + 'static) -> Option<Self> {
        if !cfg!(feature = "packaged") {
            return None;
        }
        let source = Source::new(
            option_env!("AURIX_UPDATE_REPO")?,
            option_env!("AURIX_PUBLIC_KEY")?,
        )
        .ok()?;
        let db = settings.path().to_owned();
        let dir = db.parent()?.join("updates");
        let path = dir.join("AURIX-Setup.exe");
        let (tx, rx) = mpsc::channel();
        let mut s = State {
            preview: settings.get("update.preview").ok()?.as_deref() == Some("1"),
            auto: settings.get(AUTO).ok()?.as_deref() != Some("0"),
            fetch: settings.get(FETCH).ok()?.as_deref() == Some("1"),
            ..Default::default()
        };
        let state = Arc::new(Mutex::new(s.clone()));
        let cancel = Arc::new(AtomicBool::new(false));
        let updater = Self {
            tx,
            state: state.clone(),
            cancel: cancel.clone(),
        };
        std::thread::Builder::new()
            .name("aurix-updater".into())
            .spawn(move || {
                let publish = |s: &State| {
                    *state.lock().unwrap() = s.clone();
                    wake();
                };
                let mut settings = match Settings::open(db) {
                    Ok(db) => db,
                    Err(e) => {
                        s.message = e.to_string();
                        publish(&s);
                        return;
                    }
                };
                let mut last = settings
                    .get(LAST)
                    .ok()
                    .flatten()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                // Reauthenticate persisted metadata before showing an offline update.
                s.last = last;
                let mut check_failed = false;
                let mut release = settings.get(JSON).ok().flatten().and_then(|json| {
                    let sig = settings.get(SIG).ok()??;
                    source
                        .parse_channel(json.as_bytes(), sig.as_bytes(), s.preview)
                        .ok()?
                });
                if let Some(r) = &release {
                    s.version = Some(r.version.to_string());
                    s.size = r.asset.size;
                    s.ready = verified_file(&path, &source, &r.asset).is_ok();
                    if path.is_file() && !s.ready {
                        s.error = true;
                        s.message = "缓存的安装包校验失败，请重新下载。".into();
                    } else if settings.get(ATTEMPT).ok().flatten() == s.version {
                        s.error = true;
                        s.message = "上次安装未完成，请重试或从版本历史下载安装包。".into();
                    }
                } else if settings
                    .get(ATTEMPT)
                    .ok()
                    .flatten()
                    .is_some_and(|v| v == env!("CARGO_PKG_VERSION"))
                {
                    let _ = std::fs::remove_file(&path);
                    let _ = settings.save(&[(ATTEMPT, ""), (JSON, ""), (SIG, "")]);
                }
                publish(&s);
                loop {
                    let wait = if s.auto {
                        delay(last, now(), check_failed)
                    } else {
                        Duration::from_secs(DAY)
                    };
                    let request = match rx.recv_timeout(wait) {
                        Ok(r) => Some(r),
                        Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) if !s.auto => continue,
                        Err(RecvTimeoutError::Timeout) => None,
                    };
                    let manual = request.is_some();
                    s.busy = true;
                    s.message.clear();
                    s.error = false;
                    let result = (|| -> Result<()> {
                        match request {
                            Some(Request::Later) => {
                                s.later = true;
                                return Ok(());
                            }
                            Some(Request::Preferences(auto, fetch, preview)) => {
                                settings.save(&[
                                    ("update.preview", if preview { "1" } else { "0" }),
                                    (AUTO, if auto { "1" } else { "0" }),
                                    (FETCH, if fetch { "1" } else { "0" }),
                                ])?;
                                if preview != s.preview {
                                    s.preview = preview;
                                    last = 0;
                                    if !preview
                                        && release
                                            .as_ref()
                                            .is_some_and(|r| !r.version.pre.is_empty())
                                    {
                                        s.version = None;
                                        s.ready = false;
                                        release = None;
                                        let _ = std::fs::remove_file(&path);
                                    }
                                }
                                s.auto = auto;
                                s.fetch = fetch;
                                return Ok(());
                            }
                            Some(Request::Skip) => {
                                if let Some(v) = &s.version {
                                    settings.save(&[
                                        (SKIP, v),
                                        (JSON, ""),
                                        (SIG, ""),
                                        (ATTEMPT, ""),
                                    ])?;
                                }
                                release = None;
                                s.version = None;
                                s.ready = false;
                                let _ = std::fs::remove_file(&path);
                                return Ok(());
                            }
                            None | Some(Request::Check) => {
                                s.message = "正在检查更新…".into();
                                publish(&s);
                                last = now();
                                check_failed = true;
                                let (json, sig) = source.fetch(s.preview)?;
                                let found = source.parse_channel(
                                    json.as_bytes(),
                                    sig.as_bytes(),
                                    s.preview,
                                )?;
                                let skipped = settings.get(SKIP)?;
                                let found = found.filter(|r| {
                                    manual || skipped.as_deref() != Some(&r.version.to_string())
                                });
                                let version = found.as_ref().map(|r| r.version.to_string());
                                let (json, sig) = if found.is_some() {
                                    (json.as_str(), sig.as_str())
                                } else {
                                    ("", "")
                                };
                                settings.save(&[
                                    (LAST, &last.to_string()),
                                    (JSON, json),
                                    (SIG, sig),
                                ])?;
                                check_failed = false;
                                s.last = last;
                                s.size = found.as_ref().map_or(0, |r| r.asset.size);
                                s.later = false;
                                if version != s.version {
                                    s.ready = false;
                                    let _ = std::fs::remove_file(&path);
                                }
                                s.version = version;
                                release = found;
                                if let Some(r) = &release {
                                    s.ready = verified_file(&path, &source, &r.asset).is_ok();
                                }
                                if release.is_none() {
                                    s.message = "没有可用更新".into();
                                    let _ = std::fs::remove_file(&path);
                                    return Ok(());
                                }
                                s.message.clear();
                                if !s.fetch || s.ready {
                                    return Ok(());
                                }
                            }
                            Some(Request::Download | Request::Install) => {}
                        }
                        let asset = &release.as_ref().ok_or("请重新检查更新")?.asset;
                        if matches!(request, Some(Request::Install)) {
                            s.ready = false;
                            s.message = "正在验证安装包…".into();
                            publish(&s);
                            let file = verified_file(&path, &source, asset)?;
                            settings
                                .save(&[(ATTEMPT, s.version.as_deref().ok_or("缺少版本号")?)])?;
                            *INSTALL.lock().unwrap() = Some((path.clone(), file));
                            wake();
                            return Ok(());
                        }
                        cancel.store(false, Ordering::Relaxed);
                        s.downloading = true;
                        s.progress = 0.;
                        publish(&s);
                        let data = source.download(asset, |n| {
                            state.lock().unwrap().progress = n as f32 / asset.size as f32;
                            !cancel.load(Ordering::Relaxed)
                        })?;
                        if cancel.load(Ordering::Relaxed) {
                            return Err("已取消".into());
                        }
                        std::fs::create_dir_all(&dir)?;
                        let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
                        temp.write_all(&data)?;
                        temp.persist(&path)?;
                        s.ready = true;
                        s.later = false;
                        Ok(())
                    })();
                    s.busy = false;
                    s.downloading = false;
                    if INSTALL.lock().unwrap().is_some() {
                        break;
                    }
                    if let Err(e) = result {
                        s.error = manual && !cancel.swap(false, Ordering::Relaxed);
                        s.message = if manual { e.to_string() } else { String::new() };
                    }
                    publish(&s);
                }
            })
            .ok()?;
        Some(updater)
    }

    pub fn pending(&self) -> bool {
        INSTALL.lock().unwrap().is_some()
    }

    pub fn snapshot(&self) -> State {
        self.state.lock().unwrap().clone()
    }
    pub fn notify(&self) -> bool {
        let s = self.state.lock().unwrap();
        s.version.is_some() && !s.later
    }
    pub fn request(&self, request: Request) {
        let _ = self.tx.send(request);
    }
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
