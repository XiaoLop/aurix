//! Detached panels. Only plain data crosses the WebView2 STA boundary.
use super::*;
use aurix_plugin_sdk::RpcEvent;
use eframe::egui::Context;
use serde_json::{Value, json};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
mod browser;
mod closing;
pub(crate) use closing::Open;
use closing::{Closing, Replacement};
mod delivery;
mod shell;
use delivery::Delivery;
pub(crate) mod process;
#[cfg(test)]
mod tests;

const MAX: usize = 65536;

fn guid() -> Result<String, String> {
    let id = unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|e| e.to_string())?;
    Ok(format!("{:032x}", id.to_u128()))
}

use eframe::egui::Color32;
const LIGHT_BG: Color32 = Color32::from_rgb(244, 246, 250);
const LIGHT_BUTTON: Color32 = Color32::from_rgb(237, 240, 244);
const LIGHT_HOVER: Color32 = Color32::from_rgb(227, 232, 239);
const LIGHT_TEXT: Color32 = Color32::from_rgb(24, 33, 48);
const LIGHT_MUTED: Color32 = Color32::from_rgb(83, 100, 120);
const LIGHT_ACCENT: Color32 = Color32::from_rgb(0, 109, 89);

// Serialize the native palette once per window. The bridge switches palettes locally.
fn web_theme() -> Value {
    use aurix_plugin_sdk::theme as t;
    let hex = |c: eframe::egui::Color32| format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b());
    json!({
        "dark": {
            "bg": hex(t::ISLAND_BG), "surface": hex(t::ISLAND_SURFACE),
            "field": hex(t::ISLAND_FIELD), "button": hex(t::BUTTON_BG),
            "hover": hex(t::ISLAND_HOVER), "selected": hex(t::ISLAND_ACTIVE),
            "text": hex(t::TEXT), "muted": hex(t::MUTED), "accent": hex(t::MINT),
            "on-accent": hex(t::ON_MINT), "error": hex(t::CORAL), "warning": hex(t::AMBER),
            "border": format!("rgba(255,255,255,{:.3})", f32::from(t::RIM.a()) / 255.),
        },
        "light": {
            "bg": hex(LIGHT_BG), "surface": "#ffffff", "field": "#ffffff", "button": hex(LIGHT_BUTTON),
            "hover": hex(LIGHT_HOVER), "selected": "#d9f3e9", "text": hex(LIGHT_TEXT), "muted": hex(LIGHT_MUTED),
            "accent": hex(LIGHT_ACCENT), "on-accent": "#ffffff", "border": "#dce2ea",
            "error": "#b3263c", "warning": "#875200"
        },
        "metrics": {
            "control-height": format!("{}px", t::CONTROL_HEIGHT),
            "radius": format!("{}px", t::CONTROL_RADIUS),
            "padding": format!("{}px", t::FIELD_PADDING),
            "body-size": format!("{}px", t::BODY_SIZE),
            "caption-size": format!("{}px", t::CAPTION_SIZE),
            "duration": format!("{}ms", t::INTERACTION_MS),
        }
    })
}

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
    session: String,
    id: u32,
    method: String,
    params: Option<Value>,
}
struct Window {
    title: String,
    width: u32,
    height: u32,
    resizable: bool,
    assets: Arc<HashMap<String, Vec<u8>>>,
    origin: String,
    init: Value,
    incoming: mpsc::SyncSender<Request>,
    outgoing: mpsc::Receiver<Value>,
    stop: Arc<AtomicBool>,
    wake: Arc<dyn Fn() + Send + Sync>,
}
struct Panel {
    closing: Closing,
    command: CommandId,
    delivery: Option<Delivery>,
    token: String,
    last: u32,
    task: Option<(u32, RpcTask)>,
    incoming: mpsc::Receiver<Request>,
    outgoing: mpsc::SyncSender<Value>,
    stop: Arc<AtomicBool>,
    thread: thread::JoinHandle<()>,
    dark: bool,
}
impl Panel {
    fn close(&mut self) {
        self.closing = Closing::default();
        self.stop.store(true, Ordering::Release);
        if let Some((_, task)) = self.task.take() {
            task.cancel();
        }
    }
    fn send(&mut self, id: u32, kind: &str, data: Value) {
        let mut msg = json!({"session":self.token,"id":id,"kind":kind,"data":data});
        if msg.to_string().len() > MAX {
            if let Some((_, task)) = self.task.take() {
                task.cancel();
            }
            msg = json!({"session":self.token,"id":id,"kind":"error","data":"响应过大"});
        }
        if self.outgoing.try_send(msg).is_err() {
            self.close();
        }
    }
    fn poll(&mut self, registry: &Registry, ctx: &Context, notices: &mut Vec<String>) {
        let Ok((plugin, _)) = registry.command(&self.command) else {
            return self.close();
        };
        let Frontend::Webview { methods, .. } = &plugin.manifest.frontend else {
            return self.close();
        };
        let dark = ctx.style().visuals.dark_mode;
        if self.dark != dark {
            self.dark = dark;
            self.send(0, "theme", json!(dark));
        }
        for _ in 0..8 {
            if self.stop.load(Ordering::Acquire) {
                return;
            }
            let Ok(req) = self.incoming.try_recv() else {
                break;
            };
            if req.session != self.token || req.id == 0 {
                continue;
            }
            if self.close_event(&req, ctx, notices) {
                continue;
            }
            if matches!(
                req.method.as_str(),
                "$ready" | "$accept" | "$reject" | "$failed"
            ) {
                if let Some(delivery) = &mut self.delivery
                    && let Some(reason) =
                        delivery.acknowledge(req.id, &req.method, &mut self.command)
                {
                    notices.push(format!("{} · {reason}", plugin.manifest.name));
                }
                continue;
            }
            if req.method == "$cancel" {
                if let Some((id, task)) = &self.task
                    && *id == req.id
                {
                    task.cancel();
                }
                continue;
            }
            if req.id <= self.last {
                continue;
            }
            self.last = req.id;
            // Desktop feedback is independent of the single active backend RPC.
            if req.method == "$toast" {
                if let Some(params) = req.params
                    && let Ok(toast) = serde_json::from_value(params)
                {
                    registry.toast_sender(&self.command).send(toast);
                }
                continue;
            }
            if !methods.contains(&req.method) || self.task.is_some() {
                self.send(req.id, "error", json!("方法未开放或已有任务"));
                continue;
            }
            match registry.call(
                &self.command,
                &req.method,
                req.params.unwrap_or(Value::Null),
                ctx.clone(),
            ) {
                Ok(task) => self.task = Some((req.id, task)),
                Err(_) => self.send(req.id, "error", json!("无法调用，请检查插件配置与授权")),
            }
        }
        for _ in 0..16 {
            let Some((id, task)) = &self.task else { break };
            let id = *id;
            let (kind, data) = match task.events.try_recv() {
                Ok(RpcEvent::Progress(text)) => ("progress", json!(text)),
                Ok(RpcEvent::Stream(value)) => ("stream", value),
                Ok(RpcEvent::Success(value)) => ("result", value),
                Ok(RpcEvent::Cancelled) => ("cancelled", Value::Null),
                Ok(RpcEvent::Error(_)) | Err(mpsc::TryRecvError::Disconnected) => {
                    ("error", json!("插件调用失败，请检查输入和插件日志"))
                }
                Err(mpsc::TryRecvError::Empty) => break,
            };
            if !matches!(kind, "stream" | "progress") {
                self.task = None;
            }
            self.send(id, kind, data);
        }
        self.poll_close(ctx);
        if self.stop.load(Ordering::Acquire) {
            return;
        }
        if !self.closing.busy()
            && self.task.is_none()
            && let Some(data) = self.delivery.as_mut().and_then(Delivery::next)
        {
            self.send(0, "command", data);
        }
        if let Some(delivery) = &mut self.delivery
            && let Some(reason) = delivery.check_timeout(ctx)
        {
            notices.push(format!("{} · {reason}", plugin.manifest.name));
        }
        if self.task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Default)]
