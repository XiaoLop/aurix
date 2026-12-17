use super::*;
use eframe::egui::Context;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    io::Read,
    sync::mpsc,
    thread,
    time::Duration,
};

pub(super) type Scan = Result<(Vec<Plugin>, Vec<String>, Vec<Discovery>), String>;

type Loaded = (Option<String>, Result<Plugin, String>);

pub(super) fn load_records(inputs: &[(Source, PathBuf)], ui: &UiRegistry) -> Vec<Loaded> {
    let load = |(_, path): &(Source, PathBuf)| {
        let mut id = None;
        let plugin = Plugin::load_record(path, ui, &mut id);
        (id, plugin)
    };
    if inputs.len() < 2 {
        return inputs.iter().map(load).collect();
    }
    // Bound the number of simultaneous directory walks even for large installations.
    let width = inputs.len().div_ceil(4);
    thread::scope(|scope| {
        let mut chunks = inputs.chunks(width);
        let first = chunks.next().unwrap();
        let pending: Vec<_> = chunks
            .map(|chunk| {
                let task = move || chunk.iter().map(load).collect::<Vec<_>>();
                thread::Builder::new()
                    .spawn_scoped(scope, task)
                    .map_err(|_| chunk)
            })
            .collect();
        let mut records: Vec<_> = first.iter().map(load).collect();
        for result in pending {
            match result {
                Ok(handle) => records.extend(handle.join().unwrap()),
                Err(chunk) => records.extend(chunk.iter().map(load)),
            }
        }
        records
    })
}

pub(super) fn fingerprint(root: &Path) -> Result<u64, String> {
    fn visit(path: &Path, h: &mut DefaultHasher) -> io::Result<()> {
        if manifest::is_link(&path.symlink_metadata()?) {
            return Err(io::Error::other("禁止链接跳转"));
        }
        let mut files = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
        files.sort_by_key(|e| e.file_name());
        for item in files {
            let name = item.file_name();
            let path = item.path();
            if matches!(
                name.to_str(),
                Some(
                    "dist"
                        | ".git"
                        | ".venv"
                        | "__pycache__"
                        | ".pytest_cache"
                        | "plugin-data"
                        | ".env"
                )
            ) || path.extension().is_some_and(|ext| ext == "pyc")
            {
                continue;
            }
            let meta = path.symlink_metadata()?;
            if manifest::is_link(&meta) {
                return Err(io::Error::other("禁止链接跳转"));
            }
            path.hash(h);
            if meta.is_dir() {
                visit(&path, h)?
            } else if meta.is_file() {
                meta.len().hash(h);
                let mut file = fs::File::open(path)?;
                let mut buf = vec![0; 16384];
                loop {
                    let n = file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    h.write(&buf[..n]);
                }
            }
        }
        Ok(())
    }
    let mut hash = DefaultHasher::new();
    visit(root, &mut hash).map_err(|e| format!("读取插件内容失败：{e}"))?;
    Ok(hash.finish())
}

type Sources = Vec<(Source, PathBuf)>;
struct Snapshot {
    epoch: u64,
    sources: Sources,
    result: Scan,
    environment: Vec<(PathBuf, Option<FileStamp>)>,
}

pub struct Scanner {
    epoch: Arc<std::sync::atomic::AtomicU64>,
    request: mpsc::Sender<Sources>,
    response: mpsc::Receiver<Snapshot>,
}

impl Scanner {
    pub fn new(registry: &Registry, ctx: Context) -> io::Result<Self> {
        let (request, rx) = mpsc::channel::<Sources>();
        let (tx, response) = mpsc::channel();
        let epoch = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let generation = epoch.clone();
        let root = registry.root.clone();
        let ui = registry.ui.clone();
        let mut sources = registry.additional.clone();
        thread::Builder::new()
            .name("plugin-scanner".into())
            .spawn(move || {
                let watch = |sources: &Sources| {
                    sources
                        .iter()
                        .filter(|(s, _)| *s == Source::Development)
                        .map(|(_, p)| fingerprint(p))
                        .collect::<Vec<_>>()
                };
                let mut baseline = watch(&sources);
                let mut pending = None;
                loop {
                    let manual = if baseline.is_empty() {
                        match rx.recv() {
                            Ok(s) => Some(s),
                            Err(_) => return,
                        }
                    } else {
                        match rx.recv_timeout(Duration::from_millis(500)) {
                            Ok(s) => Some(s),
                            Err(mpsc::RecvTimeoutError::Timeout) => None,
                            Err(_) => return,
                        }
                    };
                    if let Some(next) = manual {
                        sources = rx.try_iter().last().unwrap_or(next);
                        baseline = watch(&sources);
                    } else {
                        let now = watch(&sources);
                        if now == baseline {
                            pending = None;
                            continue;
                        }
                        if pending.as_ref() != Some(&now) {
                            pending = Some(now);
                            continue;
                        }
                        baseline = now;
                    }
                    pending = None;
                    let epoch = generation.load(std::sync::atomic::Ordering::Acquire);
                    let result = Registry::scan_managed(&root, &ui, &sources);
                    match &result {
                        Ok((_, errors, _)) => log_diagnostics(errors),
                        Err(e) => log_diagnostics(std::slice::from_ref(e)),
                    }
                    let snapshot = Snapshot {
                        epoch,
                        sources: sources.clone(),
                        result,
                        environment: environment_stamps(&root),
                    };
                    if tx.send(snapshot).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            epoch,
            request,
            response,
        })
    }

    pub fn request(&self, registry: &Registry) {
        self.epoch
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        let _ = self.request.send(registry.additional.clone());
    }

    pub fn poll(&self, registry: &mut Registry) -> Option<ReloadReport> {
        let snapshot = self
            .response
            .try_iter()
            .filter(|s| {
                s.epoch == self.epoch.load(std::sync::atomic::Ordering::Acquire)
                    && s.sources == registry.additional
            })
            .last()?;
        Some(registry.apply_scan(snapshot.result, snapshot.environment))
    }
}
