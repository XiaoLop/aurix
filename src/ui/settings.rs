use eframe::egui::{
    self, Align, Context, CornerRadius, Key, Layout, Margin, Modifiers, Rect, RichText, Sense,
    Stroke, StrokeKind, Ui, ViewportCommand, ViewportId, pos2, vec2,
};

use crate::{
    platform::{self, Hotkey, Shortcut, ShortcutAction, WorkArea},
    storage::Settings,
};

use super::{
    CORAL, DIM, ISLAND_ACTIVE, ISLAND_FIELD, ISLAND_HOVER, MINT, MUTED, RIM,
    TEXT,
    chrome::{WindowLayout, borderless_viewport, handle_window_drag},
    widgets::{Icon, icon},
};

mod plugins;
pub(crate) mod update;
pub(crate) mod style;
pub use plugins::{PluginSettings, PluginSettingsAction};
pub(super) use style::{primary_button, secondary_button};

const TITLE: &str = "AURIX 设置与工具中心";
const WINDOW_SIZE: egui::Vec2 = vec2(920.0, 640.0);
const MIN_WINDOW_SIZE: egui::Vec2 = vec2(580.0, 420.0);
const SIDEBAR_WIDTH: f32 = 168.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    General,
    Shortcuts,
    Tools,
    Plugins,
    Diagnostics,
    Update,
}

impl SettingsSection {
    const ALL: [Self; 6] = [
        Self::General,
        Self::Shortcuts,
        Self::Tools,
        Self::Plugins,
        Self::Diagnostics,
        Self::Update,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::General => "外观与启动",
            Self::Shortcuts => "全局快捷键",
            Self::Tools => "快捷工具",
            Self::Plugins => "插件与密钥",
            Self::Diagnostics => "数据与诊断",
            Self::Update => "关于与更新",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::General => "设置文件搜索、面板和登录启动。",
            Self::Shortcuts => "设置唤起命令面板和屏幕画笔的组合键。",
            Self::Tools => "选择快捷工具，拖动图标调整顺序。",
            Self::Plugins => "管理插件、服务密钥和开发目录。",
            Self::Diagnostics => "查看本地数据目录和插件日志。",
            Self::Update => "查看当前版本，管理更新和下载。",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Settings,
            Self::Shortcuts => Icon::Terminal,
            Self::Tools => Icon::Grid,
            Self::Plugins => Icon::Code,
            Self::Diagnostics => Icon::Document,
            Self::Update => Icon::Info,
        }
    }
}

#[derive(Default)]
pub struct SettingsCenter {
    pub update_available: bool,
    open: bool,
    outside_close: bool,
    restore_visible: bool,
    placement: Option<WorkArea>,
    initial_size: Option<egui::Vec2>,
    focus: bool,
    themed: bool,
    section: SettingsSection,
}

impl SettingsCenter {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn select_plugins(&mut self) {
        self.section = SettingsSection::Plugins;
    }

    pub fn select_tools(&mut self, plugins: &mut PluginSettings) {
        if self.open && self.section == SettingsSection::Plugins {
            plugins.leave(Some(SettingsSection::Tools));
        } else {
            self.section = SettingsSection::Tools;
        }
    }

    pub fn open(&mut self, area: WorkArea) {
        if !self.open {
            self.initial_size = Some(area.logical().size().min(WINDOW_SIZE).max(MIN_WINDOW_SIZE));
            self.placement = Some(area);
            self.themed = false;
            self.restore_visible = true;
        }
        self.open = true;
        self.outside_close = false;
        self.focus = true;
    }

    pub fn request_outside_close(&mut self, ctx: &Context) {
        if self.open {
            self.outside_close = true;
            ctx.request_repaint_of(Self::viewport_id());
        }
    }

    pub fn viewport_id() -> ViewportId {
        ViewportId::from_hash_of("aurix-settings")
    }

    pub fn register(&self, ctx: &Context, render: impl Fn(&Context) + Send + Sync + 'static) {
        if self.open {
            let id = Self::viewport_id();
            ctx.show_viewport_deferred(
                id,
                borderless_viewport(
                    TITLE,
                    self.initial_size.unwrap_or(WINDOW_SIZE),
                    MIN_WINDOW_SIZE,
                )
                .with_drag_and_drop(true),
                move |ctx, _| render(ctx),
            );
            if self.focus {
                ctx.request_repaint_of(id);
            }
        }
    }

