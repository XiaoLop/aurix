pub use egui;
pub use serde_json;
pub mod panel;
pub mod theme;
mod toast;
pub use toast::{ToastKind, ToastRequest, ToastSender};

use egui::{Context, Ui, Vec2, ViewportId};
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};

#[derive(Debug, PartialEq)]
pub enum RpcEvent {
    Progress(String),
    Stream(Value),
    Success(Value),
    Error(String),
    Cancelled,
}

pub struct Task<E> {
    request_id: String,
    cancel: Arc<AtomicBool>,
    viewport: Arc<Mutex<ViewportId>>,
    pub events: Receiver<E>,
}

pub struct TaskSender<E> {
    toast: ToastSender,
    cancel: Arc<AtomicBool>,
    viewport: Arc<Mutex<ViewportId>>,
    sender: Sender<E>,
    ctx: Context,
}

impl<E> Task<E> {
    pub fn channel(request_id: String, ctx: Context) -> (Self, TaskSender<E>) {
        let (sender, events) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let viewport = Arc::new(Mutex::new(ctx.viewport_id()));
        (
            Self {
                request_id,
                cancel: cancel.clone(),
                viewport: viewport.clone(),
                events,
            },
            TaskSender {
                toast: ToastSender::default(),
                cancel,
                viewport,
                sender,
                ctx,
            },
        )
    }

    pub fn request_id(&self) -> &str {
        &self.request_id
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn set_viewport(&self, viewport: ViewportId) {
        *self.viewport.lock().unwrap() = viewport;
    }
}

impl<E> Drop for Task<E> {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl<E> TaskSender<E> {
    pub fn with_toast(mut self, toast: ToastSender) -> Self {
        self.toast = toast;
        self
    }

    pub fn toast(&self) -> &ToastSender {
        &self.toast
    }

    pub fn cancellation(&self) -> Arc<AtomicBool> {
        self.cancel.clone()
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    pub fn send(&self, event: E) {
        if self.sender.send(event).is_ok() {
            let viewport = *self.viewport.lock().unwrap();
            self.ctx.request_repaint_of(viewport);
        }
    }
}

pub enum TaskEvent {
    Progress(String),
    View(panel::View),
    Result(String),
    Error(String),
    Cancelled,
}

pub type PanelTask = Task<TaskEvent>;
pub type RpcTask = Task<RpcEvent>;
pub type RpcSubmit<'a> = dyn Fn(&str, Value, Context) -> Result<RpcTask, String> + 'a;

pub struct PluginBackend<'a> {
    submit: &'a RpcSubmit<'a>,
    toast: ToastSender,
}

impl<'a> PluginBackend<'a> {
    pub fn new(submit: &'a RpcSubmit<'a>) -> Self {
        Self {
            submit,
            toast: ToastSender::default(),
        }
    }

    pub fn with_toast(mut self, toast: ToastSender) -> Self {
        self.toast = toast;
        self
    }

    pub fn call(&self, method: &str, params: Value, ctx: Context) -> Result<RpcTask, String> {
        let mut bytes = method.bytes();
        if !bytes
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            || !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err("无效的 RPC 方法名。".into());
        }
        (self.submit)(method, params, ctx)
    }
}

#[derive(Clone)]
pub enum Attachment {
    File(PathBuf),
    Image(Arc<image::RgbaImage>),
    Window(WindowContext),
    Text(String),
}

#[derive(Clone)]
pub struct WindowContext {
    pub title: String,
    pub app_id: Option<String>,
}

pub struct LaunchContext {
    /// Content to process. Empty when opening the tool without a payload.
    pub input: String,
    /// Command-specific arguments, or an empty JSON object.
    pub params: Value,
    pub attachments: Vec<Attachment>,
    pub window: Option<WindowContext>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelMode {
    Embedded,
    Detached,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelTrigger {
    Submit,
    InputChanged,
    Paste,
    AttachmentChanged,
}

/// A snapshot of the command input at the time of a panel mode decision.
#[derive(Clone, Copy)]
pub struct PanelModeContext<'a> {
    pub command_id: &'a str,
    pub query: &'a str,
    pub attachments: &'a [Attachment],
    /// `None` when choosing the initial mode.
    pub current_mode: Option<PanelMode>,
    pub trigger: PanelTrigger,
}

impl<'a> PanelModeContext<'a> {
    /// The first text attachment, or the query if there is none. Preserves
    /// whitespace and line endings even when the query is a command filter.
    pub fn source_text(&self) -> &'a str {
        self.attachments
            .iter()
            .find_map(|attachment| match attachment {
                Attachment::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .unwrap_or(self.query)
    }
}

#[derive(Default, PartialEq, Eq)]
pub enum UiDirective {
    #[default]
    None,
    Detach,
    Reattach,
    ClosePanel,
    ClosePalette,
    CopyAndClose(String),
}

#[derive(Clone, Copy)]
pub struct QueryEditor {
    pub label: &'static str,
    pub hint: &'static str,
    pub dismiss_on_attachment: bool,
}

pub struct HostContext<'a> {
    pub backend: PluginBackend<'a>,
    pub panel_action: &'a dyn Fn(panel::PanelAction, Context) -> Result<PanelTask, String>,
    pub ctx: &'a Context,
    pub panel_id: &'a str,
    pub window: Option<&'a WindowContext>,
    pub worker_revision: u64,
    pub enabled: bool,
    pub committed_input: bool,
    pub submit_pressed: bool,
    pub can_detach: bool,
    pub can_reattach: bool,
    pub read_clipboard: fn() -> Result<String, String>,
}

impl HostContext<'_> {
    pub fn toast(&self) -> &ToastSender {
        &self.backend.toast
    }

