use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};

use crate::platform::SearchTarget;

type IconBatch = Vec<(SearchTarget, Option<ColorImage>)>;

#[derive(Default)]
pub(super) struct AppIcons {
    cache: HashMap<SearchTarget, Option<TextureHandle>>,
    requested: Vec<SearchTarget>,
    pending: Option<Receiver<IconBatch>>,
}

impl AppIcons {
    pub(super) fn poll(&mut self, ctx: &Context) {
        let Some(pending) = &self.pending else {
            return;
        };
        match pending.try_recv() {
            Ok(icons) => {
                for (target, image) in icons {
                    let texture = image.map(|image| {
                        ctx.load_texture(format!("{target:?}"), image, TextureOptions::LINEAR)
                    });
                    self.cache.insert(target, texture);
                }
                self.pending = None;
            }
            Err(TryRecvError::Disconnected) => self.pending = None,
            Err(TryRecvError::Empty) => {}
        }
    }

    pub(super) fn get(&mut self, target: &SearchTarget) -> Option<TextureId> {
        if let Some(texture) = self.cache.get(target) {
            return texture.as_ref().map(TextureHandle::id);
        }
        if self.pending.is_none() && !self.requested.contains(target) {
            self.requested.push(target.clone());
        }
        None
    }

    pub(super) fn load_requested(&mut self, ctx: &Context) {
        if self.requested.is_empty() {
            return;
        }
        let targets = std::mem::take(&mut self.requested);
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("search-app-icons".into())
            .spawn(move || {
                let icons = targets
                    .into_iter()
                    .map(|target| {
                        let image = target.icon();
                        (target, image)
                    })
                    .collect();
                let _ = tx.send(icons);
                ctx.request_repaint();
            }) {
            Ok(_) => self.pending = Some(rx),
            Err(error) => eprintln!("[搜索应用图标] 无法启动加载线程：{error}"),
        }
    }
}
