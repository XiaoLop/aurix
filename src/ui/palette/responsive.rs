use std::{
    borrow::Cow,
    collections::HashMap,
    time::{Duration, Instant},
};

use eframe::egui::{Color32, Context};

use super::commands::Commands;
use crate::plugins::{CommandId, Registry, Task, TaskEvent, Trigger};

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

pub(super) fn preview_color(id: &CommandId, text: &str) -> Option<Color32> {
    if !id.is_color_preview() {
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
    attachment_revision: u64,
    scheduled: Option<(Instant, Vec<CommandId>)>,
    tasks: Vec<PreviewTask>,
    results: HashMap<CommandId, Result<String, String>>,
}

struct PreviewTask {
    id: CommandId,
    task: Task,
    obsolete: bool,
}

impl ResponsiveCommands {
    pub fn result(&self, id: &CommandId) -> Option<&Result<String, String>> {
        self.results.get(id)
    }

    pub fn update(
        &mut self,
        query: Option<&str>,
        commands: &Commands,
        registry: &Registry,
        ctx: &Context,
    ) {
        let query = query.map(str::trim).filter(|query| !query.is_empty());
        let now = Instant::now();
        if query != self.query.as_deref()
            || commands.attachment_revision() != self.attachment_revision
        {
            self.query = query.map(str::to_owned);
            self.attachment_revision = commands.attachment_revision();
            self.results.clear();
            for preview in &mut self.tasks {
                preview.obsolete = true;
                preview.task.cancel();
            }
            self.scheduled = query.and_then(|query| {
                let ids: Vec<_> = registry
                    .matching(query, &commands.attachments())
                    .into_iter()
                    .filter(|command| command.trigger == Trigger::Responsive)
                    .map(|command| command.id)
                    .collect();
                (!ids.is_empty()).then_some((now + INPUT_DELAY, ids))
            });
        }

        self.tasks.retain(|preview| {
            loop {
                let result = match preview.task.events.try_recv() {
                    Ok(TaskEvent::Progress(_)) => continue,
                    Ok(TaskEvent::Result(text)) if !text.is_empty() => Some(Ok(text)),
                    Ok(TaskEvent::Error(error)) => Some(Err(error)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                    _ => None,
                };
                if !preview.obsolete
                    && let Some(result) = result
                {
                    self.results.insert(preview.id.clone(), result);
                }
                return false;
            }
        });

        // Wait for cancelled workers to exit before launching another set of previews.
        if let (Some(query), Some((deadline, _))) = (query, &self.scheduled)
            && self.tasks.is_empty()
        {
            if *deadline > now {
                ctx.request_repaint_after(*deadline - now);
                return;
            }
            let (_, ids) = self.scheduled.take().unwrap();
            let attachments = commands.attachments();
            for id in ids {
                match registry.start(
                    id.clone(),
                    query.to_owned(),
                    attachments.iter().map(|item| (*item).clone()).collect(),
                    ctx.clone(),
                ) {
                    Ok(task) => self.tasks.push(PreviewTask {
                        id,
                        task,
                        obsolete: false,
                    }),
                    Err(error) => {
                        self.results.insert(id, Err(error));
                    }
                }
            }
        }
    }
}
