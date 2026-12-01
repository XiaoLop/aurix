use eframe::egui::{
    self, Context, Key, Modifiers, Ui, ViewportBuilder, ViewportCommand, ViewportId, vec2,
};

use crate::platform::WorkArea;

use super::ISLAND_BG;

const TITLE: &str = "AURIX 设置与工具中心";

#[derive(Default)]
pub struct SettingsCenter {
    open: bool,
    placement: Option<WorkArea>,
    focus: bool,
}

impl SettingsCenter {
    pub fn open(&mut self, area: WorkArea) {
        if !self.open {
            self.placement = Some(area);
        }
        self.open = true;
        self.focus = true;
    }

    pub fn show(&mut self, ctx: &Context, mut draw: impl FnMut(&mut Ui)) {
        if !self.open {
            return;
        }
        let size = vec2(620.0, 550.0);
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("aurix-settings"),
            ViewportBuilder::default()
                .with_title(TITLE)
                .with_inner_size(size)
                .with_min_inner_size(vec2(400.0, 320.0))
                .with_drag_and_drop(false),
            |ctx, _| {
                if let Some(area) = self.placement {
                    let title = TITLE.encode_utf16().chain([0]).collect::<Vec<_>>();
                    if area.place_named(&title, area.logical().center() - size / 2.0) {
                        self.placement = None;
                    }
                }
                if std::mem::take(&mut self.focus) {
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                }
                if ctx.input_mut(|input| {
                    input.viewport().close_requested()
                        || input.consume_key(Modifiers::NONE, Key::Escape)
                }) {
                    self.open = false;
                    ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                    ctx.request_repaint_of(ViewportId::ROOT);
                    return;
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::NONE.fill(ISLAND_BG).inner_margin(22))
                    .show(ctx, |ui| {
                        ui.heading("设置与工具中心");
                        ui.add_space(12.0);
                        egui::ScrollArea::vertical().show(ui, &mut draw);
                    });
            },
        );
    }
}
