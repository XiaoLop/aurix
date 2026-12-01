mod app_icons;
mod commands;
mod responsive;
pub(super) mod translation;

use std::collections::HashMap;

use super::widgets::{Icon, draw_spectrum, icon, kind_badge, label, load_logo, pill_button};
use super::{
    Action, CORAL, CYAN, CaptureMode, DIM, ISLAND_BG, ISLAND_FIELD, ISLAND_SURFACE, MINT, MUTED,
    RIM, RIM_SOFT, TEXT, VIOLET,
};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Id, Key, Modifiers, Painter, Pos2, Rect, Sense, Stroke,
    StrokeKind, UiBuilder, Vec2, pos2, vec2,
};

#[cfg(test)]
use std::path::PathBuf;

use crate::{
    platform::{
        HistoryEntry, IndexedApp, LaunchError, PowerAction, RunningWindow, SearchTarget,
        WindowContext, WindowTarget, matching_apps,
    },
    plugins::{Attachment, Command, CommandId, Registry, Trigger},
};

use app_icons::AppIcons;
use commands::Commands;
use responsive::ResponsiveCommands;
use translation::Translation;

const PILL_WIDTH: f32 = 228.0;
const PILL_HEIGHT: f32 = 44.0;
const FULL_WIDTH: f32 = 556.0;
const COMPACT_HEIGHT: f32 = 110.0;
const FOOTER_HEIGHT: f32 = 40.0;
const ROW_TOP_OFFSET: f32 = 106.0;
const ROW_HEIGHT: f32 = 43.0;
const ROW_STEP: f32 = 48.0;
const VISIBLE_RESULTS: usize = 4;
const SEARCH_INPUT_ID: &str = "palette-search";

#[derive(Hash, PartialEq, Eq)]
enum ResultKey {
    App(SearchTarget, String),
    Command(CommandId),
    Capture(CaptureMode),
    Clipboard(i64),
    EmptyClipboard,
    Window(WindowTarget),
    EmptyWindows,
}

