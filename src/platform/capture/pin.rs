use std::{
    cell::Cell, ffi::OsString, io, os::windows::ffi::OsStringExt, path::PathBuf, ptr, rc::Rc,
    sync::OnceLock,
};

use eframe::egui::Context;
use image::ImageFormat;
use windows_sys::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{BeginPaint, BitBlt, EndPaint, PAINTSTRUCT, SRCCOPY, UpdateWindow},
        UI::{
            Controls::Dialogs::{
                CommDlgExtendedError, GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR,
                OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            Input::KeyboardAndMouse::VK_ESCAPE,
            WindowsAndMessaging::{
                AppendMenuW, CREATESTRUCTW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                DestroyMenu, DestroyWindow, GW_HWNDNEXT, GWL_EXSTYLE, GWLP_HINSTANCE,
                GWLP_USERDATA, GetCursorPos, GetMessagePos, GetWindow, GetWindowLongPtrW,
                HTCAPTION, IDC_ARROW, IsWindowVisible, LoadCursorW, MB_ICONERROR, MB_OK, MF_STRING,
                MessageBoxW, RegisterClassW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOOWNERZORDER, SWP_NOSIZE, SetForegroundWindow, SetWindowLongPtrW,
                SetWindowPos, ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON,
                TrackPopupMenu, WM_CLOSE, WM_CONTEXTMENU, WM_ERASEBKGND, WM_KEYDOWN,
                WM_LBUTTONDOWN, WM_NCCREATE, WM_NCDESTROY, WM_NCLBUTTONDOWN, WM_PAINT,
                WM_RBUTTONUP, WM_WINDOWPOSCHANGED, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_POPUP,
            },
        },
    },
    core::w,
};

use super::{Bitmap, Selection, copy_image, crop_bitmap, wake_launcher};

pub(crate) struct PinnedCapture {
    window: HWND,
    view: Rc<PinView>,
}

impl PinnedCapture {
    pub(in crate::platform) fn open(
        launcher: HWND,
        ctx: &Context,
        selection: &Selection,
    ) -> io::Result<Self> {
        let instance = unsafe { GetWindowLongPtrW(launcher, GWLP_HINSTANCE) as HINSTANCE };
        register_window(instance)?;
        let image = &selection.image;
        let mut bitmap = Bitmap::new(image.width(), image.height())?;
        let stride = image.width() as usize * 4;
        for (src, dest) in image
            .as_raw()
            .chunks_exact(stride)
            .rev()
            .zip(bitmap.pixels_mut().chunks_exact_mut(stride))
        {
            for (rgba, bgra) in src.chunks_exact(4).zip(dest.chunks_exact_mut(4)) {
                bgra.copy_from_slice(&[rgba[2], rgba[1], rgba[0], 255]);
            }
        }
        let view = Rc::new(PinView {
            bitmap,
            width: image.width() as i32,
            height: image.height() as i32,
            closed: Cell::new(false),
            launcher_windows: Cell::new([launcher, ptr::null_mut(), ptr::null_mut()]),
            launcher,
            ctx: ctx.clone(),
        });
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("AurixPinnedCapture"),
                w!("AURIX 贴图"),
                WS_POPUP,
                selection.position.x,
                selection.position.y,
                view.width,
                view.height,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                Rc::as_ptr(&view).cast(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        unsafe {
            ShowWindow(window, SW_SHOW);
            UpdateWindow(window);
        }
        Ok(Self { window, view })
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.view.closed.get()
    }

    pub(in crate::platform) fn keep_below(&self, launcher_windows: [HWND; 3]) {
        self.view.launcher_windows.set(launcher_windows);
        keep_below_launcher(self.window, launcher_windows);
    }
}

impl Drop for PinnedCapture {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

struct PinView {
    bitmap: Bitmap,
    width: i32,
    height: i32,
    closed: Cell<bool>,
    launcher_windows: Cell<[HWND; 3]>,
    launcher: HWND,
    ctx: Context,
}

fn keep_below_launcher(window: HWND, launcher_windows: [HWND; 3]) {
    // Only move a pin when it sits above a visible launcher window in the topmost band.
    let mut insert_after = ptr::null_mut();
    let mut next = unsafe { GetWindow(window, GW_HWNDNEXT) };
    while !next.is_null() {
        if unsafe { GetWindowLongPtrW(next, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize == 0 {
            break;
        }
        if launcher_windows.contains(&next) && unsafe { IsWindowVisible(next) } != 0 {
            insert_after = next;
        }
        next = unsafe { GetWindow(next, GW_HWNDNEXT) };
    }
    if !insert_after.is_null() {
        unsafe {
            SetWindowPos(
                window,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )
        };
    }
}

impl PinView {
    fn close(&self, window: HWND) {
        if !self.closed.replace(true) {
            unsafe { ShowWindow(window, SW_HIDE) };
            wake_launcher(self.launcher, &self.ctx);
        }
    }

    fn paint(&self, window: HWND) {
        let mut paint = PAINTSTRUCT::default();
        unsafe {
            let dc = BeginPaint(window, &mut paint);
            let rect = paint.rcPaint;
            BitBlt(
                dc,
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                self.bitmap.dc(),
                rect.left,
                rect.top,
                SRCCOPY,
            );
            EndPaint(window, &paint);
        }
    }

    fn menu(&self, window: HWND) -> io::Result<()> {
        const COPY: u32 = 1;
        const SAVE: u32 = 2;
        const CLOSE: u32 = 3;

        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return Err(io::Error::last_os_error());
        }
        let action = unsafe {
            let added = [(COPY, w!("复制")), (SAVE, w!("保存")), (CLOSE, w!("关闭"))]
                .into_iter()
                .all(|(id, title)| AppendMenuW(menu, MF_STRING, id as usize, title) != 0);
            let action = if added {
                SetForegroundWindow(window);
                Ok(TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                    cursor.x,
                    cursor.y,
                    0,
                    window,
                    ptr::null(),
                ) as u32)
            } else {
                Err(io::Error::last_os_error())
            };
            DestroyMenu(menu);
            action?
        };
        if self.closed.get() {
            return Ok(());
        }
        match action {
            COPY => copy_image(&self.image())?,
            SAVE => {
                if let Some(path) = save_path(window)? {
                    self.image()
                        .save_with_format(path, ImageFormat::Png)
                        .map_err(io::Error::other)?;
                }
            }
            CLOSE => self.close(window),
            _ => {}
        }
        Ok(())
    }

    fn image(&self) -> image::RgbaImage {
        crop_bitmap(
            self.bitmap.pixels(),
            self.width as usize,
            self.height as usize,
            RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            },
        )
    }
}

pub(super) fn save_path(window: HWND) -> io::Result<Option<PathBuf>> {
    let mut path = vec![0u16; 32768];
    for (dest, value) in path.iter_mut().zip("截图.png".encode_utf16()) {
        *dest = value;
    }
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: window,
        lpstrFilter: w!("PNG 图片\0*.png\0"),
        nFilterIndex: 1,
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrTitle: w!("保存截图"),
        Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
        lpstrDefExt: w!("png"),
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut dialog) } == 0 {
        let error = unsafe { CommDlgExtendedError() };
        return if error == 0 {
            Ok(None)
        } else {
            Err(io::Error::other(format!("保存对话框错误（{error}）")))
        };
    }
    let end = path.iter().position(|&ch| ch == 0).unwrap_or(path.len());
    let path = PathBuf::from(OsString::from_wide(&path[..end]));
    if !path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        return Err(io::Error::other("请使用 .png 文件扩展名。"));
    }
    Ok(Some(path))
}