    pub fn show(
        &mut self,
        ctx: &Context,
        plugins: &mut PluginSettings,
        mut draw: impl FnMut(&mut Ui, SettingsSection, &mut PluginSettings),
    ) {
        plugins.apply_navigation(ctx, self);
        if !self.open {
            return;
        }
        let is_maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
        if let Some(area) = self.placement {
            if is_maximized {
                self.placement = None;
            } else {
                let title = TITLE.encode_utf16().chain([0]).collect::<Vec<_>>();
                if area.place_named(
                    &title,
                    area.logical().center() - self.initial_size.unwrap_or(WINDOW_SIZE) / 2.0,
                ) {
                    self.placement = None;
                }
            }
        }
        if std::mem::take(&mut self.restore_visible) {
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        }
        if !self.themed {
            ctx.send_viewport_cmd(ViewportCommand::SetTheme(egui::SystemTheme::Dark));
            self.themed = true;
        }
        if std::mem::take(&mut self.focus) {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        let close = ctx.input(|i| i.viewport().close_requested());
        let outside = std::mem::take(&mut self.outside_close)
            && !plugins.has_confirmation()
            && !ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let escape = !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        if close || outside || escape {
            if self.section == SettingsSection::Plugins {
                if close {
                    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                }
                if close || outside {
                    plugins.leave(None);
                } else {
                    plugins.escape();
                }
                plugins.apply_navigation(ctx, self);
                if !self.open {
                    return;
                }
            } else {
                self.close(ctx);
                return;
            }
        }

        let mut next_section = self.section;
        let outcome = WindowLayout::new("aurix-settings-header-drag")
            .header_height(72.0)
            .header_padding_x(24.0)
            .title_margins(16.0, 8.0, 12.0)
            .capsule_inset(Some(14.0), 20.0)
            .body_padding(vec2(24.0, 16.0))
            .header_layout(Layout::top_down(Align::Min))
            .show_with_sidebar(
                ctx,
                SIDEBAR_WIDTH,
                vec2(12.0, 20.0),
                |ui, state| {
                    ui.spacing_mut().item_spacing = vec2(8., 4.);
                    draw_sidebar(
                        ctx,
                        ui,
                        &mut next_section,
                        state.is_maximized,
                        state.drag_enabled,
                        self.update_available,
                    );
                    if self.section == SettingsSection::Plugins && next_section != self.section {
                        return self.section;
                    }
                    next_section
                },
                |ui, section| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(section.title())
                                .size(20.0)
                                .strong()
                                .color(TEXT),
                        )
                        .selectable(false)
                        .truncate(),
                    );
                    ui.add_space(3.0);
                    ui.add(
                        egui::Label::new(RichText::new(section.subtitle()).size(12.5).color(MUTED))
                            .selectable(false)
                            .truncate(),
                    );
                },
                |ui, section| {
                    style::apply(ui);
                    if *section == SettingsSection::Plugins {
                        draw(ui, *section, plugins);
                        return;
                    }
                    egui::ScrollArea::vertical()
                        .id_salt(("aurix-settings-scroll", *section as u8))
                        .auto_shrink([false, false])
                        .show(ui, |ui| draw(ui, *section, plugins));
                },
            );
        if self.section == SettingsSection::Plugins {
            if outcome.close_requested {
                plugins.leave(None);
            } else if next_section != self.section {
                plugins.leave(Some(next_section));
            }
            plugins.apply_navigation(ctx, self);
        } else {
            self.section = next_section;
        }
        if outcome.close_requested && self.section != SettingsSection::Plugins {
            self.close(ctx);
        }
    }

    fn close(&mut self, ctx: &Context) {
        self.open = false;
        self.themed = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

fn draw_sidebar(
    ctx: &Context,
    ui: &mut Ui,
    current: &mut SettingsSection,
    is_maximized: bool,
    drag_enabled: bool,
    update_available: bool,
) {
    let brand_top = ui.cursor().min.y;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (badge_rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
        ui.painter().rect(
            badge_rect,
            6,
            MINT.gamma_multiply(0.14),
            Stroke::new(1.0_f32, MINT.gamma_multiply(0.35)),
            StrokeKind::Inside,
        );
        icon(
            ui.painter(),
            Icon::Settings,
            badge_rect.center(),
            13.0,
            MINT,
        );
        ui.add(
            egui::Label::new(RichText::new("设置中心").size(15.0).strong().color(TEXT))
                .selectable(false),
        );
    });
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(RichText::new("AURIX 桌面偏好").size(11.5).color(DIM)).selectable(false),
    );
    let brand_drag = Rect::from_min_max(
        pos2(ui.max_rect().left(), brand_top),
        pos2(ui.max_rect().right(), ui.cursor().min.y),
    );
    handle_window_drag(
        ctx,
        ui,
        brand_drag,
        "aurix-settings-sidebar-drag",
        is_maximized,
        drag_enabled,
    );
    ui.add_space(16.0);

    for section in SettingsSection::ALL {
        let selected = *current == section;
        let width = ui.available_width();
        let (rect, response) = ui.allocate_exact_size(vec2(width, 36.0), Sense::click());
        let hover_t = ui
            .ctx()
            .animate_bool_responsive(response.id.with("hover"), response.hovered() && !selected);
        if selected {
            ui.painter().rect_filled(rect, 8, ISLAND_ACTIVE);
        } else if hover_t > 0.01 {
            ui.painter()
                .rect_filled(rect, 8, ISLAND_HOVER.gamma_multiply(hover_t));
        }
        if response.has_focus() {
            ui.painter()
                .rect_stroke(rect, 8, Stroke::new(1.0_f32, MINT), StrokeKind::Inside);
        }

        let icon_color = if selected {
            MINT
        } else if response.hovered() {
            TEXT
        } else {
            MUTED
        };
        let text_color = icon_color;
        icon(
            ui.painter(),
            section.icon(),
            pos2(rect.left() + 21.0, rect.center().y),
            14.5,
            icon_color,
        );
        ui.painter().text(
            pos2(rect.left() + 38.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            section.title(),
            egui::FontId::proportional(13.5),
            text_color,
        );

        if section == SettingsSection::Update && update_available {
            ui.painter().circle_filled(pos2(rect.right() - 13., rect.center().y), 3., MINT);
        }
        if response.clicked() {
            *current = section;
        }
        ui.add_space(4.0);
    }

    ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
        ui.label(RichText::new("Esc 关闭设置窗口").size(11.5).color(DIM));
    });
}

