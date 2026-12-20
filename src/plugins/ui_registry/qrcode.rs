use aurix_plugin_sdk::{
    Attachment, HostContext, LaunchContext, PanelMode, PluginUi, QueryEditor, UiDirective,
    egui::{self, Align, Color32, ColorImage, Layout, RichText, TextureHandle, TextureOptions, Ui, vec2},
    theme::{CORAL, CYAN, MINT, MUTED, badge, card, field_box, ghost_button, primary_button},
};
use image::{Rgba, RgbaImage};
use qrcodegen::{QrCode, QrCodeEcc, QrSegment};

const EMBEDDED_EMPTY_HEIGHT: f32 = 112.0;
const EMBEDDED_READY_HEIGHT: f32 = 200.0;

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

    fn track_ime(&mut self, ui: &Ui) -> bool {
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
        ime
    }

    fn apply_action(&mut self, copy_clicked: bool, enter: bool, committed: bool) {
        let Some((image, _)) = &self.preview else {
            return;
        };
        if copy_clicked || (committed && enter) {
            self.status = Some(match crate::platform::copy_image(image) {
                Ok(()) => (false, "已复制".into()),
                Err(error) => (true, format!("无法复制二维码：{error}")),
            });
        }
    }

    fn draw_detached(&mut self, ui: &mut Ui) -> UiDirective {
        let editor = ui.id().with("qrcode-source");
        if !self.editor_focused {
            ui.memory_mut(|memory| memory.request_focus(editor));
            self.editor_focused = true;
        }
        let ime = self.track_ime(ui);
        let enter = !ime
            && self.can_submit()
            && ui.memory(|memory| memory.has_focus(editor))
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));

        let gap = 12.0;
        let total_w = ui.available_width();
        let left_w = ((total_w - gap) * 0.48).floor().max(170.0);
        let right_w = (total_w - gap - left_w).max(170.0);
        let panel_h = ui.available_height().max(120.0);
        let footer_h = aurix_plugin_sdk::theme::CONTROL_HEIGHT;
        let footer_gap = 10.0;
        let box_margin_y = field_box().total_margin().sum().y;

        let mut draft = self.input.clone();
        let mut clear_clicked = false;
        let mut copy_clicked = false;

        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;

            ui.allocate_ui_with_layout(
                vec2(left_w, panel_h),
                Layout::top_down(Align::Min),
                |ui| {
                    card().show(ui, |ui| {
                        let inner_w = ui.available_width().max(120.0);
                        let inner_h = ui.available_height().max(90.0);
                        let field_inner_h =
                            (inner_h - footer_h - footer_gap - box_margin_y).max(34.0);
                        ui.set_min_size(vec2(inner_w, inner_h));
                        field_box().show(ui, |ui| {
                            let box_w = ui.available_width();
                            ui.set_min_size(vec2(box_w, field_inner_h));
                            ui.set_max_size(vec2(box_w, field_inner_h));
                            egui::ScrollArea::vertical()
                                .id_salt("qrcode-source-scroll")
                                .max_height(field_inner_h)
                                .min_scrolled_height(field_inner_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::multiline(&mut draft)
                                            .id(editor)
                                            .frame(false)
                                            .desired_rows(5)
                                            .desired_width(f32::INFINITY),
                                    );
                                });
                        });

                        ui.add_space(2.0);
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), footer_h),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                let trimmed = self.input.trim();
                                if !trimmed.is_empty() {
                                    badge(ui, &format!("{} 字符", trimmed.chars().count()), CYAN);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if !self.input.is_empty() && ghost_button(ui, "清空").clicked()
                                    {
                                        clear_clicked = true;
                                    }
                                });
                            },
                        );
                    });
                },
            );

            ui.allocate_ui_with_layout(
                vec2(right_w, panel_h),
                Layout::top_down(Align::Min),
                |ui| {
                    card().show(ui, |ui| {
                        let inner_w = ui.available_width().max(120.0);
                        let inner_h = ui.available_height().max(90.0);
                        let field_inner_h =
                            (inner_h - footer_h - footer_gap - box_margin_y).max(34.0);
                        ui.set_min_size(vec2(inner_w, inner_h));
                        field_box().show(ui, |ui| {
                            let box_w = ui.available_width();
                            ui.set_min_size(vec2(box_w, field_inner_h));
                            ui.set_max_size(vec2(box_w, field_inner_h));
                            ui.centered_and_justified(|ui| {
                                if let Some((_, texture)) = &self.preview {
                                    let max_side = (box_w - 22.0)
                                        .min(field_inner_h - 22.0)
                                        .max(48.0);
                                    let side = max_side.min(240.0);
                                    egui::Frame::NONE
                                        .fill(Color32::WHITE)
                                        .corner_radius(12)
                                        .inner_margin(10)
                                        .show(ui, |ui| {
                                            ui.image((texture.id(), egui::Vec2::splat(side)));
                                        });
                                } else if let Some((true, error)) = &self.status {
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(error).size(13.0).color(CORAL),
                                        )
                                        .wrap(),
                                    );
                                }
                            });
                        });

                        ui.add_space(2.0);
                        let committed = !ime;
                        let ready = self.can_submit() && committed;
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), footer_h),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                if let Some((is_error, status)) = &self.status {
                                    badge(ui, status, if *is_error { CORAL } else { MINT });
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    copy_clicked = primary_button(ui, "复制图片", ready)
                                        .on_hover_text("复制二维码图片 (Enter)")
                                        .clicked();
                                });
                            },
                        );
                    });
                },
            );
        });

        let changed = if clear_clicked {
            self.set_input("", ui.ctx());
            ui.memory_mut(|memory| memory.request_focus(editor));
            true
        } else if !self.composing && draft != self.input {
            self.set_input(&draft, ui.ctx());
            true
        } else {
            false
        };
        if ime && !self.composing {
            ui.ctx().request_repaint();
        }
        let committed = !ime;
        self.apply_action(copy_clicked, enter && !changed, committed);
        UiDirective::None
    }
}

