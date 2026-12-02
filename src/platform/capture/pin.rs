use std::{
    cell::Cell,
    ffi::OsString,
    io,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr,
    rc::Rc,
    sync::{Arc, OnceLock},
};

use eframe::egui::Context;
use image::RgbaImage;
use windows_sys::{
    Win32::{
        Foundation::{
            HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SYSTEMTIME, SetLastError, WPARAM,
        },
        Graphics::Gdi::{
            BeginPaint, EndPaint, GetMonitorInfoW, HALFTONE, InvalidateRect,
            MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, PAINTSTRUCT, SRCCOPY,
            SetBrushOrgEx, SetStretchBltMode, StretchBlt, UpdateWindow,
        },
        System::SystemInformation::GetLocalTime,
        UI::{
            Controls::Dialogs::{
                CommDlgExtendedError, GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR,
                OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            Input::KeyboardAndMouse::VK_ESCAPE,
            WindowsAndMessaging::{
                AppendMenuW, CREATESTRUCTW, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
                DestroyMenu, DestroyWindow, GW_HWNDNEXT, GWL_EXSTYLE, GWLP_HINSTANCE,
                GWLP_USERDATA, GetClientRect, GetCursorPos, GetMessagePos, GetSystemMetrics,
                GetWindow, GetWindowLongPtrW, GetWindowRect, HTCAPTION, IDC_ARROW, IsWindowVisible,
                LWA_ALPHA, LoadCursorW, MB_ICONERROR, MB_OK, MF_STRING, MessageBoxW,
                RegisterClassW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SW_HIDE, SW_SHOWNOACTIVATE,
                SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
                SetForegroundWindow, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
                ShowWindow, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_CLOSE,
                WM_CONTEXTMENU, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MOUSEWHEEL,
                WM_NCCREATE, WM_NCDESTROY, WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP,
                WM_WINDOWPOSCHANGED, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::w,
};

use crate::ui::CaptureMode;

use super::{Bitmap, copy_image, save_image, wake_launcher};

pub(crate) struct PinnedCapture {
    window: HWND,
    view: Rc<PinView>,
}

impl PinnedCapture {
    pub(in crate::platform) fn open(
        launcher: HWND,
        ctx: &Context,
        image: Arc<RgbaImage>,
        position: POINT,
    ) -> io::Result<Self> {
        let instance = unsafe { GetWindowLongPtrW(launcher, GWLP_HINSTANCE) as HINSTANCE };
        register_window(instance)?;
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
        let initial_scale = initial_pin_scale(image.width(), image.height(), position);
        let initial_w = (f64::from(image.width()) * initial_scale).round().max(1.0) as i32;
        let initial_h = (f64::from(image.height()) * initial_scale).round().max(1.0) as i32;
        let view = Rc::new(PinView {
            bitmap,
            image,
            opacity: Cell::new(1.0),
            scale: Cell::new(initial_scale),
            pass_through: Cell::new(false),
            result_request: Cell::new(None),
            closed: Cell::new(false),
            launcher_windows: Cell::new([launcher, ptr::null_mut(), ptr::null_mut()]),
            launcher,
            ctx: ctx.clone(),
        });
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                w!("AurixPinnedCapture"),
                w!("AURIX 贴图"),
                WS_POPUP,
                position.x,
                position.y,
                initial_w,
                initial_h,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                Rc::as_ptr(&view).cast(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        if let Err(error) = view.set_opacity(window, 1.0) {
            unsafe { DestroyWindow(window) };
            return Err(error);
        }
        unsafe {
            ShowWindow(window, SW_SHOWNOACTIVATE);
            UpdateWindow(window);
        }
        Ok(Self { window, view })
    }

    pub(crate) fn is_open(&self) -> bool {
        !self.view.closed.get()
    }

    pub(crate) fn restore_mouse(&self) -> io::Result<()> {
        self.view.set_pass_through(self.window, false)
    }

    pub(crate) fn take_result_request(&self) -> Option<(Arc<RgbaImage>, CaptureMode)> {
        self.view
            .result_request
            .take()
            .map(|mode| (self.view.image.clone(), mode))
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

fn initial_pin_scale(width: u32, height: u32, position: POINT) -> f64 {
    let monitor = unsafe { MonitorFromPoint(position, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return 1.0;
    }
    let max_w = f64::from((info.rcWork.right - info.rcWork.left).max(1)) * 0.85;
    let max_h = f64::from((info.rcWork.bottom - info.rcWork.top).max(1)) * 0.85;
    (max_w / f64::from(width.max(1)))
        .min(max_h / f64::from(height.max(1)))
        .clamp(0.1, 1.0)
}

struct PinView {
    bitmap: Bitmap,
    image: Arc<RgbaImage>,
    opacity: Cell<f64>,
    scale: Cell<f64>,
    pass_through: Cell<bool>,
    result_request: Cell<Option<CaptureMode>>,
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
            let mut rect = RECT::default();
            if GetClientRect(window, &mut rect) != 0 {
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, ptr::null_mut());
                StretchBlt(
                    dc,
                    0,
                    0,
                    rect.right,
                    rect.bottom,
                    self.bitmap.dc(),
                    0,
                    0,
                    self.image.width() as i32,
                    self.image.height() as i32,
                    SRCCOPY,
                );
            }
            EndPaint(window, &paint);
        }
    }

    fn wheel(
        &self,
        window: HWND,
        steps: f64,
        adjust_opacity: bool,
        cursor: POINT,
    ) -> io::Result<()> {
        if adjust_opacity {
            return self.set_opacity(window, (self.opacity.get() + 0.08 * steps).clamp(0.2, 1.0));
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(window, &mut rect) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let width = f64::from(self.image.width());
        let height = f64::from(self.image.height());
        let limit = unsafe {
            (f64::from(GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1)) * 2.0 / width)
                .min(f64::from(GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1)) * 2.0 / height)
                .clamp(1.0, 8.0)
        };
        let min = (36.0 / width.max(height)).clamp(0.1, 1.0);
        let scale = (self.scale.get() * 1.12_f64.powf(steps)).clamp(min, limit);
        let new_width = (width * scale).round().max(1.0) as i32;
        let new_height = (height * scale).round().max(1.0) as i32;
        let anchor = |cursor: i32, start: i32, previous: i32, next: i32| {
            let fraction = (f64::from(cursor - start) / f64::from(previous.max(1))).clamp(0.0, 1.0);
            cursor - (fraction * f64::from(next)).round() as i32
        };
        let x = anchor(
            cursor.x.clamp(rect.left, rect.right),
            rect.left,
            rect.right - rect.left,
            new_width,
        );
        let y = anchor(
            cursor.y.clamp(rect.top, rect.bottom),
            rect.top,
            rect.bottom - rect.top,
            new_height,
        );
        if unsafe {
            SetWindowPos(
                window,
                ptr::null_mut(),
                x,
                y,
                new_width,
                new_height,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_NOZORDER,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        self.scale.set(scale);
        unsafe { InvalidateRect(window, ptr::null(), 0) };
        Ok(())
    }

    fn set_opacity(&self, window: HWND, opacity: f64) -> io::Result<()> {
        if unsafe {
            SetLayeredWindowAttributes(window, 0, (opacity * 255.0).round() as u8, LWA_ALPHA)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        self.opacity.set(opacity);
        Ok(())
    }

    fn set_pass_through(&self, window: HWND, enabled: bool) -> io::Result<()> {
        if self.pass_through.get() == enabled {
            return Ok(());
        }
        let previous = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) };
        let mask = WS_EX_TRANSPARENT as isize;
        let updated = if enabled {
            previous | mask
        } else {
            previous & !mask
        };
        unsafe { SetLastError(0) };
        if unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, updated) } == 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(0) {
                return Err(error);
            }
        }
        self.pass_through.set(enabled);
        Ok(())
    }

    fn request_result(&self, mode: CaptureMode) {
        self.result_request.set(Some(mode));
        wake_launcher(self.launcher, &self.ctx);
    }

    fn menu(&self, window: HWND) -> io::Result<()> {
        const COPY: u32 = 1;
        const SAVE: u32 = 2;
        const CLOSE: u32 = 3;
        const OCR: u32 = 4;
        const TRANSLATE: u32 = 5;
        const PASS_THROUGH: u32 = 6;

        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let menu = unsafe { CreatePopupMenu() };
        if menu.is_null() {
            return Err(io::Error::last_os_error());
        }
        let action = unsafe {
            let added = [
                (COPY, w!("复制")),
                (SAVE, w!("保存")),
                (OCR, w!("识别文字 (OCR)")),
                (TRANSLATE, w!("翻译")),
                (PASS_THROUGH, w!("鼠标穿透（在托盘恢复）")),
                (CLOSE, w!("关闭")),
            ]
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
            COPY => copy_image(&self.image)?,
            SAVE => {
                save_image(window, &self.image)?;
            }
            OCR => self.request_result(CaptureMode::Ocr),
            TRANSLATE => self.request_result(CaptureMode::Translate),
            PASS_THROUGH => self.set_pass_through(window, true)?,
            CLOSE => self.close(window),
            _ => {}
        }
        Ok(())
    }
}

fn format_save_filename(time: &SYSTEMTIME) -> String {
    format!(
        "截图_{:04}{:02}{:02}_{:02}{:02}{:02}.png",
        time.wYear, time.wMonth, time.wDay, time.wHour, time.wMinute, time.wSecond
    )
}

fn default_save_filename() -> String {
    let mut time = SYSTEMTIME::default();
    unsafe { GetLocalTime(&mut time) };
    format_save_filename(&time)
}

pub(super) fn save_path(window: HWND) -> io::Result<Option<PathBuf>> {
    let mut path = vec![0u16; 32768];
    let default_name = default_save_filename();
    for (dest, value) in path.iter_mut().zip(default_name.encode_utf16()) {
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
        WM_MOUSEWHEEL => {
            const CONTROL: usize = 0x0008;
            let steps = f64::from((wparam >> 16) as i16) / 120.0;
            let cursor = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            if let Err(error) = view.wheel(window, steps, wparam & CONTROL != 0, cursor) {
                eprintln!("无法调整贴图：{error}");
            }
        }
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
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_HWNDPREV, GetLayeredWindowAttributes, HWND_TOPMOST, SWP_SHOWWINDOW,
    };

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

    #[test]
    fn native_pin_changes_scale_alpha_and_hit_style_and_reuses_original_pixels() {
        let launcher = TestWindow::open();
        let image = RgbaImage::from_pixel(160, 80, image::Rgba([19, 44, 99, 255]));
        let pin = PinnedCapture::open(
            launcher.0,
            &Context::default(),
            Arc::new(image),
            POINT {
                x: -32_000,
                y: -32_000,
            },
        )
        .unwrap();
        let cursor = POINT {
            x: -31_950,
            y: -31_980,
        };
        pin.view.wheel(pin.window, 2.0, false, cursor).unwrap();
        let mut window = RECT::default();
        assert_ne!(unsafe { GetWindowRect(pin.window, &mut window) }, 0);
        assert!(window.right - window.left > 160);
        assert!(window.bottom - window.top > 80);
        pin.view.wheel(pin.window, -2.0, true, cursor).unwrap();
        let mut alpha = 0;
        assert_ne!(
            unsafe {
                GetLayeredWindowAttributes(pin.window, ptr::null_mut(), &mut alpha, ptr::null_mut())
            },
            0
        );
        assert!(alpha < 255);
        pin.view.set_pass_through(pin.window, true).unwrap();
        assert_ne!(
            unsafe { GetWindowLongPtrW(pin.window, GWL_EXSTYLE) } & WS_EX_TRANSPARENT as isize,
            0
        );
        pin.restore_mouse().unwrap();
        assert_eq!(
            unsafe { GetWindowLongPtrW(pin.window, GWL_EXSTYLE) } & WS_EX_TRANSPARENT as isize,
            0
        );
        for mode in [CaptureMode::Ocr, CaptureMode::Translate] {
            pin.view.request_result(mode);
            let (image, requested) = pin.take_result_request().unwrap();
            assert!(requested == mode);
            assert_eq!(image.dimensions(), (160, 80));
            assert_eq!(image.get_pixel(0, 0).0, [19, 44, 99, 255]);
        }
    }

    #[test]
    fn save_filename_uses_local_timestamp() {
        let time = SYSTEMTIME {
            wYear: 2026,
            wMonth: 12,
            wDay: 2,
            wHour: 9,
            wMinute: 5,
            wSecond: 7,
            ..Default::default()
        };
        assert_eq!(format_save_filename(&time), "截图_20261202_090507.png");
        let current = default_save_filename();
        assert!(current.starts_with("截图_"));
        assert!(current.ends_with(".png"));
        assert_eq!(current.len(), "截图_20261202_090507.png".len());
    }
}
