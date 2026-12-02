use std::{
    cell::Cell,
    io,
    path::PathBuf,
    ptr,
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
};

use image::{ImageFormat, RgbaImage};
use windows_sys::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{
                BLACK_BRUSH, BeginPaint, BitBlt, CAPTUREBLT, COMPLEXREGION, CreateRectRgn,
                DeleteObject, EndPaint, FillRect, FrameRect, GdiFlush, GetDC, GetStockObject,
                GetUpdateRgn, InvalidateRect, PAINTSTRUCT, RGN_ERROR, ReleaseDC, SRCCOPY,
                SelectClipRgn, UpdateWindow, WHITE_BRUSH,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetCapture, GetKeyState, ReleaseCapture, SetCapture, VK_ESCAPE, VK_SHIFT,
            },
            WindowsAndMessaging::{
                CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_HINSTANCE,
                GWLP_USERDATA, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, IDC_CROSS,
                LoadCursorW, RegisterClassW, SM_CXDRAG, SM_CXVIRTUALSCREEN, SM_CYDRAG,
                SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOW,
                SetForegroundWindow, SetWindowLongPtrW, ShowWindow, WA_INACTIVE, WM_ACTIVATE,
                WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DISPLAYCHANGE, WM_ERASEBKGND,
                WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_PAINT,
                WM_RBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
    core::w,
};

use crate::ui::CaptureMode;

use super::{layered_window::Bitmap, wake_launcher};

mod pin;
mod scroll;
pub(crate) use pin::PinnedCapture;

pub(crate) fn copy_image(image: &RgbaImage) -> io::Result<()> {
    arboard::Clipboard::new()
        .and_then(|mut clipboard| {
            clipboard.set_image(arboard::ImageData {
                width: image.width() as usize,
                height: image.height() as usize,
                bytes: std::borrow::Cow::Borrowed(image.as_raw()),
            })
        })
        .map_err(io::Error::other)
}

struct CopyJob {
    image: Arc<RgbaImage>,
    launcher: usize,
    ctx: eframe::egui::Context,
}

fn copy_errors() -> &'static Mutex<Vec<String>> {
    static ERRORS: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    ERRORS.get_or_init(|| Mutex::new(Vec::new()))
}

pub(crate) fn take_copy_errors() -> Vec<String> {
    std::mem::take(&mut *copy_errors().lock().unwrap())
}

pub(crate) fn copy_image_async(
    image: Arc<RgbaImage>,
    launcher: HWND,
    ctx: eframe::egui::Context,
) {
    static WORKER: OnceLock<Option<mpsc::Sender<CopyJob>>> = OnceLock::new();
    let sender = WORKER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<CopyJob>();
        thread::Builder::new()
            .name("clipboard-copy".into())
            .spawn(move || {
                for job in receiver {
                    if let Err(error) = copy_image(&job.image) {
                        copy_errors()
                            .lock()
                            .unwrap()
                            .push(format!("无法复制截图：{error}"));
                        wake_launcher(job.launcher as HWND, &job.ctx);
                    }
                }
            })
            .ok()
            .map(|_| sender)
    });

    let job = CopyJob {
        image,
        launcher: launcher as usize,
        ctx,
    };
    let failed_image = if let Some(sender) = sender {
        match sender.send(job) {
            Ok(()) => return,
            Err(mpsc::SendError(job)) => job.image,
        }
    } else {
        job.image
    };

    if let Err(error) = copy_image(&failed_image) {
        copy_errors()
            .lock()
            .unwrap()
            .push(format!("无法复制截图：{error}"));
    }
}

pub(crate) fn save_image(window: HWND, image: &RgbaImage) -> io::Result<Option<PathBuf>> {
    let Some(path) = pin::save_path(window)? else {
        return Ok(None);
    };
    image
        .save_with_format(&path, ImageFormat::Png)
        .map_err(io::Error::other)?;
    Ok(Some(path))
}

pub(crate) struct Selection {
    pub image: RgbaImage,
    pub mode: CaptureMode,
    pub(crate) position: POINT,
}

pub(crate) struct Capture {
    stage: Stage,
}

enum Stage {
    Selecting(RegionCapture),
    Scrolling(scroll::ScrollCapture),
    Finished,
}

impl Capture {
    pub(super) fn start(
        launcher: HWND,
        ctx: eframe::egui::Context,
        mode: CaptureMode,
    ) -> io::Result<Self> {
        Ok(Self {
            stage: Stage::Selecting(RegionCapture::start(launcher, ctx, mode)?),
        })
    }

