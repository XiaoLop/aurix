use std::sync::{Arc, Mutex, atomic::Ordering};

use super::*;
use aurix_plugin_sdk::RpcTask;

struct Probe {
    lifecycle: Arc<Mutex<Vec<&'static str>>>,
    task: Option<RpcTask>,
    directive: Arc<Mutex<UiDirective>>,
}

impl PluginUi for Probe {
    fn on_open(&mut self, launch: LaunchContext, _: &mut HostContext<'_>) {
        assert_eq!(launch.query, "original");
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
fn moving_a_session_preserves_identity_and_only_closing_cancels_its_task() {
    let ctx = Context::default();
    ctx.set_embed_viewports(true);
    let registry = Registry::default();
    let lifecycle = Arc::new(Mutex::new(Vec::new()));
    let directive = Arc::new(Mutex::new(UiDirective::None));
    let (task, sender) = RpcTask::channel("initial".into(), ctx.clone());
    let cancellation = sender.cancellation();
    let mut session = Session::new(
        CommandTarget {
            id: registry.command_id("probe", "run"),
            query: "original".into(),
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
    session.open(&registry, &ctx);
    let mut commands = Commands {
        embedded: Some(session),
        ..Commands::default()
    };
    commands.input_changed(&registry, &ctx, "new query");
    commands.input_changed(&registry, &ctx, "new query");
    let draw_embedded = |commands: &mut Commands| {
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                commands.draw_task(ui, &registry, FrameInput::ACTIVE)
            });
        });
    };
    *directive.lock().unwrap() = UiDirective::Detach;
    draw_embedded(&mut commands);
    assert!(commands.embedded.is_none());
    assert_eq!(commands.detached[0].id, id);
    assert!(!cancellation.load(Ordering::Relaxed));
    *directive.lock().unwrap() = UiDirective::Reattach;
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        commands.show_windows(ctx, &registry);
    });
    assert_eq!(commands.embedded.as_ref().unwrap().id, id);
    assert!(commands.detached.is_empty());
    assert_eq!(*lifecycle.lock().unwrap(), ["open", "input"]);
    assert!(!cancellation.load(Ordering::Relaxed));
    *directive.lock().unwrap() = UiDirective::ClosePanel;
    draw_embedded(&mut commands);
    assert_eq!(*lifecycle.lock().unwrap(), ["open", "input", "close"]);
    assert!(cancellation.load(Ordering::Relaxed));
}
