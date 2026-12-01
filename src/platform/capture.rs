use std::{
    cell::{Cell, RefCell},
    io, ptr,
    sync::OnceLock,
};

use image::{ImageFormat, RgbaImage};
use windows_sys::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{
                BLACK_BRUSH, BeginPaint, BitBlt, CAPTUREBLT, EndPaint, FillRect, FrameRect,
                GdiFlush, GetDC, GetStockObject, InvalidateRect, PAINTSTRUCT, ReleaseDC, SRCCOPY,
                SetViewportOrgEx, UpdateWindow, WHITE_BRUSH,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetCapture, GetKeyState, ReleaseCapture, SetCapture, SetFocus, VK_C, VK_CONTROL,
                VK_ESCAPE, VK_RETURN, VK_SHIFT, VK_Z,
            },
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::{
                CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, ES_AUTOHSCROLL,
                GWLP_HINSTANCE, GWLP_USERDATA, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW,
                GetWindowTextLengthW, GetWindowTextW, IDC_CROSS, LoadCursorW, RegisterClassW,
                SM_CXDRAG, SM_CXVIRTUALSCREEN, SM_CYDRAG, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
                SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOW, SendMessageW, SetForegroundWindow,
                SetWindowLongPtrW, ShowWindow, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CANCELMODE,
                WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_KEYDOWN,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE, WM_PAINT, WM_RBUTTONDOWN,
                WNDCLASSW, WS_BORDER, WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_POPUP, WS_VISIBLE,
            },
        },
    },
    core::w,
};

use crate::ui::CaptureMode;

use super::{layered_window::Bitmap, wake_launcher};

mod pin;
mod tools;
pub(crate) use pin::PinnedCapture;
use tools::{Button, Edges, Mark, Tool, Toolbar, contains, monitor_rect, place};

const TEXT_FINISHED: u32 = WM_APP + 1;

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

