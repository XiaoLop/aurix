use std::{
    cell::{Cell, RefCell},
    io, ptr,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

use eframe::egui::{self, Pos2, Vec2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::{
        Dwm::DwmSetWindowAttribute,
        Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn},
    },
    System::DataExchange::{
        AddClipboardFormatListener, GetClipboardSequenceNumber, RemoveClipboardFormatListener,
    },
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT},
        WindowsAndMessaging::{
            FindWindowExW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
            MB_ICONERROR, MB_OK, MSG, MessageBoxW, PostMessageW, SPI_GETCLIENTAREAANIMATION,
            SW_HIDE, ShowWindow, SystemParametersInfoW, WM_CLIPBOARDUPDATE, WM_HOTKEY, WM_KEYDOWN,
            WM_PAINT,
        },
    },
};
use winit::{event_loop::EventLoopBuilder, platform::windows::EventLoopBuilderExtWindows};

use crate::{plugins::Attachment, ui::CaptureMode};

pub mod packages;
mod app_drop;
mod app_index;
mod capture;
pub(crate) use capture::InkSurface;
mod foreground;
mod thumbnail;
pub(crate) use thumbnail::DockPreview;
mod layered_window;
mod monitor;
pub(crate) mod panel;
mod ocr;
pub(crate) mod outside_click;
mod shell;
mod shortcuts;
mod single_instance;
mod startup;
mod tray;
mod windows_entries;
use app_drop::AppDropTarget;
pub use app_drop::AppDrops;
pub use app_index::{AppIndex, IndexedApp, PowerAction, SearchTarget};
pub(crate) use app_index::ranked_indices;
pub(super) use capture::{
    Capture, CaptureOutput, PinnedCapture, copy_image, copy_image_async, take_copy_errors,
};
pub(crate) use foreground::{RunningWindow, WindowContext, WindowList, WindowTarget};
pub(super) use layered_window::LayeredWindow;
pub use monitor::WorkArea;
pub(super) use ocr::Ocr;
pub use shell::{
    BuiltinApp, LaunchError, LaunchOutcome, app_icon, builtin_icon, launch_app, launch_builtin,
    open_path, open_with, pin_path, resolve_shortcut, same_path,
};
use shortcuts::ShortcutBindings;
pub use shortcuts::{Shortcut, ShortcutAction, ShortcutRecorder};
pub use single_instance::SingleInstance;
use single_instance::{ACTIVATE_MESSAGE, ActivationListener};
pub use startup::{STARTUP_ARGUMENT, set_startup_enabled, startup_enabled};
pub use tray::TrayAction;
use tray::{TRAY_COMMAND, Tray};

// The configurable shortcut alternates between Win32 IDs 1–2.
// This Windows 11 attribute is newer than the SDK bindings in use.
const DWMWA_REDIRECTIONBITMAP_ALPHA: u32 = 39;
const AUTO_PASTE_WINDOW: Duration = Duration::from_secs(3);

// All plugin viewports share the Windows clipboard with the launcher.
static COMMAND_COPY: AtomicU32 = AtomicU32::new(0);

pub(crate) fn copy_command_result(text: String) -> Result<(), arboard::Error> {
    arboard::Clipboard::new()?.set_text(text)?;
    COMMAND_COPY.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Relaxed);
    Ok(())
}

pub fn copy_file(path: &std::path::Path) -> Result<(), arboard::Error> {
    arboard::Clipboard::new()?.set().file_list(&[path])?;
    COMMAND_COPY.store(unsafe { GetClipboardSequenceNumber() }, Ordering::Relaxed);
    Ok(())
}

fn should_prefill(age: Duration, observed: u32, current: u32, command_copy: u32) -> bool {
    age <= AUTO_PASTE_WINDOW && observed != 0 && observed == current && observed != command_copy
}

#[test]
fn automatic_prefill_skips_only_the_command_write_and_stale_updates() {
    assert!(!should_prefill(Duration::ZERO, 7, 7, 7));
    assert!(should_prefill(Duration::ZERO, 8, 8, 7));
    assert!(!should_prefill(Duration::ZERO, 8, 9, 7));
    assert!(!should_prefill(Duration::from_secs(4), 8, 8, 7));
    assert!(!should_prefill(Duration::ZERO, 0, 0, 7));
}

