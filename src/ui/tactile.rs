//! Shared tactile micro-interactions: press squash, click radial bloom, and Dock launch hop.
//! Respects `Reduced` (no transforms or bloom) and `PowerSaving` (light press only, no bloom/hop),
//! and stops requesting repaints immediately once transient animations settle.

use std::time::Duration;

use eframe::egui::{
    Color32, Context, Id, Pos2, Rect, Shape, Ui, Vec2, ViewportId, epaint::Vertex, pos2, vec2,
};

const PRESS_TIME: f32 = 0.085;
const BLOOM_DURATION: f64 = 0.28;
const MAX_BLOOMS: usize = 8;
const BLOOM_SEGMENTS: usize = 32;
const POWER_SAVING_ID: &str = "aurix-tactile-power-saving";
const BLOOMS_ID: &str = "aurix-tactile-blooms";

pub(super) const HOP_DURATION: f64 = 0.22;
pub(crate) const HOP_DISMISS_DELAY: Duration = Duration::from_millis(180);

#[derive(Clone, Copy)]
struct BloomEntry {
    viewport: ViewportId,
    id: Id,
    origin: Pos2,
    color: Color32,
    start: f64,
}

pub(crate) fn set_power_saving(ctx: &Context, power_saving: bool) {
    ctx.data_mut(|data| data.insert_temp(Id::new(POWER_SAVING_ID), power_saving));
}

pub(super) fn is_power_saving(ctx: &Context) -> bool {
    ctx.data(|data| data.get_temp::<bool>(Id::new(POWER_SAVING_ID)))
        .unwrap_or(false)
}

pub(super) fn animations_enabled(ctx: &Context) -> bool {
    ctx.style().animation_time > 0.0
}

pub(super) fn bloom_enabled(ctx: &Context) -> bool {
    animations_enabled(ctx) && !is_power_saving(ctx)
}

pub(super) fn hop_enabled(ctx: &Context) -> bool {
    animations_enabled(ctx) && !is_power_saving(ctx)
}

/// Smooth 0..=1 press intensity. Returns 0.0 immediately when animations are reduced.
pub(super) fn press_t(ctx: &Context, id: Id, pressed: bool) -> f32 {
    if !animations_enabled(ctx) {
        return 0.0;
    }
    ctx.animate_bool_with_time(id.with("tactile-press"), pressed, PRESS_TIME)
}

pub(super) fn scaled_rect(rect: Rect, scale: Vec2) -> Rect {
    Rect::from_center_size(rect.center(), rect.size() * scale)
}

/// Dock icon tactile squash when pressed: slightly wider and shorter, rebounding on release.
pub(super) fn icon_press_scale(press: f32) -> Vec2 {
    let p = press.clamp(0.0, 1.0);
    vec2(1.0 + 0.04 * p, 1.0 - 0.09 * p)
}

/// Uniform tactile press scale for tool tiles and shelf cards.
pub(super) fn tile_press_scale(press: f32) -> f32 {
    1.0 - 0.05 * press.clamp(0.0, 1.0)
}

/// Record a radial click bloom at `origin` for widget `id`.
pub(super) fn trigger_bloom(ctx: &Context, id: Id, origin: Pos2, color: Color32) {
    if !bloom_enabled(ctx) {
        return;
    }
    let now = ctx.input(|input| input.time);
    let viewport = ctx.viewport_id();
    let store = Id::new(BLOOMS_ID);
    ctx.data_mut(|data| {
        let entries = data.get_temp_mut_or_default::<Vec<BloomEntry>>(store);
        entries.retain(|entry| {
            let elapsed = now - entry.start;
            (0.0..BLOOM_DURATION).contains(&elapsed)
                && !(entry.viewport == viewport && entry.id == id)
        });
        if entries.len() >= MAX_BLOOMS {
            entries.remove(0);
        }
        entries.push(BloomEntry {
            viewport,
            id,
            origin,
            color,
            start: now,
        });
    });
    ctx.request_repaint();
}

