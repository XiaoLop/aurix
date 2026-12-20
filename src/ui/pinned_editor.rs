use std::path::PathBuf;

use eframe::egui::{self, Align, Key, Layout, Ui};

use super::{
    CORAL, MUTED, TEXT,
    settings::style::{self, field, primary_button, secondary_button},
};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Pending,
    Save,
    Cancel,
}

pub(super) fn parse_path(input: &str) -> PathBuf {
    PathBuf::from(input.trim().trim_matches('"'))
}

fn panel_text_field(ui: &mut Ui, id_salt: &str, heading: &str, value: &mut String) -> bool {
    ui.label(egui::RichText::new(heading).small().color(MUTED));
    let output = ui.add(
        field(value)
            .id(ui.make_persistent_id(id_salt))
            .desired_width(f32::INFINITY),
    );
    output.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
}

pub(super) fn draw(
    ui: &mut Ui,
    title: &str,
    name: &mut String,
    path: Option<&mut String>,
    error: &str,
) -> Decision {
    style::apply(ui);
    ui.spacing_mut().item_spacing.y = 4.;
    let close = ui
        .horizontal(|ui| {
            ui.label(egui::RichText::new(title).size(15.).strong().color(TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.small_button("✕").clicked()
            })
            .inner
        })
        .inner;
    if close {
        return Decision::Cancel;
    }
    ui.add_space(6.);
    let mut submit = panel_text_field(ui, "edit-name", "显示名称", name);
    if let Some(path) = path {
        ui.add_space(4.);
        submit |= panel_text_field(ui, "edit-path", "目标完整路径", path);
    }
    if !error.is_empty() {
        ui.add(egui::Label::new(egui::RichText::new(error).small().color(CORAL)).truncate())
            .on_hover_text(error);
    }
    ui.add_space(6.);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let save = primary_button(ui, "保存", true).clicked();
            if secondary_button(ui, "取消", true).clicked() {
                Decision::Cancel
            } else if save || submit {
                Decision::Save
            } else {
                Decision::Pending
            }
        })
        .inner
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_windows_paths_keep_spaces_and_unicode() {
        for path in [
            r"C:\Program Files\应用\tool.exe",
            r"\\server\共享目录\报告 1.pdf",
        ] {
            assert_eq!(parse_path(&format!("  \"{path}\"  ")), PathBuf::from(path));
            assert_eq!(parse_path(path), PathBuf::from(path));
        }
    }

    #[test]
    fn long_fields_leave_room_for_actions_and_enter_submits() {
        let ctx = egui::Context::default();
        crate::ui::configure(&ctx);
        for has_path in [true, false] {
            let mut name = "非常长的应用名称".repeat(48);
            let mut path = r"C:\资料 文件夹".repeat(48);
            let height = if has_path { 304. } else { 228. };
            for enter in [false, true] {
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(348., height),
                    )),
                    ..Default::default()
                };
                if enter {
                    input.events.push(egui::Event::Key {
                        key: Key::Enter,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::NONE.inner_margin(16))
                        .show(ctx, |ui| {
                            if !enter {
                                let id = ui.make_persistent_id(if has_path {
                                    "edit-path"
                                } else {
                                    "edit-name"
                                });
                                ui.memory_mut(|m| m.request_focus(id));
                            }
                            let bounds = ui.max_rect();
                            let decision = draw(
                                ui,
                                "编辑应用",
                                &mut name,
                                has_path.then_some(&mut path),
                                &"路径错误".repeat(80),
                            );
                            assert_eq!(
                                decision,
                                if enter {
                                    Decision::Save
                                } else {
                                    Decision::Pending
                                }
                            );
                            assert!(
                                bounds.expand(1.).contains_rect(ui.min_rect()),
                                "{bounds:?} {:?}",
                                ui.min_rect()
                            );
                        });
                });
            }
        }
    }
}
