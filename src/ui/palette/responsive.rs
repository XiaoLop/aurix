use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use eframe::egui::Context;

use super::commands::Commands;
use crate::plugins::{CommandId, Registry, Task, TaskEvent, Trigger};

const INPUT_DELAY: Duration = Duration::from_millis(120);

#[derive(Default)]
pub(super) struct ResponsiveCommands {
    query: Option<String>,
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
    pub fn result(&self, id: &CommandId) -> Option<&Result<String, String>> {
        self.results.get(id).map(|(_, result)| result)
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
        let input_changed = query != self.query.as_deref()
            || commands.attachment_revision() != self.attachment_revision;
        if input_changed || registry.revision() != self.registry_revision {
            self.query = query.map(str::to_owned);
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
                    .matching(query, &commands.attachments())
                    .into_iter()
                    .filter(|command| command.trigger == Trigger::Responsive)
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
                    Ok(TaskEvent::Result(text)) if !text.trim().is_empty() => Some(Ok(text)),
                    Ok(TaskEvent::Error(error)) => Some(Err(error)),
                    Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                    _ => None,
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