impl PluginUi for QrPanel {
    fn on_open(&mut self, launch: LaunchContext, host: &mut HostContext<'_>) {
        let attached = launch
            .attachments
            .into_iter()
            .find_map(|attachment| match attachment {
                Attachment::Text(text) => Some(text),
                _ => None,
            });
        if let Some(text) = attached {
            self.set_input(&text, host.ctx);
            return;
        }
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
        if mode == PanelMode::Detached {
            return self.draw_detached(ui);
        }
        let (committed, enter) = (host.committed_input, host.submit_pressed);
        if committed && self.close_on_empty && self.input.trim().is_empty() {
            return UiDirective::ClosePanel;
        }

        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(self.desired_height() - 32.0);

            if let Some((_, texture)) = &self.preview {
                let side = 148.0;
                let mut copy_clicked = false;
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
                            ui.set_min_height(64.0);
                            ui.set_max_height(64.0);
                            egui::ScrollArea::vertical()
                                .id_salt("qrcode-content-preview")
                                .max_height(64.0)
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
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            copy_clicked =
                                primary_button(ui, "复制图片", committed).clicked();
                            let chars = self.input.trim().chars().count();
                            if chars > 0 {
                                badge(ui, &format!("{chars} 字符"), CYAN);
                            }
                            if let Some((is_error, status)) = &self.status {
                                badge(ui, status, if *is_error { CORAL } else { MINT });
                            }
                        });
                    });
                });

                self.apply_action(copy_clicked, enter, committed);
            } else {
                field_box().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.set_min_height(58.0);
                    if let Some((true, error)) = &self.status {
                        ui.add(
                            egui::Label::new(RichText::new(error).size(13.0).color(CORAL)).wrap(),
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

    #[test]
    fn detached_qr_panel_renders_empty_and_attached_states() {
        let ctx = egui::Context::default();
        let mut panel = QrPanel::default();
        let call = |_: &str, _: aurix_plugin_sdk::serde_json::Value, _: egui::Context| {
            Err("unused".to_owned())
        };
        let act = |_: aurix_plugin_sdk::panel::PanelAction, _: egui::Context| {
            Err("unused".to_owned())
        };
        let backend = aurix_plugin_sdk::PluginBackend::new(&call);
        let mut host = HostContext {
            backend,
            panel_action: &act,
            ctx: &ctx,
            panel_id: "qr-detached-test",
            window: None,
            worker_revision: 0,
            enabled: true,
            committed_input: true,
            submit_pressed: false,
            can_detach: false,
            can_reattach: false,
            read_clipboard: || Err("unused".into()),
        };
        let empty = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(580.0, 340.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    aurix_plugin_sdk::theme::apply_panel_style(ui);
                    assert!(
                        panel.draw(ui, PanelMode::Detached, &mut host) == UiDirective::None
                    );
                });
            },
        );
        assert!(!empty.shapes.is_empty());

        panel.on_open(
            LaunchContext {
                query: String::new(),
                attachments: vec![Attachment::Text("https://example.com".into())],
                window: None,
            },
            &mut host,
        );
        assert!(panel.can_submit());
        let ready = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(688.0, 380.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        aurix_plugin_sdk::theme::apply_panel_style(ui);
                        assert!(
                            panel.draw(ui, PanelMode::Detached, &mut host) == UiDirective::None
                        );
                    });
            },
        );
        fn collect_rects(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Rect(rect) => out.push(rect.rect),
                egui::Shape::Vec(shapes) => {
                    for child in shapes {
                        collect_rects(child, out);
                    }
                }
                _ => {}
            }
        }
        let mut rects = Vec::new();
        for clipped in &ready.shapes {
            collect_rects(&clipped.shape, &mut rects);
        }
        let cards: Vec<egui::Rect> = rects
            .into_iter()
            .filter(|rect| (280.0..400.0).contains(&rect.width()) && rect.height() > 350.0)
            .collect();
        assert_eq!(cards.len(), 2, "expected two cards: {cards:?}");
        assert!((cards[0].top() - cards[1].top()).abs() < 0.5);
        assert!((cards[0].bottom() - cards[1].bottom()).abs() < 0.5);
        assert!(cards[1].right() <= 688.5, "right overflow: {:?}", cards[1]);
        for rect in &cards {
            assert!(
                rect.bottom() <= 380.5,
                "detached QR card overflowed vertically: {rect:?}"
            );
        }
        assert_eq!(panel.window_size(), aurix_plugin_sdk::DEFAULT_WINDOW_SIZE);
    }
}
