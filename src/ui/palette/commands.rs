use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicU64, Ordering},
};

use aurix_plugin_sdk::{
    self as sdk, HostContext, LaunchContext, PanelMode, PluginBackend, PluginUi, QueryEditor,
    UiDirective,
};
use eframe::egui::{
    self, Align, Color32, Context, Key, Layout, Modifiers, Rect, RichText, Stroke, TextureHandle,
    Ui, UiBuilder, Vec2, ViewportBuilder, ViewportClass, ViewportCommand, ViewportId, pos2, vec2,
};

use crate::{
    platform::{WindowContext, WorkArea},
    plugins::{Attachment, CommandId, FrontendMode, Registry, Task, TaskEvent},
    ui::{
        MINT, RIM_SOFT, TEXT,
        chrome::{
            CAPSULE_SIZE, WindowControl, draw_window_controls, draw_window_shell,
            handle_window_drag, handle_window_resize,
        },
        widgets::{Icon, icon},
    },
};

use super::super::preview::Preview as PendingPreview;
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
    attachments: Vec<Preview>,
    attachment_revision: u64,
    window_context: Option<WindowContext>,
    notice: Option<String>,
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
    slot: Arc<Mutex<DetachedSlot>>,
}

enum DetachedSlot {
    Open(Session),
    Reattach(Session),
    Closed { close_palette: bool },
}

