use std::f32::consts::PI;

use eframe::egui::{
    Align2, Color32, Context, FontId, Id, Painter, Rect, Shape, Stroke, StrokeKind, TextFormat, Ui,
    Vec2, epaint::PathStroke, pos2, text::LayoutJob, vec2,
};

use crate::{
    platform::{USAGE_SAMPLE_INTERVAL, UsageMonitor},
    ui::{ISLAND_SURFACE, RIM_SOFT, widgets::label},
};

const TRANSITION_SECONDS: f32 = 0.42;
const DIAL_SWEEP: f32 = 7.0 * PI / 6.0;
const DIAL_START: f32 = 3.0 * PI / 2.0 - DIAL_SWEEP / 2.0;
const CPU_ARC: Color32 = Color32::from_rgb(0x83, 0xb4, 0xcb);
const MEMORY_ARC: Color32 = Color32::from_rgb(0x9a, 0xae, 0xca);
const ARC_TRACK: Color32 = Color32::from_rgb(0x2c, 0x35, 0x40);
const TICKS: Color32 = Color32::from_rgb(0x47, 0x55, 0x65);
const DIAL_LABEL: Color32 = Color32::from_rgb(0xb4, 0xc0, 0xce);
const DIAL_VALUE: Color32 = Color32::from_rgb(0xe3, 0xeb, 0xf4);

#[derive(Default)]
pub(super) struct UsageGauges {
    monitor: UsageMonitor,
    was_active: bool,
}

impl UsageGauges {
    pub(super) fn draw(&mut self, ui: &Ui, bounds: Rect, active: bool, reduce_motion: bool) -> f32 {
        let ctx = ui.ctx();
        if active {
            ctx.request_repaint_after(USAGE_SAMPLE_INTERVAL);
        }

        let animate = active && self.was_active && !reduce_motion;
        self.was_active = active;
        let usage = self.monitor.latest();
        let cpu = animated_reading(ctx, "shelf-cpu", usage.cpu, animate);
        let memory = animated_reading(ctx, "shelf-memory", usage.memory, animate);

        let cards = Rect::from_min_size(
            bounds.min + vec2(14.0, 12.0),
            vec2(bounds.width() - 28.0, 88.0),
        );
        let center_x = cards.center().x;
        draw_gauge(
            ui.painter(),
            cards.with_max_x(center_x - 4.0),
            "CPU",
            cpu,
            CPU_ARC,
        );
        draw_gauge(
            ui.painter(),
            Rect::from_min_max(pos2(center_x + 4.0, cards.top()), cards.max),
            "内存",
            memory,
            MEMORY_ARC,
        );
        cards.bottom()
    }
}

fn animated_reading(ctx: &Context, id: &str, percent: Option<f32>, animate: bool) -> Option<f32> {
    percent.map(|target| {
        let duration = if animate { TRANSITION_SECONDS } else { 0.0 };
        let displayed = ctx.animate_value_with_time(Id::new(id), target, duration);
        // Seed the animation with the cached reading when the shelf first opens.
        if animate { displayed } else { target }
    })
}

fn dial_direction(progress: f32) -> Vec2 {
    let angle = DIAL_START + DIAL_SWEEP * progress;
    vec2(angle.cos(), angle.sin())
}

fn draw_gauge(painter: &Painter, rect: Rect, title: &str, percent: Option<f32>, accent: Color32) {
    painter.rect(
        rect,
        14,
        ISLAND_SURFACE,
        Stroke::new(1.0_f32, RIM_SOFT),
        StrokeKind::Inside,
    );

    const RADIUS: f32 = 36.0;
    let center = pos2(rect.center().x, rect.top() + 54.0);
    let draw_arc = |radius: f32, progress: f32, stroke: PathStroke| {
        let segments = (64.0_f32 * progress).ceil().max(1.0) as u32;
        let points = (0..=segments)
            .map(|segment| {
                center + dial_direction(progress * segment as f32 / segments as f32) * radius
            })
            .collect();
        painter.add(Shape::line(points, stroke));
    };

    let gradient = move |top: Color32, bottom, y: f32| {
        let shade = ((y - center.y + RADIUS) / (RADIUS * 1.28)).clamp(0.0, 1.0);
        top.lerp_to_gamma(bottom, shade)
    };
    let track_highlight = ARC_TRACK.lerp_to_gamma(TICKS, 0.55);
    draw_arc(
        RADIUS,
        1.0,
        PathStroke::new_uv(6.0_f32, move |_, point| {
            gradient(track_highlight, ARC_TRACK, point.y)
        }),
    );
    draw_arc(RADIUS + 5.0, 0.19, PathStroke::new(1.0_f32, TICKS));

    if let Some(percent) = percent.filter(|percent| *percent > 0.0) {
        let accent_shadow = accent.lerp_to_gamma(ARC_TRACK, 0.14);
        draw_arc(
            RADIUS,
            percent / 100.0,
            PathStroke::new_uv(6.0_f32, move |_, point| {
                gradient(accent, accent_shadow, point.y)
            }),
        );
    }

    const TICK_COUNT: u32 = 30;
    let major_tick = TICKS.lerp_to_gamma(DIAL_LABEL, 0.22);
    for tick in 0..=TICK_COUNT {
        let direction = dial_direction(tick as f32 / TICK_COUNT as f32);
        let outer = center + direction * (RADIUS - 8.0);
        let (length, color) = if tick % 5 == 0 {
            (3.5, major_tick)
        } else {
            (2.0, TICKS)
        };
        painter.line_segment(
            [outer - direction * length, outer],
            Stroke::new(0.8_f32, color),
        );
    }

    label(
        painter,
        center - vec2(0.0, 9.0),
        Align2::CENTER_CENTER,
        title,
        11.5,
        DIAL_LABEL,
    );
    let value = percent.map_or_else(|| "—".to_owned(), |percent| format!("{percent:.0}%"));
    let galley = painter.layout_job(LayoutJob::single_section(
        value,
        TextFormat {
            font_id: FontId::proportional(21.0),
            color: DIAL_VALUE,
            italics: true,
            ..Default::default()
        },
    ));
    let value_center = center + vec2(0.0, 10.0);
    painter.galley(value_center - galley.size() * 0.5, galley, DIAL_VALUE);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::RawInput;

    #[test]
    fn gauge_animates_new_samples_and_uses_cached_reading_on_reopen() {
        let ctx = Context::default();
        let read = |time, target, animate| {
            let mut value = None;
            let _ = ctx.run(
                RawInput {
                    time: Some(time),
                    ..Default::default()
                },
                |ctx| value = animated_reading(ctx, "test-gauge", Some(target), animate),
            );
            value.unwrap()
        };

        assert_eq!(read(0.0, 20.0, false), 20.0);
        assert_eq!(read(1.0, 70.0, true), 20.0);
        let midway = read(1.21, 70.0, true);
        assert!(20.0 < midway && midway < 70.0);
        assert_eq!(read(1.5, 70.0, true), 70.0);
        assert_eq!(read(2.0, 40.0, false), 40.0);
        assert!((read(2.02, 40.0, true) - 40.0).abs() < 0.001);
    }
}
