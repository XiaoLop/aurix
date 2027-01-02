mod app_icons;
mod commands;
mod feedback;
mod list_motion;
mod plugin_panel;
mod responsive;
mod search_templates;

use super::widgets::{
    Icon, icon, label, load_logo, menu_style, pill_button, pill_interact, pill_selection,
};
use super::{
    Action, CORAL, CYAN, CaptureMode, DIM, ISLAND_BG, ISLAND_FIELD, ISLAND_SURFACE, ImageAction,
    MINT, MUTED, RIM, RIM_SOFT, TEXT,
};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Id, Key, Modifiers, Painter, Pos2, Rect, Sense, Stroke,
    StrokeKind, UiBuilder, Vec2, pos2, vec2,
};
use std::{
    borrow::Cow,
    cmp::Reverse,
    path::Path,
    sync::{Arc, RwLock},
};

use crate::files::{Entry, Op};
use std::path::PathBuf;

use crate::{
    AnimationMode,
    platform::{
        IndexedApp, LaunchError, PowerAction, RunningWindow, SearchTarget,
        WindowContext, WindowTarget, ranked_indices,
    },
    plugins::{Attachment, Command, CommandId, Registry, Trigger},
    storage::search_usage::{SearchUsage, timestamp},
};

use app_icons::AppIcons;
use aurix_plugin_sdk::UiDirective;
use commands::Commands;
use commands::FrameInput;
use feedback::Feedback;
use responsive::ResponsiveCommands;
use search_templates::{SearchMatch, SearchTemplates};

const PILL_WIDTH: f32 = 228.0;
const PILL_HEIGHT: f32 = 44.0;
const FULL_WIDTH: f32 = 556.0;
const COMPACT_HEIGHT: f32 = 110.0;
const PANEL_BOTTOM_PADDING: f32 = 16.0;
const HELP_HEIGHT: f32 = 106.0;
const FOOTER_HEIGHT: f32 = 40.0;
const ROW_TOP_OFFSET: f32 = 106.0;
const ROW_HEIGHT: f32 = 52.0;
const ROW_STEP: f32 = 56.0;
const VISIBLE_RESULTS: usize = 4;
const SEARCH_INPUT_ID: &str = "palette-search";
const COMMAND_ICON: Icon = Icon::Terminal;

#[derive(Hash, PartialEq, Eq)]
enum ResultKey {
    File(PathBuf, Op),
    App(SearchTarget, String),
    Command(CommandId),
    Capture(CaptureMode),
    Image(ImageAction),
    Settings,
    SearchTemplate(String),
    SlashGuide(String),
    Window(WindowTarget),
    EmptyWindows,
}

struct SlashGuide {
    key: String,
    title: String,
    description: String,
    prefix: String,
    icon: Icon,
    kind: &'static str,
}

enum Candidate<'a> {
    File(Entry, Op),
    App(&'a IndexedApp),
    Command(Command<'a>),
    Responsive(Command<'a>, Result<String, String>),
    Capture(CaptureMode),
    Image(ImageAction),
    Settings,
    SearchTemplate(SearchMatch),
    SlashGuide(SlashGuide),
    Window(&'a RunningWindow),
    EmptyWindows,
}

impl Candidate<'_> {
    fn payload(&self, registry: &Registry) -> Option<crate::drag::Payload> {
        use crate::drag::Payload;
        match self {
            Self::App(app)
                if !matches!(app.target, SearchTarget::Power(_) | SearchTarget::Shell(_)) =>
            {
                Some(Payload::App(app.target.clone(), app.name.clone()))
            }
            Self::File(f, Op::Result) => Some(Payload::File(f.path.clone(), f.folder)),
            Self::Command(c) | Self::Responsive(c, _) => registry
                .tool_key(&c.id)
                .map(|key| Payload::Plugin(key, c.title.into())),
            Self::SlashGuide(g) => registry
                .slash_commands()
                .into_iter()
                .find(|c| format!("cmd:{}", c.id.usage_key()) == g.key)
                .and_then(|c| {
                    registry
                        .tool_key(&c.id)
                        .map(|key| Payload::Plugin(key, c.title.into()))
                }),
            _ => None,
        }
    }
    fn key(&self) -> ResultKey {
        match self {
            Self::File(f, op) => ResultKey::File(f.path.clone(), *op),
            Self::App(app) => ResultKey::App(app.target.clone(), app.name.clone()),
            Self::Command(command) | Self::Responsive(command, _) => {
                ResultKey::Command(command.id.clone())
            }
            Self::Capture(mode) => ResultKey::Capture(*mode),
            Self::Image(action) => ResultKey::Image(*action),
            Self::Settings => ResultKey::Settings,
            Self::SearchTemplate(result) => ResultKey::SearchTemplate(result.prefix.clone()),
            Self::SlashGuide(guide) => ResultKey::SlashGuide(guide.key.clone()),
            Self::Window(window) => ResultKey::Window(window.target),
            Self::EmptyWindows => ResultKey::EmptyWindows,
        }
    }

    fn has_key(&self, key: &ResultKey) -> bool {
        match (self, key) {
            (Self::File(f, op), ResultKey::File(p, o)) => op == o && &f.path == p,
            (Self::App(app), ResultKey::App(target, name)) => {
                &app.target == target && &app.name == name
            }
            (Self::Command(command) | Self::Responsive(command, _), ResultKey::Command(id)) => {
                &command.id == id
            }
            (Self::Capture(mode), ResultKey::Capture(key)) => mode == key,
            (Self::Image(action), ResultKey::Image(key)) => action == key,
            (Self::Settings, ResultKey::Settings) => true,
            (Self::SearchTemplate(result), ResultKey::SearchTemplate(prefix)) => {
                &result.prefix == prefix
            }
            (Self::SlashGuide(guide), ResultKey::SlashGuide(key)) => &guide.key == key,
            (Self::Window(window), ResultKey::Window(target)) => window.target == *target,
            (Self::EmptyWindows, ResultKey::EmptyWindows) => true,
            _ => false,
        }
    }

    fn prefill_prefix(&self) -> Option<&str> {
        match self {
            Self::SlashGuide(guide) => Some(&guide.prefix),
            Self::Command(command) => command.prefill_prefix,
            _ => None,
        }
    }

    fn action(&self, query: &str) -> Option<Action> {
        match self {
            Self::File(f, op) => Some(Action::File(f.path.clone(), *op)),
            Self::App(app) => Some(Action::OpenIndexedApp(app.target.clone(), app.name.clone())),
            Self::Command(command) => {
                Some(Action::RunCommand(command.id.clone(), query.to_owned()))
            }
            Self::Responsive(command, Ok(text)) => Some(Action::CopyCommandResult(
                Some(command.id.clone()),
                text.clone(),
            )),
            Self::Responsive(_, Err(_)) => None,
            Self::Capture(mode) => Some(Action::Capture(*mode)),
            Self::Image(action) => Some(Action::Image(*action)),
            Self::Settings => Some(Action::OpenSettings),
            Self::SearchTemplate(result) => Some(Action::OpenSearchUrl(result.url.clone())),
            Self::SlashGuide(_) => None,
            Self::Window(window) => Some(Action::SwitchWindow(window.target)),
            Self::EmptyWindows => None,
        }
    }

    fn row(&self) -> (&str, &str, Icon, &str, Color32) {
        match self {
            Self::File(f, op) => (
                if *op == Op::Result {
                    &f.name
                } else {
                    op.title()
                },
                &f.detail,
                if f.folder {
                    Icon::Folder
                } else {
                    Icon::Document
                },
                if *op != Op::Result {
                    "操作"
                } else if f.folder {
                    "文件夹"
                } else {
                    "文件"
                },
                MINT,
            ),
            Self::App(app) => (
                &app.name,
                &app.description,
                match &app.target {
                    SearchTarget::Power(PowerAction::Shutdown) => Icon::Power,
                    SearchTarget::Power(PowerAction::Restart) => Icon::Restart,
                    SearchTarget::Shell(uri) if uri.starts_with("ms-settings") => Icon::Settings,
                    _ => Icon::Computer,
                },
                if app.is_system { "系统" } else { "应用" },
                MINT,
            ),
            Self::Command(command) => (
                command.title,
                command.description,
                Icon::plugin(command.icon),
                "命令",
                CYAN,
            ),
            Self::Responsive(command, Ok(result)) => {
                (result, result, Icon::plugin(command.icon), command.title, CYAN)
            }
            Self::Responsive(command, Err(error)) => {
                (command.title, error, Icon::Alert, "预览失败", CORAL)
            }
            Self::Capture(mode) => (
                mode.title(),
                mode.description(),
                COMMAND_ICON,
                "命令",
                CYAN,
            ),
            Self::Image(action) => (
                action.title(),
                action.description(),
                COMMAND_ICON,
                "命令",
                CYAN,
            ),
            Self::Settings => (
                "设置 AURIX",
                "打开设置与工具中心",
                Icon::Settings,
                "命令",
                CYAN,
            ),
            Self::SearchTemplate(result) => {
                (&result.title, &result.url, Icon::Search, "网页", CYAN)
            }
            Self::SlashGuide(guide) => (
                &guide.title,
                &guide.description,
                guide.icon,
                guide.kind,
                CYAN,
            ),
            Self::Window(window) => (
                &window.context.title,
                window.context.app_id().unwrap_or(&window.context.title),
                Icon::Computer,
                "窗口",
                MINT,
            ),
            Self::EmptyWindows => (
                "没有匹配的窗口",
                "输入窗口标题或应用名称以搜索",
                Icon::Search,
                "",
                MUTED,
            ),
        }
    }
}

struct PendingWeb {
    id: CommandId,
    keyword: Option<String>,
    input: Option<String>,
    attachments: u64,
    ready: std::sync::mpsc::Receiver<()>,
}

/// The strong reference makes slice identity unambiguous even if an index refresh
/// replaces every app with a same-length list while the launcher is hidden.
struct RankedApps {
    source: Arc<[IndexedApp]>,
    query: String,
    indices: Vec<usize>,
    ranked_at: u64,
}

#[derive(Default)]
struct ListKeys {
    up: usize,
    down: usize,
    enter: bool,
}

impl ListKeys {
    fn consume(input: &mut egui::InputState, has_rows: bool) -> Self {
        // A hotkey, the first characters, navigation and Enter may share one frame.
        // Leave Tab available to normal focus traversal when the search is empty.
        let editing = input.events.iter().any(|event| {
            matches!(event,
                egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Cut
                    | egui::Event::Key { key: Key::Backspace | Key::Delete, pressed: true, .. }
            )
        });
        if !has_rows && !editing {
            return Self::default();
        }
        Self {
            up: input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp)
                + input.count_and_consume_key(Modifiers::SHIFT, Key::Tab),
            down: input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown)
                + input.count_and_consume_key(Modifiers::NONE, Key::Tab),
            enter: input.consume_key(Modifiers::NONE, Key::Enter),
        }
    }

    fn moved(&self) -> bool {
        self.up != 0 || self.down != 0
    }
}

#[derive(Default)]
pub struct Palette {
    pending_web: Vec<PendingWeb>,
    pub files: crate::files::Index,
    pub drag: Option<crate::drag::Payload>,
    pub drop_hover: bool,
    draft: Option<String>,
    pending_file: Option<PathBuf>,
    query: String,
    select_query: bool,
    selected: usize,
    selected_key: Option<ResultKey>,
    first_visible: usize,
    wheel_remainder: f32,
    list_motion: list_motion::ListMotion,
    composing: bool,
    viewport_height: f32,
    commands: Commands,
    responsive: ResponsiveCommands,
    editing_preview: bool,
    app_icons: AppIcons,
    ranked_apps: Option<RankedApps>,
    usage: SearchUsage,
    search_templates: SearchTemplates,
    running_windows: Arc<[RunningWindow]>,
    logo: Option<egui::TextureHandle>,
    help_open: bool,
}

impl Palette {
    pub(crate) fn drag_icon(&mut self, target: &SearchTarget) -> Option<egui::TextureId> {
        // The result and its drag viewport share the same asynchronous icon cache.
        self.app_icons.get(target)
    }

    pub fn sync_plugins(&mut self, registry: &Registry, ctx: &Context) {
        self.commands.sync_plugins(registry, ctx);
    }

    pub fn show_plugin_reload(&mut self, report: &crate::plugins::ReloadReport) {
        let message = if !report.applied {
            "无法重新加载插件。请查看 plugins.log。".into()
        } else if report.diagnostics.is_empty() {
            format!("插件扫描完成，变更 {} 个。", report.changed.len())
        } else {
            format!(
                "插件扫描完成，变更 {} 个，{} 条诊断见 plugins.log。",
                report.changed.len(),
                report.diagnostics.len()
            )
        };
        self.commands.feedback = Some(if report.applied {
            Feedback::Info(message)
        } else {
            Feedback::Error(message)
        });
    }

    pub fn cancel_context(&mut self) -> bool {
        if self.pending_file.take().is_some() {
            return true;
        }
        if let Some(q) = self.draft.take() {
            self.commands.pop_attachment();
            self.query = q;
            self.selected_key = None;
            return true;
        }
        false
    }
    pub fn tool(&mut self, registry: &Registry, key: &str, ctx: &Context) -> bool {
        let opened = self.commands.open_tool(registry, key, ctx);
        if opened && let Some((plugin, command)) = key.split_once('/') {
            self.record_command_use(&registry.command_id(plugin, command), None);
        }
        opened
    }
    pub fn notice(&mut self, message: String) {
        self.commands.set_notice(message);
    }
    pub fn receive_file(&mut self, ctx: &Context, path: PathBuf) {
        if !self.commands.attachments().is_empty() {
            self.pending_file = Some(path);
            return;
        }
        self.draft
            .get_or_insert_with(|| std::mem::take(&mut self.query));
        self.query.clear();
        self.set_attachment(ctx, Attachment::File(path));
        ctx.request_repaint();
    }
    pub fn load_search_templates(&mut self, directory: &Path) {
        match SearchTemplates::load(directory) {
            Ok(templates) => self.search_templates = templates,
            Err(error) => self.commands.set_notice(error),
        }
    }

    pub fn load_usage(&mut self, path: &Path) {
        self.ranked_apps = None;
        match SearchUsage::open(path) {
            Ok(usage) => self.usage = usage,
            Err(error) => eprintln!("[搜索] {error}"),
        }
    }

    pub fn search_settings(&mut self, ui: &mut egui::Ui, apps: &[crate::platform::IndexedApp]) {
        ui.collapsing("应用搜索学习", |ui| {
            ui.label("重置将清除应用选择次数与关键词偏好，保留插件记录。");
            if ui.button("清空应用搜索学习").clicked() {
                self.ranked_apps = None;
                if let Err(e) = self.usage.reset_apps(None) {
                    self.commands.set_notice(e.to_string());
                }
            }
            for a in apps {
                let k = a.target.usage_key();
                if self.usage.learned(&k) {
                    ui.horizontal(|ui| {
                        if ui.button("重置").clicked() {
                            self.ranked_apps = None;
                            if let Err(e) = self.usage.reset_apps(Some(&k)) {
                                self.commands.set_notice(e.to_string());
                            }
                        }
                        ui.label(&a.name);
                    });
                }
            }
        });
    }

    pub fn record_app_launch(&mut self, target: &SearchTarget) {
        self.ranked_apps = None;
        if !matches!(target, SearchTarget::Power(_))
            && let Err(e) = self
                .usage
                .learn(target.usage_key(), &self.query, timestamp())
        {
            self.commands.set_notice(e.to_string());
        }
    }

    fn record_command_use(&mut self, id: &CommandId, keyword: Option<&str>) {
        if let Err(e) = self
            .usage
            .record_command(id.usage_key(), keyword, timestamp())
        {
            self.commands.set_notice(e.to_string());
        }
    }

    pub fn set_window_context(&mut self, window: Option<WindowContext>) {
        self.commands.set_window_context(window);
    }

    pub fn window_search_open(&self) -> bool {
        !self.commands.has_panel() && self.active_window_query().is_some()
    }

    fn active_window_query(&self) -> Option<&str> {
        if self.commands.has_text_attachment() {
            return None;
        }
        window_query(&self.query)
    }

    pub fn set_running_windows(&mut self, windows: Vec<RunningWindow>) {
        self.running_windows = windows.into();
    }

    pub fn running_windows(&self) -> &[RunningWindow] {
        &self.running_windows
    }

    pub fn finish_command(&mut self, registry: &Registry, ctx: &Context) {
        self.draft = None;
        self.commands.finish(registry, ctx);
        self.query.clear();
        self.ranked_apps = None;
        self.select_query = false;
        self.selected = 0;
        self.selected_key = None;
        self.first_visible = 0;
        self.wheel_remainder = 0.0;
        self.responsive = ResponsiveCommands::default();
        self.editing_preview = false;
        self.composing = false;
        ctx.request_repaint();
    }

    pub fn copied(
        &mut self,
        registry: &Registry,
        id: Option<CommandId>,
        result: Result<(), arboard::Error>,
    ) -> bool {
        if let Err(error) = result {
            self.commands.set_notice(format!("复制失败，请重试：{error}"));
            return false;
        }
        if let Some(id) = id {
            self.record_command_use(&id, registry.keyword(&id, &self.query));
        }
        true
    }

    pub fn show_window_switch_error(&mut self) {
        self.commands.set_notice("无法激活所选窗口，窗口可能已关闭。".into());
    }

