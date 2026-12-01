use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::Context;

use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND, LPARAM},
    Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
    Storage::Packaging::Appx::GetApplicationUserModelId,
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            SendInput, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
        },
        WindowsAndMessaging::{
            EnumChildWindows, EnumWindows, GW_OWNER, GWL_EXSTYLE, GetForegroundWindow,
            GetShellWindow, GetWindow, GetWindowLongW, GetWindowTextW, GetWindowThreadProcessId,
            IsIconic, IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
            WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        },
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

    pub(crate) fn current_external() -> Option<Self> {
        Self::from_handle(unsafe { GetForegroundWindow() })
            .filter(|window| window.process != std::process::id())
    }

    pub(super) fn executable(self) -> Option<PathBuf> {
        self.inspect_process(process_executable).flatten()
    }

    fn inspect_process<T>(self, inspect: impl FnOnce(HANDLE) -> T) -> Option<T> {
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, self.process) };
        if process.is_null() {
            return None;
        }
        let value = inspect(process);
        unsafe { CloseHandle(process) };
        Some(value)
    }

    pub(crate) fn context(self) -> Option<WindowContext> {
        let handle = self.handle as HWND;
        if Self::from_handle(handle) != Some(self) {
            return None;
        }
        Some(self.describe(window_title(handle)))
    }

    fn describe(self, title: String) -> WindowContext {
        let (mut executable, mut aumid) = self
            .inspect_process(|process| (process_executable(process), process_aumid(process)))
            .unwrap_or_default();
        if aumid.is_none()
            && executable
                .as_deref()
                .and_then(|path| path.file_name())
                .is_some_and(|name| name.eq_ignore_ascii_case("ApplicationFrameHost.exe"))
            && let Some((child_executable, child_aumid)) = hosted_app(self)
        {
            executable = child_executable;
            aumid = Some(child_aumid);
        }
        WindowContext::new(title, executable, aumid)
    }

    pub(crate) fn activate(self) -> bool {
        let handle = self.handle as HWND;
        if Self::from_handle(handle) != Some(self) || !visible(handle) {
            return false;
        }
        unsafe {
            if IsIconic(handle) != 0 {
                ShowWindowAsync(handle, SW_RESTORE);
            }
            SetForegroundWindow(handle) != 0
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(handle: usize) -> Self {
        Self {
            handle,
            process: 123,
            thread: 456,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WindowContext {
    pub title: String,
    executable: Option<PathBuf>,
    aumid: Option<String>,
}

impl WindowContext {
    pub(crate) fn new(title: String, executable: Option<PathBuf>, aumid: Option<String>) -> Self {
        Self {
            title,
            executable,
            aumid,
        }
    }

    fn executable_name(&self) -> Option<&str> {
        self.executable.as_deref()?.file_name()?.to_str()
    }

    pub(crate) fn app_id(&self) -> Option<&str> {
        self.aumid.as_deref().or_else(|| self.executable_name())
    }

    pub(crate) fn matches_app(&self, id: &str) -> bool {
        let id = id.trim().replace('/', "\\").to_lowercase();
        [
            self.aumid.as_deref(),
            self.executable_name(),
            self.executable.as_deref().and_then(|path| path.to_str()),
        ]
        .into_iter()
        .flatten()
        .any(|candidate| candidate.to_lowercase() == id)
    }
}

pub(crate) struct RunningWindow {
    pub target: WindowTarget,
    pub context: WindowContext,
    search: String,
}

impl RunningWindow {
    pub(crate) fn new(target: WindowTarget, context: WindowContext) -> Self {
        let search = format!(
            "{} {} {}",
            context.title,
            context.executable_name().unwrap_or_default(),
            context.app_id().unwrap_or_default()
        )
        .to_lowercase();
        Self {
            target,
            context,
            search,
        }
    }

    pub(crate) fn matches(&self, query: &str) -> bool {
        query
            .split_whitespace()
            .all(|term| self.search.contains(term))
    }
}

#[derive(Default)]
pub(crate) struct WindowList {
    pending: Option<Receiver<Vec<RunningWindow>>>,
    refresh_at: Option<Instant>,
}

impl WindowList {
    pub(crate) fn update(&mut self, ctx: &Context, open: bool) -> Option<Vec<RunningWindow>> {
        let result = match self.pending.as_ref().map(Receiver::try_recv) {
            Some(Ok(windows)) => {
                self.pending = None;
                Some(windows)
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.pending = None;
                None
            }
            _ => None,
        };
        if !open {
            self.refresh_at = None;
            return result;
        }
        let now = Instant::now();
        if self.pending.is_none() && self.refresh_at.is_none_or(|due| due <= now) {
            let (send, recv) = mpsc::channel();
            let ctx = ctx.clone();
            if thread::Builder::new()
                .spawn(move || {
                    let _ = send.send(running_windows());
                    ctx.request_repaint();
                })
                .is_ok()
            {
                self.pending = Some(recv);
            }
            self.refresh_at = Some(now + Duration::from_secs(3));
        }
        if let Some(due) = self.refresh_at
            && due > now
        {
            ctx.request_repaint_after(due - now);
        }
        result
    }
}

fn running_windows() -> Vec<RunningWindow> {
    let mut windows = Vec::new();
    unsafe { EnumWindows(Some(collect_window), ptr::from_mut(&mut windows) as LPARAM) };
    windows
}

unsafe extern "system" fn collect_window(handle: HWND, param: LPARAM) -> i32 {
    if let Some(target) = WindowTarget::from_handle(handle)
        && target.process != std::process::id()
        && switchable(handle)
    {
        let title = window_title(handle);
        if !title.is_empty() {
            let windows = unsafe { &mut *(param as *mut Vec<RunningWindow>) };
            windows.push(RunningWindow::new(target, target.describe(title)));
        }
    }
    1
}

fn visible(handle: HWND) -> bool {
    let mut cloaked = 0_u32;
    unsafe {
        IsWindowVisible(handle) != 0
            && (DwmGetWindowAttribute(
                handle,
                DWMWA_CLOAKED as u32,
                ptr::from_mut(&mut cloaked).cast(),
                size_of::<u32>() as u32,
            ) < 0
                || cloaked == 0)
    }
}

fn switchable(handle: HWND) -> bool {
    unsafe {
        let style = GetWindowLongW(handle, GWL_EXSTYLE) as u32;
        handle != GetShellWindow()
            && visible(handle)
            && (style & WS_EX_APPWINDOW != 0
                || (style & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) == 0
                    && GetWindow(handle, GW_OWNER).is_null()))
    }
}

fn window_title(handle: HWND) -> String {
    let mut title = [0; 512];
    let length = unsafe { GetWindowTextW(handle, title.as_mut_ptr(), title.len() as i32) };
    String::from_utf16_lossy(&title[..length.max(0) as usize])
        .trim()
        .to_owned()
}

fn process_executable(process: HANDLE) -> Option<PathBuf> {
    let mut path = vec![0; 32_768];
    let mut len = path.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| OsString::from_wide(&path[..len as usize]).into())
}

fn process_aumid(process: HANDLE) -> Option<String> {
    let mut length = 0;
    if unsafe { GetApplicationUserModelId(process, &mut length, ptr::null_mut()) } as u32
        != ERROR_INSUFFICIENT_BUFFER
        || !(2..=1024).contains(&length)
    {
        return None;
    }
    let mut id = vec![0; length as usize];
    let result = unsafe { GetApplicationUserModelId(process, &mut length, id.as_mut_ptr()) };
    (result == 0).then(|| String::from_utf16_lossy(&id[..length as usize - 1]))
}

type HostedApp = (Option<PathBuf>, String);

fn hosted_app(host: WindowTarget) -> Option<HostedApp> {
    let mut result: Option<HostedApp> = None;
    unsafe {
        EnumChildWindows(
            host.handle as HWND,
            Some(find_hosted_app),
            ptr::from_mut(&mut result) as LPARAM,
        )
    };
    result
}

unsafe extern "system" fn find_hosted_app(handle: HWND, param: LPARAM) -> i32 {
    if let Some(target) = WindowTarget::from_handle(handle)
        && let Some(Some(app)) = target.inspect_process(|process| {
            process_aumid(process).map(|id| (process_executable(process), id))
        })
    {
        unsafe { *(param as *mut Option<HostedApp>) = Some(app) };
        return 0;
    }
    1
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
