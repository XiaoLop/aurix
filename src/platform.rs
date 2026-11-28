use std::{
    cell::{Cell, RefCell},
    io, ptr,
    rc::Rc,
};

use eframe::egui::{self, Rect, pos2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::{
        HiDpi::GetDpiForSystem,
        Input::KeyboardAndMouse::{MOD_ALT, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey},
        WindowsAndMessaging::{
            IsWindowVisible, MB_ICONERROR, MB_OK, MSG, MessageBoxW, PostMessageW,
            SPI_GETCLIENTAREAANIMATION, SPI_GETWORKAREA, SystemParametersInfoW, WM_HOTKEY,
            WM_PAINT,
        },
    },
};
use winit::{event_loop::EventLoopBuilder, platform::windows::EventLoopBuilderExtWindows};

const HOTKEY_ID: i32 = 1;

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
