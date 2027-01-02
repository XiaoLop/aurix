use std::{
    collections::BTreeMap,
    io::Cursor,
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};

use aurix_plugin_sdk::{
    DEFAULT_WINDOW_SIZE, HostContext, PanelMode, PluginUi, UiDirective,
    theme::{card, code_block, draw_select, field_box, primary_button, secondary_button},
};
use eframe::egui::{self, Context, RichText, Ui, ViewportId, vec2};

use crate::{
    platform::WindowContext,
    plugins::{
        Attachment, CommandId, Task, TaskEvent,
        panel::{ChangeAction, Control, PanelAction, Size, Tone, View},
    },
    ui::{AMBER, CORAL, MINT, MUTED, TEXT},
};

pub(super) const HEIGHT: f32 = 330.0;

pub(super) struct CommandTarget {
    pub id: CommandId,
    pub input: String,
    pub params: serde_json::Value,
    pub attachments: Vec<Attachment>,
    pub window: Option<WindowContext>,
}

pub(super) struct DeclarativePanelUi {
    id: String,
    view: View,
    fields: BTreeMap<String, String>,
    images: BTreeMap<String, Option<egui::TextureHandle>>,
    task: Option<Task>,
    composing: bool,
    sent_fields: Option<BTreeMap<String, String>>,
    changes: BTreeMap<String, (Instant, String)>,
    status: Status,
}

enum Status {
    Running(String),
    Result(String),
    Error(String),
    Cancelled,
    Ready,
}

impl DeclarativePanelUi {
    pub fn new(view: View, task: Task, progress: String) -> Self {
        let fields = view_fields(&view);
        Self {
            id: task.request_id().to_owned(),
            view,
            fields,
            images: BTreeMap::new(),
            task: Some(task),
            composing: false,
            sent_fields: None,
            changes: BTreeMap::new(),
            status: Status::Running(progress),
        }
    }

    pub fn poll(&mut self) {
        let Some(task) = &self.task else { return };
        let obsolete = self
            .sent_fields
            .as_ref()
            .is_some_and(|sent| sent != &self.fields);
        loop {
            self.status = match task.events.try_recv() {
                Ok(TaskEvent::View(_)) if obsolete => continue,
                Ok(TaskEvent::View(view)) => {
                    self.fields = view_fields(&view);
                    if self.sent_fields.is_some() {
                        self.sent_fields = Some(self.fields.clone());
                    }
                    self.changes.retain(|id, (_, action)| {
                        change_for(&view.controls, id)
                            .is_some_and(|change| change.action_id == *action)
                    });
                    self.images.clear();
                    self.view = view;
                    continue;
                }
                Ok(TaskEvent::Progress(message)) => {
                    self.status = Status::Running(message);
                    continue;
                }
                Ok(TaskEvent::Result(text)) if text.is_empty() || obsolete => Status::Ready,
                Ok(TaskEvent::Result(text)) => Status::Result(text),
                Ok(TaskEvent::Error(error)) => Status::Error(error),
                Ok(TaskEvent::Cancelled) => Status::Cancelled,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => Status::Error("命令执行已意外停止。".into()),
            };
            self.task = None;
            self.sent_fields = None;
            return;
        }
    }

    fn submit(&mut self, action_id: String, automatic: bool, host: &HostContext<'_>) {
        let action = PanelAction {
            panel_id: self.id.clone(),
            action_id,
            fields: self.fields.clone(),
        };
        match (host.panel_action)(action, host.ctx.clone()) {
            Ok(task) => {
                self.sent_fields = automatic.then(|| self.fields.clone());
                self.task = Some(task);
                self.status = Status::Running("正在启动命令…".into());
            }
            Err(error) => self.status = Status::Error(error),
        }
        host.ctx.request_repaint();
    }

