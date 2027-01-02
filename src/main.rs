#![windows_subsystem = "windows"]

#[cfg(all(feature = "packaged", not(all(windows, target_arch = "x86_64"))))]
compile_error!("The Windows installer requires an x86_64 Windows build.");

mod catalog;
mod drag;
mod files;
mod ink;
mod platform;
mod plugins;
mod search;
mod shelf;
mod storage;
mod ui;
mod updater;

use std::{
    rc::Rc,
    sync::{Arc, RwLock},
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Context, Pos2, Rect, Vec2, ViewportBuilder, ViewportCommand as WindowCommand, ViewportId,
    pos2, vec2,
};

use winit::{
    application::ApplicationHandler,
    event::{StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    window::WindowId,
};

const PALETTE: Vec2 = vec2(580.0, 384.0);
const DOCK_WIDTH: f32 = 76.0;
const SHELF: Vec2 = vec2(316.0, 424.0);
const DOCK_TITLE: &str = "AURIX Dock";
const SHELF_TITLE: &str = "AURIX Files";
const SIDE_RADIUS: u8 = 24;
const SIDE_INSET: u8 = 2;
const FOCUS_ATTEMPTS: u8 = 12;
// Request the next vsynced frame without adding a fixed timer after presentation.
const INTERACTIVE_REPAINT: Duration = Duration::ZERO;
const POWER_REPAINT: Duration = Duration::from_millis(16);
const IDLE_REPAINT: Duration = Duration::from_millis(60);
const ANIMATION_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
enum Edge {
    Left,
    Right,
}

fn install_panic_log() {
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(dir) = platform::data_dir() {
            let _ = std::fs::create_dir_all(&dir);
            let backtrace = std::backtrace::Backtrace::force_capture();
            let entry = format!("{info}\n{backtrace}\n---\n");
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("panic.log"))
                .and_then(|mut file| std::io::Write::write_all(&mut file, entry.as_bytes()));
        }
        default_hook(info);
    }));
}

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--aurix-webview")) {
        plugins::webview::process::child();
    }
    install_panic_log();
    if let Err(error) = platform::packages::enqueue_argument() {
        platform::show_error(&format!("无法接收插件包 {error}"));
    }
    let open_at_start = !std::env::args_os()
        .skip(1)
        .any(|arg| arg == platform::STARTUP_ARGUMENT);
    let instance = match platform::SingleInstance::acquire(open_at_start) {
        Ok(Some(instance)) => instance,
        Ok(None) => return,
        Err(error) => {
            platform::show_error(&format!("无法确认 AURIX 实例：{error}"));
            return;
        }
    };
    let invocation_target = platform::WindowTarget::current_external();
    let events = Rc::new(platform::HotkeyEvents::default());
    let options = eframe::NativeOptions {
        viewport: window("AURIX", PALETTE)
            .with_drag_and_drop(true)
            .with_visible(open_at_start),
        ..Default::default()
    };
    if let Err(error) = run_launcher(options, events, &instance, open_at_start, invocation_target) {
        platform::show_error(&error.to_string());
    } else {
        drop(instance);
        updater::launch_pending();
    }
}

fn run_launcher(
    options: eframe::NativeOptions,
    events: Rc<platform::HotkeyEvents>,
    instance: &platform::SingleInstance,
    open_at_start: bool,
    invocation_target: Option<platform::WindowTarget>,
) -> eframe::Result {
    let mut builder = EventLoop::<eframe::UserEvent>::with_user_event();
    Rc::clone(&events).install(&mut builder);
    let event_loop = builder.build()?;
    let app = eframe::create_native(
        "AURIX",
        options,
        Box::new(|cc| {
            let launcher = Rc::new(std::cell::RefCell::new(Launcher::new(
                cc,
                events,
                instance,
                open_at_start,
                invocation_target,
            )?));
            UI_LAUNCHER.replace(Rc::downgrade(&launcher));
            Ok(Box::new(LauncherApp(launcher)))
        }),
        &event_loop,
    );
    event_loop.run_app(&mut LauncherEvents(app))?;
    Ok(())
}

struct LauncherEvents<T>(T);

impl<T: ApplicationHandler<eframe::UserEvent>> ApplicationHandler<eframe::UserEvent>
    for LauncherEvents<T>
{
    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        // eframe polls after requesting a redraw. A hidden HWND may never receive
        // WM_PAINT to reset it. Consume one poll, then let eframe schedule new work.
        if cause == StartCause::Poll && el.control_flow() == ControlFlow::Poll {
            el.set_control_flow(ControlFlow::Wait);
        }
        self.0.new_events(el, cause);
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.0.resumed(el);
    }

    fn suspended(&mut self, el: &ActiveEventLoop) {
        self.0.suspended(el);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        self.0.window_event(el, id, event);
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: eframe::UserEvent) {
        self.0.user_event(el, event);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        self.0.about_to_wait(el);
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
    updater: Option<updater::Updater>,
    drag: Option<drag::Payload>,
    hotkey: platform::Hotkey,
    motion: Motion,
    pending_dismiss: Option<Instant>,
    work_area: platform::WorkArea,
    palette: ui::Palette,
    invocation_target: Option<platform::WindowTarget>,
    window_list: platform::WindowList,
    tray_scan: bool,
    check_imports: bool,
    scanner: plugins::Scanner,
    plugins: Arc<RwLock<plugins::Registry>>,
    app_index: platform::AppIndex,
    catalog: catalog::Catalog,
    shelf_catalog: shelf::Shelf,
    dock: ui::Dock,
    shelf: ui::Shelf,
    windows_visible: Option<bool>,
    focus_palette_frames: u8,
    quitting: bool,
    palette_window: platform::LayeredWindow,
    dock_window: platform::SideWindow,
    shelf_window: platform::SideWindow,
    drag_window: platform::SideWindow,
    standalone_capture: bool,
    ink: Option<ink::Ink>,
    pending_capture: Option<ui::CaptureMode>,
    capture: Option<platform::Capture>,
    capture_result: Option<ui::CaptureResult>,
    toast: ui::Toast,
    pinned_captures: Vec<platform::PinnedCapture>,
    started_at: Instant,
    settings: std::io::Result<storage::Settings>,
    settings_center: ui::SettingsCenter,
    shortcut_settings: ui::ShortcutSettings,
    appearance_settings: ui::AppearanceSettings,
    plugin_settings: ui::PluginSettings,
}