pub(crate) struct Selection {
    pub image: RgbaImage,
    pub action: SelectionAction,
    position: POINT,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectionAction {
    Mode(CaptureMode),
    Save,
}

pub(crate) fn save_image(window: HWND, image: &RgbaImage) -> io::Result<()> {
    if let Some(path) = pin::save_path(window)? {
        image
            .save_with_format(path, ImageFormat::Png)
            .map_err(io::Error::other)?;
    }
    Ok(())
}

pub(crate) struct Capture {
    window: HWND,
    overlay: Box<Overlay>,
}

impl Capture {
    pub(super) fn start(
        launcher: HWND,
        ctx: eframe::egui::Context,
        mode: CaptureMode,
    ) -> io::Result<Self> {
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
        // Wait for the launcher windows to be removed from the desktop before taking the snapshot.
        unsafe { DwmFlush() };
        unsafe {
            let screen = GetDC(ptr::null_mut());
            if screen.is_null() {
                return Err(io::Error::last_os_error());
            }
            let copied = BitBlt(
                desktop.dc(),
                0,
                0,
                width,
                height,
                screen,
                origin.x,
                origin.y,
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
        dim_bitmap(desktop.pixels(), dimmed.pixels_mut());
        let mut cursor = POINT::default();
        let cursor = (unsafe { GetCursorPos(&mut cursor) } != 0).then(|| POINT {
            x: cursor.x - origin.x,
            y: cursor.y - origin.y,
        });
        let overlay = Box::new(Overlay {
            desktop,
            dimmed,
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
            selected: Cell::new(false),
            tool: Cell::new(Tool::Edges),
            marks: RefCell::new(Vec::new()),
            draft: RefCell::new(None),
            resizing: Cell::new(None),
            text: Cell::new(None),
            outcome: Cell::new(None),
        });
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("AurixCaptureOverlay"),
                w!("AURIX 截图"),
                WS_POPUP | WS_CLIPCHILDREN,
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

    pub(crate) fn result(&self) -> Option<io::Result<Option<Selection>>> {
        self.overlay.outcome.get().map(|completion| {
            completion
                .map(|(rect, action)| {
                    Ok(Selection {
                        image: self.overlay.crop(rect)?,
                        action,
                        position: POINT {
                            x: self.overlay.origin.x + rect.left,
                            y: self.overlay.origin.y + rect.top,
                        },
                    })
                })
                .transpose()
        })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.window) };
    }
}

struct Overlay {
    desktop: Bitmap,
    dimmed: Bitmap,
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
    selected: Cell<bool>,
    tool: Cell<Tool>,
    marks: RefCell<Vec<Mark>>,
    draft: RefCell<Option<Mark>>,
    resizing: Cell<Option<(Edges, RECT, POINT)>>,
    text: Cell<Option<(HWND, POINT)>>,
    // Outer None means running. Inner None means the user cancelled.
    outcome: Cell<Option<Option<(RECT, SelectionAction)>>>,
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
        let previous_rect = self.rect.get();
        let editing = self.selected.get();
        let [old_dimensions, old_magnifier] = self.indicators(previous_rect, previous_cursor);
        let old_toolbar = if self.resizing.get().is_some() {
            previous_rect
                .and_then(|rect| self.toolbar(rect))
                .map(|toolbar| toolbar.bounds)
        } else {
            None
        };
        if let Some((edges, original, start)) = self.resizing.get() {
            self.rect.set(Some(edges.adjust(
                original,
                start,
                cursor,
                self.width,
                self.height,
            )));
        } else if let Some(draft) = self.draft.borrow_mut().as_mut() {
            if let Some(rect) = previous_rect {
                draft.extend(within_selection(cursor, rect));
            }
        } else if !editing {
            self.rect.set(self.selection_at(cursor));
        }
        if !editing {
            for point in previous_cursor.into_iter().chain([cursor]) {
                for band in crosshair_bands(point, self.width, self.height, 1) {
                    unsafe { InvalidateRect(window, &band, 0) };
                }
            }
        }
        let rect = self.rect.get();
        if !editing || self.resizing.get().is_some() || self.draft.borrow().is_some() {
            for rect in previous_rect.iter().chain(rect.iter()) {
                unsafe { InvalidateRect(window, rect, 0) };
            }
        }
        let [dimensions, magnifier] = self.indicators(rect, Some(cursor));
        let toolbar = rect.and_then(|rect| self.toolbar(rect));
        let toolbar_dirty = toolbar.as_ref().and_then(|toolbar| {
            (self.resizing.get().is_some()
                || previous_cursor.is_some_and(|point| contains(toolbar.bounds, point))
                || contains(toolbar.bounds, cursor))
            .then_some(toolbar.bounds)
        });
        for region in [
            old_dimensions,
            old_magnifier,
            dimensions,
            magnifier,
            old_toolbar,
            toolbar_dirty,
        ]
        .into_iter()
        .flatten()
        {
            unsafe { InvalidateRect(window, &region, 0) };
        }
    }

    fn finish(&self, window: HWND, result: Option<(RECT, SelectionAction)>) {
        if self.outcome.get().is_some() {
            return;
        }
        self.outcome.set(Some(result));
        self.drag.set(None);
        self.resizing.set(None);
        self.draft.replace(None);
        self.finish_text(window, false);
        unsafe {
            if GetCapture() == window {
                ReleaseCapture();
            }
            ShowWindow(window, SW_HIDE);
        }
        wake_launcher(self.launcher, &self.ctx);
    }

    fn screen(&self, point: POINT) -> RECT {
        monitor_rect(
            self.origin,
            point,
            RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            },
        )
    }

    fn toolbar(&self, rect: RECT) -> Option<Toolbar> {
        self.selected.get().then(|| {
            Toolbar::new(
                rect,
                self.screen(POINT {
                    x: rect.right - 1,
                    y: rect.bottom - 1,
                }),
            )
        })
    }

    fn indicators(&self, selection: Option<RECT>, cursor: Option<POINT>) -> [Option<RECT>; 2] {
        let dimensions = selection.map(|rect| {
            let screen = self.screen(POINT {
                x: rect.left,
                y: rect.top,
            });
            let top = if rect.top - 26 < screen.top {
                rect.top + 4
            } else {
                rect.top - 26
            };
            place(rect.left, top, 240, 22, screen)
        });
        let magnifier = cursor
            .filter(|_| !self.selected.get() || self.tool.get() == Tool::Color)
            .filter(|&cursor| {
                selection
                    .and_then(|rect| self.toolbar(rect))
                    .is_none_or(|toolbar| !contains(toolbar.bounds, cursor))
            })
            .map(|cursor| {
                let screen = self.screen(cursor);
                let x = if cursor.x + 224 > screen.right {
                    cursor.x - 224
                } else {
                    cursor.x + 14
                };
                let y = if cursor.y + 154 > screen.bottom {
                    cursor.y - 154
                } else {
                    cursor.y + 14
                };
                place(x, y, 210, 140, screen)
            });
        [dimensions, magnifier]
    }

