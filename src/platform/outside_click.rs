use std::{
    cell::Cell,
    io, ptr,
    sync::mpsc,
    thread::{self, JoinHandle},
};

use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{GetCurrentProcessId, GetCurrentThreadId},
    },
    UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, GetWindowThreadProcessId, HC_ACTION, MSG, MSLLHOOKSTRUCT,
        PM_NOREMOVE, PeekMessageW, PostMessageW, PostThreadMessageW, SetWindowsHookExW,
        UnhookWindowsHookEx, WH_MOUSE_LL, WM_APP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT,
        WM_RBUTTONDOWN, WM_XBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_RBUTTONUP, WM_XBUTTONUP, WindowFromPoint, GetAncestor, GA_ROOT,
    },
};

pub(super) const OUTSIDE_RELEASE: u32 = WM_APP + 4;

thread_local! {
    static PRESS: Cell<Option<(u32, HWND)>> = const { Cell::new(None) };
    static WATCH: Cell<Option<(HWND, usize)>> = const { Cell::new(None) };
}

#[derive(Default)]
pub(super) struct OutsideClick {
    thread: Option<(u32, JoinHandle<()>)>,
    generation: usize,
}

impl OutsideClick {
    pub(super) fn start(&mut self, window: HWND) -> io::Result<()> {
        if self.thread.is_some() {
            return Ok(());
        }

        // The callback needs to keep receiving mouse presses while the UI thread renders.
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        let window = window as usize;
        let (ready, started) = mpsc::sync_channel(1);
        let thread = thread::Builder::new()
            .name("aurix-outside-click".into())
            .spawn(move || watch_mouse(window as HWND, generation, ready))?;
        let id = started.recv().map_err(io::Error::other)??;
        self.thread = Some((id, thread));
        Ok(())
    }

    pub(super) fn stop(&mut self) {
        if let Some((id, thread)) = self.thread.take() {
            unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
            let _ = thread.join();
        }
    }

    pub(super) fn accepts(&self, generation: usize) -> bool {
        self.thread.is_some() && generation == self.generation
    }
}

impl Drop for OutsideClick {
    fn drop(&mut self) {
        self.stop();
    }
}

fn watch_mouse(window: HWND, generation: usize, ready: mpsc::SyncSender<io::Result<u32>>) {
    let mut message = MSG::default();
    unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_NOREMOVE) };
    let module = unsafe { GetModuleHandleW(ptr::null()) };
    if module.is_null() {
        let _ = ready.send(Err(io::Error::last_os_error()));
        return;
    }
    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), module, 0) };
    if hook.is_null() {
        let _ = ready.send(Err(io::Error::last_os_error()));
        return;
    }
    WATCH.set(Some((window, generation)));
    if ready.send(Ok(unsafe { GetCurrentThreadId() })).is_ok() {
        while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {}
    }
    unsafe { UnhookWindowsHookEx(hook) };
}

unsafe extern "system" fn mouse_hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    // Windows calls low-level hooks on the installing thread. Keep the callback short
    // and pass every event to the rest of the hook chain.
    if code == HC_ACTION as i32
        && matches!(message as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
            | WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP)
        && let Some((launcher, generation)) = WATCH.get()
    {
        let point = unsafe { (*(data as *const MSLLHOOKSTRUCT)).pt };
        let hit = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
        let mut process = 0;
        if !hit.is_null() {
            unsafe { GetWindowThreadProcessId(hit, &mut process) };
        }
        // A drag into a panel (including file drops) or out of its title bar
        // should never count as a click in the destination window.
        let release = match message as u32 {
            WM_LBUTTONDOWN => Some(WM_LBUTTONUP),
            WM_RBUTTONDOWN => Some(WM_RBUTTONUP),
            WM_MBUTTONDOWN => Some(WM_MBUTTONUP),
            WM_XBUTTONDOWN => Some(WM_XBUTTONUP),
            _ => None,
        };
        if let Some(up) = release {
            PRESS.set(Some((up, hit)));
        } else if PRESS.take() == Some((message as u32, hit))
            && process != unsafe { GetCurrentProcessId() }
        {
            unsafe { PostMessageW(launcher, OUTSIDE_RELEASE, generation, hit as LPARAM) };
        }
    }
    unsafe { CallNextHookEx(ptr::null_mut(), code, message, data) }
}

static WEB_HOSTS: std::sync::Mutex<Vec<u32>> = std::sync::Mutex::new(Vec::new());

pub(crate) struct WebPanel(u32);

impl WebPanel {
    pub(crate) fn register(pid: u32) -> Self {
        WEB_HOSTS.lock().unwrap().push(pid);
        Self(pid)
    }
}

impl Drop for WebPanel {
    fn drop(&mut self) {
        WEB_HOSTS.lock().unwrap().retain(|pid| *pid != self.0);
    }
}

pub(crate) const MINIMIZE_PANEL: u32 = WM_APP + 87;

// Only address WebView hosts started by this launcher, including when several
// panels share a title. Native dialogs owned by a host stay with their panel.
pub(crate) fn minimize_web_peers(hit: isize) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, GA_ROOTOWNER, GetAncestor};
    let hosts = WEB_HOSTS.lock().unwrap().clone();
    if hosts.is_empty() {
        return;
    }
    unsafe {
        let owner = GetAncestor(hit as HWND, GA_ROOTOWNER);
        let mut window = ptr::null_mut();
        loop {
            window = FindWindowExW(ptr::null_mut(), window, windows_sys::core::w!("AurixWebPanel"), ptr::null());
            if window.is_null() {
                break;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            if hosts.contains(&pid) && window != owner && window != hit as HWND {
                PostMessageW(window, MINIMIZE_PANEL, 0, 0);
            }
        }
    }
}
