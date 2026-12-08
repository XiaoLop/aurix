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
        UnhookWindowsHookEx, WH_MOUSE_LL, WM_APP, WM_LBUTTONUP, WM_MBUTTONUP, WM_QUIT,
        WM_RBUTTONUP, WM_XBUTTONUP, WindowFromPoint,
    },
};

pub(super) const OUTSIDE_RELEASE: u32 = WM_APP + 4;

thread_local! {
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

        // The callback needs to keep receiving mouse releases while the UI thread renders.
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
        && matches!(message as u32, WM_LBUTTONUP | WM_RBUTTONUP | WM_MBUTTONUP | WM_XBUTTONUP)
        && let Some((launcher, generation)) = WATCH.get()
    {
        let point = unsafe { (*(data as *const MSLLHOOKSTRUCT)).pt };
        let hit = unsafe { WindowFromPoint(point) };
        let mut process = 0;
        if !hit.is_null() {
            unsafe { GetWindowThreadProcessId(hit, &mut process) };
        }
        if process != unsafe { GetCurrentProcessId() } {
            unsafe { PostMessageW(launcher, OUTSIDE_RELEASE, generation, 0) };
        }
    }
    unsafe { CallNextHookEx(ptr::null_mut(), code, message, data) }
}
