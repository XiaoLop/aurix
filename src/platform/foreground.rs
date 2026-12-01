use std::{os::windows::ffi::OsStringExt, path::PathBuf};

use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
        },
        WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, SetForegroundWindow},
    },
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct WindowTarget {
    handle: usize,
    process: u32,
    thread: u32,
}

impl WindowTarget {
    pub(super) fn from_handle(handle: HWND) -> Option<Self> {
        if handle.is_null() {
            return None;
        }
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(handle, &mut process) };
        (thread != 0 && process != 0).then_some(Self {
            handle: handle as usize,
            process,
            thread,
        })
    }

    pub(super) fn current_external() -> Option<Self> {
        Self::from_handle(unsafe { GetForegroundWindow() })
            .filter(|window| window.process != std::process::id())
    }

    pub(super) fn executable(self) -> Option<PathBuf> {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, self.process) };
        if process.is_null() {
            return None;
        }
        let mut path = vec![0; 32_768];
        let mut len = path.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) };
        unsafe { CloseHandle(process) };
        (ok != 0).then(|| std::ffi::OsString::from_wide(&path[..len as usize]).into())
    }
}

pub(crate) fn paste_into(target: WindowTarget) -> bool {
    let handle = target.handle as HWND;
    let current = WindowTarget::from_handle(unsafe { GetForegroundWindow() });
    if !current.is_some_and(|window| window.process == std::process::id())
        || WindowTarget::from_handle(handle) != Some(target)
        || [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
            .into_iter()
            .any(|key| unsafe { GetAsyncKeyState(i32::from(key)) < 0 })
        || unsafe { SetForegroundWindow(handle) == 0 || GetForegroundWindow() != handle }
    {
        return false;
    }

    let input = [
        (VK_CONTROL, 0),
        (VK_V, 0),
        (VK_V, KEYEVENTF_KEYUP),
        (VK_CONTROL, KEYEVENTF_KEYUP),
    ]
    .map(|(key, flags)| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
    let sent = unsafe {
        SendInput(
            input.len() as u32,
            input.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    sent == input.len() as u32
}
