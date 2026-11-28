use super::demo::{DESKTOP, DOWNLOADS, PROJECTS, README, SOURCE, SPEC, tile};
use super::widgets::{
    Icon, area, draw_spectrum, edge_surface, icon, kind_badge, label, pill_button,
};
use super::{
    Action, CYAN, ISLAND_BG, ISLAND_FIELD, ISLAND_SURFACE, MINT, MUTED, RIM_SOFT, TEXT, VIOLET,
    child_window_keys,
};
use crate::Edge;
use eframe::egui::{Align2, Context, Id, Rect, Stroke, StrokeKind, pos2, vec2};

pub fn draw(ctx: &Context, slide: f32, time: f32, enabled: bool, alpha: bool) -> Option<Action> {
    edge_surface(ctx, Edge::Right, alpha, |ui, bounds| {
        let painter = ui.painter().clone();
        let mut action = child_window_keys(ctx);

        let card_offset = (1.0 - slide) * 16.0;

        // Top Daozai-style Dynamic Live Activity Card (UI & animation showcase)
        let widget = area(
            bounds,
            16.0 + card_offset,
            16.0,
            bounds.width() - 32.0,
            86.0,
        );
        painter.rect(
            widget,
            18,
            ISLAND_SURFACE,
            Stroke::new(1.0_f32, RIM_SOFT),
            StrokeKind::Inside,
        );
        let orb_center = pos2(widget.left() + 28.0, widget.top() + 34.0);
        let ring_pulse = 0.5 + 0.5 * (time * 2.2).sin();
        painter.circle_filled(
            orb_center,
            16.0 + 2.0 * ring_pulse,
            VIOLET.gamma_multiply(0.16),
        );
        painter.circle_filled(orb_center, 13.0, VIOLET.lerp_to_gamma(CYAN, 0.35));
        icon(&painter, Icon::Wave, orb_center, 15.0, ISLAND_BG);

        label(
            &painter,
            pos2(widget.left() + 52.0, widget.top() + 26.0),
            Align2::LEFT_CENTER,
            "Focus · Ambient",
            13.5,
            TEXT,
        );
        label(
            &painter,
            pos2(widget.left() + 52.0, widget.top() + 44.0),
            Align2::LEFT_CENTER,
            "Dynamic Island Active",
            11.0,
            MINT,
        );
        draw_spectrum(
            &painter,
            pos2(widget.right() - 26.0, widget.top() + 34.0),
            5,
            time + 0.8,
            MINT,
            CYAN,
        );

        // Animated progress pill inside live widget
        let track = Rect::from_min_size(
            pos2(widget.left() + 14.0, widget.bottom() - 16.0),
            vec2(widget.width() - 28.0, 4.0),
        );
        painter.rect_filled(track, 2, ISLAND_FIELD);
        let progress = (0.35 + 0.30 * (time * 0.45).sin()).clamp(0.12, 0.92);
        painter.rect_filled(
            track.with_max_x(track.left() + track.width() * progress),
            2,
            CYAN.lerp_to_gamma(MINT, progress),
        );

        // Quick spaces grid
        label(
            &painter,
            pos2(bounds.left() + 18.0, 122.0),
            Align2::LEFT_CENTER,
            "Quick spaces",
            12.5,
            MUTED,
        );
        let col_gap = 8.0;
        let col_w = (bounds.width() - 32.0 - col_gap * 2.0) / 3.0;
        for (index, item) in [&PROJECTS, &DESKTOP, &DOWNLOADS].into_iter().enumerate() {
            let item_t = ((slide - (index + 1) as f32 * 0.05) / 0.78).clamp(0.0, 1.0);
            let item_offset = (1.0 - item_t) * 18.0;
            let rect = area(
                bounds,
                16.0 + index as f32 * (col_w + col_gap) + item_offset,
                136.0,
                col_w,
                74.0,
            );
            painter.rect(
                rect,
                16,
                ISLAND_SURFACE,
                Stroke::new(1.0_f32, RIM_SOFT),
                StrokeKind::Inside,
            );
            let resp = pill_button(ui, rect, item.name, enabled, false, 16);
            if resp.clicked() {
                action = Some(Action::Search(item.name));
            }
            let hover_t =
                ctx.animate_bool_responsive(Id::new(("shelf-space", index)), resp.hovered());
            if hover_t > 0.01 {
                painter.rect_stroke(
                    rect,
                    16,
                    Stroke::new(1.0_f32, item.color.gamma_multiply(0.45 * hover_t)),
                    StrokeKind::Inside,
                );
            }
            tile(
                &painter,
                item,
                rect.center_top() + vec2(0.0, 25.0 - 1.5 * hover_t),
                32.0,
            );
            label(
                &painter,
                rect.center_bottom() - vec2(0.0, 14.0),
                Align2::CENTER_CENTER,
                item.name,
                11.5,
                TEXT,
            );
        }

        // Quick files list
        label(
            &painter,
            pos2(bounds.left() + 18.0, 232.0),
            Align2::LEFT_CENTER,
            "Quick files",
            12.5,
            MUTED,
        );
        let count_pill = Rect::from_min_size(pos2(bounds.right() - 40.0, 223.0), vec2(24.0, 18.0));
        painter.rect(
            count_pill,
            9,
            ISLAND_SURFACE,
            Stroke::new(1.0_f32, RIM_SOFT),
            StrokeKind::Inside,
        );
        label(
            &painter,
            count_pill.center(),
            Align2::CENTER_CENTER,
            "3",
            10.5,
            MUTED,
        );

        for (index, item) in [&README, &SOURCE, &SPEC].into_iter().enumerate() {
            let item_t = ((slide - (index + 2) as f32 * 0.05) / 0.78).clamp(0.0, 1.0);
            let item_offset = (1.0 - item_t) * 20.0;
            let rect = area(
                bounds,
                16.0 + item_offset,
                248.0 + index as f32 * 44.0,
                bounds.width() - 32.0,
                39.0,
            );
            painter.rect(
                rect,
                13,
                ISLAND_SURFACE,
                Stroke::new(1.0_f32, RIM_SOFT),
                StrokeKind::Inside,
            );
            if pill_button(ui, rect, item.name, enabled, false, 13).clicked() {
                action = Some(Action::Search(item.name));
            }
            tile(&painter, item, rect.left_center() + vec2(20.0, 0.0), 25.0);
            label(
                &painter,
                rect.left_center() + vec2(40.0, 0.0),
                Align2::LEFT_CENTER,
                item.name,
                13.0,
                TEXT,
            );
            kind_badge(
                &painter,
                pos2(rect.right() - 10.0, rect.center().y),
                item.kind,
                item.color,
            );
        }

        action
    })
}
