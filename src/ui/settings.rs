use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, Key, Layout, Margin, Modifiers,
    PointerButton, Rect, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, ViewportBuilder,
    ViewportCommand, ViewportId, pos2, vec2,
};
use eframe::egui::viewport::ResizeDirection;

use crate::{
    platform::{self, Hotkey, Shortcut, ShortcutAction, WorkArea},
    storage::Settings,
};

use super::{
    CORAL, CYAN, DIM, ISLAND_ACTIVE, ISLAND_BG, ISLAND_FIELD, ISLAND_HOVER, ISLAND_SURFACE, MINT,
    MUTED, RIM, RIM_SOFT, TEXT,
    widgets::{Icon, icon},
};

mod plugins;
pub use plugins::{PluginSettings, PluginSettingsAction};

const TITLE: &str = "AURIX 设置与工具中心";
const WINDOW_SIZE: egui::Vec2 = vec2(760.0, 560.0);
const MIN_WINDOW_SIZE: egui::Vec2 = vec2(580.0, 420.0);
const SIDEBAR_WIDTH: f32 = 192.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsSection {
    #[default]
    General,
    Shortcuts,
    Plugins,
    Diagnostics,
}

impl SettingsSection {
    const ALL: [Self; 4] = [
        Self::General,
        Self::Shortcuts,
        Self::Plugins,
        Self::Diagnostics,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::General => "外观与启动",
            Self::Shortcuts => "全局快捷键",
            Self::Plugins => "插件与密钥",
            Self::Diagnostics => "数据与诊断",
        }
    }

    fn subtitle(self) -> &'static str {
        match self {
            Self::General => "控制悬浮资源架显示、动画功耗以及开机自动启动。",
            Self::Shortcuts => "配置随时呼出 AURIX 命令面板的系统级全局热键。",
            Self::Plugins => "管理已加载的扩展插件并配置翻译服务密钥。",
            Self::Diagnostics => "查看本地配置目录以及插件运行时的最近诊断日志。",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Settings,
            Self::Shortcuts => Icon::Terminal,
            Self::Plugins => Icon::Code,
            Self::Diagnostics => Icon::Document,
        }
    }
}

#[derive(Default)]
pub struct SettingsCenter {
    open: bool,
    restore_visible: bool,
    placement: Option<WorkArea>,
    focus: bool,
    themed: bool,
    section: SettingsSection,
}

#[derive(Clone, Copy)]
enum WindowControl {
    Minimize,
    ToggleFullscreen,
    Close,
}