    pub(crate) fn result(&mut self) -> Option<io::Result<Option<Selection>>> {
        let Stage::Selecting(capture) = &self.stage else {
            return match &mut self.stage {
                Stage::Scrolling(capture) => capture.result(),
                _ => None,
            };
        };
        let Some((rect, mode)) = capture.overlay.outcome.get()? else {
            return Some(Ok(None));
        };
        let origin = capture.overlay.origin;
        let position = POINT {
            x: origin.x + rect.left,
            y: origin.y + rect.top,
        };
        if mode != CaptureMode::Scroll {
            return Some(Ok(Some(Selection {
                image: capture.overlay.crop(rect),
                mode,
                position,
            })));
        }

        let screen_rect = RECT {
            left: position.x,
            top: position.y,
            right: origin.x + rect.right,
            bottom: origin.y + rect.bottom,
        };
        let (launcher, ctx) = (capture.overlay.launcher, capture.overlay.ctx.clone());
        self.stage = Stage::Finished;
        match scroll::ScrollCapture::start(launcher, ctx, screen_rect) {
            Ok(capture) => {
                self.stage = Stage::Scrolling(capture);
                None
            }
            Err(error) => Some(Err(error)),
        }
    }
}

struct RegionCapture {
    window: HWND,
    overlay: Box<Overlay>,
}

impl RegionCapture {
    fn start(launcher: HWND, ctx: eframe::egui::Context, mode: CaptureMode) -> io::Result<Self> {
        let instance = unsafe { GetWindowLongPtrW(launcher, GWLP_HINSTANCE) as HINSTANCE };
        register_overlay(instance)?;
        let (origin, width, height) = unsafe {
            (
                POINT {
                    x: GetSystemMetrics(SM_XVIRTUALSCREEN),
                    y: GetSystemMetrics(SM_YVIRTUALSCREEN),
                },
                GetSystemMetrics(SM_CXVIRTUALSCREEN),
                GetSystemMetrics(SM_CYVIRTUALSCREEN),
            )
        };
        if width <= 0 || height <= 0 {
            return Err(io::Error::other("无法获取屏幕尺寸"));
        }
        let desktop = Bitmap::new(width as u32, height as u32)?;
        let mut dimmed = Bitmap::new(width as u32, height as u32)?;
        let frame = Bitmap::new(width as u32, height as u32)?;
        // Wait for the launcher windows to be removed from the desktop before taking the snapshot.
        unsafe { DwmFlush() };
        copy_screen(
            &desktop,
            RECT {
                left: origin.x,
                top: origin.y,
                right: origin.x + width,
                bottom: origin.y + height,
            },
        )?;
        dim_bitmap(desktop.pixels(), dimmed.pixels_mut());
        let mut cursor = POINT::default();
        let cursor = (unsafe { GetCursorPos(&mut cursor) } != 0).then(|| POINT {
            x: cursor.x - origin.x,
            y: cursor.y - origin.y,
        });
        let overlay = Box::new(Overlay {
            desktop,
            dimmed,
            frame,
            origin,
            width,
            height,
            launcher,
            ctx,
            mode,
            cursor: Cell::new(cursor),
            drag: Cell::new(None),
            drag_threshold: unsafe {
                POINT {
                    x: GetSystemMetrics(SM_CXDRAG).max(1),
                    y: GetSystemMetrics(SM_CYDRAG).max(1),
                }
            },
            rect: Cell::new(None),
            outcome: Cell::new(None),
        });
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("AurixCaptureOverlay"),
                w!("AURIX 截图"),
                WS_POPUP,
                origin.x,
                origin.y,
                width,
                height,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::from_ref(overlay.as_ref()).cast(),
            )
        };
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        unsafe {
            ShowWindow(window, SW_SHOW);
            SetForegroundWindow(window);
            UpdateWindow(window);
        }
        Ok(Self { window, overlay })
    }
}

