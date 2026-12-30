use std::hash::Hash;

use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, Layout, PointerButton, Rect,
    RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, ViewportBuilder, ViewportCommand,
    pos2, vec2,
};
use eframe::egui::viewport::ResizeDirection;

use super::{
    CORAL, ISLAND_BG, ISLAND_HOVER, ISLAND_SURFACE, MINT, MUTED, RIM, RIM_SOFT, TEXT,
    widgets::{Icon, icon},
};

use aurix_plugin_sdk::theme::{WINDOW_BUTTON_HEIGHT, WINDOW_BUTTON_WIDTH, WINDOW_HEADER};

fn pin_id(id: egui::ViewportId) -> egui::Id {
    egui::Id::new(("locked-panel", id))
}

fn pinned(ctx: &Context, id: egui::ViewportId) -> bool {
    ctx.data(|data| data.get_temp(pin_id(id)).unwrap_or(false))
}

pub(crate) fn minimize_panel(ctx: &Context, id: egui::ViewportId) {
    if !pinned(ctx, id) {
        ctx.send_viewport_cmd_to(id, ViewportCommand::Minimized(true));
    }
}

pub(crate) fn take_panel_press(ctx: &Context) -> Option<egui::ViewportId> {
    ctx.data_mut(|data| data.remove_temp(egui::Id::new("panel-press")))
}

// A new native viewport can report `false` before Windows grants it focus.
// Only a transition away from confirmed focus dismisses a context menu.
#[derive(Default)]
pub(super) enum SidePanelFocus {
    #[default]
    Opening,
    Waiting,
    Focused,
}

impl SidePanelFocus {
    pub(super) fn should_close(&mut self, ctx: &Context, is_menu: bool) -> bool {
        if is_menu && matches!(self, Self::Opening) {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            *self = Self::Waiting;
        }
        ctx.input_mut(|input| {
            if is_menu {
                match input.viewport().focused {
                    Some(true) => *self = Self::Focused,
                    Some(false) if matches!(self, Self::Focused) => return true,
                    _ => {}
                }
            }
            input.viewport().close_requested()
                || input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
        })
    }
}

pub(super) const CAPSULE_SIZE: Vec2 = vec2((4 * WINDOW_BUTTON_WIDTH) as f32, WINDOW_BUTTON_HEIGHT as f32);

#[derive(Clone, Copy)]
pub(super) struct WindowFrameState {
    pub drag_enabled: bool,
}

pub(super) struct WindowOutcome<R> {
    pub close_requested: bool,
    pub body: Option<R>,
}

pub(super) struct WindowLayout {
    drag_id: egui::Id,
    header_height: f32,
    header_padding_x: f32,
    title_top_margin: f32,
    title_bottom_margin: f32,
    title_right_gap: f32,
    capsule_top: Option<f32>,
    capsule_right_margin: f32,
    body_padding: Vec2,
    header_layout: Layout,
}

impl WindowLayout {
    pub(super) fn new(drag_id: impl Hash) -> Self {
        Self {
            drag_id: egui::Id::new(drag_id),
            header_height: WINDOW_HEADER as f32,
            header_padding_x: 16.0,
            title_top_margin: 0.0,
            title_bottom_margin: 0.0,
            title_right_gap: 8.0,
            capsule_top: None,
            capsule_right_margin: 16.0,
            body_padding: vec2(16.0, 16.0),
            header_layout: Layout::left_to_right(Align::Center),
        }
    }

    pub(super) fn header_height(mut self, height: f32) -> Self {
        self.header_height = height;
        self
    }

    pub(super) fn header_padding_x(mut self, padding: f32) -> Self {
        self.header_padding_x = padding;
        self
    }

    pub(super) fn title_margins(mut self, top: f32, bottom: f32, right_gap: f32) -> Self {
        self.title_top_margin = top;
        self.title_bottom_margin = bottom;
        self.title_right_gap = right_gap;
        self
    }

    pub(super) fn capsule_inset(mut self, top: Option<f32>, right_margin: f32) -> Self {
        self.capsule_top = top;
        self.capsule_right_margin = right_margin;
        self
    }

