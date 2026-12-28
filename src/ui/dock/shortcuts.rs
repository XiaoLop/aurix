//! The Shell may block on a network shortcut. Keep both metadata and COM calls off
//! the UI thread and independent of the window scan used by `@` search.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{Context, ViewportId};

use crate::{catalog::Item, platform};

type Resolved = HashMap<PathBuf, (SystemTime, PathBuf)>;

#[derive(Default)]
pub(super) struct Shortcuts {
    resolved: Arc<Resolved>,
    pending: Option<Receiver<Resolved>>,
    last_check: Option<Instant>,
}

impl Shortcuts {
    pub fn executable<'a>(&'a self, source: &'a Path) -> &'a Path {
        self.resolved
            .get(source)
            .map_or(source, |(_, exe)| exe.as_path())
    }

    pub fn update(&mut self, ctx: &Context, items: &[Item], scanned: bool) -> bool {
        let mut changed = false;
        if let Some(pending) = &self.pending {
            match pending.try_recv() {
                Ok(result) => {
                    changed = *self.resolved != result;
                    self.resolved = Arc::new(result);
                    self.pending = None;
                }
                Err(TryRecvError::Disconnected) => self.pending = None,
                Err(TryRecvError::Empty) => return false,
            }
        }
        if !scanned
            || self
                .last_check
                .is_some_and(|t| t.elapsed() < Duration::from_secs(4))
        {
            return changed;
        }
        self.last_check = Some(Instant::now());
        let paths: Vec<_> = items
            .iter()
            .filter_map(|item| item.target.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
            })
            .map(Path::to_owned)
            .collect();
        if paths.is_empty() {
            self.resolved = Arc::default();
            return changed;
        }
        let previous = self.resolved.clone();
        let (send, recv) = mpsc::channel();
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("dock-shortcuts".into())
            .spawn(move || {
                let result = paths
                    .into_iter()
                    .filter_map(|path| {
                        let modified = path.metadata().and_then(|m| m.modified()).ok()?;
                        let exe = match previous.get(&path) {
                            Some((stamp, exe)) if *stamp == modified => exe.clone(),
                            _ => platform::resolve_shortcut(&path)?,
                        };
                        Some((path, (modified, exe)))
                    })
                    .collect();
                let changed = *previous != result;
                if send.send(result).is_ok() && changed {
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
            }) {
            Ok(_) => self.pending = Some(recv),
            Err(error) => eprintln!("[Dock] 无法解析快捷方式：{error}"),
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_response_never_redirects_an_edited_pin() {
        let ctx = Context::default();
        let mut cache = Shortcuts::default();
        let old = Path::new("a.lnk");
        let edited = Path::new("b.lnk");
        let (send, recv) = mpsc::channel();
        cache.pending = Some(recv);
        assert!(!cache.update(&ctx, &[], false));
        send.send(HashMap::from([(
            old.to_owned(),
            (SystemTime::UNIX_EPOCH, "a.exe".into()),
        )]))
        .unwrap();
        assert!(cache.update(&ctx, &[], false));
        assert_eq!(cache.executable(old), Path::new("a.exe"));
        assert_eq!(cache.executable(edited), edited);
        cache.update(&ctx, &[], true);
        assert_eq!(cache.executable(old), old);
    }
}