pub(super) use aurix_plugin_sdk::theme::hairline;

pub(super) fn row_divider(ui: &mut Ui) {
    ui.add_space(6.0);
    hairline(ui);
    ui.add_space(6.0);
}

pub(super) fn section(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    header_action: Option<&mut dyn FnMut(&mut Ui)>,
    body: impl FnOnce(&mut Ui),
) {
    let inset = aurix_plugin_sdk::theme::card().total_margin();
    egui::Frame::NONE
        .inner_margin(Margin::symmetric(inset.left as i8, 0))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            let title = RichText::new(title).size(14.).strong().color(TEXT);
            if let Some(action) = header_action {
                style::trailing_row(ui, title, action);
            } else {
                ui.label(title);
            }
            if let Some(subtitle) = subtitle {
                ui.add(egui::Label::new(RichText::new(subtitle).size(12.).color(MUTED)).wrap());
            }
        });
    ui.add_space(4.);
    aurix_plugin_sdk::theme::card().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        body(ui);
    });
}

pub(super) fn setting_row(
    ui: &mut Ui,
    title: &str,
    description: Option<&str>,
    control_width: f32,
    control: impl FnOnce(&mut Ui),
) {
    let total_width = ui.available_width();
    let gap = ui.spacing().item_spacing.x;
    let text_width = (total_width - control_width - gap).max(120.0);
    ui.horizontal_top(|ui| {
        let left = ui.allocate_ui_with_layout(
            vec2(text_width, 0.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_width(text_width);
                ui.spacing_mut().item_spacing.y = 4.;
                ui.label(RichText::new(title).size(13.5).color(TEXT));
                if let Some(desc) = description {
                    ui.add(egui::Label::new(RichText::new(desc).size(12.0).color(MUTED)).wrap());
                }
            },
        );
        ui.allocate_ui_with_layout(
            vec2(
                control_width,
                left.response.rect.height().max(style::CONTROL_HEIGHT),
            ),
            Layout::right_to_left(Align::Center),
            control,
        );
    });
}

pub(crate) fn toggle_switch(ui: &mut Ui, value: &mut bool, enabled: bool) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| draw_switch(ui, value)).inner
}

