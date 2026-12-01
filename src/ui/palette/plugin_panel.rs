use std::{collections::BTreeMap, io::Cursor, sync::mpsc::TryRecvError};

use eframe::egui::{self, Context, RichText, Ui, ViewportBuilder, ViewportClass, ViewportId, vec2};

use crate::{
    platform::WindowContext,
    plugins::{
        Attachment, CommandId, Registry, Task, TaskEvent,
        panel::{Choice, Control, PanelAction, View},
    },
    ui::{CORAL, ISLAND_BG, ISLAND_SURFACE, MINT, MUTED, RIM_SOFT, TEXT},
};

pub(super) const HEIGHT: f32 = 330.0;

pub(super) struct CommandTarget {
    pub id: CommandId,
    pub query: String,
    pub attachments: Vec<Attachment>,
    pub window: Option<WindowContext>,
}

pub(super) struct PluginPanel {
    id: String,
    target: CommandTarget,
    view: View,
    fields: BTreeMap<String, String>,
    images: BTreeMap<String, Option<egui::TextureHandle>>,
    task: Option<Task>,
    status: Status,
}

enum Status {
    Running(String),
    Result(String),
    Error(String),
    Cancelled,
    Ready,
}

#[derive(Default, PartialEq, Eq)]
pub(super) enum PanelEvent {
    #[default]
    None,
    Detach,
    Close,
}

impl PluginPanel {
    pub fn new(target: CommandTarget, view: View, task: Task, progress: String) -> Self {
        let fields = view_fields(&view);
        Self {
            id: task.request_id().to_owned(),
            target,
            view,
            fields,
            images: BTreeMap::new(),
            task: Some(task),
            status: Status::Running(progress),
        }
    }

    pub fn poll(&mut self) {
        let Some(task) = &self.task else { return };
        loop {
            self.status = match task.events.try_recv() {
                Ok(TaskEvent::View(view)) => {
                    self.fields = view_fields(&view);
                    self.images.clear();
                    self.view = view;
                    continue;
                }
                Ok(TaskEvent::Progress(message)) => {
                    self.status = Status::Running(message);
                    continue;
                }
                Ok(TaskEvent::Result(text)) if text.is_empty() => Status::Ready,
                Ok(TaskEvent::Result(text)) => Status::Result(text),
                Ok(TaskEvent::Error(error)) => Status::Error(error),
                Ok(TaskEvent::Cancelled) => Status::Cancelled,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Status::Error("命令执行已意外停止。".into()),
            };
            self.task = None;
            return;
        }
    }

    fn submit(&mut self, action_id: String, registry: &Registry, ctx: &Context) {
        if self.task.is_some()
            || !self
                .view
                .actions
                .iter()
                .any(|action| action.id == action_id)
        {
            return;
        }
        let action = PanelAction {
            panel_id: self.id.clone(),
            action_id,
            fields: self.fields.clone(),
        };
        match registry.act(
            self.target.id.clone(),
            self.target.query.clone(),
            self.target.attachments.clone(),
            self.target.window.as_ref(),
            action,
            ctx.clone(),
        ) {
            Ok(task) => {
                self.task = Some(task);
                self.status = Status::Running("正在启动命令…".into());
            }
            Err(error) => self.status = Status::Error(error),
        }
        ctx.request_repaint();
    }

