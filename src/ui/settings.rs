use eframe::egui::{
    self, Context, Key, Modifiers, Ui, ViewportBuilder, ViewportCommand, ViewportId, vec2,
};

use crate::{
    platform::{Hotkey, Shortcut, ShortcutAction, WorkArea},
    storage::Settings,
};

use super::{CORAL, ISLAND_BG, MINT, MUTED};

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

pub struct ShortcutSettings {
    fields: [(String, Option<Result<(), String>>); 2],
}

impl ShortcutSettings {
    pub fn load(settings: Option<&Settings>, hotkey: &mut Hotkey) -> Self {
        let fields = ShortcutAction::ALL.map(|action| {
            let default = action.default_shortcut();
            let loaded = settings
                .map(|settings| settings.get(action.settings_key()))
                .transpose()
                .map(Option::flatten);
            let (text, shortcut) = match loaded {
                Ok(Some(text)) => {
                    let parsed = text.parse::<Shortcut>().map_err(str::to_owned);
                    (text, parsed)
                }
                Ok(None) => (default.to_string(), Ok(default)),
                Err(error) => (default.to_string(), Err(error.to_string())),
            };
            let error = shortcut
                .and_then(|shortcut| {
                    hotkey
                        .rebind(action, shortcut, || Ok(()))
                        .map_err(|error| error.to_string())
                })
                .err();
            (text, error.map(Err))
        });
        Self { fields }
    }

    pub fn draw(&mut self, ui: &mut Ui, settings: Option<&mut Settings>, hotkey: &mut Hotkey) {
        ui.strong("全局快捷键");
        ui.colored_label(MUTED, "输入组合键，例如 Ctrl+Alt+A 或 Ctrl+F9。");
        let mut settings = settings;
        for action in ShortcutAction::ALL {
            let (text, status) = &mut self.fields[action as usize];
            egui::Grid::new(action.settings_key())
                .num_columns(3)
                .min_col_width(90.0)
                .show(ui, |ui| {
                    ui.label(action.label());
                    if ui
                        .add_enabled(
                            settings.is_some(),
                            egui::TextEdit::singleline(text).desired_width(190.0),
                        )
                        .changed()
                        && matches!(status, Some(Ok(())))
                    {
                        *status = None;
                    }
                    if let Some(settings) = settings.as_deref_mut()
                        && ui.button("保存").clicked()
                    {
                        *status = Some(save_shortcut(action, text, settings, hotkey));
                    }
                    ui.end_row();
                });
            match status {
                Some(Ok(())) => {
                    ui.colored_label(MINT, "快捷键已生效");
                }
                Some(Err(message)) => {
                    ui.colored_label(CORAL, message.as_str());
                }
                None => {}
            }
        }
    }
}

fn save_shortcut(
    action: ShortcutAction,
    text: &mut String,
    settings: &mut Settings,
    hotkey: &mut Hotkey,
) -> Result<(), String> {
    let shortcut = text.parse::<Shortcut>().map_err(str::to_owned)?;
    let canonical = shortcut.to_string();
    hotkey
        .rebind(action, shortcut, || {
            settings.save(&[(action.settings_key(), &canonical)])
        })
        .map_err(|error| error.to_string())?;
    *text = canonical;
    Ok(())
}