fn draw_switch(ui: &mut Ui, value: &mut bool) -> egui::Response {
    let enabled = ui.is_enabled();
    let (rect, mut response) = ui.allocate_exact_size(style::SWITCH_SIZE, Sense::click());
    if enabled && response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *value, "")
    });
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *value);
        let track_bg = aurix_plugin_sdk::theme::SWITCH_OFF.lerp_to_gamma(
            if enabled { MINT } else { DIM },
            how_on,
        );
        let border_color = if response.hovered() && enabled {
            RIM.lerp_to_gamma(MINT.gamma_multiply(0.85), how_on)
        } else {
            RIM.lerp_to_gamma(MINT.gamma_multiply(0.60), how_on)
        };
        let radius = rect.height() * 0.5;
        ui.painter().rect(
            rect,
            radius,
            track_bg,
            Stroke::new(1.0_f32, border_color),
            StrokeKind::Inside,
        );
        let thumb_color = if enabled {
            TEXT.lerp_to_gamma(aurix_plugin_sdk::theme::ON_MINT, how_on)
        } else {
            MUTED.lerp_to_gamma(ISLAND_FIELD, how_on)
        };
        let thumb_radius = radius - 2.0;
        let thumb_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        ui.painter()
            .circle_filled(pos2(thumb_x, rect.center().y), thumb_radius, thumb_color);
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.expand(1.5),
                CornerRadius::same(13),
                Stroke::new(1.0_f32, MINT),
                StrokeKind::Inside,
            );
        }
    }
    response
}

pub(crate) fn status_banner(ui: &mut Ui, status: Result<&str, &str>) {
    let (color, message) = match status {
        Ok(msg) => (MINT, msg),
        Err(msg) => (CORAL, msg),
    };
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.32)))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(message).size(12.0).color(color)).wrap());
        });
}

fn keycap(ui: &mut Ui, text: &str) {
    egui::Frame::NONE
        .fill(ISLAND_FIELD)
        .stroke(Stroke::new(1.0_f32, RIM))
        .corner_radius(5)
        .inner_margin(Margin::symmetric(6, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.).color(MINT));
        });
}

fn draw_keycaps(ui: &mut Ui, shortcut: &str) {
    // The preview is anchored on the right. Preserve reading order inside it.
    ui.spacing_mut().item_spacing.x = 4.;
    for (index, part) in shortcut.split('+').rev().enumerate() {
        if index > 0 {
            ui.label(RichText::new("+").size(12.).color(MUTED));
        }
        keycap(ui, part);
    }
}

pub struct ShortcutSettings {
    recorder: platform::ShortcutRecorder,
    fields: [(String, Option<Result<(), String>>); ShortcutAction::ALL.len()],
}

impl ShortcutSettings {
    pub fn load(settings: Option<&Settings>, hotkey: &mut Hotkey) -> Self {
        let fields = ShortcutAction::ALL.map(|action| {
            let default = action.default_shortcut();
            let loaded = settings
                .map(|settings| settings.get(action.settings_key()))
                .transpose()
                .map(Option::flatten);
            let (text, shortcut) = match loaded {
                Ok(Some(text)) => {
                    let parsed = text.parse::<Shortcut>().map_err(str::to_owned);
                    (text, parsed)
                }
                Ok(None) => (default.to_string(), Ok(default)),
                Err(error) => (default.to_string(), Err(error.to_string())),
            };
            let error = shortcut
                .and_then(|shortcut| {
                    hotkey
                        .rebind(action, shortcut, || Ok(()))
                        .map_err(|error| error.to_string())
                })
                .err();
            (text, error.map(Err))
        });
        Self {
            fields,
            recorder: hotkey.recorder(),
        }
    }

    pub fn cancel_recording(&self) {
        self.recorder.cancel();
    }

    pub fn draw(&mut self, ui: &mut Ui, settings: Option<&mut Settings>, hotkey: &mut Hotkey) {
        let mut settings = settings;
        self.bindings(ui, settings.is_some(), |action, shortcut| {
            let settings = settings.as_deref_mut().ok_or("无法读取设置")?;
            hotkey
                .rebind(action, shortcut, || {
                    settings.save(&[(action.settings_key(), &shortcut.to_string())])
                })
                .map_err(|error| error.to_string())
        });
    }

