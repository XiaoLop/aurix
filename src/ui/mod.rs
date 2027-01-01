use aurix_plugin_sdk::theme::{
    AMBER, CORAL, CYAN, DIM, ISLAND_ACTIVE, ISLAND_BG, ISLAND_FIELD, ISLAND_HOVER,
    ISLAND_SURFACE, MINT, MUTED, RIM, RIM_SOFT, TEXT,
};
use eframe::egui::{self, Color32, Context, FontData, FontFamily, Key, Modifiers, Stroke};

mod capture;
mod capture_result;
mod chrome;
pub(crate) use chrome::{minimize_panel, take_panel_press};
mod dock;
pub(crate) mod drag_card;
mod pinned_editor;
mod palette;
mod preview;
pub(crate) mod settings;
mod shelf;
pub(crate) mod tactile;
pub(crate) mod toast;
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
pub use toast::Toast;

const VIOLET: Color32 = Color32::from_rgb(176, 148, 255);

pub fn configure(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(egui::Visuals {
        override_text_color: Some(TEXT),
        window_fill: ISLAND_SURFACE,
        window_stroke: Stroke::new(1.0_f32, RIM),
        menu_corner_radius: egui::CornerRadius::same(10),
        popup_shadow: egui::epaint::Shadow {
            offset: [0, 5],
            blur: 16,
            spread: 0,
            color: Color32::from_black_alpha(96),
        },
        panel_fill: ISLAND_BG,
        extreme_bg_color: ISLAND_FIELD,
        weak_text_color: Some(MUTED),
        selection: egui::style::Selection {
            bg_fill: ISLAND_ACTIVE,
            stroke: Stroke::new(1.0_f32, MINT),
        },
        ..egui::Visuals::dark()
    });
    ctx.style_mut(|style| {
        aurix_plugin_sdk::theme::apply_typography(style);
        style.animation_time = if crate::platform::reduce_motion() {
            0.
        } else {
            aurix_plugin_sdk::theme::INTERACTION_MS as f32 / 1000.
        };
        // Overlay the scrollbar so content does not shift as a list grows.
        let scroll = &mut style.spacing.scroll;
        scroll.floating = true;
        scroll.floating_allocated_width = 0.;
        scroll.floating_width = 3.;
        scroll.bar_width = 8.;
        scroll.handle_min_length = 28.;
        scroll.foreground_color = true;
        scroll.dormant_background_opacity = 0.;
        scroll.active_background_opacity = 0.;
        scroll.interact_background_opacity = 0.10;
        scroll.dormant_handle_opacity = 0.16;
        scroll.active_handle_opacity = 0.36;
        scroll.interact_handle_opacity = 0.65;
        style.spacing.menu_margin = egui::Margin::symmetric(8, 6);
        style.spacing.tooltip_width = 320.;
        style.interaction.tooltip_delay = 0.35;
        style.interaction.tooltip_grace_time = 0.18;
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
    File(std::path::PathBuf, crate::files::Op),
    Tool(String),
    OpenApp(crate::catalog::AppId),
    OpenShelfItem(crate::shelf::ShelfItemId),
    OpenIndexedApp(crate::platform::SearchTarget, String),
    OpenSearchUrl(String),
    RunCommand(crate::plugins::CommandId, String),
    CompleteCommand,
    DetachPanel,
    CopyCommandResult(Option<crate::plugins::CommandId>, String),
    SwitchWindow(crate::platform::WindowTarget),
    Capture(CaptureMode),
    ToolInk,
    ToolCapture(CaptureMode),
    Image(ImageAction),
    OpenSettings,
    ManageTools,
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

#[cfg(test)]
fn assert_silent_hover(
    ctx: &Context,
    pos: egui::Pos2,
    mut frame: impl FnMut(Vec<egui::Event>) -> egui::FullOutput,
) {
    ctx.style_mut(|style| {
        style.interaction.tooltip_delay = 0.;
        style.interaction.show_tooltips_only_when_still = false;
    });
    frame(vec![egui::Event::PointerMoved(pos)]);
    let output = frame(vec![]);
    assert_eq!(output.platform_output.cursor_icon, egui::CursorIcon::PointingHand);
    assert!(egui::Tooltip::seconds_since_last_tooltip(ctx).is_infinite());
}