    pub fn draw_embedded(&mut self, ui: &mut Ui, registry: &Registry, enabled: bool) -> PanelEvent {
        egui::Frame::NONE
            .fill(ISLAND_SURFACE)
            .stroke(egui::Stroke::new(1.0_f32, RIM_SOFT))
            .corner_radius(14)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_size(vec2(ui.available_width(), HEIGHT - 32.0));
                ui.add_enabled_ui(enabled, |ui| self.draw(ui, registry, true))
                    .inner
            })
            .inner
    }

    pub fn show_window(&mut self, ctx: &Context, registry: &Registry) -> bool {
        let id = ViewportId::from_hash_of(("plugin-panel", &self.id));
        let title = self.view.title.clone();
        let size = vec2(
            f32::from(self.view.width.unwrap_or(560)),
            f32::from(self.view.height.unwrap_or(480)),
        )
        .clamp(vec2(360.0, 280.0), vec2(1000.0, 820.0));
        let window = ViewportBuilder::default()
            .with_title(&title)
            .with_inner_size(size)
            .with_min_inner_size(vec2(340.0, 260.0))
            .with_drag_and_drop(false);
        ctx.show_viewport_immediate(id, window, |ctx, class| {
            if class == ViewportClass::Embedded {
                let mut open = true;
                let event = egui::Window::new(&title)
                    .id(egui::Id::from(id))
                    .open(&mut open)
                    .default_size(size)
                    .show(ctx, |ui| self.draw(ui, registry, false))
                    .and_then(|response| response.inner);
                return open && event != Some(PanelEvent::Close);
            }
            if ctx.input(|input| input.viewport().close_requested()) {
                return false;
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(ISLAND_BG).inner_margin(16))
                .show(ctx, |ui| self.draw(ui, registry, false))
                .inner
                != PanelEvent::Close
        })
    }

    fn draw(&mut self, ui: &mut Ui, registry: &Registry, embedded: bool) -> PanelEvent {
        let mut event = PanelEvent::None;
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(&self.view.title).strong()).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("关闭").clicked() {
                    event = PanelEvent::Close;
                } else if embedded && ui.small_button("在新窗口打开").clicked() {
                    event = PanelEvent::Detach;
                }
            });
        });
        ui.horizontal(|ui| match &self.status {
            Status::Running(text) => {
                ui.spinner();
                if ui.small_button("取消").clicked()
                    && let Some(task) = &self.task
                {
                    task.cancel();
                }
                status_label(ui, text, MUTED);
            }
            Status::Error(error) => status_label(ui, error, CORAL),
            Status::Cancelled => status_label(ui, "任务已取消。", MUTED),
            Status::Ready | Status::Result(_) => {}
        });
        ui.separator();
        let editing = self.task.is_none();
        let selected_action = if self.view.actions.is_empty() {
            None
        } else {
            egui::TopBottomPanel::bottom(egui::Id::new((&self.id, "plugin-panel-actions")))
                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                    top: 7,
                    ..egui::Margin::ZERO
                }))
                .show_inside(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let mut selected = None;
                        for action in &self.view.actions {
                            if ui
                                .add_enabled(editing, egui::Button::new(&action.label))
                                .clicked()
                            {
                                selected = Some(action.id.clone());
                            }
                        }
                        selected
                    })
                    .inner
                })
                .inner
        };
        egui::ScrollArea::vertical()
            .id_salt((&self.id, "plugin-panel-controls"))
            .max_height((ui.available_height() - 4.0).max(48.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for control in &self.view.controls {
                    ui.push_id(control.id(), |ui| {
                        draw_control(ui, control, &mut self.fields, &mut self.images, editing)
                    });
                    ui.add_space(6.0);
                }
                if let Status::Result(result) = &self.status {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("执行结果").strong());
                        if ui.small_button("复制结果").clicked() {
                            ui.ctx().copy_text(result.clone());
                        }
                    });
                    ui.add(egui::Label::new(result).wrap().selectable(true));
                }
            });
        if let Some(action) = selected_action {
            self.submit(action, registry, ui.ctx());
        }
        event
    }
}

fn status_label(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate())
        .on_hover_text(text);
}

fn view_fields(view: &View) -> BTreeMap<String, String> {
    view.controls
        .iter()
        .filter_map(|control| match control {
            Control::Input { id, value, .. } | Control::Select { id, value, .. } => {
                Some((id.clone(), value.clone()))
            }
            _ => None,
        })
        .collect()
}

fn draw_control(
    ui: &mut Ui,
    control: &Control,
    fields: &mut BTreeMap<String, String>,
    images: &mut BTreeMap<String, Option<egui::TextureHandle>>,
    editing: bool,
) {
    match control {
        Control::Text { spans, .. } => {
            let mut job = egui::text::LayoutJob::default();
            for span in spans {
                let mut text =
                    RichText::new(&span.text).color(if span.strong { MINT } else { TEXT });
                if span.strong {
                    text = text.strong();
                }
                if span.italic {
                    text = text.italics();
                }
                text.append_to(
                    &mut job,
                    ui.style(),
                    egui::FontSelection::Default,
                    egui::Align::Center,
                );
            }
            ui.add(egui::Label::new(job).wrap().selectable(true));
        }
        Control::Code { label, code, .. } => {
            ui.label(RichText::new(label).strong());
            egui::Frame::NONE
                .fill(ISLAND_BG)
                .inner_margin(8)
                .corner_radius(6)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.add(
                        egui::Label::new(RichText::new(code).monospace())
                            .wrap()
                            .selectable(true),
                    );
                });
        }
        Control::Input {
            id,
            label,
            multiline,
            ..
        } => {
            ui.label(label);
            let value = fields.get_mut(id).unwrap();
            let editor = if *multiline {
                egui::TextEdit::multiline(value).desired_rows(3)
            } else {
                egui::TextEdit::singleline(value)
            };
            ui.add(
                editor
                    .interactive(editing)
                    .desired_width(ui.available_width()),
            );
        }
        Control::Select {
            id, label, options, ..
        } => {
            ui.add_enabled_ui(editing, |ui| {
                draw_select(ui, id, label, fields.get_mut(id).unwrap(), options);
            });
        }
        Control::Image { id, label, png } => {
            ui.label(label);
            if let Some(image) = images
                .entry(id.clone())
                .or_insert_with(|| load_image(ui.ctx(), id, png))
            {
                let size = image.size_vec2();
                let factor = (ui.available_width() / size.x).min(160.0 / size.y).min(1.0);
                ui.image((image.id(), size * factor));
            } else {
                ui.label(RichText::new("无法显示预览图片。").color(CORAL));
            }
        }
    }
}