    pub fn copy_text(&self, text: String) {
        self.ctx.copy_text(text);
    }

    pub fn open_url(&self, url: &str) {
        if url.starts_with("https://") || url.starts_with("http://") {
            self.ctx.open_url(egui::OpenUrl::new_tab(url));
        }
    }
}

pub const DEFAULT_WINDOW_SIZE: Vec2 = egui::vec2(720.0, 460.0);
pub const MIN_WINDOW_SIZE: Vec2 = egui::vec2(480.0, 320.0);

pub trait PluginUi: Send {
    fn on_open(&mut self, _launch: LaunchContext, _host: &mut HostContext<'_>) {}
    /// Requests a layout after `on_open` or a committed input change when both
    /// modes are available. Return `None` to use [`Self::preferred_panel_mode`]
    /// on launch or keep the current mode on edits. The host moves the session.
    fn on_panel_mode_request(&self, _context: &PanelModeContext<'_>) -> Option<PanelMode> {
        None
    }
    /// Fallback initial layout for plugins that do not request a mode on launch.
    fn preferred_panel_mode(&self) -> PanelMode {
        PanelMode::Embedded
    }
    fn on_input_changed(
        &mut self,
        _query: &str,
        _attachments: &[Attachment],
        _host: &mut HostContext<'_>,
    ) {
    }
    fn draw(&mut self, ui: &mut Ui, mode: PanelMode, host: &mut HostContext<'_>) -> UiDirective;
    fn desired_height(&self) -> f32 {
        330.0
    }
    fn window_size(&self) -> Vec2 {
        DEFAULT_WINDOW_SIZE
    }
    fn title(&self) -> &str {
        "插件"
    }
    fn query_editor(&self) -> Option<QueryEditor> {
        None
    }
    fn editor_text(&self) -> Option<&str> {
        None
    }
    fn can_submit(&self) -> bool {
        false
    }
    fn set_viewport(&mut self, _viewport: ViewportId) {}
    fn on_close(&mut self, _host: &mut HostContext<'_>) {}
}

/// Plugin IDs also serve as case-insensitive directory names on Windows.
pub fn valid_plugin_id(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && valid_id(id)
        && !id.bytes().any(|ch| ch.is_ascii_uppercase())
        && !matches!(id, "con" | "prn" | "aux" | "nul")
        && !matches!(
            id.as_bytes(),
            [b'c', b'o', b'm', b'1'..=b'9'] | [b'l', b'p', b't', b'1'..=b'9']
        )
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_source_text_preserves_the_first_text_attachment_or_query() {
        let attachments = [
            Attachment::File("sample.txt".into()),
            Attachment::Text("  first\r\nsecond\t".into()),
            Attachment::Text("other".into()),
        ];
        let mut context = PanelModeContext {
            command_id: "run",
            query: "  input\ntext ",
            attachments: &attachments,
            current_mode: None,
            trigger: PanelTrigger::Submit,
        };
        assert_eq!(context.source_text(), "  first\r\nsecond\t");
        context.attachments = &attachments[..1];
        assert_eq!(context.source_text(), "  input\ntext ");
    }

    #[test]
    fn task_notifies_the_new_viewport_and_cancels_on_drop() {
        let ctx = Context::default();
        let (wake, events) = mpsc::channel();
        ctx.set_request_repaint_callback(move |request| {
            wake.send(request.viewport_id).unwrap();
        });
        let (task, sender) = RpcTask::channel("test".into(), ctx);
        let viewport = ViewportId::from_hash_of("detached");
        task.set_viewport(viewport);
        sender.send(RpcEvent::Success(Value::Null));
        assert_eq!(events.try_recv().unwrap(), viewport);
        assert_eq!(
            task.events.try_recv().unwrap(),
            RpcEvent::Success(Value::Null)
        );
        drop(task);
        assert!(sender.is_cancelled());
    }
}