    pub fn viewport_height(&self) -> f32 {
        self.viewport_height
    }

    pub fn panel_ids(&self) -> impl Iterator<Item = egui::ViewportId> + '_ {
        self.commands.panel_ids()
    }

    pub fn show_plugin_windows(
        &mut self,
        ctx: &Context,
        registry: &Arc<RwLock<Registry>>,
        wake_launcher: &(impl Fn() + Send + Sync + Clone + 'static),
    ) -> (bool, bool) {
        let (reattached, close_palette) =
            self.commands.show_windows(ctx, registry, self.query.is_empty(), wake_launcher);
        if reattached && self.commands.restore_editor(&mut self.query) {
            ctx.memory_mut(|memory| memory.request_focus(Id::new(SEARCH_INPUT_ID)));
        }
        (reattached, close_palette)
    }

    pub fn is_focused(&self, ctx: &Context) -> bool {
        ctx.memory(|memory| memory.has_focus(Id::new(SEARCH_INPUT_ID)))
    }

    pub(crate) fn select_query_on_open(&mut self) {
        self.select_query = !self.query.is_empty();
    }

    pub(crate) fn prefill_clipboard(
        &mut self,
        ctx: &Context,
        read: impl FnOnce() -> Option<Attachment>,
    ) {
        if !self.query.is_empty()
            || self.commands.has_panel()
            || !self.commands.attachments().is_empty()
        {
            return;
        }
        if let Some(attachment) = read() {
            self.set_attachment(ctx, attachment);
        }
    }

    pub fn accept_input(
        &mut self,
        ctx: &Context,
        clipboard: Vec<Result<Attachment, String>>,
    ) -> bool {
        let mut changed = false;
        if self.query.is_empty()
            && self.commands.attachments().is_empty()
            && !self.commands.has_panel()
        {
            let text = ctx.input_mut(|input| {
                let index = input.events.iter().position(|event| {
                    matches!(event, egui::Event::Paste(s) if s.contains(['\r', '\n'])
                        || crate::files::english(s) || crate::files::web_url(s).is_some())
                })?;
                match input.events.remove(index) {
                    egui::Event::Paste(s) => Some(s),
                    _ => None,
                }
            });
            if let Some(text) = text {
                self.set_attachment(ctx, Attachment::Text(text));
                changed = true;
            }
        }
        if let Some(attachment) = clipboard.into_iter().next() {
            changed |= self.commands.attach(ctx, attachment);
        }
        let dropped = ctx.input_mut(|input| std::mem::take(&mut input.raw.dropped_files));
        if let Some(path) = dropped.into_iter().filter_map(|file| file.path).next() {
            let attachment = std::path::absolute(path)
                .map(Attachment::File)
                .map_err(|error| format!("无法读取拖入的文件路径：{error}"));
            changed |= self.commands.attach(ctx, attachment);
        }
        if changed {
            self.commands.dismiss_editor();
        }
        changed
    }

    // Singleline replaces pasted line breaks with spaces. Text events keep
    // them intact while egui still handles the selection, cursor and undo.
    fn preserve_pasted_lines(ctx: &Context) {
        ctx.input_mut(|input| {
            for event in &mut input.events {
                if let egui::Event::Paste(text) = event
                    && text.contains(['\r', '\n'])
                {
                    *event = egui::Event::Text(std::mem::take(text));
                }
            }
        });
    }

    pub(crate) fn set_attachment(&mut self, ctx: &Context, attachment: Attachment) {
        self.commands.attach(ctx, Ok(attachment));
        self.commands.dismiss_editor();
        self.selected_key = None;
    }

    pub(crate) fn attached_image(&self) -> Option<std::sync::Arc<image::RgbaImage>> {
        self.commands
            .attachments()
            .into_iter()
            .find_map(|attachment| match attachment {
                Attachment::Image(image) => Some(image.clone()),
                _ => None,
            })
    }

    pub(crate) fn remove_attachment(&mut self) {
        self.commands.pop_attachment();
    }

    pub fn poll_web_launch(&mut self, registry: &Registry, ctx: &Context) -> bool {
        use std::sync::mpsc::TryRecvError;
        let mut finish = false;
        for mut pending in std::mem::take(&mut self.pending_web) {
            if pending.input.as_ref() != Some(&self.query)
                || pending.attachments != self.commands.attachment_revision()
            {
                pending.input = None;
            }
            match pending.ready.try_recv() {
                Ok(()) => {
                    self.record_command_use(&pending.id, pending.keyword.as_deref());
                    finish |= pending.input.is_some();
                }
                Err(TryRecvError::Empty) => self.pending_web.push(pending),
                Err(TryRecvError::Disconnected) => {}
            }
        }
        if finish {
            self.finish_command(registry, ctx);
        }
        finish
    }

    pub fn run_command(
        &mut self,
        registry: &Registry,
        id: CommandId,
        query: String,
        ctx: &Context,
    ) -> bool {
        let keyword = registry.keyword(&id, &query);
        let consumes_text_attachment = self.commands.has_text_attachment()
            && registry.tool_key(&id).is_some();
        let Some(mode) = self.commands.start(registry, id.clone(), query, ctx) else {
            if let Some(ready) = self.commands.pending_web.take() {
                self.pending_web.push(PendingWeb {
                    id,
                    keyword: keyword.map(str::to_owned),
                    input: Some(self.query.clone()),
                    attachments: self.commands.attachment_revision(),
                    ready,
                });
            }
            return false;
        };
        if consumes_text_attachment {
            self.remove_attachment();
        }
        if self.commands.restore_editor(&mut self.query) {
            ctx.memory_mut(|memory| memory.request_focus(Id::new(SEARCH_INPUT_ID)));
        }
        self.record_command_use(&id, keyword);
        if mode == aurix_plugin_sdk::PanelMode::Detached {
            self.finish_command(registry, ctx);
            return true;
        }
        false
    }

    pub fn show_app_launch_error(&mut self, name: &str, error: &LaunchError) {
        self.commands
            .set_notice(format!("无法启动 {name}：{}", error.source));
    }

    pub fn show_search_launch_error(&mut self, error: &LaunchError) {
        self.commands
            .set_notice(format!("无法打开网页：{}", error.source));
    }

    fn ime_blocks_navigation(&mut self, ctx: &Context, enabled: bool) -> bool {
        if !enabled {
            self.composing = false;
            return false;
        }
        ctx.input(|input| {
            if !input.focused {
                self.composing = false;
            }
            let mut blocked = self.composing;
            for event in &input.events {
                if let egui::Event::Ime(event) = event {
                    blocked = true;
                    match event {
                        egui::ImeEvent::Enabled => self.composing = true,
                        egui::ImeEvent::Preedit(text) => self.composing = !text.is_empty(),
                        egui::ImeEvent::Commit(_) | egui::ImeEvent::Disabled => {
                            self.composing = false
                        }
                    }
                }
            }
            blocked
        })
    }

    fn target_height(result_count: usize) -> f32 {
        if result_count == 0 {
            return COMPACT_HEIGHT;
        }
        let visible_rows = result_count.min(VISIBLE_RESULTS) as f32;
        ROW_TOP_OFFSET + visible_rows * ROW_STEP - (ROW_STEP - ROW_HEIGHT) + 14.0 + FOOTER_HEIGHT
    }

    fn scroll_results(
        ui: &mut egui::Ui, rows: Rect, count: usize, enabled: bool,
        selected: &mut usize, first_visible: &mut usize, wheel_remainder: &mut f32,
    ) {
        let last_start = count.saturating_sub(VISIBLE_RESULTS);
        if last_start == 0 {
            *first_visible = 0;
            *wheel_remainder = 0.0;
            return;
        }

        let wheel = ui.input(|input| {
            if !enabled
                || !input
                    .pointer
                    .hover_pos()
                    .is_some_and(|pos| rows.intersect(ui.clip_rect()).contains(pos))
            {
                return None;
            }
            Some(
                input
                    .events
                    .iter()
                    .filter_map(|event| match event {
                        egui::Event::MouseWheel {
                            unit,
                            delta,
                            modifiers,
                        } if *modifiers == Modifiers::NONE => Some(
                            -delta.y
                                * match unit {
                                    egui::MouseWheelUnit::Point => 1.0 / ROW_STEP,
                                    egui::MouseWheelUnit::Line => 1.0,
                                    egui::MouseWheelUnit::Page => VISIBLE_RESULTS as f32,
                                },
                        ),
                        _ => None,
                    })
                    .sum::<f32>(),
            )
        });
        if let Some(delta) = wheel {
            *wheel_remainder += delta;
            let steps = wheel_remainder.trunc() as isize;
            *wheel_remainder = wheel_remainder.fract();
            *selected = selected.saturating_add_signed(steps).min(count - 1);
        } else {
            *wheel_remainder = 0.0;
        }

        let rail = Rect::from_min_max(pos2(rows.right() - 6.0, rows.top()), rows.right_bottom());
        let thumb_height = (rail.height() * VISIBLE_RESULTS as f32 / count as f32).max(16.0);
        let travel = rail.height() - thumb_height;
        if enabled {
            let response = ui.interact(
                rail.expand2(vec2(4.0, 0.0)),
                ui.id().with("result-scrollbar"),
                Sense::click_and_drag(),
            );
            if (response.clicked() || response.dragged())
                && let Some(pointer) = response.interact_pointer_pos()
            {
                let fraction =
                    ((pointer.y - rail.top() - thumb_height * 0.5) / travel).clamp(0.0, 1.0);
                *first_visible = (fraction * last_start as f32).round() as usize;
                *selected = (*selected)
                    .clamp(*first_visible, *first_visible + VISIBLE_RESULTS - 1);
            }
        }
        *first_visible = (*first_visible).clamp(
            selected.saturating_sub(VISIBLE_RESULTS - 1),
            (*selected).min(last_start),
        );
        let thumb_top = rail.top() + travel * *first_visible as f32 / last_start as f32;
        ui.painter().rect_filled(rail, 3, RIM_SOFT);
        ui.painter().rect_filled(
            Rect::from_min_size(
                pos2(rail.left(), thumb_top),
                vec2(rail.width(), thumb_height),
            ),
            3,
            DIM,
        );
    }

    fn candidates<'a>(
        &self,
        registry: &'a Registry,
        apps: &'a [IndexedApp],
        windows: &'a [RunningWindow],
    ) -> Vec<Candidate<'a>> {
        if self.commands.has_panel() {
            return Vec::new();
        }
        if let Some(query) = self.active_window_query() {
            let query = query.to_lowercase();
            let matches: Vec<_> = windows
                .iter()
                .filter(|window| window.matches(&query))
                .map(Candidate::Window)
                .collect();
            if matches.is_empty() {
                return vec![Candidate::EmptyWindows];
            }
            return matches;
        }
        self.results(registry, apps)
    }

    fn keyboard_choice<'a>(
        &mut self,
        keys: &ListKeys,
        candidates: &'a [Candidate<'a>],
        edited: bool,
    ) -> Option<&'a Candidate<'a>> {
        let count = candidates.len();
        if count == 0 {
            return None;
        }
        let selected = if edited {
            self.selected_key.as_ref()
                .and_then(|key| candidates.iter().position(|item| item.has_key(key)))
                .unwrap_or(0)
        } else {
            self.selected
        };
        let index = (selected + count + keys.down % count - keys.up % count) % count;
        if keys.moved() {
            self.selected_key = Some(candidates[index].key());
            self.editing_preview = false;
        }
        if !edited {
            // The previous results are still painted this pass; don't index them with
            // a selection belonging to the edited query.
            self.selected = index;
        }
        if !keys.enter || self.editing_preview || (edited && self.responsive.pending()) {
            return None;
        }
        Some(&candidates[index])
    }

    fn fill_prefix(&mut self, ctx: &Context, prefix: &str) {
        self.query = format!("{prefix} ");
        self.commands.invalidate_result();
        self.selected = 0;
        self.selected_key = None;
        self.first_visible = 0;
        self.wheel_remainder = 0.0;
        let input_id = Id::new(SEARCH_INPUT_ID);
        ctx.memory_mut(|memory| memory.request_focus(input_id));
        if let Some(mut state) = egui::TextEdit::load_state(ctx, input_id) {
            let end = egui::text::CCursor::new(self.query.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ctx, input_id);
        }
        ctx.request_repaint();
    }

    fn preview_enabled(&self, enabled: bool) -> bool {
        enabled && !self.composing && !self.commands.has_panel()
            && self.active_window_query().is_none()
            && !(self.commands.attachments().is_empty() && slash_guide_query(&self.query).is_some())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ctx: &Context,
        registry: &Registry,
        apps: &[IndexedApp],
        opacity: f32,
        morph: f32,
        time: f32,
        enabled: bool,
        focus: bool,
        animation_mode: AnimationMode,
    ) -> Option<Action> {
        if !enabled {
            self.help_open = false;
        }
        // A held Enter must not confirm a panel opened by the first keypress.
        if enabled {
            ctx.input_mut(|input| {
                input.events.retain(|event| {
                    !matches!(
                        event,
                        egui::Event::Key {
                            key: Key::Enter,
                            repeat: true,
                            ..
                        }
                    )
                });
            });
        }
        self.commands.update_previews(ctx, enabled);
        self.app_icons.poll(ctx);
        let ime_blocks_navigation = self.ime_blocks_navigation(ctx, enabled);
        let query_editor = self.commands.query_editor();
        let showing_panel = self.commands.has_panel();
        let window_search = self.active_window_query().is_some();
        let preview = self.preview_enabled(enabled);
        self.responsive.update(
            preview.then_some(self.query.as_str()),
            &self.commands,
            registry,
            ctx,
        );
        self.editing_preview &= self.responsive.pending();
        if self.pending_file.is_some() {
            egui::Window::new("替换现有附件？")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("替换").clicked() {
                            while self.commands.pop_attachment() {}
                            let file = self.pending_file.take().unwrap();
                            self.receive_file(ctx, file);
                        }
                        if ui.button("取消").clicked() {
                            self.pending_file = None;
                        }
                    });
                });
        }
        if self.draft.is_some() && self.commands.attachments().is_empty() {
            self.query = self.draft.take().unwrap();
        }
        let enabled = enabled && self.pending_file.is_none();
        let windows = Arc::clone(&self.running_windows);
        let mut prefill_prefix = None;
        let mut action = None;
        let action = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                let bounds = ui.max_rect();

                let results = self.candidates(registry, apps, &windows);
                let show_list = !results.is_empty();
                let selected = self
                    .selected_key
                    .as_ref()
                    .and_then(|key| results.iter().position(|result| result.has_key(key)));
                self.selected = selected.unwrap_or(0);
                if selected.is_none() {
                    self.selected_key = None;
                }
                let width = (PILL_WIDTH + (FULL_WIDTH - PILL_WIDTH) * morph).max(PILL_WIDTH);
                let banner = self.commands.feedback.as_ref()
                    .map(|message| message.layout(ui.painter(), width - 32.0));
                let feedback_height = banner.as_ref().map_or(0.0, |banner| banner.height() + 8.0);
                let task_height = self.commands.task_height();
                let task_padding = if task_height > 0.0 {
                    PANEL_BOTTOM_PADDING
                } else {
                    0.0
                };
                let help_height = if self.help_open { HELP_HEIGHT } else { 0.0 };
                let animate_list = enabled && !showing_panel && animation_mode != AnimationMode::Reduced;
                let reserved_rows = self.list_motion.rows(
                    ctx, results.len(), animate_list && !self.query.is_empty() && banner.is_none(),
                );
                let base_height = Self::target_height(reserved_rows) + help_height + feedback_height;

                let anim_time = if animation_mode == AnimationMode::Reduced {
                    0.
                } else {
                    aurix_plugin_sdk::theme::PANEL_MS as f32 / 1000.
                };
                let target_h = base_height + task_height + task_padding;
                let animated_h = ctx.animate_value_with_time(Id::new("palette-height"), target_h, anim_time);
                let panel_h = if anim_time == 0. { target_h } else { animated_h };
                // Keep transparent space outside the island from covering windows behind it.
                self.viewport_height = (target_h.max(panel_h) + 20.0).ceil();
                let list_alpha =
                    ctx.animate_bool_with_time(Id::new("palette-list-alpha"), show_list, anim_time);

                let height = (PILL_HEIGHT + (panel_h - PILL_HEIGHT) * morph).max(PILL_HEIGHT);
                let island = Rect::from_center_size(
                    pos2(bounds.center().x, bounds.top() + 10.0 + height * 0.5),
                    vec2(width, height),
                );
                let radius = (22.0 - morph.clamp(0.0, 1.0)).round() as u8;

                let painter = ui.painter();
                painter.rect(
                    island.shrink(0.5),
                    radius,
                    ISLAND_BG,
                    Stroke::new(1.0_f32, RIM),
                    StrokeKind::Inside,
                );

                if self.drop_hover{painter.rect_stroke(island.shrink(3.),radius,Stroke::new(2_f32,MINT),StrokeKind::Inside);}
                // Subtle top specular highlight inside the Dynamic Island capsule.
                let sheen_w = (island.width() * 0.45).max(80.0);
                painter.line_segment(
                    [
                        pos2(island.center().x - sheen_w * 0.5, island.top() + 1.5),
                        pos2(island.center().x + sheen_w * 0.5, island.top() + 1.5),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 36)),
                );

                let input_id = Id::new(SEARCH_INPUT_ID);
                if enabled && !ime_blocks_navigation
                    && let Some(Candidate::File(f, Op::Result)) = results.get(self.selected)
                {
                    let selection = egui::TextEdit::load_state(ctx, input_id)
                        .and_then(|s| s.cursor.char_range())
                        .is_some_and(|r| !r.is_empty());
                    if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Enter)) {
                        action = Some(Action::File(f.path.clone(), Op::Locate));
                    }
                    if !selection && ctx.input_mut(|i| {
                        let n = i.events.len();
                        i.events.retain(|e| !matches!(e, egui::Event::Copy));
                        n != i.events.len()
                    }) {
                        action = Some(Action::File(f.path.clone(), Op::Path));
                    }
                }
                let copy_enter = enabled
                    && self.commands.can_submit()
                    && !ime_blocks_navigation
                    && ctx.memory(|memory| memory.has_focus(input_id))
                    && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));

                // Header bar (always visible inside the morphing pill).
                let header_painter = painter.with_clip_rect(island.shrink(1.0));
                let logo = self.logo.get_or_insert_with(|| load_logo(ctx));
                let bob = 1.5 * (time * 2.4).sin();
                header_painter.image(
                    logo.id(),
                    Rect::from_center_size(
                        pos2(island.left() + 28.0, island.top() + 24.0 + bob),
                        Vec2::splat(28.0),
                    ),
                    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                label(
                    &header_painter,
                    pos2(island.left() + 52.0, island.top() + 24.0),
                    Align2::LEFT_CENTER,
                    "AURIX",
                    14.5,
                    TEXT,
                );

                let pulse = 0.5 + 0.5 * (time * 3.0).sin();
                let status_pill = Rect::from_min_size(
                    pos2(island.left() + 118.0, island.top() + 14.0),
                    vec2(58.0, 20.0),
                );
                header_painter.rect(
                    status_pill,
                    10,
                    ISLAND_SURFACE,
                    Stroke::new(1.0_f32, RIM_SOFT),
                    StrokeKind::Inside,
                );
                header_painter.circle_filled(
                    pos2(status_pill.left() + 11.0, status_pill.center().y),
                    3.0,
                    MINT.gamma_multiply(0.65 + 0.35 * pulse),
                );
                label(
                    &header_painter,
                    pos2(status_pill.left() + 19.0, status_pill.center().y),
                    Align2::LEFT_CENTER,
                    "运行中",
                    11.0,
                    MINT,
                );

                let body_alpha = ((morph - 0.22) / 0.55).clamp(0.0, 1.0);
                let mut hide_clicked = false;
                if enabled || body_alpha > 0.02 {
                    let body_rect = island.shrink(1.0);
                    hide_clicked = ui
                        .scope_builder(UiBuilder::new().max_rect(body_rect), |body_ui| {
                            body_ui.set_clip_rect(body_rect);
                            // Keep opacity non-zero while open so egui treats TextEdit as visible and focusable on Frame 1.
                            body_ui.multiply_opacity(if body_alpha > 0.02 {
                                body_alpha
                            } else {
                                0.01
                            });

                            let visible_body = body_alpha > 0.02;
                            let mut hide_now = false;
                            let search = Rect::from_min_size(
                                pos2(island.left() + 16.0, island.top() + 50.0),
                                vec2((island.width() - 32.0).max(80.0), 44.0),
                            );
                            let chips = self.commands.chips();
                            let has_attachments = !chips.is_empty();
                            let inline_chip = chips.first();
                            let has_query = !self.query.is_empty();
                            let input_right_inset = if has_query { 38.0 } else { 12.0 };

                            let mut inputs_changed = false;
                            if enabled && !ime_blocks_navigation && has_attachments && self.query.is_empty() {
                                let backspace = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace));
                                if backspace {
                                    inputs_changed |= self.commands.pop_attachment();
                                    ctx.request_repaint();
                                }
                            }

                            let mut chips_w = 0.0_f32;
                            let mut chip_rm = None;
                            let mut help_clicked = false;
                            let search_focused = focus || self.select_query || ctx.memory(|memory| {
                                memory.focused().is_none() || memory.has_focus(input_id)
                            });
                            let navigate = enabled && !showing_panel && !ime_blocks_navigation && search_focused;
                            let keys = if navigate {
                                ctx.input_mut(|input| ListKeys::consume(input, show_list))
                            } else {
                                ListKeys::default()
                            };
                            if keys.moved() {
                                // egui queues focus traversal at begin_pass, before we can consume Tab.
                                // Cancel it only when the results have claimed the navigation key.
                                body_ui.memory_mut(|memory| memory.move_focus(egui::FocusDirection::None));
                            }

                            if visible_body {
                                let bp = body_ui.painter().clone();
                                let help_rect = Rect::from_min_size(
                                    pos2(island.right() - 124.0, island.top() + 11.0),
                                    vec2(72.0, 26.0),
                                );
                                let help = pill_button(
                                    body_ui,
                                    help_rect,
                                    "操作说明",
                                    enabled && body_alpha > 0.6,
                                    self.help_open,
                                    10,
                                );
                                label(
                                    &bp,
                                    help_rect.center(),
                                    Align2::CENTER_CENTER,
                                    "操作说明",
                                    12.0,
                                    if self.help_open { MINT } else { MUTED },
                                );
                                help_clicked = help.clicked();
                                if help_clicked {
                                    self.help_open = !self.help_open;
                                    ctx.request_repaint();
                                }

                                if help_height > 0.0 {
                                    draw_help(
                                        &bp,
                                        search.left_bottom() + vec2(0.0, 7.0 + feedback_height),
                                        search.width(),
                                    );
                                }

                                let hide_rect = Rect::from_min_size(
                                    pos2(island.right() - 44.0, island.top() + 11.0),
                                    vec2(26.0, 26.0),
                                );
                                let hide = pill_button(
                                    body_ui,
                                    hide_rect,
                                    "隐藏 AURIX 窗口",
                                    enabled,
                                    false,
                                    13,
                                )
                                .on_hover_text("隐藏 AURIX 窗口");
                                icon(&bp, Icon::Close, hide.rect.center(), 13.0, MUTED);
                                hide_now = hide.clicked();

                                let focused =
                                    focus || body_ui.memory(|memory| memory.has_focus(input_id));
                                let focus_t = ctx
                                    .animate_bool_responsive(input_id.with("focus-ring"), focused);
                                let search_stroke =
                                    RIM_SOFT.lerp_to_gamma(MINT.lerp_to_gamma(CYAN, 0.35), focus_t);
                                bp.rect(
                                    search,
                                    15,
                                    ISLAND_FIELD,
                                    Stroke::new(1.0_f32 + 0.4 * focus_t, search_stroke),
                                    StrokeKind::Inside,
                                );

                                if let Some(chip) = inline_chip {
                                    let max_w = (search.width() - input_right_inset - 60.0).max(40.0);
                                    let (w, rm) = draw_inline_attachment_chip(
                                        body_ui,
                                        &bp,
                                        pos2(search.left() + 8.0, search.center().y),
                                        chip,
                                        max_w,
                                        enabled,
                                    );
                                    chips_w = w;
                                    if rm {
                                        chip_rm = Some(chip.index);
                                    }
                                } else if let Some(editor) = query_editor {
                                    label(
                                        &bp,
                                        search.left_center() + vec2(12.0, 0.0),
                                        Align2::LEFT_CENTER,
                                        editor.label,
                                        12.0,
                                        MUTED,
                                    );
                                } else {
                                    icon(
                                        &bp,
                                        Icon::Search,
                                        search.left_center() + vec2(21.0, 0.0),
                                        17.0,
                                        if focused { MINT } else { MUTED },
                                    );
                                }
                            } else if let Some(chip) = inline_chip {
                                let galley_w = (chip.caption.chars().count() as f32 * 7.5).min(100.0);
                                chips_w = 26.0 + galley_w + 22.0;
                            }

                            if let Some(index) = chip_rm {
                                inputs_changed |= self.commands.remove_attachment(index);
                                ctx.request_repaint();
                            }

                            let input_min_x = if inline_chip.is_some() {
                                (search.left() + 8.0 + chips_w + 6.0).min(search.right() - input_right_inset - 30.0)
                            } else if query_editor.is_some() {
                                search.left() + 48.0
                            } else {
                                search.left() + 40.0
                            };

                            let hint_text = if let Some(editor) = query_editor {
                                egui::RichText::new(editor.hint).color(DIM)
                            } else if window_search {
                                egui::RichText::new("搜索运行窗口…").color(DIM)
                            } else if has_attachments {
                                egui::RichText::new("搜索").color(DIM)
                            } else {
                                egui::RichText::new("搜索应用、文件或命令…").color(DIM)
                            };

                            if enabled && (focus || help_clicked) {
                                body_ui.memory_mut(|memory| memory.request_focus(input_id));
                            }
                            if enabled && std::mem::take(&mut self.select_query) {
                                let mut state = egui::TextEdit::load_state(ctx, input_id).unwrap_or_default();
                                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                                    egui::text::CCursor::new(0),
                                    egui::text::CCursor::new(self.query.chars().count()),
                                )));
                                state.store(ctx, input_id);
                                body_ui.memory_mut(|memory| memory.request_focus(input_id));
                            }

                            // Keep the input mounted while open so Frame 1 focus and early typing work during unfold.
                            // Let egui blink the focused caret even when header animations are idle.
                            if animation_mode != AnimationMode::Normal {
                                body_ui.visuals_mut().text_cursor.blink = false;
                            }
                            if enabled && self.is_focused(ctx) {
                                Self::preserve_pasted_lines(ctx);
                            }
                            let input = body_ui.put(
                                search
                                    .shrink2(vec2(0.0, 5.0))
                                    .with_min_x(input_min_x)
                                    .with_max_x(search.right() - input_right_inset),
                                egui::TextEdit::singleline(&mut self.query)
                                    .id(input_id)
                                    .frame(false)
                                    .interactive(enabled)
                                    .return_key(None)
                                    .margin(Vec2::ZERO)
                                    .vertical_align(egui::Align::Center)
                                    .font(FontId::proportional(16.5))
                                    .text_color(TEXT)
                                    .hint_text(hint_text),
                            );
                            if navigate && show_list {
                                body_ui.memory_mut(|memory| {
                                    memory.set_focus_lock_filter(
                                        input_id,
                                        egui::EventFilter {
                                            tab: true,
                                            vertical_arrows: true,
                                            ..Default::default()
                                        },
                                    );
                                });
                            }
                            if input.changed() {
                                inputs_changed = true;
                                self.editing_preview |= matches!(
                                    results.get(self.selected), Some(Candidate::Responsive(..))
                                );
                                if matches!(
                                    results.get(self.selected),
                                    Some(Candidate::Command(command) | Candidate::Responsive(command, _))
                                        if command.tier == crate::plugins::MatchTier::Regex
                                ) {
                                    self.selected_key = None;
                                }
                            }
                            if inputs_changed {
                                ctx.request_repaint();
                            }

                            if visible_body && has_query {
                                let bp = body_ui.painter().clone();
                                let clear_rect = Rect::from_center_size(
                                    search.right_center() - vec2(20.0, 0.0),
                                    vec2(24.0, 24.0),
                                );
                                let clear = pill_button(
                                    body_ui,
                                    clear_rect,
                                    "清空输入",
                                    enabled && body_alpha > 0.6,
                                    false,
                                    12,
                                );
                                icon(&bp, Icon::Close, clear_rect.center(), 11.0, MUTED);
                                if clear.clicked() {
                                    self.query.clear();
                                    inputs_changed = true;
                                    ctx.request_repaint();
                                    body_ui.memory_mut(|memory| memory.request_focus(input_id));
                                }
                            }

                            if inputs_changed {
                                self.commands.invalidate_result();
                            } else if visible_body && let Some(banner) = banner
                                && banner.show(
                                    body_ui, search.left_bottom() + vec2(0.0, 8.0),
                                    search.width(), enabled && body_alpha > 0.6,
                                )
                            {
                                self.commands.feedback = None;
                                input.request_focus();
                                ctx.request_repaint();
                            }
                            let committed = enabled && !ime_blocks_navigation;
                            if showing_panel && committed
                                && self.commands.input_changed(registry, ctx, &self.query)
                            {
                                action = Some(Action::DetachPanel);
                                return false;
                            }
                            if query_editor.is_some() && ime_blocks_navigation && !self.composing {
                                ctx.request_repaint();
                            }

                            // Keyboard actions must work before either the island or the rows are visible.
                            if inputs_changed {
                                action = None;
                            }
                            if (keys.moved() || keys.enter) && (!inputs_changed || input.changed()) {
                                let fresh;
                                let candidates = if inputs_changed {
                                    // TextEdit can accept the final character and Enter in the same frame.
                                    // Invalidate old previews before looking up the new query; never queue Enter.
                                    let preview = self.preview_enabled(enabled);
                                    self.responsive.update(
                                        preview.then_some(self.query.as_str()), &self.commands, registry, ctx,
                                    );
                                    fresh = self.candidates(registry, apps, &windows);
                                    &fresh
                                } else {
                                    &results
                                };
                                if let Some(choice) = self.keyboard_choice(&keys, candidates, inputs_changed) {
                                    prefill_prefix = choice.prefill_prefix().map(str::to_owned);
                                    if prefill_prefix.is_none() {
                                        action = choice.action(&self.query);
                                    }
                                }
                            }

                            if visible_body && show_list && list_alpha > 0.02 {
                                let footer_y =
                                    island.top() + base_height - FOOTER_HEIGHT;
                                let list_clip = Rect::from_min_max(
                                    body_rect.min,
                                    pos2(body_rect.right(), footer_y.min(body_rect.bottom())),
                                );
                                body_ui.scope_builder(
                                    UiBuilder::new().max_rect(body_rect),
                                    |list_ui| {
                                        list_ui.multiply_opacity(list_alpha);
                                        let lp = list_ui.painter().clone();

                                        list_ui.scope_builder(
                                            UiBuilder::new().max_rect(list_clip),
                                            |rows_ui| {
                                                rows_ui.set_clip_rect(list_clip);
                                                let rp = rows_ui.painter().clone();
                                                let count = results.len();
                                                let previous_selection = self.selected;
                                                let previous_page = self.first_visible;
                                                let rows = Rect::from_min_size(
                                                    pos2(
                                                        island.left() + 16.0,
                                                        island.top()
                                                            + ROW_TOP_OFFSET
                                                            + help_height
                                                            + feedback_height,
                                                    ),
                                                    vec2(
                                                        (island.width() - 32.0).max(80.0),
                                                        (count.min(VISIBLE_RESULTS) - 1) as f32 * ROW_STEP + ROW_HEIGHT,
                                                    ),
                                                );
                                                Self::scroll_results(
                                                    rows_ui, rows, count, enabled && !inputs_changed,
                                                    &mut self.selected, &mut self.first_visible, &mut self.wheel_remainder,
                                                );
                                                if !inputs_changed && self.selected != previous_selection {
                                                    self.selected_key = Some(results[self.selected].key());
                                                    self.editing_preview = false;
                                                }
                                                let first_visible = self.first_visible;
                                                let row_width = if count > VISIBLE_RESULTS {
                                                    rows.width() - 14.0
                                                } else {
                                                    rows.width()
                                                };
                                                let offset = self.list_motion.highlight_y(
                                                    ctx, self.selected - first_visible,
                                                    animate_list && !inputs_changed && previous_page == first_visible,
                                                );
                                                if !matches!(results[self.selected], Candidate::Responsive(_, Err(_))) {
                                                    let highlight = Rect::from_min_size(
                                                        rows.min + vec2(0., offset), vec2(row_width, ROW_HEIGHT),
                                                    );
                                                    pill_selection(&rp, highlight, 10);
                                                }
                                                for (row_index, result) in results
                                                    .iter()
                                                    .skip(first_visible)
                                                    .take(VISIBLE_RESULTS)
                                                    .enumerate()
                                                {
                                                    let index = first_visible + row_index;
                                                    if inputs_changed
                                                        && matches!(result, Candidate::Responsive(..))
                                                    {
                                                        continue;
                                                    }
                                                    let (name, description, row_icon, kind, tint) =
                                                        result.row();
                                                    let preview_error = matches!(result, Candidate::Responsive(_, Err(_)));
                                                    let (name, description) = if matches!(result, Candidate::Responsive(_, Ok(_))) {
                                                        (responsive::preview_text(name), responsive::excerpt(description, 400))
                                                    } else {
                                                        (Cow::Borrowed(name), Cow::Borrowed(description))
                                                    };
                                                    let row = Rect::from_min_size(
                                                        rows.min + vec2(0.0, row_index as f32 * ROW_STEP),
                                                        vec2(row_width, ROW_HEIGHT),
                                                    );
                                                    let selected = self.selected == index;
                                                    let response = rows_ui
                                                        .push_id(result.key(), |ui| {
                                                            let response = pill_interact(
                                                                ui,
                                                                row,
                                                                &name,
                                                                enabled && !inputs_changed,
                                                                selected && !preview_error,
                                                                10,
                                                            );
                                                            if response.dragged() {
                                                                response
                                                            } else {
                                                                response.on_hover_text(description.as_ref())
                                                            }
                                                        })
                                                        .inner;
                                                    if preview_error {
                                                        feedback::surface(&rp, row, CORAL, selected);
                                                    }
                                                    if response.drag_started_by(egui::PointerButton::Primary) {
                                                        self.drag = result.payload(registry);
                                                    }
                                                    Self::command_menu(&mut self.usage, &mut self.commands, result, &response);
                                                    if let Candidate::File(f, Op::Result) = result {
                                                        response.context_menu(|ui| {
                                                            menu_style(ui);
                                                            for op in Op::BASIC.into_iter().chain([Op::Send]) {
                                                                if ui.button(op.title()).clicked() {
                                                                    action = Some(Action::File(f.path.clone(), op));
                                                                    ui.close();
                                                                }
                                                            }
                                                        });
                                                    }
                                                    if response.clicked() {
                                                        self.selected = index;
                                                        self.selected_key = Some(result.key());
                                                        if preview_error || matches!(result, Candidate::Command(_)) {
                                                            input.request_focus();
                                                        }
                                                        if let Some(prefix) = result.prefill_prefix() {
                                                            prefill_prefix = Some(prefix.to_owned());
                                                        } else {
                                                            action = result.action(&self.query);
                                                        }
                                                    }
                                                    let icon_center = row.left_center() + vec2(28.0, 0.0);
                                                    rp.rect_filled(
                                                        Rect::from_center_size(icon_center, Vec2::splat(32.0)),
                                                        9,
                                                        tint.gamma_multiply(0.12),
                                                    );
                                                    let texture = match result {
                                                        Candidate::App(app) => self.app_icons.get(&app.target),
                                                        Candidate::Window(window) => window
                                                            .icon_target
                                                            .as_ref()
                                                            .and_then(|target| self.app_icons.get(target)),
                                                        _ => None,
                                                    };
                                                    if let Some(texture) = texture {
                                                        rp.image(
                                                            texture,
                                                            Rect::from_center_size(icon_center, Vec2::splat(22.0)),
                                                            Rect::from_min_max(
                                                                Pos2::ZERO,
                                                                pos2(1.0, 1.0),
                                                            ),
                                                            Color32::WHITE,
                                                        );
                                                    } else {
                                                        icon(
                                                            &rp,
                                                            row_icon,
                                                            icon_center,
                                                            20.0,
                                                            tint,
                                                        );
                                                    }
                                                    let mut name_left = row.left() + 56.0;
                                                    if let Candidate::Responsive(command, Ok(text)) = result
                                                        && let Some(color) = responsive::preview_color(command.preview, text)
                                                    {
                                                        rp.rect(
                                                            Rect::from_center_size(
                                                                pos2(name_left + 8.0, row.center().y),
                                                                Vec2::splat(16.0),
                                                            ),
                                                            4,
                                                            color,
                                                            Stroke::new(1.0_f32, RIM),
                                                            StrokeKind::Inside,
                                                        );
                                                        name_left += 24.0;
                                                    }
                                                    draw_result_text(
                                                        &rp, row, name_left, &name, &description, kind,
                                                        result,
                                                    );
                                                }
                                            },
                                        );

                                        // Footer bar
                                        list_ui.set_clip_rect(body_rect);
                                        lp.hline(
                                            island.left() + 18.0..=island.right() - 18.0,
                                            footer_y,
                                            Stroke::new(1.0_f32, RIM_SOFT),
                                        );
                                        let selected = &results[self.selected];
                                        let action = match selected {
                                            _ if self.editing_preview => None,
                                            Candidate::App(_) => Some("启动"),
                                            Candidate::File(_, op) => Some(op.title()),
                                            Candidate::Responsive(_, Ok(_)) => Some("复制结果"),
                                            item if item.prefill_prefix().is_some() => Some("填入命令"),
                                            Candidate::Responsive(_, Err(_))
                                            | Candidate::EmptyWindows => None,
                                            Candidate::Window(_) => Some("切换窗口"),
                                            _ => Some("执行"),
                                        };
                                        let center = pos2(island.left() + 20.0, footer_y + 20.0);
                                        let status = if self.editing_preview {
                                            "正在更新预览…".to_owned()
                                        } else {
                                            format!("{} / {}", self.selected + 1, results.len())
                                        };
                                        let status_rect = lp.text(center, Align2::LEFT_CENTER, &status, FontId::proportional(12.), MUTED);
                                        let mut right = island.right() - 20.0;
                                        let hints = if matches!(selected, Candidate::File(_, Op::Result)) {
                                            [("Enter", action), ("Ctrl+Enter", Some("定位")), ("Ctrl+C", Some("复制路径"))]
                                        } else {
                                            let escape = if self.draft.is_some() { "返回搜索" } else { "隐藏" };
                                            [("Esc", Some(escape)), ("Enter", action), ("↑ ↓ / Tab", Some("切换"))]
                                        };
                                        for (key, hint) in hints {
                                            if let Some(hint) = hint {
                                                let Some(next) = footer_hint(
                                                    &lp, pos2(right, center.y), status_rect.right() + 8., key, hint,
                                                ) else { break };
                                                right = next;
                                            }
                                        }
                                    },
                                );
                            }
                            if (visible_body || copy_enter) && task_height > 0.0 {
                                let rect = Rect::from_min_size(
                                    pos2(
                                        island.left() + 16.0,
                                        island.top() + base_height,
                                    ),
                                    vec2((island.width() - 32.0).max(80.0), task_height),
                                );
                                let directive = body_ui
                                    .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                                        ui.set_clip_rect(rect.intersect(body_rect));
                                        self.commands.draw_task(ui, registry, FrameInput {
                                            enabled: enabled && (body_alpha > 0.6 || copy_enter),
                                            committed,
                                            enter: copy_enter && !inputs_changed,
                                        })
                                    }).inner;
                                if directive == UiDirective::ClosePanel && query_editor.is_some() {
                                    self.query.clear();
                                    ctx.memory_mut(|memory| memory.request_focus(input_id));
                                    ctx.request_repaint();
                                }
                                match directive {
                                    UiDirective::CopyAndClose(text) => action = Some(Action::CopyCommandResult(None, text)),
                                    UiDirective::Detach => action = Some(Action::DetachPanel),
                                    UiDirective::ClosePalette => action = Some(Action::CompleteCommand),
                                    _ => {}
                                }
                            }
                            hide_now
                        })
                        .inner;
                }

                hide_clicked.then_some(Action::Hide).or(action)
            })
            .inner;
        if let Some(prefix) = prefill_prefix {
            self.fill_prefix(ctx, &prefix);
        }
        self.app_icons.load_requested(ctx);
        // Apply edits first so a completion received in this frame cannot erase new input.
        if self.commands.poll(registry, ctx) && enabled && action.is_none() {
            return Some(Action::CompleteCommand);
        }
        action
    }

    fn command_menu(
        usage: &mut SearchUsage,
        commands: &mut Commands,
        result: &Candidate<'_>,
        response: &egui::Response,
    ) {
        let (key, conflict) = match result {
            Candidate::Command(c) | Candidate::Responsive(c, _) => (c.id.usage_key(), c.conflict),
            Candidate::SlashGuide(g) => {
                let Some(key) = g.key.strip_prefix("cmd:") else {
                    return;
                };
                (key.to_owned(), false)
            }
            _ => return,
        };
        response.context_menu(|ui| {
            menu_style(ui);
            ui.label(egui::RichText::new(&key).size(12.).color(MUTED));
            if conflict {
                ui.colored_label(super::AMBER, "多个插件使用相同关键词");
            }
            ui.separator();
            let outcome = if ui
                .button(if usage.pinned(&key) {
                    "取消置顶"
                } else {
                    "置顶命令"
                })
                .clicked()
            {
                usage.toggle_pin(&key)
            } else if ui.button(egui::RichText::new("清空所有插件命令历史（保留置顶）").color(CORAL)).clicked() {
                usage.clear_commands()
            } else {
                return;
            };
            if let Err(e) = outcome {
                commands.set_notice(e.to_string());
            }
            ui.close();
        });
    }
    fn rank_apps(&self, apps: &[IndexedApp], now: u64) -> Vec<usize> {
        let preference = self.usage.preferences(&SearchUsage::query_key(&self.query), now);
        ranked_indices(apps, &self.query, |target| {
            let key = target.usage_key();
            self.usage.boost(&key, now) + preference(&key)
        })
    }

    pub fn sync_app_snapshot(&mut self, apps: &Arc<[IndexedApp]>) {
        if self.query.trim().is_empty() || self.commands.has_panel()
            || !self.commands.attachments().is_empty() || self.active_window_query().is_some()
            || slash_guide_query(&self.query).is_some()
        {
            self.ranked_apps = None;
            return;
        }
        let now = timestamp();
        if self.ranked_apps.as_ref().is_some_and(|cached| {
            Arc::ptr_eq(&cached.source, apps) && cached.query == self.query
                && now.saturating_sub(cached.ranked_at) < 60
        }) {
            return;
        }
        self.ranked_apps = Some(RankedApps {
            source: apps.clone(),
            query: self.query.clone(),
            indices: self.rank_apps(apps, now),
            ranked_at: now,
        });
    }

    fn results<'a>(&self, registry: &'a Registry, apps: &'a [IndexedApp]) -> Vec<Candidate<'a>> {
        let attachments = self.commands.attachments();
        if attachments.is_empty()
            && let Some(filter) = slash_guide_query(&self.query)
        {
            return self.slash_guides(registry, filter);
        }
        let mut commands =
            registry.matching(&self.query, &attachments, self.commands.window_context());
        let normalized_query = self.query.trim().to_lowercase();
        commands.sort_by_cached_key(|c| {
            let key = c.id.usage_key();
            (
                !self.usage.pinned(&key),
                c.tier,
                Reverse(self.usage.command_score(&key, c.keyword)),
            )
        });
        let mut results = Vec::new();
        if attachments.is_empty() {
            let settings_query: String =
                self.query.split_whitespace().flat_map(str::chars).collect();
            if ["设置aurix", "aurix设置", "shezhi"]
                .contains(&settings_query.to_lowercase().as_str())
            {
                results.push(Candidate::Settings);
            }
            results.extend(
                self.search_templates
                    .matching(&self.query)
                    .map(Candidate::SearchTemplate),
            );
            results.extend(
                CaptureMode::matching(&self.query).map(Candidate::Capture),
            );
        } else if attachments
            .iter()
            .any(|attachment| matches!(attachment, Attachment::Image(_)))
        {
            results.extend(
                ImageAction::ALL
                    .into_iter()
                    .filter(|action| action.title().contains(self.query.trim()))
                    .map(Candidate::Image),
            );
        }
        if self.draft.is_some()
            && let [Attachment::File(path)] = attachments.as_slice()
        {
            let file = Entry::new(path.clone(), false, false);
            for op in Op::BASIC {
                if op.title().contains(self.query.trim()) {
                    results.push(Candidate::File(file.clone(), op));
                }
            }
        }
        if normalized_query.is_empty()
            && let [Attachment::Text(text)] = attachments.as_slice()
        {
            let link = crate::files::web_url(text);
            if link.is_some() || crate::files::english(text) {
                if link.is_some() {
                    commands.retain(|c| c.tier != crate::plugins::MatchTier::Attachment
                        || !registry.provides_translation(&c.id));
                    for c in &mut commands {
                        c.title = c.short_title.unwrap_or(c.title);
                    }
                }
                if let Some(url) = link {
                    results.push(Candidate::SearchTemplate(SearchMatch {
                        prefix: "open".into(),
                        title: "打开".into(),
                        url,
                    }));
                } else if let Some(mut m) =
                    self.search_templates.matching(&format!("/search {text}"))
                {
                    m.title = "搜索".into();
                    results.push(Candidate::SearchTemplate(m));
                }
            }
        }
        let show_files = attachments.is_empty()
            && !normalized_query.is_empty()
            && !normalized_query.starts_with('/')
            && !commands
                .iter()
                .any(|c| c.trigger == Trigger::Responsive || c.keyword.is_some());
        if attachments.is_empty() && !normalized_query.is_empty() {
            let fresh;
            let indices = match &self.ranked_apps {
                Some(c) if c.query == self.query && std::ptr::eq(c.source.as_ref(), apps) => &c.indices,
                _ => {
                    // Same-frame typing + Enter must use the just-edited text.
                    fresh = self.rank_apps(apps, timestamp());
                    &fresh
                }
            };
            results.extend(indices.iter().map(|&i| Candidate::App(&apps[i])));
        }
        if show_files {
            results.extend(
                self.files
                    .search(&normalized_query)
                    .into_iter()
                    .map(|f| Candidate::File(f, Op::Result)),
            );
        }
        for command in commands {
            if command.auto_preview {
                if let Some(result) = self.responsive.result(&command.id) {
                    results.push(Candidate::Responsive(command, result.clone()));
                }
            } else {
                results.push(Candidate::Command(command));
            }
        }

        results
    }

    fn slash_guides<'a>(&self, registry: &Registry, filter: &str) -> Vec<Candidate<'a>> {
        let filter = filter.trim().to_lowercase();
        let mut results = Vec::new();

        for (prefix, label, url) in self.search_templates.entries() {
            let slash_prefix = format!("/{prefix}");
            if !matches_slash_filter(
                &filter,
                &[slash_prefix.clone(), "web".into(), "search".into()],
                label,
            ) {
                continue;
            }
            results.push(Candidate::SlashGuide(SlashGuide {
                key: format!("web:{prefix}"),
                title: format!("{slash_prefix}   {label}  {slash_prefix} <关键词>"),
                description: format!(
                    "用法：{slash_prefix} <关键词>  →  {url}\n回车或点击填入 {slash_prefix} "
                ),
                prefix: slash_prefix,
                icon: Icon::Search,
                kind: "网页",
            }));
        }

        let mut commands = registry.slash_commands();
        let query = format!("/{filter}");
        commands.sort_by_cached_key(|c| {
            let key = c.id.usage_key();
            let keyword = registry.keyword(&c.id, &query);
            (
                !self.usage.pinned(&key),
                keyword.is_none(),
                Reverse(self.usage.command_score(&key, keyword)),
                key,
            )
        });
        for command in commands {
            let primary = command.primary;
            if !matches_slash_filter(&filter, command.keywords, command.title) {
                continue;
            }
            let title = if command.description.is_empty() {
                format!("{primary}   {}", command.title)
            } else {
                format!("{primary}   {}  {}", command.title, command.description)
            };
            let title = if command.conflict {
                format!("{title} · {}（同词）", command.id.plugin())
            } else {
                title
            };
            let description = if command.description.is_empty() {
                format!("用法：{primary} <参数>\n回车或点击填入 {primary} ")
            } else {
                format!("用法：{}\n回车或点击填入 {primary} ", command.description)
            };
            results.push(Candidate::SlashGuide(SlashGuide {
                key: format!("cmd:{}", command.id.usage_key()),
                title,
                description,
                prefix: primary.to_owned(),
                icon: COMMAND_ICON,
                kind: "工具",
            }));
        }

        results
    }
}