impl SettingsCenter {
    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self, area: WorkArea) {
        if !self.open {
            self.placement = Some(area);
            self.themed = false;
            self.restore_visible = true;
        }
        self.open = true;
        self.focus = true;
    }

    pub fn show(&mut self, ctx: &Context, mut draw: impl FnMut(&mut Ui, SettingsSection)) {
        if !self.open {
            return;
        }
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("aurix-settings"),
            ViewportBuilder::default()
                .with_title(TITLE)
                .with_inner_size(WINDOW_SIZE)
                .with_min_inner_size(MIN_WINDOW_SIZE)
                .with_decorations(false)
                .with_transparent(true)
                .with_drag_and_drop(false),
            |ctx, _| {
                let is_maximized =
                    ctx.input(|input| input.viewport().maximized.unwrap_or(false));
                if let Some(area) = self.placement {
                    if is_maximized {
                        self.placement = None;
                    } else {
                        let title = TITLE.encode_utf16().chain([0]).collect::<Vec<_>>();
                        if area.place_named(&title, area.logical().center() - WINDOW_SIZE / 2.0) {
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
                if ctx.input_mut(|input| {
                    input.viewport().close_requested()
                        || input.consume_key(Modifiers::NONE, Key::Escape)
                }) {
                    self.close(ctx);
                    return;
                }

                let mut close_requested = false;
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
                    .show(ctx, |ui| {
                        let bounds = ui.max_rect();
                        let shell = if is_maximized {
                            bounds
                        } else {
                            bounds.shrink(1.5)
                        };
                        let shell_radius = if is_maximized {
                            CornerRadius::ZERO
                        } else {
                            CornerRadius::same(16)
                        };
                        ui.painter().rect(
                            shell,
                            shell_radius,
                            ISLAND_BG,
                            Stroke::new(
                                if is_maximized { 0.0_f32 } else { 1.1_f32 },
                                ISLAND_BG.blend(RIM),
                            ),
                            StrokeKind::Inside,
                        );
                        if !is_maximized && shell.width() > 32.0 {
                            ui.painter().line_segment(
                                [
                                    pos2(shell.left() + 16.0, shell.top() + 0.5),
                                    pos2(shell.right() - 16.0, shell.top() + 0.5),
                                ],
                                Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(255, 255, 255, 30),
                                ),
                            );
                        }

                        let resizing = handle_window_resize(ctx, shell, is_maximized);

                        let sidebar_rect = Rect::from_min_max(
                            shell.min,
                            pos2(
                                (shell.left() + SIDEBAR_WIDTH).min(shell.right()),
                                shell.bottom(),
                            ),
                        );
                        let content_rect = Rect::from_min_max(
                            pos2(sidebar_rect.right(), shell.top()),
                            shell.max,
                        );
                        ui.painter().vline(
                            sidebar_rect.right(),
                            shell.y_range(),
                            Stroke::new(1.0_f32, RIM_SOFT),
                        );

                        let sidebar_inner = sidebar_rect.shrink2(vec2(14.0, 18.0));
                        ui.scope_builder(
                            UiBuilder::new().max_rect(sidebar_inner),
                            |ui| {
                                ui.set_clip_rect(ui.clip_rect().intersect(sidebar_inner));
                                apply_settings_style(ui);
                                draw_sidebar(
                                    ctx,
                                    ui,
                                    &mut self.section,
                                    is_maximized,
                                    !resizing,
                                );
                            },
                        );

                        let header_height = 72.0;
                        let header_rect = Rect::from_min_max(
                            content_rect.min,
                            pos2(
                                content_rect.right(),
                                (content_rect.top() + header_height).min(content_rect.bottom()),
                            ),
                        );
                        let body_rect = Rect::from_min_max(
                            pos2(content_rect.left(), header_rect.bottom()),
                            content_rect.max,
                        );
                        let header_divider = header_rect.shrink2(vec2(24.0, 0.0));
                        if header_divider.width() > 0.0 {
                            ui.painter().hline(
                                header_divider.x_range(),
                                header_rect.bottom(),
                                Stroke::new(1.0_f32, RIM_SOFT),
                            );
                        }

                        let capsule_size = vec2(102.0, 28.0);
                        let capsule_rect = Rect::from_min_size(
                            pos2(
                                header_rect.right() - 20.0 - capsule_size.x,
                                header_rect.top() + 14.0,
                            ),
                            capsule_size,
                        );
                        let window_action = draw_window_controls(ui, capsule_rect, is_maximized);

                        let drag_rect = Rect::from_min_max(
                            header_rect.min,
                            pos2(
                                (capsule_rect.left() - 8.0).max(header_rect.left()),
                                header_rect.bottom(),
                            ),
                        );
                        handle_window_drag(
                            ctx,
                            ui,
                            drag_rect,
                            "aurix-settings-header-drag",
                            is_maximized,
                            !resizing,
                        );

                        let title_rect = Rect::from_min_max(
                            pos2(header_rect.left() + 24.0, header_rect.top() + 16.0),
                            pos2(
                                (capsule_rect.left() - 12.0).max(header_rect.left() + 24.0),
                                (header_rect.bottom() - 8.0).max(header_rect.top() + 16.0),
                            ),
                        );
                        ui.scope_builder(UiBuilder::new().max_rect(title_rect), |ui| {
                            ui.set_clip_rect(ui.clip_rect().intersect(title_rect));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(self.section.title())
                                        .size(18.0)
                                        .strong()
                                        .color(TEXT),
                                )
                                .selectable(false)
                                .truncate(),
                            );
                            ui.add_space(3.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(self.section.subtitle())
                                        .size(12.5)
                                        .color(MUTED),
                                )
                                .selectable(false)
                                .truncate(),
                            );
                        });

                        match window_action {
                            Some(WindowControl::Minimize) => {
                                ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                            }
                            Some(WindowControl::ToggleFullscreen) => {
                                ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                            }
                            Some(WindowControl::Close) => {
                                close_requested = true;
                                return;
                            }
                            None => {}
                        }

                        let body_inner = body_rect.shrink2(vec2(24.0, 16.0));
                        ui.scope_builder(
                            UiBuilder::new().max_rect(body_inner),
                            |ui| {
                                ui.set_clip_rect(ui.clip_rect().intersect(body_inner));
                                apply_settings_style(ui);
                                egui::ScrollArea::vertical()
                                    .id_salt(("aurix-settings-scroll", self.section as u8))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| draw(ui, self.section));
                            },
                        );
                    });

                if close_requested {
                    self.close(ctx);
                }
            },
        );
    }

    fn close(&mut self, ctx: &Context) {
        self.open = false;
        self.themed = false;
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

fn handle_window_resize(ctx: &Context, shell: Rect, is_maximized: bool) -> bool {
    if is_maximized {
        return false;
    }
    let (hover_pos, primary_pressed) =
        ctx.input(|input| (input.pointer.hover_pos(), input.pointer.primary_pressed()));
    let Some(pos) = hover_pos else {
        return false;
    };
    let edge = 5.0;
    let left = pos.x <= shell.left() + edge;
    let right = pos.x >= shell.right() - edge;
    let top = pos.y <= shell.top() + edge;
    let bottom = pos.y >= shell.bottom() - edge;
    let resize = match (left, right, top, bottom) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, _, _, _) => Some((ResizeDirection::West, CursorIcon::ResizeWest)),
        (_, true, _, _) => Some((ResizeDirection::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeNorth)),
        (_, _, _, true) => Some((ResizeDirection::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((direction, cursor)) = resize {
        ctx.set_cursor_icon(cursor);
        if primary_pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
        return true;
    }
    false
}

fn handle_window_drag(
    ctx: &Context,
    ui: &mut Ui,
    rect: Rect,
    id: &'static str,
    is_maximized: bool,
    enabled: bool,
) {
    if !enabled || !rect.is_positive() {
        return;
    }
    let response = ui.interact(rect, egui::Id::new(id), Sense::click_and_drag());
    if response.drag_started_by(PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    } else if response.double_clicked_by(PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
    }
}

fn draw_window_controls(ui: &mut Ui, capsule_rect: Rect, is_maximized: bool) -> Option<WindowControl> {
    ui.painter().rect(
        capsule_rect,
        14,
        ISLAND_SURFACE,
        Stroke::new(1.0_f32, RIM),
        StrokeKind::Inside,
    );
    let inner = capsule_rect.shrink2(vec2(3.0, 3.0));
    let slot_width = inner.width() / 3.0;
    let mut clicked = None;

    let items = [
        (
            "minimize",
            WindowControl::Minimize,
            "缩小",
            CornerRadius {
                nw: 11,
                sw: 11,
                ne: 5,
                se: 5,
            },
        ),
        (
            "fullscreen",
            WindowControl::ToggleFullscreen,
            if is_maximized { "退出全屏" } else { "全屏" },
            CornerRadius::same(5),
        ),
        (
            "close",
            WindowControl::Close,
            "关闭",
            CornerRadius {
                nw: 5,
                sw: 5,
                ne: 11,
                se: 11,
            },
        ),
    ];

    for (index, (id, control, tooltip, radius)) in items.into_iter().enumerate() {
        let slot = Rect::from_min_max(
            pos2(inner.left() + slot_width * index as f32, inner.top()),
            pos2(inner.left() + slot_width * (index + 1) as f32, inner.bottom()),
        );
        if index > 0 {
            ui.painter().line_segment(
                [
                    pos2(slot.left(), inner.center().y - 6.0),
                    pos2(slot.left(), inner.center().y + 6.0),
                ],
                Stroke::new(1.0_f32, RIM_SOFT),
            );
        }
        let widget_id = ui.id().with(("aurix-window-control", id));
        let response = ui.interact(slot, widget_id, Sense::click());
        let hover_t = ui
            .ctx()
            .animate_bool_responsive(widget_id.with("hover"), response.hovered());
        let is_close = matches!(control, WindowControl::Close);

        if hover_t > 0.01 {
            let hover_fill = if is_close {
                CORAL.gamma_multiply(0.22 * hover_t)
            } else {
                ISLAND_HOVER.gamma_multiply(hover_t)
            };
            ui.painter().rect_filled(slot.shrink(0.5), radius, hover_fill);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                slot.shrink(0.5),
                radius,
                Stroke::new(1.0_f32, if is_close { CORAL } else { MINT }),
                StrokeKind::Inside,
            );
        }

        let icon_color = match control {
            WindowControl::Minimize => MUTED.lerp_to_gamma(TEXT, hover_t),
            WindowControl::ToggleFullscreen => {
                let base = if is_maximized { MINT } else { MUTED };
                base.lerp_to_gamma(if is_maximized { MINT } else { TEXT }, hover_t)
            }
            WindowControl::Close => MUTED.lerp_to_gamma(CORAL, hover_t),
        };
        let center = slot.center();
        let stroke = Stroke::new(1.45_f32, icon_color);
        match control {
            WindowControl::Minimize => {
                ui.painter().line_segment(
                    [pos2(center.x - 4.5, center.y), pos2(center.x + 4.5, center.y)],
                    stroke,
                );
            }
            WindowControl::ToggleFullscreen => {
                if is_maximized {
                    let back = Rect::from_center_size(center + vec2(1.5, -1.5), vec2(7.0, 7.0));
                    let front = Rect::from_center_size(center + vec2(-1.5, 1.5), vec2(7.0, 7.0));
                    ui.painter().rect_stroke(back, 1, stroke, StrokeKind::Middle);
                    ui.painter().rect_filled(front, 1, ISLAND_SURFACE);
                    ui.painter().rect_stroke(front, 1, stroke, StrokeKind::Middle);
                } else {
                    let box_rect = Rect::from_center_size(center, vec2(8.5, 8.5));
                    ui.painter()
                        .rect_stroke(box_rect, 2, stroke, StrokeKind::Middle);
                }
            }
            WindowControl::Close => {
                ui.painter().line_segment(
                    [center - vec2(4.0, 4.0), center + vec2(4.0, 4.0)],
                    stroke,
                );
                ui.painter().line_segment(
                    [center + vec2(4.0, -4.0), center + vec2(-4.0, 4.0)],
                    stroke,
                );
            }
        }

        if response.on_hover_text(tooltip).clicked() {
            clicked = Some(control);
        }
    }

    clicked
}

fn draw_sidebar(
    ctx: &Context,
    ui: &mut Ui,
    current: &mut SettingsSection,
    is_maximized: bool,
    drag_enabled: bool,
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
        icon(ui.painter(), Icon::Settings, badge_rect.center(), 13.0, MINT);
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
            ui.painter().rect(
                rect,
                9,
                ISLAND_ACTIVE,
                Stroke::new(1.0_f32, MINT.gamma_multiply(0.42)),
                StrokeKind::Inside,
            );
            let indicator = egui::Rect::from_min_size(
                pos2(rect.left() + 4.0, rect.center().y - 7.0),
                vec2(3.0, 14.0),
            );
            ui.painter().rect_filled(indicator, 2, MINT);
        } else if hover_t > 0.01 {
            ui.painter()
                .rect_filled(rect, 9, ISLAND_HOVER.gamma_multiply(hover_t));
        }
        if response.has_focus() {
            ui.painter()
                .rect_stroke(rect, 9, Stroke::new(1.0_f32, MINT), StrokeKind::Inside);
        }

        let icon_color = if selected {
            MINT
        } else if response.hovered() {
            TEXT
        } else {
            MUTED
        };
        let text_color = if selected || response.hovered() {
            TEXT
        } else {
            MUTED
        };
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

        if response.clicked() {
            *current = section;
        }
        ui.add_space(4.0);
    }

    ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
        ui.label(RichText::new("Esc 关闭设置窗口").size(11.5).color(DIM));
    });
}