    fn dispatch_change(&mut self, host: &HostContext<'_>) {
        if self.task.is_some() {
            return;
        }
        let Some((id, (deadline, action))) = self
            .changes
            .iter()
            .min_by_key(|(_, (deadline, _))| *deadline)
        else {
            return;
        };
        let delay = deadline.saturating_duration_since(Instant::now());
        if !delay.is_zero() {
            host.ctx.request_repaint_after(delay);
            return;
        }
        let id = id.clone();
        let action = action.clone();
        self.changes.remove(&id);
        self.submit(action, true, host);
    }
}

impl PluginUi for DeclarativePanelUi {
    fn title(&self) -> &str {
        &self.view.title
    }

    fn desired_height(&self) -> f32 {
        f32::from(self.view.height.unwrap_or(HEIGHT as u16)).clamp(180.0, 600.0)
    }

    fn window_size(&self) -> egui::Vec2 {
        vec2(
            self.view.width.map_or(DEFAULT_WINDOW_SIZE.x, f32::from),
            self.view.height.map_or(DEFAULT_WINDOW_SIZE.y, f32::from),
        )
        .clamp(vec2(360.0, 280.0), vec2(1000.0, 820.0))
    }

    fn set_viewport(&mut self, viewport: ViewportId) {
        if let Some(task) = &self.task {
            task.set_viewport(viewport);
        }
    }

    fn on_close(&mut self, _: &mut HostContext<'_>) {
        self.task = None;
        self.changes.clear();
    }

    fn draw(&mut self, ui: &mut Ui, mode: PanelMode, host: &mut HostContext<'_>) -> UiDirective {
        self.poll();
        if mode == PanelMode::Embedded {
            let height = self.desired_height();
            return card()
                .show(ui, |ui| {
                    ui.set_min_size(vec2(ui.available_width(), height - 32.0));
                    self.draw_panel(ui, mode, host)
                })
                .inner;
        }
        self.draw_panel(ui, mode, host)
    }
}

impl DeclarativePanelUi {
    fn draw_panel(&mut self, ui: &mut Ui, mode: PanelMode, host: &HostContext<'_>) -> UiDirective {
        let mut event = UiDirective::None;
        ui.input(|input| {
            for event in &input.events {
                match event {
                    egui::Event::Ime(egui::ImeEvent::Preedit(_)) => self.composing = true,
                    egui::Event::Ime(egui::ImeEvent::Commit(_) | egui::ImeEvent::Disabled) => {
                        self.composing = false
                    }
                    _ => {}
                }
            }
        });
        if mode == PanelMode::Embedded {
            ui.horizontal(|ui| {
                ui.add(egui::Label::new(RichText::new(&self.view.title).strong()).truncate());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("关闭").clicked() {
                        event = UiDirective::ClosePanel;
                    } else if host.can_detach && ui.small_button("在新窗口打开").clicked() {
                        event = UiDirective::Detach;
                    }
                });
            });
            ui.separator();
        }
        ui.horizontal(|ui| match &self.status {
            Status::Running(text) => {
                ui.spinner();
                if ui.small_button("取消").clicked()
                    && let Some(task) = &self.task
                {
                    task.cancel();
                    self.changes.clear();
                }
                status_label(ui, text, MUTED);
            }
            Status::Error(error) => status_label(ui, error, CORAL),
            Status::Cancelled => status_label(ui, "任务已取消。", MUTED),
            Status::Ready | Status::Result(_) => {}
        });
        let editing = self.task.is_none() || self.sent_fields.is_some();
        let selected_action = if self.view.actions.is_empty() {
            None
        } else {
            egui::TopBottomPanel::bottom(egui::Id::new((&self.id, "plugin-panel-actions")))
                .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                    top: 12,
                    ..egui::Margin::ZERO
                }))
                .show_inside(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let mut selected = None;
                        for action in &self.view.actions {
                            let enabled = editing && !self.composing;
                            let button = if self.view.actions.len() == 1 {
                                primary_button(ui, &action.label, enabled)
                            } else {
                                secondary_button(ui, &action.label, enabled)
                            };
                            if button.clicked() {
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
                let mut form = FormRender {
                    fields: &mut self.fields,
                    images: &mut self.images,
                    changes: &mut self.changes,
                    editing,
                    composing: self.composing,
                    semantic_tone: false,
                };
                form.column(ui, &self.view.controls, 8.0);
                if let Status::Result(result) = &self.status {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("执行结果").strong());
                        if ui.small_button("复制结果").clicked() {
                            if mode == PanelMode::Embedded {
                                event = UiDirective::CopyAndClose(result.clone());
                            } else {
                                ui.ctx().copy_text(result.clone());
                            }
                        }
                    });
                    ui.add(egui::Label::new(result).wrap().selectable(true));
                }
            });
        if event == UiDirective::None && host.enabled && !self.composing {
            if let Some(action) = selected_action {
                self.task = None;
                self.sent_fields = None;
                self.changes.clear();
                self.submit(action, false, host);
            } else {
                self.dispatch_change(host);
            }
        }
        event
    }
}