impl Drop for RegionCapture {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

fn copy_screen(target: &Bitmap, area: RECT) -> io::Result<()> {
    unsafe {
        let screen = GetDC(ptr::null_mut());
        if screen.is_null() {
            return Err(io::Error::last_os_error());
        }
        let copied = BitBlt(
            target.dc(),
            0,
            0,
            area.right - area.left,
            area.bottom - area.top,
            screen,
            area.left,
            area.top,
            SRCCOPY | CAPTUREBLT,
        );
        let error = io::Error::last_os_error();
        ReleaseDC(ptr::null_mut(), screen);
        if copied == 0 {
            return Err(error);
        }
        // Complete the blit before reading the snapshot's pixels.
        GdiFlush();
    }
    Ok(())
}

struct Overlay {
    desktop: Bitmap,
    dimmed: Bitmap,
    frame: Bitmap,
    origin: POINT,
    width: i32,
    height: i32,
    launcher: HWND,
    ctx: eframe::egui::Context,
    mode: CaptureMode,
    cursor: Cell<Option<POINT>>,
    drag: Cell<Option<SelectionDrag>>,
    drag_threshold: POINT,
    rect: Cell<Option<RECT>>,
    // Outer None means running. Inner None means the user cancelled.
    outcome: Cell<Option<Option<(RECT, CaptureMode)>>>,
}

impl Overlay {
    fn client_point(&self, lparam: LPARAM) -> POINT {
        let mut point = POINT {
            x: i32::from(lparam as i16),
            y: i32::from((lparam >> 16) as i16),
        };
        // Mouse messages encode client coordinates in two signed 16-bit values.
        if (self.width > i16::MAX.into() || self.height > i16::MAX.into())
            && unsafe { GetCursorPos(&mut point) } != 0
        {
            point.x -= self.origin.x;
            point.y -= self.origin.y;
        }
        POINT {
            x: point.x.clamp(0, self.width),
            y: point.y.clamp(0, self.height),
        }
    }

    fn selection_at(&self, cursor: POINT) -> Option<RECT> {
        let mut drag = self.drag.get()?;
        let rect = drag.selection_at(cursor, self.drag_threshold);
        self.drag.set(Some(drag));
        rect
    }

    fn move_cursor(&self, window: HWND, cursor: POINT) {
        let previous_cursor = self.cursor.replace(Some(cursor));
        for point in previous_cursor.into_iter().chain([cursor]) {
            for band in crosshair_bands(point, self.width, self.height, 1) {
                unsafe { InvalidateRect(window, &band, 0) };
            }
        }
        let rect = self.selection_at(cursor);
        let previous_rect = self.rect.replace(rect);
        for rect in previous_rect.iter().chain(rect.iter()) {
            unsafe { InvalidateRect(window, rect, 0) };
        }
    }

    fn finish(&self, window: HWND, result: Option<(RECT, CaptureMode)>) {
        if self.outcome.get().is_some() {
            return;
        }
        self.outcome.set(Some(result));
        self.drag.set(None);
        unsafe {
            if GetCapture() == window {
                ReleaseCapture();
            }
            ShowWindow(window, SW_HIDE);
        }
        wake_launcher(self.launcher, &self.ctx);
    }

    fn paint(&self, window: HWND) {
        let mut paint = PAINTSTRUCT::default();
        let frame = self.frame.dc();
        unsafe {
            // The crosshair spans the screen. Preserve the actual dirty region before
            // BeginPaint consumes it so the back buffer can skip untouched pixels.
            let update = CreateRectRgn(0, 0, 0, 0);
            let mut clipped = false;
            if !update.is_null() {
                clipped = GetUpdateRgn(window, update, 0) == COMPLEXREGION
                    && SelectClipRgn(frame, update) != RGN_ERROR;
                DeleteObject(update);
            }
            let dc = BeginPaint(window, &mut paint);
            let dirty = paint.rcPaint;
            let width = dirty.right - dirty.left;
            let height = dirty.bottom - dirty.top;
            if width > 0 && height > 0 {
                BitBlt(
                    frame,
                    dirty.left,
                    dirty.top,
                    width,
                    height,
                    self.dimmed.dc(),
                    dirty.left,
                    dirty.top,
                    SRCCOPY,
                );
                if let Some(rect) = self.rect.get() {
                    BitBlt(
                        frame,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        self.desktop.dc(),
                        rect.left,
                        rect.top,
                        SRCCOPY,
                    );
                    FrameRect(frame, &rect, GetStockObject(WHITE_BRUSH));
                }
                if let Some(cursor) = self.cursor.get() {
                    for (radius, stock) in [(1, BLACK_BRUSH), (0, WHITE_BRUSH)] {
                        let brush = GetStockObject(stock);
                        for band in crosshair_bands(cursor, self.width, self.height, radius) {
                            FillRect(frame, &band, brush);
                        }
                    }
                }
                // Present only the finished frame to keep intermediate layers off screen.
                BitBlt(
                    dc, dirty.left, dirty.top, width, height, frame, dirty.left, dirty.top, SRCCOPY,
                );
            }
            if clipped {
                SelectClipRgn(frame, ptr::null_mut());
            }
            EndPaint(window, &paint);
        }
    }

