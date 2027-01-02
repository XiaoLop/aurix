use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicBool, Ordering},
};

use super::*;
use aurix_plugin_sdk::RpcTask;

struct Probe {
    lifecycle: Arc<Mutex<Vec<&'static str>>>,
    task: Option<RpcTask>,
    directive: Arc<Mutex<UiDirective>>,
}

impl PluginUi for Probe {
    fn on_open(&mut self, launch: LaunchContext, _: &mut HostContext<'_>) {
        assert_eq!(launch.input, "original");
        assert_eq!(launch.params, json!({"mode": "encode"}));
        assert!(self.task.is_some());
        self.lifecycle.lock().unwrap().push("open");
    }

    fn draw(&mut self, _: &mut Ui, _: PanelMode, _: &mut HostContext<'_>) -> UiDirective {
        std::mem::take(&mut *self.directive.lock().unwrap())
    }

    fn on_input_changed(&mut self, query: &str, _: &[sdk::Attachment], _: &mut HostContext<'_>) {
        assert_eq!(query, "new query");
        self.lifecycle.lock().unwrap().push("input");
    }

    fn set_viewport(&mut self, viewport: ViewportId) {
        if let Some(task) = &self.task {
            task.set_viewport(viewport);
        }
    }

    fn on_close(&mut self, _: &mut HostContext<'_>) {
        self.lifecycle.lock().unwrap().push("close");
    }
}

#[test]
fn detached_commands_open_with_their_original_input() {
    let ctx = Context::default();
    ctx.set_embed_viewports(true);
    let (registry, errors) =
        Registry::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins"));
    assert!(errors.is_empty(), "{errors:?}");
    let registry = Arc::new(RwLock::new(registry));

    let mut commands = Commands::default();
    let id = registry.read().unwrap().command_id("qrcode", "generate");
    assert!(
        commands
            .start(
                &registry.read().unwrap(),
                id,
                "hello".into(),
                Value::Null,
                &ctx
            )
            .is_none()
    );
    assert!(commands.detached.is_empty());
    assert!(matches!(commands.feedback, Some(Feedback::Error(_))));

    for input in ["", "https://example.com", "  生成二维码  ", "/qr hello"] {
        let id = registry.read().unwrap().command_id("qrcode", "generate");
        assert!(matches!(
            commands.start(&registry.read().unwrap(), id, input.into(), json!({}), &ctx),
            Some(PanelMode::Detached)
        ));
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            commands.show_windows(ctx, &registry, true, &|| {});
        });
        commands.detached.last().unwrap().with_open(|qr| {
            assert_eq!(qr.ui.editor_text(), Some(input));
            assert_eq!(qr.ui.can_submit(), !input.is_empty());
        });
    }

    commands.attach(&ctx, Ok(Attachment::Text("https://example.com/clip".into())));
    let qr_clip_id = registry.read().unwrap().command_id("qrcode", "generate-clipboard");
    assert!(matches!(
        commands.start(
            &registry.read().unwrap(),
            qr_clip_id,
            String::new(),
            json!({}),
            &ctx
        ),
        Some(PanelMode::Detached)
    ));
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        commands.show_windows(ctx, &registry, true, &|| {});
    });
    commands.detached.last().unwrap().with_open(|qr_clip| {
        assert_eq!(qr_clip.ui.editor_text(), Some("https://example.com/clip"));
        assert!(qr_clip.ui.can_submit());
    });
    assert!(commands.pop_attachment());

    for (command, input, clipboard) in [
        ("translate", String::new(), None),
        ("translate", "中".repeat(101), None),
        (
            "translate-clipboard",
            "翻译".into(),
            Some("  first\r\nsecond  "),
        ),
    ] {
        if let Some(text) = clipboard {
            commands.attach(&ctx, Ok(Attachment::Text(text.into())));
        }
        let id = registry.read().unwrap().command_id("translation", command);
        assert!(matches!(
            commands.start(
                &registry.read().unwrap(),
                id,
                input.clone(),
                json!({}),
                &ctx
            ),
            Some(PanelMode::Detached)
        ));
        commands.detached.last().unwrap().with_open(|translation| {
            assert_eq!(
                translation.ui.editor_text(),
                Some(clipboard.unwrap_or(&input))
            );
        });
    }
    assert!(commands.pop_attachment());
    let id = registry
        .read()
        .unwrap()
        .command_id("translation", "translate");
    assert!(matches!(
        commands.start(
            &registry.read().unwrap(),
            id,
            "hello".into(),
            json!({}),
            &ctx
        ),
        Some(PanelMode::Embedded)
    ));
    assert_eq!(commands.editor_text(), Some("hello"));
}

