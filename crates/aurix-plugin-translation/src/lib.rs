use aurix_plugin_sdk::{
    Attachment, HostContext, LaunchContext, PanelMode, PluginBackend, PluginUi, QueryEditor,
    RpcEvent, RpcTask, UiDirective,
    egui::{self, Ui, ViewportId},
    panel::Choice,
    serde_json::{self, json},
    theme::{CORAL, MINT, MUTED, TEXT, card, draw_select, status},
};
use std::{
    sync::{LazyLock, Mutex, mpsc::TryRecvError},
    time::{Duration, Instant},
};

const EDIT_DELAY: Duration = Duration::from_millis(500);
const HEIGHT: f32 = 196.0;
static OPTIONS: Mutex<Option<Options>> = Mutex::new(None);
static TARGETS: LazyLock<[Choice; 5]> = LazyLock::new(|| {
    [
        ("auto", "自动"),
        ("zh", "简体中文"),
        ("en", "英语"),
        ("ja", "日语"),
        ("ko", "韩语"),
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
                "未配置翻译服务密钥，请在设置与工具中心或 .env 中配置。".into()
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

    pub fn draw_options(&mut self, ui: &mut Ui) -> bool {
        let changed = ui
            .horizontal_wrapped(|ui| {
                let target = draw_select(
                    ui,
                    "translation-target",
                    "目标语种",
                    &mut self.options.target,
                    &*TARGETS,
                );
                let service = if self.services.is_empty() {
                    ui.label(egui::RichText::new("翻译服务").color(MUTED));
                    if self.services_task.is_some() {
                        status(ui, "正在检查…", MUTED);
                    } else {
                        status(ui, "未配置密钥", CORAL);
                    }
                    false
                } else {
                    draw_select(
                        ui,
                        "translation-service",
                        "翻译服务",
                        &mut self.options.service,
                        &self.services,
                    )
                };
                target || service
            })
            .inner;
        if changed {
            *OPTIONS.lock().unwrap() = Some(self.options.clone());
            self.schedule(Duration::ZERO);
            ui.ctx().request_repaint();
        }
        changed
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

    fn detached_input(&mut self, ui: &mut Ui) -> (bool, bool) {
        let editor = ui.id().with("source");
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
        ui.add(
            egui::TextEdit::multiline(&mut self.editor_source)
                .id(editor)
                .hint_text("输入原文…")
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        );
        let changed = !self.composing && self.source != self.editor_source;
        if changed {
            self.source.clone_from(&self.editor_source);
            self.schedule(EDIT_DELAY);
        }
        if ime && !self.composing {
            ui.ctx().request_repaint();
        }
        (!ime, enter && !changed)
    }
}

impl PluginUi for TranslationUi {
    fn on_open(&mut self, launch: LaunchContext, _: &mut HostContext<'_>) {
        self.source = launch.query;
        self.editor_source.clone_from(&self.source);
    }

    fn on_input_changed(&mut self, query: &str, _: &[Attachment], _: &mut HostContext<'_>) {
        self.set_source(query);
    }

    fn draw(&mut self, ui: &mut Ui, mode: PanelMode, host: &mut HostContext<'_>) -> UiDirective {
        let (committed, enter) = if mode == PanelMode::Detached {
            self.detached_input(ui)
        } else {
            (host.committed_input, host.submit_pressed)
        };
        if mode == PanelMode::Embedded && committed && self.source.trim().is_empty() {
            return UiDirective::ClosePanel;
        }
        if host.enabled {
            self.sync_services(&host.backend, host.worker_revision, host.ctx);
        }
        let mut directive = UiDirective::None;
        card().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.set_min_height(HEIGHT - 28.0);
            ui.horizontal_wrapped(|ui| {
                self.draw_options(ui);
                if host.can_detach && ui.small_button("在新窗口打开").clicked() {
                    directive = UiDirective::Detach;
                }
                if host.can_reattach && ui.small_button("返回命令面板").clicked() {
                    directive = UiDirective::Reattach;
                }
                if ui.small_button("关闭").clicked() {
                    directive = UiDirective::ClosePanel;
                }
            });
            self.tick(
                &host.backend,
                host.ctx,
                committed && host.enabled && directive == UiDirective::None,
            );
            ui.add_space(5.0);
            let mut copy = false;
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("译文").strong().color(TEXT));
                if self.can_submit() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        copy = ui
                            .add_enabled(
                                committed,
                                egui::Button::new(egui::RichText::new("复制译文  ↵").color(MINT)),
                            )
                            .clicked();
                    });
                }
            });
            ui.add_space(6.0);
            match &self.state {
                Status::Ready(text) | Status::Error(text) => {
                    let ready = self.can_submit();
                    let color = if ready { TEXT } else { CORAL };
                    egui::ScrollArea::vertical()
                        .id_salt("translation-output")
                        .max_height(103.0)
                        .show(ui, |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(text).color(color))
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    if directive == UiDirective::None && ready && committed && (copy || enter) {
                        directive = UiDirective::CopyAndClose(text.clone());
                    }
                }
                Status::Running => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        status(ui, "正在翻译…", MUTED);
                    });
                }
                Status::Waiting(_) => status(ui, "等待输入完成…", MUTED),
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
    use aurix_plugin_sdk::TaskSender;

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
}
