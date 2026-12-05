use aurix_plugin_sdk::PluginBackend;
use aurix_plugin_translation::TranslationUi;
use std::{
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use eframe::egui::{
    self, Align, Color32, Context, Layout, Pos2, Rect, RichText, Stroke, StrokeKind, TextureHandle,
    Ui, UiBuilder, ViewportBuilder, ViewportId, pos2, vec2,
};
use image::RgbaImage;

use crate::{
    platform::{Hotkey, Ocr, WorkArea},
    plugins::Registry,
};

use super::{
    CORAL, CaptureMode, ISLAND_ACTIVE, ISLAND_BG, ISLAND_FIELD, ISLAND_SURFACE, MINT, MUTED,
    RIM_SOFT, TEXT, preview::Preview,
};

const HEADER_HEIGHT: f32 = 46.0;
const OPTIONS_HEIGHT: f32 = 36.0;
const FOOTER_HEIGHT: f32 = 52.0;
const INSET: f32 = 16.0;
const EDITOR_ID: &str = "capture-ocr-text";

fn result_viewport() -> ViewportId {
    ViewportId::from_hash_of("aurix-capture-result")
}

pub struct CaptureResult {
    viewport: ViewportBuilder,
    content: Arc<Mutex<Option<Content>>>,
}

struct Content {
    pending_preview: Option<Preview>,
    preview: Option<TextureHandle>,
    dimensions: String,
    image: Arc<RgbaImage>,
    languages: Vec<String>,
    language: String,
    cleanup: bool,
    source: Source,
    showing_translation: bool,
    translation: TranslationUi,
    copied_until: f64,
    themed: bool,
    placement: Option<(WorkArea, Vec<u16>, Pos2)>,
}

enum Source {
    Reading(Ocr),
    Recognized(RecognizedText),
    Failed(String),
}

struct RecognizedText {
    base: String,
    current: String,
}

impl RecognizedText {
    fn new(text: String, cleanup: bool) -> Self {
        let mut recognized = Self {
            base: text,
            current: String::new(),
        };
        recognized.apply_cleanup(cleanup);
        recognized
    }

    fn apply_cleanup(&mut self, enabled: bool) {
        if enabled {
            self.current = self.base.split_whitespace().collect::<Vec<_>>().join(" ");
        } else {
            self.current.clone_from(&self.base);
        }
    }

    fn keep_edit(&mut self) {
        self.base.clone_from(&self.current);
    }
}

fn recognize(ctx: &Context, image: Arc<RgbaImage>, language: Option<String>) -> Source {
    match Ocr::start(ctx, result_viewport(), image, language) {
        Ok(ocr) => Source::Reading(ocr),
        Err(error) => Source::Failed(format!("无法启动文字识别：{error}")),
    }
}

impl CaptureResult {
    pub fn new(ctx: &Context, image: Arc<RgbaImage>, mode: CaptureMode, work_area: WorkArea) -> Self {
        let dimensions = format!("{} × {} px", image.width(), image.height());
        let pending_preview = Preview::start(ctx, result_viewport(), image.clone(), [2048, 2048]);
        let source = recognize(ctx, image.clone(), None);
        let area = work_area.logical();
        let size = vec2(900.0, 500.0).min(area.size() * 0.9);
        let title = format!("AURIX {}", mode.title());
        let native_title = title.encode_utf16().chain([0]).collect();
        let viewport = ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(size)
            .with_min_inner_size(vec2(520.0, 290.0).min(size))
            .with_always_on_top()
            .with_drag_and_drop(false);
        Self {
            viewport,
            content: Arc::new(Mutex::new(Some(Content {
                pending_preview,
                preview: None,
                dimensions,
                image,
                languages: Vec::new(),
                language: String::new(),
                cleanup: false,
                source,
                showing_translation: mode == CaptureMode::Translate,
                translation: TranslationUi::default(),
                copied_until: 0.0,
                themed: false,
                placement: Some((work_area, native_title, area.center() - size / 2.0)),
            }))),
        }
    }

    pub fn show(&self, ctx: &Context, registry: &Arc<RwLock<Registry>>, hotkey: &Hotkey) -> bool {
        if self.content.lock().unwrap().is_none() {
            return false;
        }
        let content = Arc::clone(&self.content);
        let registry = Arc::clone(registry);
        let wake_launcher = hotkey.repaint_callback(ctx);
        // The command palette is hidden while the result window processes its own events.
        ctx.show_viewport_deferred(
            result_viewport(),
            self.viewport.clone(),
            move |ctx, _| {
                let mut content = content.lock().unwrap();
                if ctx.input_mut(|input| {
                    input.viewport().close_requested()
                        || input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                }) {
                    *content = None;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    wake_launcher();
                }
                if let Some(content) = content.as_mut() {
                    content.update(ctx, &registry.read().unwrap());
                    content.draw(ctx);
                }
            },
        );
        true
    }
}

impl Content {
    fn update(&mut self, ctx: &Context, registry: &Registry) {
        if let Some(color) = self.pending_preview.as_mut().and_then(Preview::take_ready) {
            self.preview =
                Some(ctx.load_texture("screenshot-preview", color, egui::TextureOptions::LINEAR));
            self.pending_preview = None;
        }
        if let Source::Reading(ocr) = &self.source
            && let Some(result) = ocr.result()
        {
            self.source = match result {
                Ok(report) => {
                    self.languages = report.languages;
                    self.language = report.selected;
                    match report.text {
                        Ok(text) => Source::Recognized(RecognizedText::new(text, self.cleanup)),
                        Err(error) => Source::Failed(error),
                    }
                }
                Err(error) => Source::Failed(error),
            };
        }
        if self.showing_translation
            && let Source::Recognized(text) = &self.source
        {
            let id = registry.command_id("translation", "translate");
            let call = |method: &str, params, ctx| registry.call(&id, method, params, ctx);
            self.translation.update(&text.current, &PluginBackend::new(&call), registry.worker_revision(&id), ctx);
        }
        if matches!(self.source, Source::Reading(_))
            || self.showing_translation && self.translation.is_pending()
        {
            ctx.request_repaint_after(Duration::from_millis(75));
        }
    }

    fn draw(&mut self, ctx: &Context) {
        if let Some((area, ref title, position)) = self.placement
            && area.place_named(title, position)
        {
            self.placement = None;
        }
        if !self.themed {
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.themed = true;
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(ISLAND_BG))
            .show(ctx, |ui| {
                let bounds = ui.max_rect();
                let split = (bounds.left() + bounds.width() * 0.47).round();
                let header_bottom = bounds.top() + HEADER_HEIGHT;
                let footer_top = bounds.bottom() - FOOTER_HEIGHT;

                let preview = Rect::from_min_max(
                    pos2(bounds.left(), header_bottom),
                    pos2(split, bounds.bottom()),
                );
                let result = Rect::from_min_max(pos2(split, bounds.top()), bounds.right_bottom());
                let tabs = Rect::from_min_max(result.min, pos2(result.right(), header_bottom));
                let options_bottom = header_bottom + OPTIONS_HEIGHT;
                let options = Rect::from_min_max(
                    pos2(split, header_bottom),
                    pos2(result.right(), options_bottom),
                );
                let output = Rect::from_min_max(
                    pos2(split, options_bottom),
                    pos2(result.right(), footer_top),
                );
                let footer = Rect::from_min_max(pos2(split, footer_top), result.right_bottom());

                let painter = ui.painter();
                painter.rect_filled(result, 0, ISLAND_SURFACE);
                let border = Stroke::new(1.0_f32, RIM_SOFT);
                painter.vline(split, bounds.y_range(), border);
                painter.hline(bounds.x_range(), header_bottom, border);
                painter.hline(options.x_range(), options_bottom, border);
                painter.hline(footer.x_range(), footer_top, border);

                let preview_header = Rect::from_min_max(bounds.min, preview.right_top());
                ui.scope_builder(
                    UiBuilder::new()
                        .max_rect(preview_header.shrink2(vec2(INSET, 0.0)))
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        ui.label(RichText::new("截图").size(14.0).strong().color(TEXT));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(&self.dimensions).size(12.0).color(MUTED));
                        });
                    },
                );
                self.draw_preview(ui, preview.shrink(INSET));
                self.draw_tabs(ui, tabs.shrink2(vec2(INSET, 0.0)));
                let options = options.shrink2(vec2(INSET, 0.0));
                if self.showing_translation {
                    if matches!(self.source, Source::Recognized(_)) {
                        let changed = ui.scope_builder(
                            UiBuilder::new().max_rect(options).layout(Layout::left_to_right(Align::Center)),
                            |ui| self.translation.draw_options(ui),
                        ).inner;
                        if changed {
                            self.copied_until = 0.0;
                        }
                    }
                } else {
                    self.draw_options(ui, options);
                }
                self.draw_output(ui, output.shrink2(vec2(INSET, 12.0)));
                if self.draw_footer(
                    ui,
                    footer.shrink2(vec2(INSET, 0.0)),
                    self.copy_text().is_some(),
                ) && let Some(text) = self.copy_text()
                {
                    ui.ctx().copy_text(text.to_owned());
                    self.copied_until = ui.input(|input| input.time) + 1.6;
                    ui.ctx().request_repaint();
                }
            });
    }

    fn draw_preview(&self, ui: &Ui, area: Rect) {
        let painter = ui.painter().with_clip_rect(area);
        painter.rect(
            area,
            8,
            ISLAND_FIELD,
            Stroke::new(1.0_f32, RIM_SOFT),
            StrokeKind::Inside,
        );
        let Some(preview) = &self.preview else {
            painter.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                if self.pending_preview.is_some() {
                    "正在生成预览…"
                } else {
                    "预览不可用"
                },
                egui::FontId::proportional(14.0),
                MUTED,
            );
            return;
        };
        let available = area.shrink(10.0);
        let size = preview.size_vec2();
        let scale = (available.width() / size.x)
            .min(available.height() / size.y)
            .min(2.0);
        let rect = Rect::from_center_size(available.center(), size * scale.max(0.0));
        painter.image(
            preview.id(),
            rect,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    fn draw_tabs(&mut self, ui: &mut Ui, area: Rect) {
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(area)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (translation, title) in [(false, "识别文字"), (true, "译文")] {
                    let selected = self.showing_translation == translation;
                    let enabled =
                        selected || !translation || matches!(self.source, Source::Recognized(_));
                    let title =
                        RichText::new(title)
                            .size(14.0)
                            .color(if selected { TEXT } else { MUTED });
                    let response = ui.add_enabled(
                        enabled,
                        egui::Button::selectable(selected, title)
                            .frame_when_inactive(false)
                            .min_size(vec2(66.0, 32.0)),
                    );
                    if selected {
                        let x = response.rect.center().x;
                        let y = area.bottom() - 1.0;
                        ui.painter().line_segment(
                            [pos2(x - 19.0, y), pos2(x + 19.0, y)],
                            Stroke::new(2.0_f32, MINT),
                        );
                    }
                    if response.has_focus() {
                        ui.painter().rect_stroke(
                            response.rect,
                            5,
                            Stroke::new(1.0_f32, MINT),
                            StrokeKind::Inside,
                        );
                    }
                    if response.clicked() && !selected {
                        self.showing_translation = translation;
                        self.copied_until = 0.0;
                        ui.ctx().request_repaint();
                    }
                }
            },
        );
    }

    fn draw_options(&mut self, ui: &mut Ui, area: Rect) {
        let mut changed_language = false;
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(area)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                ui.label(RichText::new("语言").color(MUTED));
                ui.add_enabled_ui(
                    !self.languages.is_empty() && !matches!(self.source, Source::Reading(_)),
                    |ui| {
                        egui::ComboBox::from_id_salt("screenshot-ocr-language")
                            .width(88.0)
                            .truncate()
                            .selected_text(if self.language.is_empty() {
                                "—"
                            } else {
                                &self.language
                            })
                            .show_ui(ui, |ui| {
                                for language in &self.languages {
                                    let title = match language.as_str() {
                                        "chi_sim+eng" => "简体中文 + 英文 (chi_sim+eng)",
                                        "chi_sim" => "简体中文 (chi_sim)",
                                        "eng" => "英文 (eng)",
                                        _ => language,
                                    };
                                    if ui
                                        .selectable_label(self.language == *language, title)
                                        .clicked()
                                        && self.language != *language
                                    {
                                        self.language.clone_from(language);
                                        changed_language = true;
                                    }
                                }
                            })
                            .response
                            .on_hover_text("切换语言会重新识别当前截图");
                    },
                );
                if ui
                    .checkbox(&mut self.cleanup, "整理空白")
                    .on_hover_text("合并多余空格和换行")
                    .changed()
                {
                    if let Source::Recognized(text) = &mut self.source {
                        text.apply_cleanup(self.cleanup);
                    }
                    self.copied_until = 0.0;
                    ui.ctx().request_repaint();
                }
            },
        );
        if changed_language {
            self.translation.reset();
            self.source = recognize(ui.ctx(), self.image.clone(), Some(self.language.clone()));
            self.copied_until = 0.0;
            ui.ctx().request_repaint();
        }
    }

    fn copy_text(&self) -> Option<&str> {
        let Source::Recognized(text) = &self.source else {
            return None;
        };
        let text = if self.showing_translation {
            self.translation.output(&text.current)?.ok()?
        } else {
            &text.current
        };
        (!text.trim().is_empty()).then_some(text)
    }

    fn draw_output(&mut self, ui: &mut Ui, area: Rect) {
        if !self.showing_translation
            && let Source::Recognized(text) = &mut self.source
        {
            ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(area));
                egui::ScrollArea::vertical()
                    .id_salt("ocr-editor")
                    .auto_shrink([false, false])
                    .max_height(area.height())
                    .show(ui, |ui| {
                        if ui
                            .add(
                                egui::TextEdit::multiline(&mut text.current)
                                    .id(egui::Id::new(EDITOR_ID))
                                    .font(egui::FontId::proportional(16.0))
                                    .text_color(TEXT)
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(1)
                                    .frame(false),
                            )
                            .changed()
                        {
                            text.keep_edit();
                            self.copied_until = 0.0;
                            ui.ctx().request_repaint();
                        }
                    });
            });
            return;
        }
        let (result, pending) = match &self.source {
            Source::Reading(_) => (None, "正在识别截图文字…"),
            Source::Failed(error) => (Some(Err(error.as_str())), ""),
            Source::Recognized(text) => (self.translation.output(&text.current), "正在翻译…"),
        };
        ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(area));
            match result {
                Some(result) => {
                    let (message, color) = match result {
                        Ok(text) => (text, TEXT),
                        Err(error) => (error, CORAL),
                    };
                    egui::ScrollArea::vertical()
                        .id_salt(self.showing_translation)
                        .auto_shrink([false, false])
                        .max_height(area.height())
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(RichText::new(message).size(16.0).color(color))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(RichText::new(pending).color(MUTED));
                    });
                }
            }
        });
    }

    fn draw_footer(&self, ui: &mut Ui, area: Rect, can_copy: bool) -> bool {
        let remaining = self.copied_until - ui.input(|input| input.time);
        let copied = remaining > 0.0;
        if copied {
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(remaining));
        }
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(area)
                .layout(Layout::right_to_left(Align::Center)),
            |ui| {
                let title = if copied {
                    "已复制"
                } else if self.showing_translation {
                    "复制译文"
                } else {
                    "复制文字"
                };
                ui.add_enabled(
                    can_copy,
                    egui::Button::new(RichText::new(title).size(14.0).color(if can_copy {
                        MINT
                    } else {
                        MUTED
                    }))
                    .min_size(vec2(96.0, 32.0))
                    .corner_radius(6)
                    .fill(if can_copy {
                        ISLAND_ACTIVE
                    } else {
                        ISLAND_FIELD
                    }),
                )
                .clicked()
            },
        )
        .inner
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_cleanup_switches_layout_and_keeps_manual_changes() {
        let raw = "  第一行\n\n第  二行\t\tOCR\r\n".to_owned();
        let mut text = RecognizedText::new(raw.clone(), false);
        assert_eq!(text.current, raw);
        text.apply_cleanup(true);
        assert_eq!(text.current, "第一行 第 二行 OCR");
        text.apply_cleanup(false);
        assert_eq!(text.current, raw);
        text.current = "修正后的文本\n第二行".into();
        text.keep_edit();
        text.apply_cleanup(true);
        assert_eq!(text.current, "修正后的文本 第二行");
        text.apply_cleanup(false);
        assert_eq!(text.current, "修正后的文本\n第二行");
    }

    #[test]
    #[ignore = "requires an OCR fixture, Tesseract and Python"]
    fn screenshot_translation_sends_the_current_edited_text_to_the_plugin() {
        use crate::plugins::python::TaskFiles;
        use std::{env, path::PathBuf, thread, time::Instant};

        let images = PathBuf::from(env::var_os("AURIX_OCR_TEST_IMAGES").unwrap());
        let fixture = TaskFiles::with_translation_echo();
        let (registry, errors) = Registry::load(fixture.path());
        assert!(errors.is_empty(), "{errors:?}");
        let image = image::open(images.join("eng.png")).unwrap().into_rgba8();
        let ctx = Context::default();
        let panel = CaptureResult::new(&ctx, Arc::new(image), CaptureMode::Ocr, WorkArea::for_cursor(std::ptr::null_mut()));
        let mut guard = panel.content.lock().unwrap();
        let content = guard.as_mut().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            content.update(&ctx, &registry);
            match &content.source {
                Source::Recognized(_) => break,
                Source::Failed(error) => panic!("{error}"),
                Source::Reading(_) => {}
            }
            assert!(Instant::now() < deadline, "OCR did not complete");
            thread::sleep(Duration::from_millis(10));
        }
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(900.0, 500.0));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ctx| {
                ctx.memory_mut(|memory| memory.request_focus(egui::Id::new(EDITOR_ID)));
                content.draw(ctx);
            },
        );
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events: vec![
                    egui::Event::Key {
                        key: egui::Key::A,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: ctrl,
                    },
                    egui::Event::Paste("Revised capture\nSecond line".into()),
                ],
                ..Default::default()
            },
            |ctx| content.draw(ctx),
        );
        assert_eq!(content.copy_text(), Some("Revised capture\nSecond line"));
        content.showing_translation = true;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            content.update(&ctx, &registry);
            if let Some(output) = content.copy_text() {
                assert_eq!(output, "echo:Revised capture\nSecond line");
                break;
            }
            if let Some(Err(error)) = content.translation.output("Revised capture\nSecond line") {
                panic!("{error}");
            }
            assert!(Instant::now() < deadline, "translation did not complete");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
