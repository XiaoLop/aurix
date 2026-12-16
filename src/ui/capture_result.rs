use aurix_plugin_sdk::PluginBackend;
use aurix_plugin_translation::TranslationUi;
use std::{
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use eframe::egui::{
    self, Align, Color32, Context, CornerRadius, CursorIcon, Layout, PointerButton, Pos2, Rect,
    RichText, Sense, Stroke, StrokeKind, TextureHandle, Ui, UiBuilder, ViewportBuilder,
    ViewportCommand, ViewportId, pos2, vec2,
};
use eframe::egui::viewport::ResizeDirection;
use image::RgbaImage;

use crate::{
    platform::{Hotkey, Ocr, WorkArea},
    plugins::Registry,
};

use super::{
    CORAL, CaptureMode, ISLAND_ACTIVE, ISLAND_BG, ISLAND_FIELD, ISLAND_HOVER, ISLAND_SURFACE, MINT,
    MUTED, RIM, RIM_SOFT, TEXT, preview::Preview,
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
    translation_error: Option<&'static str>,
    provider: Option<crate::plugins::CommandId>,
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
            .with_decorations(false)
            .with_transparent(true)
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
                translation_error: None,
                provider: None,
                showing_translation: mode == CaptureMode::Translate,
                translation: TranslationUi::default(),
                copied_until: 0.0,
                themed: false,
                placement: Some((work_area, native_title, area.center() - size / 2.0)),
            }))),
        }
    }

    pub fn refresh_plugins(&self, ctx: &Context) {
        ctx.request_repaint_of(result_viewport());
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
                let mut close = ctx.input_mut(|input| {
                    input.viewport().close_requested()
                        || input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                });
                if !close && let Some(content) = content.as_mut() {
                    content.update(ctx, &registry.read().unwrap());
                    close = content.draw(ctx);
                }
                if close {
                    *content = None;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                    wake_launcher();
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
        let route = registry.translation_route();
        self.translation_error = route.as_ref().err().copied();
        let provider = route.ok();
        if self.provider != provider {
            self.translation = TranslationUi::default();
            self.provider = provider;
        }
        if self.showing_translation
            && let Some(id) = &self.provider
            && let Source::Recognized(text) = &self.source
        {
            let call = |method: &str, params, ctx| registry.translation_call(id, method, params, ctx);
            self.translation.update(
                &text.current,
                &PluginBackend::new(&call),
                registry.worker_revision(id),
                ctx,
            );
        }
        if matches!(self.source, Source::Reading(_))
            || self.showing_translation && self.translation.is_pending()
        {
            ctx.request_repaint_after(Duration::from_millis(75));
        }
    }

    fn draw(&mut self, ctx: &Context) -> bool {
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
        let mut close_requested = false;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let bounds = ui.max_rect().shrink(1.5);
                let resizing = handle_window_resize(ctx, bounds);
                let split = (bounds.left() + bounds.width() * 0.47).round();
                let header_bottom = bounds.top() + HEADER_HEIGHT;
                let footer_top = bounds.bottom() - FOOTER_HEIGHT;

                let preview = Rect::from_min_max(
                    pos2(bounds.left(), header_bottom),
                    pos2(split, bounds.bottom()),
                );
                let result = Rect::from_min_max(pos2(split, bounds.top()), bounds.right_bottom());
                let tabs = Rect::from_min_max(result.min, pos2(result.right() - 44.0, header_bottom));
                let close_rect = Rect::from_center_size(
                    pos2(result.right() - 23.0, bounds.top() + HEADER_HEIGHT * 0.5),
                    vec2(26.0, 26.0),
                );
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
                painter.rect_filled(bounds, CornerRadius::same(16), ISLAND_BG);
                painter.rect_filled(
                    result,
                    CornerRadius {
                        nw: 0,
                        sw: 0,
                        ne: 16,
                        se: 16,
                    },
                    ISLAND_SURFACE,
                );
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
                if !resizing && ui
                    .interact(
                        preview_header,
                        egui::Id::new("capture-result-drag-left"),
                        Sense::drag(),
                    )
                    .drag_started_by(PointerButton::Primary)
                {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }

                self.draw_preview(ui, preview.shrink(INSET));
                self.draw_tabs(ui, tabs.shrink2(vec2(INSET, 0.0)));
                let tabs_drag = Rect::from_min_max(
                    pos2((tabs.left() + 150.0).min(tabs.right()), tabs.top()),
                    tabs.right_bottom(),
                );
                if !resizing
                    && tabs_drag.is_positive()
                    && ui
                        .interact(
                            tabs_drag,
                            egui::Id::new("capture-result-drag-right"),
                            Sense::drag(),
                        )
                        .drag_started_by(PointerButton::Primary)
                {
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                close_requested = draw_close_button(ui, close_rect);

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

                ui.painter().rect_stroke(
                    bounds,
                    CornerRadius::same(16),
                    Stroke::new(1.1_f32, ISLAND_BG.blend(RIM)),
                    StrokeKind::Inside,
                );
                if bounds.width() > 32.0 {
                    ui.painter().line_segment(
                        [
                            pos2(bounds.left() + 16.0, bounds.top() + 0.5),
                            pos2(bounds.right() - 16.0, bounds.top() + 0.5),
                        ],
                        Stroke::new(
                            1.0_f32,
                            Color32::from_rgba_unmultiplied(255, 255, 255, 30),
                        ),
                    );
                }
            });
        close_requested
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
            Source::Recognized(_) if self.translation_error.is_some() => {
                (self.translation_error.map(Err), "")
            }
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

fn draw_close_button(ui: &mut Ui, rect: Rect) -> bool {
    let id = ui.id().with("capture-result-close");
    let response = ui.interact(rect, id, Sense::click());
    let hover_t = ui
        .ctx()
        .animate_bool_responsive(id.with("hover"), response.hovered());
    if hover_t > 0.01 {
        ui.painter().rect_filled(
            rect,
            8,
            CORAL.gamma_multiply(0.20 * hover_t).blend(ISLAND_HOVER.gamma_multiply(0.4)),
        );
        ui.painter().rect_stroke(
            rect,
            8,
            Stroke::new(1.0_f32, CORAL.gamma_multiply(0.65 * hover_t)),
            StrokeKind::Inside,
        );
    }
    let color = MUTED.lerp_to_gamma(CORAL, hover_t);
    let center = rect.center();
    let stroke = Stroke::new(1.4_f32, color);
    ui.painter()
        .line_segment([center - vec2(4.0, 4.0), center + vec2(4.0, 4.0)], stroke);
    ui.painter()
        .line_segment([center + vec2(4.0, -4.0), center + vec2(-4.0, 4.0)], stroke);
    response.on_hover_text("关闭 (Esc)").clicked()
}

fn handle_window_resize(ctx: &Context, shell: Rect) -> bool {
    let (hover_pos, primary_pressed) =
        ctx.input(|input| (input.pointer.hover_pos(), input.pointer.primary_pressed()));
    let Some(pos) = hover_pos else {
        return false;
    };
    let edge = 5.0;
    let left = pos.x <= shell.left() + edge;
    let right = pos.x >= shell.right() - edge;
    let top = pos.y <= shell.top() + edge;
    let bottom = pos.y >= shell.bottom() - edge;
    let resize = match (left, right, top, bottom) {
        (true, _, true, _) => Some((ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)),
        (_, true, true, _) => Some((ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)),
        (true, _, _, true) => Some((ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)),
        (_, true, _, true) => Some((ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)),
        (true, _, _, _) => Some((ResizeDirection::West, CursorIcon::ResizeWest)),
        (_, true, _, _) => Some((ResizeDirection::East, CursorIcon::ResizeEast)),
        (_, _, true, _) => Some((ResizeDirection::North, CursorIcon::ResizeNorth)),
        (_, _, _, true) => Some((ResizeDirection::South, CursorIcon::ResizeSouth)),
        _ => None,
    };
    if let Some((direction, cursor)) = resize {
        ctx.set_cursor_icon(cursor);
        if primary_pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recognized_content() -> Content {
        Content {
            pending_preview: None, preview: None, dimensions: String::new(),
            image: Arc::new(RgbaImage::new(1, 1)), languages: vec![], language: String::new(),
            cleanup: false, source: Source::Recognized(RecognizedText::new("text".into(), false)),
            translation_error: None, provider: None, showing_translation: true, translation: TranslationUi::default(),
            copied_until: 0.0, themed: false, placement: None,
        }
    }

    #[test]
    #[ignore = "requires Python"]
    fn a4_capture_follows_provider_and_stops_on_disable() {
        use crate::plugins::python::TaskFiles;
        use std::time::Instant;
        let root = TaskFiles::with_translation_echo();
        let example = crate::plugins::resource_root().unwrap().join("examples/local-translate");
        let local = root.path().join("local-translate");
        std::fs::create_dir(&local).unwrap();
        for name in ["main.py", "plugin.json"] {
            std::fs::copy(example.join(name), local.join(name)).unwrap();
        }
        let (mut registry, errors) = Registry::load(root.path());
        assert!(errors.is_empty(), "{errors:?}");
        let mut db = crate::storage::Settings::open(":memory:".into()).unwrap();
        let ctx = Context::default();
        let mut content = recognized_content();
        content.update(&ctx, &registry);
        assert!(content.translation_error.is_some());
        assert!(!content.translation.is_pending());
        for (id, expected) in [("translation", "echo:text"), ("local-translate", "本地 · text")] {
            registry.select_provider(Some(&mut db), id).unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                content.update(&ctx, &registry);
                if let Some(result) = content.translation.output("text") {
                    assert_eq!(result, Ok(expected));
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        registry.set_enabled("local-translate", false);
        content.update(&ctx, &registry);
        assert!(content.provider.is_none());
        assert!(!content.translation.is_pending());
        assert!(content.copy_text().is_none());
        content.showing_translation = false;
        assert_eq!(content.copy_text(), Some("text"));
    }

    #[test]
    fn a2_disabled_translation_preserves_ocr_text() {
        let (mut registry, _) = Registry::load(&crate::plugins::resource_root().unwrap().join("plugins"));
        registry.set_enabled("translation", false);
        let mut content = recognized_content();
        content.update(&Context::default(), &registry);
        assert!(content.translation_error.is_some());
        assert!(!content.translation.is_pending());
        assert_eq!(content.copy_text(), None);
        content.showing_translation = false;
        assert_eq!(content.copy_text(), Some("text"));
    }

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
            |ctx| {
                content.draw(ctx);
            },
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
