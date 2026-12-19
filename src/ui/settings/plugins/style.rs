use super::*;
use egui::{Align, Button, FontId, Layout, Response, TextEdit, TextStyle, vec2};

pub(super) const CONTROL_HEIGHT: f32 = 30.;

pub(super) fn apply(ui: &mut Ui) {
    let style = ui.style_mut();
    for (kind, size) in [
        (TextStyle::Body, 13.),
        (TextStyle::Button, 13.),
        (TextStyle::Small, 12.),
    ] {
        style.text_styles.insert(kind, FontId::proportional(size));
    }
    style.spacing.interact_size.y = CONTROL_HEIGHT;
    style.spacing.button_padding = vec2(10., 5.);
    style.spacing.item_spacing = vec2(8., 8.);
    style.visuals.weak_text_color = Some(MUTED);
    let w = &mut style.visuals.widgets;
    w.inactive.weak_bg_fill = super::super::ISLAND_SURFACE;
    w.inactive.bg_stroke = Stroke::new(1.0_f32, egui::Color32::from_white_alpha(32));
    w.hovered.bg_stroke = Stroke::new(1.0_f32, egui::Color32::from_white_alpha(64));
    w.hovered.weak_bg_fill = super::super::ISLAND_HOVER;
    w.active.bg_stroke = Stroke::new(1.0_f32, MINT.gamma_multiply(0.7));
    for state in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        state.corner_radius = egui::CornerRadius::same(6);
        state.expansion = 0.;
    }
}

pub(super) fn field(value: &mut String) -> TextEdit<'_> {
    TextEdit::singleline(value)
        .margin(Margin::symmetric(10, 4))
        .min_size(vec2(0., CONTROL_HEIGHT))
        .vertical_align(Align::Center)
}

pub(super) fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    if !enabled {
        return secondary_button(ui, text, false);
    }
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (state, opacity) in [
            (&mut w.inactive, 0.10),
            (&mut w.hovered, 0.18),
            (&mut w.active, 0.25),
        ] {
            state.weak_bg_fill = MINT.gamma_multiply(opacity);
            state.bg_stroke = Stroke::new(1.0_f32, MINT.gamma_multiply(opacity * 2.5));
        }
        ui.button(RichText::new(text).color(MINT))
    })
    .inner
}

pub(super) fn secondary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.add_enabled(enabled, Button::new(text))
}

pub(super) fn tab(ui: &mut Ui, label: &str, selected: bool) -> Response {
    let response = ui.add(
        Button::new(
            RichText::new(label)
                .size(13.5)
                .color(if selected { TEXT } else { MUTED }),
        )
        .frame(false)
        .selected(selected),
    );
    let intensity = ui.ctx().animate_bool_responsive(
        response.id.with("underline"),
        selected || response.hovered() || response.has_focus(),
    );
    if intensity > 0. {
        let rect = response.rect;
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() + ui.spacing().item_spacing.y + 4.,
            Stroke::new(
                2.0_f32,
                if selected {
                    MINT
                } else {
                    MUTED.gamma_multiply(intensity)
                },
            ),
        );
    }
    response
}

// Anchor the action to the far edge before measuring a potentially long label.
pub(super) fn trailing_row<R>(
    ui: &mut Ui,
    label: RichText,
    action: impl FnOnce(&mut Ui) -> R,
) -> R {
    let tooltip = label.text().to_owned();
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let result = action(ui);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(egui::Label::new(label).truncate())
                    .on_hover_text(tooltip);
            });
            result
        })
        .inner
    })
    .inner
}

pub(super) fn chevron(ui: &Ui, center: egui::Pos2, angle: f32) {
    let rotate = egui::emath::Rot2::from_angle(angle);
    let points = [vec2(-2., -3.5), vec2(1.5, 0.), vec2(-2., 3.5)];
    ui.painter().add(egui::Shape::line(
        points.map(|p| center + rotate * p).to_vec(),
        Stroke::new(1.4_f32, MUTED),
    ));
}

pub(super) fn disclosure(ui: &mut Ui, openness: f32, response: &Response) {
    chevron(
        ui,
        response.rect.center(),
        openness * std::f32::consts::FRAC_PI_2,
    )
}