enum Candidate<'a> {
    App(&'a IndexedApp),
    Command(Command<'a>),
    Responsive(Command<'a>, Result<String, String>),
    Capture(CaptureMode),
    Clipboard(&'a HistoryEntry),
    EmptyClipboard,
    Window(&'a RunningWindow),
    EmptyWindows,
}

impl Candidate<'_> {
    fn key(&self) -> ResultKey {
        match self {
            Self::App(app) => ResultKey::App(app.target.clone(), app.name.clone()),
            Self::Command(command) | Self::Responsive(command, _) => {
                ResultKey::Command(command.id.clone())
            }
            Self::Capture(mode) => ResultKey::Capture(*mode),
            Self::Clipboard(entry) => ResultKey::Clipboard(entry.id),
            Self::EmptyClipboard => ResultKey::EmptyClipboard,
            Self::Window(window) => ResultKey::Window(window.target),
            Self::EmptyWindows => ResultKey::EmptyWindows,
        }
    }

    fn has_key(&self, key: &ResultKey) -> bool {
        match (self, key) {
            (Self::App(app), ResultKey::App(target, name)) => {
                &app.target == target && &app.name == name
            }
            (Self::Command(command) | Self::Responsive(command, _), ResultKey::Command(id)) => {
                &command.id == id
            }
            (Self::Capture(mode), ResultKey::Capture(key)) => mode == key,
            (Self::Clipboard(entry), ResultKey::Clipboard(id)) => entry.id == *id,
            (Self::EmptyClipboard, ResultKey::EmptyClipboard) => true,
            (Self::Window(window), ResultKey::Window(target)) => window.target == *target,
            (Self::EmptyWindows, ResultKey::EmptyWindows) => true,
            _ => false,
        }
    }

    fn action(&self, query: &str) -> Option<Action> {
        match self {
            Self::App(app) => Some(Action::OpenIndexedApp(app.target.clone(), app.name.clone())),
            Self::Command(command) => {
                Some(Action::RunCommand(command.id.clone(), query.to_owned()))
            }
            Self::Responsive(_, Ok(text)) => Some(Action::CopyCommandResult(text.clone())),
            Self::Responsive(_, Err(_)) => None,
            Self::Capture(mode) => Some(Action::Capture(*mode)),
            Self::Clipboard(entry) => Some(Action::RestoreClipboard(entry.id)),
            Self::Window(window) => Some(Action::SwitchWindow(window.target)),
            Self::EmptyClipboard | Self::EmptyWindows => None,
        }
    }

    fn row(&self) -> (&str, &str, Icon, &str, Color32) {
        match self {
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
                Icon::Terminal,
                "命令",
                CYAN,
            ),
            Self::Responsive(command, Ok(result)) => {
                (result, result, Icon::Terminal, command.title, CYAN)
            }
            Self::Responsive(command, Err(error)) => {
                (error, error, Icon::Terminal, command.title, CORAL)
            }
            Self::Capture(mode) => (
                mode.title(),
                mode.description(),
                Icon::Computer,
                "命令",
                CYAN,
            ),
            Self::Clipboard(entry) => (
                &entry.title,
                &entry.source,
                Icon::Document,
                if entry.thumbnail.is_some() { "图片" } else { "文本" },
                VIOLET,
            ),
            Self::EmptyClipboard => (
                "没有匹配的剪贴板条目",
                "输入内容或来源应用以搜索",
                Icon::Search,
                "",
                MUTED,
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

#[derive(Default)]
pub struct Palette {
    query: String,
    selected: usize,
    selected_key: Option<ResultKey>,
    composing: bool,
    viewport_height: f32,
    commands: Commands,
    responsive: ResponsiveCommands,
    translation: Translation,
    app_icons: AppIcons,
    clipboard_entries: Vec<HistoryEntry>,
    clipboard_thumbnails: HashMap<i64, egui::TextureHandle>,
    running_windows: Vec<RunningWindow>,
    logo: Option<egui::TextureHandle>,
}

impl Palette {
    pub fn set_window_context(&mut self, window: Option<WindowContext>) {
        self.commands.set_window_context(window);
    }

    pub fn window_search_open(&self) -> bool {
        !self.translation.is_open() && window_query(&self.query).is_some()
    }

    pub fn set_running_windows(&mut self, windows: Vec<RunningWindow>) {
        self.running_windows = windows;
    }

    pub fn clear_window_search(&mut self) {
        self.query.clear();
        self.selected_key = None;
    }

    pub fn show_window_switch_error(&mut self) {
        self.commands.set_notice("无法激活所选窗口，窗口可能已关闭。".into());
    }

    pub fn open_clipboard_history(&mut self) {
        self.translation.close();
        self.query = "clip ".into();
        self.selected_key = None;
    }

    pub fn set_clipboard_history(&mut self, entries: Vec<HistoryEntry>) {
        self.clipboard_thumbnails
            .retain(|id, _| entries.iter().any(|entry| entry.id == *id));
        self.clipboard_entries = entries;
    }

    pub fn finish_clipboard_history(&mut self, notice: Option<String>) {
        if let Some(notice) = notice {
            self.commands.set_notice(notice);
        } else {
            self.query.clear();
            self.selected_key = None;
        }
    }

    pub fn viewport_height(&self) -> f32 {
        self.viewport_height
    }

    pub fn is_focused(&self, ctx: &Context) -> bool {
        ctx.memory(|memory| memory.has_focus(Id::new(SEARCH_INPUT_ID)))
    }

    pub fn accept_input(
        &mut self,
        ctx: &Context,
        clipboard: Vec<Result<Attachment, String>>,
    ) -> bool {
        let mut changed = false;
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
            self.translation.close();
        }
        changed
    }

    pub fn run_command(
        &mut self,
        registry: &Registry,
        id: CommandId,
        query: String,
        ctx: &Context,
    ) {
        if id.is_translation() {
            self.query = query.clone();
            self.translation.open(query);
            ctx.memory_mut(|memory| memory.request_focus(Id::new(SEARCH_INPUT_ID)));
            ctx.request_repaint();
        } else {
            self.commands.start(registry, id, query, ctx);
        }
    }

    pub fn show_app_launch_error(&mut self, name: &str, error: &LaunchError) {
        self.commands
            .set_notice(format!("无法启动 {name}：{}", error.source));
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
        reduce_motion: bool,
    ) -> Option<Action> {
        self.commands.poll();
        self.app_icons.poll(ctx);
        let ime_blocks_navigation = self.ime_blocks_navigation(ctx, enabled);
        let translating = self.translation.is_open();
        let clipboard_query = clipboard_query(&self.query).map(str::to_lowercase);
        let window_query = window_query(&self.query).map(str::to_lowercase);
        self.responsive.update(
            (enabled && !self.composing && !translating
                && clipboard_query.is_none() && window_query.is_none())
                .then_some(self.query.as_str()),
            &self.commands,
            registry,
            ctx,
        );
        let mut action = None;
        let action = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                let bounds = ui.max_rect();

                let results = if translating {
                    Vec::new()
                } else if let Some(query) = &clipboard_query {
                    let matches: Vec<_> = self
                        .clipboard_entries
                        .iter()
                        .filter(|entry| entry.matches(query))
                        .map(Candidate::Clipboard)
                        .collect();
                    if matches.is_empty() {
                        vec![Candidate::EmptyClipboard]
                    } else {
                        matches
                    }
                } else if let Some(query) = &window_query {
                    let matches: Vec<_> = self
                        .running_windows
                        .iter()
                        .filter(|window| window.matches(query))
                        .map(Candidate::Window)
                        .collect();
                    if matches.is_empty() {
                        vec![Candidate::EmptyWindows]
                    } else {
                        matches
                    }
                } else {
                    self.results(registry, apps)
                };
                let show_list = !results.is_empty();
                self.selected = self
                    .selected_key
                    .as_ref()
                    .and_then(|key| results.iter().position(|result| result.has_key(key)))
                    .unwrap_or(0);
                self.selected_key = results.get(self.selected).map(Candidate::key);
                let attachment_height = self.commands.attachment_height();
                let task_height = if translating {
                    translation::HEIGHT
                } else {
                    self.commands.task_height()
                };
                let base_height = Self::target_height(results.len());

                let anim_time = if reduce_motion { 0.0 } else { 0.16 };
                let target_h = base_height + attachment_height + task_height;
                let panel_h =
                    ctx.animate_value_with_time(Id::new("palette-height"), target_h, anim_time);
                // Keep transparent space outside the island from covering windows behind it.
                self.viewport_height = (target_h.max(panel_h) + 20.0).ceil();
                let list_alpha =
                    ctx.animate_bool_with_time(Id::new("palette-list-alpha"), show_list, anim_time);

                let width = (PILL_WIDTH + (FULL_WIDTH - PILL_WIDTH) * morph).max(PILL_WIDTH);
                let height = (PILL_HEIGHT + (panel_h - PILL_HEIGHT) * morph).max(PILL_HEIGHT);
                let island = Rect::from_center_size(
                    pos2(bounds.center().x, bounds.top() + 10.0 + height * 0.5),
                    vec2(width, height),
                );
                let radius = (22.0 + 6.0 * morph.clamp(0.0, 1.0)).round() as u8;

                let painter = ui.painter();
                painter.rect(
                    island.shrink(0.5),
                    radius,
                    ISLAND_BG,
                    Stroke::new(1.0_f32, RIM),
                    StrokeKind::Inside,
                );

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
                let keys = if enabled && show_list && !ime_blocks_navigation {
                    ctx.input_mut(|input| {
                        (
                            input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp),
                            input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown),
                            input.consume_key(Modifiers::NONE, Key::Enter),
                        )
                    })
                } else {
                    (0, 0, false)
                };
                let copy_enter = enabled
                    && self.translation.is_ready()
                    && !ime_blocks_navigation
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
                    "Live",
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
                            let has_query = !self.query.is_empty();
                            let input_right_inset = if has_query { 38.0 } else { 12.0 };

                            let mut inputs_changed = false;
                            if enabled && has_attachments && self.query.is_empty() {
                                let backspace = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Backspace));
                                if backspace {
                                    inputs_changed |= self.commands.pop_attachment();
                                    ctx.request_repaint();
                                }
                            }

                            let mut chips_w = 0.0_f32;
                            let mut chip_rm = None;

                            if visible_body {
                                let bp = body_ui.painter().clone();
                                draw_spectrum(
                                    &bp,
                                    pos2(island.right() - 156.0, island.top() + 24.0),
                                    5,
                                    time,
                                    CYAN,
                                    VIOLET,
                                );

                                let shortcut = Rect::from_min_size(
                                    pos2(island.right() - 114.0, island.top() + 13.0),
                                    vec2(62.0, 22.0),
                                );
                                keycap(&bp, shortcut, "Alt + X");

                                let hide_rect = Rect::from_min_size(
                                    pos2(island.right() - 44.0, island.top() + 11.0),
                                    vec2(26.0, 26.0),
                                );
                                let hide = pill_button(
                                    body_ui,
                                    hide_rect,
                                    "Hide windows",
                                    enabled,
                                    false,
                                    13,
                                );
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

                                if let Some(chip) = chips.first() {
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
                                } else if translating {
                                    label(
                                        &bp,
                                        search.left_center() + vec2(12.0, 0.0),
                                        Align2::LEFT_CENTER,
                                        "原文",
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
                            } else if let Some(chip) = chips.first() {
                                let galley_w = (chip.caption.chars().count() as f32 * 7.5).min(100.0);
                                chips_w = 26.0 + galley_w + 22.0;
                            }

                            if let Some(index) = chip_rm {
                                inputs_changed |= self.commands.remove_attachment(index);
                                ctx.request_repaint();
                            }

                            let input_min_x = if has_attachments {
                                (search.left() + 8.0 + chips_w + 6.0).min(search.right() - input_right_inset - 30.0)
                            } else if translating {
                                search.left() + 48.0
                            } else {
                                search.left() + 40.0
                            };

                            let hint_text = if translating {
                                egui::RichText::new("输入原文…").color(DIM)
                            } else if clipboard_query.is_some() {
                                egui::RichText::new("搜索剪贴板历史…").color(DIM)
                            } else if window_query.is_some() {
                                egui::RichText::new("搜索运行窗口…").color(DIM)
                            } else if has_attachments {
                                egui::RichText::new("搜索").color(DIM)
                            } else {
                                egui::RichText::new("搜索应用或输入命令…").color(DIM)
                            };

                            // Keep the input mounted while open so Frame 1 focus and early typing work during unfold.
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
                            if focus && enabled {
                                input.request_focus();
                            }
                            if input.changed() {
                                inputs_changed = true;
                                if matches!(
                                    results.get(self.selected),
                                    Some(Candidate::Command(command) | Candidate::Responsive(command, _))
                                        if command.is_fallback
                                ) {
                                    self.selected_key = None;
                                }
                            }
                            if inputs_changed {
                                ctx.request_repaint();
                            }

                            if visible_body && attachment_height > 0.0 {
                                let rect = Rect::from_min_size(
                                    pos2(island.left() + 16.0, island.top() + 99.0),
                                    vec2((island.width() - 32.0).max(80.0), attachment_height),
                                );
                                inputs_changed |= body_ui
                                    .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                                        ui.set_clip_rect(rect.intersect(body_rect));
                                        self.commands.draw_attachments(ui)
                                    })
                                    .inner;
                                if inputs_changed {
                                    ctx.request_repaint();
                                }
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

                            if translating
                                && enabled
                                && !self.composing
                                && self.query.trim().is_empty()
                            {
                                self.translation.close();
                                self.query.clear();
                                ctx.request_repaint();
                            }
                            // The editor must process this frame's input before a pending request can start.
                            let committed = enabled && translating && !ime_blocks_navigation;
                            self.translation.update(
                                committed.then_some(self.query.as_str()),
                                registry,
                                ctx,
                            );
                            if translating && ime_blocks_navigation && !self.composing {
                                ctx.request_repaint();
                            }

                            if visible_body && show_list && list_alpha > 0.02 {
                                let footer_y =
                                    island.top() + base_height + attachment_height - FOOTER_HEIGHT;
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
                                                self.selected =
                                                    (self.selected + count + keys.1 % count
                                                        - keys.0 % count)
                                                        % count;
                                                if !inputs_changed {
                                                    self.selected_key =
                                                        Some(results[self.selected].key());
                                                    if keys.2 {
                                                        action = results[self.selected].action(&self.query);
                                                    }
                                                }
                                                let first_visible = self
                                                    .selected
                                                    .saturating_sub(VISIBLE_RESULTS - 1);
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
                                                    let row = Rect::from_min_size(
                                                        pos2(
                                                            island.left() + 16.0,
                                                            island.top()
                                                                + ROW_TOP_OFFSET
                                                                + attachment_height
                                                                + row_index as f32 * ROW_STEP,
                                                        ),
                                                        vec2(
                                                            (island.width() - 32.0).max(80.0),
                                                            ROW_HEIGHT,
                                                        ),
                                                    );
                                                    let selected = self.selected == index;
                                                    let response = rows_ui
                                                        .push_id(result.key(), |ui| {
                                                            pill_button(
                                                                ui,
                                                                row,
                                                                name,
                                                                enabled && !inputs_changed,
                                                                selected,
                                                                14,
                                                            )
                                                            .on_hover_text(description)
                                                        })
                                                        .inner;
                                                    if response.clicked() {
                                                        self.selected = index;
                                                        self.selected_key = Some(result.key());
                                                        action = result.action(&self.query);
                                                    }
                                                    if selected {
                                                        rp.rect_filled(
                                                            Rect::from_center_size(
                                                                row.left_center() + vec2(4.0, 0.0),
                                                                vec2(3.0, 20.0),
                                                            ),
                                                            2,
                                                            MINT,
                                                        );
                                                    }
                                                    let icon_center =
                                                        row.left_center() + vec2(26.0, 0.0);
                                                    let texture = match result {
                                                        Candidate::App(app) => self.app_icons.get(&app.target),
                                                        Candidate::Clipboard(entry) => entry.thumbnail.as_ref().map(|image| {
                                                            self.clipboard_thumbnails.entry(entry.id).or_insert_with(|| {
                                                                let image = egui::ColorImage::from_rgba_unmultiplied(
                                                                    [image.width() as usize, image.height() as usize], image.as_raw(),
                                                                );
                                                                ctx.load_texture("剪贴板缩略图", image, egui::TextureOptions::LINEAR)
                                                            }).id()
                                                        }),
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
                                                    let name_painter =
                                                        rp.with_clip_rect(Rect::from_min_max(
                                                            pos2(row.left() + 50.0, row.top()),
                                                            pos2(row.right() - 82.0, row.bottom()),
                                                        ));
                                                    label(
                                                        &name_painter,
                                                        row.left_center() + vec2(50.0, 0.0),
                                                        Align2::LEFT_CENTER,
                                                        name,
                                                        14.5,
                                                        TEXT,
                                                    );
                                                    if !kind.is_empty() {
                                                        kind_badge(
                                                            &rp,
                                                            pos2(row.right() - 12.0, row.center().y),
                                                            kind,
                                                            tint,
                                                        );
                                                    }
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
                                        label(
                                            &lp,
                                            pos2(island.left() + 20.0, footer_y + 20.0),
                                            Align2::LEFT_CENTER,
                                            match &results[self.selected] {
                                                Candidate::Responsive(_, Ok(_)) => "↑ ↓  导航    ·    Enter  复制结果",
                                                Candidate::Responsive(_, Err(_)) => "↑ ↓  导航",
                                                Candidate::Clipboard(_) => "↑ ↓  导航    ·    Enter  回贴",
                                                Candidate::EmptyClipboard => "剪贴板历史",
                                                Candidate::Window(_) => "↑ ↓  导航    ·    Enter  切换窗口",
                                                Candidate::EmptyWindows => "运行窗口",
                                                _ => "↑ ↓  Navigate    ·    Enter  Select",
                                            },
                                            11.5,
                                            MUTED,
                                        );
                                        label(
                                            &lp,
                                            pos2(island.right() - 20.0, footer_y + 20.0),
                                            Align2::RIGHT_CENTER,
                                            "Esc  Collapse",
                                            11.5,
                                            DIM,
                                        );
                                    },
                                );
                            }
                            if visible_body && task_height > 0.0 {
                                let rect = Rect::from_min_size(
                                    pos2(
                                        island.left() + 16.0,
                                        island.top() + base_height + attachment_height,
                                    ),
                                    vec2((island.width() - 32.0).max(80.0), task_height),
                                );
                                let copy = body_ui
                                    .scope_builder(UiBuilder::new().max_rect(rect), |ui| {
                                        ui.set_clip_rect(rect.intersect(body_rect));
                                        if translating {
                                            self.translation.draw(
                                                ui,
                                                &self.query,
                                                committed && !inputs_changed,
                                                copy_enter,
                                            )
                                        } else {
                                            self.commands.draw_task(ui);
                                            None
                                        }
                                    })
                                    .inner;
                                if let Some(text) = copy {
                                    self.translation.close();
                                    self.query.clear();
                                    ctx.memory_mut(|memory| memory.request_focus(input_id));
                                    ctx.request_repaint();
                                    action = Some(Action::CopyCommandResult(text));
                                }
                            }
                            hide_now
                        })
                        .inner;
                }

                hide_clicked.then_some(Action::Hide).or(action)
            })
            .inner;
        self.app_icons.load_requested(ctx);
        if matches!(
            action,
            Some(Action::OpenIndexedApp(..) | Action::RunCommand(..) | Action::Capture(..))
        ) {
            if !matches!(&action, Some(Action::RunCommand(id, _)) if id.is_translation()) {
                self.query.clear();
            }
            self.selected = 0;
            self.selected_key = None;
            ctx.request_repaint();
        }
        action
    }

    fn results<'a>(&self, registry: &'a Registry, apps: &'a [IndexedApp]) -> Vec<Candidate<'a>> {
        let attachments = self.commands.attachments();
        let commands = registry.matching(&self.query, &attachments, self.commands.window_context());
        let apps = if attachments.is_empty() {
            matching_apps(apps, &self.query)
        } else {
            Vec::new()
        };
        let mut results = Vec::new();
        if attachments.is_empty() {
            results.extend(
                CaptureMode::matching(&self.query).map(Candidate::Capture),
            );
        }
        let mut fallback = Vec::new();
        for command in commands {
            let candidates = if command.is_fallback {
                &mut fallback
            } else {
                &mut results
            };
            match command.trigger {
                Trigger::Invoke => candidates.push(Candidate::Command(command)),
                Trigger::Responsive => {
                    if let Some(result) = self.responsive.result(&command.id) {
                        candidates.push(Candidate::Responsive(command, result.clone()));
                    }
                }
            }
        }
        results.extend(apps.into_iter().map(Candidate::App));
        results.extend(fallback);
        results
    }
}

