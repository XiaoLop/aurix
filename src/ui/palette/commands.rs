use eframe::egui::{self, Context, TextureHandle, Ui};

use crate::{
    platform::WindowContext,
    plugins::{Attachment, CommandId, Registry, Task, TaskEvent},
};

use super::super::preview::Preview as PendingPreview;
use super::plugin_panel::{self, CommandTarget, PanelEvent, PluginPanel};

pub const TASK_HEIGHT: f32 = 146.0;
pub(super) const ATTACHMENT_ROW_HEIGHT: f32 = 36.0;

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
    embedded: Option<PluginPanel>,
    detached: Vec<PluginPanel>,
}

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
        let row = if self.attachments.len() > 1 {
            ATTACHMENT_ROW_HEIGHT
        } else {
            0.0
        };
        row + if self.notice.is_some() { 22.0 } else { 0.0 }
    }

    pub fn task_height(&self) -> f32 {
        if self.embedded.is_some() {
            return plugin_panel::HEIGHT;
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
                item.pending = PendingPreview::start(ctx, ctx.viewport_id(), image.clone(), [46, 28]);
            }
            if let Some(color) = item.pending.as_mut().and_then(PendingPreview::take_ready) {
                item.thumbnail = Some(ctx.load_texture(
                    "附件缩略图",
                    color,
                    egui::TextureOptions::LINEAR,
                ));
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
    ) -> bool {
        if self.task.is_some() || self.embedded.is_some() {
            return false;
        }
        let attachments: Vec<_> = self
            .attachments
            .iter()
            .map(|item| item.attachment.clone())
            .collect();
        let window = self.window_context().cloned();
        match registry.start(id.clone(), query.clone(), attachments.clone(), window.as_ref(), ctx.clone()) {
            Ok(task) => {
                self.task = Some(Running {
                    task,
                    target: CommandTarget {
                        id,
                        query,
                        attachments,
                        window,
                    },
                });
                self.status = Some(Status::Running("正在启动命令…".into()));
            }
            Err(error) => self.status = Some(Status::Error(error)),
        }
        ctx.request_repaint();
        self.task.is_some()
    }

    pub fn poll(&mut self) {
        if let Some(panel) = &mut self.embedded {
            panel.poll();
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
                Ok(TaskEvent::View(view)) => {
                    let running = self.task.take().unwrap();
                    let Some(Status::Running(progress)) = self.status.take() else {
                        unreachable!()
                    };
                    let mut panel = PluginPanel::new(running.target, view, running.task, progress);
                    panel.poll();
                    self.embedded = Some(panel);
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

    pub fn draw_task(&mut self, ui: &mut Ui, registry: &Registry, enabled: bool) {
        if let Some(panel) = &mut self.embedded {
            let event = panel.draw_embedded(ui, registry, enabled);
            self.apply_panel_event(event, ui.ctx());
            return;
        }
        let height = self.task_height();
        let Some(status) = &self.status else {
            return;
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
    }

    fn apply_panel_event(&mut self, event: PanelEvent, ctx: &Context) {
        match event {
            PanelEvent::Detach => {
                if let Some(panel) = self.embedded.take() {
                    self.detached.push(panel);
                }
            }
            PanelEvent::Close => self.embedded = None,
            PanelEvent::None => return,
        }
        ctx.request_repaint();
    }

    pub fn show_windows(&mut self, ctx: &Context, registry: &Registry) {
        self.detached.retain_mut(|panel| {
            panel.poll();
            panel.show_window(ctx, registry)
        });
    }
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
