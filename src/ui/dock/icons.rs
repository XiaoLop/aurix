//! One worker for the visible Dock items and external drop previews. Only texture
//! uploads run on the UI thread; Shell extraction and resampling can block.
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError},
    thread,
};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions, ViewportId};

use super::{Target, platform, resize_icon};

const QUEUE_SIZE: usize = 32;
const SPARE_ICONS: usize = 24;

struct Job {
    target: Target,
    pixels: u32,
    reply: mpsc::Sender<Option<ColorImage>>,
    ctx: Context,
}

impl Job {
    fn load(self) {
        let image = match self.target {
            Target::Builtin(app) => platform::builtin_icon(app),
            Target::Path(path) => platform::app_icon(&path),
            Target::Separator => None,
        };
        let _ = self.reply.send(resize_icon(self.pixels, image));
        self.ctx.request_repaint_of(ViewportId::ROOT);
    }
}

struct Entry {
    pixels: u32,
    texture: Option<TextureHandle>,
    pending: Option<Receiver<Option<ColorImage>>>,
    last_used: u64,
}

#[derive(Default)]
pub(super) struct Icons {
    entries: HashMap<Target, Entry>,
    worker: Option<SyncSender<Job>>,
    frame: u64,
}

impl Icons {
    pub fn begin_frame(&mut self, pinned: usize) {
        // Allow room for the whole catalog and recent previews. Trim cold entries in batches.
        if self.entries.len() > pinned + SPARE_ICONS {
            self.entries.retain(|_, e| e.last_used == self.frame);
        }
        self.frame = self.frame.wrapping_add(1);
    }

    pub fn texture(&self, target: &Target) -> Option<&TextureHandle> {
        self.entries.get(target)?.texture.as_ref()
    }

    pub fn request(&mut self, ctx: &Context, target: &Target, pixels: u32) {
        if let Some(entry) = self.entries.get_mut(target) {
            entry.last_used = self.frame;
            if entry.pixels == pixels {
                let Some(rx) = &entry.pending else { return };
                match rx.try_recv() {
                    Ok(image) => {
                        entry.pending = None;
                        entry.texture = image.map(|image| {
                            ctx.load_texture("dock-app", image, TextureOptions::LINEAR)
                        });
                        return;
                    }
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => self.worker = None,
                }
            }
        }
        if self.worker.is_none() {
            let (tx, rx) = mpsc::sync_channel(QUEUE_SIZE);
            if let Err(error) = thread::Builder::new()
                .name("dock-icons".into())
                .spawn(move || rx.into_iter().for_each(Job::load))
            {
                eprintln!("[Dock] 无法启动图标加载线程：{error}");
                return;
            }
            self.worker = Some(tx);
        }
        let (reply, pending) = mpsc::channel();
        let job = Job {
            target: target.clone(),
            pixels,
            reply,
            ctx: ctx.clone(),
        };
        match self.worker.as_ref().unwrap().try_send(job) {
            Ok(()) => {
                // Dropping the old receiver discards a late response from a different DPI.
                let texture = self.entries.remove(target).and_then(|e| e.texture);
                self.entries.insert(
                    target.clone(),
                    Entry {
                        pixels,
                        texture,
                        pending: Some(pending),
                        last_used: self.frame,
                    },
                );
            }
            Err(TrySendError::Full(_)) => {} // A queued job will wake us to retry.
            Err(TrySendError::Disconnected(_)) => {
                self.worker = None;
                ctx.request_repaint_of(ViewportId::ROOT);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Color32;

    #[test]
    fn coalesces_requests_and_ignores_stale_dpi_and_replaced_paths() {
        let ctx = Context::default();
        let (tx, rx) = mpsc::sync_channel(2);
        let mut icons = Icons {
            worker: Some(tx),
            ..Default::default()
        };
        let app = Target::Path("a.lnk".into());
        let other = Target::Path("b.lnk".into());
        icons.request(&ctx, &app, 36);
        icons.request(&ctx, &app, 36);
        let old = rx.try_recv().unwrap();
        assert!(rx.try_recv().is_err());
        assert!(icons.texture(&app).is_none());
        icons.request(&ctx, &app, 72);
        assert!(old.reply.send(None).is_err());
        let new = rx.try_recv().unwrap();
        new.reply
            .send(Some(ColorImage::filled([72, 72], Color32::GREEN)))
            .unwrap();
        icons.request(&ctx, &app, 72);
        assert_eq!(icons.texture(&app).unwrap().size(), [72, 72]);
        icons.request(&ctx, &other, 72);
        assert!(icons.texture(&other).is_none());
        rx.try_recv().unwrap().reply.send(None).unwrap();
        icons.request(&ctx, &other, 72);
        icons.request(&ctx, &other, 72);
        assert!(
            rx.try_recv().is_err(),
            "missing icons should also be cached"
        );
    }
}