    fn sample(&self, cursor: POINT) -> [u8; 3] {
        sample_bitmap(
            self.desktop.pixels(),
            self.width as usize,
            self.height as usize,
            cursor,
        )
    }

    fn copy_color(&self, rgb_format: bool) -> io::Result<()> {
        if let Some(point) = self.cursor.get() {
            arboard::Clipboard::new()
                .and_then(|mut clipboard| {
                    clipboard.set_text(tools::color_text(self.sample(point), rgb_format))
                })
                .map_err(io::Error::other)?;
        }
        Ok(())
    }

    fn begin(&self, window: HWND, cursor: POINT) {
        self.finish_text(window, true);
        if self.selected.get()
            && let Some(rect) = self.rect.get()
        {
            if let Some(toolbar) = self.toolbar(rect)
                && contains(toolbar.bounds, cursor)
            {
                match toolbar.hit(cursor) {
                    Some(Button::Tool(tool)) => self.tool.set(tool),
                    Some(Button::Action(action)) => self.finish(window, Some((rect, action))),
                    None => {}
                }
            } else if let Some(edges) = Edges::hit(rect, cursor)
                .filter(|_| self.tool.get() == Tool::Edges || !contains(rect, cursor))
            {
                self.resizing.set(Some((edges, rect, cursor)));
                unsafe { SetCapture(window) };
            } else if contains(rect, cursor) {
                if self.tool.get() == Tool::Text {
                    self.start_text(window, cursor, rect);
                } else if let Some(draft) = Mark::start(self.tool.get(), cursor) {
                    self.draft.replace(Some(draft));
                    unsafe { SetCapture(window) };
                }
            }
        } else {
            self.drag.set(Some(SelectionDrag {
                start: cursor,
                dragged: false,
            }));
            self.move_cursor(window, cursor);
            unsafe { SetCapture(window) };
        }
        unsafe { InvalidateRect(window, ptr::null(), 0) };
    }

    fn release(&self, window: HWND, cursor: POINT) {
        self.move_cursor(window, cursor);
        if self.drag.take().is_some() {
            let Some(rect) = self.rect.get() else {
                self.finish(window, None);
                return;
            };
            if self.mode == CaptureMode::Copy && unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0 {
                self.finish(
                    window,
                    Some((rect, SelectionAction::Mode(CaptureMode::Pin))),
                );
                return;
            }
            self.selected.set(true);
        }
        self.resizing.set(None);
        if let Some(mark) = self.draft.take().filter(Mark::is_visible) {
            self.marks.borrow_mut().push(mark);
        }
        unsafe {
            if GetCapture() == window {
                ReleaseCapture();
            }
            InvalidateRect(window, ptr::null(), 0);
        }
    }

    fn start_text(&self, window: HWND, cursor: POINT, selection: RECT) {
        let field = place(
            cursor.x,
            cursor.y,
            210.min(selection.right - selection.left),
            24.min(selection.bottom - selection.top),
            selection,
        );
        let edit = unsafe {
            CreateWindowExW(
                0,
                w!("EDIT"),
                ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | ES_AUTOHSCROLL as u32,
                field.left,
                field.top,
                field.right - field.left,
                field.bottom - field.top,
                window,
                ptr::null_mut(),
                GetWindowLongPtrW(window, GWLP_HINSTANCE) as HINSTANCE,
                ptr::null(),
            )
        };
        if !edit.is_null() {
            if unsafe { SetWindowSubclass(edit, Some(text_proc), 1, window as usize) } != 0 {
                self.text.set(Some((
                    edit,
                    POINT {
                        x: field.left + 2,
                        y: field.top + 2,
                    },
                )));
                unsafe { SetFocus(edit) };
            } else {
                unsafe { DestroyWindow(edit) };
            }
        }
    }

    fn finish_text(&self, window: HWND, commit: bool) {
        let Some((edit, point)) = self.text.take() else {
            return;
        };
        if commit {
            let length = unsafe { GetWindowTextLengthW(edit) };
            let mut text = vec![0; length as usize + 1];
            let written = unsafe { GetWindowTextW(edit, text.as_mut_ptr(), length + 1) };
            text.truncate(written as usize);
            if !text.is_empty() {
                self.marks.borrow_mut().push(Mark::Text(point, text));
            }
        }
        unsafe {
            DestroyWindow(edit);
            InvalidateRect(window, ptr::null(), 0);
        }
    }

