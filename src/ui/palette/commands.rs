use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicU64, Ordering},
};

use aurix_plugin_sdk::{
    self as sdk, HostContext, LaunchContext, PanelMode, PanelModeContext, PanelTrigger,
    PluginBackend, PluginUi, QueryEditor, UiDirective,
};
use eframe::egui::{
    self, Context, Key, Modifiers, TextureHandle, Ui, Vec2, ViewportClass, ViewportCommand,
    ViewportId,
};
use serde_json::{Value, json};

use crate::{
    platform::{WindowContext, WorkArea},
    plugins::{Attachment, CommandId, FrontendMode, Registry, Task, TaskEvent},
    ui::{
        chrome::{WindowLayout, borderless_viewport},
        widgets::Icon,
    },
};

use super::super::preview::Preview as PendingPreview;
use super::feedback::Feedback;
use super::plugin_panel::{CommandTarget, DeclarativePanelUi};

pub const TASK_HEIGHT: f32 = 146.0;

pub struct AttachmentChip {
    pub index: usize,
    pub caption: String,
    pub detail: String,
    pub thumbnail: Option<egui::TextureId>,
}

#[derive(Default)]
pub struct Commands {
    pub(super) pending_web: Option<std::sync::mpsc::Receiver<()>>,
    synced: u64,
    result_owner: Option<crate::plugins::CommandId>,
    attachments: Vec<Preview>,
    attachment_revision: u64,
    window_context: Option<WindowContext>,
    pub(super) feedback: Option<Feedback>,
    task: Option<Running>,
    status: Option<Status>,
    embedded: Option<Session>,
    detached: Vec<DetachedSession>,
    closing: Vec<Session>,
}

struct DetachedSession {
    viewport: ViewportId,
    title: String,
    window_size: Vec2,
    resizable: bool,
    slot: Arc<Mutex<DetachedSlot>>,
}

enum DetachedSlot {
    Open(Session),
    Reattach(Session),
    Closed { close_palette: bool },
}

impl DetachedSession {
    fn new(mut session: Session, registry: &Registry) -> Self {
        let viewport = session.viewport();
        let title = session.ui.title().to_owned();
        let area = WorkArea::for_cursor(std::ptr::null_mut()).logical().size();
        let (width, height, resizable) = registry.window_options(&session.target.id);
        let mut size = session.ui.window_size();
        if let Some(w) = width {
            size.x = w as f32;
        }
        if let Some(h) = height {
            size.y = h as f32;
        }
        let window_size = size.max(sdk::MIN_WINDOW_SIZE).min(area * 0.9);
        session.focus_on_open = true;
        session.placed = false;
        session.themed = false;
        session.ui.set_viewport(viewport);
        Self {
            viewport,
            title,
            window_size,
            resizable,
            slot: Arc::new(Mutex::new(DetachedSlot::Open(session))),
        }
    }

    fn is_placed(&self) -> bool {
        matches!(&*self.slot.lock().unwrap(), DetachedSlot::Open(session) if session.placed)
    }

    #[cfg(test)]
    fn with_open<R>(&self, f: impl FnOnce(&Session) -> R) -> R {
        match &*self.slot.lock().unwrap() {
            DetachedSlot::Open(session) => f(session),
            _ => panic!("expected open detached session"),
        }
    }
}

static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

struct Session {
    id: String,
    target: CommandTarget,
    display: FrontendMode,
    ui: Box<dyn PluginUi>,
    opened: bool,
    focus_on_open: bool,
    placed: bool,
    themed: bool,
    copy_error: Option<String>,
    input_query: String,
    attachment_revision: u64,
}

#[derive(Clone, Copy)]
pub(super) struct FrameInput {
    pub enabled: bool,
    pub committed: bool,
    pub enter: bool,
}

impl Session {
    fn new(
        target: CommandTarget,
        display: FrontendMode,
        ui: Box<dyn PluginUi>,
        attachment_revision: u64,
    ) -> Self {
        let input_query = if ui.query_editor().is_some() {
            target.input.clone()
        } else {
            String::new()
        };
        Self {
            id: format!("plugin-{}", NEXT_SESSION.fetch_add(1, Ordering::Relaxed)),
            target,
            display,
            ui,
            opened: false,
            focus_on_open: false,
            placed: false,
            themed: false,
            copy_error: None,
            input_query,
            attachment_revision,
        }
    }

