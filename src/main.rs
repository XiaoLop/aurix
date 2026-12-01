#![windows_subsystem = "windows"]

#[cfg(all(feature = "packaged", not(all(windows, target_arch = "x86_64"))))]
compile_error!("The Windows installer requires an x86_64 Windows build.");

mod catalog;
mod platform;
mod plugins;
mod search;
mod shelf;
mod storage;
mod ui;

use std::{
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Context, Pos2, Rect, Vec2, ViewportBuilder, ViewportCommand as WindowCommand, ViewportId,
    pos2, vec2,
};

const PALETTE: Vec2 = vec2(580.0, 384.0);
const DOCK_WIDTH: f32 = 76.0;
const SHELF: Vec2 = vec2(316.0, 424.0);
const DOCK_TITLE: &str = "AURIX Dock";
const SHELF_TITLE: &str = "AURIX Files";
const SIDE_RADIUS: u8 = 24;
const SIDE_INSET: u8 = 2;
const FOCUS_ATTEMPTS: u8 = 12;

#[derive(Clone, Copy)]
enum Edge {
    Left,
    Right,
}

fn main() {
    let invocation_target = platform::WindowTarget::current_external();
    let events = Rc::new(platform::HotkeyEvents::default());
    let hook_events = Rc::clone(&events);
    let options = eframe::NativeOptions {
        viewport: window("AURIX", PALETTE).with_drag_and_drop(true),
        event_loop_builder: Some(Box::new(move |builder| hook_events.install(builder))),
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "AURIX",
        options,
        Box::new(move |cc| Ok(Box::new(Launcher::new(cc, events, invocation_target)?))),
    ) {
        platform::show_error(&error.to_string());
    }
}

fn window(title: &str, size: Vec2) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(size)
        .with_decorations(false)
        .with_resizable(false)
        .with_taskbar(false)
        .with_always_on_top()
}

struct Launcher {
    hotkey: platform::Hotkey,
    motion: Motion,
    work_area: Rect,
    palette: ui::Palette,
    clipboard_history: Option<platform::ClipboardHistory>,
    invocation_target: Option<platform::WindowTarget>,
    clipboard_restore: Option<ClipboardRestore>,
    window_list: platform::WindowList,
    plugins: Arc<plugins::Registry>,
    app_index: platform::AppIndex,
    catalog: catalog::Catalog,
    shelf_catalog: shelf::Shelf,
    dock: ui::Dock,
    shelf: ui::Shelf,
    windows_visible: bool,
    focus_palette_frames: u8,
    quitting: bool,
    last_palette_position: Option<Pos2>,
    palette_height: f32,
    palette_window: platform::LayeredWindow,
    dock_window: platform::SideWindow,
    shelf_window: platform::SideWindow,
    pending_capture: Option<ui::CaptureMode>,
    capture: Option<platform::Capture>,
    capture_result: Option<ui::CaptureResult>,
    pinned_captures: Vec<platform::PinnedCapture>,
    started_at: Instant,
}

struct ClipboardRestore {
    target: Option<platform::WindowTarget>,
}

