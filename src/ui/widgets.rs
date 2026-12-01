use super::{ISLAND_ACTIVE, ISLAND_BG, ISLAND_HOVER, MINT, RIM};
use crate::{Edge, SIDE_INSET, SIDE_RADIUS};
use eframe::egui::{
    self, Align2, Color32, Context, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, TextureHandle, Ui, WidgetInfo, WidgetType, pos2, vec2,
};

pub(super) fn load_logo(ctx: &Context) -> TextureHandle {
    let image = image::load_from_memory(include_bytes!("../../assets/logo.png"))
        .expect("invalid embedded XL Tools logo")
        .thumbnail(112, 112)
        .into_rgba8();
    ctx.load_texture(
        "XL Tools logo",
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    )
}

pub(super) fn edge_surface<T>(
    ctx: &Context,
    edge: Edge,
    alpha: bool,
    draw: impl FnOnce(&mut Ui, Rect) -> T,
) -> T {
    const RADIUS: u8 = SIDE_RADIUS - SIDE_INSET;

    // Inset the painted border from the viewport edge.
    let frame_fill = if alpha {
        Color32::TRANSPARENT
    } else {
        ISLAND_BG
    };
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(frame_fill))
        .show(ctx, |ui| {
            let bounds = ui.max_rect();
            let mut shell = bounds.shrink(f32::from(SIDE_INSET));
            let radius = match edge {
                Edge::Left => {
                    shell.min.x = bounds.left() - 4.0;
                    CornerRadius {
                        ne: RADIUS,
                        se: RADIUS,
                        ..CornerRadius::ZERO
                    }
                }
                Edge::Right => {
                    shell.max.x = bounds.right() + 4.0;
                    CornerRadius {
                        nw: RADIUS,
                        sw: RADIUS,
                        ..CornerRadius::ZERO
                    }
                }
            };
            let clipped = ui.painter().with_clip_rect(bounds);
            clipped.rect(
                shell,
                radius,
                ISLAND_BG,
                Stroke::new(1.2_f32, ISLAND_BG.blend(RIM)),
                StrokeKind::Inside,
            );

            let sheen_left = bounds.left().max(shell.left() + f32::from(radius.nw));
            let sheen_right = bounds.right().min(shell.right() - f32::from(radius.ne));
            if sheen_right > sheen_left {
                clipped.line_segment(
                    [
                        pos2(sheen_left, shell.top() + 0.5),
                        pos2(sheen_right, shell.top() + 0.5),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 32)),
                );
            }
            draw(ui, bounds)
        })
        .inner
}

pub(super) fn draw_spectrum(
    painter: &Painter,
    center: Pos2,
    bars: usize,
    time: f32,
    from: Color32,
    to: Color32,
) {
    let spacing = 5.0_f32;
    let start_x = center.x - (bars as f32 - 1.0) * spacing * 0.5;
    for i in 0..bars {
        let phase = time * 5.2 + i as f32 * 0.95;
        let h = 5.0 + 11.0 * (0.5 + 0.5 * phase.sin());
        let x = start_x + i as f32 * spacing;
        let t = if bars > 1 {
            i as f32 / (bars - 1) as f32
        } else {
            0.0
        };
        painter.rect_filled(
            Rect::from_center_size(pos2(x, center.y), vec2(2.6, h)),
            2,
            from.lerp_to_gamma(to, t),
        );
    }
}

pub(super) fn pill_button(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    enabled: bool,
    selected: bool,
    radius: u8,
) -> Response {
    let id = ui.id().with(name);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    let hover_t = ui
        .ctx()
        .animate_bool_responsive(id.with("hover"), response.hovered() && !selected);
    if selected {
        ui.painter().rect(
            rect,
            radius,
            ISLAND_ACTIVE,
            Stroke::new(1.0_f32, MINT.gamma_multiply(0.45)),
            StrokeKind::Inside,
        );
    } else if hover_t > 0.01 {
        ui.painter()
            .rect_filled(rect, radius, ISLAND_HOVER.gamma_multiply(hover_t));
    }
    if response.has_focus() {
        ui.painter()
            .rect_stroke(rect, radius, Stroke::new(1.0_f32, MINT), StrokeKind::Inside);
    }
    response
}

pub(super) fn kind_badge(painter: &Painter, right_center: Pos2, text: &str, color: Color32) {
    let width = (text.len() as f32 * 6.4 + 14.0).max(38.0);
    let rect = Rect::from_min_size(
        pos2(right_center.x - width, right_center.y - 10.0),
        vec2(width, 20.0),
    );
    painter.rect(
        rect,
        10,
        color.gamma_multiply(0.12),
        Stroke::new(1.0_f32, color.gamma_multiply(0.28)),
        StrokeKind::Inside,
    );
    label(
        painter,
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        10.5,
        color,
    );
}