#[derive(Default)]
pub struct HotkeyEvents {
    toggle: Cell<Option<PaletteInvocation>>,
    activate: Cell<Option<PaletteInvocation>>,
    outside_release: Cell<Option<(usize, isize)>>,
    ink: Cell<bool>,
    shortcut_ids: [Cell<Option<usize>>; ShortcutAction::ALL.len()],
    recorder: ShortcutRecorder,
    tray_invocation_target: Rc<Cell<Option<WindowTarget>>>,
    tray_action: Cell<Option<(TrayAction, PaletteInvocation)>>,
    clipboard: RefCell<Vec<Result<Attachment, String>>>,
    clipboard_change: Cell<Option<(Instant, u32)>>,
    target: RefCell<Option<(HWND, egui::Context)>>,
}

#[derive(Clone, Copy)]
pub(crate) struct PaletteInvocation {
    pub target: Option<WindowTarget>,
}

impl HotkeyEvents {
    pub fn install<T: 'static>(self: Rc<Self>, builder: &mut EventLoopBuilder<T>) {
        builder.with_msg_hook(move |message| {
            // Winit supplies a pointer to the live Win32 MSG for the duration of this callback.
            let message = unsafe { &*message.cast::<MSG>() };
            if self.recorder.handle(message, &self.shortcut_ids) {
                return true;
            }
            if let Some((window, ctx)) = self.target.borrow().as_ref()
                && message.hwnd == *window
            {
                match message.message {
                    WM_CLIPBOARDUPDATE => {
                        // Track freshness without reading clipboard contents in the background.
                        let sequence = unsafe { GetClipboardSequenceNumber() };
                        self.clipboard_change.set(Some((Instant::now(), sequence)));
                        return true;
                    }
                    WM_HOTKEY
                        if self.shortcut_ids[ShortcutAction::Ink as usize].get()
                            == Some(message.wParam) =>
                    {
                        self.ink.set(true);
                    }
                    WM_HOTKEY
                        if self.shortcut_ids[ShortcutAction::Toggle as usize].get()
                            == Some(message.wParam) =>
                    {
                        if self.toggle.take().is_none() {
                            self.toggle.set(Some(PaletteInvocation {
                                target: WindowTarget::current_external(),
                            }));
                        }
                    }
                    ACTIVATE_MESSAGE => self.activate.set(Some(PaletteInvocation {
                        target: WindowTarget::current_external(),
                    })),
                    outside_click::OUTSIDE_RELEASE => {
                        self.outside_release.set(Some((message.wParam, message.lParam)));
                    }
                    TRAY_COMMAND => {
                        let invocation = PaletteInvocation {
                            target: self.tray_invocation_target.take(),
                        };
                        self.tray_action.set(
                            TrayAction::from_command(message.wParam)
                                .map(|action| (action, invocation)),
                        );
                    }
                    _ => return self.clipboard_shortcut(message),
                }
                wake_launcher(*window, ctx);
                return true;
            }
            false
        });
    }

    fn clipboard_shortcut(&self, message: &MSG) -> bool {
        if message.message != WM_KEYDOWN
            || message.wParam != usize::from(b'V')
            || unsafe { GetKeyState(i32::from(VK_CONTROL)) } >= 0
            || unsafe { GetKeyState(i32::from(VK_MENU)) } < 0
            || unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0
        {
            return false;
        }
        let target = self.target.borrow();
        let Some((window, ctx)) = target.as_ref() else {
            return false;
        };
        if message.hwnd != *window || unsafe { IsWindowVisible(*window) } == 0 {
            return false;
        }

        // Let egui handle text paste and its normal caret/selection behavior.
        let attachment = match read_clipboard_image() {
            Ok(None) => return false,
            Ok(Some(image)) => Ok(image),
            Err(error) => Err(error),
        };
        self.clipboard.borrow_mut().push(attachment);
        ctx.request_repaint_of(egui::ViewportId::ROOT);
        true
    }
}

fn wake_launcher(window: HWND, ctx: &egui::Context) {
    if unsafe { IsWindowVisible(window) } == 0 {
        // Winit can defer a normal redraw while the HWND is hidden.
        unsafe { PostMessageW(window, WM_PAINT, 0, 0) };
    } else {
        ctx.request_repaint_of(egui::ViewportId::ROOT);
    }
}

