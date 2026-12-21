use std::hash::Hash;

use crate::panel::Choice;
use egui::{
    Color32, CornerRadius, Margin, Response, RichText, Sense, Stroke, StrokeKind, Ui, vec2,
};

pub const ISLAND_BG: Color32 = Color32::from_rgb(19, 20, 24);
pub const ISLAND_FIELD: Color32 = Color32::from_rgb(17, 18, 22);
pub const ISLAND_SURFACE: Color32 = Color32::from_rgb(27, 28, 33);
pub const ISLAND_HOVER: Color32 = Color32::from_rgb(40, 42, 49);
pub const ISLAND_ACTIVE: Color32 = Color32::from_rgb(27, 41, 39);
pub const RIM_SOFT: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 18);
pub const RIM: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 34);
pub const TEXT: Color32 = Color32::from_rgb(239, 241, 244);
pub const MUTED: Color32 = Color32::from_rgb(164, 169, 180);
pub const DIM: Color32 = Color32::from_rgb(135, 141, 154);
pub const MINT: Color32 = Color32::from_rgb(110, 231, 183);
pub const CYAN: Color32 = Color32::from_rgb(96, 195, 255);
pub const AMBER: Color32 = Color32::from_rgb(251, 191, 108);
pub const CORAL: Color32 = Color32::from_rgb(244, 125, 131);

pub const INTERACTION_MS: u32 = 120;
pub const PANEL_MS: u32 = 160;
pub const WINDOW_HEADER: i32 = 48;
pub const WINDOW_BUTTON_WIDTH: i32 = 34;
pub const WINDOW_BUTTON_HEIGHT: i32 = 28;
pub const BODY_SIZE: f32 = 13.;
pub const CAPTION_SIZE: f32 = 12.;
pub const CONTROL_HEIGHT: f32 = 34.0;
pub const CONTROL_RADIUS: u8 = 8;
pub const FIELD_PADDING: i8 = 12;
pub const ON_MINT: Color32 = Color32::from_rgb(16, 44, 35);
pub const SWITCH_OFF: Color32 = Color32::from_rgb(73, 77, 87);
pub const BUTTON_BG: Color32 = Color32::from_rgb(36, 38, 44);

pub fn apply_typography(style: &mut egui::Style) {
    for (kind, size) in [
        (egui::TextStyle::Heading, 18.),
        (egui::TextStyle::Body, BODY_SIZE),
        (egui::TextStyle::Button, BODY_SIZE),
        (egui::TextStyle::Small, CAPTION_SIZE),
    ] {
        style.text_styles.insert(kind, egui::FontId::proportional(size));
    }
}

pub fn apply_panel_style(ui: &mut Ui) {
    let style = ui.style_mut();
    apply_typography(style);
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.interact_size.y = CONTROL_HEIGHT;
    style.spacing.button_padding = vec2(12.0, 5.0);
    let visuals = &mut style.visuals;
    visuals.weak_text_color = Some(MUTED);
    visuals.extreme_bg_color = ISLAND_FIELD;
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, MINT);
    visuals.selection.bg_fill = ISLAND_ACTIVE;
    visuals.selection.stroke = Stroke::new(1.0_f32, MINT);
    let w = &mut visuals.widgets;
    for (state, fill, stroke) in [
        (&mut w.noninteractive, ISLAND_SURFACE, RIM_SOFT),
        (&mut w.inactive, BUTTON_BG, RIM),
        (&mut w.hovered, ISLAND_HOVER, Color32::from_white_alpha(52)),
        (&mut w.active, ISLAND_ACTIVE, MINT),
        (&mut w.open, ISLAND_ACTIVE, MINT),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0_f32, stroke);
        state.corner_radius = CornerRadius::same(CONTROL_RADIUS);
        state.expansion = 0.0;
    }
}

pub fn card() -> egui::Frame {
    egui::Frame::NONE
        .fill(ISLAND_SURFACE)
        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(12)
        .inner_margin(Margin::symmetric(16, 12))
}

pub fn field_box() -> egui::Frame {
    egui::Frame::NONE
        .fill(ISLAND_FIELD)
        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(CONTROL_RADIUS)
        .inner_margin(Margin::symmetric(FIELD_PADDING, 8))
}

pub fn hairline(ui: &mut Ui) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, 1.0), Sense::hover());
    ui.painter()
        .hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, RIM_SOFT));
}

pub fn badge(ui: &mut Ui, text: &str, color: Color32) {
    egui::Frame::NONE
        .fill(color.gamma_multiply(0.12))
        .stroke(Stroke::new(1.0_f32, color.gamma_multiply(0.28)))
        .corner_radius(9)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(RichText::new(text).size(11.5).color(color)).selectable(false),
            );
        });
}