fn draw_result_text(
    painter: &Painter, row: Rect, left: f32, name: &str, description: &str, kind: &str,
    result: &Candidate<'_>,
) {
    let y = row.center().y;
    let detail = description.trim_start().lines().next().unwrap_or_default().trim_end();
    let preview_error = matches!(result, Candidate::Responsive(_, Err(_)));
    let two_lines = !matches!(result, Candidate::Responsive(_, Ok(_)))
        && !detail.is_empty() && detail != name;
    let line = |text: &str, size, color, width, top: Pos2, align: Align2| {
        let mut job = egui::text::LayoutJob::simple_singleline(
            text.to_owned(), FontId::proportional(size), color,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        let galley = painter.layout_job(job);
        let rect = align.anchor_size(top, galley.size());
        painter.galley(rect.min, galley, color);
    };
    let right = row.right() - 12.0;
    let width = right - left - if kind.is_empty() { 0.0 } else { 96.0 };
    line(name, 14.0, TEXT, width, pos2(left, if two_lines { y - 9.0 } else { y }), Align2::LEFT_CENTER);
    if two_lines {
        let detail_width = if preview_error { right - left } else { width };
        line(detail, 12.0, MUTED, detail_width, pos2(left, y + 10.0), Align2::LEFT_CENTER);
    }
    if !kind.is_empty() {
        let color = if preview_error { CORAL } else { MUTED };
        let top = if preview_error && two_lines { y - 9.0 } else { y };
        line(kind, 12.0, color, 84.0, pos2(right, top), Align2::RIGHT_CENTER);
    }
}

fn footer_hint(painter: &Painter, right: Pos2, min_x: f32, key: &str, hint: &str) -> Option<f32> {
    let font = FontId::proportional(12.0);
    let text = painter.layout_no_wrap(hint.to_owned(), font.clone(), MUTED);
    let text_rect = Align2::RIGHT_CENTER.anchor_size(right, text.size());
    let galley = painter.layout_no_wrap(key.to_owned(), font, TEXT);
    let rect = Align2::RIGHT_CENTER.anchor_size(
        text_rect.left_center() - vec2(6.0, 0.0), vec2(galley.size().x + 12.0, 20.0),
    );
    if rect.left() < min_x {
        return None;
    }
    painter.galley(text_rect.min, text, MUTED);
    painter.rect(rect, 5, ISLAND_SURFACE, Stroke::new(1.0_f32, RIM), StrokeKind::Inside);
    painter.galley(rect.center() - galley.size() * 0.5, galley, TEXT);
    Some(rect.left() - 16.0)
}

fn window_query(query: &str) -> Option<&str> {
    query.trim_start().strip_prefix('@').map(str::trim)
}

fn slash_guide_query(query: &str) -> Option<&str> {
    let rest = query.trim_start().strip_prefix('/')?;
    match rest.split_once(char::is_whitespace) {
        Some((prefix, args)) if args.trim().is_empty() => Some(prefix),
        Some(_) => None,
        None => Some(rest),
    }
}

fn matches_slash_filter(filter: &str, keywords: &[String], title: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    let filter_no_slash = filter.strip_prefix('/').unwrap_or(filter);
    let title_lower = title.to_lowercase();
    keywords.iter().any(|keyword| {
        let keyword = keyword.trim().to_lowercase();
        let keyword_no_slash = keyword.strip_prefix('/').unwrap_or(&keyword);
        keyword_no_slash.starts_with(filter_no_slash)
    }) || title_lower.starts_with(filter_no_slash)
        || (!filter_no_slash.is_ascii() && title_lower.contains(filter_no_slash))
        || crate::search::pinyin_forms(title).is_some_and(|(full, initials)| {
            full.starts_with(filter_no_slash) || initials.starts_with(filter_no_slash)
        })
}

fn draw_help(painter: &Painter, top_left: Pos2, width: f32) {
    let rect = Rect::from_min_size(top_left, vec2(width, HELP_HEIGHT - 7.0));
    painter.rect(
        rect,
        14,
        ISLAND_SURFACE,
        Stroke::new(1.0_f32, RIM_SOFT),
        StrokeKind::Inside,
    );
    for (index, (title, description)) in [
        ("搜索应用", "输入应用名、拼音或拼音首字母"),
        ("查看命令", "输入 /"),
        ("切换窗口", "输入 @，再输入应用名或窗口标题"),
        ("操作结果", "↑ ↓ / Tab 选择，Enter 执行，Esc 隐藏面板"),
    ]
    .into_iter()
    .enumerate()
    {
        let y = rect.top() + 18.0 + index as f32 * 21.0;
        label(
            painter,
            pos2(rect.left() + 14.0, y),
            Align2::LEFT_CENTER,
            title,
            12.0,
            TEXT,
        );
        label(
            painter,
            pos2(rect.left() + 93.0, y),
            Align2::LEFT_CENTER,
            description,
            12.0,
            MUTED,
        );
    }
}

fn draw_inline_attachment_chip(
    ui: &mut egui::Ui,
    bp: &Painter,
    left_center: Pos2,
    chip: &commands::AttachmentChip,
    max_w: f32,
    enabled: bool,
) -> (f32, bool) {
    let galley = bp.layout_no_wrap(
        chip.caption.clone(),
        FontId::proportional(13.0),
        TEXT,
    );
    const MAX_FILENAME_W: f32 = 100.0;
    let text_w = galley.rect.width().min(MAX_FILENAME_W).min((max_w - 52.0).max(10.0));
    let total_w = 26.0 + text_w + 22.0;
    let chip_rect = Rect::from_min_size(
        pos2(left_center.x, left_center.y - 13.0),
        vec2(total_w, 26.0),
    );

    bp.rect(
        chip_rect,
        6,
        ISLAND_FIELD,
        Stroke::new(1.0_f32, RIM),
        StrokeKind::Inside,
    );

    // Draw document / thumbnail icon
    let icon_center = pos2(chip_rect.left() + 14.0, chip_rect.center().y);
    if let Some(thumbnail) = chip.thumbnail {
        bp.image(
            thumbnail,
            Rect::from_center_size(icon_center, vec2(16.0, 16.0)),
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        icon(
            bp,
            Icon::Document,
            icon_center,
            14.0,
            CYAN,
        );
    }

    // Draw text with clip
    let text_rect = Rect::from_min_size(
        pos2(
            chip_rect.left() + 25.0,
            chip_rect.center().y - galley.rect.height() * 0.5,
        ),
        vec2(text_w, galley.rect.height()),
    );
    bp.with_clip_rect(bp.clip_rect().intersect(text_rect)).galley(
        text_rect.min,
        galley,
        TEXT,
    );

    // Remove "×" button on right of chip
    let remove_rect = Rect::from_center_size(
        pos2(chip_rect.right() - 11.0, chip_rect.center().y),
        vec2(14.0, 14.0),
    );
    let remove_resp = ui.interact(
        remove_rect,
        Id::new("chip-rm").with(chip.index),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    let remove_hovered = remove_resp.hovered();
    if remove_hovered {
        bp.circle_filled(
            remove_rect.center(),
            7.0,
            Color32::from_rgba_unmultiplied(255, 255, 255, 24),
        );
    }
    icon(
        bp,
        Icon::Close,
        remove_rect.center(),
        8.0,
        if remove_hovered {
            CORAL
        } else {
            MUTED
        },
    );

    // Tooltip for the whole chip
    let chip_resp = ui.interact(
        chip_rect,
        Id::new("chip-hov").with(chip.index),
        Sense::hover(),
    );
    chip_resp.on_hover_text(&chip.detail);

    (total_w, remove_resp.clicked())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "run via scripts/benchmark_palette.ps1"]
    fn a0_palette_process() {
        let entered = std::time::Instant::now();
        use std::time::{Duration, Instant};
        let data = PathBuf::from(std::env::var_os("AURIX_DATA_DIR").unwrap());
        assert!(data.join("a0-fixture").is_file());
        let registry = Registry::scan_fixture(&data.join("plugins"));
        let ctx = Context::default();
        let mut palette = Palette::default();
        frame(&ctx, &mut palette, &registry, Default::default());
        println!("A0_READY {}", entered.elapsed().as_micros());
        for n in 1..=2 {
            let start = Instant::now();
            palette.query = format!("{n}+2");
            loop {
                frame(&ctx, &mut palette, &registry, Default::default());
                if let Some(candidate @ Candidate::Responsive(..)) =
                    palette.results(&registry, &[]).first()
                {
                    assert_eq!(candidate.row().0, (n + 2).to_string());
                    println!("A0_PREVIEW {}", start.elapsed().as_micros());
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        std::thread::sleep(Duration::from_millis(400));
    }

    #[test]
    #[ignore = "requires a fresh AURIX_DATA_DIR and the Python runtime"]
    fn a0_registry_and_preview_timings() {
        use std::time::{Duration, Instant};
        let data = std::path::PathBuf::from(std::env::var_os("AURIX_DATA_DIR").unwrap());
        assert!(data.is_absolute());
        std::fs::create_dir(&data).expect("use a new test data directory");
        let temp = crate::plugins::python::TaskFiles::for_test();
        let root = temp.path().join("plugins");
        let bundled = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins");
        for name in ["calculator", "qrcode", "translation", "utilities"] {
            let dir = root.join(name);
            std::fs::create_dir_all(&dir).unwrap();
            for file in ["plugin.json", "main.py"] {
                let source = bundled.join(name).join(file);
                if source.is_file() {
                    std::fs::copy(source, dir.join(file)).unwrap();
                }
            }
        }
        let mut scans = Vec::new();
        for _ in 0..20 {
            let start = Instant::now();
            let registry = Registry::scan_fixture(&root);
            assert!(!registry.matching("1+2", &[], None).is_empty());
            scans.push(start.elapsed());
        }
        let registry = Registry::scan_fixture(&root);
        let id = registry.command_id("calculator", "calculate");
        let ctx = Context::default();
        let mut palette = Palette::default();
        let mut previews = Vec::new();
        for n in 0..=20 {
            let query = format!("{n}+2");
            let start = Instant::now();
            loop {
                palette
                    .responsive
                    .update(Some(&query), &palette.commands, &registry, &ctx);
                if let Some(result) = palette.responsive.result(&id) {
                    let elapsed = start.elapsed();
                    assert_eq!(result.as_ref().unwrap(), &(n + 2).to_string());
                    if n == 0 {
                        println!("first preview {elapsed:?}");
                    } else {
                        previews.push(elapsed);
                    }
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        for (name, mut samples) in [("scan", scans), ("preview", previews)] {
            samples.sort();
            println!("{name} P50 {:?} P95 {:?}", samples[9], samples[18]);
        }
    }

    #[test]
    fn a1_slash_guide_prefills_first_slash_alias() {
        let root = crate::plugins::python::TaskFiles::for_test();
        let dir = root.path().join("mixed");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("main.py"), "# fixture").unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            r#"{"name":"mixed","version":"1.0.0","id":"mixed","backend":{"runtime":"python","entry":"main.py"},
                "commands":[{"id":"upper","title":"Upper","keywords":["plain","/upper","/up"]}]}"#,
        )
        .unwrap();
        let registry = Registry::scan_fixture(root.path());
        let guides = Palette::default().slash_guides(&registry, "/upper");
        assert_eq!(guides.len(), 1);
        assert_eq!(guides[0].prefill_prefix(), Some("/upper"));
    }

    #[test]
    fn a1_order_history_pin_and_removal() {
        let root = crate::plugins::python::TaskFiles::for_test();
        let path = root.path().join("rank");
        std::fs::create_dir(&path).unwrap();
        std::fs::write(path.join("main.py"), "").unwrap();
        let manifest = serde_json::json!({
            "name":"Group","id":"rank","version":"1.0.0",
            "backend":{"runtime":"python","entry":"main.py"},
            "commands":[
                {"id":"a","title":"First","keywords":["go","other"]},
                {"id":"b","title":"Second","keywords":["go","other"]},
                {"id":"c","title":"Third","match":{"query":"^go$"}},
                {"id":"d","title":"Going"},
                {"id":"e","title":"Logo"}
            ]
        });
        let file = path.join("plugin.json");
        std::fs::write(&file, manifest.to_string()).unwrap();
        let mut r = Registry::scan_fixture(root.path());
        let db = root.path().join("usage.db");
        let mut p = Palette {
            query: "go".into(),
            ..Default::default()
        };
        p.load_usage(&db);
        let names = |p: &Palette, r: &Registry| {
            p.results(r, &[])
                .iter()
                .map(|c| c.row().0.to_owned())
                .collect::<Vec<_>>()
        };
        let default = ["First", "Second", "Third", "Going", "Logo"];
        assert_eq!(names(&p, &r), default);
        assert_eq!(r.matching("Group", &[], None).len(), 5);
        let key = |c| r.command_id("rank", c).usage_key();
        p.usage.record_command(key("a"), Some("other"), 10).unwrap();
        p.usage.record_command(key("b"), Some("other"), 20).unwrap();
        assert_eq!(names(&p, &r)[0], "Second");
        p.usage.record_command(key("a"), Some("other"), 21).unwrap();
        assert_eq!(names(&p, &r)[0], "First");
        p.usage.record_command(key("a"), Some("other"), 22).unwrap();
        p.usage.record_command(key("b"), Some("go"), 23).unwrap();
        p.usage.record_command(key("c"), None, 24).unwrap();
        assert_eq!(names(&p, &r)[0], "Second");
        p.usage.toggle_pin(&key("e")).unwrap();
        p.load_usage(&db);
        assert_eq!(names(&p, &r), ["Logo", "Second", "First", "Third", "Going"]);
        p.usage.clear_commands().unwrap();
        p.usage.toggle_pin(&key("e")).unwrap();
        p.load_usage(&db);
        assert_eq!(names(&p, &r), default);
        p.usage.toggle_pin(&key("e")).unwrap();
        r.set_enabled("rank", false);
        assert!(names(&p, &r).is_empty());
        r.set_enabled("rank", true);
        assert_eq!(names(&p, &r)[0], "Logo");
        std::fs::write(file, "{}").unwrap();
        assert!(r.reload().applied);
        assert!(names(&p, &r).is_empty());
    }

    #[test]
    fn web_replacement_only_consumes_the_original_input_after_mount() {
        let root = crate::plugins::python::TaskFiles::for_test();
        let registry = Registry::default();
        let ctx = Context::default();
        let id = registry.command_id("fixture", "open");
        let mut palette = Palette::default();
        palette.load_usage(&root.path().join("usage.db"));
        let queue = |p: &mut Palette| {
            let (tx, ready) = std::sync::mpsc::channel();
            p.query = "/old draft".into();
            p.pending_web.push(PendingWeb {
                id: id.clone(),
                keyword: Some("/old".into()),
                input: Some(p.query.clone()),
                attachments: p.commands.attachment_revision(),
                ready,
            });
            tx
        };
        let count = |p: &Palette| p.usage.command_score(&id.usage_key(), Some("/old")).0;
        let cancelled = queue(&mut palette);
        assert!(!palette.poll_web_launch(&registry, &ctx));
        drop(cancelled);
        assert!(!palette.poll_web_launch(&registry, &ctx));
        assert_eq!(palette.query, "/old draft");
        assert_eq!(count(&palette), 0);
        let edited = queue(&mut palette);
        palette.query = "new input".into();
        edited.send(()).unwrap();
        assert!(!palette.poll_web_launch(&registry, &ctx));
        assert_eq!(palette.query, "new input");
        assert_eq!(count(&palette), 1);
        queue(&mut palette).send(()).unwrap();
        assert!(palette.poll_web_launch(&registry, &ctx));
        assert!(palette.query.is_empty());
        assert_eq!(count(&palette), 2);
    }

    #[test]
    #[ignore = "requires the Python runtime described in README"]
    fn a1_upper_preview_counts_only_successful_adoption() {
        let root = crate::plugins::python::TaskFiles::for_test();
        let path = root.path().join("uppercase");
        std::fs::create_dir(&path).unwrap();
        for file in ["main.py", "plugin.json"] {
            std::fs::copy(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("examples/uppercase")
                    .join(file),
                path.join(file),
            )
            .unwrap();
        }
        let r = Registry::scan_fixture(root.path());
        let id = r.command_id("uppercase", "convert");
        let key = id.usage_key();
        let mut p = Palette {
            query: "/upper".into(),
            ..Default::default()
        };
        let db = root.path().join("usage.db");
        p.load_usage(&db);
        assert!(!r.matching("/upper", &[], None)[0].auto_preview);
        assert!(matches!(
            p.results(&r, &[]).as_slice(),
            [Candidate::SlashGuide(_)]
        ));
        p.query = "/upper hello".into();
        let ctx = Context::default();
        let start = std::time::Instant::now();
        loop {
            p.responsive.update(Some(&p.query), &p.commands, &r, &ctx);
            if let Some(result) = p.responsive.result(&id) {
                assert_eq!(result.as_deref(), Ok("HELLO"));
                break;
            }
            assert!(start.elapsed().as_secs() < 10);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!p.copied(&r, Some(id.clone()), Err(arboard::Error::ClipboardOccupied)));
        assert_eq!(p.usage.command_score(&key, Some("/upper")), (0, 0, 0));
        assert!(p.copied(&r, Some(id), Ok(())));
        p.load_usage(&db);
        let (count, total, _) = p.usage.command_score(&key, Some("/upper"));
        assert_eq!((count, total), (1, 1));
        let conn = rusqlite::Connection::open(db).unwrap();
        assert_eq!(
            conn.query_row(
                "SELECT count(*) FROM search_usage WHERE target_key LIKE '%hello%'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }
    fn registry() -> Registry {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins");
        let (registry, errors) = Registry::load(&root);
        assert!(errors.is_empty(), "{errors:?}");
        registry
    }

    pub(super) fn frame(
        ctx: &Context,
        palette: &mut Palette,
        registry: &Registry,
        input: egui::RawInput,
    ) -> Option<Action> {
        app_frame(ctx, palette, registry, &[], input)
    }

    fn app_frame(
        ctx: &Context,
        palette: &mut Palette,
        registry: &Registry,
        apps: &[IndexedApp],
        input: egui::RawInput,
    ) -> Option<Action> {
        let mut action = None;
        let mut input = input;
        // Test key presses represent distinct taps unless a test explicitly holds Enter.
        if input.events.iter().any(|e| {
            matches!(
                e,
                egui::Event::Key {
                    key: Key::Enter,
                    pressed: true,
                    ..
                }
            )
        }) {
            let mut release = key(Key::Enter);
            if let egui::Event::Key { pressed, .. } = &mut release {
                *pressed = false;
            }
            input.events.push(release);
        }
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                ..input
            },
            |ctx| {
                palette.accept_input(ctx, Vec::new());
                action = palette.draw(ctx, registry, apps, 1.0, 1.0, 0.0, true, true, AnimationMode::Reduced);
            },
        );
        action
    }

    pub(super) fn key(key: Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn pdf() -> egui::DroppedFile {
        egui::DroppedFile {
            path: Some(std::path::PathBuf::from(r"D:\资料 备份\报告.PdF")),
            ..Default::default()
        }
    }

    #[test]
    fn logo_stays_in_the_header_and_floats_while_searching() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette::default();
        let logo_bounds = |palette: &mut Palette, time: f32| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                palette.draw(ctx, &registry, &[], 1.0, 1.0, time, true, true, AnimationMode::Normal);
            });
            let logo_id = palette.logo.as_ref().unwrap().id();
            let mut bounds = Rect::NOTHING;
            for shape in ctx.tessellate(output.shapes, output.pixels_per_point) {
                if let egui::epaint::Primitive::Mesh(mesh) = shape.primitive
                    && mesh.texture_id == logo_id
                {
                    bounds = bounds.union(mesh.calc_bounds());
                }
            }
            bounds
        };

        let resting = logo_bounds(&mut palette, 0.0);
        assert_eq!(resting.center(), pos2(40.0, 34.0));
        assert_eq!(resting.size(), Vec2::splat(28.0));
        palette.query.push('x');
        let floating = logo_bounds(&mut palette, 0.65);
        assert_eq!(floating.center().x, resting.center().x);
        assert!(floating.center().y > resting.center().y);
        assert!(floating.bottom() < 60.0); // The search field starts at y = 60.
    }

    #[test]
    fn escape_retains_draft_and_completion_clears_attachments() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette { query: "draft".into(), ..Default::default() };
        palette.set_attachment(&ctx, Attachment::Text("source".into()));
        let _ = ctx.run(egui::RawInput {
            events: vec![key(Key::Escape)],
            ..Default::default()
        }, |ctx| {
            assert!(matches!(crate::ui::window_keys(ctx), Some(Action::Hide)));
            palette.draw(ctx, &registry, &[], 1.0, 1.0, 0.0, false, false, AnimationMode::Reduced);
        });
        palette.select_query_on_open();
        palette.prefill_clipboard(&ctx, || panic!("must preserve draft"));
        assert_eq!(palette.query, "draft");
        assert!(palette.commands.has_text_attachment());
        palette.finish_command(&registry, &ctx);
        assert!(palette.query.is_empty());
        assert!(palette.commands.attachments().is_empty());
        assert!(!palette.select_query);
    }

    #[test]
    fn navigation_and_prefix_completion_work_before_the_first_visible_row() {
        let registry = Registry::default();
        let apps = ["Code A", "Code B"].map(|name| {
            IndexedApp::new(name.to_owned(), format!("{name}.lnk").into())
        });
        for (query, events, expected) in [
            ("Code", vec![key(Key::ArrowDown), key(Key::Enter)], Some(&apps[1].target)),
            ("", vec![egui::Event::Text("Code".into()), key(Key::ArrowDown), key(Key::Enter)], Some(&apps[1].target)),
            ("", vec![egui::Event::Text("Code".into()), key(Key::Tab), key(Key::Enter)], Some(&apps[1].target)),
            ("/search", vec![key(Key::Enter)], None),
        ] {
            let ctx = Context::default();
            let mut palette = Palette { query: query.into(), ..Default::default() };
            let mut action = None;
            let _ = ctx.run(egui::RawInput { events, ..Default::default() }, |ctx| {
                action = palette.draw(ctx, &registry, &apps, 0., 0., 0., true, true, AnimationMode::Normal);
            });
            assert!(palette.is_focused(&ctx), "lost focus for {:?}", palette.query);
            if let Some(target) = expected {
                assert!(matches!(action, Some(Action::OpenIndexedApp(ref app, _)) if app == target),
                    "expected {target:?} for {:?}", palette.query);
            } else {
                assert!(action.is_none());
                assert_eq!(palette.query, "/search ");
            }
        }
    }

    #[test]
    fn enter_in_the_last_typing_frame_never_dispatches_the_previous_match() {
        let registry = Registry::default();
        let apps = ["Code", "Code Editor"].map(|name| {
            IndexedApp::new(name.to_owned(), format!("{name}.lnk").into())
        });
        for (before, text, expected) in [
            ("", "Code", Some(&apps[0].target)),
            ("Code", " Editor", Some(&apps[1].target)),
            ("Code", "zzz", None),
        ] {
            let ctx = Context::default();
            let mut palette = Palette { query: before.into(), ..Default::default() };
            // No warm-up frame: a hotkey and the first characters can arrive together.
            let input = egui::RawInput {
                events: vec![egui::Event::Text(text.into()), key(Key::Enter)],
                ..Default::default()
            };
            let action = app_frame(&ctx, &mut palette, &registry, &apps, input);
            assert_eq!(palette.query, format!("{before}{text}"));
            match expected {
                Some(target) => assert!(matches!(action, Some(Action::OpenIndexedApp(ref app, _)) if app == target)),
                None => assert!(action.is_none()),
            }
        }
    }

    #[test]
    fn held_enter_does_not_dispatch_again() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette { query: "/search test".into(), ..Default::default() };
        for first in [true, false] {
            let _ = ctx.run(egui::RawInput {
                events: vec![key(Key::Enter)],
                ..Default::default()
            }, |ctx| {
                let action = palette.draw(ctx, &registry, &[], 1.0, 1.0, 0.0, true, true, AnimationMode::Reduced);
                assert_eq!(matches!(action, Some(Action::OpenSearchUrl(_))), first);
            });
        }
    }

    #[test]
    fn settings_search_dispatches_the_shared_entry() {
        let registry = registry();
        for query in ["设置 AURIX", "shezhi", "SHEZHI"] {
            let ctx = Context::default();
            let mut palette = Palette {
                query: query.into(),
                ..Default::default()
            };
            frame(&ctx, &mut palette, &registry, egui::RawInput::default());
            let action = frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![key(Key::Enter)],
                    ..Default::default()
                },
            );
            assert!(matches!(action, Some(Action::OpenSettings)), "{query}");
            assert_eq!(palette.query, query);
        }
    }

    #[test]
    fn capture_commands_match_pinyin_and_dispatch_the_selected_mode() {
        let registry = registry();
        let mut palette = Palette::default();
        for query in ["截图", "jt", "JIETU", "jie", "jie tu", "screenshot"] {
            palette.query = query.into();
            let results = palette.results(&registry, &[]);
            assert!(
                matches!(
                    results[0].action(query),
                    Some(Action::Capture(CaptureMode::Copy))
                ),
                "{query}"
            );
            assert!(
                results.iter().all(|candidate| {
                    !matches!(candidate, Candidate::Capture(CaptureMode::Scroll))
                }),
                "{query}"
            );
        }
        for query in ["jtxf", "jietu xuanfu", "tietu"] {
            palette.query = query.into();
            assert!(matches!(
                palette.results(&registry, &[])[0].action(query),
                Some(Action::Capture(CaptureMode::Pin)),
            ), "{query}");
        }
        for query in [
            "长截图",
            "滚动截图",
            "cjt",
            "chang jietu",
            "gundong jietu",
            "long screenshot",
            "scrolling screenshot",
        ] {
            palette.query = query.into();
            let results = palette.results(&registry, &[]);
            assert!(
                matches!(
                    results[0].action(query),
                    Some(Action::Capture(CaptureMode::Scroll))
                ),
                "{query}"
            );
            assert!(
                results.iter().all(|candidate| {
                    !matches!(candidate, Candidate::Capture(CaptureMode::Copy))
                }),
                "{query}"
            );
        }
        for query in ["截图文字识别", "文字识别", "jtwzsb", "ocr", "jietu wenzi shibie"] {
            palette.query = query.into();
            assert!(matches!(
                palette.results(&registry, &[])[0].action(query),
                Some(Action::Capture(CaptureMode::Ocr)),
            ), "{query}");
        }
        for query in ["截图翻译", "jtfy", "jietu fanyi", "screenshot translate"] {
            palette.query = query.into();
            assert!(matches!(
                palette.results(&registry, &[])[0].action(query),
                Some(Action::Capture(CaptureMode::Translate)),
            ), "{query}");
        }
    }

    #[test]
    fn window_search_switches_the_selected_or_filtered_window() {
        let ctx = Context::default();
        let registry = Registry::default();
        let first = WindowTarget::for_test(1);
        let second = WindowTarget::for_test(2);
        let third = WindowTarget::for_test(3);
        let mut palette = Palette { query: "@".into(), ..Default::default() };
        palette.set_running_windows(vec![
            RunningWindow::new(first, WindowContext::new("合成 Alpha".into(), Some("Editor.exe".into()), None)),
            RunningWindow::new(second, WindowContext::new("合成 Beta".into(), Some("Viewer.exe".into()), None)),
            RunningWindow::new(third, WindowContext::new("新标签页 - Microsoft Edge".into(), Some("msedge.exe".into()), None)),
        ]);
        assert!(palette.window_search_open());
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let navigate = egui::RawInput { events: vec![key(Key::ArrowDown), key(Key::Enter)], ..Default::default() };
        assert!(matches!(frame(&ctx, &mut palette, &registry, navigate), Some(Action::SwitchWindow(target)) if target == second));

        palette.query = "@edge".into();
        let enter = egui::RawInput { events: vec![key(Key::Enter)], ..Default::default() };
        assert!(matches!(frame(&ctx, &mut palette, &registry, enter), Some(Action::SwitchWindow(target)) if target == third));

        palette.query = "@ Editor 合成".into();
        let enter = egui::RawInput { events: vec![key(Key::Enter)], ..Default::default() };
        assert!(matches!(frame(&ctx, &mut palette, &registry, enter), Some(Action::SwitchWindow(target)) if target == first));
    }

    #[test]
    fn window_search_renders_the_window_app_logo_when_available() {
        let ctx = Context::default();
        let registry = Registry::default();
        let explorer = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap()).join("explorer.exe");
        let window = RunningWindow::new(
            WindowTarget::for_test(10),
            WindowContext::new("文件资源管理器".into(), Some(explorer), None),
        );
        let target = window.icon_target.clone().unwrap();
        let mut palette = Palette {
            query: "@".into(),
            ..Default::default()
        };
        palette.set_running_windows(vec![window]);

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                    ..Default::default()
                },
                |ctx| {
                    palette.draw(ctx, &registry, &[], 1.0, 1.0, 0.0, true, true, AnimationMode::Reduced);
                },
            );
            if let Some(texture_id) = palette.app_icons.get(&target) {
                let meshes = ctx.tessellate(output.shapes, output.pixels_per_point);
                assert!(meshes.iter().any(|item| {
                    matches!(&item.primitive, egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture_id)
                }));
                break;
            }
            assert!(std::time::Instant::now() < deadline, "等待窗口应用图标超时");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    fn qr_and_color_picker_dispatch_from_the_command_palette() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette::default();
        for query in ["取色", "qs", "color picker"] {
            palette.query = query.into();
            assert!(matches!(
                palette.results(&registry, &[])[0].action(query),
                Some(Action::Capture(CaptureMode::Color))
            ));
        }
        for (query, command) in [
            ("生成二维码", "command:qrcode/generate"),
            ("/qr https://example.com", "command:qrcode/generate-from-query"),
        ] {
            palette = Palette {
                query: query.into(),
                ..Default::default()
            };
            let Some(Action::RunCommand(id, payload)) =
                palette.results(&registry, &[])[0].action(query)
            else {
                panic!("expected a QR command for {query}");
            };
            assert_eq!(id.usage_key(), command);
            assert!(palette.run_command(&registry, id, payload, &ctx));
            assert!(!palette.commands.has_panel());
            assert!(palette.query.is_empty());
        }
    }

    #[test]
    fn inline_error_resizes_and_dismisses_without_losing_the_draft() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette { query: "json".into(), ..Default::default() };
        let render = |palette: &mut Palette, events| {
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 540.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                assert!(palette.draw(ctx, &registry, &[], 1., 1., 0., true, false, AnimationMode::Reduced).is_none());
            });
        };
        render(&mut palette, vec![]);
        let base = palette.viewport_height();
        palette.commands.feedback = Some(Feedback::CommandError("连接超时".into()));
        render(&mut palette, vec![]);
        let short = palette.viewport_height();
        assert!(short > base && short < base + 80.0);
        palette.commands.feedback = Some(Feedback::CommandError("连接超时\n".repeat(30)));
        render(&mut palette, vec![]);
        assert!(palette.viewport_height() > short);
        assert!(palette.viewport_height() <= base + 104.0);
        assert_eq!(palette.commands.task_height(), 0.0);

        let pos = pos2(532.0, 131.0);
        for pressed in [true, false] {
            render(&mut palette, vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        assert!(palette.commands.feedback.is_none());
        assert!(palette.is_focused(&ctx));
        assert_eq!(palette.query, "json");
        palette.notice("复制失败".into());
        render(&mut palette, vec![egui::Event::Text("x".into())]);
        assert!(palette.commands.feedback.is_none());
        assert!(palette.query.contains('x'));
    }

    #[test]
    fn selecting_json_by_name_prefills_the_command_before_pasting() {
        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette {
            query: "json".into(),
            ..Default::default()
        };
        frame(&ctx, &mut palette, &registry, Default::default());
        let results = palette.results(&registry, &[]);
        let json = results
            .iter()
            .find(|item| item.row().0 == "JSON 格式化")
            .unwrap();
        palette.selected_key = Some(json.key());
        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(action.is_none());
        assert_eq!(palette.query, "/json ");
        assert!(palette.is_focused(&ctx));

        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![egui::Event::Paste(r#"{"a":1}"#.into())],
                ..Default::default()
            },
        );
        assert_eq!(palette.query, r#"/json {"a":1}"#);
    }

    #[test]
    fn slash_lists_utilities_and_search_templates_with_usage_and_prefills_on_enter() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette {
            query: "/".into(),
            ..Default::default()
        };
        let results = palette.results(&registry, &[]);
        assert_eq!(results.len(), 9);
        assert!(results.iter().all(|item| matches!(item, Candidate::SlashGuide(_))));
        assert_eq!(results[0].row().0, "/search   Bing 网页搜索  /search <关键词>");
        assert!(results.iter().any(|item| item.row().0 == "/unit   单位换算  /unit <number> <单位> to <单位>"));
        assert!(results.iter().any(|item| item.row().0 == "/qr   生成二维码  /qr <文字或网址>"));

        palette.query = "/se".into();
        let search_filtered = palette.results(&registry, &[]);
        assert_eq!(search_filtered.len(), 1);
        assert_eq!(search_filtered[0].row().0, "/search   Bing 网页搜索  /search <关键词>");

        palette.query = "/u".into();
        let filtered = palette.results(&registry, &[]);
        assert_eq!(filtered.len(), 2);
        assert!(filtered[0].row().0.contains("/unit"));
        assert!(filtered[1].row().0.contains("/url"));

        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(action.is_none());
        assert_eq!(palette.query, "/unit ");
        assert!(palette.results(&registry, &[]).iter().all(|item| matches!(item, Candidate::SlashGuide(_))));

        palette.query = "/search  当前黄金的价格".into();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(matches!(
            action,
            Some(Action::OpenSearchUrl(url))
                if url == "https://www.bing.com/search?q=%E5%BD%93%E5%89%8D%E9%BB%84%E9%87%91%E7%9A%84%E4%BB%B7%E6%A0%BC"
        ));
        assert_eq!(palette.query, "/search  当前黄金的价格");

        let directory = std::env::temp_dir().join(format!(
            "aurix-slash-templates-fixture-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let config = directory.join("search-templates.json");
        std::fs::write(
            &config,
            r#"[{"prefix":"wiki","label":"中文维基百科","url":"https://zh.wikipedia.org/w/index.php?search={query}"}]"#,
        )
        .unwrap();
        palette.load_search_templates(&directory);
        palette.query = "/wiki".into();
        let web_results = palette.results(&registry, &[]);
        assert_eq!(web_results.len(), 1);
        assert_eq!(web_results[0].row().0, "/wiki   中文维基百科  /wiki <关键词>");

        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Enter)],
                ..Default::default()
            },
        );
        assert_eq!(palette.query, "/wiki ");

        std::fs::remove_file(config).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn empty_and_punctuation_queries_stay_compact_without_executing() {
        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        for query in ["", "   ", "！?"] {
            palette.query = query.into();
            assert!(palette.results(&registry, &[]).is_empty(), "{query}");
            assert!(
                frame(
                    &ctx,
                    &mut palette,
                    &registry,
                    egui::RawInput {
                        events: vec![key(Key::Enter)],
                        ..Default::default()
                    }
                )
                .is_none(),
                "{query}"
            );
            let expected = COMPACT_HEIGHT + 20.0;
            assert_eq!(palette.viewport_height(), expected, "{query}");
        }
    }

    #[test]
    fn qrcode_command_appears_for_text_and_opens_a_detached_panel() {
        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());

        let qr_id = registry.command_id("qrcode", "generate-from-text");
        palette.query = "https://example.com".into();
        let results = palette.results(&registry, &[]);
        assert_eq!(
            results
                .iter()
                .map(|result| result.row().0)
                .collect::<Vec<_>>(),
            ["生成二维码", "翻译"]
        );
        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(
            matches!(action, Some(Action::RunCommand(id, payload)) if id == qr_id && payload == "https://example.com")
        );

        for query in ["123", "192.168.1.1", "https://example.com"] {
            palette.query = query.into();
            if query != "https://example.com" {
                let results = palette.results(&registry, &[]);
                assert!(matches!(
                    results.as_slice(),
                    [Candidate::Command(command)] if command.id == qr_id && command.title == "生成二维码"
                ));
                let action = frame(
                    &ctx,
                    &mut palette,
                    &registry,
                    egui::RawInput {
                        events: vec![key(Key::Enter)],
                        ..Default::default()
                    },
                );
                assert!(
                    matches!(action, Some(Action::RunCommand(id, payload)) if id == qr_id && payload == query),
                    "{query}"
                );
            }
            assert!(palette.run_command(&registry, qr_id.clone(), query.into(), &ctx));
            assert!(!palette.commands.has_panel(), "{query}");
            assert!(palette.query.is_empty(), "{query}");
        }
    }

    #[test]
    fn mixed_navigation_keeps_focus_without_requesting_it_every_frame() {
        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        palette.query = "https://example.com".into();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        for (events, expected) in [
            (vec![], 0),
            (vec![key(Key::ArrowDown)], 1),
            (vec![key(Key::Tab)], 0),
            (vec![key(Key::ArrowUp)], 1),
            (vec![key(Key::ArrowDown)], 0),
        ] {
            let input = egui::RawInput {
                events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                palette.accept_input(ctx, Vec::new());
                palette.draw(ctx, &registry, &[], 1.0, 1.0, 0.0, true, false, AnimationMode::Reduced);
            });
            assert_eq!(palette.selected, expected);
            assert!(palette.is_focused(&ctx));
        }
    }

    #[test]
    fn tab_and_shift_tab_switch_commands_while_keeping_input_focus() {
        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());

        let tr_id = registry.command_id("translation", "translate");
        let qr_id = registry.command_id("qrcode", "generate-from-text");
        palette.query = "https://example.com".into();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        assert_eq!(palette.selected, 0);

        let shift_tab = egui::Event::Key {
            key: Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::SHIFT,
        };

        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Tab)],
                ..Default::default()
            },
        );
        assert_eq!(palette.selected, 1);
        assert!(ctx.memory(|memory| memory.has_focus(Id::new(SEARCH_INPUT_ID))));

        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![shift_tab.clone()],
                ..Default::default()
            },
        );
        assert_eq!(palette.selected, 0);
        assert!(ctx.memory(|memory| memory.has_focus(Id::new(SEARCH_INPUT_ID))));

        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Tab), key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(
            matches!(action, Some(Action::RunCommand(id, payload)) if id == tr_id && payload == "https://example.com")
        );

        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![shift_tab.clone(), key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(
            matches!(action, Some(Action::RunCommand(id, payload)) if id == qr_id && payload == "https://example.com")
        );

        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Tab), shift_tab, key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(
            matches!(action, Some(Action::RunCommand(id, payload)) if id == qr_id && payload == "https://example.com")
        );
    }

    #[test]
    fn embedded_translation_fits_inside_the_island_with_bottom_padding() {
        let registry = registry();
        for query in ["hello world".to_owned(), "字".repeat(100)] {
            let ctx = Context::default();
            let mut palette = Palette::default();
            frame(&ctx, &mut palette, &registry, egui::RawInput::default());
            assert!(!palette.run_command(
                &registry,
                registry.command_id("translation", "translate"),
                query,
                &ctx,
            ));
            assert!(palette.commands.has_panel());

            let task_top = 10.0 + COMPACT_HEIGHT;
            let mut output = egui::FullOutput::default();
            for _ in 0..2 {
                output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 520.0))),
                        ..Default::default()
                    },
                    |ctx| {
                        palette.accept_input(ctx, Vec::new());
                        palette.draw(ctx, &registry, &[], 1.0, 1.0, 0.0, true, true, AnimationMode::Reduced);
                    },
                );
            }

            let task_bottom = task_top + palette.commands.task_height();
            let island_bottom = task_bottom + PANEL_BOTTOM_PADDING;
            assert_eq!(palette.viewport_height(), (island_bottom + 10.0).ceil());

            for clipped in &output.shapes {
                let bounds = clipped.shape.visual_bounding_rect();
                if bounds.is_positive() && bounds.top() >= task_top - 2.0 {
                    assert!(
                        bounds.bottom() <= task_bottom + 0.5,
                        "panel shape overflowed bottom: bounds={bounds:?}, task_bottom={task_bottom}"
                    );
                }
            }
        }
    }

    #[test]
    fn translation_uses_the_original_query_only_when_invoked() {
        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());

        for query in [
            "See YOU tomorrow!",
            "明天见！",
            "明天见，Alex！",
            "明日会いましょう",
            "안녕하세요",
            "До завтра!",
            "إلى الغد!",
            "été",
        ] {
            assert!(
                frame(
                    &ctx,
                    &mut palette,
                    &registry,
                    egui::RawInput {
                        events: vec![egui::Event::Text(query.into())],
                        ..Default::default()
                    },
                )
                .is_none()
            );
            assert_eq!(palette.commands.task_height(), 0.0);
            let results = palette.results(&registry, &[]);
            assert_eq!(
                results
                    .iter()
                    .map(|result| result.row().0)
                    .collect::<Vec<_>>(),
                ["生成二维码", "翻译"]
            );
            let action = frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![key(Key::ArrowDown), key(Key::Enter)],
                    ..Default::default()
                },
            );
            let Some(Action::RunCommand(id, original)) = action else {
                panic!("expected translation");
            };
            assert_eq!(original, query);
            assert_eq!(palette.query, query);
            palette.run_command(&registry, id, original, &ctx);
            assert!(palette.commands.query_editor().is_some());
            palette.commands.dismiss_editor();
            palette.query.clear();
            palette.usage.clear_commands().unwrap();
        }
    }

    #[test]
    #[ignore = "requires the Python runtime described in README"]
    fn active_translation_copies_only_after_the_current_input_is_translated() {
        use crate::plugins::python::TaskFiles;
        use std::{thread, time::{Duration, Instant}};

        let fixture = TaskFiles::with_translation_echo();
        let (registry, diagnostics) = Registry::load(fixture.path());
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
        let ctx = Context::default();
        let mut palette = Palette::default();
        let id = registry.command_id("translation", "translate");
        palette.run_command(&registry, id, "Original".into(), &ctx);
        let wait_for_translation = |palette: &mut Palette| {
            let deadline = Instant::now() + Duration::from_secs(8);
            while !palette.commands.can_submit() {
                let _ = frame(&ctx, palette, &registry, egui::RawInput::default());
                assert!(Instant::now() < deadline, "translation did not complete");
                thread::sleep(Duration::from_millis(10));
            }
        };
        wait_for_translation(&mut palette);
        let input = |events| egui::RawInput { events, ..Default::default() };
        assert!(frame(&ctx, &mut palette, &registry, input(vec![
            egui::Event::Text("!".into()), key(Key::Enter),
        ])).is_none());
        assert!(!palette.commands.can_submit());
        let expected = format!("echo:{}", palette.query);
        wait_for_translation(&mut palette);
        assert!(matches!(
            frame(&ctx, &mut palette, &registry, input(vec![key(Key::Enter)])),
            Some(Action::CopyCommandResult(None, text)) if text == expected
        ));
        assert!(palette.commands.has_panel());
        assert!(!palette.query.is_empty());
        assert!(!palette.copied(&registry, None, Err(arboard::Error::ClipboardOccupied)));
        assert!(palette.commands.can_submit());
        assert!(matches!(
            frame(&ctx, &mut palette, &registry, input(vec![key(Key::Enter)])),
            Some(Action::CopyCommandResult(None, text)) if text == expected
        ));
        palette.finish_command(&registry, &ctx);
        assert!(!palette.commands.has_panel());
        assert!(palette.query.is_empty());
    }

    #[test]
    #[ignore = "requires the Python runtime described in README"]
    fn calculator_keeps_formula_until_copy_succeeds() {
        use std::{
            thread,
            time::{Duration, Instant},
        };

        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let wait_for_preview = |palette: &mut Palette, expected: &str| {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                frame(&ctx, palette, &registry, egui::RawInput::default());
                if let Some(candidate @ Candidate::Responsive(..)) = palette.results(&registry, &[]).first() {
                    assert_eq!(candidate.row().0, expected);
                    break;
                }
                assert!(Instant::now() < deadline, "calculator preview timed out");
                thread::sleep(Duration::from_millis(10));
            }
        };

        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![egui::Event::Text("1+2".into())],
                ..Default::default()
            },
        );
        assert_eq!(palette.query, "1+2");
        wait_for_preview(&mut palette, "3");

        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![egui::Event::Text("0".into())],
                ..Default::default()
            },
        );
        assert_eq!(palette.query, "1+20");
        assert!(
            frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![key(Key::Enter)],
                    ..Default::default()
                }
            )
            .is_none(),
            "previous preview must not be selectable after the formula changes"
        );
        wait_for_preview(&mut palette, "21");
        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(matches!(action, Some(Action::CopyCommandResult(Some(_), text)) if text == "21"));
        assert_eq!(palette.query, "1+20");
        palette.finish_command(&registry, &ctx);
        assert!(palette.query.is_empty());
        assert!(palette.results(&registry, &[]).is_empty());
    }

    #[test]
    #[ignore = "requires the Python runtime described in README"]
    fn utility_previews_copy_current_results_or_show_actionable_errors() {
        use std::time::{Duration, Instant};

        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        let cases = [
            ("/unit 10 km to m", Ok("10000 m")),
            ("/unit 32 f to c", Ok("0 c")),
            ("/base -ff 16 to 2", Ok("-11111111")),
            ("/ts 1700000000", Ok("2023-11-14T22:13:20Z")),
            ("/tsms 2023-11-14T22:13:20.001Z", Ok("1700000000001")),
            ("/B64 encode AURIX", Ok("QVVSSVg=")),
            ("/b64 decode IA==", Ok(" ")),
            ("/url encode 搜索 &+", Ok("%E6%90%9C%E7%B4%A2%20%26%2B")),
            ("/url decode %E6%90%9C%E7%B4%A2%20%26%2B", Ok("搜索 &+")),
            (
                r#"/json {"n":123.4567890123456789,"n":[1,{}]}"#,
                Ok("{\n  \"n\": 123.4567890123456789,\n  \"n\": [\n    1,\n    {}\n  ]\n}"),
            ),
            (
                "/color #abc",
                Ok("#AABBCC  ·  rgb(170, 187, 204)  ·  hsl(210, 25.0%, 73.3%)"),
            ),
            ("/json {,}", Err("JSON 格式无效")),
            (r#"/json {name:123}"#, Err("第 1 行第 2 列")),
            ("/json {\n  \"a\" 1}", Err("第 2 行第 7 列")),
        ];
        for (query, expected) in cases {
            palette.query = query.into();
            let deadline = Instant::now() + Duration::from_secs(5);
            let (id, preview) = loop {
                frame(&ctx, &mut palette, &registry, egui::RawInput::default());
                let candidates = palette.results(&registry, &[]);
                if let Some(Candidate::Responsive(command, preview)) = candidates.first() {
                    break (command.id.clone(), preview.clone());
                }
                assert!(
                    candidates.is_empty(),
                    "转换等待期间不应触发其他命令：{query}"
                );
                assert!(Instant::now() < deadline, "等待转换预览超时：{query}");
                std::thread::sleep(Duration::from_millis(10));
            };
            let action = frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![key(Key::Enter)],
                    ..Default::default()
                },
            );
            match expected {
                Ok(expected) => {
                    assert_eq!(preview.as_deref(), Ok(expected), "{query}");
                    assert!(
                        matches!(action, Some(Action::CopyCommandResult(Some(selected), text)) if selected == id && text == expected),
                        "{query}"
                    );
                    if query.starts_with("/color ") {
                        assert_eq!(
                            responsive::preview_color(registry.preview_kind(&id), expected),
                            Some(Color32::from_rgb(170, 187, 204))
                        );
                    }
                }
                Err(message) => {
                    assert!(preview.unwrap_err().contains(message), "{query}");
                    assert!(action.is_none());
                    let results = palette.results(&registry, &[]);
                    let (title, detail, icon, label, tint) = results[0].row();
                    assert_eq!((title, label, tint), ("JSON 格式化", "预览失败", CORAL));
                    assert!(detail.contains(message));
                    assert!(matches!(icon, Icon::Alert));
                    assert!(palette.commands.feedback.is_none());
                }
            }
            assert_eq!(palette.query, query);
        }
        assert!(
            registry
                .matching("/unitary", &[], None)
                .iter()
                .all(|command| command.keyword.is_none())
        );
        assert!(
            registry
                .matching("/unit", &[], None)
                .iter()
                .any(|command| command.keyword.is_some())
        );
    }

    #[test]
    fn enter_dispatches_a_configured_search_template_with_one_encoded_keyword() {
        let directory = std::env::temp_dir().join(format!(
            "aurix-search-templates-fixture-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let config = directory.join("search-templates.json");
        std::fs::write(&config, r#"[
            {"prefix":"KB","label":"合成站点","url":"https://search.example.test/find?type=docs&q={query}"}
        ]"#).unwrap();
        let ctx = Context::default();
        let registry = registry();
        let keyword = "合成 &lang=中文+#/搜索";
        let mut palette = Palette {
            query: format!("/kb {keyword}"),
            ..Default::default()
        };
        palette.load_search_templates(&directory);

        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let candidates = palette.results(&registry, &[]);
        assert_eq!(
            candidates[0].row().0,
            format!("在 合成站点 搜索「{keyword}」")
        );
        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Enter)],
                ..Default::default()
            },
        );
        let Some(Action::OpenSearchUrl(url)) = action else {
            panic!("回车应执行配置中的网页搜索模板");
        };
        let url = url::Url::parse(&url).unwrap();
        assert_eq!(url.host_str(), Some("search.example.test"));
        assert_eq!(url.path(), "/find");
        assert_eq!(
            url.query_pairs().into_owned().collect::<Vec<_>>(),
            [("type".into(), "docs".into()), ("q".into(), keyword.into())]
        );
        assert!(url.fragment().is_none());
        assert_eq!(palette.query, format!("/kb {keyword}"));

        std::fs::remove_file(config).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn ranked_apps_are_reused_only_for_the_current_index_and_query() {
        let registry = Registry::default();
        let mut p = Palette { query: "Code".into(), ..Default::default() };
        let original: Arc<[_]> = Arc::from([IndexedApp::new("Code".into(), "one.lnk".into())]);
        let replacement: Arc<[_]> = Arc::from([IndexedApp::new("Notes".into(), "two.lnk".into())]);
        p.sync_app_snapshot(&original);
        assert_eq!(p.results(&registry, &original)[0].row().0, "Code");
        assert!(p.results(&registry, &replacement).is_empty());
        p.sync_app_snapshot(&replacement);
        assert!(p.ranked_apps.as_ref().unwrap().indices.is_empty());
        p.query = "Notes".into();
        assert_eq!(p.results(&registry, &replacement)[0].row().0, "Notes");
        p.sync_app_snapshot(&replacement);
        p.record_app_launch(&replacement[0].target);
        assert!(p.ranked_apps.is_none());
    }

    #[test]
    fn app_search_ranks_names_and_dispatches_the_selected_shortcut() {
        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        let apps = [
            IndexedApp::new("Visual Studio Code".into(), PathBuf::from("VS Code.lnk")),
            IndexedApp::new("Code Editor".into(), PathBuf::from("Code Editor.lnk")),
            IndexedApp::new("Code".into(), PathBuf::from("Code.lnk")),
        ];
        app_frame(
            &ctx,
            &mut palette,
            &registry,
            &apps,
            egui::RawInput::default(),
        );
        assert!(
            app_frame(
                &ctx,
                &mut palette,
                &registry,
                &apps,
                egui::RawInput {
                    events: vec![egui::Event::Text("CODE".into())],
                    ..Default::default()
                }
            )
            .is_none()
        );
        let results = palette.results(&registry, &apps);
        assert_eq!(
            results
                .iter()
                .map(|result| result.row().0)
                .collect::<Vec<_>>(),
            [
                "Code",
                "Code Editor",
                "Visual Studio Code",
                "生成二维码",
                "翻译",
                "生成二维码"
            ]
        );
        let action = app_frame(
            &ctx,
            &mut palette,
            &registry,
            &apps,
            egui::RawInput {
                events: vec![key(Key::ArrowDown), key(Key::Enter)],
                ..Default::default()
            },
        );
        assert!(
            matches!(action, Some(Action::OpenIndexedApp(target, _)) if target == apps[1].target)
        );
        assert_eq!(palette.query, "CODE");
    }

    #[test]
    fn palette_prefers_used_commands_with_similar_text_matches() {
        let directory =
            std::env::temp_dir().join(format!("aurix-ranking-fixture-{}", std::process::id()));
        let plugin = directory.join("fixture");
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::write(plugin.join("main.py"), "").unwrap();
        let commands: Vec<_> = [
            ("exact", "fixture"),
            ("unused", "Fixture Alpha"),
            ("recent", "Fixture Beta"),
            ("frequent", "Fixture Gamma"),
        ]
        .into_iter()
        .map(|(id, title)| {
            serde_json::json!({
                "id": id, "title": title,

            })
        })
        .collect();
        let manifest = serde_json::json!({
            "name":"Example","version":"1.0.0", "id": "fixture", "backend":{"runtime": "python",
            "entry": "main.py"}, "commands": commands,
        });
        std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
        let (registry, errors) = Registry::load(&directory);
        assert!(errors.is_empty(), "{errors:?}");

        let mut palette = Palette {
            query: "fixture".into(),
            ..Default::default()
        };
        palette.record_command_use(&registry.command_id("fixture", "recent"), None);
        for _ in 0..4 {
            palette.record_command_use(&registry.command_id("fixture", "frequent"), None);
        }
        let results = palette.results(&registry, &[]);
        assert_eq!(
            results.iter().map(|item| item.row().0).collect::<Vec<_>>(),
            ["fixture", "Fixture Gamma", "Fixture Beta", "Fixture Alpha",]
        );
        std::fs::remove_file(plugin.join("plugin.json")).unwrap();
        std::fs::remove_file(plugin.join("main.py")).unwrap();
        std::fs::remove_dir(plugin).unwrap();
        std::fs::remove_dir(directory).unwrap();
    }

    #[test]
    fn wheel_browses_all_twelve_results_and_keyboard_selects_a_visible_row() {
        let ctx = Context::default();
        let registry = Registry::default();
        let mut palette = Palette {
            query: "fixture".into(),
            ..Default::default()
        };
        let apps: Vec<_> = (1..=12)
            .map(|index| {
                IndexedApp::new(
                    format!("fixture {index:02}"),
                    PathBuf::from(format!("fixture-{index}.lnk")),
                )
            })
            .collect();
        let draw = |palette: &mut Palette, apps: &[IndexedApp], events| {
            let mut action = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    action = palette.draw(ctx, &registry, apps, 1.0, 1.0, 0.0, true, true, AnimationMode::Reduced);
                },
            );
            let labels: Vec<_> = output
                .shapes
                .into_iter()
                .filter_map(|shape| match shape.shape {
                    egui::Shape::Text(text) => Some(text.galley.job.text.clone()),
                    _ => None,
                })
                .collect();
            (labels, action)
        };
        let (labels, _) = draw(&mut palette, &apps[..4], Vec::new());
        assert!(labels.iter().any(|label| label == "fixture 04"));
        assert!(labels.iter().any(|label| label == "1 / 4"));

        for index in 0..13 {
            let events = if index == 0 {
                vec![egui::Event::PointerMoved(pos2(120.0, 140.0))]
            } else {
                vec![egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Line,
                    delta: vec2(0.0, -1.0),
                    modifiers: Modifiers::NONE,
                }]
            };
            let (labels, _) = draw(&mut palette, &apps, events);
            let expected = index.min(11);
            assert_eq!(palette.selected, expected);
            assert!(
                (palette.first_visible..palette.first_visible + VISIBLE_RESULTS)
                    .contains(&expected)
            );
            assert!(labels.contains(&format!("fixture {:02}", expected + 1)));
            assert!(labels.contains(&format!("{} / 12", expected + 1)));
        }
        let (_, action) = draw(
            &mut palette,
            &apps,
            vec![key(Key::ArrowUp), key(Key::Enter)],
        );
        assert!(
            matches!(action, Some(Action::OpenIndexedApp(target, _)) if target == apps[10].target)
        );
    }

    #[test]
    fn ime_commit_and_composition_keys_do_not_run_a_plugin_command() {
        let registry = registry();
        let mut palette = Palette {
            query: "你好".into(),
            ..Default::default()
        };
        let ctx = Context::default();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        for events in [
            vec![
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Preedit("zhong".into())),
                key(Key::ArrowDown),
            ],
            vec![key(Key::Enter)],
            vec![
                key(Key::Enter),
                egui::Event::Ime(egui::ImeEvent::Commit("中".into())),
                egui::Event::Ime(egui::ImeEvent::Disabled),
            ],
        ] {
            assert!(
                frame(
                    &ctx,
                    &mut palette,
                    &registry,
                    egui::RawInput {
                        events,
                        ..Default::default()
                    }
                )
                .is_none()
            );
        }
        let committed_query = palette.query.clone();
        assert!(matches!(
            frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![key(Key::Enter)],
                    ..Default::default()
                }
            ),
            Some(Action::RunCommand(id, query)) if registry.frontend(&id).is_some() && query == committed_query
        ));
    }

    #[test]
    fn image_attachment_offers_actions_for_the_existing_image() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette::default();
        palette.set_attachment(
            &ctx,
            Attachment::Image(std::sync::Arc::new(image::RgbaImage::new(2, 2))),
        );

        let results = palette.results(&registry, &[]);
        assert!(results.len() >= ImageAction::ALL.len());
        for (candidate, expected) in results.iter().zip(ImageAction::ALL) {
            assert!(
                matches!(candidate.action(""), Some(Action::Image(action)) if action == expected)
            );
        }
        assert!(results.iter().all(|candidate| !matches!(candidate, Candidate::Capture(_))));

        palette.set_attachment(&ctx, Attachment::File(PathBuf::from("截图.png")));
        assert!(palette.attached_image().is_none());
        assert!(
            palette
                .results(&registry, &[])
                .iter()
                .all(|candidate| !matches!(candidate, Candidate::Image(_)))
        );
    }

    #[test]
    fn clipboard_prefill_leaves_an_existing_query_or_attachment_alone() {
        let ctx = Context::default();
        let mut palette = Palette::default();
        palette.query = "existing".into();
        palette.prefill_clipboard(&ctx, || panic!("clipboard read with an existing query"));
        assert_eq!(palette.query, "existing");

        palette.query.clear();
        palette.prefill_clipboard(&ctx, || Some(Attachment::File("example.pdf".into())));
        assert_eq!(palette.commands.attachments().len(), 1);
        palette.prefill_clipboard(&ctx, || {
            panic!("clipboard read with an existing attachment")
        });
    }

    #[test]
    fn clipboard_text_uses_attachment_search_and_is_consumed_by_translation() {
        let registry = registry();
        for (source, detached) in [
            ("  first  ".into(), false),
            ("  first\r\nsecond  ".into(), true),
            ("字".repeat(101), true),
        ] {
            let ctx = Context::default();
            let mut palette = Palette::default();
            palette.prefill_clipboard(&ctx, || Some(Attachment::Text(source.clone())));
            assert!(palette.query.is_empty());
            assert_eq!(palette.commands.chips()[0].detail, source);
            assert_eq!(
                palette
                    .results(&registry, &[])
                    .iter()
                    .map(|result| result.row().0)
                    .collect::<Vec<_>>(),
                if crate::files::english(&source) {
                    vec!["搜索", "生成二维码", "翻译"]
                } else {
                    vec!["生成二维码", "翻译"]
                }
            );
            palette.query = "@edge".into();
            assert!(!palette.window_search_open());
            for filter in ["翻译", "fy", "fanyi"] {
                palette.query = filter.into();
                assert_eq!(
                    palette
                        .results(&registry, &[])
                        .iter()
                        .map(|result| result.row().0)
                        .collect::<Vec<_>>(),
                    ["翻译"],
                    "{filter}"
                );
            }
            palette.query = "翻译".into();
            let Some(Action::RunCommand(id, query)) = palette.results(&registry, &[])[0].action(&palette.query) else {
                panic!("expected a text attachment translation command");
            };
            assert_eq!(id, registry.command_id("translation", "translate-clipboard"));
            assert_eq!(palette.run_command(&registry, id, query, &ctx), detached);
            assert!(palette.commands.attachments().is_empty());
            if detached {
                assert!(palette.query.is_empty());
            } else {
                assert_eq!(palette.query, source);
            }
        }

        let ctx = Context::default();
        let mut palette = Palette::default();
        palette.prefill_clipboard(&ctx, || {
            Some(Attachment::Text("https://example.com".into()))
        });
        let results = palette.results(&registry, &[]);
        assert_eq!(
            results
                .iter()
                .map(|result| result.row().0)
                .collect::<Vec<_>>(),
            ["打开", "二维码"]
        );
        let Some(Action::RunCommand(id, query)) = results[1].action(&palette.query) else {
            panic!("expected a text attachment qrcode command");
        };
        assert_eq!(id, registry.command_id("qrcode", "generate-clipboard"));
        assert!(palette.run_command(&registry, id, query, &ctx));
        assert!(palette.commands.attachments().is_empty());
        assert!(palette.query.is_empty());
    }

    #[test]
    fn dropping_a_pdf_keeps_the_attachment_and_query_without_showing_a_command() {
        let registry = registry();
        let ctx = Context::default();
        for query in ["", "保留原始输入"] {
            let mut palette = Palette {
                query: query.into(),
                ..Default::default()
            };
            let action = frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    dropped_files: vec![pdf()],
                    events: vec![key(Key::Enter)],
                    ..Default::default()
                },
            );
            assert!(action.is_none());
            assert!(palette.results(&registry, &[]).is_empty());
            assert_eq!(palette.commands.attachments().len(), 1);
            assert_eq!(palette.query, query);
        }
    }

    #[test]
    fn input_is_focused_and_accepts_text_during_unfold() {
        let registry = Registry::default();
        let mut palette = Palette::default();
        let ctx = Context::default();
        for (morph, focus, events) in [
            (0.0, true, vec![]),
            (0.5, false, vec![egui::Event::Text("提取正文".into())]),
        ] {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    palette.draw(ctx, &registry, &[], 1.0, morph, 0.0, true, focus, AnimationMode::Normal);
                },
            );
            assert!(palette.is_focused(&ctx));
        }
        assert_eq!(palette.query, "提取正文");
    }

    #[test]
    fn focused_search_caret_keeps_blinking_when_header_animation_stops() {
        use AnimationMode::{Normal, PowerSaving, Reduced};
        use std::time::Duration;

        let ctx = Context::default();
        let registry = Registry::default();
        let mut palette = Palette::default();
        let caret = ctx.style().visuals.text_cursor.stroke;
        let mut frame = |time, mode, focused| {
            let input = egui::RawInput {
                time: Some(time),
                focused,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                ..Default::default()
            };
            let output = ctx.run(input, |ctx| {
                palette.draw(ctx, &registry, &[], 1.0, 1.0, 0.0, true, time == 0.0, mode);
            });
            if focused {
                assert!(palette.is_focused(&ctx));
            }
            let visible = output.shapes.iter().any(|s| {
                matches!(s.shape, egui::Shape::LineSegment { stroke, .. } if stroke == caret)
            });
            let delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
            (visible, delay)
        };
        frame(0.0, Normal, true);
        frame(0.01, Normal, true);
        assert!(frame(2.25, Normal, true).0);
        let (visible, delay) = frame(2.75, Normal, true);
        assert!(!visible);
        assert!(delay > crate::IDLE_REPAINT && delay <= Duration::from_millis(500));
        assert!(frame(3.25, Normal, true).0);
        assert_eq!(frame(3.75, PowerSaving, true), (true, Duration::MAX));
        assert_eq!(frame(4.75, Reduced, true), (true, Duration::MAX));
        assert_eq!(frame(5.25, Normal, false), (false, Duration::MAX));
    }

    #[test]
    fn reopening_selects_existing_input_once_before_text_editing() {
        let ctx = Context::default();
        let registry = Registry::default();
        let mut palette = Palette {
            query: "旧内容 A🙂".into(),
            ..Palette::default()
        };
        palette.select_query_on_open();
        for (text, expected) in [("新", "新"), ("词", "新词")] {
            frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![egui::Event::Text(text.into())],
                    ..Default::default()
                },
            );
            assert_eq!(palette.query, expected);
        }
    }

    #[test]
    fn inline_attachment_chip_renders_and_backspace_removes_it() {
        let registry = registry();
        let mut palette = Palette::default();
        let ctx = Context::default();
        // Dropping multiple files only attaches one file
        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                dropped_files: vec![pdf(), pdf()],
                ..Default::default()
            },
        );
        let chips = palette.commands.chips();
        assert_eq!(chips.len(), 1);
        assert_eq!(chips[0].caption, "报告.PdF");

        // Backspace with empty query pops the attachment
        assert!(palette.query.is_empty());
        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(Key::Backspace)],
                ..Default::default()
            },
        );
        assert_eq!(palette.commands.chips().len(), 0);
    }

    #[test]
    fn attaching_a_second_file_replaces_the_previous_attachment() {
        let ctx = Context::default();
        let registry = Registry::default();
        let mut palette = Palette::default();
        let mut second = pdf();
        second.path.as_mut().unwrap().set_file_name("two.pdf");
        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                dropped_files: vec![pdf()],
                ..Default::default()
            },
        );
        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                dropped_files: vec![second],
                ..Default::default()
            },
        );
        let captions = palette
            .commands
            .chips()
            .into_iter()
            .map(|chip| chip.caption)
            .collect::<Vec<_>>();
        assert_eq!(captions, ["two.pdf"]);
        assert!(palette.commands.feedback.is_none());
        assert_eq!(palette.commands.attachments().len(), 1);
    }

    #[test]
    fn attachment_without_matching_candidate_stays_compact_without_empty_card() {
        let registry = registry();
        let mut palette = Palette::default();
        let ctx = Context::default();

        let txt_file = egui::DroppedFile {
            path: Some(std::path::PathBuf::from(r"D:\notes\details.txt")),
            ..Default::default()
        };
        frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                dropped_files: vec![txt_file],
                ..Default::default()
            },
        );

        assert_eq!(palette.commands.chips().len(), 1);
        assert!(palette.results(&registry, &[]).is_empty());
        let expected_viewport = COMPACT_HEIGHT + 20.0;
        assert_eq!(palette.viewport_height(), expected_viewport);
    }

    #[test]
    fn multiline_paste_opens_detached_translation() {
        let registry = registry();
        for source in ["第一行\n第二行", "hello\r\n世界", "one/two\nthree"] {
            let ctx = Context::default();
            let mut palette = Palette::default();
            frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![egui::Event::Paste(source.into())],
                    ..Default::default()
                },
            );
            assert_eq!(palette.commands.chips()[0].detail, source);
            let id = registry.command_id("translation", "translate-clipboard");
            let action = palette
                .results(&registry, &[])
                .iter()
                .filter_map(|row| row.action(&palette.query))
                .find(|action| matches!(action, Action::RunCommand(key, _) if key == &id));
            let Some(Action::RunCommand(id, query)) = action else {
                panic!("missing translation command");
            };
            assert!(palette.run_command(&registry, id, query, &ctx));
        }
    }

    #[test]
    fn multiline_paste_keeps_the_existing_translation_draft() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette::default();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        for event in [
            egui::Event::Text("开头".into()),
            egui::Event::Paste("第一行\n第二行".into()),
        ] {
            frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![event],
                    ..Default::default()
                },
            );
        }
        assert_eq!(palette.query, "开头第一行\n第二行");
        let id = registry.command_id("translation", "translate");
        assert!(palette.run_command(&registry, id, palette.query.clone(), &ctx));
    }

    #[test]
    fn multiline_paste_detaches_an_active_translation() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette::default();
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let id = registry.command_id("translation", "translate");
        assert!(!palette.run_command(&registry, id, "原文".into(), &ctx));
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![egui::Event::Paste("第一行\r\n第二行".into())],
                ..Default::default()
            },
        );
        assert!(palette.query.contains("第一行\r\n第二行"));
        assert!(matches!(action, Some(Action::DetachPanel)));
        assert!(!palette.commands.has_panel());
    }

    #[test]
    fn translation_detaches_only_after_the_committed_input_exceeds_the_limit() {
        let ctx = Context::default();
        let registry = registry();
        let mut palette = Palette::default();
        let source = "字".repeat(100);
        palette.set_attachment(&ctx, Attachment::Text(source.clone()));
        let id = registry.command_id("translation", "translate-clipboard");
        assert!(!palette.run_command(&registry, id, "翻译".into(), &ctx));
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        assert_eq!(palette.query, source);

        for events in [
            vec![
                egui::Event::Ime(egui::ImeEvent::Enabled),
                egui::Event::Ime(egui::ImeEvent::Preedit("zhong".into())),
            ],
            vec![
                egui::Event::Ime(egui::ImeEvent::Commit("中".into())),
                egui::Event::Ime(egui::ImeEvent::Disabled),
            ],
        ] {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            assert!(frame(&ctx, &mut palette, &registry, input).is_none());
            assert!(palette.commands.has_panel());
        }
        let action = frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        assert_eq!(palette.query.chars().count(), 101);
        assert!(matches!(action, Some(Action::DetachPanel)));
        assert_eq!(palette.panel_ids().count(), 1);
    }

    #[test]
    fn manual_paste_recommends_and_preserves_editing() {
        let ctx = Context::default();
        let mut p = Palette::default();
        let r = registry();
        frame(
            &ctx,
            &mut p,
            &r,
            egui::RawInput {
                events: vec![egui::Event::Paste("hello & world".into())],
                ..Default::default()
            },
        );
        let results = p.results(&r, &[]);
        assert_eq!(
            results.iter().map(|c| c.row().0).collect::<Vec<_>>(),
            ["搜索", "生成二维码", "翻译"]
        );
        assert!(
            matches!(results[0].action(""),Some(Action::OpenSearchUrl(url)) if url.contains("hello%20%26%20world"))
        );
        p.remove_attachment();
        p.query = "draft".into();
        frame(
            &ctx,
            &mut p,
            &r,
            egui::RawInput {
                events: vec![egui::Event::Paste("hello".into())],
                ..Default::default()
            },
        );
        assert!(p.commands.attachments().is_empty());
    }
    #[test]
    fn file_context_filters_and_restores_draft() {
        let ctx = Context::default();
        let r = registry();
        let mut p = Palette {
            query: "draft".into(),
            ..Default::default()
        };
        p.receive_file(&ctx, "sample.txt".into());
        assert_eq!(
            p.results(&r, &[])
                .iter()
                .map(|c| c.row().0)
                .collect::<Vec<_>>(),
            ["打开", "打开所在目录", "复制路径", "复制文件"]
        );
        p.query = "复制".into();
        assert_eq!(p.results(&r, &[]).len(), 2);
        assert!(p.cancel_context());
        assert_eq!(p.query, "draft");
        assert!(p.commands.attachments().is_empty());
    }
    #[test]
    fn standalone_tools_preserve_draft_and_attachments() {
        let r = registry();
        let ctx = Context::default();
        let mut p = Palette::default();
        p.set_attachment(&ctx, Attachment::Text("hello".into()));
        p.query = "draft".into();
        assert_eq!(r.tools().len(), 2);
        for key in ["translation/translate", "qrcode/generate"] {
            assert!(p.tool(&r, key, &ctx));
            assert_eq!(p.query, "draft");
            assert_eq!(p.commands.attachments().len(), 1);
            p.commands.check_empty_tool();
        }
        assert!(!p.tool(&r, "translation/translate-clipboard", &ctx));
        assert_eq!(
            r.tool_key(&r.command_id("translation", "translate-clipboard"))
                .as_deref(),
            Some("translation/translate")
        );
    }
}
