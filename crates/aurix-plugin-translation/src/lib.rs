use aurix_plugin_sdk::{
    Attachment, HostContext, LaunchContext, PanelMode, PanelModeContext, PluginBackend, PluginUi,
    QueryEditor, RpcEvent, RpcTask, UiDirective,
    egui::{self, Align, Layout, RichText, Ui, ViewportId, vec2},
    panel::Choice,
    serde_json::{self, json},
    theme::{
        CONTROL_HEIGHT, CORAL, CYAN, MINT, MUTED, TEXT, badge, card, draw_select, field_box, ghost_button,
        primary_button, secondary_button, segmented_pills, status,
    },
};
use std::{
    sync::{LazyLock, Mutex, mpsc::TryRecvError},
    time::{Duration, Instant},
};

const EDIT_DELAY: Duration = Duration::from_millis(500);
const HEIGHT: f32 = 200.0;
const EMBEDDED_SOURCE_LIMIT: usize = 100;
static OPTIONS: Mutex<Option<Options>> = Mutex::new(None);
static TARGETS: LazyLock<[Choice; 5]> = LazyLock::new(|| {
    [
        ("auto", "自动"),
        ("zh", "中"),
        ("en", "英"),
        ("ja", "日"),
        ("ko", "韩"),
    ]
    .map(|(value, label)| Choice {
        value: value.into(),
        label: label.into(),
    })
});

#[derive(Clone)]
struct Options {
    target: String,
    service: String,
}

enum Status {
    Waiting(Instant),
    Running,
    Ready(String),
    Error(String),
}

pub struct TranslationUi {
    source: String,
    editor_source: String,
    options: Options,
    services: Vec<Choice>,
    services_task: Option<RpcTask>,
    service_revision: Option<u64>,
    services_error: Option<String>,
    task: Option<RpcTask>,
    state: Status,
    composing: bool,
    editor_focused: bool,
    copied_at: Option<Instant>,
}

pub fn create() -> Box<dyn PluginUi> {
    Box::new(TranslationUi::default())
}

impl Default for TranslationUi {
    fn default() -> Self {
        Self {
            source: String::new(),
            editor_source: String::new(),
            options: OPTIONS.lock().unwrap().clone().unwrap_or_else(|| Options {
                target: "auto".into(),
                service: String::new(),
            }),
            services: Vec::new(),
            services_task: None,
            service_revision: None,
            services_error: None,
            task: None,
            state: Status::Waiting(Instant::now()),
            composing: false,
            editor_focused: false,
            copied_at: None,
        }
    }
}

fn poll_result(task: &RpcTask) -> Option<Result<serde_json::Value, String>> {
    loop {
        match task.events.try_recv() {
            Ok(RpcEvent::Progress(_) | RpcEvent::Stream(_)) => continue,
            Ok(RpcEvent::Success(data)) => return Some(Ok(data)),
            Ok(RpcEvent::Error(error)) => return Some(Err(error)),
            Ok(RpcEvent::Cancelled) | Err(TryRecvError::Disconnected) => {
                return Some(Err("翻译已中断，请修改原文后重试。".into()));
            }
            Err(TryRecvError::Empty) => return None,
        }
    }
}

impl TranslationUi {
    fn schedule(&mut self, delay: Duration) {
        self.task = None;
        self.copied_at = None;
        self.state = Status::Waiting(Instant::now() + delay);
    }

    fn sync_services(&mut self, backend: &PluginBackend<'_>, revision: u64, ctx: &egui::Context) {
        if self.service_revision != Some(revision) {
            if self.service_revision.replace(revision).is_some() {
                self.schedule(Duration::ZERO);
            }
            self.services.clear();
            self.services_error = None;
            self.services_task = None;
            match backend.call("configured_services", json!(null), ctx.clone()) {
                Ok(task) => self.services_task = Some(task),
                Err(error) => self.services_error = Some(error),
            }
        }
        let Some(result) = self.services_task.as_ref().and_then(poll_result) else {
            return;
        };
        self.services_task = None;
        match result.and_then(|value| {
            serde_json::from_value::<Vec<Choice>>(value)
                .map_err(|_| "翻译后端返回的服务列表无效。".to_owned())
        }) {
            Ok(services) => {
                if !services
                    .iter()
                    .any(|choice| choice.value == self.options.service)
                {
                    self.options.service = services
                        .first()
                        .map(|choice| choice.value.clone())
                        .unwrap_or_default();
                }
                self.services = services;
            }
            Err(error) => self.services_error = Some(error),
        }
    }

