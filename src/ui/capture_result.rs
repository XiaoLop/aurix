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
    RIM_SOFT, TEXT, palette::translation::Translation,
};

const HEADER_HEIGHT: f32 = 46.0;
const FOOTER_HEIGHT: f32 = 52.0;
const INSET: f32 = 16.0;

pub struct CaptureResult {
    viewport: ViewportBuilder,
    content: Arc<Mutex<Option<Content>>>,
}

struct Content {
    preview: TextureHandle,
    dimensions: String,
    source: Source,
    showing_translation: bool,
    translation: Translation,
    copied_until: f64,
    themed: bool,
    placement: Option<(WorkArea, Vec<u16>, Pos2)>,
}

enum Source {
    Reading(Ocr),
    Recognized(String),
    Failed(String),
}

impl CaptureResult {
    pub fn new(ctx: &Context, image: RgbaImage, hotkey: &Hotkey, mode: CaptureMode) -> Self {
        let dimensions = format!("{} × {} px", image.width(), image.height());
        // Keep the original pixels for OCR, even when the preview must be downscaled.
        let thumbnail;
        let longest = image.width().max(image.height());
        let preview = if longest > 2048 {
            let factor = 2048.0 / longest as f32;
            let width = (image.width() as f32 * factor).round() as u32;
            let height = (image.height() as f32 * factor).round() as u32;
            thumbnail = image::imageops::thumbnail(&image, width.max(1), height.max(1));
            &thumbnail
        } else {
            &image
        };
        let preview = ctx.load_texture(
            "screenshot-preview",
            egui::ColorImage::from_rgba_unmultiplied(
                [preview.width() as usize, preview.height() as usize],
                preview.as_raw(),
            ),
            egui::TextureOptions::LINEAR,
        );
        let source = match hotkey.recognize_capture(ctx, image) {
            Ok(ocr) => Source::Reading(ocr),
            Err(error) => Source::Failed(format!("无法启动文字识别：{error}")),
        };
        let work_area = hotkey.work_area();
        let area = work_area.logical();
        let size = vec2(900.0, 500.0).min(area.size() * 0.9);
        let title = format!("AURIX {}", mode.title());
        let native_title = title.encode_utf16().chain([0]).collect();
        let viewport = ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(size)
            .with_min_inner_size(vec2(520.0, 290.0).min(size))
            .with_drag_and_drop(false);
        Self {
            viewport,
            content: Arc::new(Mutex::new(Some(Content {
                preview,
                dimensions,
                source,
                showing_translation: mode == CaptureMode::Translate,
                translation: Translation::default(),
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
            ViewportId::from_hash_of("aurix-capture-result"),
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
        if let Source::Reading(ocr) = &self.source
            && let Some(result) = ocr.result()
        {
            self.source = match result {
                Ok(text) => Source::Recognized(text),
                Err(error) => Source::Failed(error),
            };
        }
        if let Source::Recognized(text) = &self.source {
            if self.showing_translation && !self.translation.is_open() {
                self.translation.open(text.clone());
            }
            self.translation.update(Some(text), registry, ctx);
        }
        if matches!(self.source, Source::Reading(_)) || self.translation.is_pending() {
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
                let output = Rect::from_min_max(
                    pos2(split, header_bottom),
                    pos2(result.right(), footer_top),
                );
                let footer = Rect::from_min_max(pos2(split, footer_top), result.right_bottom());

                let painter = ui.painter();
                painter.rect_filled(result, 0, ISLAND_SURFACE);
                let border = Stroke::new(1.0_f32, RIM_SOFT);
                painter.vline(split, bounds.y_range(), border);
                painter.hline(bounds.x_range(), header_bottom, border);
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

                let mut output = output.shrink2(vec2(INSET, 14.0));
                if self.showing_translation && self.translation.is_open() {
                    let choices = ui.scope_builder(UiBuilder::new().max_rect(output), |ui| {
                        self.translation.draw_options(ui)
                    });
                    if choices.inner {
                        self.copied_until = 0.0;
                    }
                    output.min.y = (choices.response.rect.bottom() + 8.0).min(output.bottom());
                }
                let text = self.draw_output(ui, output);
                if self.draw_footer(ui, footer.shrink2(vec2(INSET, 0.0)), text.is_some())
                    && let Some(text) = text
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
        let available = area.shrink(10.0);
        let size = self.preview.size_vec2();
        let scale = (available.width() / size.x)
            .min(available.height() / size.y)
            .min(2.0);
        let rect = Rect::from_center_size(available.center(), size * scale.max(0.0));
        painter.image(
            self.preview.id(),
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

    fn draw_output(&self, ui: &mut Ui, area: Rect) -> Option<&str> {
        let (result, pending) = match &self.source {
            Source::Reading(_) => (None, "正在识别截图文字…"),
            Source::Failed(error) => (Some(Err(error.as_str())), ""),
            Source::Recognized(text) if self.showing_translation => {
                (self.translation.output(text), "正在翻译…")
            }
            Source::Recognized(text) => (Some(Ok(text.as_str())), ""),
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
        result.and_then(Result::ok)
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
