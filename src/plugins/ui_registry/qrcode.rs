use aurix_plugin_sdk::{
    Attachment, HostContext, LaunchContext, PanelMode, PluginUi, QueryEditor, UiDirective,
    egui::{self, Color32, ColorImage, RichText, TextureHandle, TextureOptions, Ui},
    theme::{
        CORAL, CYAN, DIM, MINT, MUTED, TEXT, badge, card, field_box, primary_button,
        secondary_button,
    },
};
use image::{Rgba, RgbaImage};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment};

const EMBEDDED_EMPTY_HEIGHT: f32 = 144.0;
const EMBEDDED_READY_HEIGHT: f32 = 232.0;

pub(super) fn create() -> Box<dyn PluginUi> {
    Box::<QrPanel>::default()
}

#[derive(Default)]
struct QrPanel {
    input: String,
    preview: Option<(RgbaImage, TextureHandle)>,
    status: Option<(bool, String)>,
    composing: bool,
    editor_focused: bool,
    close_on_empty: bool,
}

impl QrPanel {
    fn set_input(&mut self, next: &str, ctx: &egui::Context) {
        if !next.trim().is_empty() {
            self.close_on_empty = true;
        }
        if self.input == next && (self.preview.is_some() || next.trim().is_empty()) {
            return;
        }
        self.input = next.into();
        self.status = None;
        if self.input.trim().is_empty() {
            self.preview = None;
            return;
        }
        self.generate(ctx);
    }

    fn generate(&mut self, ctx: &egui::Context) {
        self.status = None;
        self.preview = match qr_image(&self.input) {
            Ok(image) => {
                let size = [image.width() as usize, image.height() as usize];
                let texture = ctx.load_texture(
                    "qrcode-preview",
                    ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                    TextureOptions::NEAREST,
                );
                Some((image, texture))
            }
            Err(error) => {
                self.status = Some((true, error.into()));
                None
            }
        };
    }

    fn detached_input(&mut self, ui: &mut Ui) -> (bool, bool) {
        let editor = ui.id().with("qrcode-source");
        if !self.editor_focused {
            ui.memory_mut(|memory| memory.request_focus(editor));
            self.editor_focused = true;
        }
        let mut ime = self.composing;
        ui.input(|input| {
            for event in &input.events {
                if let egui::Event::Ime(event) = event {
                    ime = true;
                    match event {
                        egui::ImeEvent::Preedit(_) => self.composing = true,
                        egui::ImeEvent::Commit(_) | egui::ImeEvent::Disabled => {
                            self.composing = false
                        }
                        _ => {}
                    }
                }
            }
        });
        let enter = !ime
            && self.can_submit()
            && ui.memory(|memory| memory.has_focus(editor))
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let mut draft = self.input.clone();
        field_box().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.add(
                egui::TextEdit::multiline(&mut draft)
                    .id(editor)
                    .frame(false)
                    .hint_text(RichText::new("输入文字、网址或任意内容，实时生成二维码…").color(DIM))
                    .desired_rows(3)
                    .desired_width(f32::INFINITY),
            );
        });
        let changed = !self.composing && draft != self.input;
        if changed {
            self.set_input(&draft, ui.ctx());
        }
        if ime && !self.composing {
            ui.ctx().request_repaint();
        }
        (!ime, enter && !changed)
    }
}

impl PluginUi for QrPanel {
    fn on_open(&mut self, launch: LaunchContext, host: &mut HostContext<'_>) {
        let trimmed = launch.query.trim();
        let initial = if trimmed.eq_ignore_ascii_case("/qr") {
            ""
        } else if let Some((prefix, rest)) = trimmed.split_once(char::is_whitespace)
            && prefix.eq_ignore_ascii_case("/qr")
        {
            rest.trim_start()
        } else if trimmed.eq_ignore_ascii_case("生成二维码")
            || trimmed == "二维码"
            || trimmed.eq_ignore_ascii_case("qrcode")
        {
            ""
        } else {
            trimmed
        };
        self.set_input(initial, host.ctx);
    }

    fn on_input_changed(&mut self, query: &str, _: &[Attachment], host: &mut HostContext<'_>) {
        self.set_input(query, host.ctx);
    }

    fn draw(&mut self, ui: &mut Ui, mode: PanelMode, host: &mut HostContext<'_>) -> UiDirective {
        let (committed, enter) = if mode == PanelMode::Detached {
            self.detached_input(ui)
        } else {
            (host.committed_input, host.submit_pressed)
        };
        if mode == PanelMode::Embedded
            && committed
            && self.close_on_empty
            && self.input.trim().is_empty()
        {
            return UiDirective::ClosePanel;
        }
        if mode == PanelMode::Detached {
            ui.add_space(8.0);
        }

        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if mode == PanelMode::Embedded {
                ui.set_min_height(self.desired_height() - 32.0);
            }

            ui.horizontal(|ui| {
                ui.label(RichText::new("生成二维码").size(14.0).strong().color(TEXT));
                if !self.input.trim().is_empty() {
                    let chars = self.input.trim().chars().count();
                    badge(ui, &format!("{chars} 字符"), CYAN);
                }
            });

            if let Some((image, texture)) = &self.preview {
                let side = if mode == PanelMode::Detached {
                    ui.available_width().min(200.0)
                } else {
                    148.0
                };
                let mut copy_clicked = false;
                let mut save_clicked = false;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    egui::Frame::NONE
                        .fill(Color32::WHITE)
                        .corner_radius(10)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.image((texture.id(), egui::Vec2::splat(side)));
                        });