    pub(super) fn body_padding(mut self, padding: Vec2) -> Self {
        self.body_padding = padding;
        self
    }

    pub(super) fn header_layout(mut self, layout: Layout) -> Self {
        self.header_layout = layout;
        self
    }

    /// Renders a borderless window with an icon badge, title, top-right control capsule, and body.
    pub(super) fn show_titled<R>(
        self,
        ctx: &Context,
        badge_icon: Icon,
        title: &str,
        draw_body: impl FnOnce(&mut Ui) -> R,
    ) -> WindowOutcome<R> {
        self.show(
            ctx,
            |ui| draw_title_badge(ui, badge_icon, title),
            draw_body,
        )
    }

    /// Renders a borderless window with a custom header, top-right control capsule, and body.
    pub(super) fn show<R>(
        self,
        ctx: &Context,
        draw_header: impl FnOnce(&mut Ui),
        draw_body: impl FnOnce(&mut Ui) -> R,
    ) -> WindowOutcome<R> {
        self.show_inner(
            ctx,
            None::<(f32, Vec2, fn(&mut Ui, WindowFrameState))>,
            |ui, _| draw_header(ui),
            |ui, _| draw_body(ui),
        )
    }

    /// Renders a borderless window with a left sidebar, custom header, top-right capsule, and body.
    pub(super) fn show_with_sidebar<S, R>(
        self,
        ctx: &Context,
        sidebar_width: f32,
        sidebar_padding: Vec2,
        draw_sidebar: impl FnOnce(&mut Ui, WindowFrameState) -> S,
        draw_header: impl FnOnce(&mut Ui, &S),
        draw_body: impl FnOnce(&mut Ui, &S) -> R,
    ) -> WindowOutcome<R> {
        self.show_inner(
            ctx,
            Some((sidebar_width, sidebar_padding, draw_sidebar)),
            |ui, state| draw_header(ui, state.expect("sidebar state")),
            |ui, state| draw_body(ui, state.expect("sidebar state")),
        )
    }

