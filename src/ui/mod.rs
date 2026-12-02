use eframe::egui::{self, Color32, Context, FontData, FontFamily, Key, Modifiers, Stroke};

mod capture;
mod capture_result;
mod dock;
mod palette;
mod preview;
mod settings;
mod shelf;
mod widgets;

pub use capture::{CaptureMode, ImageAction};
pub use capture_result::CaptureResult;
pub use dock::Dock;
pub use palette::Palette;
pub use settings::{
    AppearanceSettings, PluginSettings, PluginSettingsAction, SettingsCenter, SettingsSection,
    ShortcutSettings,
};
pub use shelf::Shelf;

const ISLAND_BG: Color32 = Color32::from_rgb(12, 13, 17);
const ISLAND_SURFACE: Color32 = Color32::from_rgb(20, 22, 29);
const ISLAND_HOVER: Color32 = Color32::from_rgb(29, 32, 42);
const ISLAND_ACTIVE: Color32 = Color32::from_rgb(31, 41, 56);
const ISLAND_FIELD: Color32 = Color32::from_rgb(16, 18, 24);
const RIM: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 46);
const RIM_SOFT: Color32 = Color32::from_rgba_unmultiplied_const(255, 255, 255, 18);
const TEXT: Color32 = Color32::from_rgb(245, 247, 252);
const MUTED: Color32 = Color32::from_rgb(150, 158, 176);
const DIM: Color32 = Color32::from_rgb(98, 106, 124);
const MINT: Color32 = Color32::from_rgb(110, 231, 183);
const CYAN: Color32 = Color32::from_rgb(96, 195, 255);
const VIOLET: Color32 = Color32::from_rgb(176, 148, 255);
const AMBER: Color32 = Color32::from_rgb(251, 191, 108);
const CORAL: Color32 = Color32::from_rgb(251, 113, 133);

pub fn configure(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(egui::Visuals {
        override_text_color: Some(TEXT),
        selection: egui::style::Selection {
            bg_fill: ISLAND_ACTIVE,
            stroke: Stroke::new(1.0_f32, MINT),
        },
        ..egui::Visuals::dark()
    });
    if let Some(windows) = std::env::var_os("WINDIR") {
        let fonts_dir = std::path::PathBuf::from(windows).join("Fonts");
        let mut fonts = egui::FontDefinitions::default();
        let mut loaded_count = 0_usize;
        for (name, file) in [("Segoe UI", "segoeui.ttf"), ("Microsoft YaHei", "msyh.ttc")] {
            if let Ok(bytes) = std::fs::read(fonts_dir.join(file)) {
                fonts
                    .font_data
                    .insert(name.into(), FontData::from_owned(bytes).into());
                fonts
                    .families
                    .entry(FontFamily::Proportional)
                    .or_default()
                    .push(name.into());
                if name == "Microsoft YaHei" {
                    fonts.families.entry(FontFamily::Monospace).or_default().push(name.into());
                }
                loaded_count += 1;
            }
        }
        if loaded_count > 0 {
            if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
                // Keep Segoe UI / Microsoft YaHei ahead of built-in fallback fonts.
                list.rotate_right(loaded_count);
            }
            ctx.set_fonts(fonts);
        }
    }
}

pub enum Action {
    OpenApp(crate::catalog::AppId),
    OpenShelfItem(crate::shelf::ShelfItemId),
    OpenIndexedApp(crate::platform::SearchTarget, String),
    OpenSearchUrl(String),
    RunCommand(crate::plugins::CommandId, String),
    CopyCommandResult(String),
    CopyResponsiveResult(crate::plugins::CommandId, String),
    SwitchWindow(crate::platform::WindowTarget),
    Capture(CaptureMode),
    Image(ImageAction),
    OpenSettings,
    Hide,
    Quit,
}

pub fn window_keys(ctx: &Context) -> Option<Action> {
    ctx.input_mut(|input| {
        if input.consume_key(Modifiers::CTRL, Key::Q) {
            Some(Action::Quit)
        } else if input.consume_key(Modifiers::NONE, Key::Escape) {
            Some(Action::Hide)
        } else {
            None
        }
    })
}

fn child_window_keys(ctx: &Context) -> Option<Action> {
    window_keys(ctx)
        .or_else(|| ctx.input(|input| input.viewport().close_requested().then_some(Action::Hide)))
}
