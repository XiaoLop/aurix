use std::hash::Hash;

use eframe::egui::{
    self, Color32, Context, CornerRadius, CursorIcon, PointerButton, Rect, Sense, Stroke,
    StrokeKind, Ui, Vec2, ViewportCommand, pos2, vec2,
};
use eframe::egui::viewport::ResizeDirection;

use super::{CORAL, ISLAND_BG, ISLAND_HOVER, ISLAND_SURFACE, MINT, MUTED, RIM, RIM_SOFT, TEXT};

pub(super) const CAPSULE_SIZE: Vec2 = vec2(102.0, 28.0);

#[derive(Clone, Copy)]
pub(super) enum WindowControl {
    Minimize,
    ToggleFullscreen,
    Close,
}

/// Paints the borderless rounded window surface and returns the inner shell rect.
pub(super) fn draw_window_shell(ui: &Ui, bounds: Rect, is_maximized: bool) -> Rect {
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
    shell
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

pub(super) fn handle_window_drag(
    ctx: &Context,
    ui: &mut Ui,
    rect: Rect,
    id: impl Hash,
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
