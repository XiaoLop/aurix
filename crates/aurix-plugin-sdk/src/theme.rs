use std::hash::Hash;

use crate::panel::Choice;
use egui::{
    Color32, CornerRadius, Margin, Response, RichText, Sense, Stroke, StrokeKind, Ui, vec2,
};

pub const ISLAND_BG: Color32 = Color32::from_rgb(12, 13, 17);
pub const ISLAND_FIELD: Color32 = Color32::from_rgb(16, 18, 24);
pub const ISLAND_SURFACE: Color32 = Color32::from_rgb(20, 22, 29);
pub const ISLAND_HOVER: Color32 = Color32::from_rgb(29, 32, 42);
pub const ISLAND_ACTIVE: Color32 = Color32::from_rgb(31, 41, 56);
pub const RIM_SOFT: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 18);
pub const RIM: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 46);
pub const TEXT: Color32 = Color32::from_rgb(245, 247, 252);
pub const MUTED: Color32 = Color32::from_rgb(150, 158, 176);
pub const DIM: Color32 = Color32::from_rgb(98, 106, 124);
pub const MINT: Color32 = Color32::from_rgb(110, 231, 183);
pub const CYAN: Color32 = Color32::from_rgb(96, 195, 255);
pub const AMBER: Color32 = Color32::from_rgb(251, 191, 108);
pub const CORAL: Color32 = Color32::from_rgb(251, 113, 133);

pub fn apply_panel_style(ui: &mut Ui) {
    let style = ui.style_mut();
    style.spacing.item_spacing = vec2(8.0, 8.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    let visuals = &mut style.visuals;
    visuals.extreme_bg_color = ISLAND_FIELD;
    visuals.text_cursor.stroke = Stroke::new(1.5_f32, MINT);
    visuals.selection.bg_fill = ISLAND_ACTIVE;
    visuals.selection.stroke = Stroke::new(1.0_f32, MINT);

    visuals.widgets.noninteractive.bg_fill = ISLAND_SURFACE;
    visuals.widgets.noninteractive.weak_bg_fill = ISLAND_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, RIM_SOFT);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);

    visuals.widgets.inactive.bg_fill = ISLAND_FIELD;
    visuals.widgets.inactive.weak_bg_fill = ISLAND_FIELD;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, RIM_SOFT);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);

    visuals.widgets.hovered.bg_fill = ISLAND_HOVER;
    visuals.widgets.hovered.weak_bg_fill = ISLAND_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, RIM);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);

    visuals.widgets.active.bg_fill = ISLAND_ACTIVE;
    visuals.widgets.active.weak_bg_fill = ISLAND_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, MINT.gamma_multiply(0.55));
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
}

pub fn card() -> egui::Frame {
    egui::Frame::NONE
        .fill(ISLAND_SURFACE)
        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(14)
        .inner_margin(14)
}

pub fn field_box() -> egui::Frame {
    egui::Frame::NONE
        .fill(ISLAND_FIELD)
        .stroke(Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(12, 10))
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
    let button = egui::Button::new(RichText::new(text).size(12.5).strong().color(if enabled {
        MINT
    } else {
        DIM
    }))
    .fill(if enabled {
        MINT.gamma_multiply(0.14)
    } else {
        ISLAND_FIELD
    })
    .stroke(Stroke::new(
        1.0_f32,
        if enabled {
            MINT.gamma_multiply(0.45)
        } else {
            RIM_SOFT
        },
    ))
    .corner_radius(8)
    .min_size(vec2(0.0, 28.0));
    ui.add_enabled(enabled, button)
}

pub fn secondary_button(ui: &mut Ui, text: &str, enabled: bool) -> Response {
    let button = egui::Button::new(
        RichText::new(text)
            .size(12.5)
            .color(if enabled { TEXT } else { DIM }),
    )
    .fill(ISLAND_FIELD)
    .stroke(Stroke::new(1.0_f32, RIM_SOFT))
    .corner_radius(8)
    .min_size(vec2(0.0, 28.0));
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