fn apply_settings_style(ui: &mut Ui) {
    let style = ui.style_mut();
    style.spacing.item_spacing = vec2(8.0, 8.0);
    let visuals = &mut style.visuals;
    visuals.extreme_bg_color = ISLAND_FIELD;
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, MINT);
    visuals.selection.bg_fill = ISLAND_ACTIVE;
    visuals.selection.stroke = Stroke::new(1.0_f32, MINT);

    visuals.widgets.noninteractive.bg_fill = ISLAND_SURFACE;
    visuals.widgets.noninteractive.weak_bg_fill = ISLAND_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, RIM_SOFT);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = ISLAND_FIELD;
    visuals.widgets.inactive.weak_bg_fill = ISLAND_FIELD;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, RIM_SOFT);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = ISLAND_HOVER;
    visuals.widgets.hovered.weak_bg_fill = ISLAND_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, RIM);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = ISLAND_ACTIVE;
    visuals.widgets.active.weak_bg_fill = ISLAND_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, MINT.gamma_multiply(0.55));
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
}

pub(super) fn hairline(ui: &mut Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, RIM_SOFT));
}

pub(super) fn row_divider(ui: &mut Ui) {
    ui.add_space(6.0);
    hairline(ui);
    ui.add_space(6.0);
}

pub(super) fn section_card(
    ui: &mut Ui,
    title: &str,
    subtitle: Option<&str>,
    header_action: Option<&mut dyn FnMut(&mut Ui)>,
    body: impl FnOnce(&mut Ui),
) {
    egui::Frame::NONE
        .fill(ISLAND_SURFACE)
        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(12)
        .inner_margin(16)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(title).size(14.5).strong().color(TEXT));
                    if let Some(subtitle) = subtitle {
                        ui.add_space(2.0);
                        ui.label(RichText::new(subtitle).size(12.0).color(MUTED));
                    }
                });
                if let Some(action) = header_action {
                    ui.with_layout(Layout::right_to_left(Align::Center), action);
                }
            });
            ui.add_space(10.0);
            hairline(ui);
            ui.add_space(10.0);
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
    let gap = 14.0;
    let text_width = (total_width - control_width - gap).max(120.0);
    ui.horizontal(|ui| {
        let left = ui.allocate_ui_with_layout(
            vec2(text_width, 0.0),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_width(text_width);
                ui.label(RichText::new(title).size(13.5).color(TEXT));
                if let Some(desc) = description {
                    ui.add_space(2.0);
                    ui.add(egui::Label::new(RichText::new(desc).size(12.0).color(MUTED)).wrap());
                }
            },
        );
        ui.allocate_ui_with_layout(
            vec2(control_width, left.response.rect.height().max(26.0)),
            Layout::right_to_left(Align::Center),
            control,
        );
    });
}