impl Launcher {
    fn new(
        cc: &eframe::CreationContext<'_>,
        events: Rc<platform::HotkeyEvents>,
        invocation_target: Option<platform::WindowTarget>,
    ) -> std::io::Result<Self> {
        ui::configure(&cc.egui_ctx);
        let now = Instant::now();
        let hotkey = platform::Hotkey::register(cc, events)?;
        let mut palette = ui::Palette::default();
        palette.set_window_context(invocation_target.and_then(platform::WindowTarget::context));
        let clipboard_history = hotkey
            .start_clipboard_history(&cc.egui_ctx)
            .inspect_err(|error| {
                palette.finish_clipboard_history(Some(format!("剪贴板历史不可用：{error}")));
            })
            .ok();
        let palette_window = hotkey.layered_window();
        let (catalog, error) = catalog::Catalog::load();
        let (shelf_catalog, shelf_error) = shelf::Shelf::load();
        let plugin_root = plugins::resource_root()?.join("plugins");
        let (plugins, diagnostics) = plugins::Registry::load(&plugin_root);
        plugins::log_diagnostics(&diagnostics);
        let mut dock = ui::Dock::default();
        if let Some(error) = error {
            dock.set_notice("无法读取应用列表", error);
        }
        let mut shelf = ui::Shelf::default();
        if let Some(error) = shelf_error {
            shelf.set_notice("无法读取资源架数据", error);
        }
        let mut app_index = platform::AppIndex::default();
        app_index.refresh(&cc.egui_ctx);
        Ok(Self {
            hotkey,
            motion: Motion::new(now),
            work_area: platform::work_area(),
            palette,
            clipboard_history,
            invocation_target,
            clipboard_restore: None,
            window_list: platform::WindowList::default(),
            plugins: Arc::new(plugins),
            app_index,
            catalog,
            shelf_catalog,
            dock,
            shelf,
            windows_visible: true,
            focus_palette_frames: FOCUS_ATTEMPTS,
            quitting: false,
            last_palette_position: None,
            palette_height: PALETTE.y,
            palette_window,
            dock_window: platform::SideWindow::new(DOCK_TITLE),
            shelf_window: platform::SideWindow::new(SHELF_TITLE),
            pending_capture: None,
            capture: None,
            capture_result: None,
            pinned_captures: Vec::new(),
            started_at: now,
        })
    }

    fn quit(&mut self, ctx: &Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(WindowCommand::Close);
    }

    fn change_visibility(&mut self, open: bool, now: Instant) {
        if open && !self.motion.open {
            self.work_area = platform::work_area();
            self.focus_palette_frames = FOCUS_ATTEMPTS;
        } else if !open {
            self.focus_palette_frames = 0;
            self.set_invocation_target(None);
            if let Some(restore) = &mut self.clipboard_restore {
                restore.target = None;
            }
        }
        if open != self.motion.open {
            self.motion.advance(now);
            self.motion.open = open;
            self.motion.reduce_motion = platform::reduce_motion();
        }
    }

    fn set_invocation_target(&mut self, target: Option<platform::WindowTarget>) {
        self.invocation_target = target;
        self.palette
            .set_window_context(target.and_then(platform::WindowTarget::context));
    }

    fn poll_clipboard_history(&mut self, now: Instant) {
        let Some(history) = &self.clipboard_history else {
            return;
        };
        if let Some(entries) = history.take_snapshot() {
            self.palette.set_clipboard_history(entries);
        }
        let events: Vec<_> = history.events().collect();
        for event in events {
            match event {
                platform::HistoryEvent::Unavailable(error) => {
                    self.palette.finish_clipboard_history(Some(error));
                }
                platform::HistoryEvent::Restored(result) => {
                    let target = self
                        .clipboard_restore
                        .take()
                        .and_then(|restore| restore.target);
                    let notice = match result {
                        Ok(sequence) if sequence != platform::clipboard_sequence() => {
                            Some("剪贴板内容已更新，请重新选择历史条目。".into())
                        }
                        Ok(_) if target.is_some_and(platform::paste_into) => {
                            self.change_visibility(false, now);
                            None
                        }
                        Ok(_) => Some("已复制到剪贴板，请在目标窗口粘贴。".into()),
                        Err(error) => Some(error),
                    };
                    self.palette.finish_clipboard_history(notice);
                }
            }
        }
    }

    fn request_capture(&mut self, mode: ui::CaptureMode, now: Instant, ctx: &Context) {
        if self.capture.is_none() {
            self.pending_capture = Some(mode);
            self.change_visibility(false, now);
            ctx.request_repaint();
        }
    }

