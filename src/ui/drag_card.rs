//! Pointer-transparent preview for drags between the launcher's own windows.
use eframe::egui::{
    self, Color32, Context, FontId, Pos2, Rect, Stroke, StrokeKind, TextureId, Vec2, pos2, vec2,
};

use super::{
    CYAN, ISLAND_ACTIVE, ISLAND_BG, ISLAND_SURFACE, MINT, MUTED, RIM, TEXT, VIOLET,
    widgets::{Icon, icon},
};
use crate::drag::Payload;

pub(crate) const TITLE: &str = "AURIX Drag";
pub(crate) const SIZE: Vec2 = vec2(224., 60.);
pub(crate) const RADIUS: u8 = 14;

pub(crate) fn draw(
    ctx: &Context,
    alpha: bool,
    source: &Payload,
    app_icon: Option<TextureId>,
    hint: &str,
    valid: bool,
) {
    let (name, glyph, tint) = match source {
        Payload::App(_, name) => (name.clone(), Icon::Computer, MINT),
        Payload::Plugin(_, name) => (name.clone(), Icon::Grid, VIOLET),
        Payload::File(path, _) | Payload::Shelf(path) => {
            let name = path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy();
            let glyph = if matches!(source, Payload::File(_, true)) {
                Icon::Folder
            } else {
                Icon::Document
            };
            (name.into_owned(), glyph, CYAN)
        }
    };
    let fill = if valid { ISLAND_ACTIVE } else { ISLAND_SURFACE };
    let frame = egui::Frame::NONE.fill(if alpha { Color32::TRANSPARENT } else { fill });
    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
        let bounds = ui.max_rect();
        let p = ui.painter();
        let rim = if valid { MINT } else { fill.blend(RIM) };
        p.rect(
            bounds.shrink(0.5),
            RADIUS,
            fill,
            Stroke::new(1_f32, rim),
            StrokeKind::Inside,
        );

        let center = bounds.left_center() + vec2(30., 0.);
        let tile = Rect::from_center_size(center, Vec2::splat(36.));
        p.rect_filled(tile, 10, tint.gamma_multiply(0.12));
        if let Some(texture) = app_icon {
            p.image(
                texture,
                Rect::from_center_size(center, Vec2::splat(28.)),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
        } else {
            icon(p, glyph, center, 22., tint);
        }
        if valid {
            let badge = tile.right_bottom() - vec2(2., 2.);
            p.circle(badge, 9., MINT, Stroke::new(2_f32, fill));
            let mark = if matches!(source, Payload::App(..)) {
                Icon::Pin
            } else {
                Icon::Plus
            };
            icon(p, mark, badge, 12., ISLAND_BG);
        }

        let left = tile.right() + 12.;
        let width = (bounds.right() - left - 12.).max(1.);
        for (text, size, offset, color) in [
            (name, 14., -10., TEXT),
            (hint.to_owned(), 12., 10., if valid { MINT } else { MUTED }),
        ] {
            let mut job =
                egui::text::LayoutJob::simple_singleline(text, FontId::proportional(size), color);
            job.wrap = egui::text::TextWrapping::truncate_at_width(width);
            let galley = p.layout_job(job);
            let y = center.y + offset - galley.size().y * 0.5;
            p.galley(pos2(left, y), galley, color);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::SearchTarget;

    #[test]
    fn app_card_fits_long_names_and_switches_from_fallback_to_cached_icon() {
        let ctx = Context::default();
        crate::ui::configure(&ctx);
        let source = Payload::App(
            SearchTarget::Shortcut("editor.lnk".into()),
            "编辑器 Editor ".repeat(20),
        );
        let texture = ctx.load_texture(
            "drag-test-icon",
            egui::ColorImage::filled([2, 2], Color32::RED),
            egui::TextureOptions::LINEAR,
        );
        let bounds = Rect::from_min_size(Pos2::ZERO, SIZE);
        for scale in [1., 1.25, 1.5, 2.] {
            for valid in [false, true] {
                let mut input = egui::RawInput {
                    screen_rect: Some(bounds),
                    ..Default::default()
                };
                input
                    .viewports
                    .get_mut(&egui::ViewportId::ROOT)
                    .unwrap()
                    .native_pixels_per_point = Some(scale);
                let output = ctx.run(input, |ctx| {
                    draw(
                        ctx,
                        true,
                        &source,
                        valid.then_some(texture.id()),
                        if valid {
                            "松开固定到 Dock"
                        } else {
                            "拖到左侧 Dock 固定"
                        },
                        valid,
                    );
                });
                assert_eq!(output.pixels_per_point, scale);
                let lines: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Text(t) => Some(t),
                        _ => None,
                    })
                    .collect();
                assert_eq!(lines.len(), 2);
                assert!(lines[0].galley.elided);
                assert!(!lines[1].galley.elided);
                assert!(lines[0].pos.y + lines[0].galley.size().y <= lines[1].pos.y);
                for line in &lines {
                    assert_eq!(line.galley.rows.len(), 1);
                    assert!(
                        bounds.contains_rect(Rect::from_min_size(line.pos, line.galley.size()))
                    );
                }
                assert_eq!(lines[1].fallback_color, if valid { MINT } else { MUTED });
                let meshes = ctx.tessellate(output.shapes, output.pixels_per_point);
                assert_eq!(valid, meshes.iter().any(|m| matches!(
                    &m.primitive, egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == texture.id()
                )));
            }
        }
    }
}