fn status_label(ui: &mut Ui, text: &str, color: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate())
        .on_hover_text(text);
}

fn view_fields(view: &View) -> BTreeMap<String, String> {
    fn collect(controls: &[Control], fields: &mut BTreeMap<String, String>) {
        for control in controls {
            match control {
                Control::Input { id, value, .. } | Control::Select { id, value, .. } => {
                    fields.insert(id.clone(), value.clone());
                }
                _ => {
                    if let Some(container) = control.container() {
                        collect(&container.children, fields);
                    }
                }
            }
        }
    }
    let mut fields = BTreeMap::new();
    collect(&view.controls, &mut fields);
    fields
}

fn change_for<'a>(controls: &'a [Control], id: &str) -> Option<&'a ChangeAction> {
    controls.iter().find_map(|control| {
        if control.id() == id {
            control.change_action()
        } else {
            control
                .container()
                .and_then(|container| change_for(&container.children, id))
        }
    })
}

struct FormRender<'a> {
    fields: &'a mut BTreeMap<String, String>,
    images: &'a mut BTreeMap<String, Option<egui::TextureHandle>>,
    changes: &'a mut BTreeMap<String, (Instant, String)>,
    editing: bool,
    composing: bool,
    semantic_tone: bool,
}

impl FormRender<'_> {
    fn column(&mut self, ui: &mut Ui, controls: &[Control], gap: f32) {
        ui.spacing_mut().item_spacing.y = gap;
        for control in controls {
            self.draw(ui, control);
        }
    }

    fn row(&mut self, ui: &mut Ui, controls: &[Control], gap: f32) {
        let weight = |control: &Control| {
            control
                .container()
                .and_then(|child| child.weight)
                .unwrap_or(1.0)
        };
        let total: f32 = controls.iter().map(weight).sum();
        let width = (ui.available_width() - gap * controls.len().saturating_sub(1) as f32).max(0.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for control in controls {
                let width = width * weight(control) / total;
                ui.allocate_ui_with_layout(
                    vec2(width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(width);
                        self.draw(ui, control);
                    },
                );
            }
        });
    }

    fn draw(&mut self, ui: &mut Ui, control: &Control) {
        ui.push_id(control.id(), |ui| {
            let style = control.style();
            let inherited_tone = self.semantic_tone;
            self.semantic_tone |= style.tone.is_some();
            if let Some(tone) = style.tone {
                ui.visuals_mut().override_text_color = Some(match tone {
                    Tone::Default => TEXT,
                    Tone::Accent | Tone::Success => MINT,
                    Tone::Muted => MUTED,
                    Tone::Warning => AMBER,
                    Tone::Danger => CORAL,
                });
            }
            if style.size.is_some() || style.monospace.is_some() {
                let mut font = egui::TextStyle::Body.resolve(ui.style());
                font.size = match style.size {
                    Some(Size::Small) => 12.0,
                    Some(Size::Normal) => 14.0,
                    Some(Size::Large) => 18.0,
                    None => font.size,
                };
                if let Some(monospace) = style.monospace {
                    font.family = if monospace {
                        egui::FontFamily::Monospace
                    } else {
                        egui::FontFamily::Proportional
                    };
                }
                ui.style_mut().override_font_id = Some(font);
            }
            if self.draw_contents(ui, control)
                && let Some(change) = control.change_action()
            {
                let deadline =
                    Instant::now() + Duration::from_millis(u64::from(change.debounce_ms));
                self.changes
                    .insert(control.id().into(), (deadline, change.action_id.clone()));
            }
            self.semantic_tone = inherited_tone;
        });
    }

    fn draw_contents(&mut self, ui: &mut Ui, control: &Control) -> bool {
        if let Some(container) = control.container() {
            let gap = f32::from(container.gap.unwrap_or(6));
            let frame = if matches!(control, Control::Card(_)) {
                card()
            } else {
                egui::Frame::NONE
            };
            let default_padding = if matches!(control, Control::Card(_)) {
                12
            } else {
                0
            };
            frame
                .inner_margin(egui::Margin::same(
                    container.padding.unwrap_or(default_padding) as i8,
                ))
                .show(ui, |ui| match control {
                    Control::Row(_) => self.row(ui, &container.children, gap),
                    Control::ScrollArea(_) => {
                        egui::ScrollArea::vertical()
                            .max_height(180.0)
                            .show(ui, |ui| {
                                self.column(ui, &container.children, gap);
                            });
                    }
                    _ => self.column(ui, &container.children, gap),
                });
            return false;
        }
        match control {
            Control::Text { spans, .. } => {
                let mut job = egui::text::LayoutJob::default();
                for span in spans {
                    let color = if span.strong && !self.semantic_tone {
                        MINT
                    } else {
                        ui.visuals().text_color()
                    };
                    let mut text = RichText::new(&span.text).color(color);
                    if let Some(font) = ui.style().override_font_id.clone() {
                        text = text.font(font);
                    }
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
                field_box().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    code_block(ui, code);
                });
            }
            Control::Input {
                id,
                label,
                multiline,
                ..
            } => {
                ui.label(label);
                let value = self.fields.get_mut(id).unwrap();
                let editor = if *multiline {
                    egui::TextEdit::multiline(value)
                        .desired_rows(3)
                        .margin(egui::Margin::symmetric(12, 8))
                } else {
                    crate::ui::settings::style::field(value)
                };
                let field = ui.add(
                    editor
                        .interactive(self.editing)
                        .desired_width(ui.available_width()),
                );
                return field.changed() && !self.composing;
            }
            Control::Select {
                id, label, options, ..
            } => {
                return ui
                    .add_enabled_ui(self.editing, |ui| {
                        draw_select(ui, id, label, self.fields.get_mut(id).unwrap(), options)
                    })
                    .inner;
            }
            Control::Image { id, label, png, .. } => {
                ui.label(label);
                if let Some(image) = self
                    .images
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
            _ => unreachable!("containers are drawn above"),
        }
        false
    }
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
    use crate::plugins::{Registry, python::TaskFiles};
    use aurix_plugin_sdk::serde_json::json;
    use aurix_plugin_sdk::{PanelTask, PluginBackend};

    #[test]
    #[ignore = "requires the Python runtime described in README"]
    fn panel_keeps_form_and_running_action_when_rendered_in_a_new_viewport() {
        let fixture = TaskFiles::for_test();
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
            input: "panel demo".into(),
            params: json!({}),
            attachments: Vec::new(),
            window: None,
        };
        let initial = registry
            .start(
                target.id.clone(),
                target.input.clone(),
                target.params.clone(),
                vec![],
                None,
                ctx.clone(),
            )
            .unwrap();
        let TaskEvent::View(view) = initial.events.recv_timeout(Duration::from_secs(8)).unwrap()
        else {
            panic!("expected a view")
        };
        let mut panel = DeclarativePanelUi::new(view, initial, "正在启动命令…".into());
        let poll_until = |panel: &mut DeclarativePanelUi,
                          condition: fn(&DeclarativePanelUi) -> bool| {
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
        let call = |_: &str, _, _| Err("no backend".into());
        let action = |action, ctx| {
            registry.act(
                target.id.clone(),
                target.input.clone(),
                target.params.clone(),
                target.attachments.clone(),
                target.window.as_ref(),
                action,
                ctx,
            )
        };
        let host = || HostContext {
            backend: PluginBackend::new(&call),
            panel_action: &action,
            ctx: &ctx,
            panel_id: "demo",
            window: None,
            worker_revision: 0,
            enabled: true,
            committed_input: true,
            submit_pressed: false,
            can_detach: true,
            can_reattach: false,
            read_clipboard: || Err("no clipboard".into()),
        };
        let embedded = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(panel.draw(ui, PanelMode::Embedded, &mut host()) == UiDirective::None);
            });
        });
        assert!(!embedded.shapes.is_empty());
        assert!(panel.images["sample"].is_some());
        panel.fields.insert("note".into(), "保留表单".into());
        panel.fields.insert("mode".into(), "blue".into());
        panel.submit("submit".into(), false, &host());
        poll_until(
            &mut panel,
            |panel| matches!(&panel.status, Status::Running(text) if text.contains("合成表单")),
        );
        let request = panel.task.as_ref().unwrap().request_id().to_owned();

        let mut detached = [panel];
        let independent = ctx.run(input(), |ctx| {
            let id = ViewportId::from_hash_of("test-panel");
            ctx.show_viewport_immediate(id, egui::ViewportBuilder::default(), |ctx, _| {
                detached[0].set_viewport(id);
                egui::Window::new("Panel").show(ctx, |ui| {
                    assert!(
                        detached[0].draw(ui, PanelMode::Detached, &mut host()) == UiDirective::None
                    );
                });
            });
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

    #[test]
    fn on_change_uses_current_fields_and_ignores_the_response_after_new_edits() {
        let ctx = Context::default();
        let (task, worker) = PanelTask::channel("first".into(), ctx.clone());
        let view = |value| {
            aurix_plugin_sdk::serde_json::from_value::<View>(json!({
                "title":"Live", "controls":[{"type":"column", "id":"form", "children":[
                    {"type":"input", "id":"query", "label":"Query", "value":value,
                     "onChange":{"actionId":"filter", "debounceMs":50}}
                ]}]
            }))
            .unwrap()
        };
        let mut panel = DeclarativePanelUi::new(view("initial"), task, String::new());
        assert_eq!(panel.window_size(), DEFAULT_WINDOW_SIZE);
        worker.send(TaskEvent::Result(String::new()));
        panel.poll();
        let (action_tx, action_rx) = std::sync::mpsc::channel();
        let (worker_tx, worker_rx) = std::sync::mpsc::channel();
        let action = |action, ctx| {
            let (task, sender) = PanelTask::channel("change".into(), ctx);
            action_tx.send(action).unwrap();
            worker_tx.send(sender).unwrap();
            Ok(task)
        };
        let call = |_: &str, _, _| Err("no backend".into());
        let host = HostContext {
            backend: PluginBackend::new(&call),
            panel_action: &action,
            ctx: &ctx,
            panel_id: "live",
            window: None,
            worker_revision: 0,
            enabled: true,
            committed_input: true,
            submit_pressed: false,
            can_detach: true,
            can_reattach: false,
            read_clipboard: || Err("no clipboard".into()),
        };
        panel.changes.insert(
            "query".into(),
            (Instant::now() + Duration::from_secs(1), "filter".into()),
        );
        panel.dispatch_change(&host);
        assert!(action_rx.try_recv().is_err());

        panel.fields.insert("query".into(), "first edit".into());
        panel.changes.get_mut("query").unwrap().0 = Instant::now();
        panel.dispatch_change(&host);
        let action = action_rx.try_recv().unwrap();
        assert_eq!(action.action_id, "filter");
        assert_eq!(action.fields["query"], "first edit");
        panel.fields.insert("query".into(), "next edit".into());
        let worker = worker_rx.try_recv().unwrap();
        worker.send(TaskEvent::View(view("stale")));
        worker.send(TaskEvent::Result("stale".into()));
        panel.poll();
        assert_eq!(panel.fields["query"], "next edit");
        assert!(matches!(panel.status, Status::Ready));
    }
}