    fn bindings(
        &mut self,
        ui: &mut Ui,
        editable: bool,
        mut save: impl FnMut(ShortcutAction, Shortcut) -> Result<(), String>,
    ) {
        if !editable || ui.input(|i| !i.focused || i.pointer.any_pressed()) {
            self.cancel_recording();
        }
        if let Some((action, shortcut)) = self.recorder.take_completed() {
            let field = &mut self.fields[action as usize];
            field.1 = Some(apply_shortcut(&mut field.0, shortcut, |key| {
                save(action, key)
            }));
        }
        section(
            ui,
            "热键绑定",
            Some("点击键帽或「修改」，按下组合键后松开即可保存。按 Esc 或点击空白处取消。"),
            None,
            |ui| {
                for (index, action) in ShortcutAction::ALL.into_iter().enumerate() {
                    if index > 0 {
                        row_divider(ui);
                    }
                    let default = action.default_shortcut();
                    let (text, status) = &mut self.fields[index];
                    let recording = self.recorder.preview(action);
                    let title = RichText::new(action.label()).size(13.5);
                    let preview = |ui: &mut Ui| {
                        let caps = ui.scope(|ui| {
                            if let Some((keys, _)) = &recording {
                                if keys.is_empty() {
                                    ui.colored_label(MINT, "请按下组合键…");
                                } else {
                                    draw_keycaps(ui, keys);
                                }
                            } else if let Ok(shortcut) = text.parse::<Shortcut>() {
                                draw_keycaps(ui, &shortcut.to_string());
                            } else {
                                ui.colored_label(CORAL, "请重新设置");
                            }
                        });
                        editable
                            && ui
                                .interact(
                                    caps.response.rect,
                                    ui.make_persistent_id(action.settings_key()),
                                    Sense::click(),
                                )
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .clicked()
                    };
                    let clicked = if ui.available_width() < 380. {
                        ui.label(title);
                        ui.horizontal(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), preview)
                                .inner
                        })
                        .inner
                    } else {
                        style::trailing_row(ui, title, preview)
                    };
                    ui.label(
                        RichText::new(format!("默认热键  {default}"))
                            .size(12.)
                            .color(MUTED),
                    );
                    ui.horizontal(|ui| {
                        if primary_button(ui, "修改", editable).clicked() || clicked {
                            let title = TITLE.encode_utf16().chain([0]).collect::<Vec<_>>();
                            self.recorder.start(
                                ui.ctx(),
                                action,
                                platform::find_process_window(&title),
                            );
                            *status = None;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if secondary_button(
                                ui,
                                "恢复默认",
                                editable
                                    && (text.trim() != default.to_string()
                                        || matches!(status, Some(Err(_)))),
                            )
                            .clicked()
                            {
                                *status =
                                    Some(apply_shortcut(text, default, |key| save(action, key)));
                                ui.ctx().request_repaint();
                            }
                        });
                    });
                    if let Some((_, Some(error))) = recording {
                        status_banner(ui, Err(error));
                    } else if let Some(result) = status {
                        ui.add_space(10.0);
                        match result {
                            Ok(()) => status_banner(ui, Ok("快捷键已保存并生效。")),
                            Err(message) => status_banner(ui, Err(message.as_str())),
                        }
                    }
                }
            },
        );
    }
}

fn apply_shortcut(
    current: &mut String,
    shortcut: Shortcut,
    save: impl FnOnce(Shortcut) -> Result<(), String>,
) -> Result<(), String> {
    save(shortcut)?;
    *current = shortcut.to_string();
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Appearance {
    pub shelf: bool,
    pub power_saving: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            shelf: true,
            power_saving: false,
        }
    }
}

impl Appearance {
    fn load(settings: &Settings) -> std::io::Result<Self> {
        let defaults = Self::default();
        let read = |key, default| -> std::io::Result<bool> {
            Ok(settings
                .get(key)?
                .and_then(|value| value.parse().ok())
                .unwrap_or(default))
        };
        Ok(Self {
            shelf: read("appearance.shelf", defaults.shelf)?,
            power_saving: read("appearance.power_saving", defaults.power_saving)?,
        })
    }

    fn save(self, settings: &mut Settings) -> std::io::Result<()> {
        settings.save(&[
            ("appearance.shelf", self.shelf.to_string().as_str()),
            (
                "appearance.power_saving",
                self.power_saving.to_string().as_str(),
            ),
        ])
    }
}

pub struct AppearanceSettings {
    pub appearance: Appearance,
    appearance_error: Option<String>,
    startup: std::io::Result<bool>,
    startup_error: Option<String>,
}

impl AppearanceSettings {
    pub fn load(settings: Option<&Settings>) -> Self {
        let stored = settings.map(Appearance::load).transpose();
        let (appearance, appearance_error) = match stored {
            Ok(appearance) => (appearance.unwrap_or_default(), None),
            Err(error) => (Appearance::default(), Some(error.to_string())),
        };
        Self {
            appearance,
            appearance_error,
            startup: Ok(false),
            startup_error: None,
        }
    }