    fn show_inner<S, R>(
        self,
        ctx: &Context,
        sidebar: Option<(f32, Vec2, impl FnOnce(&mut Ui, WindowFrameState) -> S)>,
        draw_header: impl FnOnce(&mut Ui, Option<&S>),
        draw_body: impl FnOnce(&mut Ui, Option<&S>) -> R,
    ) -> WindowOutcome<R> {
        let is_maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        // A resize may arrive before the compositor presents the first frame
        // at the new size. Queue one more frame, including for Win+Up/Down.
        let size = (ctx.viewport_rect().size(), ctx.pixels_per_point(), is_maximized);
        let key = egui::Id::new(("panel-size", ctx.viewport_id()));
        let changed = ctx.data_mut(|data| {
            let last = data.get_temp_mut_or_insert_with(key, || size);
            std::mem::replace(last, size) != size
        });
        if changed {
            ctx.request_repaint();
        }
        if ctx.input(|input| input.pointer.any_pressed()) {
            let id = ctx.viewport_id();
            ctx.data_mut(|data| data.insert_temp(egui::Id::new("panel-press"), id));
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let (shell, radius) = draw_window_shell(ui, is_maximized);
                draw_window_border(ui, shell, radius);
                let resizing = handle_window_resize(ctx, shell, is_maximized);
                let state = WindowFrameState {
                    drag_enabled: !resizing,
                };

                let (content_rect, sidebar_state) =
                    if let Some((sidebar_width, sidebar_padding, draw_sidebar)) = sidebar {
                        let sidebar_rect = Rect::from_min_max(
                            shell.min,
                            pos2((shell.left() + sidebar_width).min(shell.right()), shell.bottom()),
                        );
                        let content_rect =
                            Rect::from_min_max(pos2(sidebar_rect.right(), shell.top()), shell.max);
                        ui.painter().vline(
                            sidebar_rect.right(),
                            shell.y_range(),
                            Stroke::new(1.0_f32, RIM_SOFT),
                        );
                        let sidebar_inner = sidebar_rect.shrink2(sidebar_padding);
                        let sidebar_state = ui
                            .scope_builder(UiBuilder::new().max_rect(sidebar_inner), |ui| {
                                ui.set_clip_rect(ui.clip_rect().intersect(sidebar_inner));
                                draw_sidebar(ui, state)
                            })
                            .inner;
                        (content_rect, Some(sidebar_state))
                    } else {
                        (shell, None)
                    };

                let header_rect = Rect::from_min_max(
                    content_rect.min,
                    pos2(
                        content_rect.right(),
                        (content_rect.top() + self.header_height).min(content_rect.bottom()),
                    ),
                );
                let body_rect = Rect::from_min_max(
                    pos2(content_rect.left(), header_rect.bottom()),
                    content_rect.max,
                );
                let divider = header_rect.shrink2(vec2(self.header_padding_x, 0.0));
                if divider.width() > 0.0 {
                    ui.painter().hline(
                        divider.x_range(),
                        header_rect.bottom(),
                        Stroke::new(1.0_f32, RIM_SOFT),
                    );
                }

                let capsule_y = match self.capsule_top {
                    Some(offset) => header_rect.top() + offset,
                    None => header_rect.top() + (self.header_height - CAPSULE_SIZE.y) * 0.5,
                };
                let capsule_rect = Rect::from_min_size(
                    pos2(
                        header_rect.right() - self.capsule_right_margin - CAPSULE_SIZE.x,
                        capsule_y,
                    ),
                    CAPSULE_SIZE,
                );
                match draw_window_controls(ui, capsule_rect, is_maximized) {
                    Some(WindowControl::Pin) => {
                        let id = ctx.viewport_id();
                        let locked = pinned(ctx, id);
                        ctx.data_mut(|data| data.insert_temp(pin_id(id), !locked));
                    }
                    Some(WindowControl::Minimize) => {
                        ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                    }
                    Some(WindowControl::ToggleMaximize) => {
                        toggle_maximized(ctx);
                    }
                    Some(WindowControl::Close) => {
                        return WindowOutcome {
                            close_requested: true,
                            body: None,
                        };
                    }
                    None => {}
                }

                let controls_left = (capsule_rect.left() - 8.0).max(header_rect.left());
                let title_left = header_rect.left() + self.header_padding_x;
                let title_top = header_rect.top() + self.title_top_margin;
                let title_rect = Rect::from_min_max(
                    pos2(title_left, title_top),
                    pos2(
                        (capsule_rect.left() - self.title_right_gap).max(title_left),
                        (header_rect.bottom() - self.title_bottom_margin).max(title_top),
                    ),
                );
                ui.scope_builder(
                    UiBuilder::new()
                        .max_rect(title_rect)
                        .layout(self.header_layout),
                    |ui| {
                        ui.set_clip_rect(ui.clip_rect().intersect(title_rect));
                        draw_header(ui, sidebar_state.as_ref());
                    },
                );

                let drag_rect = Rect::from_min_max(
                    header_rect.min,
                    pos2(controls_left, header_rect.bottom()),
                );
                handle_window_drag(
                    ctx,
                    ui,
                    drag_rect,
                    self.drag_id,
                    state.drag_enabled,
                );

                let body_inner = body_rect.shrink2(self.body_padding);
                let body = ui
                    .scope_builder(UiBuilder::new().max_rect(body_inner), |ui| {
                        ui.set_clip_rect(ui.clip_rect().intersect(body_inner));
                        draw_body(ui, sidebar_state.as_ref())
                    })
                    .inner;
                WindowOutcome {
                    close_requested: false,
                    body: Some(body),
                }
            })
            .inner
    }
}

pub(super) fn borderless_viewport(title: &str, size: Vec2, min_size: Vec2) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(size)
        .with_min_inner_size(min_size)
        .with_always_on_top()
        .with_decorations(false)
        .with_transparent(true)
        .with_visible(false)
        .with_drag_and_drop(false)
}