    fn paint(&self, window: HWND) {
        let mut paint = PAINTSTRUCT::default();
        unsafe {
            let dc = BeginPaint(window, &mut paint);
            let dirty = paint.rcPaint;
            let width = dirty.right - dirty.left;
            let height = dirty.bottom - dirty.top;
            if width > 0 && height > 0 {
                BitBlt(
                    dc,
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
                        dc,
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        self.desktop.dc(),
                        rect.left,
                        rect.top,
                        SRCCOPY,
                    );
                    tools::draw_marks(
                        dc,
                        rect,
                        self.marks.borrow().iter().chain(self.draft.borrow().iter()),
                        |point| self.sample(point),
                    );
                    FrameRect(dc, &rect, GetStockObject(WHITE_BRUSH));
                    if let Some(toolbar) = self.toolbar(rect) {
                        toolbar.draw(dc, self.cursor.get(), self.tool.get(), self.mode);
                    }
                }
                let cursor = self.cursor.get();
                if !self.selected.get()
                    && let Some(cursor) = cursor
                {
                    for (radius, stock) in [(1, BLACK_BRUSH), (0, WHITE_BRUSH)] {
                        let brush = GetStockObject(stock);
                        for band in crosshair_bands(cursor, self.width, self.height, radius) {
                            FillRect(dc, &band, brush);
                        }
                    }
                }
                let [dimensions, magnifier] = self.indicators(self.rect.get(), cursor);
                if let (Some(bounds), Some(rect)) = (dimensions, self.rect.get()) {
                    tools::draw_dimensions(dc, bounds, rect, self.origin);
                }
                if let (Some(bounds), Some(cursor)) = (magnifier, cursor) {
                    tools::draw_magnifier(dc, bounds, cursor, |point| self.sample(point));
                }
            }
            EndPaint(window, &paint);
        }
    }

    fn crop(&self, rect: RECT) -> io::Result<RgbaImage> {
        let marks = self.marks.borrow();
        if !marks.is_empty() {
            return composite(&self.desktop, rect, &marks, |point| self.sample(point));
        }
        // Synchronize queued GDI operations before reading the DIB directly.
        unsafe { GdiFlush() };
        Ok(crop_bitmap(
            self.desktop.pixels(),
            self.width as usize,
            self.height as usize,
            rect,
        ))
    }
}