fn register_window(instance: HINSTANCE) -> io::Result<()> {
    static CLASS: OnceLock<Result<(), i32>> = OnceLock::new();
    (*CLASS.get_or_init(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            lpszClassName: w!("AurixPinnedCapture"),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            Err(io::Error::last_os_error().raw_os_error().unwrap_or(1))
        } else {
            Ok(())
        }
    }))
    .map_err(io::Error::from_raw_os_error)
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_NCCREATE {
        let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, create.lpCreateParams as isize) };
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    let state = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const PinView;
    if state.is_null() {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    // A native menu or dialog can dispatch another message before this callback returns.
    let view = unsafe {
        Rc::increment_strong_count(state);
        Rc::from_raw(state)
    };
    match message {
        WM_ERASEBKGND => return 1,
        WM_PAINT => view.paint(window),
        WM_LBUTTONDOWN => {
            // Let Windows move the borderless window as if its title bar were dragged.
            return unsafe {
                DefWindowProcW(
                    window,
                    WM_NCLBUTTONDOWN,
                    HTCAPTION as usize,
                    GetMessagePos() as LPARAM,
                )
            };
        }
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            if let Err(error) = view.menu(window) {
                let message: Vec<u16> = error.to_string().encode_utf16().chain([0]).collect();
                unsafe {
                    MessageBoxW(
                        window,
                        message.as_ptr(),
                        w!("AURIX 贴图"),
                        MB_ICONERROR | MB_OK,
                    )
                };
            }
        }
        WM_CLOSE => view.close(window),
        WM_KEYDOWN if wparam == usize::from(VK_ESCAPE) => view.close(window),
        WM_WINDOWPOSCHANGED => {
            let result = unsafe { DefWindowProcW(window, message, wparam, lparam) };
            if !view.closed.get() && unsafe { IsWindowVisible(window) } != 0 {
                keep_below_launcher(window, view.launcher_windows.get());
            }
            return result;
        }
        WM_NCDESTROY => {
            view.closed.set(true);
            unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GW_HWNDPREV, HWND_TOPMOST, SWP_SHOWWINDOW};

    struct TestWindow(HWND);

    impl TestWindow {
        fn open() -> Self {
            let window = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    w!("STATIC"),
                    ptr::null(),
                    WS_POPUP,
                    -32_000,
                    -32_000,
                    1,
                    1,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null_mut(),
                    ptr::null(),
                )
            };
            assert!(!window.is_null());
            unsafe {
                SetWindowPos(
                    window,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            Self(window)
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn an_activated_pin_is_restacked_below_all_three_launcher_windows() {
        let main = [TestWindow::open(), TestWindow::open(), TestWindow::open()];
        let pin = TestWindow::open();
        assert_eq!(unsafe { GetWindow(pin.0, GW_HWNDNEXT) }, main[2].0);
        keep_below_launcher(pin.0, [main[0].0, main[1].0, main[2].0]);
        assert_eq!(unsafe { GetWindow(pin.0, GW_HWNDPREV) }, main[0].0);
        assert_ne!(
            unsafe { GetWindowLongPtrW(pin.0, GWL_EXSTYLE) } & WS_EX_TOPMOST as isize,
            0
        );
    }
}
