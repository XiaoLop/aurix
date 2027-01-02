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

#[derive(Default)]
struct ModeProbe {
    query: String,
    triggers: Arc<Mutex<Vec<PanelTrigger>>>,
}

impl PluginUi for ModeProbe {
    fn on_open(&mut self, launch: LaunchContext, _: &mut HostContext<'_>) {
        self.query = launch.input;
    }

    fn on_input_changed(&mut self, query: &str, _: &[sdk::Attachment], _: &mut HostContext<'_>) {
        self.query = query.into();
    }

    fn preferred_panel_mode(&self) -> PanelMode {
        PanelMode::Detached
    }

    fn on_panel_mode_request(&self, input: &PanelModeContext<'_>) -> Option<PanelMode> {
        assert_eq!(input.command_id, "translate");
        assert_eq!(
            input.query, self.query,
            "the plugin must receive the edit first"
        );
        self.triggers.lock().unwrap().push(input.trigger);
        if input.trigger == PanelTrigger::Submit {
            assert_eq!(input.current_mode, None);
            return (input.query == "start").then_some(PanelMode::Embedded);
        }
        assert_eq!(input.current_mode, Some(PanelMode::Embedded));
        if input.trigger == PanelTrigger::AttachmentChanged {
            assert_eq!(input.source_text(), "clip");
            return Some(PanelMode::Detached);
        }
        None
    }

    fn editor_text(&self) -> Option<&str> {
        Some(&self.query)
    }

    fn draw(&mut self, _: &mut Ui, _: PanelMode, _: &mut HostContext<'_>) -> UiDirective {
        UiDirective::None
    }
}

#[test]
fn panel_requests_respect_fixed_modes_and_legacy_fallback() {
    let ctx = Context::default();
    let registry = Registry::load(&crate::plugins::resource_root().unwrap().join("plugins")).0;
    for (display, query, expected) in [
        (FrontendMode::Embedded, "fallback", PanelMode::Embedded),
        (FrontendMode::Detached, "start", PanelMode::Detached),
        (
            FrontendMode::EmbeddedOrDetached,
            "fallback",
            PanelMode::Detached,
        ),
        (
            FrontendMode::EmbeddedOrDetached,
            "start",
            PanelMode::Embedded,
        ),
    ] {
        let probe = ModeProbe::default();
        let triggers = probe.triggers.clone();
        let target = CommandTarget {
            id: registry.command_id("translation", "translate"),
            input: query.into(),
            params: json!({}),
            attachments: vec![],
            window: None,
        };
        let mut session = Session::new(target, display, Box::new(probe), 0);
        session.open(&registry, &ctx);
        assert_eq!(session.initial_mode(), expected);
        assert_eq!(
            triggers.lock().unwrap().len(),
            usize::from(display == FrontendMode::EmbeddedOrDetached)
        );
    }
}

