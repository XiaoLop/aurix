use eframe::egui::{
    self, Context, Key, Modifiers, Ui, ViewportBuilder, ViewportCommand, ViewportId, vec2,
};

use crate::{
    platform::{self, Hotkey, Shortcut, ShortcutAction, WorkArea},
    storage::Settings,
};

use super::{CORAL, ISLAND_BG, MINT, MUTED};
pub use plugins::{PluginSettings, PluginSettingsAction};

const TITLE: &str = "AURIX 设置与工具中心";

#[derive(Default)]
pub struct SettingsCenter {
    open: bool,
    placement: Option<WorkArea>,
    focus: bool,
}

impl SettingsCenter {
    pub fn is_open(&self) -> bool {
        self.open
    }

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

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Appearance {
    pub shelf: bool,
    pub system_usage: bool,
    pub power_saving: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            shelf: true,
            system_usage: true,
            power_saving: false,
        }
    }
}

impl Appearance {
    fn load(settings: &Settings) -> std::io::Result<Self> {
        let defaults = Self::default();
        let read = |key, default| -> std::io::Result<bool> {
            Ok(settings
                .get(key)?
                .and_then(|value| value.parse().ok())
                .unwrap_or(default))
        };
        Ok(Self {
            shelf: read("appearance.shelf", defaults.shelf)?,
            system_usage: read("appearance.system_usage", defaults.system_usage)?,
            power_saving: read("appearance.power_saving", defaults.power_saving)?,
        })
    }

    fn save(self, settings: &mut Settings) -> std::io::Result<()> {
        settings.save(&[
            ("appearance.shelf", self.shelf.to_string().as_str()),
            (
                "appearance.system_usage",
                self.system_usage.to_string().as_str(),
            ),
            (
                "appearance.power_saving",
                self.power_saving.to_string().as_str(),
            ),
        ])
    }
}

pub struct AppearanceSettings {
    pub appearance: Appearance,
    appearance_error: Option<String>,
    startup: std::io::Result<bool>,
    startup_error: Option<String>,
}

impl AppearanceSettings {
    pub fn load(settings: Option<&Settings>) -> Self {
        let stored = settings.map(Appearance::load).transpose();
        let (appearance, appearance_error) = match stored {
            Ok(appearance) => (appearance.unwrap_or_default(), None),
            Err(error) => (Appearance::default(), Some(error.to_string())),
        };
        Self {
            appearance,
            appearance_error,
            startup: Ok(false),
            startup_error: None,
        }
    }

    pub fn refresh_startup(&mut self) {
        self.startup = platform::startup_enabled();
        self.startup_error = None;
    }

    pub fn draw(&mut self, ui: &mut Ui, settings: Option<&mut Settings>) {
        ui.strong("外观");
        let mut next = self.appearance;
        ui.add_enabled_ui(settings.is_some(), |ui| {
            ui.checkbox(&mut next.shelf, "显示资源架");
            ui.checkbox(&mut next.system_usage, "在资源架显示系统监控");
            ui.checkbox(&mut next.power_saving, "节能动画")
                .on_hover_text("静置时停止 Logo、状态指示和频谱动画");
        });
        if let Some(settings) = settings
            && next != self.appearance
        {
            match next.save(settings) {
                Ok(()) => {
                    self.appearance = next;
                    self.appearance_error = None;
                }
                Err(error) => self.appearance_error = Some(error.to_string()),
            }
        }
        if let Some(error) = &self.appearance_error {
            ui.colored_label(CORAL, error);
        }
        ui.separator();
        ui.strong("启动");
        match &mut self.startup {
            Ok(current) => {
                let mut new = *current;
                if ui
                    .checkbox(&mut new, "登录 Windows 时在后台启动 AURIX")
                    .changed()
                {
                    match platform::set_startup_enabled(new) {
                        Ok(()) => {
                            *current = new;
                            self.startup_error = None;
                        }
                        Err(error) => self.startup_error = Some(format!("无法更新启动项：{error}")),
                    }
                }
            }
            Err(error) => {
                ui.colored_label(CORAL, format!("无法读取启动项：{error}"));
            }
        }
        if let Some(error) = &self.startup_error {
            ui.colored_label(CORAL, error);
        }
    }
}

#[cfg(test)]
#[test]
fn appearance_defaults_and_all_toggles_round_trip() {
    let mut settings = Settings::open(":memory:".into()).unwrap();
    assert_eq!(Appearance::load(&settings).unwrap(), Appearance::default());
    let changed = Appearance {
        shelf: false,
        system_usage: false,
        power_saving: true,
    };
    changed.save(&mut settings).unwrap();
    assert_eq!(Appearance::load(&settings).unwrap(), changed);
}
mod plugins;