pub fn primary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    if !enabled {
        return secondary_button(ui, text, false);
    }
    ui.scope(|ui| {
        let w = &mut ui.visuals_mut().widgets;
        for (state, fill) in [
            (&mut w.inactive, MINT),
            (&mut w.hovered, Color32::from_rgb(146, 242, 207)),
            (&mut w.active, Color32::from_rgb(87, 202, 159)),
        ] {
            state.weak_bg_fill = fill;
            state.bg_stroke = Stroke::NONE;
        }
        ui.add(egui::Button::new(RichText::new(text).size(13.0).strong().color(ON_MINT))
            .corner_radius(CONTROL_RADIUS)
            .min_size(vec2(0.0, CONTROL_HEIGHT)))
    })
    .inner
}

pub fn secondary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let button = egui::Button::new(RichText::new(text).size(13.0).color(TEXT))
        .corner_radius(CONTROL_RADIUS)
        .min_size(vec2(0.0, CONTROL_HEIGHT));
    ui.add_enabled(enabled, button)
}

pub fn ghost_button(ui: &mut Ui, text: &str) -> Response {
    let button = egui::Button::new(RichText::new(text).size(11.5).color(MUTED))
        .fill(ISLAND_BG.gamma_multiply(0.55))
        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(8)
        .min_size(vec2(0.0, 24.0));
    ui.add(button)
}

pub fn segmented_pills(
    ui: &mut Ui,
    id_salt: impl Hash,
    value: &mut String,
    options: &[Choice],
    enabled: bool,
) -> bool {
    let mut changed = false;
    egui::Frame::NONE
        .fill(ISLAND_FIELD)
        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(9)
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().interact_size.y = 22.0;
            ui.push_id(id_salt, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    for choice in options {
                        let selected = choice.value == *value;
                        let galley = ui.painter().layout_no_wrap(
                            choice.label.clone(),
                            egui::FontId::proportional(12.0),
                            TEXT,
                        );
                        let size = vec2(galley.rect.width() + 16.0, 22.0);
                        let (rect, response) = ui.allocate_exact_size(
                            size,
                            if enabled {
                                Sense::click()
                            } else {
                                Sense::hover()
                            },
                        );
                        let hover_t = ui.ctx().animate_bool_responsive(
                            response.id.with("hover"),
                            enabled && response.hovered() && !selected,
                        );
                        if selected {
                            ui.painter().rect(
                                rect,
                                6,
                                ISLAND_ACTIVE,
                                Stroke::new(1.0_f32, MINT.gamma_multiply(0.48)),
                                StrokeKind::Inside,
                            );
                        } else if hover_t > 0.01 {
                            ui.painter().rect_filled(
                                rect,
                                6,
                                ISLAND_HOVER.gamma_multiply(hover_t),
                            );
                        }
                        if response.has_focus() {
                            ui.painter().rect_stroke(
                                rect,
                                6,
                                Stroke::new(1.0_f32, MINT),
                                StrokeKind::Inside,
                            );
                        }
                        let text_color = if !enabled {
                            DIM
                        } else if selected {
                            MINT
                        } else if response.hovered() {
                            TEXT
                        } else {
                            MUTED
                        };
                        ui.painter().text(
                            rect.center(),
                            egui::Align2::CENTER_CENTER,
                            &choice.label,
                            egui::FontId::proportional(12.0),
                            text_color,
                        );
                        if enabled && response.clicked() && !selected {
                            value.clone_from(&choice.value);
                            changed = true;
                        }
                    }
                });
            });
        });
    changed
}

pub fn status(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).size(12.5).color(color));
}

pub fn code_block(ui: &mut Ui, code: &str) {
    ui.add(
        egui::Label::new(RichText::new(code).monospace())
            .wrap()
            .selectable(true),
    );
}

pub fn draw_select(
    ui: &mut Ui,
    id: &str,
    label: &str,
    value: &mut String,
    options: &[Choice],
) -> bool {
    let selected = options
        .iter()
        .find(|choice| choice.value == *value)
        .map(|choice| choice.label.as_str())
        .unwrap_or("");
    let mut changed = false;
    let mut draw_combo = |ui: &mut Ui| {
        egui::ComboBox::from_id_salt(id)
            .selected_text(RichText::new(selected).size(12.0).color(TEXT))
            .height(180.0)
            .show_ui(ui, |ui| {
                for choice in options {
                    if ui
                        .selectable_label(choice.value == *value, &choice.label)
                        .clicked()
                        && choice.value != *value
                    {
                        value.clone_from(&choice.value);
                        changed = true;
                    }
                }
            });
    };
    if label.is_empty() {
        draw_combo(ui);
    } else {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label(RichText::new(label).size(12.0).color(MUTED));
            draw_combo(ui);
        });
    }
    changed
}