    fn crop(&self, rect: RECT) -> RgbaImage {
        // Synchronize queued GDI operations before reading the DIB directly.
        unsafe { GdiFlush() };
        crop_bitmap(
            self.desktop.pixels(),
            self.width as usize,
            self.height as usize,
            rect,
        )
    }
}

#[derive(Clone, Copy)]
struct SelectionDrag {
    start: POINT,
    dragged: bool,
}

impl SelectionDrag {
    fn selection_at(&mut self, cursor: POINT, threshold: POINT) -> Option<RECT> {
        self.dragged |= (cursor.x - self.start.x).abs() >= threshold.x
            || (cursor.y - self.start.y).abs() >= threshold.y;
        (self.dragged && cursor.x != self.start.x && cursor.y != self.start.y).then_some(RECT {
            left: self.start.x.min(cursor.x),
            top: self.start.y.min(cursor.y),
            right: self.start.x.max(cursor.x),
            bottom: self.start.y.max(cursor.y),
        })
    }
}

fn crosshair_bands(cursor: POINT, width: i32, height: i32, radius: i32) -> [RECT; 2] {
    let x = cursor.x.clamp(0, width - 1);
    let y = cursor.y.clamp(0, height - 1);
    [
        RECT {
            left: 0,
            top: (y - radius).max(0),
            right: width,
            bottom: (y + radius + 1).min(height),
        },
        RECT {
            left: (x - radius).max(0),
            top: 0,
            right: (x + radius + 1).min(width),
            bottom: height,
        },
    ]
}

fn dim_bitmap(original: &[u8], dimmed: &mut [u8]) {
    for (src, dest) in original.chunks_exact(4).zip(dimmed.chunks_exact_mut(4)) {
        dest.copy_from_slice(&[src[0] / 2, src[1] / 2, src[2] / 2, 255]);
    }
}

fn crop_bitmap(pixels: &[u8], width: usize, height: usize, rect: RECT) -> RgbaImage {
    RgbaImage::from_fn(
        (rect.right - rect.left) as u32,
        (rect.bottom - rect.top) as u32,
        |x, y| {
            // The shared DIB stores BGRA pixels in bottom-up row order.
            let row = height - 1 - (rect.top as usize + y as usize);
            let offset = (row * width + rect.left as usize + x as usize) * 4;
            image::Rgba([pixels[offset + 2], pixels[offset + 1], pixels[offset], 255])
        },
    )
}

fn register_overlay(instance: HINSTANCE) -> io::Result<()> {
    static CLASS: OnceLock<Result<(), i32>> = OnceLock::new();
    (*CLASS.get_or_init(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(overlay_proc),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_CROSS) },
            lpszClassName: w!("AurixCaptureOverlay"),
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

unsafe extern "system" fn overlay_proc(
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
    let state = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *const Overlay;
    let Some(overlay) = (unsafe { state.as_ref() }) else {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        WM_ERASEBKGND => return 1,
        WM_PAINT => overlay.paint(window),
        WM_LBUTTONDOWN if overlay.outcome.get().is_none() => {
            let cursor = overlay.client_point(lparam);
            overlay.drag.set(Some(SelectionDrag {
                start: cursor,
                dragged: false,
            }));
            overlay.move_cursor(window, cursor);
            unsafe { SetCapture(window) };
        }
        WM_MOUSEMOVE if overlay.outcome.get().is_none() => {
            overlay.move_cursor(window, overlay.client_point(lparam));
        }
        WM_LBUTTONUP if overlay.drag.get().is_some() => {
            let selection = overlay
                .selection_at(overlay.client_point(lparam))
                .map(|rect| {
                    let mode = if overlay.mode == CaptureMode::Copy
                        && unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0
                    {
                        CaptureMode::Pin
                    } else {
                        overlay.mode
                    };
                    (rect, mode)
                });
            overlay.finish(window, selection);
        }
        WM_KEYDOWN if wparam == usize::from(VK_ESCAPE) => overlay.finish(window, None),
        WM_ACTIVATE if (wparam & 0xffff) as u32 == WA_INACTIVE => overlay.finish(window, None),
        WM_CAPTURECHANGED if overlay.drag.get().is_some() => overlay.finish(window, None),
        WM_CLOSE | WM_RBUTTONDOWN | WM_CANCELMODE | WM_DISPLAYCHANGE => {
            overlay.finish(window, None)
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::{Graphics::Gdi::GetPixel, UI::WindowsAndMessaging::SW_SHOWNOACTIVATE};

    #[test]
    fn overlay_repaints_the_selection_and_clears_the_old_crosshair() {
        let (width, height) = (40, 30);
        let mut desktop = Bitmap::new(width, height).unwrap();
        desktop.pixels_mut().fill(200);
        let mut dimmed = Bitmap::new(width, height).unwrap();
        dim_bitmap(desktop.pixels(), dimmed.pixels_mut());
        let overlay = Box::new(Overlay {
            desktop,
            dimmed,
            frame: Bitmap::new(width, height).unwrap(),
            origin: POINT::default(),
            width: width as i32,
            height: height as i32,
            launcher: ptr::null_mut(),
            ctx: eframe::egui::Context::default(),
            mode: CaptureMode::Copy,
            cursor: Cell::new(None),
            drag: Cell::new(Some(SelectionDrag {
                start: POINT { x: 4, y: 5 },
                dragged: false,
            })),
            drag_threshold: POINT { x: 1, y: 1 },
            rect: Cell::new(None),
            outcome: Cell::new(None),
        });
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                width as i32,
                height as i32,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!window.is_null(), "{}", io::Error::last_os_error());
        let capture = RegionCapture { window, overlay };
        let overlay = &capture.overlay;
        unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
        overlay.paint(window);

        let pixel = |x, y| unsafe { GetPixel(overlay.frame.dc(), x, y) };
        overlay.move_cursor(window, POINT { x: 32, y: 24 });
        overlay.paint(window);
        assert_eq!(pixel(26, 21), 0xc8c8c8);
        assert_eq!(pixel(4, 9), 0xffffff);
        assert_eq!(pixel(32, 1), 0xffffff);

        overlay.move_cursor(window, POINT { x: 20, y: 16 });
        overlay.paint(window);
        assert_eq!(pixel(12, 10), 0xc8c8c8);
        assert_eq!(pixel(26, 21), 0x646464);
        assert_eq!(pixel(32, 1), 0x646464);
        assert_eq!(pixel(20, 1), 0xffffff);
    }

    #[test]
    fn a_click_or_pointer_jitter_creates_no_selection() {
        let start = POINT { x: 40, y: 30 };
        let threshold = POINT { x: 4, y: 4 };
        let mut drag = SelectionDrag {
            start,
            dragged: false,
        };
        assert!(drag.selection_at(start, threshold).is_none());
        assert!(
            drag.selection_at(POINT { x: 41, y: 29 }, threshold)
                .is_none()
        );
        let rect = drag
            .selection_at(POINT { x: 10, y: 75 }, threshold)
            .unwrap();
        assert_eq!(
            (rect.left, rect.top, rect.right, rect.bottom),
            (10, 30, 40, 75)
        );
        assert!(drag.selection_at(start, threshold).is_none());
    }

    #[test]
    fn crosshair_reaches_the_final_screen_pixel() {
        let [horizontal, vertical] = crosshair_bands(POINT { x: 100, y: 80 }, 100, 80, 0);
        assert_eq!(
            (
                horizontal.left,
                horizontal.right,
                horizontal.top,
                horizontal.bottom
            ),
            (0, 100, 79, 80)
        );
        assert_eq!(
            (vertical.left, vertical.right, vertical.top, vertical.bottom),
            (99, 100, 0, 80)
        );
    }

    #[test]
    fn dimmed_bitmap_preserves_the_original_pixels_for_capture() {
        let original = [120, 200, 254, 0, 0, 1, 9, 0];
        let mut dimmed = [0; 8];
        dim_bitmap(&original, &mut dimmed);
        assert_eq!(dimmed, [60, 100, 127, 255, 0, 0, 4, 255]);
        assert_eq!(original, [120, 200, 254, 0, 0, 1, 9, 0]);
    }

    #[test]
    fn selection_crops_bottom_up_bgra_to_opaque_rgba() {
        let pixels = [
            11, 12, 13, 0, 21, 22, 23, 0, 31, 32, 33, 0, 41, 42, 43, 0, 51, 52, 53, 0, 61, 62, 63,
            0,
        ];
        let output = crop_bitmap(
            &pixels,
            3,
            2,
            RECT {
                left: 1,
                top: 0,
                right: 3,
                bottom: 2,
            },
        );
        assert_eq!(output.dimensions(), (2, 2));
        assert_eq!(
            output.as_raw(),
            &[
                53, 52, 51, 255, 63, 62, 61, 255, 23, 22, 21, 255, 33, 32, 31, 255
            ]
        );
    }
}