fn composite(
    desktop: &Bitmap,
    rect: RECT,
    marks: &[Mark],
    sample: impl Fn(POINT) -> [u8; 3],
) -> io::Result<RgbaImage> {
    let width = rect.right - rect.left;
    let height = rect.bottom - rect.top;
    let output = Bitmap::new(width as u32, height as u32)?;
    unsafe {
        if BitBlt(
            output.dc(),
            0,
            0,
            width,
            height,
            desktop.dc(),
            rect.left,
            rect.top,
            SRCCOPY,
        ) == 0
            || SetViewportOrgEx(output.dc(), -rect.left, -rect.top, ptr::null_mut()) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    tools::draw_marks(output.dc(), rect, marks.iter(), sample);
    unsafe { GdiFlush() };
    Ok(crop_bitmap(
        output.pixels(),
        width as usize,
        height as usize,
        RECT {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
    ))
}

fn within_selection(cursor: POINT, rect: RECT) -> POINT {
    POINT {
        x: cursor.x.clamp(rect.left, rect.right - 1),
        y: cursor.y.clamp(rect.top, rect.bottom - 1),
    }
}

fn sample_bitmap(pixels: &[u8], width: usize, height: usize, cursor: POINT) -> [u8; 3] {
    let x = cursor.x.clamp(0, width as i32 - 1) as usize;
    let y = cursor.y.clamp(0, height as i32 - 1) as usize;
    let offset = ((height - 1 - y) * width + x) * 4;
    [pixels[offset + 2], pixels[offset + 1], pixels[offset]]
}

unsafe extern "system" fn text_proc(
    edit: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    owner: usize,
) -> LRESULT {
    if msg == WM_CHAR && (wparam == usize::from(VK_RETURN) || wparam == usize::from(VK_ESCAPE)) {
        unsafe {
            SendMessageW(
                owner as HWND,
                TEXT_FINISHED,
                usize::from(wparam == usize::from(VK_RETURN)),
                0,
            )
        };
        return 0;
    }
    unsafe { DefSubclassProc(edit, msg, wparam, lparam) }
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
            overlay.begin(window, overlay.client_point(lparam));
        }
        WM_MOUSEMOVE if overlay.outcome.get().is_none() => {
            overlay.move_cursor(window, overlay.client_point(lparam));
        }
        WM_LBUTTONUP if overlay.outcome.get().is_none() => {
            overlay.release(window, overlay.client_point(lparam));
        }
        TEXT_FINISHED => {
            overlay.finish_text(window, wparam != 0);
            unsafe { SetFocus(window) };
        }
        WM_KEYDOWN if wparam == usize::from(VK_ESCAPE) => overlay.finish(window, None),
        WM_KEYDOWN if wparam == usize::from(VK_RETURN) && overlay.selected.get() => {
            overlay.finish_text(window, true);
            overlay.finish(
                window,
                overlay
                    .rect
                    .get()
                    .map(|rect| (rect, SelectionAction::Mode(overlay.mode))),
            );
        }
        WM_KEYDOWN if wparam == usize::from(VK_C) => {
            if let Err(error) = overlay.copy_color(unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0)
            {
                eprintln!("无法复制颜色：{error}");
            }
        }
        WM_KEYDOWN
            if wparam == usize::from(VK_Z) && unsafe { GetKeyState(i32::from(VK_CONTROL)) } < 0 =>
        {
            overlay.marks.borrow_mut().pop();
            unsafe { InvalidateRect(window, ptr::null(), 0) };
        }
        WM_ACTIVATE if (wparam & 0xffff) as u32 == WA_INACTIVE => overlay.finish(window, None),
        WM_CAPTURECHANGED
            if overlay.drag.get().is_some()
                || overlay.resizing.get().is_some()
                || overlay.draft.borrow().is_some() =>
        {
            overlay.finish(window, None)
        }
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

    #[test]
    fn annotated_pixels_are_composed_for_every_output_action() {
        let background = Bitmap::new(240, 100).unwrap();
        let p = |x, y| POINT { x, y };
        let selected = RECT {
            left: 10,
            top: 10,
            right: 230,
            bottom: 90,
        };
        let marks = [
            Mark::Rectangle(p(15, 22), p(39, 49)),
            Mark::Arrow(p(54, 32), p(79, 42)),
            Mark::Pen(vec![p(92, 30), p(112, 45)]),
            Mark::Mosaic(p(124, 20), p(147, 49)),
            Mark::Text(p(162, 24), "Aurix".encode_utf16().collect()),
        ];
        let annotated = composite(&background, selected, &marks, |_| [50, 80, 110]).unwrap();
        assert_eq!(annotated.dimensions(), (220, 80));
        for (left, right) in [(5, 30), (44, 70), (82, 103), (114, 138), (152, 200)] {
            assert!(annotated.enumerate_pixels().any(|(x, _, pixel)| {
                (left..right).contains(&x) && pixel.0[..3].iter().any(|&channel| channel != 0)
            }));
        }
        assert_eq!(annotated.get_pixel(116, 13).0, [50, 80, 110, 255]);
        assert_eq!(annotated.get_pixel(0, 0).0, [0, 0, 0, 255]);
    }

    #[test]
    fn resizing_is_clamped_and_color_uses_the_original_bgra_pixel() {
        let selected = RECT {
            left: 10,
            top: 20,
            right: 90,
            bottom: 70,
        };
        let start = POINT { x: 89, y: 70 };
        let adjusted = Edges::hit(selected, start).unwrap().adjust(
            selected,
            start,
            POINT { x: 130, y: 0 },
            100,
            80,
        );
        assert_eq!(
            (adjusted.left, adjusted.top, adjusted.right, adjusted.bottom),
            (10, 20, 100, 21)
        );
        let color = sample_bitmap(&[0, 0, 0, 0, 10, 20, 30, 0], 1, 2, POINT { x: 0, y: 0 });
        assert_eq!(tools::color_text(color, false), "#1E140A");
        assert_eq!(tools::color_text(color, true), "rgb(30, 20, 10)");
    }
}