    fn tick(&mut self, backend: &PluginBackend<'_>, ctx: &egui::Context, committed: bool) {
        if let Some(result) = self.task.as_ref().and_then(poll_result) {
            self.task = None;
            self.state = match result {
                Ok(value) => match value["translation"].as_str() {
                    Some(text) if !text.trim().is_empty() => Status::Ready(text.into()),
                    _ => Status::Error("翻译后端未返回译文。".into()),
                },
                Err(error) => Status::Error(error),
            };
        }
        let Status::Waiting(deadline) = self.state else {
            return;
        };
        if !committed || self.services_task.is_some() || self.source.trim().is_empty() {
            return;
        }
        let delay = deadline.saturating_duration_since(Instant::now());
        if !delay.is_zero() {
            ctx.request_repaint_after(delay);
            return;
        }
        if self.services.is_empty() {
            self.state = Status::Error(self.services_error.clone().unwrap_or_else(|| {
                "未配置翻译服务密钥，请在插件与密钥中配置。".into()
            }));
            return;
        }
        let params = json!({"source": self.source, "target": self.options.target, "service": self.options.service});
        match backend.call("translate", params, ctx.clone()) {
            Ok(task) => {
                self.task = Some(task);
                self.state = Status::Running;
            }
            Err(error) => self.state = Status::Error(error),
        }
    }

    fn draw_service_control(&mut self, ui: &mut Ui) -> bool {
        if self.services.is_empty() {
            if self.services_task.is_some() {
                badge(ui, "检查服务…", MUTED);
            } else {
                badge(ui, "未配置密钥", CORAL);
            }
            false
        } else {
            draw_select(
                ui,
                "translation-service",
                "",
                &mut self.options.service,
                &self.services,
            )
        }
    }

    fn apply_options_change(&mut self, ui: &Ui, changed: bool) -> bool {
        if changed {
            *OPTIONS.lock().unwrap() = Some(self.options.clone());
            self.schedule(Duration::ZERO);
            ui.ctx().request_repaint();
        }
        changed
    }

    fn draw_options_row(&mut self, ui: &mut Ui) -> bool {
        let target = segmented_pills(
            ui,
            "translation-target-pills",
            &mut self.options.target,
            &*TARGETS,
            true,
        );
        let service = self.draw_service_control(ui);
        self.apply_options_change(ui, target || service)
    }