    fn finish_capture(&mut self, ctx: &Context) {
        let Some(result) = self.capture.as_ref().and_then(platform::Capture::result) else {
            return;
        };
        self.capture = None;
        if let Some(selection) = result {
            if matches!(selection.mode, ui::CaptureMode::Ocr | ui::CaptureMode::Translate) {
                self.capture_result = Some(ui::CaptureResult::new(
                    ctx,
                    selection.image,
                    &self.hotkey,
                    selection.mode,
                ));
                return;
            }
            if let Err(error) = platform::copy_image(&selection.image) {
                platform::show_error(&format!("无法复制截图：{error}"));
            }
            if selection.mode == ui::CaptureMode::Pin {
                match self.hotkey.pin_capture(ctx, &selection) {
                    Ok(pin) => self.pinned_captures.push(pin),
                    Err(error) => platform::show_error(&format!("无法打开贴图：{error}")),
                }
            }
        }
    }
}

impl eframe::App for Launcher {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.quitting {
            return;
        }
        let now = Instant::now();
        let tray_action = self.hotkey.take_tray_action();
        if matches!(tray_action, Some((platform::TrayAction::Exit, _))) {
            self.quit(ctx);
            return;
        }
        self.pinned_captures
            .retain(platform::PinnedCapture::is_open);
        self.finish_capture(ctx);
        self.poll_clipboard_history(now);
        if let Some(invocation) = self.hotkey.take_toggle()
            && self.capture.is_none()
            && self.pending_capture.is_none()
        {
            if !self.motion.open {
                self.set_invocation_target(invocation.target);
                self.app_index.refresh(ctx);
            }
            self.change_visibility(!self.motion.open, now);
        }
        if let Some((platform::TrayAction::Open, invocation)) = tray_action
            && self.capture.is_none()
            && self.pending_capture.is_none()
        {
            if invocation.target.is_some() || !self.motion.open {
                self.set_invocation_target(invocation.target);
            }
            if !self.motion.open {
                self.app_index.refresh(ctx);
                self.change_visibility(true, now);
            }
            self.focus_palette_frames = FOCUS_ATTEMPTS;
        }
        if let Some(invocation) = self.hotkey.take_clipboard_history_open()
            && self.capture.is_none()
            && self.pending_capture.is_none()
        {
            if invocation.target.is_some() || !self.motion.open {
                self.set_invocation_target(invocation.target);
            }
            self.palette.open_clipboard_history();
            self.change_visibility(true, now);
            self.focus_palette_frames = FOCUS_ATTEMPTS;
        }
        if self.hotkey.take_capture() {
            self.request_capture(ui::CaptureMode::Copy, now, ctx);
        }
        if ctx.input(|input| input.viewport().close_requested()) {
            ctx.send_viewport_cmd(WindowCommand::CancelClose);
            self.change_visibility(false, now);
        }
        match ui::window_keys(ctx) {
            Some(ui::Action::Quit) => {
                self.quit(ctx);
                return;
            }
            Some(ui::Action::Hide) => self.change_visibility(false, now),
            _ => {}
        }

        self.motion.advance(now);
        let active = self.motion.open || self.motion.progress > 0.0;
        let paint_palette = active || self.windows_visible;
        if self.windows_visible != active {
            ctx.send_viewport_cmd(WindowCommand::Visible(active));
            self.windows_visible = active;
            if active && !self.pinned_captures.is_empty() {
                // Process the launcher z-order again after the viewport becomes visible.
                ctx.request_repaint();
            }
        }
        if self.motion.progress != f32::from(self.motion.open) {
            ctx.request_repaint();
        } else if active && !self.motion.reduce_motion {
            // Keep Dynamic Island micro-animations alive while visible, idle at 0% CPU when hidden.
            ctx.request_repaint_after(Duration::from_millis(16));
        }

        let time = if self.motion.reduce_motion {
            0.0
        } else {
            now.saturating_duration_since(self.started_at).as_secs_f32()
        };

