use super::demo::{CALCULATOR, EDITOR, NOTES, PROJECTS, TERMINAL, WORKBENCH, tile};
use super::widgets::{Icon, area, edge_surface, icon, pill_button};
use super::{Action, CORAL, MINT, MUTED, RIM_SOFT, child_window_keys};
use crate::Edge;
use eframe::egui::{Context, Id, Stroke, StrokeKind, pos2};

pub fn draw(ctx: &Context, slide: f32, time: f32, enabled: bool, alpha: bool) -> Option<Action> {
    edge_surface(ctx, Edge::Left, alpha, |ui, bounds| {
        let painter = ui.painter().clone();
        let mut action = child_window_keys(ctx);
        let button_width = 50.0;
        let button_x = (bounds.width() - button_width) / 2.0;

        // Top live island indicator dot
        let pulse = 0.55 + 0.45 * (time * 2.6).sin();
        painter.circle_filled(
            pos2(bounds.center().x, bounds.top() + 18.0),
            3.2,
            MINT.gamma_multiply(pulse),
        );

        let apps = [
            &WORKBENCH,
            &EDITOR,
            &TERMINAL,
            &PROJECTS,
            &NOTES,
            &CALCULATOR,
        ];
        for (index, item) in apps.into_iter().enumerate() {
            let item_t = ((slide - index as f32 * 0.04) / 0.76).clamp(0.0, 1.0);
            let offset_x = (1.0 - item_t) * -14.0;
            let rect = area(
                bounds,
                button_x + offset_x,
                32.0 + index as f32 * 52.0,
                button_width,
                46.0,
            );
            let response =
                pill_button(ui, rect, item.name, enabled, false, 14).on_hover_text(item.name);
            let hover_t =
                ctx.animate_bool_responsive(Id::new(("dock-hover", index)), response.hovered());
            if hover_t > 0.01 {
                painter.rect_stroke(
                    rect,
                    14,
                    Stroke::new(1.0_f32, item.color.gamma_multiply(0.35 * hover_t)),
                    StrokeKind::Inside,
                );
            }
            if response.clicked() {
                action = Some(Action::Search(item.name));
            }
            let base_size = if index == 0 { 34.0 } else { 31.0 };
            tile(&painter, item, rect.center(), base_size + 3.0 * hover_t);
        }

        painter.hline(
            bounds.left() + 20.0..=bounds.right() - 20.0,
            bounds.top() + 354.0,
            Stroke::new(1.0_f32, RIM_SOFT),
        );

        let quit_rect = area(bounds, button_x, 366.0, button_width, 40.0);
        let quit = pill_button(ui, quit_rect, "Quit XL Tools", enabled, false, 14)
            .on_hover_text("Quit XL Tools (Ctrl + Q)");
        let quit_hover = ctx.animate_bool_responsive(Id::new("dock-quit-hover"), quit.hovered());
        let power_color = MUTED.lerp_to_gamma(CORAL, quit_hover);
        if quit_hover > 0.01 {
            painter.rect_filled(quit_rect, 14, CORAL.gamma_multiply(0.14 * quit_hover));
        }
        icon(&painter, Icon::Power, quit.rect.center(), 19.0, power_color);
        if quit.clicked() {
            action = Some(Action::Quit);
        }

        action
    })
}