    fn draw_detached_toolbar(&mut self, ui: &mut Ui) {
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 28.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.spacing_mut().interact_size.y = 28.0;
                ui.spacing_mut().item_spacing.x = 8.0;
                let target = segmented_pills(
                    ui,
                    "translation-target-pills",
                    &mut self.options.target,
                    &*TARGETS,
                    true,
                );
                let service = ui
                    .with_layout(Layout::right_to_left(Align::Center), |ui| {
                        self.draw_service_control(ui)
                    })
                    .inner;
                self.apply_options_change(ui, target || service);
            },
        );
    }

    pub fn draw_options(&mut self, ui: &mut Ui) -> bool {
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 28.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                self.draw_options_row(ui)
            })
            .inner
        })
        .inner
    }

    pub fn update(
        &mut self,
        source: &str,
        backend: &PluginBackend<'_>,
        revision: u64,
        ctx: &egui::Context,
    ) {
        self.sync_services(backend, revision, ctx);
        self.set_source(source);
        self.tick(backend, ctx, true);
    }

    pub fn is_pending(&self) -> bool {
        self.services_task.is_some()
            || self.task.is_some()
            || (!self.source.trim().is_empty() && matches!(self.state, Status::Waiting(_)))
    }

    pub fn output(&self, source: &str) -> Option<Result<&str, &str>> {
        if self.source != source {
            return None;
        }
        match &self.state {
            Status::Ready(text) => Some(Ok(text)),
            Status::Error(error) => Some(Err(error)),
            _ => None,
        }
    }

    pub fn reset(&mut self) {
        self.task = None;
        self.source.clear();
        self.editor_source.clear();
        self.state = Status::Waiting(Instant::now());
    }

    fn set_source(&mut self, query: &str) {
        if self.source != query {
            self.source = query.into();
            self.editor_source.clone_from(&self.source);
            self.schedule(EDIT_DELAY);
        }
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

    fn draw_detached(&mut self, ui: &mut Ui, host: &mut HostContext<'_>) -> UiDirective {
        let editor = ui.id().with("source");
        if !self.editor_focused {
            ui.memory_mut(|memory| memory.request_focus(editor));
            self.editor_focused = true;
        }
        let ime = self.track_ime(ui);
        let enter = !ime
            && self.can_submit()
            && ui.memory(|memory| memory.has_focus(editor))
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::Enter));

        if host.enabled {
            self.sync_services(&host.backend, host.worker_revision, host.ctx);
        }

        self.draw_detached_toolbar(ui);
        ui.add_space(10.0);

        let gap = 12.0;
        let total_w = ui.available_width();
        let left_w = ((total_w - gap) * 0.5).floor().max(170.0);
        let right_w = (total_w - gap - left_w).max(170.0);
        let panel_h = ui.available_height().max(120.0);
        let footer_h = CONTROL_HEIGHT;
        let footer_gap = 10.0;
        let box_margin_y = field_box().total_margin().sum().y;

        let mut clear_clicked = false;
        let mut directive = UiDirective::None;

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
                                .id_salt("translation-source")
                                .max_height(field_inner_h)
                                .min_scrolled_height(field_inner_h)
                                .auto_shrink([false, false])
                                .show(ui, |ui| {
                                    ui.add(
                                        egui::TextEdit::multiline(&mut self.editor_source)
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
                                let chars = self.editor_source.chars().count();
                                if chars > 0 {
                                    badge(ui, &format!("{chars} 字符"), CYAN);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if !self.editor_source.is_empty()
                                        && ghost_button(ui, "清空").clicked()
                                    {
                                        clear_clicked = true;
                                    }
                                });
                            },
                        );
                    });
                },
            );

            if clear_clicked {
                self.reset();
                ui.memory_mut(|memory| memory.request_focus(editor));
            }

            let changed = !self.composing && self.source != self.editor_source;
            if changed {
                self.source.clone_from(&self.editor_source);
                self.schedule(EDIT_DELAY);
            }
            if ime && !self.composing {
                ui.ctx().request_repaint();
            }
            let committed = !ime;
            let submit = enter && !changed;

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
                        self.tick(&host.backend, host.ctx, committed && host.enabled);

                        let ready = self.can_submit() && committed;
                        let copied_recently = self
                            .copied_at
                            .is_some_and(|at| at.elapsed() < Duration::from_secs(2));
                        if copied_recently {
                            ui.ctx().request_repaint_after(Duration::from_millis(250));
                        }

                        field_box().show(ui, |ui| {
                            let box_w = ui.available_width();
                            ui.set_min_size(vec2(box_w, field_inner_h));
                            ui.set_max_size(vec2(box_w, field_inner_h));
                            match &self.state {
                                Status::Ready(text) => {
                                    egui::ScrollArea::vertical()
                                        .id_salt("translation-output")
                                        .max_height(field_inner_h)
                                        .min_scrolled_height(field_inner_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(text).size(14.5).color(TEXT),
                                                )
                                                .wrap()
                                                .selectable(true),
                                            );
                                        });
                                }
                                Status::Error(error) => {
                                    egui::ScrollArea::vertical()
                                        .id_salt("translation-error")
                                        .max_height(field_inner_h)
                                        .min_scrolled_height(field_inner_h)
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(error).size(13.0).color(CORAL),
                                                )
                                                .wrap()
                                                .selectable(true),
                                            );
                                        });
                                }
                                Status::Running => {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        status(ui, "正在翻译…", MUTED);
                                    });
                                }
                                Status::Waiting(_) => {}
                            }
                        });

                        let mut copy_stay = false;
                        let mut copy_close = false;
                        ui.add_space(2.0);
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), footer_h),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                match &self.state {
                                    Status::Ready(_) if copied_recently => {
                                        badge(ui, "已复制", MINT);
                                    }
                                    Status::Error(_) => {
                                        badge(ui, "翻译失败", CORAL);
                                    }
                                    _ => {}
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    copy_close = primary_button(ui, "复制并关闭", ready)
                                        .on_hover_text("复制译文并关闭窗口 (Ctrl+Enter)")
                                        .clicked();
                                    copy_stay = secondary_button(ui, "复制", ready)
                                        .on_hover_text("复制译文到剪贴板")
                                        .clicked();
                                });
                            },
                        );

                        if let Status::Ready(text) = &self.state
                            && committed
                        {
                            if copy_close || submit {
                                directive = UiDirective::CopyAndClose(text.clone());
                            } else if copy_stay {
                                host.copy_text(text.clone());
                                self.copied_at = Some(Instant::now());
                            }
                        }
                    });
                },
            );
        });

        directive
    }
}