pub(super) fn draw_title_badge(ui: &mut Ui, badge_icon: Icon, title: &str) {
    ui.spacing_mut().item_spacing.x = 8.0;
    let (badge_rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
    ui.painter().rect(
        badge_rect,
        8,
        MINT.gamma_multiply(0.12),
        Stroke::NONE,
        StrokeKind::Inside,
    );
    icon(ui.painter(), badge_icon, badge_rect.center(), 16.0, MINT);
    ui.add(
        egui::Label::new(RichText::new(title).size(16.0).strong().color(TEXT))
            .selectable(false)
            .truncate(),
    );
}

#[derive(Clone, Copy)]
pub(super) enum WindowControl {
    Pin,
    Minimize,
    ToggleMaximize,
    Close,
}

pub(super) fn draw_window_shell(ui: &Ui, is_maximized: bool) -> (Rect, CornerRadius) {
    const RADIUS: u8 = 16;
    crate::platform::round_viewport(ui.ctx(), RADIUS);
    // The SetWindowRgn fallback clips the entire window. An inset here
    // would expose a strip of the opaque clear color around the shell.
    let shell = ui.max_rect();
    let radius = if is_maximized {
        CornerRadius::ZERO
    } else {
        CornerRadius::same(RADIUS)
    };
    ui.painter().rect_filled(shell, radius, ISLAND_BG);
    (shell, radius)
}

pub(super) fn draw_window_border(ui: &Ui, shell: Rect, radius: CornerRadius) {
    if radius == CornerRadius::ZERO {
        return;
    }
    ui.painter().rect_stroke(
        shell,
        radius,
        Stroke::new(1.1_f32, ISLAND_BG.blend(RIM)),
        StrokeKind::Inside,
    );
    let inset = f32::from(radius.nw);
    if shell.width() > 2.0 * inset {
        ui.painter().line_segment(
            [
                pos2(shell.left() + inset, shell.top() + 0.5),
                pos2(shell.right() - inset, shell.top() + 0.5),
            ],
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(255, 255, 255, 30),
            ),
        );
    }
}

