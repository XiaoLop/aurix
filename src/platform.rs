use std::{
    cell::{Cell, RefCell},
    io, ptr,
    rc::Rc,
};

use eframe::egui::{self, Rect, pos2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::DwmSetWindowAttribute,
        Gdi::{CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, RGN_OR, SetWindowRgn},
    },
    UI::{
        HiDpi::{GetDpiForSystem, GetDpiForWindow},
        Input::KeyboardAndMouse::{MOD_ALT, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey},
        WindowsAndMessaging::{
            FindWindowExW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsWindowVisible,
            MB_ICONERROR, MB_OK, MSG, MessageBoxW, PostMessageW, SPI_GETCLIENTAREAANIMATION,
            SPI_GETWORKAREA, SystemParametersInfoW, WM_HOTKEY, WM_PAINT,
        },
    },
};
use winit::{event_loop::EventLoopBuilder, platform::windows::EventLoopBuilderExtWindows};

use crate::{Edge, SIDE_RADIUS};

mod app_drop;
mod shell;
use app_drop::AppDropTarget;
pub use app_drop::AppDrops;
pub use shell::{
    BuiltinApp, LaunchError, LaunchOutcome, app_icon, builtin_icon, launch_app, launch_builtin,
    open_path, same_path,
};

const HOTKEY_ID: i32 = 1;
// This Windows 11 attribute is newer than the SDK bindings in use.
const DWMWA_REDIRECTIONBITMAP_ALPHA: u32 = 39;

#[derive(Default)]
pub struct HotkeyEvents {
    toggle: Cell<bool>,
    target: RefCell<Option<(HWND, egui::Context)>>,
}

impl HotkeyEvents {
    pub fn install<T: 'static>(self: Rc<Self>, builder: &mut EventLoopBuilder<T>) {
        builder.with_msg_hook(move |message| {
            // Winit supplies a pointer to the live Win32 MSG for the duration of this callback.
            let message = unsafe { &*message.cast::<MSG>() };
            if message.message == WM_HOTKEY
                && message.wParam == HOTKEY_ID as usize
                && let Some((window, ctx)) = self.target.borrow().as_ref()
                && message.hwnd == *window
            {
                self.toggle.set(!self.toggle.get());
                if unsafe { IsWindowVisible(*window) } == 0 {
                    // Winit can defer a normal redraw while the HWND is hidden.
                    unsafe { PostMessageW(*window, WM_PAINT, 0, 0) };
                } else {
                    ctx.request_repaint_of(egui::ViewportId::ROOT);
                }
                return true;
            }
            false
        });
    }
}

pub struct Hotkey {
    window: HWND,
    events: Rc<HotkeyEvents>,
}

impl Hotkey {
    pub fn register(
        cc: &eframe::CreationContext<'_>,
        events: Rc<HotkeyEvents>,
    ) -> io::Result<Self> {
        let handle = cc.window_handle().map_err(io::Error::other)?;
        let RawWindowHandle::Win32(handle) = handle.as_raw() else {
            return Err(io::Error::other("XL Tools requires a Win32 window"));
        };
        let window = handle.hwnd.get() as HWND;
        let result =
            unsafe { RegisterHotKey(window, HOTKEY_ID, MOD_ALT | MOD_NOREPEAT, u32::from(b'X')) };
        if result == 0 {
            return Err(io::Error::other(format!(
                "Could not register Alt+X. Close any app using the same shortcut and restart XL Tools.\n\n{}",
                io::Error::last_os_error()
            )));
        }
        events.target.replace(Some((window, cc.egui_ctx.clone())));
        Ok(Self { window, events })
    }

    pub fn take_toggle(&self) -> bool {
        self.events.toggle.replace(false)
    }
}

impl Drop for Hotkey {
    fn drop(&mut self) {
        unsafe { UnregisterHotKey(self.window, HOTKEY_ID) };
        self.events.target.replace(None);
    }
}