pub(super) fn toggle_switch(ui: &mut Ui, value: &mut bool, enabled: bool) -> egui::Response {
    let desired_size = vec2(38.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(
        desired_size,
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    if enabled && response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, *value, "")
    });
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *value);
        let track_bg = ISLAND_FIELD.lerp_to_gamma(MINT.gamma_multiply(0.28), how_on);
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
            (if response.hovered() { TEXT } else { MUTED }).lerp_to_gamma(MINT, how_on)
        } else {
            DIM
        };
        let thumb_radius = radius - 3.5;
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

pub(super) fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> egui::Response {
    let color = if enabled { MINT } else { MUTED };
    let fill = if enabled {
        ISLAND_ACTIVE
    } else {
        ISLAND_FIELD
    };
    let stroke = if enabled {
        Stroke::new(1.0_f32, MINT.gamma_multiply(0.45))
    } else {
        Stroke::new(1.0_f32, RIM_SOFT)
    };
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).size(12.5).color(color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(8)
            .min_size(vec2(0.0, 28.0)),
    )
}

pub(super) fn secondary_button(ui: &mut Ui, text: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(RichText::new(text).size(12.5).color(if enabled {
            TEXT
        } else {
            MUTED
        }))
        .fill(ISLAND_FIELD)
        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(8)
        .min_size(vec2(0.0, 28.0)),
    )
}