pub(crate) fn read_clipboard_image() -> Result<Option<Attachment>, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| format!("无法打开剪贴板：{error}"))?;
    clipboard_image(&mut clipboard)
}

fn clipboard_image(clipboard: &mut arboard::Clipboard) -> Result<Option<Attachment>, String> {
    let image = match clipboard.get_image() {
        Ok(image) => image,
        Err(arboard::Error::ContentNotAvailable) => return Ok(None),
        Err(error) => return Err(format!("无法读取剪贴板图片：{error}")),
    };
    let width = u32::try_from(image.width).map_err(|_| "图片宽度超出范围。")?;
    let height = u32::try_from(image.height).map_err(|_| "图片高度超出范围。")?;
    if width == 0 || height == 0 {
        return Err("剪贴板图片尺寸无效。".into());
    }
    let rgba = image::RgbaImage::from_raw(width, height, image.bytes.into_owned())
        .ok_or("剪贴板图片像素格式无效。")?;
    Ok(Some(Attachment::Image(std::sync::Arc::new(rgba))))
}

pub struct Hotkey {
    window: HWND,
    events: Rc<HotkeyEvents>,
    shortcuts: ShortcutBindings,
    outside_click: outside_click::OutsideClick,
    startup_visibility: Option<startup::StartupVisibility>,
    _activation: ActivationListener,
    _tray: Option<Tray>,
}

