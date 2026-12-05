use crate::panel::Choice;
use egui::{Color32, Ui};

pub const ISLAND_BG: Color32 = Color32::from_rgb(12, 13, 17);
pub const ISLAND_SURFACE: Color32 = Color32::from_rgb(20, 22, 29);
pub const RIM_SOFT: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 18);
pub const TEXT: Color32 = Color32::from_rgb(245, 247, 252);
pub const MUTED: Color32 = Color32::from_rgb(150, 158, 176);
pub const MINT: Color32 = Color32::from_rgb(110, 231, 183);
pub const AMBER: Color32 = Color32::from_rgb(251, 191, 108);
pub const CORAL: Color32 = Color32::from_rgb(251, 113, 133);

pub fn card() -> egui::Frame {
    egui::Frame::NONE
        .fill(ISLAND_SURFACE)
        .stroke(egui::Stroke::new(1.0_f32, RIM_SOFT))
        .corner_radius(14)
        .inner_margin(12)
}

pub fn status(ui: &mut Ui, text: &str, color: Color32) {
    ui.label(egui::RichText::new(text).color(color));
}

pub fn code_block(ui: &mut Ui, code: &str) {
    ui.add(
        egui::Label::new(egui::RichText::new(code).monospace())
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
    egui::ComboBox::new(id, label)
        .selected_text(selected)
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
    changed
}