    fn with_host<T>(
        &mut self,
        registry: &Registry,
        ctx: &Context,
        input: FrameInput,
        can_detach: bool,
        can_reattach: bool,
        run: impl FnOnce(&mut dyn PluginUi, &mut HostContext<'_>) -> T,
    ) -> T {
        let target = &self.target;
        let call = |method: &str, params, ctx| registry.call(&target.id, method, params, ctx);
        let act = |action, ctx| {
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
        let window = target.window.as_ref().filter(|_|registry.permits(&target.id,"window")).map(plugin_window);
        run(
            self.ui.as_mut(),
            &mut HostContext {
                backend: PluginBackend::new(&call).with_toast(registry.toast_sender(&target.id)),
                panel_action: &act,
                ctx,
                panel_id: &self.id,
                window: window.as_ref(),
                worker_revision: registry.worker_revision(&target.id),
                enabled: input.enabled,
                committed_input: input.committed,
                submit_pressed: input.enter,
                can_detach,
                can_reattach,
                read_clipboard: if registry.permits(&target.id,"clipboard.read") { || {
                    arboard::Clipboard::new()
                        .and_then(|mut clipboard| clipboard.get_text())
                        .map_err(|error| error.to_string())
                }} else { || Err("未授权剪贴板读取。".into()) },
            },
        )
    }

    fn open(&mut self, registry: &Registry, ctx: &Context) {
        self.opened = true;
        let launch = LaunchContext {
            input: self.target.input.clone(),
            params: self.target.params.clone(),
            attachments: self
                .target
                .attachments
                .iter()
                .map(plugin_attachment)
                .collect(),
            window: self.target.window.as_ref().filter(|_|registry.permits(&self.target.id,"window")).map(plugin_window),
        };
        self.with_host(
            registry,
            ctx,
            FrameInput::ACTIVE,
            false,
            false,
            |ui, host| ui.on_open(launch, host),
        );
    }

    fn close(mut self, registry: &Registry, ctx: &Context) {
        if self.opened {
            self.with_host(
                registry,
                ctx,
                FrameInput::ACTIVE,
                false,
                false,
                |ui, host| ui.on_close(host),
            );
        }
    }

    fn request_mode(
        &self,
        trigger: PanelTrigger,
        query: &str,
        attachments: &[sdk::Attachment],
    ) -> Option<PanelMode> {
        if self.display != FrontendMode::EmbeddedOrDetached {
            return None;
        }
        self.ui.on_panel_mode_request(&PanelModeContext {
            command_id: self.target.id.command(),
            query,
            attachments,
            current_mode: (trigger != PanelTrigger::Submit).then_some(PanelMode::Embedded),
            trigger,
        })
    }

    fn initial_mode(&self) -> PanelMode {
        match self.display {
            FrontendMode::Embedded => PanelMode::Embedded,
            FrontendMode::Detached => PanelMode::Detached,
            FrontendMode::EmbeddedOrDetached => {
                let attachments: Vec<_> = self
                    .target
                    .attachments
                    .iter()
                    .map(plugin_attachment)
                    .collect();
                self.request_mode(PanelTrigger::Submit, &self.target.input, &attachments)
                    .unwrap_or_else(|| self.ui.preferred_panel_mode())
            }
        }
    }

    fn viewport(&self) -> ViewportId {
        ViewportId::from_hash_of(&self.id)
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
        mode: PanelMode,
        input: FrameInput,
        can_reattach: bool,
    ) -> UiDirective {
        let ctx = ui.ctx().clone();
        if !self.opened {
            self.open(registry, &ctx);
        }
        let viewport = if mode == PanelMode::Detached {
            self.viewport()
        } else {
            ViewportId::ROOT
        };
        self.ui.set_viewport(viewport);
        if let Some(error) = &self.copy_error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        let can_detach =
            mode == PanelMode::Embedded && self.display == FrontendMode::EmbeddedOrDetached;
        self.with_host(
            registry,
            &ctx,
            input,
            can_detach,
            can_reattach,
            |panel, host| {
                ui.push_id(host.panel_id, |ui| {
                    sdk::theme::apply_panel_style(ui);
                    ui.add_enabled_ui(input.enabled, |ui| panel.draw(ui, mode, host))
                        .inner
                })
                .inner
            },
        )
    }
}

impl FrameInput {
    const ACTIVE: Self = Self {
        enabled: true,
        committed: true,
        enter: false,
    };
}

fn plugin_window(window: &WindowContext) -> sdk::WindowContext {
    sdk::WindowContext {
        title: window.title.clone(),
        app_id: window.app_id().map(str::to_owned),
    }
}

fn plugin_attachment(attachment: &Attachment) -> sdk::Attachment {
    match attachment {
        Attachment::File(path) => sdk::Attachment::File(path.clone()),
        Attachment::Image(image) => sdk::Attachment::Image(image.clone()),
        Attachment::Window(window) => sdk::Attachment::Window(plugin_window(window)),
        Attachment::Text(text) => sdk::Attachment::Text(text.clone()),
    }
}

#[cfg(test)]
mod session_tests;

struct Running {
    task: Task,
    target: CommandTarget,
}

struct Preview {
    attachment: Attachment,
    pending: Option<PendingPreview>,
    thumbnail: Option<TextureHandle>,
}

enum Status {
    Running(String),
    Result(String),
}

impl Commands {
    pub(super) fn sync_plugins(&mut self, registry: &Registry, ctx: &Context) {
        let previous = self.synced;
        self.synced = registry.revision();
        if previous == self.synced {
            return;
        }
        let stale = |id: &crate::plugins::CommandId| registry.worker_revision(id) > previous;
        if self.result_owner.as_ref().is_some_and(stale)
            || self.task.as_ref().is_some_and(|t| stale(&t.target.id))
        {
            self.invalidate_result();
        }
        if self.embedded.as_ref().is_some_and(|s| stale(&s.target.id)) {
            self.embedded.take().unwrap().close(registry, ctx);
        }
        self.detached.retain(|d| {
            let mut slot = d.slot.lock().unwrap();
            let session = match &*slot {
                DetachedSlot::Open(s) | DetachedSlot::Reattach(s) => s,
                DetachedSlot::Closed { .. } => return true,
            };
            if !stale(&session.target.id) {
                return true;
            }
            let closed = DetachedSlot::Closed { close_palette: false };
            let prior = std::mem::replace(&mut *slot, closed);
            drop(slot);
            if let DetachedSlot::Open(s) | DetachedSlot::Reattach(s) = prior {
                s.close(registry, ctx);
            }
            ctx.send_viewport_cmd_to(d.viewport, ViewportCommand::Visible(false));
            false
        });
        ctx.request_repaint();
    }

    pub(super) fn set_window_context(&mut self, window: Option<WindowContext>) {
        if self.window_context != window {
            self.window_context = window;
            // Invalidate command matches, but a launcher focus change is not an attachment edit.
            if let Some(session) = &mut self.embedded
                && session.attachment_revision == self.attachment_revision
            {
                session.attachment_revision += 1;
            }
            self.attachment_revision += 1;
        }
    }

    pub(super) fn window_context(&self) -> Option<&WindowContext> {
        self.window_context.as_ref()
    }

    pub(super) fn finish(&mut self, registry: &Registry, ctx: &Context) {
        if let Some(session) = self.embedded.take() {
            session.close(registry, ctx);
        }
        self.invalidate_result();
        self.attachments.clear();
        self.attachment_revision += 1;
    }

    // Each invocation owns a separate receiver. Dropping it cancels the old task
    // and prevents late results from applying even if the same text is typed again.
    pub(super) fn invalidate_result(&mut self) {
        self.feedback = None;
        self.result_owner = None;
        self.task = None;
        self.status = None;
    }

    pub(super) fn set_notice(&mut self, text: String) {
        self.feedback = Some(Feedback::Error(text));
    }

    pub fn attachments(&self) -> Vec<&Attachment> {
        self.attachments
            .iter()
            .map(|item| &item.attachment)
            .collect()
    }

    pub fn attachment_revision(&self) -> u64 {
        self.attachment_revision
    }

    pub(super) fn has_text_attachment(&self) -> bool {
        self.attachments
            .iter()
            .any(|item| matches!(item.attachment, Attachment::Text(_)))
    }

    pub fn chips(&self) -> Vec<AttachmentChip> {
        self.attachments
            .iter()
            .enumerate()
            .map(|(index, item)| AttachmentChip {
                index,
                caption: item.caption(),
                detail: item.detail(),
                thumbnail: item.thumbnail.as_ref().map(|t| t.id()),
            })
            .collect()
    }

    pub fn remove_attachment(&mut self, index: usize) -> bool {
        if index < self.attachments.len() {
            self.invalidate_result();
            self.attachments.remove(index);
            self.attachment_revision += 1;
            true
        } else {
            false
        }
    }

    pub fn pop_attachment(&mut self) -> bool {
        let removed = self.attachments.pop().is_some();
        self.attachment_revision += u64::from(removed);
        if removed {
            self.feedback = None;
        }
        removed
    }

    pub fn task_height(&self) -> f32 {
        if let Some(session) = &self.embedded {
            return session.ui.desired_height();
        }
        match &self.status {
            None => 0.0,
            Some(Status::Running(_)) => 64.0,
            Some(Status::Result(text))
                if !text.contains('\n') && text.chars().take(70).count() < 70 =>
            {
                64.0
            }
            Some(Status::Result(_)) => TASK_HEIGHT,
        }
    }

    pub fn has_panel(&self) -> bool {
        self.embedded.is_some() || self.status.is_some()
    }

    pub(super) fn query_editor(&self) -> Option<QueryEditor> {
        self.embedded.as_ref()?.ui.query_editor()
    }

    // Opening or returning a panel can restore text and consume an attachment.
    // Record the resulting input without treating it as another user edit.
    pub(super) fn restore_editor(&mut self, query: &mut String) -> bool {
        let Some(session) = &mut self.embedded else {
            return false;
        };
        let text = session.ui.editor_text();
        if let Some(text) = text {
            text.clone_into(query);
        }
        session.input_query.clone_from(query);
        session.attachment_revision = self.attachment_revision;
        text.is_some()
    }

    pub(super) fn can_submit(&self) -> bool {
        if matches!(self.status, Some(Status::Result(_))) {
            return true;
        }
        self.embedded
            .as_ref()
            .is_some_and(|session| session.ui.can_submit())
    }

    pub(super) fn dismiss_editor(&mut self) {
        if self
            .query_editor()
            .is_some_and(|editor| editor.dismiss_on_attachment)
            && let Some(session) = self.embedded.take()
        {
            self.closing.push(session);
        }
    }

    /// Returns true if this edit moved the existing session to an independent window.
    pub(super) fn input_changed(
        &mut self,
        registry: &Registry,
        ctx: &Context,
        query: &str,
    ) -> bool {
        let Some(session) = &mut self.embedded else {
            return false;
        };
        let trigger = if session.attachment_revision != self.attachment_revision {
            PanelTrigger::AttachmentChanged
        } else if session.input_query == query {
            return false;
        } else if ctx.input(|input| {
            input
                .raw
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::Paste(_)))
        }) {
            // The command editor converts multiline pastes to Text events before drawing.
            PanelTrigger::Paste
        } else {
            PanelTrigger::InputChanged
        };
        query.clone_into(&mut session.input_query);
        session.attachment_revision = self.attachment_revision;
        if registry.authorize(&session.target.id).is_err()
            || (self
                .attachments
                .iter()
                .any(|a| matches!(a.attachment, Attachment::File(_) | Attachment::Image(_)))
                && !registry.permits(&session.target.id, "files.read"))
        {
            self.set_notice("请在插件设置中确认权限。".into());
            return false;
        }
        let attachments: Vec<_> = self
            .attachments
            .iter()
            .map(|item| plugin_attachment(&item.attachment))
            .collect();
        session.with_host(
            registry,
            ctx,
            FrameInput::ACTIVE,
            false,
            false,
            |ui, host| {
                ui.on_input_changed(query, &attachments, host);
            },
        );
        if session.request_mode(trigger, query, &attachments) == Some(PanelMode::Detached) {
            self.detach_panel(registry, ctx);
            return true;
        }
        false
    }

