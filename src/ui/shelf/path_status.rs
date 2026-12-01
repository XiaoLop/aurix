use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::Context;

use crate::shelf::ShelfItem;

const REFRESH_INTERVAL: Duration = Duration::from_secs(4);
const MAX_PROBES: usize = 4;

pub(super) struct PathStatus {
    checked: HashMap<PathBuf, (bool, Instant)>,
    in_flight: HashSet<PathBuf>,
    send: Sender<(PathBuf, bool)>,
    results: Receiver<(PathBuf, bool)>,
    was_open: bool,
}

impl Default for PathStatus {
    fn default() -> Self {
        let (send, results) = mpsc::channel();
        Self {
            checked: HashMap::new(),
            in_flight: HashSet::new(),
            send,
            results,
            was_open: false,
        }
    }
}

impl PathStatus {
    pub(super) fn is_missing(&self, path: &Path) -> bool {
        self.checked.get(path).is_some_and(|(exists, _)| !exists)
    }

    pub(super) fn refresh(&mut self, ctx: &Context, items: &[ShelfItem], open: bool) {
        let reopened = open && !self.was_open;
        self.was_open = open;
        if !open {
            return;
        }

        let now = Instant::now();
        if reopened {
            for (_, due) in self.checked.values_mut() {
                *due = now;
            }
        }
        for (path, exists) in self.results.try_iter() {
            self.in_flight.remove(&path);
            self.checked.insert(path, (exists, now + REFRESH_INTERVAL));
        }
        self.checked
            .retain(|path, _| items.iter().any(|item| item.path == *path));

        let mut next_refresh = REFRESH_INTERVAL;
        for item in items {
            let path = &item.path;
            if self.in_flight.contains(path) {
                continue;
            }
            if let Some(&(_, due)) = self.checked.get(path)
                && due > now
            {
                next_refresh = next_refresh.min(due - now);
                continue;
            }
            if self.in_flight.len() == MAX_PROBES {
                break;
            }
            let path = path.clone();
            let probe_path = path.clone();
            let send = self.send.clone();
            let repaint = ctx.clone();
            let viewport = ctx.viewport_id();
            if thread::Builder::new()
                .spawn(move || {
                    let exists = probe_path.exists();
                    if send.send((probe_path, exists)).is_ok() {
                        repaint.request_repaint_of(viewport);
                    }
                })
                .is_ok()
            {
                self.in_flight.insert(path);
            }
        }
        if !items.is_empty() {
            ctx.request_repaint_after(next_refresh);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::ShelfItemKind;

    #[test]
    fn refresh_updates_missing_paths_and_notices_recovery_on_reopen() {
        let path = std::env::temp_dir().join(format!("aurix-path-status-{}", std::process::id()));
        let items = [ShelfItem {
            id: 1,
            path: path.clone(),
            kind: ShelfItemKind::File,
            name: "合成文件".into(),
        }];
        let ctx = Context::default();
        let mut status = PathStatus::default();
        let wait_for_probe = |status: &mut PathStatus| {
            let result = status.results.recv_timeout(Duration::from_secs(5)).unwrap();
            status.send.send(result).unwrap();
            status.refresh(&ctx, &items, true);
        };

        assert!(!status.is_missing(&path));
        status.refresh(&ctx, &items, true);
        wait_for_probe(&mut status);
        assert!(status.is_missing(&path));

        std::fs::write(&path, b"synthetic shelf path").unwrap();
        status.refresh(&ctx, &items, false);
        status.refresh(&ctx, &items, true);
        wait_for_probe(&mut status);
        assert!(!status.is_missing(&path));

        std::fs::remove_file(&path).unwrap();
        status.checked.get_mut(&path).unwrap().1 = Instant::now();
        status.refresh(&ctx, &items, true);
        wait_for_probe(&mut status);
        assert!(status.is_missing(&path));
    }
}
