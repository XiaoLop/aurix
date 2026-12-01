use std::{
    cell::{Cell, RefCell},
    io, ptr,
    rc::Rc,
};

use eframe::egui::{self, Pos2, Vec2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::DwmSetWindowAttribute,
        Gdi::{CreateRoundRectRgn, DeleteObject, SetWindowRgn},
    },
    UI::{
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{GetKeyState, MOD_ALT, MOD_SHIFT, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_CONTROL, VK_MENU, VK_SHIFT},
        WindowsAndMessaging::{
            FindWindowExW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
            MB_ICONERROR, MB_OK, MSG, MessageBoxW, PostMessageW, SPI_GETCLIENTAREAANIMATION,
            SW_HIDE, ShowWindow, SystemParametersInfoW, WM_CLIPBOARDUPDATE,
            WM_HOTKEY, WM_KEYDOWN, WM_PAINT,
        },
    },
};
use winit::{event_loop::EventLoopBuilder, platform::windows::EventLoopBuilderExtWindows};

use crate::{plugins::Attachment, ui::CaptureMode};

mod app_drop;
mod app_index;
mod capture;
mod clipboard_history;
mod foreground;
mod layered_window;
mod monitor;
mod ocr;
mod shell;
mod shortcuts;
mod single_instance;
mod startup;
mod system_usage;
mod tray;
mod windows_entries;
use app_drop::AppDropTarget;
pub use app_drop::AppDrops;
pub use app_index::{AppIndex, IndexedApp, PowerAction, SearchTarget, matching_apps};
pub(super) use capture::{Capture, PinnedCapture, SelectionAction, copy_image};
use clipboard_history::ClipboardUpdates;
pub(crate) use clipboard_history::{
    ClipboardHistory, HistoryEntry, HistoryEvent, sequence as clipboard_sequence,
};
pub(crate) use foreground::{RunningWindow, WindowContext, WindowList, WindowTarget, paste_into};
pub(super) use layered_window::LayeredWindow;
pub use monitor::WorkArea;
pub(super) use ocr::Ocr;
pub use shell::{
    BuiltinApp, LaunchError, LaunchOutcome, app_icon, builtin_icon, launch_app, launch_builtin,
    open_path, resolve_shortcut, same_path,
};
use shortcuts::ShortcutBindings;
pub use shortcuts::{Shortcut, ShortcutAction};
pub use single_instance::SingleInstance;
use single_instance::{ACTIVATE_MESSAGE, ActivationListener};
pub use startup::{STARTUP_ARGUMENT, set_startup_enabled, startup_enabled};
pub use system_usage::{USAGE_SAMPLE_INTERVAL, UsageMonitor};
pub use tray::TrayAction;
use tray::{TRAY_COMMAND, Tray};

// The two configurable shortcuts alternate between Win32 IDs 1–4.
const CLIPBOARD_HISTORY_HOTKEY_ID: i32 = 5;
// This Windows 11 attribute is newer than the SDK bindings in use.
const DWMWA_REDIRECTIONBITMAP_ALPHA: u32 = 39;

