use std::{
    collections::HashSet,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::Context;
use windows::{
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{
            BHID_EnumItems, IEnumShellItems, IShellItem, SHCreateItemFromParsingName, SIGDN,
            SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY,
        },
    },
    core::w,
};
use windows_sys::Win32::{
    System::Threading::CREATE_NO_WINDOW,
    UI::{
        Input::KeyboardAndMouse::GetActiveWindow,
        WindowsAndMessaging::{IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO, MessageBoxW},
    },
};

use crate::search::pinyin_forms;

use super::{
    shell::{ComGuard, LaunchError, launch_app, launch_shell_entry, launch_system_tool},
    windows_entries::{SETTINGS, TOOLS},
};

mod shortcuts;
use shortcuts::{ShortcutFile, ShortcutSource, read_shortcuts, shortcut_files, windows_sources};

const REFRESH_INTERVAL: Duration = Duration::from_secs(30);
const SHORTCUT_POLL_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum SearchTarget {
    Shortcut(PathBuf),
    AppProtocol { shortcut: PathBuf, uri: String },
    Shell(String),
    Tool(PathBuf, Option<&'static str>),
    Power(PowerAction),
}

impl SearchTarget {
    pub fn usage_key(&self) -> String {
        fn path_key(path: &Path) -> String {
            if let Some(path) = path.to_str() {
                return format!("utf8:{path}");
            }
            let wide: String = path
                .as_os_str()
                .encode_wide()
                .map(|unit| format!("{unit:04x}"))
                .collect();
            format!("utf16:{wide}")
        }

        match self {
            Self::Shortcut(path) | Self::AppProtocol { shortcut: path, .. } => {
                format!("app:shortcut:{}", path_key(path))
            }
            Self::Shell(uri) => format!("app:shell:{uri}"),
            Self::Tool(path, args) => {
                let path = path_key(path);
                format!(
                    "app:tool:{}:{path}:{}",
                    path.len(),
                    args.unwrap_or_default()
                )
            }
            Self::Power(PowerAction::Shutdown) => "app:power:shutdown".into(),
            Self::Power(PowerAction::Restart) => "app:power:restart".into(),
        }
    }

    pub fn launch(&self) -> Result<bool, LaunchError> {
        match self {
            Self::Shortcut(path) => launch_app(path).map(|_| true),
            Self::AppProtocol { uri, .. } => launch_shell_entry(uri).map(|_| true),
            Self::Shell(uri) => launch_shell_entry(uri).map(|_| true),
            Self::Tool(path, args) => launch_system_tool(path, *args).map(|_| true),
            Self::Power(action) => action.confirm_and_execute(),
        }
    }

    pub fn icon(&self) -> Option<eframe::egui::ColorImage> {
        match self {
            Self::Shortcut(path)
            | Self::AppProtocol { shortcut: path, .. }
            | Self::Tool(path, _) => super::shell::app_icon_at_size(path, 48),
            Self::Shell(uri) if uri.starts_with("shell:") => {
                super::shell::shell_entry_icon(uri, 48)
            }
            Self::Shell(_) | Self::Power(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum PowerAction {
    Shutdown,
    Restart,
}

impl PowerAction {
    fn name(self) -> &'static str {
        match self {
            Self::Shutdown => "关机",
            Self::Restart => "重启",
        }
    }

    fn arguments(self) -> [&'static str; 3] {
        match self {
            Self::Shutdown => ["/s", "/t", "0"],
            Self::Restart => ["/r", "/t", "0"],
        }
    }

    fn confirm_and_execute(self) -> Result<bool, LaunchError> {
        let title = format!("确认{}", self.name())
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let message = format!("确定要{}吗？请先保存正在编辑的文件。", self.name())
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>();
        let choice = unsafe {
            MessageBoxW(
                GetActiveWindow(),
                message.as_ptr(),
                title.as_ptr(),
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
            )
        };
        if choice != IDYES {
            return Ok(false);
        }

        let error = |source| LaunchError {
            stage: "执行电源操作",
            source,
            explorer_error: None,
        };
        let output = Command::new(windows_directory().join("System32/shutdown.exe"))
            .args(self.arguments())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(error)?;
        if !output.status.success() {
            return Err(error(std::io::Error::other(format!(
                "Windows 拒绝了{}请求（{}）",
                self.name(),
                output.status
            ))));
        }
        Ok(true)
    }
}

pub struct IndexedApp {
    pub name: String,
    pub target: SearchTarget,
    pub is_system: bool,
    aliases: &'static [&'static str],
    pub description: String,
    search_name: String,
    pinyin: Option<(String, String)>,
    abbreviations: Vec<String>,
}

impl IndexedApp {
    pub fn new(name: String, path: PathBuf) -> Self {
        Self::entry(name, SearchTarget::Shortcut(path), false, &[])
    }

    fn entry(
        name: String,
        target: SearchTarget,
        is_system: bool,
        aliases: &'static [&'static str],
    ) -> Self {
        let search_name = name
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let pinyin = pinyin_forms(&search_name);
        let abbreviations = word_abbreviations(&search_name);
        Self {
            search_name,
            abbreviations,
            pinyin,
            description: match &target {
                SearchTarget::Shortcut(path)
                | SearchTarget::AppProtocol { shortcut: path, .. }
                | SearchTarget::Tool(path, _) => path.display().to_string(),
                SearchTarget::Shell(uri) => uri.clone(),
                SearchTarget::Power(_) => "确认后执行 Windows 电源操作".into(),
            },
            name,
            target,
            is_system,
            aliases,
        }
    }
}

#[derive(Default)]
pub struct AppIndex {
    apps: std::sync::Arc<[IndexedApp]>,
    worker: Option<IndexWorker>,
    last_refresh: Option<Instant>,
}

struct IndexWorker {
    refresh: SyncSender<()>,
    updates: Receiver<Vec<IndexedApp>>,
}

impl AppIndex {
    pub fn refresh(&mut self, ctx: &Context) {
        self.refresh_with(ctx, Instant::now(), windows_sources);
    }

    fn refresh_with(
        &mut self,
        ctx: &Context,
        now: Instant,
        sources: impl Fn() -> Vec<ShortcutSource> + Send + 'static,
    ) {
        self.collect();
        if self
            .last_refresh
            .is_some_and(|last| now.duration_since(last) < REFRESH_INTERVAL)
        {
            return;
        }
        if let Some(worker) = &self.worker {
            if worker.refresh.try_send(()).is_ok() {
                self.last_refresh = Some(now);
            }
            return;
        }
        let (refresh, requests) = mpsc::sync_channel(1);
        let (results, updates) = mpsc::channel();
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("windows-app-index".into())
            .spawn(move || watch_app_sources(sources, requests, results, ctx))
        {
            Ok(_) => {
                self.worker = Some(IndexWorker { refresh, updates });
                self.last_refresh = Some(now);
            }
            Err(error) => eprintln!("[应用索引] 无法启动扫描线程：{error}"),
        }
    }

    pub fn apps(&mut self) -> &std::sync::Arc<[IndexedApp]> {
        self.collect();
        &self.apps
    }

    fn collect(&mut self) {
        while let Some(worker) = &self.worker {
            match worker.updates.try_recv() {
                Ok(apps) => self.apps = apps.into(),
                Err(TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.last_refresh = None;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
    }
}

fn watch_app_sources(
    sources: impl Fn() -> Vec<ShortcutSource>,
    requests: Receiver<()>,
    results: mpsc::Sender<Vec<IndexedApp>>,
    ctx: Context,
) {
    let _com = ComGuard::enter();
    let mut directories = sources();
    let mut indexed_files = Vec::new();
    let mut refresh_requested = true;
    loop {
        // Poll shortcut metadata without keeping directory handles open or reopening unchanged links.
        let files = shortcut_files(&directories);
        if refresh_requested || files != indexed_files {
            if results.send(scan_windows_entries(&files)).is_err() {
                break;
            }
            indexed_files = files;
            ctx.request_repaint();
        }
        refresh_requested = match requests.recv_timeout(SHORTCUT_POLL_INTERVAL) {
            Ok(()) => {
                directories = sources();
                true
            }
            Err(RecvTimeoutError::Timeout) => false,
            Err(RecvTimeoutError::Disconnected) => break,
        };
    }
}

#[cfg(test)]
fn matching_apps<'a>(
    apps: &'a [IndexedApp],
    query: &str,
    boost: impl Fn(&SearchTarget) -> usize,
) -> Vec<&'a IndexedApp> {
    ranked_indices(apps, query, boost)
        .into_iter()
        .map(|(i, _)| &apps[i])
        .collect()
}

pub(crate) fn ranked_indices(
    apps: &[IndexedApp],
    query: &str,
    boost: impl Fn(&SearchTarget) -> usize,
) -> Vec<(usize, bool)> {
    let query = query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    let romanized: String = query.chars().filter(|ch| !ch.is_whitespace()).collect();
    let romanized = romanized
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric())
        .then_some(romanized.as_str());
    let mut matches = apps
        .iter()
        .enumerate()
        .filter_map(|(index, app)| {
            let (rank, position) = match_rank(&app.search_name, &query, 0)
                .or_else(|| {
                    app.aliases
                        .iter()
                        .filter_map(|alias| match_rank(alias, &query, 0))
                        .min()
                })
                .or_else(|| {
                    let (full, initials) = app.pinyin.as_ref()?;
                    let query = romanized?;
                    match_rank(full, query, 3).or_else(|| match_rank(initials, query, 6))
                })
                .or_else(|| {
                    let query = romanized?;
                    if query.len() < 2 {
                        return None;
                    }
                    app.abbreviations
                        .iter()
                        .filter(|alias| alias.starts_with(query))
                        .map(|alias| {
                            (
                                if alias == query { 9 } else { 10 },
                                alias.len() - query.len(),
                            )
                        })
                        .min()
                })?;
            // A literal substring can match before an exact alias or spelling.
            // Preserve that evidence for the palette's cross-type ordering.
            let exact = app.search_name == query
                || app.aliases.contains(&query.as_str())
                || romanized.is_some_and(|q| {
                    app.pinyin
                        .as_ref()
                        .is_some_and(|(full, initials)| q == full || q == initials)
                        || (q.len() >= 2
                            && app
                                .abbreviations
                                .last()
                                .is_some_and(|initials| q == initials))
                });
            let bonus = if matches!(app.target, SearchTarget::Power(_)) {
                0
            } else {
                boost(&app.target)
            };
            let score = 4 * i32::from(rank) + position.min(12) as i32 - bonus.min(52) as i32;
            Some((
                (!exact, app.search_name != query, score, rank),
                position,
                index,
            ))
        })
        .collect::<Vec<_>>();
    matches.sort_unstable_by(|(rank_a, pos_a, i), (rank_b, pos_b, j)| {
        let (a, b) = (&apps[*i], &apps[*j]);
        (rank_a, pos_a, &a.search_name, !a.is_system, &a.target).cmp(&(
            rank_b,
            pos_b,
            &b.search_name,
            !b.is_system,
            &b.target,
        ))
    });
    let mut names = HashSet::new();
    matches
        .into_iter()
        .map(|((non_exact, ..), _, index)| (index, !non_exact))
        .filter(|&(index, _)| {
            let app = &apps[index];
            matches!(
                app.target,
                SearchTarget::Shortcut(_) | SearchTarget::AppProtocol { .. }
            ) || names.insert(app.search_name.as_str())
        })
        .collect()
}

fn word_abbreviations(name: &str) -> Vec<String> {
    let words = name
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    if words.len() < 2 {
        return Vec::new();
    }
    let mut aliases = Vec::with_capacity(words.len() + 1);
    let mut initials = String::new();
    for (index, word) in words.iter().enumerate() {
        let mut alias = initials.clone();
        for tail in &words[index..] {
            alias.push_str(tail);
        }
        aliases.push(alias);
        initials.push(char::from(word.as_bytes()[0]));
    }
    aliases.push(initials);
    aliases
}

fn match_rank(name: &str, query: &str, base: u8) -> Option<(u8, usize)> {
    let position = name.find(query)?;
    let offset = if name == query {
        0
    } else if position == 0 {
        1
    } else {
        2
    };
    Some((base + offset, position))
}

fn scan_windows_entries(files: &[ShortcutFile]) -> Vec<IndexedApp> {
    let mut apps = system_entries();
    append_packaged_apps(&mut apps);
    apps.extend(read_shortcuts(files));
    apps.sort_unstable_by(|a, b| (&a.target, &a.search_name).cmp(&(&b.target, &b.search_name)));
    apps.dedup_by(|a, b| a.target == b.target && a.search_name == b.search_name);
    apps
}

fn windows_directory() -> PathBuf {
    std::env::var_os("WINDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
}

fn system_entries() -> Vec<IndexedApp> {
    let mut apps = Vec::new();
    for (name, uri, aliases) in [
        (
            "设置",
            "ms-settings:",
            &["settings", "windows 设置", "系统设置", "sz"][..],
        ),
        (
            "此电脑",
            "shell:MyComputerFolder",
            &["我的电脑", "this pc", "my computer"],
        ),
        ("控制面板", "shell:ControlPanelFolder", &["control panel"]),
    ] {
        apps.push(IndexedApp::entry(
            name.into(),
            SearchTarget::Shell(uri.into()),
            true,
            aliases,
        ));
    }
    apps.extend(SETTINGS.iter().map(|&(name, uri)| {
        IndexedApp::entry(name.into(), SearchTarget::Shell(uri.into()), true, &[])
    }));

    let windows = windows_directory();
    let system32 = windows.join("System32");
    if system32.join("shutdown.exe").is_file() {
        for (action, aliases) in [
            (
                PowerAction::Shutdown,
                &["shutdown", "shut down", "关闭电脑", "关闭计算机", "gj"][..],
            ),
            (
                PowerAction::Restart,
                &["restart", "reboot", "重新启动", "chongqi", "cq"],
            ),
        ] {
            apps.push(IndexedApp::entry(
                action.name().into(),
                SearchTarget::Power(action),
                true,
                aliases,
            ));
        }
    }
    let powershell = system32.join("WindowsPowerShell/v1.0");
    let app_aliases = std::env::var_os("LOCALAPPDATA")
        .map(|local| PathBuf::from(local).join("Microsoft/WindowsApps"));
    for &(name, command) in TOOLS.iter().chain(&[("文件资源管理器", "explorer.exe")]) {
        let aliases: &[&str] = match name {
            "文件资源管理器" => &["资源管理器", "explorer", "file explorer"],
            "回收站" => &["recycle bin", "trash"],
            "命令提示符" => &["cmd", "cmd 终端", "command prompt"],
            "任务管理器" => &["task manager", "taskmgr"],
            _ => &[],
        };
        let target = if command.starts_with("shell:") {
            SearchTarget::Shell(command.into())
        } else {
            let (program, args) = command
                .split_once(' ')
                .map_or((command, None), |(program, args)| (program, Some(args)));
            let path = [&system32, &windows, &powershell]
                .into_iter()
                .chain(app_aliases.as_ref())
                .map(|dir| dir.join(program))
                .find(|path| path.is_file());
            let Some(path) = path else { continue };
            SearchTarget::Tool(path, args)
        };
        apps.push(IndexedApp::entry(name.into(), target, true, aliases));
    }
    apps
}

fn append_packaged_apps(apps: &mut Vec<IndexedApp>) {
    let folder: windows::core::Result<IShellItem> =
        unsafe { SHCreateItemFromParsingName(w!("shell:AppsFolder"), None) };
    let Ok(folder) = folder else { return };
    let items: windows::core::Result<IEnumShellItems> =
        unsafe { folder.BindToHandler(None, &BHID_EnumItems) };
    let Ok(items) = items else { return };
    loop {
        let mut slot = [None];
        if unsafe { items.Next(&mut slot, None) }.is_err() {
            break;
        }
        let [Some(item)] = slot else { break };
        let Some(parsing_name) = display_name(&item, SIGDN_DESKTOPABSOLUTEPARSING) else {
            continue;
        };
        let app_id = parsing_name.rsplit('\\').next().unwrap_or(&parsing_name);
        // AppsFolder also lists classic desktop entries. Use it for packaged app IDs.
        if !app_id.contains('!') || app_id.contains([':', '/', '\\']) {
            continue;
        }
        if let Some(name) = display_name(&item, SIGDN_NORMALDISPLAY) {
            apps.push(IndexedApp::entry(
                name,
                SearchTarget::Shell(format!("shell:AppsFolder\\{app_id}")),
                false,
                &[],
            ));
        }
    }
}

fn display_name(item: &IShellItem, kind: SIGDN) -> Option<String> {
    let name = unsafe { item.GetDisplayName(kind).ok()? };
    let result = unsafe { name.to_string().ok() };
    unsafe { CoTaskMemFree(Some(name.0.cast())) };
    result
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        os::windows::ffi::OsStrExt,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };

    use windows::{
        Win32::{
            System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile},
            UI::Shell::{IShellLinkW, ShellLink},
        },
        core::{Interface, PCWSTR},
    };

    use super::*;

    fn matching_apps<'a>(apps: &'a [IndexedApp], query: &str) -> Vec<&'a IndexedApp> {
        super::matching_apps(apps, query, |_| 0)
    }

    #[test]
    fn usage_breaks_close_app_matches_without_displacing_an_exact_match() {
        use crate::storage::search_usage::SearchUsage;

        let apps = [
            IndexedApp::new("Code".into(), "exact.lnk".into()),
            IndexedApp::new("Code Alpha".into(), "alpha.lnk".into()),
            IndexedApp::new("Code Beta".into(), "beta.lnk".into()),
            IndexedApp::new("Code Gamma".into(), "gamma.lnk".into()),
            IndexedApp::new("Unrelated".into(), "other.lnk".into()),
        ];
        let now = 90 * 24 * 60 * 60;
        let mut usage = SearchUsage::default();
        usage.record(apps[2].target.usage_key(), now - 1).unwrap();
        for _ in 0..4 {
            usage.record(apps[3].target.usage_key(), now - 1).unwrap();
        }
        usage.record(apps[4].target.usage_key(), now).unwrap();
        let names: Vec<_> = super::matching_apps(&apps, "code", |target| {
            usage.boost(&target.usage_key(), now)
        })
        .into_iter()
        .map(|app| app.name.as_str())
        .collect();
        assert_eq!(names, ["Code", "Code Gamma", "Code Beta", "Code Alpha"]);
    }

    #[test]
    fn index_refreshes_when_desktop_shortcuts_are_added_renamed_and_removed() {
        let _com = ComGuard::enter();
        let desktop = test_directory("watcher");
        let initial = desktop.join("Old app.lnk");
        let added = desktop.join("New app.lnk");
        let renamed = desktop.join("Renamed app.lnk");
        let explorer = windows_directory().join("explorer.exe");
        save_shortcut(&initial, &explorer, &desktop, "");
        let ctx = Context::default();
        let mut index = AppIndex::default();
        let wait_for = |index: &mut AppIndex, query: &str, expected: bool| {
            let deadline = Instant::now() + Duration::from_secs(8);
            while (!matching_apps(index.apps(), query).is_empty()) != expected {
                assert!(Instant::now() < deadline, "unexpected results for {query}");
                thread::sleep(Duration::from_millis(5));
            }
        };
        let source = desktop.clone();
        index.refresh_with(&ctx, Instant::now(), move || {
            vec![ShortcutSource {
                path: source.clone(),
                recursive: false,
            }]
        });
        wait_for(&mut index, "old app", true);
        save_shortcut(&added, &explorer, &desktop, "");
        wait_for(&mut index, "new app", true);
        fs::rename(&added, &renamed).unwrap();
        wait_for(&mut index, "renamed app", true);
        wait_for(&mut index, "new app", false);
        fs::remove_file(&renamed).unwrap();
        fs::remove_file(&initial).unwrap();
        wait_for(&mut index, "renamed app", false);
        wait_for(&mut index, "old app", false);
        drop(index);
        fs::remove_dir(desktop).unwrap();
    }

    #[test]
    fn search_keeps_distinct_shortcuts_and_prefers_builtin_system_entries() {
        let apps = [
            IndexedApp::new("Visual Studio Code".into(), "Users/Code.lnk".into()),
            IndexedApp::new("Visual  Studio Code".into(), "All Users/Code.lnk".into()),
            IndexedApp::new(
                "Visual Studio Code - Insiders".into(),
                "Insiders.lnk".into(),
            ),
            IndexedApp::entry(
                "设置".into(),
                SearchTarget::Shell(r"shell:AppsFolder\Windows.Settings!App".into()),
                false,
                &[],
            ),
            IndexedApp::entry(
                "设置".into(),
                SearchTarget::Shell("ms-settings:".into()),
                true,
                &["settings"],
            ),
            IndexedApp::entry(
                "显示设置".into(),
                SearchTarget::Shell("ms-settings:display".into()),
                true,
                &[],
            ),
        ];
        let matching = matching_apps(&apps, "vs");
        assert_eq!(matching.len(), 3);
        assert_eq!(matching[2].name, "Visual Studio Code - Insiders");

        let matching = matching_apps(&apps, "设置");
        assert_eq!(matching.len(), 2);
        assert_eq!(
            matching[0].target,
            SearchTarget::Shell("ms-settings:".into())
        );
        assert_eq!(matching[1].name, "显示设置");
    }

    #[test]
    fn english_name_matches_initials_and_joined_words() {
        let apps = [
            IndexedApp::new("Visual Studio Code".into(), "Code.lnk".into()),
            IndexedApp::new("VSCode Helper".into(), "Helper.lnk".into()),
        ];
        for query in ["vs", "VSC", "VS Code", "vscode", "visualstudiocode"] {
            assert!(
                matching_apps(&apps, query)
                    .iter()
                    .any(|app| app.name == "Visual Studio Code"),
                "{query}"
            );
        }
        assert_eq!(matching_apps(&apps, "vscode")[0].name, "VSCode Helper");
        assert!(matching_apps(&apps, "vcx").is_empty());
    }

    #[test]
    fn power_entries_search_by_name_and_use_local_non_forced_arguments() {
        let apps = system_entries();
        for (query, expected, args) in [
            ("关机", PowerAction::Shutdown, ["/s", "/t", "0"]),
            ("gj", PowerAction::Shutdown, ["/s", "/t", "0"]),
            ("cq", PowerAction::Restart, ["/r", "/t", "0"]),
            ("reboot", PowerAction::Restart, ["/r", "/t", "0"]),
            ("chongqi", PowerAction::Restart, ["/r", "/t", "0"]),
        ] {
            let app = matching_apps(&apps, query)[0];
            assert_eq!(app.target, SearchTarget::Power(expected));
            assert_eq!(expected.arguments(), args);
        }
    }

    #[test]
    fn windows_entries_resolve_system_targets_and_aliases() {
        let apps = system_entries();
        for (query, name, uri) in [
            ("she zhi", "设置", "ms-settings:"),
            ("sz", "设置", "ms-settings:"),
            ("hsz", "回收站", "shell:RecycleBinFolder"),
            ("recycle bin", "回收站", "shell:RecycleBinFolder"),
            ("this pc", "此电脑", "shell:MyComputerFolder"),
            ("windows 更新", "Windows 更新", "ms-settings:windowsupdate"),
        ] {
            let app = matching_apps(&apps, query)[0];
            assert_eq!(app.name, name);
            assert!(app.is_system);
            assert_eq!(app.target, SearchTarget::Shell(uri.into()));
        }
        let app = matching_apps(&apps, "file explorer")[0];
        assert_eq!(app.name, "文件资源管理器");
        assert!(
            matches!(&app.target, SearchTarget::Tool(path, None) if path.ends_with("explorer.exe"))
        );
        assert!(matching_apps(&apps, "清空回收站").is_empty());
    }

    #[test]
    fn packaged_apps_use_shell_application_ids() {
        let _com = ComGuard::enter();
        let mut apps = Vec::new();
        append_packaged_apps(&mut apps);
        eprintln!("Windows AppsFolder: {} packaged entries", apps.len());
        for app in apps {
            let SearchTarget::Shell(uri) = app.target else {
                panic!("expected a Shell target");
            };
            let app_id = uri.strip_prefix(r"shell:AppsFolder\").unwrap();
            assert!(app_id.contains('!'));
            assert!(!app.name.is_empty());
        }
    }

    #[test]
    fn pinyin_search_supports_full_spelling_initials_and_mixed_names() {
        let apps = [
            IndexedApp::new("计算器".into(), "calc.lnk".into()),
            IndexedApp::new("QQ 拼音".into(), "qqpinyin.lnk".into()),
            IndexedApp::new("JSQ Tool".into(), "jsq.lnk".into()),
        ];
        let names = |query| {
            matching_apps(&apps, query)
                .into_iter()
                .map(|app| app.name.as_str())
                .collect::<Vec<_>>()
        };
        for query in ["计算", "JISUANQI", "ji suan qi", "jisuan", "suanqi"] {
            assert_eq!(names(query), ["计算器"], "{query}");
        }
        assert_eq!(names("jsq"), ["计算器", "JSQ Tool"]);
        assert_eq!(names("qqpy"), ["QQ 拼音"]);
        assert_eq!(names("qq pin yin"), ["QQ 拼音"]);
        assert!(names(" ").is_empty());
        assert!(names("jsq!").is_empty());
    }

    #[test]
    fn exact_spelling_and_aliases_stay_above_popular_partial_matches() {
        let apps = [
            IndexedApp::entry(
                "微信".into(),
                SearchTarget::Shortcut("wechat.lnk".into()),
                false,
                &["wechat"],
            ),
            IndexedApp::new("微信 weixin wx wechat helper".into(), "helper.lnk".into()),
        ];
        for query in ["微信", "wei xin", "wx", "wechat"] {
            let ranked = ranked_indices(&apps, query, |target| {
                if target == &apps[1].target {
                    usize::MAX
                } else {
                    0
                }
            });
            assert_eq!(ranked, [(0, true), (1, false)], "{query}");
        }
    }

    fn save_shortcut(path: &Path, target: &Path, working_directory: &Path, args: &str) {
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain([0])
                .collect::<Vec<_>>()
        };
        let args = args.encode_utf16().chain([0]).collect::<Vec<_>>();
        unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.SetPath(PCWSTR(wide(target).as_ptr())).unwrap();
            link.SetWorkingDirectory(PCWSTR(wide(working_directory).as_ptr()))
                .unwrap();
            link.SetArguments(PCWSTR(args.as_ptr())).unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Save(PCWSTR(wide(path).as_ptr()), false)
                .unwrap();
        }
    }

    fn test_directory(label: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("aurix-app-index-{label}-{unique}"));
        fs::create_dir(&root).unwrap();
        root
    }

    #[test]
    fn scans_desktop_top_level_and_deduplicates_shortcuts_by_name_and_target() {
        let _com = ComGuard::enter();
        let root = test_directory("sources");
        let programs = root.join("Start Menu/Programs");
        let docs = programs.join("Docs");
        let desktop = root.join("Desktop");
        let nested = desktop.join("Projects");
        fs::create_dir_all(&docs).unwrap();
        fs::create_dir_all(&nested).unwrap();
        let explorer = windows_directory().join("explorer.exe");
        let cmd = windows_directory().join("System32/cmd.exe");
        let desktop_only = desktop.join("HexHub.lnk");
        let start_link = programs.join("Example.lnk");
        let same_app = desktop.join("example.lnk");
        let same_name = desktop.join("Example.url");
        let different_name = programs.join("Other name.lnk");
        let skipped_dir = docs.join("In docs.lnk");
        let skipped_name = desktop.join("Uninstall Example.lnk");
        let skipped_nested = nested.join("Nested app.lnk");
        let website = desktop.join("Search site.url");
        for (shortcut, target) in [
            (&desktop_only, &explorer),
            (&start_link, &explorer),
            (&same_app, &explorer),
            (&different_name, &explorer),
            (&skipped_dir, &cmd),
            (&skipped_name, &cmd),
            (&skipped_nested, &cmd),
        ] {
            save_shortcut(shortcut, target, &root, "");
        }
        fs::write(
            &same_name,
            "[InternetShortcut]\r\nURL=steam://rungameid/123\r\n",
        )
        .unwrap();
        fs::write(
            &website,
            "[InternetShortcut]\r\nURL=https://example.com/\r\n",
        )
        .unwrap();

        let apps = read_shortcuts(&shortcut_files(&[
            ShortcutSource {
                path: root.join("Start Menu"),
                recursive: true,
            },
            ShortcutSource {
                path: desktop.clone(),
                recursive: false,
            },
        ]));
        let hexhub = matching_apps(&apps, "hexhub");
        assert_eq!(
            hexhub[0].target,
            SearchTarget::Shortcut(desktop_only.clone())
        );
        assert_eq!(matching_apps(&apps, "Example").len(), 2);
        assert!(
            apps.iter()
                .any(|app| app.target == SearchTarget::Shortcut(start_link.clone()))
        );
        assert!(apps.iter().any(|app| app.target
            == SearchTarget::AppProtocol {
                shortcut: same_name.clone(),
                uri: "steam://rungameid/123".into(),
            }));
        assert_eq!(matching_apps(&apps, "other name").len(), 1);
        assert_eq!(apps.len(), 4);

        for file in [
            desktop_only,
            start_link,
            same_app,
            same_name,
            different_name,
            skipped_dir,
            skipped_name,
            skipped_nested,
            website,
        ] {
            fs::remove_file(file).unwrap();
        }
        for directory in [
            docs,
            nested,
            desktop,
            programs,
            root.join("Start Menu"),
            root,
        ] {
            fs::remove_dir(directory).unwrap();
        }
    }

    #[test]
    #[ignore = "launches a Windows process to verify Shell shortcut arguments and working directory"]
    fn scanned_shortcut_launches_with_its_saved_arguments() {
        let _com = ComGuard::enter();
        let root = test_directory("launch");
        let programs = root.join("Programs");
        fs::create_dir_all(&programs).unwrap();
        let text = root.join("notes.txt");
        fs::write(&text, "notes").unwrap();
        let document_link = programs.join("Notes.lnk");
        save_shortcut(&document_link, &text, &root, "");
        let app_link = programs.join("Test App.lnk");
        let cmd = PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("System32/cmd.exe");
        save_shortcut(&app_link, &cmd, &root, "/d /c echo launched>marker.txt");

        let apps = read_shortcuts(&shortcut_files(&[ShortcutSource {
            path: root.clone(),
            recursive: true,
        }]));
        let matches = matching_apps(&apps, "test app");
        assert_eq!(apps.len(), 2);
        assert_eq!(matches[0].target, SearchTarget::Shortcut(app_link.clone()));
        matches[0].target.launch().unwrap();
        let marker = root.join("marker.txt");
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut contents = fs::read_to_string(&marker).unwrap_or_default();
        while contents.trim() != "launched" && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(25));
            contents = fs::read_to_string(&marker).unwrap_or_default();
        }
        let cleanup_deadline = Instant::now() + Duration::from_secs(2);
        let wait_for_shell = |remove: &mut dyn FnMut() -> std::io::Result<()>| loop {
            match remove() {
                Err(error)
                    if error.raw_os_error() == Some(32) && Instant::now() < cleanup_deadline =>
                {
                    thread::sleep(Duration::from_millis(25));
                }
                result => break result,
            }
        };
        if marker.exists() {
            wait_for_shell(&mut || fs::remove_file(&marker)).unwrap();
        }
        fs::remove_file(document_link).unwrap();
        fs::remove_file(app_link).unwrap();
        fs::remove_file(text).unwrap();
        fs::remove_dir(programs).unwrap();
        wait_for_shell(&mut || fs::remove_dir(&root)).unwrap();
        assert_eq!(contents.trim(), "launched");
    }
}

#[test]
fn keyword_can_cross_ranks_but_not_full_name() {
    use crate::storage::search_usage::SearchUsage;
    let apps = ["V", "VLC", "Code V"].map(|n| IndexedApp::new(n.into(), format!("{n}.lnk").into()));
    let mut u = SearchUsage::default();
    let key = apps[2].target.usage_key();
    for _ in 0..3 {
        u.learn(key.clone(), "v", 42).unwrap();
    }
    let names = matching_apps(&apps, "v", |t| u.preference("v", &t.usage_key(), 42))
        .iter()
        .map(|a| a.name.clone())
        .collect::<Vec<_>>();
    assert_eq!(names, ["V", "Code V", "VLC"]);
}