    fn detach_panel(&mut self, registry: &Registry, ctx: &Context) {
        let session = self.embedded.take().unwrap();
        self.detached.push(DetachedSession::new(session, registry));
        ctx.request_repaint();
    }

    pub fn attach(&mut self, ctx: &Context, attachment: Result<Attachment, String>) -> bool {
        let attachment = match attachment {
            Ok(attachment) => attachment,
            Err(error) => {
                self.set_notice(error);
                ctx.request_repaint();
                return false;
            }
        };
        self.attachments.clear();
        self.invalidate_result();
        self.attachments.push(Preview {
            attachment,
            pending: None,
            thumbnail: None,
        });
        self.attachment_revision += 1;
        ctx.request_repaint();
        true
    }

    pub(super) fn update_previews(&mut self, ctx: &Context, visible: bool) {
        for item in &mut self.attachments {
            if !visible {
                item.pending = None;
                continue;
            }
            if item.thumbnail.is_some() {
                continue;
            }
            let Attachment::Image(image) = &item.attachment else {
                continue;
            };
            if item.pending.is_none() {
                item.pending =
                    PendingPreview::start(ctx, ctx.viewport_id(), image.clone(), [46, 28]);
            }
            if let Some(color) = item.pending.as_mut().and_then(PendingPreview::take_ready) {
                item.thumbnail =
                    Some(ctx.load_texture("附件缩略图", color, egui::TextureOptions::LINEAR));
                item.pending = None;
            }
        }
    }

