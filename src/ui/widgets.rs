use super::{ISLAND_ACTIVE, ISLAND_BG, ISLAND_FIELD, ISLAND_HOVER, MINT, RIM, tactile};
use crate::{Edge, SIDE_INSET, SIDE_RADIUS};
use eframe::egui::{
    self, Align2, Color32, Context, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense,
    Stroke, StrokeKind, TextureHandle, Ui, WidgetInfo, WidgetType, pos2, vec2,
};

pub(super) fn load_logo(ctx: &Context) -> TextureHandle {
    // The palette and Dock share a texture manager even across immediate viewports.
    let id = egui::Id::new("aurix-logo-texture");
    if let Some(texture) = ctx.data(|data| data.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let image = image::load_from_memory(include_bytes!("../../assets/logo.png"))
        .expect("invalid embedded AURIX logo")
        .thumbnail(112, 112)
        .into_rgba8();
    let texture = ctx.load_texture(
        "AURIX logo",
        egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        ),
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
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

pub(super) fn pill_button(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    enabled: bool,
    selected: bool,
    radius: u8,
) -> Response {
    if selected {
        pill_selection(ui.painter(), rect, radius);
    }
    pill_interact(ui, rect, name, enabled, selected, radius)
}

pub(super) fn pill_selection(painter: &Painter, rect: Rect, radius: u8) {
    painter.rect(
        rect,
        radius,
        ISLAND_ACTIVE,
        Stroke::new(1.0_f32, MINT.gamma_multiply(0.14)),
        StrokeKind::Inside,
    );
}

/// Allow a list to paint its moving highlight below all text without moving hit targets.
pub(super) fn pill_interact(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    enabled: bool,
    selected: bool,
    radius: u8,
) -> Response {
    let id = ui.id().with(name);
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    let hover_t = ui
        .ctx()
        .animate_bool_responsive(id.with("hover"), response.hovered() && !selected);
    let press_t = tactile::press_t(
        ui.ctx(),
        id,
        enabled && response.is_pointer_button_down_on(),
    );
    let visual_rect = rect.shrink(press_t * 1.0);
    if !selected && hover_t > 0.01 {
        ui.painter()
            .rect_filled(visual_rect, radius, ISLAND_HOVER.gamma_multiply(hover_t));
    }
    if press_t > 0.01 {
        ui.painter().rect_filled(
            visual_rect,
            radius,
            ISLAND_FIELD.gamma_multiply(0.35 * press_t),
        );
    }
    if enabled && response.clicked() {
        let origin = response.interact_pointer_pos().unwrap_or(rect.center());
        tactile::trigger_bloom(ui.ctx(), id, origin, MINT);
    }
    tactile::paint_bloom(ui, id, visual_rect, f32::from(radius));
    if response.has_focus() {
        ui.painter()
            .rect_stroke(visual_rect, radius, Stroke::new(1.0_f32, MINT), StrokeKind::Inside);
    }
    response
}

pub(super) fn kind_badge(painter: &Painter, right_center: Pos2, text: &str, color: Color32) -> Rect {
    let galley = painter.layout_no_wrap(text.to_owned(), FontId::proportional(11.), color);
    let width = (galley.size().x + 12.).max(36.);
    let rect = Align2::RIGHT_CENTER.anchor_size(right_center, vec2(width, 20.));
    painter.rect_filled(rect, 5, color.gamma_multiply(0.12));
    painter.galley(rect.center() - galley.size() * 0.5, galley, color);
    rect
}

pub(super) fn empty_state(ui: &mut Ui, glyph: Icon, title: &str, hint: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space(12.);
        ui.spacing_mut().item_spacing.y = 6.;
        let (tile, _) = ui.allocate_exact_size(vec2(36., 36.), Sense::hover());
        ui.painter().rect_filled(tile, 10, MINT.gamma_multiply(0.10));
        icon(ui.painter(), glyph, tile.center(), 19., MINT);
        ui.add(egui::Label::new(egui::RichText::new(title).strong().color(super::TEXT)).wrap());
        ui.add(egui::Label::new(egui::RichText::new(hint).small().color(super::MUTED)).wrap());
        ui.add_space(8.);
    });
}