                    ui.vertical(|ui| {
                        let right_w = ui.available_width();
                        ui.set_min_width(right_w);
                        field_box().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.set_min_height(52.0);
                            ui.set_max_height(52.0);
                            egui::ScrollArea::vertical()
                                .id_salt("qrcode-content-preview")
                                .max_height(52.0)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(self.input.trim())
                                                .size(12.5)
                                                .color(MUTED),
                                        )
                                        .wrap()
                                        .selectable(true),
                                    );
                                });
                        });
                        ui.label(
                            RichText::new("中级容错 (ECC-M) · 输入内容实时更新")
                                .size(11.5)
                                .color(DIM),
                        );
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            copy_clicked =
                                primary_button(ui, "复制图片  ↵", committed).clicked();
                            save_clicked = secondary_button(ui, "保存 PNG", true).clicked();
                        });
                        if let Some((is_error, status)) = &self.status {
                            badge(ui, status, if *is_error { CORAL } else { MINT });
                        }
                    });
                });

                if copy_clicked || (committed && enter) {
                    self.status = Some(match crate::platform::copy_image(image) {
                        Ok(()) => (false, "已复制二维码到剪贴板".into()),
                        Err(error) => (true, format!("无法复制二维码：{error}")),
                    });
                } else if save_clicked {
                    self.status = match crate::platform::save_qr_image(image) {
                        Ok(Some(_)) => Some((false, "已保存 PNG 二维码".into())),
                        Ok(None) => None,
                        Err(error) => Some((true, format!("无法保存二维码：{error}"))),
                    };
                }
            } else {
                field_box().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(58.0);
                    if let Some((true, error)) = &self.status {
                        ui.add(
                            egui::Label::new(RichText::new(error).size(13.0).color(CORAL)).wrap(),
                        );
                    } else {
                        ui.label(
                            RichText::new("在上方输入框输入文字、链接或任意内容，将在此处实时生成二维码")
                                .size(13.0)
                                .color(DIM),
                        );
                    }
                });
            }
        });
        UiDirective::None
    }

    fn desired_height(&self) -> f32 {
        if self.preview.is_some() {
            EMBEDDED_READY_HEIGHT
        } else {
            EMBEDDED_EMPTY_HEIGHT
        }
    }

    fn window_size(&self) -> egui::Vec2 {
        egui::vec2(520.0, 380.0)
    }

    fn title(&self) -> &str {
        "生成二维码"
    }

    fn query_editor(&self) -> Option<QueryEditor> {
        Some(QueryEditor {
            label: "内容",
            hint: "输入文字或网址实时生成二维码…",
            dismiss_on_attachment: true,
        })
    }

    fn editor_text(&self) -> Option<&str> {
        Some(&self.input)
    }

    fn can_submit(&self) -> bool {
        self.preview.is_some()
    }
}

pub(crate) fn qr_image(input: &str) -> Result<RgbaImage, &'static str> {
    if input.trim().is_empty() {
        return Err("请输入文字或网址。");
    }
    const TOO_LONG: &str = "内容太长，请缩短后重试。";
    // A version 40 QR code cannot encode more than 7089 digits even at low ECC.
    if input.len() > 7089 {
        return Err(TOO_LONG);
    }
    let code = if input.is_ascii() {
        QrCode::encode_text(input, QrCodeEcc::Medium)
    } else {
        let segments = [
            QrSegment::make_eci(26),
            QrSegment::make_bytes(input.as_bytes()),
        ];
        QrCode::encode_segments(&segments, QrCodeEcc::Medium)
    }
    .map_err(|_| TOO_LONG)?;

    const BORDER: i32 = 4;
    const SCALE: u32 = 6;
    let side = (code.size() + 2 * BORDER) as u32 * SCALE;
    Ok(RgbaImage::from_fn(side, side, |x, y| {
        let dark = code.get_module((x / SCALE) as i32 - BORDER, (y / SCALE) as i32 - BORDER);
        let value = if dark { 0 } else { 255 };
        Rgba([value, value, value, 255])
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_ascii_and_utf8_with_a_four_module_quiet_zone() {
        for input in ["https://example.com", "你好，AURIX\n第二行"] {
            let image = qr_image(input).unwrap();
            assert_eq!(image.width(), image.height());
            assert!(image.width() >= 174);
            let is_border =
                |x, y| x < 24 || y < 24 || x >= image.width() - 24 || y >= image.height() - 24;
            for (x, y, pixel) in image.enumerate_pixels() {
                assert_eq!(pixel[3], 255);
                if is_border(x, y) {
                    assert_eq!(pixel.0, [255; 4]);
                }
            }
            assert_eq!(image.get_pixel(24, 24).0, [0, 0, 0, 255]);
        }
    }

    #[test]
    fn rejects_empty_and_oversized_content() {
        assert!(qr_image(" \n").is_err());
        assert!(qr_image(&"你".repeat(1000)).is_err());
        assert!(qr_image(&"1".repeat(7090)).is_err());
    }
}