    pub fn open_tool(&mut self, registry: &Registry, key: &str, ctx: &Context) -> bool {
        let Some((plugin, command)) = key.split_once('/') else {
            return false;
        };
        let id = registry.command_id(plugin, command);
        if registry.authorize(&id).is_err() || registry.tool_key(&id).as_deref() != Some(key) {
            return false;
        }
        let Some((factory, _)) = registry.frontend(&id) else {
            return false;
        };
        let target = CommandTarget {
            id,
            input: String::new(),
            params: json!({}),
            attachments: Vec::new(),
            window: None,
        };
        let session = Session::new(target, FrontendMode::Detached, factory(), 0);
        self.detached.push(DetachedSession::new(session, registry));
        ctx.request_repaint();
        true
    }

    #[cfg(test)]
    pub fn check_empty_tool(&self) {
        self.detached.last().unwrap().with_open(|s| {
            assert!(
                s.target.input.is_empty()
                    && s.target.params == json!({})
                    && s.target.attachments.is_empty()
                    && s.target.window.is_none()
            );
            assert!(s.display == FrontendMode::Detached);
        });
    }

    pub fn start(
        &mut self,
        registry: &Registry,
        id: CommandId,
        input: String,
        params: Value,
        ctx: &Context,
    ) -> Option<PanelMode> {
        if self.task.is_some() || self.embedded.is_some() {
            return None;
        }
        self.feedback = None;
        if !params.is_object() {
            self.set_notice("命令参数必须是 JSON 对象。".into());
            return None;
        }
        if let Err(error)=registry.authorize(&id){self.set_notice(error);return None;}
        if self.attachments().iter().any(|a|matches!(a,Attachment::File(_)|Attachment::Image(_))) && !registry.permits(&id,"files.read"){
            self.set_notice("请在插件设置中授权文件读取。".into());return None;
        }
        let attachments: Vec<_> = self
            .attachments
            .iter()
            .map(|item| item.attachment.clone())
            .collect();
        let window = self.window_context().cloned();
        let target = CommandTarget {
            id,
            input,
            params,
            attachments,
            window,
        };
        use crate::plugins::webview::Open;
        match registry.launch_webview(
            &target.id,
            &target.input,
            !target.attachments.is_empty(),
            ctx,
        ) {
            Ok(Open::Started) => return Some(PanelMode::Detached),
            Ok(Open::Pending(rx)) => {
                self.pending_web = Some(rx);
                return None;
            }
            Ok(Open::Other) => (),
            Err(error) => { self.set_notice(error); return None; }
        }
        if let Some((factory, display)) = registry.frontend(&target.id) {
            if !registry.accepts_attachments(&target.id, &self.attachments(), target.window.as_ref()) {
                self.set_notice("当前附件已不符合命令条件。".into());
                return None;
            }
            let mut session = Session::new(target, display, factory(), self.attachment_revision);
            self.status = None;
            if display != FrontendMode::Detached {
                session.open(registry, ctx);
            }
            let mode = session.initial_mode();
            if mode == PanelMode::Detached {
                self.detached.push(DetachedSession::new(session, registry));
            } else {
                self.embedded = Some(session);
            }
            ctx.request_repaint();
            return Some(mode);
        }

        match registry.start(
            target.id.clone(),
            target.input.clone(),
            target.params.clone(),
            target.attachments.clone(),
            target.window.as_ref(),
            ctx.clone(),
        ) {
            Ok(task) => {
                self.result_owner = Some(target.id.clone());
                self.task = Some(Running { task, target });
                self.status = Some(Status::Running("正在启动命令…".into()));
            }
            Err(error) => self.feedback = Some(Feedback::CommandError(error)),
        }
        ctx.request_repaint();
        self.task.as_ref().map(|_| PanelMode::Embedded)
    }

