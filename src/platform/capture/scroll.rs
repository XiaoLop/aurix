use std::{
    cell::{Cell, RefCell},
    io, ptr,
    sync::OnceLock,
};

use eframe::egui::Context;
use windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{
                COLOR_BTNFACE, CreateFontW, DeleteObject, GetMonitorInfoW, GetSysColorBrush, HFONT,
                MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect, UpdateWindow,
            },
        },
        System::SystemInformation::OSVERSIONINFOW,
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            WindowsAndMessaging::{
                BN_CLICKED, CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow,
                GWLP_HINSTANCE, GWLP_USERDATA, GetWindowLongPtrW, IDC_ARROW, KillTimer,
                LoadCursorW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SendMessageW, SetTimer,
                SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowTextW, ShowWindow,
                WDA_EXCLUDEFROMCAPTURE, WM_CLOSE, WM_COMMAND, WM_DISPLAYCHANGE, WM_NCCREATE,
                WM_SETFONT, WM_TIMER, WNDCLASSW, WS_BORDER, WS_CHILD, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
            },
        },
    },
    core::{PCWSTR, w},
};

use super::{Bitmap, CaptureMode, Selection, copy_screen, wake_launcher};

mod stitch;
use stitch::{Progress, Stitcher};

const TIMER: usize = 1;
const SAMPLE_INTERVAL_MS: u32 = 120;
const FINISH: usize = 1;
const CANCEL: usize = 2;
const STATUS: usize = 3;

pub(super) struct ScrollCapture {
    window: HWND,
    state: Box<Session>,
    font: HFONT,
}

impl ScrollCapture {
    pub(super) fn start(launcher: HWND, ctx: Context, area: RECT) -> io::Result<Self> {
        let (width, height) = (
            (area.right - area.left) as u32,
            (area.bottom - area.top) as u32,
        );
        if width < 24 || height < 48 {
            return Err(io::Error::other("请框选更大的滚动区域"));
        }
        let instance = unsafe { GetWindowLongPtrW(launcher, GWLP_HINSTANCE) as HINSTANCE };
        register_window(instance)?;
        let toolbar = Toolbar::place(area)?;
        let bitmap = Bitmap::new(width, height)?;
        // The selection window has just closed. Capture the live content below it.
        unsafe { DwmFlush() };
        copy_screen(&bitmap, area)?;
        let stitcher = Stitcher::new(width as usize, height as usize, bitmap.pixels());
        let state = Box::new(Session {
            area,
            launcher,
            ctx,
            bitmap,
            stitcher: RefCell::new(Some(stitcher)),
            progress: Cell::new(Progress::Ready(height as usize)),
            label: Cell::new(ptr::null_mut()),
            outcome: RefCell::new(None),
            hide_while_sampling: Cell::new(false),
        });
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("AurixScrollCapture"),
                w!("AURIX 长截图"),
                WS_POPUP | WS_BORDER,
                toolbar.x,
                toolbar.y,
                toolbar.scale(350),
                toolbar.scale(70),
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::from_ref(state.as_ref()).cast(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        let font = unsafe {
            CreateFontW(
                -toolbar.scale(14),
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                1,
                0,
                0,
                0,
                0,
                w!("Segoe UI"),
            )
        };
        let capture = Self {
            window,
            state,
            font,
        };
        if toolbar.overlaps && !exclude_toolbar(window) {
            capture.state.hide_while_sampling.set(true);
        }
        for (class, title, id, bounds) in [
            (
                w!("STATIC"),
                w!("在选区内缓慢向下滚动"),
                0,
                [10, 10, 328, 20],
            ),
            (w!("STATIC"), w!("等待滚动"), STATUS, [10, 43, 192, 20]),
            (w!("BUTTON"), w!("完成"), FINISH, [206, 36, 62, 26]),
            (w!("BUTTON"), w!("取消"), CANCEL, [276, 36, 62, 26]),
        ] {
            let control = capture.control(instance, &toolbar, class, title, id, bounds)?;
            if id == STATUS {
                capture.state.label.set(control);
            }
        }
        if unsafe { SetTimer(window, TIMER, SAMPLE_INTERVAL_MS, None) } == 0 {
            return Err(io::Error::last_os_error());
        }
        unsafe {
            ShowWindow(window, SW_SHOWNOACTIVATE);
            UpdateWindow(window);
        }
        Ok(capture)
    }

    fn control(
        &self,
        instance: HINSTANCE,
        toolbar: &Toolbar,
        class: PCWSTR,
        title: PCWSTR,
        id: usize,
        [x, y, width, height]: [i32; 4],
    ) -> io::Result<HWND> {
        let control = unsafe {
            CreateWindowExW(
                0,
                class,
                title,
                WS_CHILD | WS_VISIBLE,
                toolbar.scale(x),
                toolbar.scale(y),
                toolbar.scale(width),
                toolbar.scale(height),
                self.window,
                id as _,
                instance,
                ptr::null(),
            )
        };
        if control.is_null() {
            return Err(io::Error::last_os_error());
        }
        if !self.font.is_null() {
            unsafe { SendMessageW(control, WM_SETFONT, self.font as usize, 0) };
        }
        Ok(control)
    }

    pub(super) fn result(&mut self) -> Option<io::Result<Option<Selection>>> {
        let finished = self.state.outcome.get_mut().take()?;
        let stitcher = self.state.stitcher.get_mut().take().unwrap();
        Some(finished.map(|complete| {
            complete.then(|| Selection {
                image: stitcher.finish(),
                mode: CaptureMode::Scroll,
                position: POINT {
                    x: self.state.area.left,
                    y: self.state.area.top,
                },
            })
        }))
    }
}

impl Drop for ScrollCapture {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.window);
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
    }
}