impl Launcher {
    fn new(
        cc: &eframe::CreationContext<'_>,
        events: Rc<platform::HotkeyEvents>,
        instance: &platform::SingleInstance,
        open_at_start: bool,
        invocation_target: Option<platform::WindowTarget>,
    ) -> std::io::Result<Self> {
        ui::configure(&cc.egui_ctx);
        let now = Instant::now();
        let settings = storage::database_path()
            .ok_or_else(|| std::io::Error::other("无法定位数据目录"))
            .and_then(storage::Settings::open);
        let mut hotkey = platform::Hotkey::register(cc, events, instance, !open_at_start)?;
        hotkey.watch_outside_clicks(open_at_start);
        let shortcut_settings = ui::ShortcutSettings::load(settings.as_ref().ok(), &mut hotkey);
        let mut palette = ui::Palette::default();
        palette.files.load(settings.as_ref().ok());
        let appearance_settings = ui::AppearanceSettings::load(settings.as_ref().ok());
        palette.set_window_context(invocation_target.and_then(platform::WindowTarget::context));
        let palette_window = hotkey.layered_window();
        let work_area = hotkey.work_area();
        let (catalog, error) = catalog::Catalog::load();
        let (shelf_catalog, shelf_error) = shelf::Shelf::load();
        let resource_root = plugins::resource_root()?;
        let plugin_root = resource_root.join("plugins");
        let plugin_settings = ui::PluginSettings::new(
            platform::data_dir().as_deref(),
            &resource_root,
            hotkey.repaint_callback(&cc.egui_ctx),
        );
        let (mut plugins, diagnostics) =
            plugins::Registry::prepare(&plugin_root, settings.as_ref().ok());
        plugins.set_launcher_waker(hotkey.repaint_callback(&cc.egui_ctx));
        plugins::log_diagnostics(&diagnostics);
        let scanner = plugins::Scanner::new(&plugins, hotkey.repaint_callback(&cc.egui_ctx))?;
        scanner.request(&plugins);
        if let Some(path) = storage::database_path() {
            palette.load_usage(&path);
        }
        if let Some(directory) = platform::data_dir() {
            palette.load_search_templates(&directory);
        }
        let mut dock = ui::Dock::default();
        if let Some(error) = error {
            dock.set_notice("无法读取应用列表", error);
        }
        let mut shelf = ui::Shelf::default();
        shelf.tools.load(settings.as_ref().ok());
        if let Some(error) = shelf_error {
            shelf.set_notice("无法读取资源架数据", error);
        }
        let mut app_index = platform::AppIndex::default();
        app_index.refresh(&cc.egui_ctx);
        Ok(Self {
            drag: None,
            updater: settings.as_ref().ok().and_then(|db| {
                updater::Updater::start(db, hotkey.repaint_callback(&cc.egui_ctx))
            }),
            hotkey,
            motion: Motion::new(
                now,
                open_at_start,
                appearance_settings.appearance.power_saving,
            ),
            pending_dismiss: None,
            work_area,
            palette,
            invocation_target,
            window_list: platform::WindowList::default(),
            check_imports: true,
            tray_scan: false,
            scanner,
            plugins: Arc::new(RwLock::new(plugins)),
            app_index,
            catalog,
            shelf_catalog,
            dock,
            shelf,
            windows_visible: open_at_start.then_some(true),
            focus_palette_frames: if open_at_start { FOCUS_ATTEMPTS } else { 0 },
            quitting: false,
            palette_window,
            dock_window: platform::SideWindow::new(DOCK_TITLE),
            shelf_window: platform::SideWindow::new(SHELF_TITLE),
            drag_window: platform::SideWindow::floating(ui::drag_card::TITLE, ui::drag_card::RADIUS),
            standalone_capture: false,
            pending_capture: None,
            capture: None,
            ink: None,
            capture_result: None,
            toast: ui::Toast::default(),
            pinned_captures: Vec::new(),
            started_at: now,
            settings,
            settings_center: ui::SettingsCenter::default(),
            shortcut_settings,
            appearance_settings,
            plugin_settings,
        })
    }