pub(super) fn status_banner(ui: &mut Ui, status: Result<&str, &str>) {
    let (color, message) = match status {
        Ok(msg) => (MINT, msg),
        Err(msg) => (CORAL, msg),
    };
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.10))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.32)))
        .corner_radius(8)
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(egui::Label::new(RichText::new(message).size(12.0).color(color)).wrap());
        });
}

fn draw_keycaps(ui: &mut Ui, shortcut: Shortcut) {
    let formatted = shortcut.to_string();
    let parts: Vec<&str> = formatted.split('+').collect();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (index, part) in parts.iter().enumerate() {
            if index > 0 {
                ui.label(RichText::new("+").size(11.5).color(DIM));
            }
            egui::Frame::NONE
                .fill(ISLAND_FIELD)
                .stroke(Stroke::new(1.0_f32, RIM))
                .corner_radius(6)
                .inner_margin(Margin::symmetric(7, 2))
                .show(ui, |ui| {
                    ui.label(RichText::new(*part).size(11.5).strong().color(CYAN));
                });
        }
    });
}

pub struct ShortcutSettings {
    fields: [(String, Option<Result<(), String>>); 1],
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
        Self { fields }
    }

    pub fn draw(&mut self, ui: &mut Ui, settings: Option<&mut Settings>, hotkey: &mut Hotkey) {
        let mut settings = settings;
        section_card(
            ui,
            "热键绑定",
            Some("输入组合键名称（如 Ctrl+Alt+A、Alt+X、Ctrl+F9），保存后立即生效。"),
            None,
            |ui| {
                for (index, action) in ShortcutAction::ALL.into_iter().enumerate() {
                    if index > 0 {
                        row_divider(ui);
                    }
                    let default_text = action.default_shortcut().to_string();
                    let (text, status) = &mut self.fields[action as usize];
                    let parsed = text.trim().parse::<Shortcut>().ok();

                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(RichText::new(action.label()).size(13.5).strong().color(TEXT));
                            ui.label(
                                RichText::new(format!("默认热键：{default_text}"))
                                    .size(11.5)
                                    .color(MUTED),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if let Some(shortcut) = parsed {
                                draw_keycaps(ui, shortcut);
                            } else {
                                egui::Frame::NONE
                                    .fill(CORAL.gamma_multiply(0.12))
                                    .stroke(Stroke::new(1.0_f32, CORAL.gamma_multiply(0.32)))
                                    .corner_radius(6)
                                    .inner_margin(Margin::symmetric(8, 2))
                                    .show(ui, |ui| {
                                        ui.label(RichText::new("格式未完成").size(11.5).color(CORAL));
                                    });
                            }
                        });
                    });

                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let editor = ui.add_enabled(
                            settings.is_some(),
                            egui::TextEdit::singleline(text)
                                .id_salt(action.settings_key())
                                .hint_text("例如 Alt+X")
                                .desired_width(220.0),
                        );
                        if editor.changed() && matches!(status, Some(Ok(()))) {
                            *status = None;
                        }
                        let submit_enter =
                            editor.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                        if let Some(settings) = settings.as_deref_mut() {
                            if primary_button(ui, "保存", true).clicked() || submit_enter {
                                *status = Some(save_shortcut(action, text, settings, hotkey));
                            }
                            let is_default = text.trim() == default_text;
                            if secondary_button(ui, "恢复默认", !is_default).clicked() {
                                *text = default_text;
                                *status = Some(save_shortcut(action, text, settings, hotkey));
                            }
                        }
                    });

                    if let Some(result) = status {
                        ui.add_space(10.0);
                        match result {
                            Ok(()) => status_banner(ui, Ok("快捷键已保存并生效。")),
                            Err(message) => status_banner(ui, Err(message.as_str())),
                        }
                    }
                }
            },
        );

        ui.add_space(12.0);
        section_card(
            ui,
            "组合键格式参考",
            Some("请使用“修饰键 + 主键”的组合形式。"),
            None,
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("修饰键：").size(12.0).color(MUTED));
                    for modifier in ["Ctrl", "Alt", "Shift", "Win"] {
                        egui::Frame::NONE
                            .fill(ISLAND_FIELD)
                            .stroke(Stroke::new(1.0_f32, RIM_SOFT))
                            .corner_radius(6)
                            .inner_margin(Margin::symmetric(7, 2))
                            .show(ui, |ui| {
                                ui.label(RichText::new(modifier).size(11.5).color(TEXT));
                            });
                    }
                });
                ui.add_space(6.0);
                ui.label(
                    RichText::new("常用主键：字母 A–Z、数字 0–9、功能键 F1–F24，以及 Space、Tab、Enter。")
                        .size(12.0)
                        .color(MUTED),
                );
            },
        );
    }
}