pub(super) fn handle_window_resize(ctx: &Context, shell: Rect, is_maximized: bool) -> bool {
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

fn toggle_maximized(ctx: &Context) {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    ctx.request_repaint();
}

pub(super) fn handle_window_drag(
    ctx: &Context,
    ui: &mut Ui,
    rect: Rect,
    id: impl Hash,
    enabled: bool,
) {
    if !enabled || !rect.is_positive() {
        return;
    }
    let response = ui.interact(rect, egui::Id::new(id), Sense::click_and_drag());
    if response.drag_started_by(PointerButton::Primary) {
        ctx.send_viewport_cmd(ViewportCommand::StartDrag);
    } else if response.double_clicked_by(PointerButton::Primary) {
        toggle_maximized(ctx);
    }
}

pub(super) fn draw_window_controls(
    ui: &mut Ui,
    capsule_rect: Rect,
    is_maximized: bool,
) -> Option<WindowControl> {
    ui.painter().rect(
        capsule_rect,
        14,
        ISLAND_SURFACE,
        Stroke::new(1.0_f32, RIM),
        StrokeKind::Inside,
    );
    let inner = capsule_rect.shrink2(vec2(3.0, 3.0));
    let mut clicked = None;

    let items = [
        (
            "pin",
            WindowControl::Pin,
            "置顶",
            CornerRadius {
                nw: 11,
                sw: 11,
                ne: 5,
                se: 5,
            },
        ),
        (
            "minimize",
            WindowControl::Minimize,
            "缩小",
            CornerRadius::same(5),
        ),
        (
            "maximize",
            WindowControl::ToggleMaximize,
            if is_maximized { "还原" } else { "最大化" },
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

    let slot_width = inner.width() / items.len() as f32;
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
            WindowControl::Pin if pinned(ui.ctx(), ui.ctx().viewport_id()) => MINT,
            WindowControl::Pin | WindowControl::Minimize => MUTED.lerp_to_gamma(TEXT, hover_t),
            WindowControl::ToggleMaximize => {
                let base = if is_maximized { MINT } else { MUTED };
                base.lerp_to_gamma(if is_maximized { MINT } else { TEXT }, hover_t)
            }
            WindowControl::Close => MUTED.lerp_to_gamma(CORAL, hover_t),
        };
        let center = slot.center();
        let stroke = Stroke::new(1.45_f32, icon_color);
        match control {
            WindowControl::Pin => icon(ui.painter(), Icon::Pin, center, 16., icon_color),
            WindowControl::Minimize => {
                ui.painter().line_segment(
                    [pos2(center.x - 4.5, center.y), pos2(center.x + 4.5, center.y)],
                    stroke,
                );
            }
            WindowControl::ToggleMaximize => {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_background_covers_the_viewport_on_maximize_and_restore() {
        let ctx = Context::default();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(560.0, 420.0));
        for (scale, maximized) in [(1.0, false), (1.25, true), (1.5, false)] {
            let mut input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let viewport = input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap();
            viewport.native_pixels_per_point = Some(scale);
            viewport.maximized = Some(maximized);
            let output = ctx.run(input, |ctx| {
                WindowLayout::new("test").show_titled(ctx, Icon::Terminal, "Test", |_| {});
            });
            let radius = CornerRadius::same(if maximized { 0 } else { 16 });
            assert!(output.shapes.iter().any(|item| matches!(
                &item.shape, egui::Shape::Rect(r)
                    if r.rect == screen && r.fill == ISLAND_BG && r.corner_radius == radius
            )));
        }
    }

    #[test]
    fn only_menus_close_after_confirmed_focus_loss() {
        let ctx = Context::default();
        let mut focus = SidePanelFocus::default();
        let mut frame = |focused, is_menu| {
            let mut input = egui::RawInput::default();
            input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().focused = focused;
            let mut close = false;
            let _ = ctx.run(input, |ctx| close = focus.should_close(ctx, is_menu));
            close
        };
        assert!(!frame(Some(false), true));
        assert!(!frame(Some(true), true));
        assert!(!frame(None, true));
        assert!(!frame(Some(false), false)); // Editor or notice in the same viewport.
        assert!(frame(Some(false), true));
    }

    #[test]
    #[ignore = "opens a native OpenGL window on the Windows desktop"]
    fn native_panel_maximizes_and_restores() {
        use std::time::{Duration, Instant};
        use winit::platform::windows::EventLoopBuilderExtWindows;

        const TITLE: &str = "AURIX · resize test";
        struct TestPanel {
            start: Instant,
            original: Option<(Vec2, [i32; 4])>,
            maximized: bool,
        }
        impl eframe::App for TestPanel {
            fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
                [0.; 4]
            }

            fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
                assert!(self.start.elapsed() < Duration::from_secs(10));
                let size = ctx.viewport_rect().size();
                use windows_sys::Win32::{Foundation::RECT, UI::WindowsAndMessaging::*};
                let h = if self.original.is_none() {
                    crate::platform::configure_named_panel(TITLE).unwrap()
                } else {
                    crate::platform::find_process_window(&TITLE.encode_utf16().chain([0]).collect::<Vec<_>>())
                };
                let zoomed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                let mut rect = RECT::default();
                assert_ne!(unsafe { GetWindowRect(h, &mut rect) }, 0);
                let bounds = [rect.left, rect.top, rect.right, rect.bottom];
                assert_eq!(unsafe { IsZoomed(h) } != 0, zoomed);
                WindowLayout::new("test").show_titled(ctx, Icon::Terminal, TITLE, |ui| {
                    ui.label("Resize test");
                });
                if let Some((original, saved)) = self.original {
                    if zoomed && !self.maximized && size != original
                        && self.start.elapsed() > Duration::from_millis(750)
                    {
                        crate::platform::panel::assert_maximized(h);
                        self.maximized = true;
                        toggle_maximized(ctx);
                    } else if self.maximized && !zoomed && (size - original).length() < 2.0 {
                        assert_eq!(bounds, saved);
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                } else {
                    self.original = Some((size, bounds));
                    toggle_maximized(ctx);
                }
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        let options = eframe::NativeOptions {
            viewport: borderless_viewport(TITLE, vec2(480., 320.), vec2(320., 240.))
                .with_visible(true),
            event_loop_builder: Some(Box::new(|builder| { builder.with_any_thread(true); })),
            ..Default::default()
        };
        eframe::run_native(TITLE, options, Box::new(|_| Ok(Box::new(TestPanel {
            start: Instant::now(), original: None, maximized: false,
        })))).unwrap();
    }

    #[test]
    fn only_unlocked_panels_receive_minimize_commands() {
        let ctx = Context::default();
        let id = egui::ViewportId::ROOT;
        for locked in [false, true, false] {
            let output = ctx.run(Default::default(), |ctx| {
                ctx.data_mut(|data| data.insert_temp(pin_id(id), locked));
                minimize_panel(ctx, id);
            });
            let minimized = output.viewport_output[&id].commands.iter()
                .any(|cmd| matches!(cmd, ViewportCommand::Minimized(true)));
            assert_eq!(minimized, !locked);
        }
    }

    #[test]
    fn titled_layout_renders_body_and_handles_capsule_close() {
        let ctx = Context::default();
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(560.0, 420.0));
        let mut raw = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };

        let mut outcome = None;
        let _ = ctx.run(raw.clone(), |ctx| {
            outcome = Some(WindowLayout::new("test-titled").show_titled(
                ctx,
                Icon::Terminal,
                "测试面板",
                |ui| {
                    assert!(ui.max_rect().width() > 400.0);
                    assert!(ui.max_rect().height() > 300.0);
                    42usize
                },
            ));
        });
        let outcome = outcome.unwrap();
        assert!(!outcome.close_requested);
        assert_eq!(outcome.body, Some(42));

        // Click the close slot (rightmost quarter of the capsule at top-right).
        let close_pos = pos2(560.0 - 16.0 - 16.0, 24.0);
        raw.events.push(egui::Event::PointerMoved(close_pos));
        raw.events.push(egui::Event::PointerButton {
            pos: close_pos,
            button: PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = ctx.run(raw.clone(), |ctx| {
            let _ = WindowLayout::new("test-titled").show_titled(
                ctx,
                Icon::Terminal,
                "测试面板",
                |_| {},
            );
        });

        assert_eq!(take_panel_press(&ctx), Some(egui::ViewportId::ROOT));
        assert_eq!(take_panel_press(&ctx), None);
        raw.events.clear();
        raw.events.push(egui::Event::PointerButton {
            pos: close_pos,
            button: PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        let mut closed_outcome = None;
        let _ = ctx.run(raw, |ctx| {
            closed_outcome = Some(WindowLayout::new("test-titled").show_titled(
                ctx,
                Icon::Terminal,
                "测试面板",
                |_| unreachable!("body should not run when closing"),
            ));
        });
        let closed_outcome = closed_outcome.unwrap();
        assert!(closed_outcome.close_requested);
        assert_eq!(closed_outcome.body, None);
    }

    #[test]
    fn sidebar_layout_propagates_sidebar_state_to_header_and_body() {
        let ctx = Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(760.0, 560.0))),
            ..Default::default()
        };
        let mut outcome = None;
        let _ = ctx.run(raw, |ctx| {
            outcome = Some(
                WindowLayout::new("test-sidebar")
                    .header_height(72.0)
                    .show_with_sidebar(
                        ctx,
                        192.0,
                        vec2(14.0, 18.0),
                        |ui, _| {
                            assert!((ui.max_rect().width() - (192.0 - 28.0)).abs() < 1.0);
                            "plugins"
                        },
                        |ui, section| {
                            assert_eq!(*section, "plugins");
                            assert!(ui.max_rect().width() > 300.0);
                        },
                        |ui, section| {
                            assert_eq!(*section, "plugins");
                            assert!(ui.max_rect().height() > 400.0);
                            *section
                        },
                    ),
            );
        });
        let outcome = outcome.unwrap();
        assert!(!outcome.close_requested);
        assert_eq!(outcome.body, Some("plugins"));
    }
}
