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
pub(crate) mod process;
#[cfg(test)]
mod tests;

const MAX: usize = 65536;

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
    ctx: Context,
}
struct Panel {
    command: CommandId,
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
    fn poll(&mut self, registry: &Registry, ctx: &Context) {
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
                return self.close();
            }
            let Ok(req) = self.incoming.try_recv() else {
                break;
            };
            if req.session != self.token || req.id == 0 {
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
        panels.retain(|p| !p.thread.is_finished());
        panels.is_empty()
    }
}
impl Registry {
    pub fn poll_webviews(&self, ctx: &Context) {
        let mut panels = self.webviews.0.lock().unwrap();
        panels.retain_mut(|p| {
            if p.thread.is_finished() {
                return false;
            }
            p.poll(self, ctx);
            true
        });
    }
    pub fn open_webview(
        &self,
        id: &CommandId,
        query: &str,
        has_attachments: bool,
        ctx: &Context,
    ) -> Result<bool, String> {
        let (plugin, _) = self.command(id)?;
        let m = &plugin.manifest;
        let Frontend::Webview {
            width,
            height,
            resizable,
            methods,
            ..
        } = &m.frontend
        else {
            return Ok(false);
        };
        if has_attachments {
            return Err("WebView 暂不支持附件，请移除附件后重试".into());
        }
        self.authorize(id)?;
        if query.len() > 8192 {
            return Err("WebView 输入最多为 8 KiB".into());
        }
        let mut panels = self.webviews.0.lock().unwrap();
        panels.retain(|p| !p.thread.is_finished());
        for old in panels.iter_mut().filter(|p| p.command.plugin == id.plugin) {
            old.close();
        }
        if panels.len() >= 4 {
            return Err("请先关闭其他 WebView 窗口或稍后重试".into());
        }
        let token =
            unsafe { windows::Win32::System::Com::CoCreateGuid() }.map_err(|e| e.to_string())?;
        let token = format!("{:032x}", token.to_u128());
        let origin = format!(
            "https://p-{}.aurix.invalid/",
            &install::package::digest(m.id.as_bytes())[..32]
        );
        let dark = ctx.style().visuals.dark_mode;
        let (incoming, rx) = mpsc::sync_channel(16);
        let (tx, outgoing) = mpsc::sync_channel(64);
        let stop = Arc::new(AtomicBool::new(false));
        let window = Window {
            title: format!("AURIX · {} ({})", m.name, m.id),
            width: width.unwrap_or(900),
            height: height.unwrap_or(600),
            resizable: resizable.unwrap_or(true),
            assets: plugin.web_assets.clone(),
            origin,
            init: json!({
                "session": token, "command": id.command, "query": query,
                "dark": dark, "methods": methods, "theme": web_theme(),
            }),
            incoming,
            outgoing,
            stop: stop.clone(),
            ctx: ctx.clone(),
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
                window.ctx.request_repaint();
            })
            .map_err(|e| e.to_string())?;
        panels.push(Panel {
            command: id.clone(),
            token,
            last: 0,
            task: None,
            incoming: rx,
            outgoing: tx,
            stop,
            thread,
            dark,
        });
        Ok(true)
    }
}