impl PluginUi for TranslationUi {
    fn on_open(&mut self, launch: LaunchContext, _: &mut HostContext<'_>) {
        self.source = launch
            .attachments
            .into_iter()
            .find_map(|attachment| match attachment {
                Attachment::Text(text) => Some(text),
                _ => None,
            })
            .unwrap_or(launch.input);
        self.editor_source.clone_from(&self.source);
    }

    fn on_panel_mode_request(&self, context: &PanelModeContext<'_>) -> Option<PanelMode> {
        let text = context.source_text();
        ((context.trigger == aurix_plugin_sdk::PanelTrigger::Submit && text.trim().is_empty())
            || text.chars().nth(EMBEDDED_SOURCE_LIMIT).is_some()
            || text.contains(['\r', '\n']))
            .then_some(PanelMode::Detached)
    }

    fn on_input_changed(&mut self, query: &str, _: &[Attachment], _: &mut HostContext<'_>) {
        self.set_source(query);
    }

    fn draw(&mut self, ui: &mut Ui, mode: PanelMode, host: &mut HostContext<'_>) -> UiDirective {
        if mode == PanelMode::Detached {
            return self.draw_detached(ui, host);
        }
        let (committed, enter) = (host.committed_input, host.submit_pressed);
        if committed && self.source.trim().is_empty() {
            return UiDirective::ClosePanel;
        }
        if host.enabled {
            self.sync_services(&host.backend, host.worker_revision, host.ctx);
        }
        let mut directive = UiDirective::None;
        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(HEIGHT - 32.0);
            self.tick(&host.backend, host.ctx, committed && host.enabled);
            let mut copy = false;
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), CONTROL_HEIGHT),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.spacing_mut().interact_size.y = 28.0;
                    ui.spacing_mut().item_spacing.x = 8.0;
                    self.draw_options_row(ui);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        copy = primary_button(ui, "复制", self.can_submit() && committed)
                            .on_hover_text("复制译文")
                            .clicked();
                    });
                },
            );
            let result_max_height = 104.0;
            field_box().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(result_max_height);
                ui.set_max_height(result_max_height);
                match &self.state {
                    Status::Ready(text) => {
                        egui::ScrollArea::vertical()
                            .id_salt("translation-output")
                            .max_height(result_max_height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(text).size(14.5).color(TEXT),
                                    )
                                    .wrap()
                                    .selectable(true),
                                );
                            });
                    }
                    Status::Error(error) => {
                        egui::ScrollArea::vertical()
                            .id_salt("translation-error")
                            .max_height(result_max_height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(RichText::new(error).size(13.0).color(CORAL))
                                        .wrap()
                                        .selectable(true),
                                );
                            });
                    }
                    Status::Running => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            status(ui, "正在翻译…", MUTED);
                        });
                    }
                    Status::Waiting(_) => {}
                }
            });

            if let Status::Ready(text) = &self.state
                && committed
                && (copy || enter)
            {
                directive = UiDirective::CopyAndClose(text.clone());
            }
        });
        directive
    }

    fn desired_height(&self) -> f32 {
        HEIGHT
    }
    fn title(&self) -> &str {
        "翻译"
    }
    fn query_editor(&self) -> Option<QueryEditor> {
        Some(QueryEditor {
            label: "原文",
            hint: "输入原文…",
            dismiss_on_attachment: true,
        })
    }
    fn editor_text(&self) -> Option<&str> {
        Some(&self.source)
    }
    fn can_submit(&self) -> bool {
        matches!(self.state, Status::Ready(_))
    }
    fn set_viewport(&mut self, viewport: ViewportId) {
        for task in [&self.task, &self.services_task].into_iter().flatten() {
            task.set_viewport(viewport);
        }
    }
    fn on_close(&mut self, _: &mut HostContext<'_>) {
        self.task = None;
        self.services_task = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurix_plugin_sdk::{PanelTrigger, TaskSender};

    #[test]
    fn panel_mode_uses_the_original_source_on_launch_and_after_edits() {
        let ui = TranslationUi::default();
        let attachments = [Attachment::Text("第一行\r\nsecond".into())];
        let launch = PanelModeContext {
            command_id: "translate-clipboard",
            query: "翻译",
            attachments: &attachments,
            current_mode: None,
            trigger: PanelTrigger::Submit,
        };
        let detached = Some(PanelMode::Detached);
        assert_eq!(ui.on_panel_mode_request(&launch), detached);

        for (query, trigger, expected) in [
            ("字".repeat(100), PanelTrigger::InputChanged, None),
            ("字".repeat(101), PanelTrigger::InputChanged, detached),
            ("一\n二".into(), PanelTrigger::Paste, detached),
            ("一\r二".into(), PanelTrigger::Paste, detached),
        ] {
            let edit = PanelModeContext {
                command_id: "translate",
                query: &query,
                attachments: &[],
                current_mode: Some(PanelMode::Embedded),
                trigger,
            };
            assert_eq!(ui.on_panel_mode_request(&edit), expected);
        }
    }

    #[test]
    fn editing_discards_the_old_result_and_cancels_the_request_before_debounce() {
        let ctx = egui::Context::default();
        let (task, sender) = RpcTask::channel("old".into(), ctx);
        let mut ui = TranslationUi {
            source: "original".into(),
            state: Status::Ready("old translation".into()),
            task: Some(task),
            ..TranslationUi::default()
        };
        let before = Instant::now();
        ui.set_source("updated");
        assert!(sender.is_cancelled());
        assert_eq!(ui.output("original"), None);
        assert_eq!(ui.output("updated"), None);
        assert!(matches!(ui.state, Status::Waiting(deadline) if deadline >= before + EDIT_DELAY));
    }

    #[test]
    fn a0_late_translation_cannot_replace_new_input_after_detach() {
        let ctx = egui::Context::default();
        let (task, old) = RpcTask::channel("old".into(), ctx.clone());
        let mut ui = TranslationUi {
            source: "old".into(),
            state: Status::Running,
            task: Some(task),
            ..TranslationUi::default()
        };
        ui.set_viewport(ViewportId::from_hash_of("detached"));
        ui.set_source("new");
        assert!(old.is_cancelled());
        let (current, sender) = RpcTask::channel("new".into(), ctx.clone());
        ui.task = Some(current);
        ui.state = Status::Running;
        let submit = |_: &str, _, _| panic!("unexpected request");
        let backend = PluginBackend::new(&submit);
        old.send(RpcEvent::Success(json!({"translation":"stale"})));
        ui.tick(&backend, &ctx, true);
        assert_eq!(ui.output("new"), None);
        sender.send(RpcEvent::Success(json!({"translation":"fresh"})));
        ui.tick(&backend, &ctx, true);
        assert_eq!(ui.output("new"), Some(Ok("fresh")));
    }

    #[test]
    fn fresh_results_are_kept_when_retargeting_a_running_translation() {
        let ctx = egui::Context::default();
        let (task, sender) = RpcTask::channel("current".into(), ctx.clone());
        let mut ui = TranslationUi {
            source: "current".into(),
            state: Status::Running,
            task: Some(task),
            ..TranslationUi::default()
        };
        let submit = |_: &str, _, _| panic!("the current request should be reused");
        let backend = PluginBackend::new(&submit);
        ui.set_viewport(ViewportId::from_hash_of("detached"));
        assert!(!TaskSender::is_cancelled(&sender));
        sender.send(RpcEvent::Success(
            json!({"translation": "current translation"}),
        ));
        ui.tick(&backend, &ctx, true);
        assert_eq!(ui.output("current"), Some(Ok("current translation")));
    }

    #[test]
    fn header_controls_align_on_the_same_horizontal_centerline() {
        let ctx = egui::Context::default();
        let mut plugin = TranslationUi {
            source: "hello".into(),
            options: Options {
                target: "auto".into(),
                service: "bing".into(),
            },
            services: vec![
                Choice {
                    value: "bing".into(),
                    label: "Bing".into(),
                },
                Choice {
                    value: "baidu".into(),
                    label: "Baidu".into(),
                },
            ],
            service_revision: Some(1),
            state: Status::Ready("你好".into()),
            ..TranslationUi::default()
        };

        let call = |_: &str, _: serde_json::Value, _: egui::Context| {
            Err("unused".to_owned())
        };
        let act = |_: aurix_plugin_sdk::panel::PanelAction, _: egui::Context| {
            Err("unused".to_owned())
        };

        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(520.0, 260.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    aurix_plugin_sdk::theme::apply_panel_style(ui);
                    let mut host = HostContext {
                        backend: PluginBackend::new(&call),
                        panel_action: &act,
                        ctx,
                        panel_id: "translation-test",
                        window: None,
                        worker_revision: 1,
                        enabled: true,
                        committed_input: true,
                        submit_pressed: false,
                        can_detach: false,
                        can_reattach: false,
                        read_clipboard: || Err("unused".into()),
                    };
                    let _ = plugin.draw(ui, PanelMode::Embedded, &mut host);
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

        let mut all_rects = Vec::new();
        for clipped in &output.shapes {
            collect_rects(&clipped.shape, &mut all_rects);
        }
        let header_rects: Vec<egui::Rect> = all_rects
            .iter()
            .copied()
            .filter(|rect| {
                rect.top() < 30.0 && (26.0..=CONTROL_HEIGHT).contains(&rect.height())
                    && rect.width() < 300.0
            })
            .collect();
        assert_eq!(
            header_rects.len(),
            3,
            "expected pills, combo, and copy rects: {header_rects:?}\nall={all_rects:?}"
        );
        let baseline = header_rects[0].center().y;
        for rect in &header_rects {
            assert!(
                (rect.center().y - baseline).abs() < 0.5,
                "header control misaligned: rect={rect:?}, baseline={baseline}, all={header_rects:?}"
            );
        }
    }

    #[test]
    fn detached_translation_renders_toolbar_editor_and_output() {
        let ctx = egui::Context::default();
        let mut plugin = TranslationUi {
            source: "hello".into(),
            editor_source: "hello".into(),
            services: vec![Choice {
                value: "volcengine".into(),
                label: "火山引擎".into(),
            }],
            service_revision: Some(1),
            state: Status::Ready("你好".into()),
            ..TranslationUi::default()
        };
        let call = |_: &str, _: serde_json::Value, _: egui::Context| Err("unused".to_owned());
        let act = |_: aurix_plugin_sdk::panel::PanelAction, _: egui::Context| Err("unused".to_owned());
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(688.0, 380.0),
                )),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE)
                    .show(ctx, |ui| {
                        aurix_plugin_sdk::theme::apply_panel_style(ui);
                        let mut host = HostContext {
                            backend: PluginBackend::new(&call),
                            panel_action: &act,
                            ctx,
                            panel_id: "translation-detached-test",
                            window: None,
                            worker_revision: 1,
                            enabled: true,
                            committed_input: true,
                            submit_pressed: false,
                            can_detach: false,
                            can_reattach: true,
                            read_clipboard: || Err("unused".into()),
                        };
                        assert!(
                            plugin.draw(ui, PanelMode::Detached, &mut host) == UiDirective::None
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
        for clipped in &output.shapes {
            collect_rects(&clipped.shape, &mut rects);
        }
        let cards: Vec<egui::Rect> = rects
            .into_iter()
            .filter(|rect| (280.0..400.0).contains(&rect.width()) && rect.height() > 300.0)
            .collect();
        assert_eq!(cards.len(), 2, "expected two side-by-side cards: {cards:?}");
        assert!((cards[0].top() - cards[1].top()).abs() < 0.5);
        assert!((cards[0].bottom() - cards[1].bottom()).abs() < 0.5);
        assert!(cards[0].right() < cards[1].left());
        assert!(cards[1].right() <= 688.5, "right overflow: {:?}", cards[1]);
        for rect in &cards {
            assert!(
                rect.bottom() <= 380.5,
                "detached translation card overflowed vertically: {rect:?}"
            );
        }
        assert_eq!(plugin.window_size(), aurix_plugin_sdk::DEFAULT_WINDOW_SIZE);
    }
}