pub(super) struct Panels(Mutex<Vec<Panel>>);
impl Panels {
    pub(super) fn retire(&self, ids: Option<&[&str]>) -> bool {
        let mut panels = self.0.lock().unwrap();
        for p in panels
            .iter_mut()
            .filter(|p| ids.is_none_or(|ids| ids.contains(&p.command.plugin())))
        {
            p.close();
        }
        panels.retain(|p| !p.thread.is_finished() || p.closing.approved.is_some());
        panels.is_empty()
    }
}
impl Registry {
    pub(crate) fn has_web_panels(&self) -> bool {
        !self.webviews.0.lock().unwrap().is_empty()
    }

    pub fn poll_webviews(&self, ctx: &Context) -> Vec<String> {
        let mut notices = Vec::new();
        let mut panels = self.webviews.0.lock().unwrap();
        let mut replacements = Vec::new();
        panels.retain_mut(|p| {
            if p.thread.is_finished() {
                if let Some(next) = p.closing.approved.take() {
                    replacements.push(next);
                }
                return false;
            }
            if !p.stop.load(Ordering::Acquire) {
                p.poll(self, ctx, &mut notices);
            }
            if p.stop.load(Ordering::Acquire) {
                ctx.request_repaint_after(Duration::from_millis(30));
            }
            true
        });
        // Hold the slot through retirement and authorization, without re-locking Panels.
        for next in replacements {
            if self.worker_revision(&next.id) == next.revision
                && let Err(error) = self.launch_locked(
                    &mut panels,
                    &next.id,
                    &next.query,
                    false,
                    ctx,
                    Some(next.started),
                )
            {
                notices.push(error);
            }
        }
        notices
    }
    #[cfg(test)]
    pub fn open_webview(
        &self,
        id: &CommandId,
        query: &str,
        has_attachments: bool,
        ctx: &Context,
    ) -> Result<bool, String> {
        Ok(!matches!(
            self.launch_webview(id, query, has_attachments, ctx)?,
            Open::Other
        ))
    }