impl Hotkey {
    pub fn register(
        cc: &eframe::CreationContext<'_>,
        events: Rc<HotkeyEvents>,
        instance: &SingleInstance,
        start_hidden: bool,
    ) -> io::Result<Self> {
        let handle = cc.window_handle().map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("AURIX requires a Win32 window"));
        };
        let window = handle.hwnd.get() as HWND;
        let startup_visibility = start_hidden
            .then(|| startup::StartupVisibility::keep_hidden(window))
            .transpose()?;
        let activation = instance.listen(window)?;
        events.target.replace(Some((window, cc.egui_ctx.clone())));
        if unsafe { AddClipboardFormatListener(window) } == 0 {
            eprintln!("无法监听剪贴板变化：{}", io::Error::last_os_error());
        }
        let tray = Tray::new(window, Rc::clone(&events.tray_invocation_target))
            .inspect_err(|error| eprintln!("Could not initialize the AURIX tray: {error}"))
            .ok();
        Ok(Self {
            window,
            events,
            shortcuts: ShortcutBindings::default(),
            outside_click: outside_click::OutsideClick::default(),
            startup_visibility,
            _activation: activation,
            _tray: tray,
        })
    }

    pub fn allow_initial_show(&mut self) {
        drop(self.startup_visibility.take());
    }

    pub fn recorder(&self) -> ShortcutRecorder {
        self.events.recorder.clone()
    }

    pub fn rebind(
        &mut self,
        action: ShortcutAction,
        shortcut: Shortcut,
        save: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<()> {
        let id = self.shortcuts.rebind(self.window, action, shortcut, save)?;
        self.events.shortcut_ids[action as usize].set(Some(id));
        Ok(())
    }

    pub(crate) fn take_ink(&self) -> bool {
        self.events.ink.take()
    }

    pub(crate) fn screen(&self) -> WorkArea {
        WorkArea::cursor_bounds(self.window, true)
    }

    pub(crate) fn take_toggle(&self) -> Option<PaletteInvocation> {
        self.events.toggle.take()
    }

    pub(crate) fn take_activation(&self) -> Option<PaletteInvocation> {
        self.events.activate.take()
    }

    pub(super) fn copy_capture_async(&self, ctx: &egui::Context, image: Arc<image::RgbaImage>) {
        copy_image_async(image, self.window, ctx.clone());
    }

    pub(super) fn pin_capture(
        &self,
        ctx: &egui::Context,
        image: Arc<image::RgbaImage>,
        position: Option<POINT>,
    ) -> io::Result<PinnedCapture> {
        let position = position.unwrap_or_else(|| {
            let (x, y) = self.work_area().physical(egui::pos2(24.0, 24.0));
            POINT { x, y }
        });
        PinnedCapture::open(self.window, ctx, image, position)
    }

    pub(super) fn save_capture(
        &self,
        image: &image::RgbaImage,
    ) -> io::Result<Option<std::path::PathBuf>> {
        capture::save_image(self.window, image)
    }

    pub(super) fn maintain_window_order(
        &self,
        has_extra_viewports: bool,
        exclude: Option<HWND>,
        dock: &SideWindow,
        shelf: &SideWindow,
        pins: &[PinnedCapture],
    ) {
        let windows = [self.window, dock.window, shelf.window];
        if has_extra_viewports {
            keep_tools_above_launcher_except(windows, exclude);
        }
        for pin in pins {
            pin.keep_below(windows);
        }
    }

    pub(super) fn start_capture(
        &self,
        ctx: &egui::Context,
        dock: &SideWindow,
        shelf: &SideWindow,
        mode: CaptureMode,
    ) -> io::Result<Capture> {
        // The egui visibility commands are applied after the update callback.
        for window in [self.window, dock.window, shelf.window] {
            if !window.is_null() {
                unsafe { ShowWindow(window, SW_HIDE) };
            }
        }
        Capture::start(self.window, ctx.clone(), mode)
    }

    pub(super) fn repaint_callback(
        &self,
        ctx: &egui::Context,
    ) -> impl Fn() + Send + Sync + Clone + 'static {
        let window = self.window as usize;
        let ctx = ctx.clone();
        move || wake_launcher(window as HWND, &ctx)
    }

    pub(crate) fn take_tray_action(&self) -> Option<(TrayAction, PaletteInvocation)> {
        self.events.tray_action.take()
    }

    pub fn take_clipboard(&self) -> Vec<Result<Attachment, String>> {
        std::mem::take(&mut *self.events.clipboard.borrow_mut())
    }

    pub(crate) fn watch_outside_clicks(&mut self, open: bool) {
        if open {
            if let Err(error) = self.outside_click.start(self.window) {
                eprintln!("无法监听窗口外的鼠标点击：{error}");
            }
        } else {
            self.outside_click.stop();
        }
    }

    pub(crate) fn take_outside_release(&self) -> Option<isize> {
        self.events
            .outside_release
            .take()
            .filter(|(generation, _)| self.outside_click.accepts(*generation))
            .map(|(_, hit)| hit)
    }

    pub(crate) fn recent_clipboard_input(&self) -> Option<Attachment> {
        let (changed_at, sequence) = self.events.clipboard_change.get()?;
        if !should_prefill(
            changed_at.elapsed(),
            sequence,
            unsafe { GetClipboardSequenceNumber() },
            COMMAND_COPY.load(Ordering::Relaxed),
        ) {
            return None;
        }
        let mut clipboard = arboard::Clipboard::new().ok()?;
        if let Ok(files) = clipboard.get().file_list()
            && let Some(file) = files.into_iter().next()
        {
            return Some(Attachment::File(file));
        }
        if let Ok(text) = clipboard.get_text()
            && !text.trim().is_empty()
        {
            return Some(Attachment::Text(text));
        }
        clipboard_image(&mut clipboard).ok().flatten()
    }

    pub fn layered_window(&self) -> LayeredWindow {
        LayeredWindow::new(self.window, true)
    }

    pub fn work_area(&self) -> WorkArea {
        WorkArea::for_cursor(self.window)
    }

    pub fn place(&self, area: WorkArea, position: Pos2, size: Vec2) {
        area.place(self.window, position, Some(size));
    }
}

fn enable_redirection_alpha(window: HWND) -> bool {
    let enabled = 1_i32;
    unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_REDIRECTIONBITMAP_ALPHA,
            ptr::from_ref(&enabled).cast(),
            size_of::<i32>() as u32,
        ) >= 0
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        unsafe { RemoveClipboardFormatListener(self.window) };
        self.events.target.replace(None);
    }
}

pub fn data_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("AURIX_DATA_DIR")
        .filter(|directory| !directory.is_empty())
        .or_else(|| std::env::var_os("XL_TOOLS_DATA_DIR").filter(|directory| !directory.is_empty()))
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA").map(|root| {
                let root = std::path::PathBuf::from(root);
                let current = root.join("AURIX");
                let legacy = root.join("XL Tools");
                if !current.join(crate::storage::DATABASE_FILE).exists()
                    && legacy.join(crate::storage::LEGACY_DATABASE_FILE).is_file()
                {
                    legacy
                } else {
                    current
                }
            })
        })
}