struct Session {
    area: RECT,
    launcher: HWND,
    ctx: Context,
    bitmap: Bitmap,
    stitcher: RefCell<Option<Stitcher>>,
    progress: Cell<Progress>,
    label: Cell<HWND>,
    outcome: RefCell<Option<io::Result<bool>>>,
    hide_while_sampling: Cell<bool>,
}

impl Session {
    fn sample(&self, window: HWND) -> io::Result<()> {
        if self.progress.get() == Progress::Limit {
            return Ok(());
        }
        let hide = self.hide_while_sampling.get();
        if hide {
            unsafe {
                ShowWindow(window, SW_HIDE);
                DwmFlush();
            }
        }
        let copied = copy_screen(&self.bitmap, self.area);
        if hide {
            unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
        }
        copied?;
        let progress = self
            .stitcher
            .borrow_mut()
            .as_mut()
            .unwrap()
            .update(self.bitmap.pixels());
        if self.progress.replace(progress) != progress {
            let text = match progress {
                Progress::Ready(height)
                    if height == (self.area.bottom - self.area.top) as usize =>
                {
                    "等待滚动".to_owned()
                }
                Progress::Ready(height) => format!("已拼接 {height} 像素高"),
                Progress::NoOverlap => "请滚回已拼接处再继续".to_owned(),
                Progress::Limit => "已达长度上限，可以完成".to_owned(),
            };
            let text: Vec<_> = text.encode_utf16().chain([0]).collect();
            unsafe { SetWindowTextW(self.label.get(), text.as_ptr()) };
        }
        Ok(())
    }

    fn finish(&self, window: HWND, result: io::Result<bool>) {
        self.outcome.replace(Some(result));
        unsafe {
            KillTimer(window, TIMER);
            ShowWindow(window, SW_HIDE);
        }
        wake_launcher(self.launcher, &self.ctx);
    }
}

fn exclude_toolbar(window: HWND) -> bool {
    // Earlier Windows builds replace the toolbar with a black rectangle.
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    (unsafe { RtlGetVersion(&mut version) }) == 0
        && (version.dwMajorVersion, version.dwBuildNumber) >= (10, 19041)
        && unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) } != 0
}

struct Toolbar {
    x: i32,
    y: i32,
    dpi: i32,
    overlaps: bool,
}

impl Toolbar {
    fn place(area: RECT) -> io::Result<Self> {
        let monitor = unsafe { MonitorFromRect(&area, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let (mut dpi, mut dpi_y) = (96, 96);
        if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y) } < 0 {
            dpi = 96;
        }
        let mut toolbar = Self {
            x: 0,
            y: 0,
            dpi: dpi as i32,
            overlaps: false,
        };
        let work = info.rcWork;
        let (width, height, gap) = (toolbar.scale(350), toolbar.scale(70), toolbar.scale(6));
        let max_x = (work.right - width).max(work.left);
        let max_y = (work.bottom - height).max(work.top);
        let aligned_x = (area.right - width).clamp(work.left, max_x);
        let aligned_y = (area.bottom - height).clamp(work.top, max_y);
        let positions = [
            (aligned_x, area.bottom + gap),
            (aligned_x, area.top - height - gap),
            (area.right + gap, aligned_y),
            (area.left - width - gap, aligned_y),
        ];
        if let Some((x, y)) = positions
            .into_iter()
            .find(|&(x, y)| (work.left..=max_x).contains(&x) && (work.top..=max_y).contains(&y))
        {
            (toolbar.x, toolbar.y) = (x, y);
        } else {
            (toolbar.x, toolbar.y) = (max_x, max_y);
            toolbar.overlaps = true;
        }
        Ok(toolbar)
    }

