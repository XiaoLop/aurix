use std::{io, os::windows::ffi::OsStrExt, path::Path, ptr};

use windows_sys::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM},
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE,
            REG_SZ, RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
            RegSetValueExW,
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                GWL_STYLE, STYLESTRUCT, SWP_NOACTIVATE, SWP_SHOWWINDOW, WINDOWPOS, WM_NCDESTROY,
                WM_STYLECHANGING, WM_WINDOWPOSCHANGING, WS_VISIBLE,
            },
        },
    },
    w,
};

const RUN_KEY: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const VALUE: *const u16 = w!("AURIX");
pub const STARTUP_ARGUMENT: &str = "--startup";

const VISIBILITY_SUBCLASS_ID: usize = 1;

pub(super) struct StartupVisibility(HWND);

impl StartupVisibility {
    pub(super) fn keep_hidden(window: HWND) -> io::Result<Self> {
        // eframe 0.33 asks winit to show the root window after the first render,
        // even when the viewport was created hidden.
        if unsafe { SetWindowSubclass(window, Some(keep_hidden), VISIBILITY_SUBCLASS_ID, 0) } == 0 {
            return Err(io::Error::other("无法保持命令面板在启动时隐藏"));
        }
        Ok(Self(window))
    }
}

impl Drop for StartupVisibility {
    fn drop(&mut self) {
        unsafe { RemoveWindowSubclass(self.0, Some(keep_hidden), VISIBILITY_SUBCLASS_ID) };
    }
}

unsafe extern "system" fn keep_hidden(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass_id: usize,
    _reference: usize,
) -> LRESULT {
    match message {
        WM_WINDOWPOSCHANGING => {
            let position = unsafe { &mut *(lparam as *mut WINDOWPOS) };
            if position.flags & SWP_SHOWWINDOW != 0 {
                position.flags = (position.flags & !SWP_SHOWWINDOW) | SWP_NOACTIVATE;
            }
        }
        WM_STYLECHANGING if wparam as i32 == GWL_STYLE => {
            let style = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
            style.styleNew &= !WS_VISIBLE;
        }
        WM_NCDESTROY => {
            unsafe { RemoveWindowSubclass(window, Some(keep_hidden), subclass_id) };
        }
        _ => {}
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

pub fn startup_enabled() -> io::Result<bool> {
    enabled_in(RUN_KEY)
}

pub fn set_startup_enabled(enabled: bool) -> io::Result<()> {
    set_in(RUN_KEY, enabled, std::env::current_exe)
}

fn enabled_in(path: *const u16) -> io::Result<bool> {
    let Some(key) = Key::open(path, KEY_QUERY_VALUE)? else {
        return Ok(false);
    };
    let mut bytes = 0;
    let result = unsafe {
        RegQueryValueExW(
            key.0,
            VALUE,
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut bytes,
        )
    };
    match result {
        ERROR_FILE_NOT_FOUND => Ok(false),
        _ => status(result).map(|()| true),
    }
}

fn set_in(
    path: *const u16,
    enabled: bool,
    executable: impl FnOnce() -> io::Result<std::path::PathBuf>,
) -> io::Result<()> {
    if enabled {
        let command = startup_command(&executable()?);
        let mut key = ptr::null_mut();
        status(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                path,
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                ptr::null(),
                &mut key,
                ptr::null_mut(),
            )
        })?;
        let key = Key(key);
        status(unsafe {
            RegSetValueExW(
                key.0,
                VALUE,
                0,
                REG_SZ,
                command.as_ptr().cast(),
                size_of_val(command.as_slice()) as u32,
            )
        })
    } else if let Some(key) = Key::open(path, KEY_SET_VALUE)? {
        let result = unsafe { RegDeleteValueW(key.0, VALUE) };
        if result == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            status(result)
        }
    } else {
        Ok(())
    }
}

fn startup_command(executable: &Path) -> Vec<u16> {
    "\"".encode_utf16()
        .chain(executable.as_os_str().encode_wide())
        .chain(format!("\" {STARTUP_ARGUMENT}").encode_utf16())
        .chain([0])
        .collect()
}

struct Key(HKEY);

impl Key {
    fn open(path: *const u16, access: u32) -> io::Result<Option<Self>> {
        let mut key = ptr::null_mut();
        match unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, path, 0, access, &mut key) } {
            ERROR_FILE_NOT_FOUND => Ok(None),
            result => status(result).map(|()| Some(Self(key))),
        }
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

fn status(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::RegDeleteKeyW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindowVisible, SW_SHOWNOACTIVATE, SetWindowLongW,
        ShowWindow, WS_POPUP,
    };

    #[test]
    fn background_window_stays_hidden_until_allowed_to_show() {
        unsafe {
            let window = CreateWindowExW(
                0,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            assert!(!window.is_null(), "{}", io::Error::last_os_error());
            let visibility = StartupVisibility::keep_hidden(window).unwrap();

            ShowWindow(window, SW_SHOWNOACTIVATE);
            let hidden_after_show = IsWindowVisible(window) == 0;
            SetWindowLongW(window, GWL_STYLE, (WS_POPUP | WS_VISIBLE) as i32);
            let hidden_after_style_change = IsWindowVisible(window) == 0;

            drop(visibility);
            ShowWindow(window, SW_SHOWNOACTIVATE);
            let visible_after_activation = IsWindowVisible(window) != 0;
            DestroyWindow(window);

            assert!(hidden_after_show);
            assert!(hidden_after_style_change);
            assert!(visible_after_activation);
        }
    }

    #[test]
    fn startup_command_quotes_unicode_path() {
        let command = startup_command(Path::new(r"C:\测试 文件\aurix.exe"));
        assert_eq!(
            String::from_utf16(&command[..command.len() - 1]).unwrap(),
            r#""C:\测试 文件\aurix.exe" --startup"#,
        );
        assert_eq!(command.last(), Some(&0));
    }

    #[test]
    fn startup_value_round_trips_in_isolated_hkcu_key() {
        struct TestKey(Vec<u16>);
        impl Drop for TestKey {
            fn drop(&mut self) {
                unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, self.0.as_ptr()) };
            }
        }
        let key = TestKey(
            format!(
                "Software\\AppDataLow\\Software\\AURIX_Startup_Test_{}",
                std::process::id()
            )
            .encode_utf16()
            .chain([0])
            .collect(),
        );
        let path = key.0.as_ptr();
        let executable = || Ok(r"C:\synthetic app\aurix.exe".into());
        assert!(!enabled_in(path).unwrap());
        set_in(path, true, executable).unwrap();
        assert!(enabled_in(path).unwrap());
        set_in(path, false, executable).unwrap();
        set_in(path, false, executable).unwrap();
        assert!(!enabled_in(path).unwrap());
    }
}