pub fn reduce_motion() -> bool {
    let mut enabled = 1_i32;
    let result = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            ptr::from_mut(&mut enabled).cast(),
            0,
        )
    };
    result != 0 && enabled == 0
}

pub struct SideWindow {
    title: Vec<u16>,
    popup_radius: Option<u8>,
    window: HWND,
    layered: Option<LayeredWindow>,
    alpha: bool,
    region_size: Option<(i32, i32, u32)>,
    app_drop_target: Option<Result<AppDropTarget, Option<String>>>,
}

impl SideWindow {
    pub fn new(title: &str) -> Self {
        Self {
            title: title.encode_utf16().chain([0]).collect(),
            popup_radius: None,
            window: ptr::null_mut(),
            layered: None,
            alpha: false,
            region_size: None,
            app_drop_target: None,
        }
    }

    pub fn floating(title: &str, radius: u8) -> Self {
        Self {
            popup_radius: Some(radius),
            ..Self::new(title)
        }
    }

    pub fn prepare(&mut self) -> bool {
        if self.window.is_null() || unsafe { IsWindow(self.window) } == 0 {
            self.app_drop_target = None;
            self.window = find_process_window(&self.title);
            self.region_size = None;
            self.layered = None;
            if self.window.is_null() {
                return false;
            }
            if self.popup_radius.is_some() {
                self.alpha = enable_redirection_alpha(self.window);
            } else {
                self.layered = Some(LayeredWindow::new(self.window, false));
                self.alpha = true;
            }
        }

        if !self.alpha
            && let Some(radius) = self.popup_radius
        {
            self.apply_popup_region(radius);
        }
        self.alpha
    }

    pub fn place(&self, area: WorkArea, position: Pos2, size: Option<Vec2>) {
        if !self.window.is_null() {
            area.place(self.window, position, size);
        }
    }

    pub fn paint_layered(&self, ctx: &egui::Context) {
        if let Some(layered) = &self.layered {
            layered.paint(ctx);
        }
    }

    pub fn peek_app_drops(&self) -> (bool, std::rc::Rc<[std::path::PathBuf]>, bool) {
        if self.window.is_null() {
            return (false, std::rc::Rc::default(), false);
        }
        if let Some(Ok(target)) = &self.app_drop_target {
            target.peek_hover()
        } else {
            (false, std::rc::Rc::default(), false)
        }
    }

    pub fn app_drops(&mut self, ctx: &egui::Context) -> Result<AppDrops, String> {
        if self.window.is_null() {
            return Ok(AppDrops::default());
        }
        match self.app_drop_target.get_or_insert_with(|| {
            AppDropTarget::register(self.window, ctx).map_err(|error| Some(error.to_string()))
        }) {
            Ok(target) => Ok(target.take(ctx)),
            Err(error) => error.take().map_or_else(|| Ok(AppDrops::default()), Err),
        }
    }

    fn apply_popup_region(&mut self, radius: u8) {
        let mut bounds = RECT::default();
        if unsafe { GetWindowRect(self.window, &mut bounds) } == 0 {
            return;
        }
        let width = bounds.right - bounds.left;
        let height = bounds.bottom - bounds.top;
        let dpi = unsafe { GetDpiForWindow(self.window) }.max(96);
        let size = (width, height, dpi);
        if width <= 0 || height <= 0 || self.region_size == Some(size) {
            return;
        }

        let radius = (f32::from(radius) * dpi as f32 / 96.0).round() as i32;
        let radius = radius.min(width / 2).min(height / 2);
        let rounded = unsafe { CreateRoundRectRgn(0, 0, width, height, 2 * radius, 2 * radius) };
        if rounded.is_null() {
            return;
        }
        if unsafe { SetWindowRgn(self.window, rounded, 1) } == 0 {
            unsafe { DeleteObject(rounded) };
        } else {
            self.region_size = Some(size);
        }
    }
}

// Only reorder our visible winit windows. Native pins and other processes
// have their own stacking rules. Never activate a window while repairing order.
#[cfg_attr(not(test), allow(dead_code))]
fn keep_tools_above_launcher(launcher: [HWND; 3]) {
    keep_tools_above_launcher_except(launcher, None);
}

