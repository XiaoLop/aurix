use super::{Icon, MINT, MUTED, TEXT, icon};
pub(super) use aurix_plugin_sdk::theme::CONTROL_HEIGHT;
use aurix_plugin_sdk::theme::FIELD_PADDING;
pub(crate) use aurix_plugin_sdk::theme::{primary_button, secondary_button};
use eframe::egui::{self, Margin, RichText, Stroke, Ui};
use egui::{Align, Button, Layout, Response, TextEdit, TextStyle, vec2};

pub(super) const SWITCH_SIZE: egui::Vec2 = vec2(36., 20.);

pub(in crate::ui) fn apply(ui: &mut Ui) {
    aurix_plugin_sdk::theme::apply_panel_style(ui);
}

pub(crate) fn field(value: &mut String) -> TextEdit<'_> {
    TextEdit::singleline(value)
        .margin(Margin::symmetric(FIELD_PADDING, 4))
        .min_size(vec2(0., CONTROL_HEIGHT))
        .vertical_align(Align::Center)
}

pub(crate) fn checkbox(ui: &mut Ui, checked: &mut bool, text: impl Into<egui::WidgetText>) -> Response {
    // Retain egui's native click target, keyboard handling and accessibility metadata.
    ui.scope(|ui| {
        ui.spacing_mut().icon_width = 16.;
        ui.spacing_mut().icon_width_inner = 9.;
        ui.spacing_mut().icon_spacing = 8.;
        let w = &mut ui.visuals_mut().widgets;
        for state in [&mut w.inactive, &mut w.hovered, &mut w.active] {
            state.corner_radius = egui::CornerRadius::same(4);
            if *checked {
                state.bg_fill = MINT;
                state.fg_stroke = Stroke::new(2.0_f32, aurix_plugin_sdk::theme::ON_MINT);
            }
        }
        let label: egui::WidgetText = text.into();
        let response = ui.checkbox(checked, label);
        if response.has_focus() {
            ui.painter().rect_stroke(response.rect.expand(1.), 5, Stroke::new(1.0_f32, MINT), egui::StrokeKind::Outside);
        }
        response
    }).inner
}

pub(in crate::ui) fn combo(id: impl std::hash::Hash, width: f32) -> egui::ComboBox {
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .truncate()
        .icon(|ui, rect, _, open| {
            let direction = if open { -1. } else { 1. };
            chevron(ui, rect.center(), direction * std::f32::consts::FRAC_PI_2)
        })
}

pub(super) fn modal(id: &'static str) -> egui::Modal {
    egui::Modal::new(id.into())
        .backdrop_color(egui::Color32::from_black_alpha(155))
        .frame(egui::Frame::NONE
            .fill(aurix_plugin_sdk::theme::ISLAND_SURFACE)
            .stroke(Stroke::new(1.0_f32, super::RIM))
            .corner_radius(16)
            .inner_margin(20))
}

pub(super) fn danger_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (state, opacity) in [(&mut w.inactive, 0.10), (&mut w.hovered, 0.20), (&mut w.active, 0.28)] {
            state.weak_bg_fill = super::CORAL.gamma_multiply(opacity);
            state.bg_stroke = Stroke::new(1.0_f32, super::CORAL.gamma_multiply(0.45));
        }
        ui.add_enabled(enabled, Button::new(RichText::new(text).color(super::CORAL)))
    }).inner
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
pub(crate) fn trailing_row<R>(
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

pub(crate) fn disclosure(ui: &mut Ui, openness: f32, response: &Response) {
    chevron(
        ui,
        response.rect.center(),
        openness * std::f32::consts::FRAC_PI_2,
    )
}

pub(in crate::ui) fn search_field(ui: &mut Ui, value: &mut String, hint: &str) {
    let search = ui.add(
        field(value)
            .margin(Margin {
                left: 30,
                right: FIELD_PADDING,
                top: 4,
                bottom: 4,
            })
            .hint_text(RichText::new(hint).color(MUTED))
            .desired_width(f32::INFINITY),
    );
    icon(
        ui.painter(),
        Icon::Search,
        search.rect.left_center() + egui::vec2(15., 0.),
        14.,
        MUTED,
    );
}

// Measure the actual button labels so the field can fill the row at any DPI.
pub(crate) fn field_before_buttons<'a>(
    ui: &Ui,
    value: &'a mut String,
    labels: &[&str],
) -> TextEdit<'a> {
    let font = TextStyle::Button.resolve(ui.style());
    let actions: f32 = labels
        .iter()
        .map(|label| {
            let size = ui
                .painter()
                .layout_no_wrap((*label).into(), font.clone(), TEXT)
                .size();
            size.x + 2. * ui.spacing().button_padding.x + ui.spacing().item_spacing.x
        })
        .sum();
    let inner = ui.available_width() - actions - 2. * f32::from(FIELD_PADDING);
    field(value).desired_width(inner.max(24.))
}