/// Paint an active click bloom clipped cleanly to `(rect, radius)`.
/// Returns `true` while the bloom is still animating and clears itself automatically on finish.
pub(super) fn paint_bloom(ui: &Ui, id: Id, rect: Rect, radius: f32) -> bool {
    let ctx = ui.ctx();
    let viewport = ctx.viewport_id();
    let store = Id::new(BLOOMS_ID);
    if !bloom_enabled(ctx) {
        ctx.data_mut(|data| {
            data.get_temp_mut_or_default::<Vec<BloomEntry>>(store)
                .retain(|entry| !(entry.viewport == viewport && entry.id == id));
        });
        return false;
    }

    let now = ctx.input(|input| input.time);
    let active = ctx.data_mut(|data| {
        let entries = data.get_temp_mut_or_default::<Vec<BloomEntry>>(store);
        let mut found = None;
        entries.retain(|entry| {
            let elapsed = now - entry.start;
            let alive = (0.0..BLOOM_DURATION).contains(&elapsed);
            if alive && entry.viewport == viewport && entry.id == id {
                found = Some(*entry);
            }
            alive
        });
        found
    });

    let Some(entry) = active else {
        return false;
    };
    if rect.width() <= 1.0 || rect.height() <= 1.0 {
        return false;
    }

    let t = ((now - entry.start) / BLOOM_DURATION).clamp(0.0, 1.0) as f32;
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    let origin = clamp_to_rounded_rect(entry.origin, rect, r);
    let max_dist = [
        origin.distance(rect.left_top()),
        origin.distance(rect.right_top()),
        origin.distance(rect.left_bottom()),
        origin.distance(rect.right_bottom()),
    ]
    .into_iter()
    .fold(1.0_f32, f32::max);
    let ease = 1.0 - (1.0 - t).powi(3);
    let reach = (max_dist * 1.15 * (0.14 + 0.86 * ease)).max(1.0);
    // Start visible on the click frame (0.7 -> 1.0 peak -> 0.0) so feedback feels immediate.
    let rise = 0.70 + 0.30 * (t / 0.14).min(1.0);
    let fade = (1.0 - t).powi(2);
    let center_alpha = 0.28 * rise * fade;
    if center_alpha <= 0.002 {
        return false;
    }

    let mut mesh = eframe::egui::Mesh::default();
    mesh.vertices.reserve(BLOOM_SEGMENTS + 1);
    mesh.indices.reserve(BLOOM_SEGMENTS * 3);
    mesh.vertices.push(Vertex {
        pos: origin,
        uv: eframe::egui::epaint::WHITE_UV,
        color: entry.color.gamma_multiply(center_alpha),
    });

    for step in 0..BLOOM_SEGMENTS {
        let angle = std::f32::consts::TAU * (step as f32 / BLOOM_SEGMENTS as f32);
        let dir = vec2(angle.cos(), angle.sin());
        let dist = ray_rounded_rect_distance(origin, dir, rect, r).min(reach);
        let edge_falloff = (1.0 - (dist / reach).clamp(0.0, 1.0)).powf(1.35);
        mesh.vertices.push(Vertex {
            pos: origin + dir * dist,
            uv: eframe::egui::epaint::WHITE_UV,
            color: entry.color.gamma_multiply(center_alpha * edge_falloff),
        });
    }

    for step in 0..BLOOM_SEGMENTS {
        let curr = (step + 1) as u32;
        let next = if step + 1 == BLOOM_SEGMENTS {
            1
        } else {
            (step + 2) as u32
        };
        mesh.indices.extend_from_slice(&[0, curr, next]);
    }

    ui.painter().with_clip_rect(rect).add(Shape::mesh(mesh));
    ctx.request_repaint();
    true
}