pub fn work_area() -> Rect {
    let mut bounds = RECT::default();
    let result =
        unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, ptr::from_mut(&mut bounds).cast(), 0) };
    if result == 0 {
        return Rect::from_min_max(pos2(0.0, 0.0), pos2(1280.0, 720.0));
    }
    let scale = unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0;
    Rect::from_min_max(
        pos2(bounds.left as f32 / scale, bounds.top as f32 / scale),
        pos2(bounds.right as f32 / scale, bounds.bottom as f32 / scale),
    )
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
    edge: Option<Edge>,
    radius: u8,
    window: HWND,
    alpha: bool,
    region_size: Option<(i32, i32, u32)>,
    app_drop_target: Option<Result<AppDropTarget, Option<String>>>,
}

impl SideWindow {
    pub fn new(title: &str, edge: Edge) -> Self {
        Self {
            title: title.encode_utf16().chain([0]).collect(),
            edge: Some(edge),
            radius: SIDE_RADIUS,
            window: ptr::null_mut(),
            alpha: false,
            region_size: None,
            app_drop_target: None,
        }
    }

    pub fn floating(title: &str, radius: u8) -> Self {
        Self {
            title: title.encode_utf16().chain([0]).collect(),
            edge: None,
            radius,
            window: ptr::null_mut(),
            alpha: false,
            region_size: None,
            app_drop_target: None,
        }
    }

    pub fn prepare(&mut self) -> bool {
        if self.window.is_null() || unsafe { IsWindow(self.window) } == 0 {
            self.app_drop_target = None;
            self.window = find_process_window(&self.title);
            self.region_size = None;
            if self.window.is_null() {
                return false;
            }
            let enabled = 1_i32;
            self.alpha = unsafe {
                DwmSetWindowAttribute(
                    self.window,
                    DWMWA_REDIRECTIONBITMAP_ALPHA,
                    ptr::from_ref(&enabled).cast(),
                    size_of::<i32>() as u32,
                ) >= 0
            };
        }

        self.apply_region();
        self.alpha
    }

    pub fn app_drops(&mut self, ctx: &egui::Context) -> Result<AppDrops, String> {
        if self.window.is_null() {
            return Ok(AppDrops::default());
        }
        match self.app_drop_target.get_or_insert_with(|| {
            AppDropTarget::register(self.window, ctx).map_err(|error| Some(error.to_string()))
        }) {
            Ok(target) => Ok(target.take()),
            Err(error) => error.take().map_or_else(|| Ok(AppDrops::default()), Err),
        }
    }

    fn apply_region(&mut self) {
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

        let radius = (f32::from(self.radius) * dpi as f32 / 96.0).round() as i32;
        let radius = radius.min(width / 2).min(height / 2);
        let rounded = unsafe { CreateRoundRectRgn(0, 0, width, height, 2 * radius, 2 * radius) };
        if rounded.is_null() {
            return;
        }

        // Square off only the side that sits against the screen edge, if docked.
        if let Some(edge) = self.edge {
            let square = unsafe {
                match edge {
                    Edge::Left => CreateRectRgn(0, 0, width / 2, height),
                    Edge::Right => CreateRectRgn(width / 2, 0, width, height),
                }
            };
            if !square.is_null() {
                let combined = unsafe { CombineRgn(rounded, rounded, square, RGN_OR) };
                unsafe { DeleteObject(square) };
                if combined != 0 && unsafe { SetWindowRgn(self.window, rounded, 1) } != 0 {
                    // Windows takes ownership of the region on success.
                    self.region_size = Some(size);
                    return;
                }
            }
        } else if unsafe { SetWindowRgn(self.window, rounded, 1) } != 0 {
            self.region_size = Some(size);
            return;
        }
        unsafe { DeleteObject(rounded) };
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
    let title: Vec<_> = "XL Tools".encode_utf16().chain([0]).collect();
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR | MB_OK,
        )
    };
}