    fn scale(&self, value: i32) -> i32 {
        (value * self.dpi + 48) / 96
    }
}

fn register_window(instance: HINSTANCE) -> io::Result<()> {
    static CLASS: OnceLock<Result<(), i32>> = OnceLock::new();
    (*CLASS.get_or_init(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            hbrBackground: unsafe { GetSysColorBrush(COLOR_BTNFACE) },
            lpszClassName: w!("AurixScrollCapture"),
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
    }
    let state = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const Session;
    if let Some(state) = unsafe { state.as_ref() } {
        let running = state.outcome.borrow().is_none();
        match message {
            WM_TIMER if running && wparam == TIMER => {
                if let Err(error) = state.sample(window) {
                    state.finish(window, Err(error));
                }
                return 0;
            }
            WM_COMMAND if running && wparam == (FINISH | ((BN_CLICKED as usize) << 16)) => {
                state.finish(window, state.sample(window).map(|()| true));
                return 0;
            }
            WM_CLOSE | WM_DISPLAYCHANGE => {
                if running {
                    state.finish(window, Ok(false));
                }
                return 0;
            }
            WM_COMMAND if running && wparam == (CANCEL | ((BN_CLICKED as usize) << 16)) => {
                state.finish(window, Ok(false));
                return 0;
            }
            _ => {}
        }
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{
        Graphics::Gdi::{BitBlt, GdiFlush, GetDC, ReleaseDC, SRCCOPY},
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::{BM_CLICK, GetDlgItem, WDA_NONE},
        },
    };

    struct Fixture(HWND);

    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    #[ignore = "shows a synthetic viewport on the Windows desktop to test live capture"]
    fn captures_scrolling_content_when_toolbar_overlaps_the_selection() {
        let previous_dpi =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        assert!(!previous_dpi.is_null());
        let monitor = unsafe { MonitorFromRect(&RECT::default(), MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(unsafe { GetMonitorInfoW(monitor, &mut info) }, 0);
        let area = info.rcWork;
        let (width, height) = (area.right - area.left, area.bottom - area.top);
        let fixture = Fixture(unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                area.left,
                area.top,
                width,
                height,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        });
        assert!(!fixture.0.is_null());
        unsafe {
            ShowWindow(fixture.0, SW_SHOWNOACTIVATE);
            UpdateWindow(fixture.0);
        }
        let mut frame = Bitmap::new(width as u32, height as u32).unwrap();
        let mut draw = |offset: usize| {
            for (row_index, row) in frame
                .pixels_mut()
                .chunks_exact_mut(width as usize * 4)
                .rev()
                .enumerate()
            {
                let [red, green, ..] = (row_index + offset).to_le_bytes();
                for pixel in row.chunks_exact_mut(4) {
                    pixel.copy_from_slice(&[31, green, red, 255]);
                }
            }
            unsafe {
                let dc = GetDC(fixture.0);
                assert!(!dc.is_null());
                let painted = BitBlt(dc, 0, 0, width, height, frame.dc(), 0, 0, SRCCOPY);
                GdiFlush();
                ReleaseDC(fixture.0, dc);
                assert_ne!(painted, 0);
                DwmFlush();
            }
        };
        draw(0);
        let mut capture = ScrollCapture::start(fixture.0, Context::default(), area).unwrap();
        assert!(Toolbar::place(area).unwrap().overlaps);
        draw(120);
        unsafe { SendMessageW(capture.window, WM_TIMER, TIMER, 0) };
        assert_eq!(
            capture.state.progress.get(),
            Progress::Ready(height as usize + 120)
        );

        // Exercise the fallback for Windows builds without toolbar exclusion.
        if !capture.state.hide_while_sampling.replace(true) {
            assert_ne!(
                unsafe { SetWindowDisplayAffinity(capture.window, WDA_NONE) },
                0
            );
        }
        draw(240);
        let button = unsafe { GetDlgItem(capture.window, FINISH as i32) };
        assert!(!button.is_null());
        unsafe { SendMessageW(button, BM_CLICK, 0, 0) };
        let selection = capture.result().unwrap().unwrap().unwrap();
        assert_eq!(
            selection.image.dimensions(),
            (width as u32, height as u32 + 240)
        );
        for (y, row) in selection.image.rows().enumerate() {
            let [red, green, ..] = y.to_le_bytes();
            assert!(
                row.into_iter()
                    .all(|pixel| pixel.0 == [red, green, 31, 255]),
                "row {y}"
            );
        }
        drop(capture);
        drop(fixture);
        unsafe { SetThreadDpiAwarenessContext(previous_dpi) };
    }
}