fn keep_tools_above_launcher_except(launcher: [HWND; 3], exclude: Option<HWND>) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GCW_ATOM, GW_HWNDNEXT, GWL_EXSTYLE, GetClassLongW, GetTopWindow, GetWindow,
        GetWindowLongPtrW, IsIconic, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
        SWP_NOSIZE, SetWindowPos, WS_EX_TOPMOST,
    };

    unsafe {
        let z_start = std::time::Instant::now();
        let thread = GetWindowThreadProcessId(launcher[0], ptr::null_mut());
        let class = GetClassLongW(launcher[0], GCW_ATOM);
        if thread == 0 || class == 0 {
            return;
        }
        let mut above = Vec::new();
        let mut misplaced = 0;
        let mut lowest_tool = ptr::null_mut();
        let mut window = GetTopWindow(ptr::null_mut());
        while !window.is_null() {
            if GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_TOPMOST as isize == 0 {
                break;
            }
            if GetWindowThreadProcessId(window, ptr::null_mut()) == thread
                && GetClassLongW(window, GCW_ATOM) == class
                && IsWindowVisible(window) != 0
                && IsIconic(window) == 0
                && exclude != Some(window)
            {
                if launcher.contains(&window) {
                    above.push(window);
                } else {
                    lowest_tool = window;
                    misplaced = above.len();
                }
            }
            window = GetWindow(window, GW_HWNDNEXT);
        }
        let mut moved = 0_usize;
        for &window in above[..misplaced].iter().rev() {
            SetWindowPos(
                window,
                lowest_tool,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER,
            );
            moved += 1;
        }
        perf::record_z(z_start.elapsed().as_secs_f32() * 1000.0, moved);
    }
}

pub(crate) mod perf {
    use std::{
        cell::RefCell,
        io::Write,
        time::Instant,
    };