/// Returns `(offset_y, scale)` for a snappy Dock launch hop over `t` in `0.0..=1.0`.
pub(super) fn hop_transform(t: f32) -> (f32, Vec2) {
    let t = t.clamp(0.0, 1.0);
    const KEYS: [(f32, f32, f32, f32); 5] = [
        (0.00, 0.0, 1.00, 1.00),
        (0.16, 1.5, 1.08, 0.90),
        (0.48, -7.5, 0.94, 1.08),
        (0.78, 0.5, 1.06, 0.93),
        (1.00, 0.0, 1.00, 1.00),
    ];
    for window in KEYS.windows(2) {
        let (t0, y0, sx0, sy0) = window[0];
        let (t1, y1, sx1, sy1) = window[1];
        if t <= t1 {
            let local = ((t - t0) / (t1 - t0)).clamp(0.0, 1.0);
            let smooth = local * local * (3.0 - 2.0 * local);
            return (
                y0 + (y1 - y0) * smooth,
                vec2(sx0 + (sx1 - sx0) * smooth, sy0 + (sy1 - sy0) * smooth),
            );
        }
    }
    (0.0, Vec2::splat(1.0))
}

fn clamp_to_rounded_rect(point: Pos2, rect: Rect, r: f32) -> Pos2 {
    let inset = rect.shrink(0.5);
    let p = pos2(
        point.x.clamp(inset.min.x, inset.max.x),
        point.y.clamp(inset.min.y, inset.max.y),
    );
    if r <= 0.5 {
        return p;
    }
    let corner_x = if p.x < rect.min.x + r {
        Some(rect.min.x + r)
    } else if p.x > rect.max.x - r {
        Some(rect.max.x - r)
    } else {
        None
    };
    let corner_y = if p.y < rect.min.y + r {
        Some(rect.min.y + r)
    } else if p.y > rect.max.y - r {
        Some(rect.max.y - r)
    } else {
        None
    };
    if let (Some(cx), Some(cy)) = (corner_x, corner_y) {
        let center = pos2(cx, cy);
        let delta = p - center;
        let len = delta.length();
        let max_r = (r - 0.5).max(0.0);
        if len > max_r && len > 1e-4 {
            return center + delta * (max_r / len);
        }
    }
    p
}