        if self.dock.has_menu_panel() && ctx.input(|input| input.pointer.any_pressed()) {
            self.dock.close_menu();
            ctx.request_repaint();
        }
        let (drop_hovering, hovered_paths, has_dropped_paths) = self.dock_window.peek_app_drops();
        self.dock.sync_drop_preview(
            &self.catalog,
            self.motion.open,
            drop_hovering,
            &hovered_paths,
            has_dropped_paths,
        );
        let target = Layout::for_area(self.work_area, self.dock.height(&self.catalog));
        let animation_time = if active && !self.motion.reduce_motion {
            0.16
        } else {
            0.0
        };
        let dock_height = ctx.animate_value_with_time(
            egui::Id::new("dock-height"),
            target.dock_height,
            animation_time,
        );
        let layout = Layout::for_area(self.work_area, dock_height.round());
        let palette_slide = self.motion.slide(0.0);
        let palette_morph = self.motion.spring(0.0);
        let palette_opacity = self.motion.opacity(0.0);
        let palette_position = layout.palette - vec2(0.0, (1.0 - palette_slide) * 56.0);
        if self.last_palette_position != Some(palette_position) {
            ctx.send_viewport_cmd(WindowCommand::OuterPosition(palette_position));
            self.last_palette_position = Some(palette_position);
        }
        let mut focus = false;
        if self.motion.open && self.focus_palette_frames > 0 {
            let viewport_focused = ctx.input(|input| input.viewport().focused == Some(true));
            if viewport_focused && self.palette.is_focused(ctx) {
                self.focus_palette_frames = 0;
            } else {
                focus = true;
                if !viewport_focused {
                    ctx.send_viewport_cmd(WindowCommand::Focus);
                }
                self.focus_palette_frames -= 1;
                ctx.request_repaint();
            }
        }
        let clipboard = self.hotkey.take_clipboard();
        if self.motion.open && self.palette.accept_input(ctx, clipboard) {
            self.focus_palette_frames = FOCUS_ATTEMPTS;
            ctx.request_repaint();
        }
        if let Some(windows) = self
            .window_list
            .update(ctx, self.motion.open && self.palette.window_search_open())
        {
            self.palette.set_running_windows(windows);
        }
        let mut action = self.palette.draw(
            ctx,
            &self.plugins,
            self.app_index.apps(),
            palette_opacity,
            palette_morph,
            time,
            self.motion.open,
            focus,
            self.motion.reduce_motion,
        );
        let palette_height = self.palette.viewport_height();
        // Submit the fully transparent last frame before hiding the native window.
        if paint_palette {
            self.palette_window.paint(ctx);
        }
        if self.palette_height != palette_height {
            ctx.send_viewport_cmd(WindowCommand::InnerSize(vec2(PALETTE.x, palette_height)));
            self.palette_height = palette_height;
        }

        let dock_slide = self.motion.slide(0.04);
        let dock_position = layout.dock - vec2((1.0 - dock_slide) * DOCK_WIDTH, 0.0);

        let shelf_slide = self.motion.slide(0.06);
        let shelf_position = layout.shelf + vec2((1.0 - shelf_slide) * SHELF.x, 0.0);