fn save_shortcut(
    action: ShortcutAction,
    text: &mut String,
    settings: &mut Settings,
    hotkey: &mut Hotkey,
) -> Result<(), String> {
    let shortcut = text.parse::<Shortcut>().map_err(str::to_owned)?;
    let canonical = shortcut.to_string();
    hotkey
        .rebind(action, shortcut, || {
            settings.save(&[(action.settings_key(), &canonical)])
        })
        .map_err(|error| error.to_string())?;
    *text = canonical;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Appearance {
    pub shelf: bool,
    pub system_usage: bool,
    pub power_saving: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            shelf: true,
            system_usage: true,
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
            system_usage: read("appearance.system_usage", defaults.system_usage)?,
            power_saving: read("appearance.power_saving", defaults.power_saving)?,
        })
    }

    fn save(self, settings: &mut Settings) -> std::io::Result<()> {
        settings.save(&[
            ("appearance.shelf", self.shelf.to_string().as_str()),
            (
                "appearance.system_usage",
                self.system_usage.to_string().as_str(),
            ),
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

        section_card(
            ui,
            "界面与动效",
            Some("所有改动会立即同步到桌面悬浮组件。"),
            None,
            |ui| {
                setting_row(
                    ui,
                    "显示资源架",
                    Some("在屏幕侧边显示可快速拖拽文件和应用的悬浮资料架。"),
                    52.0,
                    |ui| {
                        toggle_switch(ui, &mut next.shelf, editable);
                    },
                );
                row_divider(ui);
                setting_row(
                    ui,
                    "在资源架显示系统监控",
                    Some("实时显示当前设备的 CPU 与内存使用情况。"),
                    52.0,
                    |ui| {
                        toggle_switch(ui, &mut next.system_usage, editable);
                    },
                );
                row_divider(ui);
                setting_row(
                    ui,
                    "节能动画",
                    Some("静置时停止 Logo、状态指示和频谱动画，降低后台占用。"),
                    52.0,
                    |ui| {
                        toggle_switch(ui, &mut next.power_saving, editable);
                    },
                );

                if let Some(error) = &self.appearance_error {
                    ui.add_space(10.0);
                    status_banner(ui, Err(error.as_str()));
                }
            },
        );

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

        ui.add_space(12.0);
        section_card(
            ui,
            "系统启动",
            Some("管理 Windows 登录后的后台启动行为。"),
            None,
            |ui| {
                match &mut self.startup {
                    Ok(current) => {
                        let mut new = *current;
                        setting_row(
                            ui,
                            "登录 Windows 时在后台启动 AURIX",
                            Some("启动后保持在系统托盘静默运行，随时响应全局快捷键。"),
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
            },
        );
    }
}

#[cfg(test)]
#[test]
fn appearance_defaults_and_all_toggles_round_trip() {
    let mut settings = Settings::open(":memory:".into()).unwrap();
    assert_eq!(Appearance::load(&settings).unwrap(), Appearance::default());
    let changed = Appearance {
        shelf: false,
        system_usage: false,
        power_saving: true,
    };
    changed.save(&mut settings).unwrap();
    assert_eq!(Appearance::load(&settings).unwrap(), changed);
}