#[test]
fn moving_a_session_preserves_identity_and_only_closing_cancels_its_task() {
    let ctx = Context::default();
    ctx.set_embed_viewports(true);
    let registry = Arc::new(RwLock::new(Registry::load(&crate::plugins::resource_root().unwrap().join("plugins")).0));
    let lifecycle = Arc::new(Mutex::new(Vec::new()));
    let directive = Arc::new(Mutex::new(UiDirective::None));
    let (task, sender) = RpcTask::channel("initial".into(), ctx.clone());
    let cancellation = sender.cancellation();
    let mut session = Session::new(
        CommandTarget {
            id: registry.read().unwrap().command_id("qrcode", "generate"),
            input: "original".into(),
            params: json!({"mode": "encode"}),
            attachments: vec![],
            window: None,
        },
        FrontendMode::EmbeddedOrDetached,
        Box::new(Probe {
            lifecycle: lifecycle.clone(),
            directive: directive.clone(),
            task: Some(task),
        }),
        0,
    );
    let id = session.id.clone();
    session.open(&registry.read().unwrap(), &ctx);
    let mut commands = Commands {
        embedded: Some(session),
        ..Commands::default()
    };
    commands.input_changed(&registry.read().unwrap(), &ctx, "new query");
    commands.input_changed(&registry.read().unwrap(), &ctx, "new query");
    let draw_embedded = |commands: &mut Commands| {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                commands.draw_task(ui, &registry.read().unwrap(), FrameInput::ACTIVE)
            });
        });
    };
    *directive.lock().unwrap() = UiDirective::Detach;
    draw_embedded(&mut commands);
    assert!(commands.embedded.is_none());
    commands.detached[0].with_open(|detached| assert_eq!(detached.id, id));
    assert!(!cancellation.load(Ordering::Relaxed));
    let woke = Arc::new(AtomicBool::new(false));
    *directive.lock().unwrap() = UiDirective::Reattach;
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        let wake_flag = Arc::clone(&woke);
        commands.show_windows(ctx, &registry, true, &move || {
            wake_flag.store(true, Ordering::Relaxed);
        });
    });
    assert!(woke.load(Ordering::Relaxed));
    assert_eq!(commands.embedded.as_ref().unwrap().id, id);
    assert!(commands.detached.is_empty());
    assert_eq!(*lifecycle.lock().unwrap(), ["open", "input"]);
    assert!(!cancellation.load(Ordering::Relaxed));
    *directive.lock().unwrap() = UiDirective::ClosePanel;
    draw_embedded(&mut commands);
    assert_eq!(*lifecycle.lock().unwrap(), ["open", "input", "close"]);
    assert!(cancellation.load(Ordering::Relaxed));
}


#[test]
fn only_a_current_empty_success_completes_the_command() {
    let registry = Registry::default();
    let ctx = Context::default();
    for (event, edited, complete) in [
        (TaskEvent::Result(String::new()), false, true),
        (TaskEvent::Result(String::new()), true, false),
        (TaskEvent::Result("value".into()), false, false),
        (TaskEvent::Cancelled, false, false),
        (TaskEvent::Error("failed".into()), false, false),
        (TaskEvent::Error("stale".into()), true, false),
    ] {
        let failed = matches!(&event, TaskEvent::Error(_)) && !edited;
        let cancelled = matches!(&event, TaskEvent::Cancelled) && !edited;
        let (task, sender) = Task::channel("test".into(), ctx.clone());
        let target = CommandTarget {
            id: registry.command_id("probe", "run"),
            input: "original".into(),
            params: json!({}),
            attachments: vec![],
            window: None,
        };
        let mut commands = Commands {
            task: Some(Running { task, target }),
            status: Some(Status::Running("running".into())),
            ..Default::default()
        };
        sender.send(event);
        if edited {
            commands.invalidate_result();
        }
        assert_eq!(commands.poll(&registry, &ctx), complete);
        assert!(!commands.poll(&registry, &ctx));
        assert_eq!(matches!(commands.feedback, Some(Feedback::CommandError(_))), failed);
        assert_eq!(matches!(commands.feedback, Some(Feedback::Info(_))), cancelled);
        if failed || cancelled {
            assert!(!commands.has_panel());
            assert_eq!(commands.task_height(), 0.0);
        }
    }
}

#[test]
fn a2_disable_rejects_queued_results_and_closes_only_target_windows() {
    let ctx = Context::default();
    let (mut registry, _) =
        Registry::load(&crate::plugins::resource_root().unwrap().join("plugins"));
    let mut commands = Commands::default();
    assert!(commands.open_tool(&registry, "qrcode/generate", &ctx));
    let (task, sender) = Task::channel("late".into(), ctx.clone());
    commands.task = Some(Running {
        task,
        target: CommandTarget {
            id: registry.command_id("translation", "translate"),
            input: String::new(),
            params: json!({}),
            attachments: vec![],
            window: None,
        },
    });
    sender.send(TaskEvent::Result("stale".into()));
    registry.set_enabled("translation",false);
    commands.sync_plugins(&registry,&ctx);
    assert!(sender.is_cancelled());
    assert!(!commands.poll(&registry,&ctx));
    assert!(commands.status.is_none());
    assert_eq!(commands.detached.len(),1);
    registry.set_enabled("qrcode",false);
    commands.sync_plugins(&registry,&ctx);
    assert!(commands.detached.is_empty());
    assert!(!commands.open_tool(&registry,"qrcode/generate",&ctx));
}