impl DetachedSession {
    fn new(mut session: Session) -> Self {
        let viewport = session.viewport();
        let title = session.ui.title().to_owned();
        let window_size = session.ui.window_size();
        session.focus_on_open = true;
        session.placed = false;
        session.themed = false;
        session.ui.set_viewport(viewport);
        Self {
            viewport,
            title,
            window_size,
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
            target.query.clone()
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
                target.query.clone(),
                target.attachments.clone(),
                target.window.as_ref(),
                action,
                ctx,
            )
        };
        let window = target.window.as_ref().map(plugin_window);
        run(
            self.ui.as_mut(),
            &mut HostContext {
                backend: PluginBackend::new(&call),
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
                read_clipboard: || {
                    arboard::Clipboard::new()
                        .and_then(|mut clipboard| clipboard.get_text())
                        .map_err(|error| error.to_string())
                },
            },
        )
    }

    fn open(&mut self, registry: &Registry, ctx: &Context) {
        self.opened = true;
        let launch = LaunchContext {
            query: self.target.query.clone(),
            attachments: self
                .target
                .attachments
                .iter()
                .map(plugin_attachment)
                .collect(),
            window: self.target.window.as_ref().map(plugin_window),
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
    Notice(String),
    Error(String),
}

impl Commands {
    pub(super) fn set_window_context(&mut self, window: Option<WindowContext>) {
        if self.window_context != window {
            self.window_context = window;
            self.attachment_revision += 1;
        }
    }

    pub(super) fn window_context(&self) -> Option<&WindowContext> {
        self.window_context.as_ref()
    }

    pub(super) fn set_notice(&mut self, text: String) {
        self.notice = Some(text);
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
        removed
    }

    pub fn attachment_height(&self) -> f32 {
        if self.notice.is_some() { 22.0 } else { 0.0 }
    }

    pub fn task_height(&self) -> f32 {
        if let Some(session) = &self.embedded {
            return session.ui.desired_height();
        }
        match &self.status {
            None => 0.0,
            Some(Status::Running(_) | Status::Notice(_)) => 64.0,
            Some(Status::Result(text))
                if !text.contains('\n') && text.chars().take(70).count() < 70 =>
            {
                64.0
            }
            Some(Status::Error(_)) => 100.0,
            Some(Status::Result(_)) => TASK_HEIGHT,
        }
    }

    pub fn has_panel(&self) -> bool {
        self.embedded.is_some()
    }

    pub(super) fn query_editor(&self) -> Option<QueryEditor> {
        self.embedded.as_ref()?.ui.query_editor()
    }

    pub(super) fn editor_text(&self) -> Option<&str> {
        self.embedded.as_ref()?.ui.editor_text()
    }

    pub(super) fn can_submit(&self) -> bool {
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

    pub(super) fn input_changed(&mut self, registry: &Registry, ctx: &Context, query: &str) {
        let Some(session) = &mut self.embedded else {
            return;
        };
        if session.input_query == query && session.attachment_revision == self.attachment_revision {
            return;
        }
        session.input_query = query.into();
        session.attachment_revision = self.attachment_revision;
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
    }

    pub fn attach(&mut self, ctx: &Context, attachment: Result<Attachment, String>) -> bool {
        let attachment = match attachment {
            Ok(attachment) => attachment,
            Err(error) => {
                self.notice = Some(error);
                ctx.request_repaint();
                return false;
            }
        };
        self.notice = None;
        self.attachments.clear();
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

    pub fn draw_attachments(&mut self, ui: &mut Ui) -> bool {
        if let Some(notice) = &self.notice {
            let dismiss = ui
                .horizontal(|ui| {
                    let dismiss = ui.small_button("×").on_hover_text("关闭提示").clicked();
                    ui.add(egui::Label::new(notice).truncate())
                        .on_hover_text(notice);
                    dismiss
                })
                .inner;
            if dismiss {
                self.notice = None;
                return true;
            }
        }
        false
    }

    pub fn start(
        &mut self,
        registry: &Registry,
        id: CommandId,
        query: String,
        ctx: &Context,
    ) -> Option<PanelMode> {
        if self.task.is_some() || self.embedded.is_some() {
            return None;
        }
        let attachments: Vec<_> = self
            .attachments
            .iter()
            .map(|item| item.attachment.clone())
            .collect();
        let window = self.window_context().cloned();
        let target = CommandTarget {
            id,
            query,
            attachments,
            window,
        };
        if let Some((factory, display)) = registry.frontend(&target.id) {
            let mut session = Session::new(target, display, factory(), self.attachment_revision);
            self.status = None;
            if display != FrontendMode::Detached {
                session.open(registry, ctx);
            }
            let mode = match display {
                FrontendMode::Embedded => PanelMode::Embedded,
                FrontendMode::Detached => PanelMode::Detached,
                FrontendMode::EmbeddedOrDetached => session.ui.preferred_panel_mode(),
            };
            if mode == PanelMode::Detached {
                self.detached.push(DetachedSession::new(session));
            } else {
                self.embedded = Some(session);
            }
            ctx.request_repaint();
            return Some(mode);
        }

        match registry.start(
            target.id.clone(),
            target.query.clone(),
            target.attachments.clone(),
            target.window.as_ref(),
            ctx.clone(),
        ) {
            Ok(task) => {
                self.task = Some(Running { task, target });
                self.status = Some(Status::Running("正在启动命令…".into()));
            }
            Err(error) => self.status = Some(Status::Error(error)),
        }
        ctx.request_repaint();
        self.task.as_ref().map(|_| PanelMode::Embedded)
    }

    pub fn poll(&mut self, registry: &Registry, ctx: &Context) {
        for session in self.closing.drain(..) {
            session.close(registry, ctx);
        }
        let Some(running) = self.task.as_ref() else {
            return;
        };
        loop {
            let status = match running.task.events.try_recv() {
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
                    return;
                }
                Ok(TaskEvent::Result(text)) => Status::Result(text),
                Ok(TaskEvent::Error(message)) => Status::Error(message),
                Ok(TaskEvent::Cancelled) => Status::Notice("任务已取消。".into()),
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Status::Error("命令执行已意外停止。".into())
                }
            };
            self.task = None;
            self.status = Some(status);
            return;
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
                    let session = self.embedded.take().unwrap();
                    self.detached.push(DetachedSession::new(session));
                    ui.ctx().request_repaint();
                }
                UiDirective::ClosePanel
                | UiDirective::ClosePalette
                | UiDirective::CopyAndClose(_) => {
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
                    if ui.small_button("复制结果").clicked() {
                        ui.ctx().copy_text(text.clone());
                    }
                }
                Status::Notice(_) => {
                    ui.label("已取消");
                }
                Status::Error(_) => {
                    ui.label("执行失败");
                }
            }
            if self.task.is_none() && ui.small_button("关闭").clicked() {
                dismiss = true;
            }
        });
        let text = match status {
            Status::Running(text)
            | Status::Result(text)
            | Status::Notice(text)
            | Status::Error(text) => text,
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
        UiDirective::None
    }

    pub fn show_windows(
        &mut self,
        ctx: &Context,
        registry: &Arc<RwLock<Registry>>,
        wake_launcher: &(impl Fn() + Send + Sync + Clone + 'static),
    ) -> (bool, bool) {
        let mut reattached = false;
        let mut close_palette = false;
        let mut changed = false;
        let sessions = std::mem::take(&mut self.detached);
        let mut placed_titles = Vec::with_capacity(sessions.len());
        for entry in &sessions {
            if entry.is_placed() {
                placed_titles.push(entry.title.clone());
            }
        }
        for entry in sessions {
            if self.consume_finished_detached(
                &entry,
                registry,
                ctx,
                &mut reattached,
                &mut close_palette,
            ) {
                changed = true;
                continue;
            }
            let id = entry.viewport;
            let title = entry.title.clone();
            let size = entry.window_size;
            let min_size = egui::vec2(420.0, 300.0).min(size);
            let can_reattach = self.embedded.is_none() && self.task.is_none();
            let window = ViewportBuilder::default()
                .with_title(&title)
                .with_inner_size(size)
                .with_min_inner_size(min_size)
                .with_decorations(false)
                .with_transparent(true)
                .with_drag_and_drop(false);
            let placed = entry.is_placed();
            let duplicate_title = !placed && placed_titles.iter().any(|item| item == &title);
            if !placed && !duplicate_title {
                placed_titles.push(title.clone());
            }
            let slot = Arc::clone(&entry.slot);
            let registry_ref = Arc::clone(registry);
            let wake = wake_launcher.clone();
            // Deferred viewports process events and repaints directly while the root palette is hidden.
            ctx.show_viewport_deferred(id, window, move |ctx, class| {
                draw_detached_viewport(
                    ctx,
                    class,
                    id,
                    &title,
                    size,
                    can_reattach,
                    duplicate_title,
                    &slot,
                    &registry_ref,
                    &wake,
                );
            });
            if self.consume_finished_detached(
                &entry,
                registry,
                ctx,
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
        registry: &Arc<RwLock<Registry>>,
        ctx: &Context,
        reattached: &mut bool,
        close_palette: &mut bool,
    ) -> bool {
        let mut guard = entry.slot.lock().unwrap();
        match &*guard {
            DetachedSlot::Open(_) => false,
            DetachedSlot::Closed {
                close_palette: close,
            } => {
                *close_palette |= *close;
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
                if self.embedded.is_none()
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
                    session.close(&registry.read().unwrap(), ctx);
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
    duplicate_title: bool,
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
                let directive = {
                    let registry = registry.read().unwrap();
                    session.draw(
                        ui,
                        &registry,
                        PanelMode::Detached,
                        FrameInput::ACTIVE,
                        false,
                    )
                };
                if let UiDirective::CopyAndClose(text) = &directive {
                    ui.ctx().copy_text(text.clone());
                }
                directive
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

    let is_maximized = ctx.input(|input| input.viewport().maximized.unwrap_or(false));
    if !session.placed {
        if is_maximized || duplicate_title {
            session.placed = true;
        } else {
            let area = WorkArea::for_cursor(std::ptr::null_mut());
            let native_title = title.encode_utf16().chain([0]).collect::<Vec<_>>();
            if area.place_named(&native_title, area.logical().center() - size / 2.0) {
                session.placed = true;
            }
        }
    }
    if !session.themed {
        ctx.send_viewport_cmd(ViewportCommand::SetTheme(egui::SystemTheme::Dark));
        session.themed = true;
    }
    if std::mem::take(&mut session.focus_on_open) {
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

    let mut close_now = false;
    let mut directive = egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
        .show(ctx, |ui| {
            let shell = draw_window_shell(ui, ui.max_rect(), is_maximized);
            let resizing = handle_window_resize(ctx, shell, is_maximized);

            let header_height = 48.0;
            let header_rect = Rect::from_min_max(
                shell.min,
                pos2(
                    shell.right(),
                    (shell.top() + header_height).min(shell.bottom()),
                ),
            );
            let body_rect = Rect::from_min_max(
                pos2(shell.left(), header_rect.bottom()),
                shell.max,
            );
            let divider = header_rect.shrink2(vec2(16.0, 0.0));
            if divider.width() > 0.0 {
                ui.painter().hline(
                    divider.x_range(),
                    header_rect.bottom(),
                    Stroke::new(1.0_f32, RIM_SOFT),
                );
            }

            let capsule_rect = Rect::from_min_size(
                pos2(
                    header_rect.right() - 16.0 - CAPSULE_SIZE.x,
                    header_rect.top() + (header_height - CAPSULE_SIZE.y) * 0.5,
                ),
                CAPSULE_SIZE,
            );
            match draw_window_controls(ui, capsule_rect, is_maximized) {
                Some(WindowControl::Minimize) => {
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(true));
                }
                Some(WindowControl::ToggleFullscreen) => {
                    ctx.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized));
                }
                Some(WindowControl::Close) => {
                    close_now = true;
                    return UiDirective::ClosePanel;
                }
                None => {}
            }

            let controls_left = (capsule_rect.left() - 8.0).max(header_rect.left());
            let title_rect = Rect::from_min_max(
                pos2(header_rect.left() + 16.0, header_rect.top()),
                pos2(
                    controls_left.max(header_rect.left() + 16.0),
                    header_rect.bottom(),
                ),
            );
            ui.scope_builder(
                UiBuilder::new()
                    .max_rect(title_rect)
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(title_rect));
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (badge_rect, _) =
                        ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover());
                    ui.painter().rect(
                        badge_rect,
                        6,
                        MINT.gamma_multiply(0.14),
                        Stroke::new(1.0_f32, MINT.gamma_multiply(0.35)),
                        egui::StrokeKind::Inside,
                    );
                    let badge_icon = match session.target.id.plugin() {
                        "translation" => Icon::Document,
                        "qrcode" => Icon::Code,
                        _ => Icon::Terminal,
                    };
                    icon(ui.painter(), badge_icon, badge_rect.center(), 12.5, MINT);
                    ui.add(
                        egui::Label::new(RichText::new(title).size(14.5).strong().color(TEXT))
                            .selectable(false)
                            .truncate(),
                    );
                },
            );

            let drag_rect = Rect::from_min_max(
                header_rect.min,
                pos2(controls_left, header_rect.bottom()),
            );
            handle_window_drag(
                ctx,
                ui,
                drag_rect,
                (&session.id, "header-drag"),
                is_maximized,
                !resizing,
            );

            let body_inner = body_rect.shrink(16.0);
            ui.scope_builder(UiBuilder::new().max_rect(body_inner), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(body_inner));
                let directive = {
                    let registry = registry.read().unwrap();
                    session.draw(
                        ui,
                        &registry,
                        PanelMode::Detached,
                        FrameInput::ACTIVE,
                        false,
                    )
                };
                if let UiDirective::CopyAndClose(text) = &directive {
                    ui.ctx().copy_text(text.clone());
                }
                directive
            })
            .inner
        })
        .inner;

    if !close_now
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