        // Keep both native viewports available so the next wake can reuse their GL surfaces.
        let dock_action = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("aurix-dock"),
            window(DOCK_TITLE, vec2(DOCK_WIDTH, layout.dock_height))
                .with_drag_and_drop(false)
                .with_position(dock_position)
                .with_visible(active)
                .with_active(false),
            |ctx, _| {
                let alpha = self.dock_window.prepare();
                if active {
                    self.dock_window.paint_layered(ctx);
                }
                let drops = self.dock_window.app_drops(ctx).unwrap_or_else(|error| {
                    self.dock.set_notice("无法接收桌面拖放", error);
                    platform::AppDrops::default()
                });
                self.dock.draw(
                    ctx,
                    &mut self.catalog,
                    dock_slide,
                    self.motion.open,
                    alpha,
                    drops,
                )
            },
        );
        let shelf_action = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("aurix-shelf"),
            window(SHELF_TITLE, SHELF)
                .with_drag_and_drop(false)
                .with_position(shelf_position)
                .with_visible(active)
                .with_active(false),
            |ctx, _| {
                let alpha = self.shelf_window.prepare();
                if active {
                    self.shelf_window.paint_layered(ctx);
                }
                if self.dock.has_menu_panel() && ctx.input(|input| input.pointer.any_pressed()) {
                    self.dock.close_menu();
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                let drops = self.shelf_window.app_drops(ctx).unwrap_or_else(|error| {
                    self.shelf.set_notice("无法接收桌面拖放", error);
                    platform::AppDrops::default()
                });
                self.shelf.draw(
                    ctx,
                    &mut self.shelf_catalog,
                    self.motion.open,
                    self.motion.reduce_motion,
                    alpha,
                    drops,
                )
            },
        );
        let panel_action = self.dock.draw_panel(
            ctx,
            &mut self.catalog,
            layout.dock + vec2(DOCK_WIDTH + 8.0, 12.0),
            self.work_area,
            self.motion.open,
        );
        let shelf_panel_action = self.shelf.draw_panel(
            ctx,
            &mut self.shelf_catalog,
            shelf_position,
            self.motion.open,
        );
        action = panel_action
            .or(shelf_panel_action)
            .or(dock_action)
            .or(shelf_action)
            .or(action);
        match action {
            Some(ui::Action::RunCommand(id, query)) => {
                self.palette.run_command(&self.plugins, id, query, ctx);
            }
            Some(ui::Action::CopyCommandResult(text)) => ctx.copy_text(text),
            Some(ui::Action::SwitchWindow(target)) => {
                if target.activate() {
                    self.palette.clear_window_search();
                    self.change_visibility(false, now);
                } else {
                    self.palette.show_window_switch_error();
                }
                ctx.request_repaint();
            }
            Some(ui::Action::RestoreClipboard(id)) => {
                if self.clipboard_restore.is_none() {
                    let restored = self
                        .clipboard_history
                        .as_ref()
                        .ok_or_else(|| "剪贴板历史不可用。".to_owned())
                        .and_then(|history| history.restore(id));
                    match restored {
                        Ok(()) => {
                            self.clipboard_restore = Some(ClipboardRestore {
                                target: self.invocation_target,
                            });
                        }
                        Err(error) => self.palette.finish_clipboard_history(Some(error)),
                    }
                }
                ctx.request_repaint();
            }
            Some(ui::Action::Capture(mode)) => self.request_capture(mode, now, ctx),
            Some(ui::Action::OpenIndexedApp(target, name)) => {
                match target.launch() {
                    Ok(true) => self.change_visibility(false, now),
                    Ok(false) => {}
                    Err(error) => self.palette.show_app_launch_error(&name, &error),
                }
                ctx.request_repaint();
            }
            Some(ui::Action::OpenApp(id)) => {
                if self.dock.launch(&self.catalog, id) {
                    self.change_visibility(false, Instant::now());
                }
                ctx.request_repaint();
            }
            Some(ui::Action::OpenShelfItem(id)) => {
                if self.shelf.launch(&self.shelf_catalog, id) {
                    self.change_visibility(false, Instant::now());
                }
                ctx.request_repaint();
            }
            Some(ui::Action::Hide) => {
                self.change_visibility(false, now);
                ctx.request_repaint();
            }
            Some(ui::Action::Quit) => self.quit(ctx),
            None => {}
        }
        if active {
            self.hotkey.keep_windows_above_pins(
                &self.dock_window,
                &self.shelf_window,
                &self.pinned_captures,
            );
        }
        if let Some(panel) = &self.capture_result
            && !panel.show(ctx, &self.plugins, &self.hotkey)
        {
            self.capture_result = None;
        }
        if !active && let Some(mode) = self.pending_capture.take() {
            match self.hotkey.start_capture(ctx, &self.dock_window, &self.shelf_window, mode) {
                Ok(capture) => self.capture = Some(capture),
                Err(error) => platform::show_error(&format!("无法启动截图：{error}")),
            }
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

struct Layout {
    palette: Pos2,
    dock: Pos2,
    dock_height: f32,
    shelf: Pos2,
}

impl Layout {
    fn for_area(area: Rect, desired_dock_height: f32) -> Self {
        let palette = pos2(area.center().x - PALETTE.x / 2.0, area.top() + 8.0);
        let mut shelf_y = area.center().y - SHELF.y / 2.0;
        let below_palette = palette.y + PALETTE.y + 8.0;
        if area.width() < DOCK_WIDTH + PALETTE.x + SHELF.x + 16.0 {
            let safe_top = below_palette.min(area.bottom() - SHELF.y);
            shelf_y = shelf_y.max(safe_top).max(area.top() + 8.0);
        }

        let dock_top = if palette.x < area.left() + DOCK_WIDTH + 8.0
            && area.bottom() - below_palette >= ui::Dock::MIN_HEIGHT
        {
            below_palette
        } else {
            area.top()
        };
        let dock_height = desired_dock_height.min((area.bottom() - dock_top).max(1.0));
        let dock_y = (area.center().y - dock_height / 2.0).max(dock_top);

        Self {
            palette,
            dock: pos2(area.left(), dock_y),
            dock_height,
            shelf: pos2(area.right() - SHELF.x, shelf_y),
        }
    }
}

#[cfg(test)]
#[test]
fn dock_height_grows_until_it_fills_the_work_area() {
    let area = Rect::from_min_size(pos2(0.0, 30.0), vec2(1280.0, 720.0));
    let short = Layout::for_area(area, 154.0);
    let taller = Layout::for_area(area, 206.0);
    let full = Layout::for_area(area, 900.0);
    assert_eq!(short.dock_height, 154.0);
    assert_eq!(taller.dock_height, 206.0);
    assert!(taller.dock.y < short.dock.y);
    assert_eq!(full.dock.y, area.top());
    assert_eq!(full.dock.y + full.dock_height, area.bottom());
}

struct Motion {
    open: bool,
    progress: f32,
    reduce_motion: bool,
    last_frame: Instant,
}

impl Motion {
    fn new(now: Instant) -> Self {
        Self {
            open: true,
            progress: 0.0,
            reduce_motion: platform::reduce_motion(),
            last_frame: now,
        }
    }

    fn advance(&mut self, now: Instant) {
        let elapsed = now.saturating_duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        if self.reduce_motion {
            self.progress = f32::from(self.open);
        } else if self.open {
            self.progress = (self.progress + elapsed / 0.36).min(1.0);
        } else {
            self.progress = (self.progress - elapsed / 0.24).max(0.0);
        }
    }

    fn delayed(&self, delay: f32) -> f32 {
        ((self.progress - delay) / (1.0 - delay)).clamp(0.0, 1.0)
    }

    /// Monotonic ease-out quartic curve for screen-edge slides (never overshoots off the bezel).
    fn slide(&self, delay: f32) -> f32 {
        let t = self.delayed(delay);
        1.0 - (1.0 - t).powi(4)
    }

    /// Dynamic Island spring-overshoot curve for center capsule morphing.
    fn spring(&self, delay: f32) -> f32 {
        let t = self.delayed(delay);
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let c1 = 1.25_f32;
        let c3 = c1 + 1.0;
        1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
    }

    /// Ramps opacity early so edge windows appear solid while gliding in from outside the screen.
    fn opacity(&self, delay: f32) -> f32 {
        let t = (self.delayed(delay) / 0.32).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}
