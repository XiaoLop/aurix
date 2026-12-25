use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureId, TextureOptions};

use crate::platform::SearchTarget;

type IconBatch = Vec<(SearchTarget, Option<ColorImage>)>;

struct PendingBatch {
    targets: Vec<SearchTarget>,
    icons: Receiver<IconBatch>,
}

#[derive(Default)]
pub(super) struct AppIcons {
    cache: HashMap<SearchTarget, Option<TextureHandle>>,
    requested: Vec<SearchTarget>,
    pending: Option<PendingBatch>,
}

impl AppIcons {
    pub(super) fn poll(&mut self, ctx: &Context) {
        let Some(pending) = &self.pending else {
            return;
        };
        match pending.icons.try_recv() {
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
        if !self.requested.contains(target)
            && !self
                .pending
                .as_ref()
                .is_some_and(|batch| batch.targets.contains(target))
        {
            self.requested.push(target.clone());
        }
        None
    }

    pub(super) fn load_requested(&mut self, ctx: &Context) {
        self.load_requested_with(ctx, SearchTarget::icon);
    }

    fn load_requested_with(
        &mut self,
        ctx: &Context,
        mut icon: impl FnMut(&SearchTarget) -> Option<ColorImage> + Send + 'static,
    ) {
        if self.pending.is_some() || self.requested.is_empty() {
            return;
        }
        let targets = self.requested.clone();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        match thread::Builder::new()
            .name("search-app-icons".into())
            .spawn(move || {
                let icons = targets
                    .into_iter()
                    .map(|target| {
                        let image = icon(&target);
                        (target, image)
                    })
                    .collect();
                let _ = tx.send(icons);
                ctx.request_repaint();
            }) {
            Ok(_) => {
                self.pending = Some(PendingBatch {
                    targets: std::mem::take(&mut self.requested),
                    icons: rx,
                });
            }
            Err(error) => eprintln!("[搜索应用图标] 无法启动加载线程：{error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use eframe::egui::{self, Color32, Modifiers, Pos2, Rect, pos2, vec2};

    use super::*;
    use crate::{platform::IndexedApp, plugins::Registry, ui::Palette};

    #[test]
    fn scrolling_during_a_load_displays_the_next_batch_of_icons() {
        let ctx = Context::default();
        let registry = Registry::default();
        let apps: Vec<_> = (1..=8)
            .map(|index| IndexedApp::new(format!("fixture {index}"), format!("{index}.lnk").into()))
            .collect();
        let mut palette = Palette {
            query: "fixture".into(),
            ..Default::default()
        };
        let (release, gate) = mpsc::channel();
        for app in &apps[..4] {
            palette.app_icons.get(&app.target);
        }
        let mut gate = Some(gate);
        palette.app_icons.load_requested_with(&ctx, move |_| {
            if let Some(gate) = gate.take() {
                let _ = gate.recv();
            }
            None
        });

        let draw = |palette: &mut Palette, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    palette.draw(ctx, &registry, &apps, 1.0, 1.0, 0.0, true, true, crate::AnimationMode::Reduced);
                },
            )
        };
        draw(
            &mut palette,
            vec![egui::Event::PointerMoved(pos2(120.0, 140.0))],
        );
        assert!(palette.app_icons.requested.is_empty());
        draw(
            &mut palette,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, -7.0),
                modifiers: Modifiers::NONE,
            }],
        );
        draw(&mut palette, Vec::new());
        assert_eq!(palette.first_visible, 4);
        assert_eq!(
            palette.app_icons.requested,
            apps[4..]
                .iter()
                .map(|app| app.target.clone())
                .collect::<Vec<_>>()
        );

        let poll_batch = |icons: &mut AppIcons| {
            let deadline = Instant::now() + Duration::from_secs(3);
            while icons.pending.is_some() {
                assert!(Instant::now() < deadline, "等待合成图标超时");
                icons.poll(&ctx);
                thread::sleep(Duration::from_millis(1));
            }
        };
        release.send(()).unwrap();
        poll_batch(&mut palette.app_icons);
        palette
            .app_icons
            .load_requested_with(&ctx, |_| Some(ColorImage::filled([2, 2], Color32::RED)));
        poll_batch(&mut palette.app_icons);
        let texture_ids: Vec<_> = apps[4..]
            .iter()
            .map(|app| palette.app_icons.get(&app.target).unwrap())
            .collect();
        let output = draw(&mut palette, Vec::new());
        let meshes = ctx.tessellate(output.shapes, output.pixels_per_point);
        assert!(texture_ids.into_iter().all(|id| meshes.iter().any(|item| {
            matches!(&item.primitive, egui::epaint::Primitive::Mesh(mesh) if mesh.texture_id == id)
        })));
    }
}
