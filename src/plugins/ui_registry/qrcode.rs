use aurix_plugin_sdk::{
    HostContext, LaunchContext, PanelMode, PluginUi, UiDirective,
    egui::{self, ColorImage, TextureHandle, TextureOptions, Ui},
};
use image::{Rgba, RgbaImage};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment};

pub(super) fn create() -> Box<dyn PluginUi> {
    Box::<QrPanel>::default()
}

#[derive(Default)]
struct QrPanel {
    input: String,
    preview: Option<(RgbaImage, TextureHandle)>,
    status: Option<String>,
    focus_editor: bool,
}

impl QrPanel {
    fn generate(&mut self, ctx: &egui::Context) {
        self.status = None;
        self.preview = qr_image(&self.input)
            .map_err(|error| self.status = Some(error.into()))
            .ok()
            .map(|image| {
                let size = [image.width() as usize, image.height() as usize];
                let texture = ctx.load_texture(
                    "qrcode-preview",
                    ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
                    TextureOptions::NEAREST,
                );
                (image, texture)
            });
    }
}

impl PluginUi for QrPanel {
    fn on_open(&mut self, launch: LaunchContext, host: &mut HostContext<'_>) {
        self.focus_editor = true;
        if let Some((prefix, input)) = launch.query.trim_start().split_once(char::is_whitespace)
            && prefix.eq_ignore_ascii_case("/qr")
        {
            self.input = input.trim_start().into();
            self.generate(host.ctx);
        }
    }

    fn draw(&mut self, ui: &mut Ui, _mode: PanelMode, host: &mut HostContext<'_>) -> UiDirective {
        let close = ui
            .horizontal(|ui| {
                ui.label("文字或网址");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.small_button("关闭").clicked()
                })
                .inner
            })
            .inner;
        if close {
            return UiDirective::ClosePanel;
        }
        let editor = egui::TextEdit::multiline(&mut self.input).desired_rows(2);
        let editor = ui.add_sized([ui.available_width(), 48.0], editor);
        if host.enabled && std::mem::take(&mut self.focus_editor) {
            editor.request_focus();
        }
        if editor.changed() {
            self.preview = None;
            self.status = None;
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.input.trim().is_empty(), egui::Button::new("生成"))
                .clicked()
            {
                self.generate(ui.ctx());
            }
            if let Some((image, _)) = &self.preview {
                if ui.button("复制图片").clicked() {
                    self.status = Some(match crate::platform::copy_image(image) {
                        Ok(()) => "已复制二维码".into(),
                        Err(error) => format!("无法复制二维码：{error}"),
                    });
                }
                if ui.button("保存 PNG").clicked() {
                    self.status = match crate::platform::save_qr_image(image) {
                        Ok(Some(_)) => Some("已保存二维码".into()),
                        Ok(None) => None,
                        Err(error) => Some(format!("无法保存二维码：{error}")),
                    };
                }
            }
        });
        if let Some(status) = &self.status {
            ui.label(status);
        }
        if let Some((_, texture)) = &self.preview {
            let side = ui.available_width().min(224.0);
            ui.image((texture.id(), egui::Vec2::splat(side)));
        }
        UiDirective::None
    }

    fn desired_height(&self) -> f32 {
        365.0
    }

    fn title(&self) -> &str {
        "生成二维码"
    }
}

fn qr_image(input: &str) -> Result<RgbaImage, &'static str> {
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
