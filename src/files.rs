use crate::{platform, shelf::Shelf, storage::Settings};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    os::windows::{ffi::OsStringExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant, SystemTime},
};

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub enum Op {
    Result,
    Open,
    Locate,
    Path,
    Copy,
    Send,
}
impl Op {
    pub const BASIC: [Self; 4] = [Self::Open, Self::Locate, Self::Path, Self::Copy];
    pub fn title(self) -> &'static str {
        match self {
            Self::Result | Self::Open => "打开",
            Self::Locate => "打开所在目录",
            Self::Path => "复制路径",
            Self::Copy => "复制文件",
            Self::Send => "发送到命令面板",
        }
    }
}
pub fn execute(path: &Path, op: Op) -> std::io::Result<()> {
    use std::{io::Error, os::windows::process::CommandExt};
    if op != Op::Path {
        std::fs::metadata(path)?;
    }
    match op {
        Op::Open | Op::Result => platform::open_path(path),
        Op::Locate => std::process::Command::new("explorer.exe")
            .raw_arg("/select,")
            .arg(path)
            .spawn()
            .map(|_| ()),
        Op::Path => platform::copy_command_result(path.display().to_string()).map_err(Error::other),
        Op::Copy => platform::copy_file(path).map_err(Error::other),
        Op::Send => unreachable!(),
    }
}
pub fn web_url(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.contains(char::is_whitespace) || s.contains('\\') {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let u = if lower.starts_with("www.") {
        format!("https://{s}")
    } else if lower.starts_with("http://") || lower.starts_with("https://") {
        s.to_owned()
    } else {
        return None;
    };
    let url = url::Url::parse(&u).ok()?;
    let host = url.host_str()?;
    if host.trim_end_matches('.').eq_ignore_ascii_case("www") {
        return None;
    }
    Some(url.into())
}
pub fn english(s: &str) -> bool {
    let s = s.trim();
    !s.contains(['\\', '/'])
        && !s.split_once(':').is_some_and(|(scheme, tail)| {
            scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
                && !tail.starts_with(char::is_whitespace)
        })
        && crate::plugins::english_text(s)
        && !s.starts_with("www.")
        && !s.to_lowercase().ends_with(".exe")
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub detail: String,
    pub folder: bool,
    pinned: bool,
    lower: String,
    pinyin: Option<(String, String)>,
}
impl Entry {
    pub fn new(path: PathBuf, folder: bool, pinned: bool) -> Self {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let lower = name.to_lowercase();
        let pinyin = crate::search::pinyin_forms(&lower);
        Self {
            detail: path.display().to_string(),
            path,
            name,
            folder,
            pinned,
            lower,
            pinyin,
        }
    }
    fn rank(&self, q: &str) -> Option<u8> {
        Some(if self.lower == q {
            0
        } else if self.lower.starts_with(q) {
            1
        } else if self.lower.contains(q) {
            2
        } else if self
            .pinyin
            .as_ref()
            .is_some_and(|(a, b)| a.contains(q) || b.contains(q))
        {
            3
        } else {
            return None;
        })
    }
}
#[derive(Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Config {
    off: bool,
    skip: [bool; 5],
    shallow: bool,
    extra: Vec<PathBuf>,
}
impl Config {
    fn roots(&self) -> Vec<PathBuf> {
        use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
        let mut roots = self.extra.clone();
        for (i, id) in [FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Documents]
            .iter()
            .enumerate()
        {
            if self.skip[i] {
                continue;
            }
            unsafe {
                if let Ok(p) = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None) {
                    roots.push(std::ffi::OsString::from_wide(p.as_wide()).into());
                    CoTaskMemFree(Some(p.0.cast()));
                }
            }
        }
        roots
    }
}
type Stamp = HashMap<PathBuf, SystemTime>;
type Snapshot = (Arc<Vec<Entry>>, Stamp);
#[derive(Default)]
pub struct Index {
    last: std::cell::RefCell<(String, Vec<Entry>)>,
    config: Config,
    cache: Option<PathBuf>,
    input: String,
    error: String,
    entries: Arc<Vec<Entry>>,
    pending: Option<mpsc::Receiver<Snapshot>>,
    stamps: Stamp,
    next: Option<Instant>,
    pins: Vec<(PathBuf, bool)>,
    loaded: bool,
    dirty: bool,
}
impl Index {
    pub fn load(&mut self, settings: Option<&Settings>) {
        self.cache = platform::data_dir().map(|dir| dir.join("file-index-v1.json"));
        self.config = settings
            .and_then(|s| s.get("files.config").ok().flatten())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
    }
    pub fn settings(&mut self, ui: &mut egui::Ui, settings: Option<&mut Settings>) {
        use crate::ui::settings::{status_banner, style, toggle_switch};
        use aurix_plugin_sdk::theme::MUTED;
        egui::CollapsingHeader::new(egui::RichText::new("文件搜索").size(16.).strong())
            .icon(style::disclosure)
            .show_unindented(ui, |ui| {
                let old = self.config.clone();
                let toggle = |ui: &mut egui::Ui, x: &mut bool, name: &str| {
                    let mut value = !*x;
                    style::checkbox(ui, &mut value, name);
                    *x = !value;
                };
                for (name, off) in [
                    ("启用文件搜索", &mut self.config.off),
                    ("搜索子目录", &mut self.config.shallow),
                ] {
                    style::trailing_row(ui, egui::RichText::new(name).size(13.5), |ui| {
                        let mut enabled = !*off;
                        toggle_switch(ui, &mut enabled, true);
                        *off = !enabled;
                    });
                }
                ui.horizontal_wrapped(|ui| {
                    for (i, name) in ["桌面", "下载", "文档", "固定文件夹", "固定文件"]
                        .iter()
                        .enumerate()
                    {
                        toggle(ui, &mut self.config.skip[i], name);
                    }
                });
                self.config.extra.retain(|p| {
                    style::trailing_row(ui, egui::RichText::new(p.display().to_string()), |ui| {
                        !style::secondary_button(ui, "移除", true).clicked()
                    })
                });
                ui.horizontal(|ui| {
                    ui.add(
                        style::field_before_buttons(ui, &mut self.input, &["添加目录", "刷新索引"])
                            .hint_text(egui::RichText::new("目录绝对路径").color(MUTED)),
                    );
                    if style::primary_button(ui, "添加目录", true).clicked() {
                        let path = PathBuf::from(self.input.trim().trim_matches('"'));
                        if path.is_absolute() && path.is_dir() && !self.config.extra.contains(&path)
                        {
                            self.config.extra.push(path);
                            self.input.clear();
                            self.error.clear()
                        } else {
                            self.error = "请输入有效且未添加的绝对目录路径".into()
                        }
                    }
                    if ui.button("刷新索引").clicked() {
                        self.dirty = true;
                    }
                });
                if old != self.config {
                    let json = serde_json::to_string(&self.config).unwrap();
                    if settings.is_some_and(|s| s.save(&[("files.config", &json)]).is_ok()) {
                        self.dirty = true;
                        self.last.take();
                        self.entries = Arc::default();
                        self.error.clear()
                    } else {
                        self.config = old;
                        self.error = "无法保存搜索设置".into()
                    }
                }
                ui.label(
                    egui::RichText::new(format!("已索引 {} 项", self.entries.len()))
                        .size(12.)
                        .color(MUTED),
                );
                if !self.error.is_empty() {
                    status_banner(ui, Err(&self.error));
                }
            });
        ui.add_space(4.);
    }
    pub fn update(&mut self, ctx: &egui::Context, shelf: &Shelf, visible: bool) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((entries, stamps)) => {
                    if !self.dirty {
                        if !Arc::ptr_eq(&self.entries, &entries) {
                            self.last.take();
                        }
                        self.entries = entries;
                        self.stamps = stamps;
                    }
                    ctx.request_repaint();
                    return;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                _ => {}
            }
            self.pending = None;
        }
        if self.config.off {
            if self.dirty {
                self.last.take();
                self.entries = Arc::default();
                self.stamps.clear();
                self.dirty = false;
                if let Some(cache) = &self.cache {
                    let _ = std::fs::remove_file(cache);
                }
            }
            return;
        }
        let pins: Vec<_> = shelf
            .items()
            .iter()
            .map(|i| {
                (
                    i.path.clone(),
                    i.kind == crate::shelf::ShelfItemKind::Folder,
                )
            })
            .collect();
        if pins != self.pins {
            self.dirty = true;
            self.pins = pins;
        }
        if !visible && self.loaded && !self.dirty {
            return;
        }
        if visible {
            ctx.request_repaint_after(Duration::from_secs(4));
        }
        if !self.dirty && self.next.is_some_and(|n| Instant::now() < n) {
            return;
        }
        self.next = Some(Instant::now() + Duration::from_secs(4));
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        let cfg = self.config.clone();
        let pins = self.pins.clone();
        let stamps = std::mem::take(&mut self.stamps);
        let old = self.entries.clone();
        let force = self.dirty;
        self.dirty = false;
        let first = !self.loaded;
        self.loaded = true;
        let cache = self.cache.clone();
        std::thread::spawn(move || {
            let signature = serde_json::to_string(&(&cfg, &pins)).unwrap_or_default();
            if first
                && let Some(bytes) = cache.as_ref().and_then(|p| std::fs::read(p).ok())
                && let Ok((key, entries)) = serde_json::from_slice::<(String, Vec<Entry>)>(&bytes)
                && key == signature
            {
                // Publish cached names while the first live scan runs.
                let _ = tx.send((Arc::new(entries), Stamp::new()));
                ctx.request_repaint();
            }
            let mut roots = cfg.roots();
            let mut fixed = vec![];
            for (p, folder) in pins {
                if !cfg.skip[if folder { 3 } else { 4 }] {
                    if folder {
                        roots.push(p.clone())
                    }
                    fixed.push((p, folder));
                }
            }
            let stamp = |p: &Path| {
                p.metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(SystemTime::UNIX_EPOCH)
            };
            if !force && !stamps.is_empty() && stamps.iter().all(|(p, t)| stamp(p) == *t) {
                let _ = tx.send((old, stamps));
                ctx.request_repaint();
                return;
            }
            // Reuse entries below directories whose listing did not change.
            let mut unchanged = HashMap::<&Path, Vec<&Entry>>::new();
            if !force {
                for entry in old.iter().filter(|e| !e.pinned) {
                    if let Some(parent) = entry.path.parent() {
                        unchanged.entry(parent).or_default().push(entry);
                    }
                }
            }
            let mut seen = HashSet::new();
            let mut dirs = Stamp::new();
            let mut out = vec![];
            let mut add = |entry: Entry| {
                if seen.insert(entry.path.to_string_lossy().to_lowercase()) {
                    out.push(entry);
                }
            };
            for (p, is_dir) in fixed {
                add(Entry::new(p, is_dir, true));
            }
            while let Some(dir) = roots.pop() {
                if dirs.contains_key(&dir) {
                    continue;
                }
                let modified = stamp(&dir);
                dirs.insert(dir.clone(), modified);
                if !force
                    && modified != SystemTime::UNIX_EPOCH
                    && stamps.get(&dir) == Some(&modified)
                    && let Some(entries) = unchanged.get(dir.as_path())
                {
                    for e in entries {
                        if e.folder && !cfg.shallow {
                            roots.push(e.path.clone())
                        }
                        add((*e).clone());
                    }
                    continue;
                }
                if dir
                    .symlink_metadata()
                    .is_ok_and(|m| m.file_attributes() & 0x400 != 0)
                {
                    continue;
                }
                let Ok(items) = dir.read_dir() else { continue };
                for item in items.flatten() {
                    let Ok(m) = item.metadata() else { continue };
                    if m.file_attributes() & 0x406 != 0 {
                        continue;
                    }
                    let path = item.path();
                    if m.is_dir() {
                        if matches!(
                            item.file_name().to_string_lossy().to_lowercase().as_str(),
                            ".git" | "node_modules" | "target" | ".venv"
                        ) {
                            continue;
                        }
                        if !cfg.shallow {
                            roots.push(path.clone());
                        }
                    }
                    add(Entry::new(path, m.is_dir(), false));
                }
            }
            if let Some(path) = cache
                && let Ok(data) = serde_json::to_vec(&(signature, &out))
            {
                let _ = std::fs::write(path, data);
            }
            let _ = tx.send((Arc::new(out), dirs));
            ctx.request_repaint();
        });
    }
    pub fn search(&self, q: &str) -> Vec<Entry> {
        if self.config.off {
            return vec![];
        }
        if self.last.borrow().0 == q {
            return self.last.borrow().1.clone();
        }
        let mut hits: Vec<_> = self
            .entries
            .iter()
            .filter_map(|e| Some(((e.rank(q)?, !e.pinned, e.lower.len(), &e.path), e)))
            .collect();
        if hits.len() > 10 {
            hits.select_nth_unstable_by_key(10, |p| p.0);
            hits.truncate(10);
        }
        hits.sort_unstable_by_key(|p| p.0);
        let hits: Vec<_> = hits.into_iter().map(|(_, e)| e.clone()).collect();
        self.last.replace((q.into(), hits.clone()));
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn link_priority_and_plain_english() {
        assert_eq!(
            web_url(" https://example.com/a?q=1#b ").as_deref(),
            Some("https://example.com/a?q=1#b")
        );
        assert_eq!(
            web_url("www.example.com").as_deref(),
            Some("https://www.example.com/")
        );
        for invalid in [
            "javascript:alert(1)",
            "file:///foo",
            "https://x http://y",
            r"C:\users\sample",
            "123",
        ] {
            assert!(web_url(invalid).is_none());
            assert!(!english(invalid));
        }
        assert!(english("Hello,\nworld!"));
        assert!(!english("中文 hello"));
    }
    #[test]
    fn background_scan_updates_and_excludes_build_directories() {
        let root = std::env::temp_dir().join(format!(
            "aurix-index-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let docs = root.join("中文 目录");
        let target = root.join("target");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir(&target).unwrap();
        std::fs::write(docs.join("first.txt"), "").unwrap();
        std::fs::write(target.join("ignore.txt"), "").unwrap();
        let shelf = Shelf::for_test(":memory:".into());
        let ctx = egui::Context::default();
        let mut index = Index {
            config: Config {
                skip: [true; 5],
                extra: vec![root.clone()],
                ..Default::default()
            },
            ..Default::default()
        };
        let scan = |index: &mut Index| {
            index.next = None;
            let start = Instant::now();
            loop {
                index.update(&ctx, &shelf, true);
                if index.pending.is_none() {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        scan(&mut index);
        assert_eq!(index.search("txt").len(), 1);
        std::thread::sleep(Duration::from_millis(25));
        std::fs::rename(docs.join("first.txt"), docs.join("second.txt")).unwrap();
        scan(&mut index);
        assert_eq!(index.search("txt")[0].name, "second.txt");
        std::thread::sleep(Duration::from_millis(25));
        std::fs::remove_file(docs.join("second.txt")).unwrap();
        scan(&mut index);
        assert!(index.search("txt").is_empty());
        std::fs::remove_file(target.join("ignore.txt")).unwrap();
        std::fs::remove_dir(target).unwrap();
        std::fs::remove_dir(docs).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    #[test]
    fn ranking_pinyin_pins_and_limit() {
        let mut entries = vec![
            Entry::new("项目说明.md".into(), false, false),
            Entry::new("a/report".into(), false, false),
            Entry::new("b/report".into(), false, true),
        ];
        entries.extend((0..20).map(|n| Entry::new(format!("report-{n}.md").into(), false, false)));
        let index = Index {
            entries: Arc::new(entries),
            ..Default::default()
        };
        assert_eq!(index.search("xmsm")[0].name, "项目说明.md");
        assert_eq!(index.search("xiangmu")[0].name, "项目说明.md");
        assert_eq!(index.search("report").len(), 10);
        assert!(index.search("report")[0].pinned);
        assert_eq!(index.search(".md").len(), 10);
    }
    #[test]
    fn fifty_thousand_file_lookup() {
        let entries = (0..50000)
            .map(|n| Entry::new(format!("D:/docs/report-{n}.md").into(), false, false))
            .collect();
        let index = Index {
            entries: Arc::new(entries),
            ..Default::default()
        };
        let mut times = vec![];
        for q in ["report", "report-42", "md", "xyz", "-01"]
            .into_iter()
            .cycle()
            .take(20)
        {
            let start = Instant::now();
            std::hint::black_box(index.search(q));
            times.push(start.elapsed());
        }
        times.sort();
        println!("50k lookup P95 {:?}", times[18]);
    }
}