    pub fn poll(&mut self, registry: &Registry, ctx: &Context) -> bool {
        for session in self.closing.drain(..) {
            session.close(registry, ctx);
        }
        let Some(running) = self.task.as_ref() else {
            return false;
        };
        loop {
            let event = running.task.events.try_recv();
            if !matches!(event, Err(std::sync::mpsc::TryRecvError::Empty)) {
                ctx.request_repaint();
            }
            let outcome = match event {
                Ok(TaskEvent::Progress(message)) => {
                    self.status = Some(Status::Running(message));
                    continue;
                }
                Ok(TaskEvent::View(_)) if !registry.allows_panel(&running.target.id) => continue,
                Ok(TaskEvent::View(view)) => {
                    let running = self.task.take().unwrap();
                    let Some(Status::Running(progress)) = self.status.take() else {
                        unreachable!()
                    };
                    let panel = DeclarativePanelUi::new(view, running.task, progress);
                    let mut session = Session::new(
                        running.target,
                        FrontendMode::EmbeddedOrDetached,
                        Box::new(panel),
                        self.attachment_revision,
                    );
                    session.open(registry, ctx);
                    self.embedded = Some(session);
                    return false;
                }
                Ok(TaskEvent::Result(text)) => Ok(text),
                Ok(TaskEvent::Error(message)) => Err(Feedback::CommandError(message)),
                Ok(TaskEvent::Cancelled) => Err(Feedback::Info("任务已取消。".into())),
                Err(std::sync::mpsc::TryRecvError::Empty) => return false,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Err(Feedback::CommandError("命令执行已意外停止。".into()))
                }
            };
            self.task = None;
            self.status = None;
            match outcome {
                Ok(text) if text.is_empty() => return true,
                Ok(text) => self.status = Some(Status::Result(text)),
                Err(feedback) => self.feedback = Some(feedback),
            }
            return false;
        }
    }

    pub fn draw_task(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
        input: FrameInput,
    ) -> UiDirective {
        if let Some(session) = &mut self.embedded {
            let event = session.draw(ui, registry, PanelMode::Embedded, input, false);
            match event {
                UiDirective::Detach => {
                    self.detach_panel(registry, ui.ctx());
                }
                UiDirective::ClosePanel => {
                    self.embedded.take().unwrap().close(registry, ui.ctx());
                    ui.ctx().request_repaint();
                }
                _ => {}
            }
            return event;
        }
        let height = self.task_height();
        let Some(status) = &self.status else {
            return UiDirective::None;
        };
        let mut dismiss = false;
        let mut directive = UiDirective::None;
        ui.horizontal(|ui| {
            match status {
                Status::Running(_) => {
                    ui.spinner();
                    ui.label("正在执行");
                    if ui.small_button("取消").clicked()
                        && let Some(task) = &self.task
                    {
                        task.task.cancel();
                    }
                }
                Status::Result(text) => {
                    ui.label("执行结果");
                    let copy = ui.add_enabled(input.enabled, egui::Button::new("复制结果").small());
                    if input.enter || copy.clicked() {
                        directive = UiDirective::CopyAndClose(text.clone());
                    }
                }
            }
            if self.task.is_none() && ui.small_button("关闭").clicked() {
                dismiss = true;
            }
        });
        let text = match status {
            Status::Running(text) | Status::Result(text) => text,
        };
        egui::ScrollArea::vertical()
            .id_salt("palette-task")
            .max_height(height - 38.0)
            .show(ui, |ui| {
                ui.add(egui::Label::new(text).wrap().selectable(true));
            });
        if dismiss {
            self.status = None;
        }
        directive
    }

    pub(super) fn panel_ids(&self) -> impl Iterator<Item = ViewportId> + '_ {
        self.detached.iter().map(|entry| entry.viewport)
    }

    pub fn show_windows(
        &mut self,
        ctx: &Context,
        registry: &Arc<RwLock<Registry>>,
        query_empty: bool,
        wake_launcher: &(impl Fn() + Send + Sync + Clone + 'static),
    ) -> (bool, bool) {
        let idle = query_empty && self.attachments.is_empty() && self.status.is_none();
        let mut reattached = false;
        let mut close_palette = false;
        let mut changed = false;
        let sessions = std::mem::take(&mut self.detached);
        for entry in sessions {
            if self.consume_finished_detached(
                &entry,
                idle,
                &mut reattached,
                &mut close_palette,
            ) {
                changed = true;
                continue;
            }
            let id = entry.viewport;
            let title = entry.title.clone();
            let size = entry.window_size;
            let min_size = sdk::MIN_WINDOW_SIZE.min(size);
            let can_reattach = idle && self.embedded.is_none() && self.task.is_none();
            // Associate the native window with this session before showing its
            // regular title. Multiple copies of the same plugin can be open.
            let native_title = if entry.is_placed() {
                title.clone()
            } else {
                format!("AURIX panel {:016x}", id.0.value())
            };
            let window = borderless_viewport(&native_title, size, min_size)
                .with_resizable(entry.resizable);
            let slot = Arc::clone(&entry.slot);
            let registry_ref = Arc::clone(registry);
            let wake = wake_launcher.clone();
            let needs_paint = matches!(
                &*entry.slot.lock().unwrap(),
                DetachedSlot::Open(session) if !session.placed || session.focus_on_open
            );
            // Deferred viewports process events and repaints directly while the root palette is hidden.
            ctx.show_viewport_deferred(id, window, move |ctx, class| {
                draw_detached_viewport(
                    ctx,
                    class,
                    id,
                    &title,
                    size,
                    can_reattach,
                    &native_title,
                    &slot,
                    &registry_ref,
                    &wake,
                );
            });
            if needs_paint {
                ctx.request_repaint_of(id);
            }
            if self.consume_finished_detached(
                &entry,
                idle,
                &mut reattached,
                &mut close_palette,
            ) {
                changed = true;
            } else {
                self.detached.push(entry);
            }
        }
        if changed {
            ctx.request_repaint();
        }
        (reattached, close_palette)
    }

    fn consume_finished_detached(
        &mut self,
        entry: &DetachedSession,
        idle: bool,
        reattached: &mut bool,
        close_palette: &mut bool,
    ) -> bool {
        let mut guard = entry.slot.lock().unwrap();
        match &*guard {
            DetachedSlot::Open(_) => false,
            DetachedSlot::Closed {
                close_palette: close,
            } => {
                *close_palette |= *close && idle && self.embedded.is_none();
                true
            }
            DetachedSlot::Reattach(_) => {
                let DetachedSlot::Reattach(mut session) = std::mem::replace(
                    &mut *guard,
                    DetachedSlot::Closed {
                        close_palette: false,
                    },
                ) else {
                    unreachable!();
                };
                if idle && self.embedded.is_none()
                    && self.task.is_none()
                    && session.display == FrontendMode::EmbeddedOrDetached
                {
                    session.placed = false;
                    session.themed = false;
                    session.ui.set_viewport(ViewportId::ROOT);
                    self.status = None;
                    self.embedded = Some(session);
                    *reattached = true;
                } else {
                    // The launcher received a new draft while the viewport was returning.
                    // Keep `placed` intact because the live HWND already carries the display title
                    // and frameless subclass; only re-show and focus it on the next frame.
                    session.focus_on_open = true;
                    *guard = DetachedSlot::Open(session);
                    return false;
                }
                true
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_detached_viewport(
    ctx: &Context,
    class: ViewportClass,
    id: ViewportId,
    title: &str,
    size: Vec2,
    can_reattach: bool,
    native_title: &str,
    slot: &Mutex<DetachedSlot>,
    registry: &RwLock<Registry>,
    wake_launcher: &impl Fn(),
) {
    let mut guard = slot.lock().unwrap();
    let DetachedSlot::Open(session) = &mut *guard else {
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        wake_launcher();
        return;
    };

    if class == ViewportClass::Embedded {
        let mut open = true;
        let output = egui::Window::new(title)
            .id(egui::Id::from(id))
            .open(&mut open)
            .default_size(size)
            .show(ctx, |ui| {
                let registry = registry.read().unwrap();
                session.draw(
                    ui,
                    &registry,
                    PanelMode::Detached,
                    FrameInput::ACTIVE,
                    false,
                )
            })
            .and_then(|response| response.inner);
        let directive = if open {
            output.unwrap_or_default()
        } else {
            UiDirective::ClosePanel
        };
        if matches!(
            directive,
            UiDirective::ClosePanel
                | UiDirective::ClosePalette
                | UiDirective::CopyAndClose(_)
                | UiDirective::Reattach
        ) {
            finish_detached_slot(&mut guard, directive, can_reattach, registry, ctx, wake_launcher);
        }
        return;
    }

    if !session.placed {
        if let Some(h) = crate::platform::configure_named_panel(native_title) {
            let area = WorkArea::for_cursor(std::ptr::null_mut());
            area.place(h, area.logical().center() - size / 2.0, None);
            session.placed = true;
            ctx.send_viewport_cmd(ViewportCommand::Title(title.to_owned()));
        } else {
            ctx.request_repaint();
        }
    }
    if !session.themed {
        ctx.send_viewport_cmd(ViewportCommand::SetTheme(egui::SystemTheme::Dark));
        session.themed = true;
    }
    if session.placed && std::mem::take(&mut session.focus_on_open) {
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
    }
    if ctx.input(|input| input.viewport().close_requested()) {
        finish_detached_slot(
            &mut guard,
            UiDirective::ClosePanel,
            can_reattach,
            registry,
            ctx,
            wake_launcher,
        );
        return;
    }

    if ctx.input(|i| i.pointer.any_pressed()) {
        wake_launcher();
    }
    let badge_icon = Icon::plugin(registry.read().unwrap().command_icon(&session.target.id));
    let outcome = WindowLayout::new((&session.id, "header-drag")).show_titled(
        ctx,
        badge_icon,
        title,
        |ui| {
            let registry = registry.read().unwrap();
            session.draw(
                ui,
                &registry,
                PanelMode::Detached,
                FrameInput::ACTIVE,
                false,
            )
        },
    );

    let mut directive = if outcome.close_requested {
        UiDirective::ClosePanel
    } else {
        outcome.body.unwrap_or_default()
    };
    if !outcome.close_requested
        && directive == UiDirective::None
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
    {
        directive = UiDirective::ClosePanel;
    }
    if matches!(
        directive,
        UiDirective::ClosePanel
            | UiDirective::ClosePalette
            | UiDirective::CopyAndClose(_)
            | UiDirective::Reattach
    ) {
        finish_detached_slot(&mut guard, directive, can_reattach, registry, ctx, wake_launcher);
    }
}

fn finish_detached_slot(
    slot: &mut DetachedSlot,
    directive: UiDirective,
    can_reattach: bool,
    registry: &RwLock<Registry>,
    ctx: &Context,
    wake_launcher: &impl Fn(),
) {
    if let UiDirective::CopyAndClose(text) = &directive
        && let Err(error) = crate::platform::copy_command_result(text.clone())
    {
        if let DetachedSlot::Open(session) = slot {
            session.copy_error = Some(format!("复制失败，请重试：{error}"));
        }
        ctx.request_repaint();
        return;
    }
    let DetachedSlot::Open(session) = std::mem::replace(
        slot,
        DetachedSlot::Closed {
            close_palette: directive == UiDirective::ClosePalette,
        },
    ) else {
        return;
    };
    if directive == UiDirective::Reattach
        && can_reattach
        && session.display == FrontendMode::EmbeddedOrDetached
    {
        *slot = DetachedSlot::Reattach(session);
    } else {
        session.close(&registry.read().unwrap(), ctx);
    }
    ctx.send_viewport_cmd(ViewportCommand::Visible(false));
    wake_launcher();
}

impl Preview {
    fn caption(&self) -> String {
        let text = match &self.attachment {
            Attachment::Text(text) => text
                .trim_start()
                .chars()
                .take(27)
                .map(|ch| if ch.is_whitespace() { ' ' } else { ch })
                .collect(),
            Attachment::File(path) => path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            Attachment::Image(_) => return "图片".into(),
            Attachment::Window(window) => window.title.clone(),
        };
        let mut chars = text.chars();
        let label: String = chars.by_ref().take(26).collect();
        if chars.next().is_some() {
            format!("{label}…")
        } else if label.is_empty() {
            "文本".into()
        } else {
            label
        }
    }

    fn detail(&self) -> String {
        match &self.attachment {
            Attachment::File(path) => path.display().to_string(),
            Attachment::Text(text) => text.chars().take(240).collect(),
            Attachment::Image(image) => format!("{} × {} 像素", image.width(), image.height()),
            Attachment::Window(window) => window.app_id().unwrap_or(&window.title).to_owned(),
        }
    }
}