#[test]
fn panel_requests_only_run_for_committed_changes_and_preserve_the_session() {
    use super::super::{Palette, tests::frame};

    let ctx = Context::default();
    let registry = Registry::load(&crate::plugins::resource_root().unwrap().join("plugins")).0;
    let mut palette = Palette::default();
    let probe = ModeProbe::default();
    let triggers = probe.triggers.clone();
    let target = CommandTarget {
        id: registry.command_id("translation", "translate"),
        input: "start".into(),
        params: json!({}),
        attachments: vec![],
        window: None,
    };
    let mut session = Session::new(target, FrontendMode::EmbeddedOrDetached, Box::new(probe), 0);
    let id = session.id.clone();
    session.open(&registry, &ctx);
    assert_eq!(session.initial_mode(), PanelMode::Embedded);
    palette.commands.embedded = Some(session);
    palette.commands.restore_editor(&mut palette.query);
    frame(&ctx, &mut palette, &registry, egui::RawInput::default());
    for event in [
        egui::Event::Text("a".into()),
        egui::Event::Paste("b\nc".into()),
    ] {
        let input = egui::RawInput {
            events: vec![event],
            ..Default::default()
        };
        frame(&ctx, &mut palette, &registry, input);
    }
    assert!(palette.query.contains("b\nc"));
    palette.set_attachment(&ctx, Attachment::Text("clip".into()));
    frame(&ctx, &mut palette, &registry, egui::RawInput::default());
    assert!(palette.commands.embedded.is_none());
    let entry = &palette.commands.detached[0];
    entry.with_open(|session| assert_eq!(session.id, id));

    let registry = Arc::new(RwLock::new(registry));
    palette.finish_command(&registry.read().unwrap(), &ctx);
    finish_detached_slot(
        &mut palette.commands.detached[0].slot.lock().unwrap(),
        UiDirective::Reattach,
        true,
        &registry,
        &ctx,
        &|| {},
    );
    assert!(palette.show_plugin_windows(&ctx, &registry, &|| {}).0);
    palette.set_window_context(Some(WindowContext::new("other".into(), None, None)));
    frame(
        &ctx,
        &mut palette,
        &registry.read().unwrap(),
        egui::RawInput::default(),
    );
    assert_eq!(palette.commands.embedded.as_ref().unwrap().id, id);
    assert!(palette.query.contains("b\nc"));
    assert_eq!(
        *triggers.lock().unwrap(),
        [
            PanelTrigger::Submit,
            PanelTrigger::InputChanged,
            PanelTrigger::Paste,
            PanelTrigger::AttachmentChanged,
        ]
    );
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
    let mut text = String::new();
    assert!(commands.restore_editor(&mut text));
    assert_eq!(text, "hello");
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
fn detached_viewport_shows_and_focuses_only_after_placement() {
    let ctx = Context::default();
    let (registry, errors) =
        Registry::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("plugins"));
    assert!(errors.is_empty(), "{errors:?}");
    let registry = Arc::new(RwLock::new(registry));
    let mut commands = Commands::default();
    let id = registry.read().unwrap().command_id("qrcode", "generate");
    assert!(matches!(
        commands.start(
            &registry.read().unwrap(),
            id,
            "https://example.com".into(),
            json!({}),
            &ctx
        ),
        Some(PanelMode::Detached)
    ));
    let entry = commands.detached.remove(0);
    let entry = &entry;
    let viewport = entry.viewport;
    let title = entry.title.clone();
    let size = entry.window_size;
    let native_title = format!("AURIX panel {:016x}", viewport.0.value());
    let run_frame = || {
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            },
            |ctx| {
                draw_detached_viewport(
                    ctx,
                    ViewportClass::Deferred,
                    viewport,
                    &title,
                    size,
                    false,
                    &native_title,
                    &entry.slot,
                    &registry,
                    &|| {},
                );
            },
        );
        output.viewport_output[&ViewportId::ROOT].commands.clone()
    };

    // Before placement completes (no matching HWND in headless tests), stay hidden.
    let before = run_frame();
    assert!(!before.iter().any(|cmd| matches!(
        cmd,
        ViewportCommand::Visible(true) | ViewportCommand::Minimized(false) | ViewportCommand::Focus
    )));
    entry.with_open(|session| assert!(session.focus_on_open));

    // Once placed, reveal, restore, and focus exactly once.
    if let DetachedSlot::Open(session) = &mut *entry.slot.lock().unwrap() {
        session.placed = true;
    }
    let revealed = run_frame();
    assert!(
        revealed
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Visible(true)))
    );
    assert!(
        revealed
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Minimized(false)))
    );
    assert!(
        revealed
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Focus))
    );
    entry.with_open(|session| assert!(!session.focus_on_open));

    // Subsequent frames must not re-show or steal focus.
    let steady = run_frame();
    assert!(!steady.iter().any(|cmd| matches!(
        cmd,
        ViewportCommand::Visible(true) | ViewportCommand::Minimized(false) | ViewportCommand::Focus
    )));

    // If reattach is rejected because the launcher got a new draft, preserve `placed`
    // and queue another reveal + focus on the next frame.
    if let DetachedSlot::Open(session) = &mut *entry.slot.lock().unwrap() {
        session.display = FrontendMode::EmbeddedOrDetached;
    }
    finish_detached_slot(
        &mut entry.slot.lock().unwrap(),
        UiDirective::Reattach,
        true,
        &registry,
        &ctx,
        &|| {},
    );
    let mut reattached = false;
    let mut close_palette = false;
    assert!(!commands.consume_finished_detached(entry, false, &mut reattached, &mut close_palette));
    assert!(!reattached);
    entry.with_open(|session| {
        assert!(session.placed);
        assert!(session.focus_on_open);
    });
    let reshown = run_frame();
    assert!(
        reshown
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::Visible(true)))
    );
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