    pub(crate) fn launch_webview(
        &self,
        id: &CommandId,
        query: &str,
        has_attachments: bool,
        ctx: &Context,
    ) -> Result<Open, String> {
        let mut panels = self.webviews.0.lock().unwrap();
        panels.retain(|p| !p.thread.is_finished() || p.closing.approved.is_some());
        self.launch_locked(&mut panels, id, query, has_attachments, ctx, None)
    }
    fn launch_locked(
        &self,
        panels: &mut Vec<Panel>,
        id: &CommandId,
        query: &str,
        has_attachments: bool,
        ctx: &Context,
        started: Option<mpsc::Sender<()>>,
    ) -> Result<Open, String> {
        let (plugin, command) = self.command(id)?;
        let m = &plugin.manifest;
        let Frontend::Webview {
            style,
            width,
            height,
            resizable,
            methods,
            ..
        } = &m.frontend
        else {
            return Ok(Open::Other);
        };
        if has_attachments {
            return Err("WebView 暂不支持附件，请移除附件后重试".into());
        }
        self.authorize(id)?;
        if query.len() > 8192 {
            return Err("WebView 输入最多为 8 KiB".into());
        }
        let target = m.windows.as_ref().and_then(|windows| {
            windows
                .iter()
                .find(|w| Some(&w.id) == command.window.as_ref())
        });
        let route = command.route.as_deref().unwrap_or("/");
        for panel in panels.iter_mut().filter(|p| p.command.plugin == id.plugin) {
            let Some(w) = target else {
                if panel.closing.busy() || panel.stop.load(Ordering::Acquire) || started.is_some() {
                    return Err("窗口正在关闭，请稍后重试".into());
                }
                let (tx, rx) = mpsc::channel();
                panel.send(0, "activate", Value::Null);
                panel.request_close(
                    Some(Replacement {
                        id: id.clone(),
                        query: query.into(),
                        revision: self.worker_revision(id),
                        started: tx,
                    }),
                    ctx,
                );
                return Ok(Open::Pending(rx));
            };
            if w.instance == InstancePolicy::Single
                && !panel.stop.load(Ordering::Acquire)
                && let Some(delivery) = &mut panel.delivery
                && delivery.window == w.id
            {
                if panel.closing.busy() {
                    return Err("窗口正在确认关闭，请稍后重试".into());
                }
                delivery.enqueue(id, route, query)?;
                panel.send(0, "activate", Value::Null);
                ctx.request_repaint();
                return Ok(Open::Started);
            }
        }
        if panels.len() >= 4 {
            return Err("请先关闭其他 WebView 窗口或稍后重试".into());
        }
        let token = guid()?;
        let origin = format!(
            "https://p-{}.aurix.invalid/",
            &install::package::digest(m.id.as_bytes())[..32]
        );
        let dark = ctx.style().visuals.dark_mode;
        let (incoming, rx) = mpsc::sync_channel(16);
        let (tx, outgoing) = mpsc::sync_channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let mut init = json!({
            "session": token, "command": id.command, "query": query,
            "canToast": self.permits(id, "notification"),
            "style":style, "dark": dark, "methods": methods, "theme": web_theme(),
        });
        let delivery = target
            .map(|w| Delivery::new(w, id, &mut init, route))
            .transpose()?;
        // Keep the identity suffix intact in Win32's NUL-terminated window text.
        let title: String = target
            .and_then(|w| w.title.as_ref())
            .unwrap_or(&m.name)
            .chars()
            .filter(|c| !c.is_control())
            .take(1024)
            .collect();
        let window = Window {
            title: format!("AURIX · {title} ({})", m.id),
            width: target.and_then(|w| w.width).or(*width).unwrap_or(900),
            height: target.and_then(|w| w.height).or(*height).unwrap_or(600),
            resizable: target
                .and_then(|w| w.resizable)
                .or(*resizable)
                .unwrap_or(true),
            assets: plugin.web_assets.clone(),
            origin,
            init,
            incoming,
            outgoing,
            stop: stop.clone(),
            wake: self.launcher_wake.clone().unwrap_or_else(|| {
                let ctx = ctx.clone();
                Arc::new(move || ctx.request_repaint_of(eframe::egui::ViewportId::ROOT))
            }),
        };
        let plugin_id = m.id.clone();
        let thread = thread::Builder::new()
            .name(format!("webview-{plugin_id}"))
            .spawn(move || {
                if let Err(error) = process::run(&window)
                    && !window.stop.load(Ordering::Acquire)
                {
                    log_diagnostics(&[format!("{plugin_id} WebView: {error}")]);
                    #[cfg(not(test))]
                    let _ = thread::Builder::new().spawn(|| {
                        crate::platform::show_error(concat!(
                            "无法打开插件页面，请安装或更新 ",
                            "Microsoft Edge WebView2 Runtime，检查组件及插件日志。"
                        ))
                    });
                    #[cfg(test)]
                    eprintln!("WebView: {error}");
                }
                window.stop.store(true, Ordering::Release);
                (window.wake)();
            })
            .map_err(|e| e.to_string())?;
        panels.push(Panel {
            closing: Closing::new(started),
            command: id.clone(),
            delivery,
            token,
            last: 0,
            task: None,
            incoming: rx,
            outgoing: tx,
            stop,
            thread,
            dark,
        });
        Ok(Open::Started)
    }
}