fn ray_rounded_rect_distance(origin: Pos2, dir: Vec2, rect: Rect, r: f32) -> f32 {
    let tx = if dir.x > 1e-6 {
        (rect.max.x - origin.x) / dir.x
    } else if dir.x < -1e-6 {
        (rect.min.x - origin.x) / dir.x
    } else {
        f32::INFINITY
    };
    let ty = if dir.y > 1e-6 {
        (rect.max.y - origin.y) / dir.y
    } else if dir.y < -1e-6 {
        (rect.min.y - origin.y) / dir.y
    } else {
        f32::INFINITY
    };
    let mut dist = tx.min(ty).max(0.0);
    if r <= 0.5 || !dist.is_finite() {
        return dist.max(0.0);
    }
    let hit = origin + dir * dist;
    let corner_x = if hit.x < rect.min.x + r {
        Some(rect.min.x + r)
    } else if hit.x > rect.max.x - r {
        Some(rect.max.x - r)
    } else {
        None
    };
    let corner_y = if hit.y < rect.min.y + r {
        Some(rect.min.y + r)
    } else if hit.y > rect.max.y - r {
        Some(rect.max.y - r)
    } else {
        None
    };
    if let (Some(cx), Some(cy)) = (corner_x, corner_y) {
        let oc = origin - pos2(cx, cy);
        let b = oc.dot(dir);
        let c = oc.length_sq() - r * r;
        let disc = (b * b - c).max(0.0);
        let arc_dist = (-b + disc.sqrt()).max(0.0);
        dist = dist.min(arc_dist);
    }
    dist
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::MINT;
    use eframe::egui::RawInput;

    #[test]
    fn bloom_animates_within_duration_and_stops_repainting_once_expired() {
        let ctx = Context::default();
        ctx.style_mut(|style| style.animation_time = 0.12);
        let id = Id::new("bloom-test");
        let rect = Rect::from_min_size(pos2(10.0, 10.0), vec2(120.0, 48.0));

        let mut active = false;
        let out_start = ctx.run(
            RawInput {
                time: Some(1.0),
                ..Default::default()
            },
            |ctx| {
                trigger_bloom(ctx, id, rect.center(), MINT);
                eframe::egui::CentralPanel::default().show(ctx, |ui| {
                    active = paint_bloom(ui, id, rect, 10.0);
                });
            },
        );
        assert!(active);
        assert!(out_start.shapes.iter().any(|s| matches!(s.shape, Shape::Mesh(_))));

        let mut mid_active = false;
        let _ = ctx.run(
            RawInput {
                time: Some(1.12),
                ..Default::default()
            },
            |ctx| {
                eframe::egui::CentralPanel::default().show(ctx, |ui| {
                    mid_active = paint_bloom(ui, id, rect, 10.0);
                });
            },
        );
        assert!(mid_active);

        let mut done_active = true;
        let out_done = ctx.run(
            RawInput {
                time: Some(1.35),
                ..Default::default()
            },
            |ctx| {
                eframe::egui::CentralPanel::default().show(ctx, |ui| {
                    done_active = paint_bloom(ui, id, rect, 10.0);
                });
            },
        );
        assert!(!done_active);
        assert!(!out_done.shapes.iter().any(|s| matches!(s.shape, Shape::Mesh(_))));
    }

    #[test]
    fn bloom_and_press_respect_reduced_motion_and_power_saving() {
        let ctx = Context::default();
        let id = Id::new("mode-test");
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(60.0, 40.0));

        // PowerSaving: press stays enabled, bloom & hop are disabled.
        ctx.style_mut(|style| style.animation_time = 0.12);
        set_power_saving(&ctx, true);
        assert!(animations_enabled(&ctx));
        assert!(!bloom_enabled(&ctx));
        assert!(!hop_enabled(&ctx));
        let mut active = true;
        let _ = ctx.run(RawInput { time: Some(1.0), ..Default::default() }, |ctx| {
            trigger_bloom(ctx, id, rect.center(), MINT);
            eframe::egui::CentralPanel::default().show(ctx, |ui| {
                active = paint_bloom(ui, id, rect, 8.0);
            });
        });
        assert!(!active);

        // Reduced motion: press_t returns 0.0 immediately.
        ctx.style_mut(|style| style.animation_time = 0.0);
        set_power_saving(&ctx, false);
        assert!(!animations_enabled(&ctx));
        assert_eq!(press_t(&ctx, id, true), 0.0);
    }

    #[test]
    fn hop_transform_starts_and_ends_at_rest_with_upward_peak() {
        let (y0, s0) = hop_transform(0.0);
        let (y_crouch, s_crouch) = hop_transform(0.16);
        let (y_peak, s_peak) = hop_transform(0.48);
        let (y1, s1) = hop_transform(1.0);
        assert_eq!((y0, s0), (0.0, Vec2::splat(1.0)));
        assert!(y_crouch > 0.0 && s_crouch.x > 1.0 && s_crouch.y < 1.0);
        assert!(y_peak < -5.0 && s_peak.y > 1.0);
        assert_eq!((y1, s1), (0.0, Vec2::splat(1.0)));
    }

    #[test]
    fn rounded_rect_ray_clamps_corners_inside_radius() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(40.0, 40.0));
        let r = 12.0;
        let origin = rect.center();
        let diag = vec2(1.0, 1.0).normalized();
        let dist = ray_rounded_rect_distance(origin, diag, rect, r);
        let hit = origin + diag * dist;
        let corner_center = pos2(rect.max.x - r, rect.max.y - r);
        assert!((hit.distance(corner_center) - r).abs() < 0.05);
    }
}