pub(super) fn menu_style(ui: &mut Ui) {
    let style = ui.style_mut();
    style.spacing.interact_size.y = 30.;
    style.spacing.button_padding = vec2(10., 4.);
    style.spacing.item_spacing.y = 3.;
    let w = &mut style.visuals.widgets;
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
        state.corner_radius = egui::CornerRadius::same(6);
        state.bg_stroke = Stroke::NONE;
        state.expansion = 0.;
    }
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.hovered.weak_bg_fill = ISLAND_HOVER;
    w.active.weak_bg_fill = ISLAND_ACTIVE;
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
    Grid,
    Crop,
    Scan,
    Pin,
    Dropper,
    Pen,
    Languages,
    Qr,
    Search,
    Plus,
    Close,
    Alert,
    Info,
    Code,
    Terminal,
    Computer,
    Settings,
    Power,
    Restart,
    Folder,
    Document,
}

impl Icon {
    pub(super) fn plugin(name: Option<&str>) -> Self {
        match name {
            Some("builtin:languages") => Self::Languages,
            Some("builtin:qr") => Self::Qr,
            Some("builtin:code") => Self::Code,
            _ => Self::Terminal,
        }
    }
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
        Icon::Pen => {
            line(&[(3., 21.), (4., 16.), (17., 3.), (21., 7.), (8., 20.), (3., 21.)]);
            line(&[(14., 6.), (18., 10.)]);
        }
        Icon::Grid | Icon::Qr => {
            for (x, y) in [(3., 3.), (14., 3.), (3., 14.)] {
                rectangle(x, y, x + 7., y + 7.);
            }
            if matches!(icon, Icon::Grid) {
                rectangle(14., 14., 21., 21.);
            } else {
                line(&[(14., 17.), (14., 14.), (17., 14.)]);
                line(&[(17., 21.), (21., 21.), (21., 17.)]);
            }
        }
        Icon::Crop => {
            line(&[(6., 2.), (6., 18.), (22., 18.)]);
            line(&[(2., 6.), (18., 6.), (18., 22.)]);
        }
        Icon::Scan => {
            for (x, y) in [(1., 1.), (-1., 1.), (1., -1.), (-1., -1.)] {
                line(&[
                    (12. + 5. * x, 12. + 9. * y),
                    (12. + 9. * x, 12. + 9. * y),
                    (12. + 9. * x, 12. + 5. * y),
                ]);
            }
            line(&[(8., 8.), (16., 8.)]);
            line(&[(12., 8.), (12., 16.)]);
        }
        Icon::Pin => {
            line(&[
                (14., 3.),
                (21., 10.),
                (18., 10.),
                (14., 14.),
                (14., 18.),
                (6., 10.),
                (10., 10.),
                (14., 6.),
                (14., 3.),
            ]);
            line(&[(10., 14.), (3., 21.)]);
        }
        Icon::Dropper => {
            line(&[(10., 7.), (17., 14.)]);
            line(&[
                (12., 9.),
                (18., 3.),
                (21., 6.),
                (15., 12.),
                (7., 20.),
                (3., 21.),
                (4., 17.),
                (12., 9.),
            ]);
        }
        Icon::Languages => {
            line(&[(2., 6.), (14., 6.)]);
            line(&[(8., 3.), (8., 6.)]);
            line(&[(12., 6.), (9., 12.), (3., 17.)]);
            line(&[(5., 9.), (10., 15.)]);
            line(&[(12., 21.), (17., 10.), (22., 21.)]);
            line(&[(14., 17.), (20., 17.)]);
        }
        Icon::Search => {
            painter.circle_stroke(point(10.0, 10.0), 6.1 * unit, stroke);
            line(&[(14.5, 14.5), (20.0, 20.0)]);
        }
        Icon::Plus => {
            line(&[(5.0, 12.0), (19.0, 12.0)]);
            line(&[(12.0, 5.0), (12.0, 19.0)]);
        }
        Icon::Alert | Icon::Info => {
            painter.circle_stroke(center, 9.5 * unit, stroke);
            let (start, end, dot) = if matches!(icon, Icon::Alert) {
                (7., 13., 16.5)
            } else {
                (11., 17., 7.5)
            };
            line(&[(12., start), (12., end)]);
            painter.circle_filled(point(12., dot), 1.25 * unit, color);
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