fn clipboard_query(query: &str) -> Option<&str> {
    utility_query(query, &["clip", "jqb", "剪贴板"])
}

fn window_query(query: &str) -> Option<&str> {
    utility_query(query, &["win", "窗口", "ck"])
}

fn utility_query<'a>(query: &'a str, aliases: &[&str]) -> Option<&'a str> {
    let query = query.trim_start();
    let end = query.find(char::is_whitespace).unwrap_or(query.len());
    let keyword = &query[..end];
    aliases.iter().any(|alias| keyword.eq_ignore_ascii_case(alias))
        .then(|| query[end..].trim())
}

fn keycap(painter: &Painter, rect: Rect, text: &str) {
    painter.rect(
        rect,
        10,
        ISLAND_SURFACE,
        Stroke::new(1.0_f32, RIM_SOFT),
        StrokeKind::Inside,
    );
    label(
        painter,
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        10.5,
        MUTED,
    );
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

    // Draw chip background (black card with white text)
    bp.rect(
        chip_rect,
        6,
        Color32::from_rgb(8, 9, 13),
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
    bp.with_clip_rect(text_rect).galley(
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
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                ..input
            },
            |ctx| {
                palette.accept_input(ctx, Vec::new());
                action = palette.draw(ctx, registry, apps, 1.0, 1.0, 0.0, true, true, true);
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
                palette.draw(ctx, &registry, &[], 1.0, 1.0, time, true, true, false);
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
    fn capture_commands_match_pinyin_and_dispatch_the_selected_mode() {
        let registry = registry();
        let mut palette = Palette::default();
        for query in ["jt", "JIETU", "jie", "jie tu"] {
            palette.query = query.into();
            assert!(matches!(
                palette.results(&registry, &[])[0].action(query),
                Some(Action::Capture(CaptureMode::Copy)),
            ), "{query}");
        }
        for query in ["jtxf", "jietu xuanfu", "tietu"] {
            palette.query = query.into();
            assert!(matches!(
                palette.results(&registry, &[])[0].action(query),
                Some(Action::Capture(CaptureMode::Pin)),
            ), "{query}");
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
    fn clipboard_keywords_accept_search_terms_and_do_not_intercept_other_commands() {
        assert_eq!(clipboard_query(" CLIP  合成文本 "), Some("合成文本"));
        assert_eq!(clipboard_query("jqb"), Some(""));
        assert_eq!(clipboard_query("剪贴板 editor"), Some("editor"));
        assert_eq!(clipboard_query("clipboard-manager"), None);
    }

    #[test]
    fn window_search_switches_the_selected_or_filtered_window() {
        let ctx = Context::default();
        let registry = Registry::default();
        let first = WindowTarget::for_test(1);
        let second = WindowTarget::for_test(2);
        let mut palette = Palette { query: "窗口".into(), ..Default::default() };
        palette.set_running_windows(vec![
            RunningWindow::new(first, WindowContext::new("合成 Alpha".into(), Some("Editor.exe".into()), None)),
            RunningWindow::new(second, WindowContext::new("合成 Beta".into(), Some("Viewer.exe".into()), None)),
        ]);
        assert!(palette.window_search_open());
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let navigate = egui::RawInput { events: vec![key(Key::ArrowDown), key(Key::Enter)], ..Default::default() };
        assert!(matches!(frame(&ctx, &mut palette, &registry, navigate), Some(Action::SwitchWindow(target)) if target == second));

        palette.query = "WIN Editor 合成".into();
        let enter = egui::RawInput { events: vec![key(Key::Enter)], ..Default::default() };
        assert!(matches!(frame(&ctx, &mut palette, &registry, enter), Some(Action::SwitchWindow(target)) if target == first));
    }

    #[test]
    fn empty_and_unmatched_queries_stay_compact_without_executing() {
        let registry = registry();
        let ctx = Context::default();
        let mut palette = Palette::default();
        for query in ["", "   ", "123", "！?", "1+2"] {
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
            assert!(matches!(
                results.as_slice(),
                [Candidate::Command(command)] if command.title == "翻译"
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
            let Some(Action::RunCommand(id, original)) = action else {
                panic!("expected translation");
            };
            assert_eq!(original, query);
            assert_eq!(palette.query, query);
            palette.run_command(&registry, id, original, &ctx);
            assert!(palette.translation.is_open());
            palette.translation.close();
            palette.query.clear();
        }
    }

    #[test]
    #[ignore = "requires the Python runtime described in README"]
    fn calculator_previews_latest_formula_and_enter_copies_without_clearing() {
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
                if let Some(candidate) = palette.results(&registry, &[]).first() {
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
        assert!(matches!(action, Some(Action::CopyCommandResult(text)) if text == "21"));
        assert_eq!(palette.query, "1+20");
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
            ["Code", "Code Editor", "Visual Studio Code", "翻译"]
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
        assert!(palette.query.is_empty());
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
            Some(Action::RunCommand(id, query)) if id.is_translation() && query == committed_query
        ));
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
                    palette.draw(ctx, &registry, &[], 1.0, morph, 0.0, true, focus, false);
                },
            );
            assert!(palette.is_focused(&ctx));
        }
        assert_eq!(palette.query, "提取正文");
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
}