pub(super) fn draw_select(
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

fn load_image(ctx: &Context, id: &str, bytes: &[u8]) -> Option<egui::TextureHandle> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(24 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Some(ctx.load_texture(
        id,
        egui::ColorImage::from_rgba_unmultiplied(size, image.as_raw()),
        egui::TextureOptions::LINEAR,
    ))
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        time::{Duration, Instant},
    };

    use super::*;
    use crate::plugins::TestPluginFiles;

    #[test]
    #[ignore = "requires the Python runtime described in README"]
    fn panel_keeps_form_and_running_action_when_rendered_in_a_new_viewport() {
        let fixture = TestPluginFiles::for_test();
        let root = fixture.path().join("plugins");
        let directory = root.join("panel-demo");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("plugin.json"),
            include_str!("../../../examples/panel-demo/plugin.json"),
        )
        .unwrap();
        fs::write(
            directory.join("main.py"),
            include_str!("../../../examples/panel-demo/main.py"),
        )
        .unwrap();
        let (registry, diagnostics) = Registry::load(&root);
        assert!(diagnostics.is_empty());
        let ctx = Context::default();
        let target = CommandTarget {
            id: registry.matching("panel demo", &[], None).remove(0).id,
            query: "panel demo".into(),
            attachments: Vec::new(),
            window: None,
        };
        let initial = registry
            .start(target.id.clone(), target.query.clone(), vec![], None, ctx.clone())
            .unwrap();
        let TaskEvent::View(view) = initial.events.recv_timeout(Duration::from_secs(8)).unwrap()
        else {
            panic!("expected a view")
        };
        let mut panel = PluginPanel::new(target, view, initial, "正在启动命令…".into());
        let poll_until = |panel: &mut PluginPanel, condition: fn(&PluginPanel) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                panel.poll();
                if condition(panel) {
                    break;
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        poll_until(&mut panel, |panel| panel.task.is_none());
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(600.0, 560.0),
            )),
            ..Default::default()
        };
        let embedded = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(panel.draw_embedded(ui, &registry, true) == PanelEvent::None);
            });
        });
        assert!(!embedded.shapes.is_empty());
        assert!(panel.images["sample"].is_some());
        panel.fields.insert("note".into(), "保留表单".into());
        panel.fields.insert("mode".into(), "blue".into());
        panel.submit("submit".into(), &registry, &ctx);
        poll_until(
            &mut panel,
            |panel| matches!(&panel.status, Status::Running(text) if text.contains("合成表单")),
        );
        let request = panel.task.as_ref().unwrap().request_id().to_owned();

        let mut detached = [panel];
        let independent = ctx.run(input(), |ctx| {
            assert!(detached[0].show_window(ctx, &registry))
        });
        assert!(!independent.shapes.is_empty());
        assert_eq!(detached[0].fields["note"], "保留表单");
        assert_eq!(detached[0].fields["mode"], "blue");
        assert_eq!(detached[0].task.as_ref().unwrap().request_id(), request);
        assert!(matches!(detached[0].status, Status::Running(_)));

        poll_until(&mut detached[0], |panel| panel.task.is_none());
        assert!(matches!(detached[0].status, Status::Ready));
        assert!(
            matches!(&detached[0].view.controls[0], Control::Text { spans, .. } if spans[1].text.contains("已收到提交"))
        );
        assert_eq!(detached[0].fields["note"], "保留表单");
        assert_eq!(detached[0].fields["mode"], "blue");
    }
}
