use std::{ffi::OsString, mem::size_of, os::windows::ffi::OsStringExt, path::Path, ptr};

use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND},
    System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    },
    UI::WindowsAndMessaging::{
        FLASHW_TRAY, FLASHWINFO, FindWindowExW, FlashWindowEx, GW_OWNER, GetForegroundWindow,
        GetWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
        IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
    },
};

pub(super) fn is_edge_executable(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("msedge.exe"))
}

pub(super) fn activate_existing() -> bool {
    let Some(window) = find_existing() else {
        return false;
    };
    focus_window(window);
    true
}

fn find_existing() -> Option<HWND> {
    let class: Vec<_> = "Chrome_WidgetWin_1".encode_utf16().chain([0]).collect();
    let mut window: HWND = ptr::null_mut();
    loop {
        window = unsafe { FindWindowExW(ptr::null_mut(), window, class.as_ptr(), ptr::null()) };
        if window.is_null() {
            return None;
        }
        if unsafe { IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null() }
            && is_edge_window(window)
        {
            return Some(window);
        }
    }
}

fn is_edge_window(window: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    if pid == 0 {
        return false;
    }
    if let Some(exe) = process_image(pid) {
        return is_edge_executable(Path::new(&exe));
    }
    // Some restricted processes cannot inspect an elevated browser's executable.
    // A visible Chromium browser window still exposes its caption through Win32.
    let len = unsafe { GetWindowTextLengthW(window) };
    if len == 0 {
        return false;
    }
    let mut buffer = vec![0; len as usize + 1];
    let read = unsafe { GetWindowTextW(window, buffer.as_mut_ptr(), len + 1) };
    is_edge_caption(&String::from_utf16_lossy(&buffer[..read as usize]))
}

fn process_image(pid: u32) -> Option<OsString> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut file = vec![0; 32_768];
        let mut len = file.len() as u32;
        let success =
            QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, file.as_mut_ptr(), &mut len);
        CloseHandle(process);
        (success != 0).then(|| OsString::from_wide(&file[..len as usize]))
    }
}

fn is_edge_caption(caption: &str) -> bool {
    // Microsoft Edge may insert a zero-width space in its product name.
    caption
        .replace('\u{200b}', "")
        .ends_with(" - Microsoft Edge")
}

fn focus_window(window: HWND) {
    unsafe {
        if GetForegroundWindow() == window {
            return;
        }
        if IsIconic(window) != 0 {
            ShowWindowAsync(window, SW_RESTORE);
        }
        // Windows can refuse foreground activation. Signal the existing window without relaunching.
        if SetForegroundWindow(window) == 0 && GetForegroundWindow() != window {
            FlashWindowEx(&FLASHWINFO {
                cbSize: size_of::<FLASHWINFO>() as u32,
                hwnd: window,
                dwFlags: FLASHW_TRAY,
                uCount: 3,
                dwTimeout: 0,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_edge_by_executable_name() {
        assert!(is_edge_executable(Path::new(r"C:\Apps\MSEDGE.EXE")));
        assert!(!is_edge_executable(Path::new(
            r"C:\Apps\Microsoft Edge.lnk"
        )));
        assert!(!is_edge_executable(Path::new(
            r"C:\Apps\msedgewebview2.exe"
        )));
    }

    #[test]
    fn edge_caption_fallback_ignores_zero_width_space() {
        assert!(is_edge_caption(
            "Example - Personal - Microsoft\u{200b} Edge"
        ));
        assert!(!is_edge_caption("Microsoft Edge - Google Chrome"));
    }
}