#[derive(Default)]
pub struct HotkeyEvents {
    toggle: Cell<Option<PaletteInvocation>>,
    activate: Cell<Option<PaletteInvocation>>,
    shortcut_ids: [Cell<Option<usize>>; 2],
    capture: Cell<bool>,
    open_clipboard_history: Cell<Option<PaletteInvocation>>,
    tray_invocation_target: Rc<Cell<Option<WindowTarget>>>,
    clipboard_updates: RefCell<Option<ClipboardUpdates>>,
    tray_action: Cell<Option<(TrayAction, PaletteInvocation)>>,
    clipboard: RefCell<Vec<Result<Attachment, String>>>,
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
            if let Some((window, ctx)) = self.target.borrow().as_ref()
                && message.hwnd == *window
            {
                match message.message {
                    WM_HOTKEY if self.shortcut_ids[0].get() == Some(message.wParam) => {
                        if self.toggle.take().is_none() {
                            self.toggle.set(Some(PaletteInvocation {
                                target: WindowTarget::current_external(),
                            }));
                        }
                    }
                    WM_HOTKEY if self.shortcut_ids[1].get() == Some(message.wParam) => {
                        self.capture.set(true);
                    }
                    ACTIVATE_MESSAGE => self.activate.set(Some(PaletteInvocation {
                        target: WindowTarget::current_external(),
                    })),
                    WM_HOTKEY if message.wParam == CLIPBOARD_HISTORY_HOTKEY_ID as usize => {
                        self.open_clipboard_history.set(Some(PaletteInvocation {
                            target: WindowTarget::current_external(),
                        }));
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
                    WM_CLIPBOARDUPDATE => {
                        if let Some(updates) = self.clipboard_updates.borrow().as_ref() {
                            updates.changed();
                        }
                        return true;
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

        let attachment = if unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0 {
            read_clipboard_text()
        } else {
            // Let egui handle text paste and its normal caret/selection behavior.
            match read_clipboard_image() {
                Ok(None) => return false,
                Ok(Some(image)) => Ok(image),
                Err(error) => Err(error),
            }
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

pub fn read_clipboard_text() -> Result<Attachment, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| format!("无法打开剪贴板：{error}"))?;
    match clipboard.get_text() {
        Ok(text) if !text.is_empty() => Ok(Attachment::Text(text)),
        Ok(_) | Err(arboard::Error::ContentNotAvailable) => Err("剪贴板中没有文字。".into()),
        Err(error) => Err(format!("无法读取剪贴板文字：{error}")),
    }
}

fn read_clipboard_image() -> Result<Option<Attachment>, String> {
    let mut clipboard =
        arboard::Clipboard::new().map_err(|error| format!("无法打开剪贴板：{error}"))?;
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
    _activation: ActivationListener,
    _tray: Option<Tray>,
}

impl Hotkey {
    pub fn register(
        cc: &eframe::CreationContext<'_>,
        events: Rc<HotkeyEvents>,
        instance: &SingleInstance,
    ) -> io::Result<Self> {
        let handle = cc.window_handle().map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("AURIX requires a Win32 window"));
        };
        let window = handle.hwnd.get() as HWND;
        let activation = instance.listen(window)?;
        events.target.replace(Some((window, cc.egui_ctx.clone())));
        let tray = Tray::new(window, Rc::clone(&events.tray_invocation_target))
            .inspect_err(|error| eprintln!("Could not initialize the AURIX tray: {error}"))
            .ok();
        Ok(Self {
            window,
            events,
            shortcuts: ShortcutBindings::default(),
            _activation: activation,
            _tray: tray,
        })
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

    pub fn shortcut(&self, action: ShortcutAction) -> Option<Shortcut> {
        self.shortcuts.active(action)
    }

    pub(crate) fn take_toggle(&self) -> Option<PaletteInvocation> {
        self.events.toggle.take()
    }

    pub(crate) fn take_activation(&self) -> Option<PaletteInvocation> {
        self.events.activate.take()
    }

    pub fn take_capture(&self) -> bool {
        self.events.capture.replace(false)
    }

    pub(crate) fn take_clipboard_history_open(&self) -> Option<PaletteInvocation> {
        self.events.open_clipboard_history.take()
    }

    pub fn start_clipboard_history(&self, ctx: &egui::Context) -> io::Result<ClipboardHistory> {
        let dir = data_dir().ok_or_else(|| io::Error::other("找不到数据目录"))?;
        let (history, updates) = ClipboardHistory::start(self.window, dir, ctx.clone())?;
        self.events.clipboard_updates.replace(Some(updates));
        // Keyword search stays available when another program owns the shortcut.
        unsafe {
            RegisterHotKey(
                self.window,
                CLIPBOARD_HISTORY_HOTKEY_ID,
                MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                u32::from(b'V'),
            );
        }
        Ok(history)
    }

    pub(super) fn pin_capture(
        &self,
        ctx: &egui::Context,
        selection: capture::Selection,
    ) -> io::Result<PinnedCapture> {
        PinnedCapture::open(self.window, ctx, selection)
    }

    pub(super) fn save_capture(&self, image: &image::RgbaImage) -> io::Result<()> {
        capture::save_image(self.window, image)
    }

    pub(super) fn keep_windows_above_pins(
        &self,
        dock: &SideWindow,
        shelf: &SideWindow,
        pins: &[PinnedCapture],
    ) {
        let windows = [self.window, dock.window, shelf.window];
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

    pub(super) fn repaint_callback(&self, ctx: &egui::Context) -> impl Fn() + Send + Sync + 'static {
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
        unsafe { UnregisterHotKey(self.window, CLIPBOARD_HISTORY_HOTKEY_ID) };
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

fn find_process_window(title: &[u16]) -> HWND {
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