    #[derive(Default)]
    struct State {
        started: Option<Instant>,
        last_update_end: Option<Instant>,
        last_anim_active: Option<Instant>,
        animating: bool,
        anim_open: bool,
        frame_count: usize,
        gap_sum: f32,
        gap_max: f32,
        z_ms: f32,
        z_moved: usize,
        tex_inv: usize,
        pal_read_ms: f32,
        pal_pres_ms: f32,
        side_read_ms: f32,
        side_pres_ms: f32,
        side_presents: usize,
        buf: String,
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::default());
    }

    fn t_ms(s: &mut State, now: Instant) -> u128 {
        s.started.get_or_insert(now).elapsed().as_millis()
    }

    pub(crate) fn record_z(ms: f32, moved: usize) {
        STATE.with_borrow_mut(|s| {
            s.z_ms += ms;
            s.z_moved += moved;
        });
    }

    pub(crate) fn record_tex_invalidation() {
        STATE.with_borrow_mut(|s| {
            s.tex_inv += 1;
        });
    }

    pub(crate) fn record_layer(is_palette: bool, read_ms: f32, pres_ms: f32) {
        STATE.with_borrow_mut(|s| {
            if is_palette {
                s.pal_read_ms += read_ms;
                s.pal_pres_ms += pres_ms;
            } else {
                s.side_read_ms += read_ms;
                s.side_pres_ms += pres_ms;
                s.side_presents += 1;
            }
        });
    }

    pub(crate) fn record_settings_draw(dur_ms: f32, minimized: bool, open: bool) {
        let now = Instant::now();
        STATE.with_borrow_mut(|s| {
            let near_anim = s.animating
                || s.last_anim_active
                    .is_some_and(|t| now.saturating_duration_since(t).as_millis() < 400);
            if near_anim {
                let t = t_ms(s, now);
                let _ = std::fmt::Write::write_fmt(
                    &mut s.buf,
                    format_args!(
                        "t={t} ev=settings_draw dur={dur_ms:.2}ms open={} min={}\n",
                        u8::from(open),
                        u8::from(minimized),
                    ),
                );
            }
        });
    }

    pub(crate) fn begin_update(now: Instant, animating: bool, open: bool) -> f32 {
        STATE.with_borrow_mut(|s| {
            let gap = if s.animating {
                s.last_update_end
                    .map_or(0.0, |end| now.saturating_duration_since(end).as_secs_f32() * 1000.0)
            } else {
                0.0
            };
            if animating && !s.animating {
                s.frame_count = 0;
                s.gap_sum = 0.0;
                s.gap_max = 0.0;
                s.anim_open = open;
                let t = t_ms(s, now);
                let _ = std::fmt::Write::write_fmt(
                    &mut s.buf,
                    format_args!("=== anim start t={t} open={} ===\n", u8::from(open)),
                );
            }
            s.animating = animating;
            if animating {
                s.last_anim_active = Some(now);
            }
            gap
        })
    }

    pub(crate) fn end_update(
        now: Instant,
        open: bool,
        animating: bool,
        vp_count: usize,
        settings_open: bool,
        settings_min: bool,
        gap_ms: f32,
        upd_ms: f32,
        pal_ms: f32,
        dock_ms: f32,
        shelf_ms: f32,
    ) {
        let mut to_flush = None;
        STATE.with_borrow_mut(|s| {
            let z_ms = std::mem::take(&mut s.z_ms);
            let z_moved = std::mem::take(&mut s.z_moved);
            let tex_inv = std::mem::take(&mut s.tex_inv);
            let pal_read = std::mem::take(&mut s.pal_read_ms);
            let pal_pres = std::mem::take(&mut s.pal_pres_ms);
            let side_read = std::mem::take(&mut s.side_read_ms);
            let side_pres = std::mem::take(&mut s.side_pres_ms);
            let side_cnt = std::mem::take(&mut s.side_presents);

            if s.animating || animating {
                let t = t_ms(s, now);
                if !s.animating && animating {
                    s.frame_count = 0;
                    s.gap_sum = 0.0;
                    s.gap_max = 0.0;
                    s.anim_open = open;
                    let _ = std::fmt::Write::write_fmt(
                        &mut s.buf,
                        format_args!("=== anim start t={t} open={} ===\n", u8::from(open)),
                    );
                }
                let _ = std::fmt::Write::write_fmt(
                    &mut s.buf,
                    format_args!(
                        "t={t} open={} vp={vp_count} s_open={} s_min={} gap={gap_ms:.2} upd={upd_ms:.2} pal={pal_ms:.2} dock={dock_ms:.2} shelf={shelf_ms:.2} z={z_ms:.2}(mv={z_moved}) pread={pal_read:.2} ppres={pal_pres:.2} sread={side_read:.2} spres={side_pres:.2}(n={side_cnt}) tex={tex_inv}\n",
                        u8::from(open),
                        u8::from(settings_open),
                        u8::from(settings_min),
                    ),
                );
                s.frame_count += 1;
                if gap_ms > 0.0 {
                    s.gap_sum += gap_ms;
                    s.gap_max = s.gap_max.max(gap_ms);
                }
            }
            if s.animating && !animating {
                let avg = if s.frame_count > 1 {
                    s.gap_sum / (s.frame_count - 1) as f32
                } else {
                    0.0
                };
                let _ = std::fmt::Write::write_fmt(
                    &mut s.buf,
                    format_args!(
                        "--- anim end open={} frames={} avg_gap={avg:.2}ms max_gap={:.2}ms ---\n",
                        u8::from(s.anim_open),
                        s.frame_count,
                        s.gap_max,
                    ),
                );
                to_flush = Some(std::mem::take(&mut s.buf));
            }
            s.animating = animating;
            s.last_update_end = Some(now);
        });
        if let Some(text) = to_flush
            && let Some(dir) = super::data_dir()
        {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(dir.join("perf-anim.log"))
                .and_then(|mut f| f.write_all(text.as_bytes()));
        }
    }
}

pub(crate) fn configure_named_panel(title: &str) -> Option<HWND> {
    let title = title.encode_utf16().chain([0]).collect::<Vec<_>>();
    let window = find_process_window(&title);
    if window.is_null() {
        return None;
    }
    panel::install_frameless(window, aurix_plugin_sdk::theme::ISLAND_BG);
    Some(window)
}

pub(crate) fn find_process_window(title: &[u16]) -> HWND {
    let mut window = ptr::null_mut();
    loop {
        window = unsafe { FindWindowExW(ptr::null_mut(), window, ptr::null(), title.as_ptr()) };
        if window.is_null() {
            return window;
        }
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, &mut pid) };
        if pid == std::process::id() {
            return window;
        }
    }
}

pub fn show_error(error: &str) {
    let message: Vec<_> = error.encode_utf16().chain([0]).collect();
    let title: Vec<_> = "AURIX".encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR | MB_OK,
        )
    };
}
