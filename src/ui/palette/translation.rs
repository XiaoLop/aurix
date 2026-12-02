use std::{
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
        mpsc::TryRecvError,
    },
    time::{Duration, Instant},
};

use eframe::egui::{self, Context, Ui};

use crate::plugins::{
    Registry, Task, TaskEvent,
    panel::{Choice, PanelAction},
};

use super::{CORAL, ISLAND_SURFACE, MINT, MUTED, RIM_SOFT, TEXT, plugin_panel::draw_select};

const EDIT_DELAY: Duration = Duration::from_millis(500);
pub(super) const HEIGHT: f32 = 196.0;
static NEXT_PANEL: AtomicU64 = AtomicU64::new(1);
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

#[derive(Default)]
pub(in crate::ui) struct Translation {
    session: Option<Session>,
    task: Option<Task>,
    options: Options,
    services: Vec<Choice>,
}

struct Session {
    id: String,
    source: String,
    status: Status,
}

struct Options {
    target: String,
    service: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            target: "auto".into(),
            service: String::new(),
        }
    }
}

enum Status {
    Waiting(Instant),
    Running,
    Ready(String),
    Error(String),
}

impl Translation {
    pub(in crate::ui) fn is_open(&self) -> bool {
        self.session.is_some()
    }

    pub(super) fn is_ready(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| matches!(session.status, Status::Ready(_)))
    }

    pub(in crate::ui) fn open(&mut self, source: String) {
        self.close();
        self.session = Some(Session {
            id: format!("translation-{}", NEXT_PANEL.fetch_add(1, Ordering::Relaxed)),
            source,
            status: Status::Waiting(Instant::now()),
        });
    }

    pub(in crate::ui) fn close(&mut self) {
        self.session = None;
        if let Some(task) = &self.task {
            task.cancel();
        }
    }

    pub(in crate::ui) fn is_pending(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| matches!(session.status, Status::Waiting(_) | Status::Running))
    }

    pub(in crate::ui) fn output(&self, source: &str) -> Option<Result<&str, &str>> {
        let session = self
            .session
            .as_ref()
            .filter(|session| session.source == source)?;
        match &session.status {
            Status::Ready(text) => Some(Ok(text)),
            Status::Error(error) => Some(Err(error)),
            Status::Waiting(_) | Status::Running => None,
        }
    }

    pub(super) fn sync_services(&mut self, registry: &Registry) {
        let configured = registry.translation_services();
        let matches_current = self.services.len() == configured.len()
            && self
                .services
                .iter()
                .zip(configured)
                .all(|(choice, service)| choice.value == service.id());
        if !matches_current {
            self.services = configured
                .iter()
                .map(|service| Choice {
                    value: service.id().into(),
                    label: service.label().into(),
                })
                .collect();
        }
        let previous = self.options.service.clone();
        if self.services.is_empty() {
            self.options.service.clear();
        } else if !self
            .services
            .iter()
            .any(|choice| choice.value == self.options.service)
        {
            self.options.service.clone_from(&self.services[0].value);
        }
        if previous != self.options.service
            && !previous.is_empty()
            && let Some(session) = &mut self.session
            && !matches!(session.status, Status::Waiting(_))
        {
            session.status = Status::Waiting(Instant::now());
            if let Some(task) = &self.task {
                task.cancel();
            }
        }
    }

    pub(in crate::ui) fn update(
        &mut self,
        source: Option<&str>,
        registry: &Registry,
        ctx: &Context,
    ) {
        self.sync_services(registry);
        let now = Instant::now();
        if let Some(source) = source
            && let Some(session) = &mut self.session
            && source != session.source
        {
            session.source = source.to_owned();
            session.status = Status::Waiting(now + EDIT_DELAY);
            if let Some(task) = &self.task {
                task.cancel();
            }
        }
        self.poll();

        let Some(session) = &mut self.session else {
            return;
        };
        if source.is_none() || self.task.is_some() {
            return;
        }
        let Status::Waiting(deadline) = session.status else {
            return;
        };
        if deadline > now {
            ctx.request_repaint_after(deadline - now);
            return;
        }
        if self.services.is_empty() {
            session.status = Status::Error(
                "未配置翻译服务密钥，请在设置与工具中心或 .env 中配置。".into(),
            );
            return;
        }
        let command = registry
            .matching(&session.source, &[], None)
            .into_iter()
            .find(|command| command.id.is_translation());
        let Some(command) = command else {
            session.status = Status::Error("请输入要翻译的文字。".into());
            return;
        };
        let action = PanelAction {
            panel_id: session.id.clone(),
            action_id: "translate".into(),
            fields: [
                ("target".into(), self.options.target.clone()),
                ("service".into(), self.options.service.clone()),
            ]
            .into(),
        };
        match registry.act(
            command.id,
            session.source.clone(),
            Vec::new(),
            None,
            action,
            ctx.clone(),
        ) {
            Ok(task) => {
                self.task = Some(task);
                session.status = Status::Running;
            }
            Err(error) => session.status = Status::Error(error),
        }
    }

    fn poll(&mut self) {
        let Some(task) = &self.task else {
            return;
        };
        let status = loop {
            match task.events.try_recv() {
                Ok(TaskEvent::Progress(_) | TaskEvent::View(_)) => continue,
                Ok(TaskEvent::Result(text)) => break Status::Ready(text),
                Ok(TaskEvent::Error(error)) => break Status::Error(error),
                Ok(TaskEvent::Cancelled) | Err(TryRecvError::Disconnected) => {
                    break Status::Error("翻译已中断，请修改原文后重试。".into());
                }
                Err(TryRecvError::Empty) => return,
            }
        };
        self.task = None;
        if let Some(session) = &mut self.session
            && matches!(session.status, Status::Running)
        {
            session.status = status;
        }
    }

    fn options_changed(&mut self, ctx: &Context) {
        if let Some(session) = &mut self.session {
            session.status = Status::Waiting(Instant::now());
        }
        if let Some(task) = &self.task {
            task.cancel();
        }
        ctx.request_repaint();
    }

    pub(in crate::ui) fn draw_options(&mut self, ui: &mut Ui) -> bool {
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
                    ui.label(egui::RichText::new("未配置密钥").color(CORAL));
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
            self.options_changed(ui.ctx());
        }
        changed
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        source: &str,
        can_copy: bool,
        enter: bool,
    ) -> Option<String> {
        self.session.as_ref()?;
        let mut copy = false;
        egui::Frame::NONE
            .fill(ISLAND_SURFACE)
            .stroke(egui::Stroke::new(1.0_f32, RIM_SOFT))
            .corner_radius(14)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(HEIGHT - 28.0);
                ui.add_enabled_ui(can_copy, |ui| self.draw_options(ui));
                ui.add_space(5.0);
                let status = self
                    .session
                    .as_ref()
                    .filter(|session| session.source == source)
                    .map(|session| &session.status);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("译文").strong().color(TEXT));
                    if matches!(status, Some(Status::Ready(_))) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            copy = ui
                                .add_enabled(
                                    can_copy,
                                    egui::Button::new(
                                        egui::RichText::new("复制译文  ↵").color(MINT),
                                    ),
                                )
                                .clicked();
                        });
                    }
                });
                ui.add_space(6.0);
                match status {
                    Some(Status::Ready(text)) | Some(Status::Error(text)) => {
                        let color = if matches!(status, Some(Status::Error(_))) {
                            CORAL
                        } else {
                            TEXT
                        };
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
                    }
                    Some(Status::Running) => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label(egui::RichText::new("正在翻译…").color(MUTED));
                        });
                    }
                    _ => {
                        ui.label(egui::RichText::new("等待输入完成…").color(MUTED));
                    }
                }
            });
        match self.output(source) {
            Some(Ok(text)) if can_copy && (copy || enter) => Some(text.to_owned()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::Action;
    use crate::ui::palette::{
        Palette,
        tests::{frame, key},
    };

    #[test]
    fn editing_debounces_and_enter_only_copies_the_current_translation() {
        let ctx = Context::default();
        let registry = Registry::default();
        let mut palette = Palette {
            query: "Hello".into(),
            ..Default::default()
        };
        palette.translation.open(palette.query.clone());
        palette.translation.session.as_mut().unwrap().status = Status::Ready("你好".into());
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());

        for text in ["!", "!"] {
            let before = Instant::now();
            let action = frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![egui::Event::Text(text.into()), key(egui::Key::Enter)],
                    ..Default::default()
                },
            );
            assert!(action.is_none());
            let session = palette.translation.session.as_ref().unwrap();
            assert_eq!(session.source, palette.query);
            assert!(matches!(session.status, Status::Waiting(deadline)
                if deadline >= before + EDIT_DELAY && deadline <= Instant::now() + EDIT_DELAY));
            assert!(palette.translation.task.is_none());
        }
        assert_eq!(palette.query, "Hello!!");
        palette.translation.session.as_mut().unwrap().status = Status::Ready("你好！！".into());

        let action = frame(
            &ctx,
            &mut palette,
            &registry,
            egui::RawInput {
                events: vec![key(egui::Key::Enter)],
                ..Default::default()
            },
        );
        assert!(matches!(action, Some(Action::CopyCommandResult(text)) if text == "你好！！"));
        assert!(palette.query.is_empty());
        assert!(!palette.translation.is_open());
    }

    #[test]
    fn manually_clearing_the_source_exits_translation_without_copying() {
        let ctx = Context::default();
        let registry = Registry::default();
        let mut palette = Palette {
            query: "x".into(),
            ..Default::default()
        };
        palette.translation.open(palette.query.clone());
        palette.translation.session.as_mut().unwrap().status = Status::Ready("旧译文".into());
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());

        assert!(
            frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![key(egui::Key::Home), key(egui::Key::Delete)],
                    ..Default::default()
                },
            )
            .is_none()
        );
        assert!(palette.query.is_empty());
        assert!(!palette.translation.is_open());
    }

    #[test]
    fn ime_preedit_does_not_schedule_translation_or_copy() {
        let ctx = Context::default();
        let registry = Registry::default();
        let mut palette = Palette {
            query: "x".into(),
            ..Default::default()
        };
        palette.translation.open(palette.query.clone());
        palette.translation.session.as_mut().unwrap().status = Status::Ready("旧译文".into());
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());

        for ime in [
            egui::ImeEvent::Enabled,
            egui::ImeEvent::Preedit("zhong".into()),
            egui::ImeEvent::Commit("中".into()),
        ] {
            let action = frame(
                &ctx,
                &mut palette,
                &registry,
                egui::RawInput {
                    events: vec![egui::Event::Ime(ime), key(egui::Key::Enter)],
                    ..Default::default()
                },
            );
            assert!(action.is_none());
            assert_eq!(palette.translation.session.as_ref().unwrap().source, "x");
        }

        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        let session = palette.translation.session.as_mut().unwrap();
        assert_eq!(session.source, "x中");
        assert!(matches!(session.status, Status::Waiting(_)));
        session.status = Status::Waiting(Instant::now());
        frame(&ctx, &mut palette, &registry, egui::RawInput::default());
        assert!(matches!(
            palette.translation.session.as_ref().unwrap().status,
            Status::Error(_)
        ));
    }

    #[test]
    #[ignore = "requires the Python runtime described in README"]
    fn changing_translation_options_replaces_the_result_and_updates_the_next_action() {
        use crate::plugins::TestPluginFiles;
        use std::fs;

        let fixture = TestPluginFiles::for_test();
        let root = fixture.path().join("plugins");
        let directory = root.join("translation");
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join("plugin.json"),
            include_str!("../../../plugins/translation/plugin.json"),
        )
        .unwrap();
        fs::write(
            directory.join("main.py"),
            r#"
def on_action(command_id, attachments, query, action, reporter):
    fields = action["fields"]
    return f"{command_id}:{action['actionId']}:{fields['service']}:{fields['target']}:{query}"
"#,
        )
        .unwrap();
        let (mut registry, diagnostics) = Registry::load(&root);
        assert!(diagnostics.is_empty());
        registry.set_translation_services(vec![
            crate::plugins::TranslationService::Volcengine,
            crate::plugins::TranslationService::Azure,
        ]);
        let ctx = Context::default();
        let mut translation = Translation::default();
        let wait_for_result = |translation: &mut Translation, source: &str| {
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                translation.update(Some(source), &registry, &ctx);
                if let Some(result) = translation.output(source) {
                    return result.unwrap().to_owned();
                }
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        translation.open("Hello".into());
        assert_eq!(
            wait_for_result(&mut translation, "Hello"),
            "translate:translate:volcengine:auto:Hello"
        );

        translation.options.target = "ja".into();
        translation.options_changed(&ctx);
        assert!(translation.output("Hello").is_none());
        assert_eq!(
            wait_for_result(&mut translation, "Hello"),
            "translate:translate:volcengine:ja:Hello"
        );

        translation.options.service = "azure".into();
        translation.options_changed(&ctx);
        assert!(translation.output("Hello").is_none());
        assert_eq!(
            wait_for_result(&mut translation, "Hello"),
            "translate:translate:azure:ja:Hello"
        );
        translation.open("Next".into());
        assert_eq!(
            wait_for_result(&mut translation, "Next"),
            "translate:translate:azure:ja:Next"
        );
    }

    #[test]
    fn service_selector_lists_only_providers_with_configured_keys() {
        use crate::plugins::TranslationService;

        let ctx = Context::default();
        let mut registry = Registry::default();
        let mut translation = Translation::default();

        translation.open("Hello".into());
        translation.update(Some("Hello"), &registry, &ctx);
        assert!(translation.services.is_empty());
        assert!(translation.options.service.is_empty());
        assert!(matches!(
            translation.output("Hello"),
            Some(Err(message)) if message.contains("未配置翻译服务密钥")
        ));

        registry.set_translation_services(vec![TranslationService::Azure]);
        translation.open("Hello".into());
        translation.update(Some("Hello"), &registry, &ctx);
        assert_eq!(
            translation
                .services
                .iter()
                .map(|choice| choice.value.as_str())
                .collect::<Vec<_>>(),
            ["azure"]
        );
        assert_eq!(translation.options.service, "azure");

        registry.set_translation_services(vec![
            TranslationService::Volcengine,
            TranslationService::Azure,
        ]);
        translation.sync_services(&registry);
        assert_eq!(
            translation
                .services
                .iter()
                .map(|choice| choice.value.as_str())
                .collect::<Vec<_>>(),
            ["volcengine", "azure"]
        );
        assert_eq!(translation.options.service, "azure");

        registry.set_translation_services(vec![TranslationService::Volcengine]);
        translation.sync_services(&registry);
        assert_eq!(
            translation
                .services
                .iter()
                .map(|choice| choice.value.as_str())
                .collect::<Vec<_>>(),
            ["volcengine"]
        );
        assert_eq!(translation.options.service, "volcengine");
    }
}
