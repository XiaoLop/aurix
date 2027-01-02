use std::{
    borrow::Cow,
    collections::HashMap,
    time::{Duration, Instant},
};

use eframe::egui::{Color32, Context};

use super::{
    commands::Commands,
    suggestions::{Tool, default_params},
};
use crate::plugins::{CommandId, PreviewKind, Registry, Task, TaskEvent};
use crate::search::features::{self, Feature};

const INPUT_DELAY: Duration = Duration::from_millis(120);

pub(super) fn preview_text(text: &str) -> Cow<'_, str> {
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let Some(first) = lines.next() else {
        return Cow::Borrowed("空白文本");
    };
    if let Some(second) = lines.next() {
        return Cow::Owned(format!(
            "{} {} …",
            excerpt(first, 120),
            excerpt(second, 120)
        ));
    }
    excerpt(first, 240)
}

pub(super) fn excerpt(text: &str, max_chars: usize) -> Cow<'_, str> {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => Cow::Owned(format!("{}…", &text[..end])),
        None => Cow::Borrowed(text),
    }
}

pub(super) fn preview_color(preview: Option<PreviewKind>, text: &str) -> Option<Color32> {
    if preview != Some(PreviewKind::Color) {
        return None;
    }
    let hex = text.split_whitespace().next()?.strip_prefix('#')?;
    if hex.len() != 6 {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some(Color32::from_rgb(r, g, b))
}

#[derive(Default)]
pub(super) struct ResponsiveCommands {
    query: Option<String>,
    tool: Option<Tool>,
    category: Option<Feature>,
    attachment_revision: u64,
    registry_revision: u64,
    scheduled: Option<(Instant, Vec<CommandId>)>,
    tasks: Vec<PreviewTask>,
    results: HashMap<CommandId, (u64, Result<String, String>)>,
}

struct PreviewTask {
    id: CommandId,
    task: Task,
    obsolete: bool,
    revision: u64,
}

impl ResponsiveCommands {
    pub fn feature(&self, input: &str) -> Feature {
        if self.query.as_deref() == Some(input)
            && let Some(f) = self.category
        {
            f
        } else {
            features::classify(input)
        }
    }

    pub fn pending(&self) -> bool {
        self.scheduled.is_some() || self.tasks.iter().any(|task| !task.obsolete)
    }

    pub fn result(&self, id: &CommandId) -> Option<&Result<String, String>> {
        self.results.get(id).map(|(_, result)| result)
    }

    pub fn update(
        &mut self,
        query: Option<&str>,
        tool: Option<&Tool>,
        commands: &Commands,
        registry: &Registry,
        ctx: &Context,
    ) {
        let now = Instant::now();
        let input_changed = query != self.query.as_deref()
            || self.tool.as_ref() != tool
            || commands.attachment_revision() != self.attachment_revision;
        if input_changed || registry.revision() != self.registry_revision {
            self.query = query.map(str::to_owned);
            self.category = query.map(features::classify);
            self.tool = tool.cloned();
            self.attachment_revision = commands.attachment_revision();
            self.registry_revision = registry.revision();
            self.results.retain(|id, (revision, _)| {
                !input_changed && *revision == registry.worker_revision(id)
            });
            for preview in &mut self.tasks {
                if input_changed || preview.revision != registry.worker_revision(&preview.id) {
                    preview.obsolete = true;
                    preview.task.cancel();
                }
            }
            self.scheduled = query.and_then(|query| {
                let ids: Vec<_> = registry
                    .matching_for(
                        query,
                        self.feature(query),
                        &commands.attachments(),
                        commands.window_context(),
                        tool.map(|t| &t.id),
                    )
                    .into_iter()
                    .filter(|command| command.auto_preview)
                    .map(|command| command.id)
                    .filter(|id| {
                        !self.results.contains_key(id)
                            && !self
                                .tasks
                                .iter()
                                .any(|task| !task.obsolete && task.id == *id)
                    })
                    .collect();
                (!ids.is_empty()).then_some((now + INPUT_DELAY, ids))
            });
        }

        self.tasks.retain(|preview| {
            loop {
                let result = match preview.task.events.try_recv() {
                    Ok(TaskEvent::Progress(_) | TaskEvent::View(_)) => continue,
                    Ok(TaskEvent::Result(text)) if !text.is_empty() => Some(Ok(text)),
                    Ok(TaskEvent::Error(error)) => Some(Err(error)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                    Ok(TaskEvent::Result(_)) => {
                        Some(Err("当前内容没有可用结果，请检查输入。".into()))
                    }
                    _ => Some(Err("预览已中止，请重新输入。".into())),
                };
                if !preview.obsolete
                    && let Some(result) = result
                {
                    self.results
                        .insert(preview.id.clone(), (preview.revision, result));
                }
                return false;
            }
        });

        if let (Some(query), Some((deadline, _))) = (query, &self.scheduled) {
            if *deadline > now {
                ctx.request_repaint_after(*deadline - now);
                return;
            }
            let (_, ids) = self.scheduled.take().unwrap();
            let attachments = commands.attachments();
            for id in ids {
                let revision = registry.worker_revision(&id);
                match registry.preview(
                    id.clone(),
                    query.to_owned(),
                    tool.map(|t| t.params.clone())
                        .unwrap_or_else(|| default_params(&id, self.feature(query))),
                    attachments.iter().map(|item| (*item).clone()).collect(),
                    commands.window_context(),
                    ctx.clone(),
                ) {
                    Ok(task) => self.tasks.push(PreviewTask {
                        id,
                        task,
                        obsolete: false,
                        revision,
                    }),
                    Err(error) => {
                        self.results.insert(id, (revision, Err(error)));
                    }
                }
            }
        }
    }
}