    fn quit(&mut self, ctx: &Context) {
        self.quitting = true;
        if self.plugin_settings.processing() {
            self.plugin_settings.poll_packages(ctx);
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        if self.plugins.write().unwrap().shutdown_ready() {
            ctx.send_viewport_cmd(WindowCommand::Close);
        } else {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
    }

    fn change_visibility(&mut self, open: bool, now: Instant) {
        if open {
            self.work_area = self.hotkey.work_area();
            self.focus_palette_frames = FOCUS_ATTEMPTS;
        } else {
            self.focus_palette_frames = 0;
            self.set_invocation_target(None);
        }
        if !open {
            self.pending_dismiss = None;
            self.dock.preview.clear();
            self.cancel_drag();
        } else {
            self.pending_dismiss = None;
        }
        if open != self.motion.open {
            if open {
                self.palette.select_query_on_open();
            }
            self.motion.reduce_motion = platform::reduce_motion();
            self.motion.retarget(open, now);
        }
    }

    fn set_invocation_target(&mut self, target: Option<platform::WindowTarget>) {
        self.invocation_target = target;
        self.palette
            .set_window_context(target.and_then(platform::WindowTarget::context));
    }

    fn open_palette(
        &mut self,
        invocation: platform::PaletteInvocation,
        now: Instant,
        ctx: &Context,
    ) {
        if invocation.target.is_some() || !self.motion.open {
            self.set_invocation_target(invocation.target);
        }
        if !self.motion.open {
            self.palette
                .prefill_clipboard(ctx, || self.hotkey.recent_clipboard_input());
            self.app_index.refresh(ctx);
        }
        self.change_visibility(true, now);
    }

    fn finish_command(&mut self, ctx: &Context, now: Instant) {
        self.palette.finish_command(&self.plugins.read().unwrap(), ctx);
        self.dismiss_after_action(now);
    }

    fn dismiss_after_action(&mut self, now: Instant) {
        self.change_visibility(false, now);
        self.motion.duration = self.motion.duration.min(ACTION_EXIT);
    }

    fn open_ink(&mut self, ctx: &Context, now: Instant, toggle: bool) {
        if self.capture.is_some() || self.pending_capture.is_some() {
            return;
        }
        self.change_visibility(false, now);
        if let Some(ink) = &self.ink {
            ink.activate(ctx, toggle);
        } else {
            match ink::Ink::new(self.hotkey.screen(), self.hotkey.repaint_callback(ctx)) {
                Ok(ink) => self.ink = Some(ink),
                Err(error) => platform::show_error(&format!("无法打开屏幕画笔：{error}")),
            }
        }
        ctx.request_repaint();
    }

    fn request_capture(
        &mut self,
        standalone: bool,
        mode: ui::CaptureMode,
        now: Instant,
        ctx: &Context,
    ) {
        if self.capture.is_none() {
            self.toast.dismiss();
            self.standalone_capture = standalone;
            self.pending_capture = Some(mode);
            self.change_visibility(false, now);
            // Hide on the next update. start_capture still hides all HWNDs and flushes DWM.
            self.motion.finish();
            ctx.request_repaint();
        }
    }

    fn finish_capture(&mut self, ctx: &Context, now: Instant) {
        let Some(result) = self.capture.as_mut().and_then(platform::Capture::result) else {
            return;
        };
        self.capture = None;
        let selection = match result {
            Ok(Some(platform::CaptureOutput::Image(selection))) => Some(selection),
            Ok(Some(platform::CaptureOutput::Color(text))) => {
                match platform::copy_command_result(text.clone()) {
                    Ok(()) => {
                        if !self.standalone_capture {
                            self.finish_command(ctx, now);
                        }
                        self.toast.color(
                            self.hotkey.work_area(),
                            self.motion.animation_mode(),
                            "已复制色值",
                            &text,
                        );
                    }
                    Err(error) => self.toast.error(
                        self.hotkey.work_area(),
                        self.motion.animation_mode(),
                        "无法复制颜色",
                        Some(error.to_string()),
                    ),
                }
                return;
            }
            Ok(None) => None,
            Err(error) => {
                platform::show_error(&format!("无法完成长截图：{error}"));
                return;
            }
        };
        if let Some(selection) = selection {
            let image = Arc::new(selection.image);
            if matches!(
                selection.mode,
                ui::CaptureMode::Ocr | ui::CaptureMode::Translate
            ) {
                if !self.standalone_capture {
                    self.finish_command(ctx, now);
                };
                self.capture_result = Some(ui::CaptureResult::new(
                    ctx,
                    image,
                    selection.mode,
                    self.hotkey.work_area(),
                ));
                return;
            }
            let dimensions = format!("{} × {}", image.width(), image.height());
            self.hotkey.copy_capture_async(ctx, Arc::clone(&image));
            if selection.mode == ui::CaptureMode::Pin {
                match self
                    .hotkey
                    .pin_capture(ctx, image, Some(selection.position))
                {
                    Ok(pin) => {
                        self.pinned_captures.push(pin);
                        if !self.standalone_capture {
                            self.finish_command(ctx, now);
                        };
                        self.toast.success(
                            self.hotkey.work_area(),
                            self.motion.animation_mode(),
                            "已贴图并复制到剪贴板",
                            Some(dimensions),
                        );
                    }
                    Err(error) => platform::show_error(&format!("无法打开贴图：{error}")),
                }
            } else if !self.standalone_capture {
                self.palette
                    .finish_command(&self.plugins.read().unwrap(), ctx);
                self.palette
                    .set_attachment(ctx, plugins::Attachment::Image(image));
                self.change_visibility(true, now);
            } else {
                self.toast.success(
                    self.hotkey.work_area(),
                    self.motion.animation_mode(),
                    "截图已复制到剪贴板",
                    Some(dimensions),
                );
            }
        }
    }

    fn run_image_action(&mut self, action: ui::ImageAction, ctx: &Context, now: Instant) {
        let Some(image) = self.palette.attached_image() else {
            return;
        };
        match action {
            ui::ImageAction::Pin => {
                let dimensions = format!("{} × {}", image.width(), image.height());
                match self.hotkey.pin_capture(ctx, image, None) {
                    Ok(pin) => {
                        self.pinned_captures.push(pin);
                        self.finish_command(ctx, now);
                        self.toast.success(
                            self.hotkey.work_area(),
                            self.motion.animation_mode(),
                            "已创建悬浮贴图",
                            Some(dimensions),
                        );
                    }
                    Err(error) => platform::show_error(&format!("无法打开贴图：{error}")),
                }
            }
            ui::ImageAction::Ocr => {
                self.capture_result = Some(ui::CaptureResult::new(
                    ctx,
                    image,
                    ui::CaptureMode::Ocr,
                    self.hotkey.work_area(),
                ));
                self.finish_command(ctx, now);
            }
            ui::ImageAction::SaveAttachment => match self.hotkey.save_capture(&image) {
                Ok(Some(path)) => self
                    .palette
                    .set_attachment(ctx, plugins::Attachment::File(path)),
                Ok(None) => {}
                Err(error) => platform::show_error(&format!("无法保存截图：{error}")),
            },
        }
        ctx.request_repaint();
    }
}

// Native eframe runs both viewports on the event-loop thread. The deferred
// callback must not move HWNDs or the SQLite connection to another thread.
struct LauncherApp(Rc<std::cell::RefCell<Launcher>>);

thread_local! {
    static UI_LAUNCHER: std::cell::RefCell<std::rc::Weak<std::cell::RefCell<Launcher>>> =
        const { std::cell::RefCell::new(std::rc::Weak::new()) };
}

impl eframe::App for LauncherApp {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.0.borrow_mut().update(ctx);
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

impl Launcher {
    fn update(&mut self, ctx: &Context) {
        if self.quitting || self.updater.as_ref().is_some_and(updater::Updater::pending) {
            self.quit(ctx);
            return;
        }
        let now = Instant::now();
        let appearance = self.appearance_settings.appearance;
        let tray_action = self.hotkey.take_tray_action();
        self.dock.update_available = self.updater.as_ref().is_some_and(updater::Updater::notify);
        self.settings_center.update_available = self.dock.update_available;
        let outside_release = self.hotkey.take_outside_release();
        if matches!(tray_action, Some((platform::TrayAction::Exit, _))) {
            self.quit(ctx);
            return;
        }
        if matches!(tray_action, Some((platform::TrayAction::ReloadPlugins, _))) {
            self.tray_scan = true;
            self.scanner.request(&self.plugins.read().unwrap());
            self.change_visibility(true, now);
            ctx.request_repaint();
        }
        let previous_revision = self.plugins.read().unwrap().revision();
        if self.plugin_settings.poll_packages(ctx) {
            self.scanner.request(&self.plugins.read().unwrap());
        }
        if !self.plugin_settings.processing()
            && let Some(report) = self.scanner.poll(&mut self.plugins.write().unwrap())
        {
            if std::mem::take(&mut self.tray_scan) {
                self.palette.show_plugin_reload(&report);
            }
            self.plugin_settings.report_reload(report.applied, report.diagnostics.len());
            if self.settings_center.is_open() {
                ctx.request_repaint_of(ui::SettingsCenter::viewport_id());
            }
        }
        self.plugins.write().unwrap().collect_crashes();
        let notices = self.plugins.read().unwrap().poll_webviews(ctx);
        if let Some(request) = self.plugins.read().unwrap().take_toast()
            && self.capture.is_none()
            && self.pending_capture.is_none()
        {
            self.toast.plugin(
                self.hotkey.work_area(),
                self.motion.animation_mode(),
                request,
            );
        }
        if self.palette.poll_web_launch(&self.plugins.read().unwrap(), ctx) {
            self.focus_palette_frames = 0;
        }
        if !notices.is_empty() {
            self.palette.notice(notices.join("\n"));
        }
        self.palette.sync_plugins(&self.plugins.read().unwrap(), ctx);
        let mut pin_request = None;
        for pin in &self.pinned_captures {
            if matches!(tray_action, Some((platform::TrayAction::RestorePinMouse, _)))
                && pin.is_open()
                && let Err(error) = pin.restore_mouse()
            {
                platform::show_error(&format!("无法恢复贴图鼠标操作：{error}"));
            }
            if let Some(request) = pin.take_result_request() {
                pin_request = Some(request);
            }
        }
        self.pinned_captures
            .retain(platform::PinnedCapture::is_open);
        for error in platform::take_copy_errors() {
            let detail = error.strip_prefix("无法复制截图：").unwrap_or(&error).to_owned();
            self.toast.error(
                self.hotkey.work_area(),
                self.motion.animation_mode(),
                "无法复制截图",
                Some(detail),
            );
        }
        self.finish_capture(ctx, now);
        if let Some((image, mode)) = pin_request {
            self.change_visibility(false, now);
            self.capture_result = Some(ui::CaptureResult::new(ctx, image, mode, self.hotkey.work_area()));
        }
        if self.hotkey.take_ink() {
            self.open_ink(ctx, now, true);
        }
        let toggle = self.hotkey.take_toggle();
        if let Some(hit) = outside_release
            && self.drag.is_none()
            && toggle.is_none()
            && !matches!(
                tray_action,
                Some((platform::TrayAction::Open | platform::TrayAction::ReloadPlugins, _))
            )
        {
            self.minimize_panels(ctx, None, hit);
            self.change_visibility(false, now);
        }
        if let Some(panel) = ui::take_panel_press(ctx) {
            self.minimize_panels(ctx, Some(panel), 0);
            self.change_visibility(false, now);
        }
        if let Some(invocation) = toggle
            && self.capture.is_none()
            && self.pending_capture.is_none()
        {
            if self.motion.open {
                self.change_visibility(false, now);
            } else {
                self.open_palette(invocation, now, ctx);
            }
        }
        let open = self.hotkey.take_activation().or(match tray_action {
            Some((platform::TrayAction::Open, invocation)) => Some(invocation),
            _ => None,
        });
        let mut imports = platform::packages::dropped(ctx);
        if std::mem::take(&mut self.check_imports) || open.is_some() {
            imports.extend(platform::packages::incoming());
        }
        if !imports.is_empty() {
            self.plugin_settings.import(imports);
            self.settings_center.select_plugins();
            self.settings_center.open(self.work_area);
            ctx.request_repaint();
        } else if let Some(invocation) = open
            && self.capture.is_none()
            && self.pending_capture.is_none()
        {
            self.open_palette(invocation, now, ctx);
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
            Some(ui::Action::Hide) if self.drag.is_some() => self.cancel_drag(),
            Some(ui::Action::Hide) if !self.palette.cancel_context() => {
                self.change_visibility(false, now)
            }
            _ => {}
        }

        if self.pending_dismiss.is_some_and(|due| now >= due) {
            self.pending_dismiss = None;
            self.dismiss_after_action(now);
        }
        self.motion.advance(now);
        ui::tactile::set_power_saving(
            ctx,
            self.motion.animation_mode() == AnimationMode::PowerSaving,
        );
        if ctx.input(|input| !input.events.is_empty()) {
            self.motion.last_activity = now;
        }
        let active = self.motion.open || self.motion.pose != Pose::HIDDEN;
        let paint_palette = active || self.windows_visible == Some(true);
        if self.windows_visible != Some(active) {
            let reduce = self.motion.reduce_motion;
            ctx.style_mut(|style| {
                style.animation_time = if reduce { 0. } else {
                    aurix_plugin_sdk::theme::INTERACTION_MS as f32 / 1000.
                };
            });
            if active {
                self.hotkey.allow_initial_show();
            }
            // Reset winit's visibility after eframe's first-paint show request so
            // the next request to show the background-started window takes effect.
            ctx.send_viewport_cmd(WindowCommand::Visible(active));
            self.windows_visible = Some(active);
            if active && !self.pinned_captures.is_empty() {
                // Process the launcher z-order again after the viewport becomes visible.
                ctx.request_repaint();
            }
        }
        let time = if !self.motion.micro_animations() {
            0.0
        } else {
            now.saturating_duration_since(self.started_at).as_secs_f32()
        };

        if self.dock.has_menu_panel() && ctx.input(|input| input.pointer.any_pressed()) {
            self.dock.close_menu();
            ctx.request_repaint();
        }
        let (drop_hovering, hovered_paths, has_dropped_paths) = self.dock_window.peek_app_drops();
        let (shelf_drop_hovering, _, _) = self.shelf_window.peek_app_drops();
        let dragging = self.drag.is_some()
            || self.pending_dismiss.is_some()
            || drop_hovering
            || shelf_drop_hovering
            || self.dock.is_dragging()
            || self.shelf.is_dragging()
            || ctx.dragged_id().is_some();
        match self.motion.repaint_delay(active, dragging) {
            Some(Duration::ZERO) => ctx.request_repaint(),
            Some(delay) => request_repaint_in(ctx, delay),
            None => {}
        }
        self.dock.sync_drop_preview(
            &self.catalog,
            self.motion.open,
            drop_hovering,
            &hovered_paths,
            has_dropped_paths,
        );
        let area = self.work_area.logical();
        let target = Layout::for_area(area, self.dock.height(&self.catalog));
        let animation_time = if active && !self.motion.reduce_motion {
            aurix_plugin_sdk::theme::PANEL_MS as f32 / 1000.
        } else {
            0.0
        };
        let dock_height = ctx.animate_value_with_time(
            egui::Id::new("dock-height"),
            target.dock_height,
            animation_time,
        );
        let dock_height = if animation_time == 0. { target.dock_height } else { dock_height };
        let layout = Layout::for_area(area, dock_height.round());
        let Pose {
            slide: palette_slide,
            morph: palette_morph,
            opacity: palette_opacity,
            dock: dock_slide,
            shelf: shelf_slide,
        } = self.motion.pose;
        let palette_position = layout.palette - vec2(0.0, (1.0 - palette_slide) * 56.0);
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
        let slow_refresh = self.motion.idle() && !dragging && !self.palette.window_search_open();
        let windows = self.window_list.update(ctx, self.motion.open, slow_refresh);
        let scanned = windows.is_some();
        if let Some(windows) = windows {
            self.palette.set_running_windows(windows);
        }
        if self.motion.open {
            self.dock.refresh(
                ctx, &self.catalog, self.palette.running_windows(), self.invocation_target, scanned,
            );
        }
        self.palette
            .files
            .update(ctx, &self.shelf_catalog, self.motion.open);
        let apps = self.app_index.apps();
        self.palette.sync_app_snapshot(apps);
        let mut action = self.palette.draw(
            ctx,
            &self.plugins.read().unwrap(),
            apps,
            palette_opacity,
            palette_morph,
            time,
            self.motion.open,
            focus,
            self.motion.animation_mode(),
        );
        let palette_height = self.palette.viewport_height();
        // Submit the fully transparent last frame before hiding the native window.
        if paint_palette {
            self.hotkey.place(
                self.work_area,
                palette_position,
                vec2(PALETTE.x, palette_height),
            );
            self.palette_window.paint(ctx);
        }

        let dock_position = layout.dock - vec2((1.0 - dock_slide) * DOCK_WIDTH, 0.0);
        let shelf_position = layout.shelf + vec2((1.0 - shelf_slide) * SHELF.x, 0.0);
        let shelf_visible = active && appearance.shelf;
        self.shelf.tools.sync(&self.plugins.read().unwrap());

        // Keep both native viewports available so the next wake can reuse their GL surfaces.
        let mut launcher_press = ctx.input(|i| i.pointer.any_pressed());
        let dock_action = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("aurix-dock"),
            window(DOCK_TITLE, vec2(DOCK_WIDTH, layout.dock_height))
                .with_drag_and_drop(false)
                .with_visible(active)
                .with_active(false),
            |ctx, _| {
                launcher_press |= ctx.input(|i| i.pointer.any_pressed());
                let alpha = self.dock_window.prepare();
                if active {
                    self.dock_window.place(
                        self.work_area,
                        dock_position,
                        Some(vec2(DOCK_WIDTH, layout.dock_height)),
                    );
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
        let hover = self
            .dock
            .hovered_window
            .filter(|_| {
                self.motion.open
                    && !dragging
                    && dock_action.is_none()
                    && !self.dock.has_menu_panel()
            })
            .map(|(target, y)| (target, dock_position + vec2(DOCK_WIDTH + 10., y)));
        self.dock.preview.update(ctx, self.work_area, hover);
        if launcher_press {
            self.shelf.close_menu(ctx);
        }
        let shelf_action = ctx.show_viewport_immediate(
            ViewportId::from_hash_of("aurix-shelf"),
            window(SHELF_TITLE, SHELF)
                .with_drag_and_drop(false)
                .with_visible(shelf_visible)
                .with_active(false),
            |ctx, _| {
                launcher_press |= ctx.input(|i| i.pointer.any_pressed());
                let alpha = self.shelf_window.prepare();
                if shelf_visible {
                    self.shelf_window
                        .place(self.work_area, shelf_position, Some(SHELF));
                    self.shelf_window.paint_layered(ctx);
                }
                if self.dock.has_menu_panel() && ctx.input(|input| input.pointer.any_pressed()) {
                    self.dock.close_menu();
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                let drops = if appearance.shelf {
                    self.shelf_window.app_drops(ctx).unwrap_or_else(|error| {
                        self.shelf.set_notice("无法接收桌面拖放", error);
                        platform::AppDrops::default()
                    })
                } else {
                    platform::AppDrops::default()
                };
                self.shelf.draw(
                    ctx,
                    &mut self.shelf_catalog,
                    self.motion.open && appearance.shelf,
                    !self.motion.micro_animations(),
                    alpha,
                    drops,
                )
            },
        );
        let dragged = self.update_drag(
            ctx,
            Rect::from_min_size(dock_position, vec2(DOCK_WIDTH, dock_height)),
            Rect::from_min_size(palette_position, vec2(PALETTE.x, palette_height)),
            shelf_visible.then(|| Rect::from_min_size(shelf_position, SHELF)),
        );
        if let Err(err) = self.shelf.tools.save(self.settings.as_mut().ok()) {
            self.shelf.set_notice("快捷工具保存失败", err);
        }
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
            self.work_area,
            self.motion.open && appearance.shelf,
        );
        if launcher_press && self.motion.open {
            self.minimize_panels(ctx, None, 0);
        }
        let settings_from_palette = matches!(action, Some(ui::Action::OpenSettings));
        action = dragged
            .or(panel_action)
            .or(shelf_panel_action)
            .or(dock_action)
            .or(shelf_action)
            .or(action);
        match action {
            Some(ui::Action::Tool(key)) => {
                let opened = self.palette.tool(&self.plugins.read().unwrap(), &key, ctx);
                if opened {
                    self.focus_palette_frames = 0;
                } else {
                    self.shelf.set_notice("快捷工具不可用", key);
                }
            }
            Some(ui::Action::File(path, op)) => {
                if op == files::Op::Send {
                    self.palette.receive_file(ctx, path);
                    self.focus_palette_frames = FOCUS_ATTEMPTS;
                } else {
                    match files::execute(&path, op) {
                        Ok(()) => {
                            self.finish_command(ctx, now);
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .or_else(|| Some(path.display().to_string()));
                            match op {
                                files::Op::Path => self.toast.success(
                                    self.work_area,
                                    self.motion.animation_mode(),
                                    "已复制路径",
                                    name,
                                ),
                                files::Op::Copy => self.toast.success(
                                    self.work_area,
                                    self.motion.animation_mode(),
                                    "已复制文件",
                                    name,
                                ),
                                _ => {}
                            }
                        }
                        Err(e) => self.palette.notice(format!("文件操作失败：{e}")),
                    }
                }
            }
            Some(ui::Action::RunCommand(id, query)) => {
                let detached =
                    self.palette
                        .run_command(&self.plugins.read().unwrap(), id, query, ctx);
                if detached {
                    self.focus_palette_frames = 0;
                }
            }
            Some(ui::Action::DetachPanel) => {
                self.palette.finish_command(&self.plugins.read().unwrap(), ctx);
                self.focus_palette_frames = 0;
            }
            Some(ui::Action::CompleteCommand) => self.finish_command(ctx, now),
            Some(ui::Action::CopyCommandResult(id, text)) => {
                let excerpt = ui::toast::copy_excerpt(&text);
                if self.palette.copied(
                    &self.plugins.read().unwrap(),
                    id,
                    platform::copy_command_result(text),
                ) {
                    self.finish_command(ctx, now);
                    self.toast.success(
                        self.work_area,
                        self.motion.animation_mode(),
                        "已复制到剪贴板",
                        excerpt,
                    );
                } else {
                    ctx.request_repaint();
                }
            }
            Some(ui::Action::SwitchWindow(target)) => {
                if target.activate() {
                    self.finish_command(ctx, now);
                } else {
                    self.palette.show_window_switch_error();
                }
                ctx.request_repaint();
            }
            Some(ui::Action::Capture(mode)) => self.request_capture(false, mode, now, ctx),
            Some(ui::Action::ToolInk) => self.open_ink(ctx, now, false),
            Some(ui::Action::ToolCapture(mode)) => self.request_capture(true, mode, now, ctx),
            Some(ui::Action::Image(action)) => self.run_image_action(action, ctx, now),
            Some(ui::Action::OpenSettings | ui::Action::ManageTools) => {
                if matches!(action, Some(ui::Action::ManageTools)) {
                    self.settings_center.select_tools(&mut self.plugin_settings);
                }
                self.appearance_settings.refresh_startup();
                if !self.settings_center.is_open() {
                    self.plugin_settings.opened();
                }
                self.settings_center.open(self.work_area);
                self.focus_palette_frames = 0;
                if settings_from_palette {
                    self.palette.finish_command(&self.plugins.read().unwrap(), ctx);
                }
            }
            Some(ui::Action::OpenSearchUrl(url)) => {
                match platform::SearchTarget::Shell(url).launch() {
                    Ok(_) => self.finish_command(ctx, now),
                    Err(error) => self.palette.show_search_launch_error(&error),
                }
                ctx.request_repaint();
            }
            Some(ui::Action::OpenIndexedApp(target, name)) => {
                match target.launch() {
                    Ok(true) => {
                        self.palette.record_app_launch(&target);
                        self.finish_command(ctx, now);
                    }
                    Ok(false) => {}
                    Err(error) => self.palette.show_app_launch_error(&name, &error),
                }
                ctx.request_repaint();
            }
            Some(ui::Action::OpenApp(id)) => {
                if self.dock.launch(&self.catalog, id) {
                    if self.motion.animation_mode() == AnimationMode::Normal
                        && self.dock.is_hopping(id)
                    {
                        self.pending_dismiss =
                            Some(Instant::now() + ui::tactile::HOP_DISMISS_DELAY);
                    } else {
                        self.dismiss_after_action(Instant::now());
                    }
                }
                ctx.request_repaint();
            }
            Some(ui::Action::OpenShelfItem(id)) => {
                if self.shelf.launch(&self.shelf_catalog, id) {
                    self.dismiss_after_action(Instant::now());
                }
                ctx.request_repaint();
            }
            Some(ui::Action::Hide) => {
                self.change_visibility(false, now);
                ctx.request_repaint();
            }
            Some(ui::Action::Quit) => return self.quit(ctx),
            None => {}
        }
        self.settings_center.register(ctx, |ctx| {
            if let Some(app) = UI_LAUNCHER.with_borrow(|weak| weak.upgrade()) {
                if let Ok(mut launcher) = app.try_borrow_mut() {
                    launcher.draw_settings(ctx);
                } else {
                    ctx.request_repaint();
                }
            }
        });
        self.palette.sync_plugins(&self.plugins.read().unwrap(), ctx);
        if previous_revision != self.plugins.read().unwrap().revision()
            && let Some(panel) = &self.capture_result
        {
            panel.refresh_plugins(ctx);
        }
        if active {
            let settings_open = self.settings_center.is_open();
            let has_other_tools =
                ctx.input(|input| input.raw.viewports.len() > 3 + usize::from(settings_open));
            let exclude_settings = if has_other_tools && settings_open {
                let title = ui::SettingsCenter::title()
                    .encode_utf16()
                    .chain([0])
                    .collect::<Vec<_>>();
                let hwnd = platform::find_process_window(&title);
                (!hwnd.is_null()).then_some(hwnd)
            } else {
                None
            };
            self.hotkey.maintain_window_order(
                has_other_tools,
                exclude_settings,
                &self.dock_window,
                &self.shelf_window,
                &self.pinned_captures,
            );
        }
        if let Some(ink) = &self.ink
            && !ink.show(ctx, &self.hotkey)
        {
            self.ink = None;
        }
        let wake_launcher = self.hotkey.repaint_callback(ctx);
        let (reattached, close_palette) =
            self.palette
                .show_plugin_windows(ctx, &self.plugins, &wake_launcher);
        self.sync_outside_clicks();
        if reattached || close_palette {
            self.change_visibility(reattached && !close_palette, now);
        }
        if let Some(panel) = &self.capture_result
            && !panel.show(ctx, &self.plugins, &self.hotkey)
        {
            self.capture_result = None;
        }
        if !active && let Some(mode) = self.pending_capture.take() {
            match self
                .hotkey
                .start_capture(ctx, &self.dock_window, &self.shelf_window, mode)
            {
                Ok(capture) => self.capture = Some(capture),
                Err(error) => platform::show_error(&format!("无法启动截图：{error}")),
            }
        }
    }

    fn minimize_panels(&self, ctx: &Context, keep: Option<ViewportId>, hit: isize) {
        let settings = ui::SettingsCenter::viewport_id();
        if self.settings_center.is_open() && keep != Some(settings) {
            ui::minimize_panel(ctx, settings);
        }
        for id in self.palette.panel_ids().filter(|id| Some(*id) != keep) {
            ui::minimize_panel(ctx, id);
        }
        platform::outside_click::minimize_web_peers(hit);
    }

    fn sync_outside_clicks(&mut self) {
        self.hotkey
            .watch_outside_clicks(self.motion.open || self.settings_center.is_open()
                || self.palette.panel_ids().next().is_some()
                || self.plugins.read().unwrap().has_web_panels());
    }

    fn draw_settings(&mut self, ctx: &Context) {
        let mut shortcuts_visible = false;
        let appearance = self.appearance_settings.appearance;
        let revision = self.plugins.read().unwrap().revision();
        let mut plugin_action = None;
        let mut dropped = Vec::new();
        self.settings_center.show(ctx, &mut self.plugin_settings, |ui, section, plugins| {
            dropped = platform::packages::dropped(ui.ctx());
            match section {
                ui::SettingsSection::Update => ui::settings::update::draw(ui, self.updater.as_ref()),
                ui::SettingsSection::General => {
                    self.palette.files.settings(ui, self.settings.as_mut().ok());
                    self.appearance_settings
                        .draw(ui, self.settings.as_mut().ok());
                }
                ui::SettingsSection::Shortcuts => {
                    shortcuts_visible = true;
                    self.shortcut_settings
                        .draw(ui, self.settings.as_mut().ok(), &mut self.hotkey);
                }
                ui::SettingsSection::Tools => {
                    self.shelf.tools.settings(ui, self.settings.as_mut().ok());
                }
                ui::SettingsSection::Plugins => {
                    plugin_action = plugins.draw_plugins(ui, &self.plugins.read().unwrap());
                }
                ui::SettingsSection::Diagnostics => {
                    self.palette.search_settings(ui, self.app_index.apps());
                    let data_dir = match &self.settings {
                        Ok(settings) => Ok(settings.path().parent().unwrap_or(settings.path())),
                        Err(error) => Err(error.to_string()),
                    };
                    plugins.draw_diagnostics(
                        ui,
                        &self.plugins.read().unwrap(),
                        match &data_dir {
                            Ok(path) => Ok(*path),
                            Err(error) => Err(error.as_str()),
                        },
                    );
                }
            }
        });
        if !shortcuts_visible || !self.settings_center.is_open() {
            self.shortcut_settings.cancel_recording();
        }
        let changed = !dropped.is_empty() || plugin_action.is_some()
            || self.plugin_settings.has_confirmation() || !self.settings_center.is_open();
        if !dropped.is_empty() {
            self.plugin_settings.import(dropped);
            self.settings_center.select_plugins();
            ctx.request_repaint();
        }
        if self.plugin_settings.has_confirmation() {
            self.plugin_settings
                .start_package_change(&mut self.plugins.write().unwrap());
        }
        match plugin_action {
            Some(ui::PluginSettingsAction::Provider(id)) => {
                let result = self.plugins.write().unwrap().select_provider(self.settings.as_mut().ok(), &id);
                self.plugin_settings.report_change(result, false);
                ctx.request_repaint();
            }
            Some(ui::PluginSettingsAction::Toggle(id, enabled)) => {
                let result = self.plugins.write().unwrap().toggle(self.settings.as_mut().ok(), &id, enabled);
                self.plugin_settings.report_change(result, false);
            }
            Some(ui::PluginSettingsAction::Restart(id)) => {
                self.plugins.write().unwrap().refresh_workers(Some(&[&id]));
                self.plugin_settings.report_change(Ok(()), false);
            }
            Some(ui::PluginSettingsAction::Directory(path, add)) => {
                let mut registry = self.plugins.write().unwrap();
                let result = registry.development(self.settings.as_mut().ok(), path, add);
                if result.is_ok() {
                    self.scanner.request(&registry);
                }
                self.plugin_settings.report_change(result, add);
            }
            Some(ui::PluginSettingsAction::Reload) => {
                self.scanner.request(&self.plugins.read().unwrap());
                ctx.request_repaint();
            }
            Some(ui::PluginSettingsAction::Save(id, revision, draft)) => {
                let mut registry = self.plugins.write().unwrap();
                let result = registry.save_preferences(&id, revision, draft);
                if result.is_ok() {
                    self.scanner.request(&registry);
                }
                self.plugin_settings.saved(result);
                ctx.request_repaint();
            }
            None => {}
        }
        let updated = self.appearance_settings.appearance;
        // The deferred settings window can close while the root window is hidden.
        self.sync_outside_clicks();
        self.motion.power_saving = updated.power_saving;
        let plugins_changed = revision != self.plugins.read().unwrap().revision();
        if plugins_changed && let Some(panel) = &self.capture_result {
            panel.refresh_plugins(ctx);
        }
        if changed || appearance != updated || plugins_changed || ctx.input(|i| i.pointer.any_pressed()) {
            ctx.request_repaint();
            self.hotkey.repaint_callback(ctx)();
        }
    }
}

fn request_repaint_in(ctx: &Context, interval: Duration) {
    // egui subtracts predicted_dt from delayed repaint requests.
    let predicted = ctx.input(|input| Duration::try_from_secs_f32(input.predicted_dt));
    ctx.request_repaint_after(interval + predicted.unwrap_or_default());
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnimationMode {
    Normal,
    PowerSaving,
    Reduced,
}

const ENTER: Duration = Duration::from_millis(220);
const EXIT: Duration = Duration::from_millis(140);
const ACTION_EXIT: Duration = Duration::from_millis(100);

/// Keep the actual transforms, not just a normalized time. Reversing a partial
/// transition starts at the displayed position, including any spring overshoot.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    slide: f32,
    morph: f32,
    opacity: f32,
    dock: f32,
    shelf: f32,
}

impl Pose {
    const HIDDEN: Self = Self { slide: 0., morph: 0., opacity: 0., dock: 0., shelf: 0. };
    const SHOWN: Self = Self { slide: 1., morph: 1., opacity: 1., dock: 1., shelf: 1. };

    fn transition(self, open: bool, t: f32) -> Self {
        if t <= 0.0 {
            return self;
        }
        if t >= 1.0 {
            return if open { Self::SHOWN } else { Self::HIDDEN };
        }
        if !open {
            // Move immediately on exit, with no reverse overshoot or stagger.
            let remaining = (1.0 - t) * (1.0 - 0.5 * t);
            return Self {
                slide: self.slide * remaining,
                morph: self.morph * remaining,
                opacity: self.opacity * (1.0 - t),
                dock: self.dock * remaining,
                shelf: self.shelf * remaining,
            };
        }
        let slide = |start: f32, delay: f32| {
            let delay = delay * (1.0 - start);
            let u = ((t - delay) / (1.0 - delay)).max(0.0);
            1.0 - (1.0 - start) * (1.0 - u).powi(3)
        };
        let u = 1.0 - t;
        let spring = 1.0 + u * u * (0.75 - 1.75 * u);
        Self {
            slide: slide(self.slide, 0.0),
            morph: self.morph + (1.0 - self.morph) * spring,
            opacity: self.opacity + (1.0 - self.opacity) * (t / 0.32).min(1.0),
            dock: slide(self.dock, 0.05),
            shelf: slide(self.shelf, 0.07),
        }
    }
}

struct Motion {
    open: bool,
    pose: Pose,
    from: Pose,
    started: Instant,
    duration: Duration,
    reduce_motion: bool,
    power_saving: bool,
    last_frame: Instant,
    last_activity: Instant,
}

impl Motion {
    fn new(now: Instant, open: bool, power_saving: bool) -> Self {
        Self {
            open,
            pose: Pose::HIDDEN,
            from: Pose::HIDDEN,
            started: now,
            duration: if open { ENTER } else { Duration::ZERO },
            reduce_motion: platform::reduce_motion(),
            power_saving,
            last_frame: now,
            last_activity: now,
        }
    }

    fn retarget(&mut self, open: bool, now: Instant) {
        self.advance(now);
        self.open = open;
        self.from = self.pose;
        self.started = now;
        self.last_activity = now;
        let distance = if open {
            1.0 - self.from.slide.min(self.from.shelf)
        } else {
            self.from.morph.max(self.from.opacity).min(1.0)
        };
        self.duration = (if open { ENTER } else { EXIT }).mul_f32(distance.sqrt());
        self.advance(now);
    }

    fn finish(&mut self) {
        self.duration = Duration::ZERO;
        self.pose = if self.open { Pose::SHOWN } else { Pose::HIDDEN };
    }

    fn advance(&mut self, now: Instant) {
        self.last_frame = now;
        let elapsed = now.saturating_duration_since(self.started);
        if self.reduce_motion || elapsed >= self.duration {
            self.finish();
        } else {
            self.pose = self.from.transition(self.open, elapsed.div_duration_f32(self.duration));
        }
    }

    fn idle(&self) -> bool {
        self.last_frame.saturating_duration_since(self.last_activity) >= ANIMATION_TIMEOUT
    }

    fn animation_mode(&self) -> AnimationMode {
        if self.reduce_motion {
            AnimationMode::Reduced
        } else if self.power_saving {
            AnimationMode::PowerSaving
        } else {
            AnimationMode::Normal
        }
    }

    fn micro_animations(&self) -> bool {
        self.animation_mode() == AnimationMode::Normal && !self.idle()
    }

    fn repaint_delay(&self, active: bool, dragging: bool) -> Option<Duration> {
        if !active {
            None
        } else if !self.duration.is_zero() || dragging {
            Some(if self.power_saving {
                POWER_REPAINT
            } else {
                INTERACTIVE_REPAINT
            })
        } else {
            self.micro_animations().then_some(IDLE_REPAINT)
        }
    }
}

#[cfg(test)]
#[test]
fn launcher_reverses_from_the_visible_pose_and_exits_without_bouncing() {
    let start = Instant::now();
    let mut motion = Motion::new(start, true, false);
    motion.reduce_motion = false;
    let turn = start + ENTER * 2 / 3;
    motion.advance(turn);
    let opening = motion.pose;
    assert!(opening.morph > 1.0 && opening.morph < 1.03);
    motion.retarget(false, turn);
    assert_eq!(motion.pose, opening);
    let reverse = turn + EXIT / 2;
    motion.advance(reverse);
    let closing = motion.pose;
    assert!(closing.morph < 0.5 && closing.slide < 0.5 && closing.slide > 0.0);
    motion.retarget(true, reverse);
    assert_eq!(motion.pose, closing);
    motion.advance(reverse + ENTER);
    assert_eq!(motion.pose, Pose::SHOWN);
    motion.retarget(false, reverse + ENTER);
    let mut previous = motion.pose;
    for ms in 1..=EXIT.as_millis() as u64 {
        motion.advance(reverse + ENTER + Duration::from_millis(ms));
        let p = motion.pose;
        assert!(p.slide < previous.slide && p.morph < previous.morph);
        assert!(p.dock < previous.dock && p.shelf < previous.shelf);
        assert!(p.opacity < previous.opacity);
        previous = p;
    }
    assert_eq!(motion.pose, Pose::HIDDEN);
}

#[cfg(test)]
#[test]
fn capture_and_reduced_motion_do_not_wait_for_transitions() {
    let start = Instant::now();
    let mut motion = Motion::new(start, true, false);
    motion.reduce_motion = false;
    motion.retarget(false, start + ENTER / 2);
    motion.finish();
    motion.advance(start + ENTER / 2);
    assert_eq!(motion.pose, Pose::HIDDEN);
    motion.reduce_motion = true;
    motion.retarget(true, start + ENTER);
    assert_eq!(motion.pose, Pose::SHOWN);
    assert_eq!(motion.repaint_delay(true, false), None);
    motion.retarget(false, start + ENTER);
    assert_eq!(motion.pose, Pose::HIDDEN);
}

#[cfg(test)]
#[test]
fn repaint_slows_only_while_settled() {
    let mut motion = Motion::new(Instant::now(), true, false);
    motion.reduce_motion = false;
    assert_eq!(motion.repaint_delay(true, false), Some(INTERACTIVE_REPAINT));
    motion.advance(motion.started + ENTER);
    assert_eq!(motion.repaint_delay(true, false), Some(IDLE_REPAINT));
    motion.advance(motion.last_activity + ANIMATION_TIMEOUT);
    assert!(motion.idle());
    assert_eq!(motion.animation_mode(), AnimationMode::Normal);
    assert_eq!(motion.repaint_delay(true, false), None);
    assert_eq!(motion.repaint_delay(true, true), Some(INTERACTIVE_REPAINT));
    motion.last_activity = motion.last_frame;
    assert!(!motion.idle());
    assert_eq!(motion.repaint_delay(true, false), Some(IDLE_REPAINT));
    assert_eq!(motion.repaint_delay(true, true), Some(INTERACTIVE_REPAINT));
    motion.power_saving = true;
    assert_eq!(motion.animation_mode(), AnimationMode::PowerSaving);
    assert_eq!(motion.repaint_delay(true, false), None);
    assert_eq!(motion.repaint_delay(true, true), Some(POWER_REPAINT));
    motion.retarget(false, motion.last_frame);
    assert_eq!(motion.repaint_delay(true, false), Some(POWER_REPAINT));
    motion.advance(motion.started + EXIT);
    assert_eq!(motion.repaint_delay(false, false), None);
}
