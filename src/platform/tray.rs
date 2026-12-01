use std::{cell::Cell, io, ptr, rc::Rc};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    UI::{
        Shell::{
            DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE,
            NIM_SETFOCUS, NIM_SETVERSION, NIN_SELECT, NINF_KEY, NOTIFYICON_VERSION_4,
            NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, RemoveWindowSubclass, SetWindowSubclass,
            Shell_NotifyIconGetRect, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{
            AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu,
            GetCursorPos, HICON, MF_STRING, PostMessageW, RegisterWindowMessageW,
            SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu,
            WM_APP, WM_CONTEXTMENU, WM_LBUTTONUP, WM_NCDESTROY, WM_NULL, WM_RBUTTONUP,
        },
    },
};
use windows_sys::w;

use super::foreground::WindowTarget;

const ICON_ID: u32 = 1;
const SUBCLASS_ID: usize = 1;
const TRAY_CALLBACK: u32 = WM_APP + 1;
pub(super) const TRAY_COMMAND: u32 = WM_APP + 2;
const NIN_KEYSELECT: u32 = NIN_SELECT | NINF_KEY;

const ICON_BYTES: &[u8] = include_bytes!("../../assets/tray-icon.png");

#[repr(align(4))]
struct IconResource([u8; ICON_BYTES.len()]);

static ICON_RESOURCE: IconResource = IconResource(*include_bytes!("../../assets/tray-icon.png"));

#[derive(Clone, Copy)]
pub enum TrayAction {
    Open = 1,
    Exit = 2,
    ReloadPlugins = 3,
    RestorePinMouse = 4,
}

impl TrayAction {
    pub(super) fn from_command(command: usize) -> Option<Self> {
        match command {
            value if value == Self::Open as usize => Some(Self::Open),
            value if value == Self::Exit as usize => Some(Self::Exit),
            value if value == Self::ReloadPlugins as usize => Some(Self::ReloadPlugins),
            value if value == Self::RestorePinMouse as usize => Some(Self::RestorePinMouse),
            _ => None,
        }
    }
}

pub(super) struct Tray(Box<TrayState>);

struct TrayState {
    window: Cell<HWND>,
    icon: HICON,
    taskbar_created: u32,
    invocation_target: Rc<Cell<Option<WindowTarget>>>,
}

impl Tray {
    pub(super) fn new(
        window: HWND,
        invocation_target: Rc<Cell<Option<WindowTarget>>>,
    ) -> io::Result<Self> {
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        if taskbar_created == 0 {
            return Err(io::Error::last_os_error());
        }
        let icon = unsafe {
            CreateIconFromResourceEx(
                ICON_RESOURCE.0.as_ptr(),
                ICON_RESOURCE.0.len() as u32,
                1,
                0x0003_0000,
                0,
                0,
                0,
            )
        };
        if icon.is_null() {
            return Err(io::Error::last_os_error());
        }

        let state = Box::new(TrayState {
            window: Cell::new(ptr::null_mut()),
            icon,
            taskbar_created,
            invocation_target,
        });
        // The box stays at a fixed address until the subclass has been removed.
        let reference = ptr::from_ref(state.as_ref()) as usize;
        if unsafe { SetWindowSubclass(window, Some(tray_proc), SUBCLASS_ID, reference) } == 0 {
            unsafe { DestroyIcon(icon) };
            return Err(io::Error::other(
                "Could not install the tray window callback",
            ));
        }
        state.window.set(window);
        state.register();
        Ok(Self(state))
    }
}

impl TrayState {
    fn register(&self) {
        let mut data = NOTIFYICONDATAW {
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: TRAY_CALLBACK,
            hIcon: self.icon,
            ..notification(self.window.get())
        };
        for (index, unit) in "AURIX".encode_utf16().enumerate() {
            data.szTip[index] = unit;
        }
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &data) != 0 {
                Shell_NotifyIconW(NIM_SETVERSION, &data);
            } else {
                eprintln!("Could not add the AURIX notification icon");
            }
        }
    }

    fn detach(&self) {
        let window = self.window.replace(ptr::null_mut());
        if !window.is_null() {
            unsafe {
                RemoveWindowSubclass(window, Some(tray_proc), SUBCLASS_ID);
                Shell_NotifyIconW(NIM_DELETE, &notification(window));
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.0.detach();
        unsafe { DestroyIcon(self.0.icon) };
    }
}

fn notification(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    }
}

unsafe extern "system" fn tray_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _subclass: usize,
    reference: usize,
) -> LRESULT {
    // Both installation and callbacks run on the window's event-loop thread.
    let state = unsafe { &*(reference as *const TrayState) };
    if message == state.taskbar_created {
        state.register();
    } else if message == WM_NCDESTROY {
        state.detach();
    } else if message == TRAY_CALLBACK {
        match lparam as u16 as u32 {
            NIN_SELECT | NIN_KEYSELECT | WM_LBUTTONUP => {
                state
                    .invocation_target
                    .set(WindowTarget::current_external());
                post_action(window, TrayAction::Open as u32)
            }
            WM_CONTEXTMENU => show_menu(window, state),
            WM_RBUTTONUP if lparam == WM_RBUTTONUP as LPARAM => show_menu(window, state),
            _ => {}
        }
        return 0;
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

fn post_action(window: HWND, action: u32) {
    unsafe { PostMessageW(window, TRAY_COMMAND, action as usize, 0) };
}

fn show_menu(window: HWND, state: &TrayState) {
    let invocation_target = WindowTarget::current_external();
    let identifier = NOTIFYICONIDENTIFIER {
        cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
        hWnd: window,
        uID: ICON_ID,
        ..Default::default()
    };
    let mut rect = RECT::default();
    let mut position = POINT::default();
    unsafe {
        if Shell_NotifyIconGetRect(&identifier, &mut rect) >= 0 {
            position.x = rect.left;
            position.y = rect.bottom;
        } else if GetCursorPos(&mut position) == 0 {
            return;
        }

        let menu = CreatePopupMenu();
        if menu.is_null() {
            return;
        }
        let mut command = 0;
        if AppendMenuW(menu, MF_STRING, TrayAction::Open as usize, w!("打开 AURIX")) != 0
            && AppendMenuW(
                menu,
                MF_STRING,
                TrayAction::ReloadPlugins as usize,
                w!("重新加载插件"),
            ) != 0
            && AppendMenuW(
                menu,
                MF_STRING,
                TrayAction::RestorePinMouse as usize,
                w!("恢复贴图鼠标操作"),
            ) != 0
            && AppendMenuW(menu, MF_STRING, TrayAction::Exit as usize, w!("退出")) != 0
        {
            SetForegroundWindow(window);
            command = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                position.x,
                position.y,
                0,
                window,
                ptr::null(),
            ) as u32;
            PostMessageW(window, WM_NULL, 0, 0);
            Shell_NotifyIconW(NIM_SETFOCUS, &notification(window));
        }
        DestroyMenu(menu);
        if command != 0 {
            state.invocation_target.set(invocation_target);
            post_action(window, command);
        }
    }
}