    pub fn refresh_startup(&mut self) {
        self.startup = platform::startup_enabled();
        self.startup_error = None;
    }

    pub fn draw(&mut self, ui: &mut Ui, settings: Option<&mut Settings>) {
        let mut next = self.appearance;
        let editable = settings.is_some();

        section(ui, "界面与动效", None, None, |ui| {
            setting_row(
                ui,
                "显示功能面板",
                Some("在右侧显示快捷工具、常用文件夹和常用文件。"),
                52.0,
                |ui| {
                    toggle_switch(ui, &mut next.shelf, editable);
                },
            );
            hairline(ui);
            setting_row(
                ui,
                "节能动画",
                Some("空闲时暂停标志、状态和频谱动画，降低后台占用。"),
                52.0,
                |ui| {
                    toggle_switch(ui, &mut next.power_saving, editable);
                },
            );

            if let Some(error) = &self.appearance_error {
                ui.add_space(10.0);
                status_banner(ui, Err(error.as_str()));
            }
        });

        if let Some(settings) = settings
            && next != self.appearance
        {
            match next.save(settings) {
                Ok(()) => {
                    self.appearance = next;
                    self.appearance_error = None;
                }
                Err(error) => self.appearance_error = Some(error.to_string()),
            }
        }

        ui.add_space(6.0);
        section(ui, "系统启动", None, None, |ui| {
            match &mut self.startup {
                Ok(current) => {
                    let mut new = *current;
                    setting_row(
                        ui,
                        "登录 Windows 时在后台启动 AURIX",
                        Some("启动后在系统托盘运行，可用全局快捷键唤起。"),
                        52.0,
                        |ui| {
                            if toggle_switch(ui, &mut new, true).changed() {
                                match platform::set_startup_enabled(new) {
                                    Ok(()) => {
                                        *current = new;
                                        self.startup_error = None;
                                    }
                                    Err(error) => {
                                        self.startup_error =
                                            Some(format!("无法更新启动项：{error}"));
                                    }
                                }
                            }
                        },
                    );
                }
                Err(error) => {
                    status_banner(ui, Err(&format!("无法读取启动项：{error}")));
                }
            }
            if let Some(error) = &self.startup_error {
                ui.add_space(10.0);
                status_banner(ui, Err(error.as_str()));
            }
        });
    }
}

#[cfg(test)]
#[test]
fn appearance_defaults_and_all_toggles_round_trip() {
    let mut settings = Settings::open(":memory:".into()).unwrap();
    assert_eq!(Appearance::load(&settings).unwrap(), Appearance::default());
    let changed = Appearance {
        shelf: false,
        power_saving: true,
    };
    changed.save(&mut settings).unwrap();
    assert_eq!(Appearance::load(&settings).unwrap(), changed);
}

#[cfg(test)]
#[test]
fn settings_accepts_clicks_and_escape_without_another_root_frame() {
    use std::sync::{Arc, Mutex};
    let ctx = Context::default();
    ctx.set_embed_viewports(false);
    let center = Arc::new(Mutex::new(SettingsCenter {
        open: true,
        focus: true,
        ..Default::default()
    }));
    let id = SettingsCenter::viewport_id();
    let output = ctx.run(Default::default(), |ctx| {
        let state = center.clone();
        center.lock().unwrap().register(ctx, move |ctx| {
            let mut plugins = PluginSettings::new(None, std::path::Path::new("."), || {});
            state.lock().unwrap().show(ctx, &mut plugins, |_, _, _| {});
        });
    });
    let draw = output.viewport_output[&id].viewport_ui_cb.as_ref().unwrap();
    // Only the child receives frames after the launcher has gone into hiding.
    let frame = |events| {
        let mut input = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, WINDOW_SIZE)),
            events,
            ..Default::default()
        };
        input.viewports.entry(id).or_default().parent = Some(ViewportId::ROOT);
        ctx.run(input, |ctx| draw(ctx))
    };
    let first = frame(vec![]);
    for expected in [SettingsSection::Shortcuts, SettingsSection::Plugins] {
        let pos = first
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.text() == expected.title() => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("sidebar label");
        frame(vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        let selected = center.lock().unwrap().section;
        assert_eq!(selected.title(), expected.title());
    }
    frame(vec![egui::Event::Key {
        key: Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    }]);
    assert!(!center.lock().unwrap().is_open());
}

#[cfg(test)]
mod tests;