pub(super) fn label(
    painter: &Painter,
    position: Pos2,
    align: Align2,
    text: &str,
    size: f32,
    color: Color32,
) {
    painter.text(position, align, text, FontId::proportional(size), color);
}

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Search,
    Plus,
    Close,
    Code,
    Terminal,
    Computer,
    Settings,
    Power,
    Restart,
    Folder,
    Document,
}

pub(super) fn icon(painter: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let unit = size / 24.0;
    let point = |x: f32, y: f32| center + vec2((x - 12.0) * unit, (y - 12.0) * unit);
    let stroke = Stroke::new((2.0 * unit).max(1.2), color);
    let line = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| point(x, y)).collect(),
            stroke,
        ));
    };
    let arc = |x: f32, y: f32, radius: f32, start: f32, end: f32| {
        painter.add(egui::Shape::line(
            (0..=24)
                .map(|step| {
                    let angle = (start + (end - start) * step as f32 / 24.0).to_radians();
                    point(x + radius * angle.cos(), y + radius * angle.sin())
                })
                .collect(),
            stroke,
        ));
    };
    let rectangle = |x1, y1, x2, y2| {
        painter.rect_stroke(
            Rect::from_min_max(point(x1, y1), point(x2, y2)),
            2,
            stroke,
            StrokeKind::Middle,
        );
    };
    match icon {
        Icon::Search => {
            painter.circle_stroke(point(10.0, 10.0), 6.1 * unit, stroke);
            line(&[(14.5, 14.5), (20.0, 20.0)]);
        }
        Icon::Plus => {
            line(&[(5.0, 12.0), (19.0, 12.0)]);
            line(&[(12.0, 5.0), (12.0, 19.0)]);
        }
        Icon::Close => {
            line(&[(5.0, 5.0), (19.0, 19.0)]);
            line(&[(19.0, 5.0), (5.0, 19.0)]);
        }
        Icon::Code => {
            line(&[(7.0, 7.0), (2.0, 12.0), (7.0, 17.0)]);
            line(&[(17.0, 7.0), (22.0, 12.0), (17.0, 17.0)]);
            line(&[(14.5, 4.0), (9.5, 20.0)]);
        }
        Icon::Terminal => {
            rectangle(2.0, 4.0, 22.0, 20.0);
            line(&[(6.0, 8.0), (9.5, 11.5), (6.0, 15.0)]);
            line(&[(12.0, 15.0), (17.5, 15.0)]);
        }
        Icon::Computer => {
            rectangle(2.5, 4.0, 21.5, 16.5);
            line(&[(12.0, 16.5), (12.0, 20.5)]);
            line(&[(7.5, 20.5), (16.5, 20.5)]);
        }
        Icon::Settings => {
            painter.circle_stroke(point(12.0, 12.0), 3.0 * unit, stroke);
            painter.circle_stroke(point(12.0, 12.0), 7.0 * unit, stroke);
            for index in 0..8 {
                let angle = index as f32 * std::f32::consts::TAU / 8.0;
                let (sin, cos) = angle.sin_cos();
                line(&[
                    (12.0 + 7.0 * cos, 12.0 + 7.0 * sin),
                    (12.0 + 10.0 * cos, 12.0 + 10.0 * sin),
                ]);
            }
        }
        Icon::Power => {
            arc(12.0, 13.0, 8.0, -54.0, 234.0);
            line(&[(12.0, 2.0), (12.0, 12.0)]);
        }
        Icon::Restart => {
            arc(12.0, 12.0, 8.0, -15.0, 315.0);
            line(&[(17.65, 2.0), (17.65, 6.35), (13.3, 6.35)]);
        }
        Icon::Folder => line(&[
            (2.0, 20.0),
            (2.0, 5.0),
            (9.5, 5.0),
            (12.0, 8.0),
            (22.0, 8.0),
            (22.0, 20.0),
            (2.0, 20.0),
        ]),
        Icon::Document => {
            line(&[
                (5.0, 2.0),
                (14.0, 2.0),
                (19.0, 7.0),
                (19.0, 22.0),
                (5.0, 22.0),
                (5.0, 2.0),
            ]);
            line(&[(13.0, 2.0), (13.0, 8.0), (19.0, 8.0)]);
            line(&[(8.0, 13.0), (16.0, 13.0)]);
            line(&[(8.0, 17.0), (14.0, 17.0)]);
        }
    }
}
