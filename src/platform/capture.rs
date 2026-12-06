use std::{
    cell::{Cell, RefCell},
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
                BeginPaint, BitBlt, CAPTUREBLT, COMPLEXREGION, CreateRectRgn, DT_CENTER, DT_LEFT,
                DT_SINGLELINE, DT_VCENTER, DeleteObject, EndPaint, GdiFlush, GetDC, GetUpdateRgn,
                HDC, InvalidateRect, MONITOR_DEFAULTTONULL, MonitorFromPoint, PAINTSTRUCT,
                RGN_ERROR, ReleaseDC, SRCCOPY, SelectClipRgn, UpdateWindow,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{
                GetActiveWindow, GetCapture, GetKeyState, ReleaseCapture, SetCapture, VK_ESCAPE,
                VK_SHIFT,
            },
            WindowsAndMessaging::{
                CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_HINSTANCE,
                GWLP_USERDATA, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, IDC_CROSS,
                LoadCursorW, PostMessageW, RegisterClassW, SM_CXDRAG, SM_CXVIRTUALSCREEN,
                SM_CYDRAG, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
                SW_SHOW, SetForegroundWindow, SetWindowLongPtrW, ShowWindow, WA_INACTIVE,
                WM_ACTIVATE, WM_APP, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_DISPLAYCHANGE,
                WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCCREATE,
                WM_PAINT, WM_RBUTTONDOWN, WNDCLASSW, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
            },
        },
    },
    core::w,
};

use crate::ui::CaptureMode;

use super::{layered_window::Bitmap, wake_launcher};

mod pin;
mod scroll;
mod surface;
const WM_START_SCROLL_CAPTURE: u32 = WM_APP + 1;
pub(crate) use pin::PinnedCapture;
use surface::{
    TopDownSurface, UiFonts, clamp_i32, dpi_for_point, eq_point, eq_rect, scale_dpi,
    work_area_for_point,
};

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
    save_png(image, pin::save_path(window)?)
}

pub(crate) fn save_qr_image(image: &RgbaImage) -> io::Result<Option<PathBuf>> {
    let window = unsafe { GetActiveWindow() };
    save_png(
        image,
        pin::save_png_path(window, w!("保存二维码"), "二维码.png")?,
    )
}

fn save_png(image: &RgbaImage, path: Option<PathBuf>) -> io::Result<Option<PathBuf>> {
    let Some(path) = path else {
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

pub(crate) enum CaptureOutput {
    Image(Selection),
    Color(String),
}

#[derive(Clone, Copy)]
enum Pick {
    Region(RECT, CaptureMode),
    Color([u8; 3], bool),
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

    pub(crate) fn result(&mut self) -> Option<io::Result<Option<CaptureOutput>>> {
        let Stage::Selecting(capture) = &self.stage else {
            return match &mut self.stage {
                Stage::Scrolling(capture) => capture.result().map(image_output),
                _ => None,
            };
        };
        let (rect, mode) = match capture.overlay.outcome.get()? {
            None => return Some(Ok(None)),
            Some(Pick::Color(color, rgb)) => {
                return Some(Ok(Some(CaptureOutput::Color(format_color(color, rgb)))));
            }
            Some(Pick::Region(rect, mode)) => (rect, mode),
        };
        let origin = capture.overlay.origin;
        let position = POINT {
            x: origin.x + rect.left,
            y: origin.y + rect.top,
        };
        if mode != CaptureMode::Scroll {
            return Some(Ok(Some(CaptureOutput::Image(Selection {
                image: capture.overlay.crop(rect),
                mode,
                position,
            }))));
        }

        let start = capture.overlay.scroll_start.borrow_mut().take()?;
        let mut capture = match start {
            Ok(capture) => capture,
            Err(error) => {
                self.stage = Stage::Finished;
                return Some(Err(error));
            }
        };
        let result = capture.result().map(image_output);
        self.stage = Stage::Scrolling(capture);
        result
    }
}

fn image_output(result: io::Result<Option<Selection>>) -> io::Result<Option<CaptureOutput>> {
    result.map(|selection| selection.map(CaptureOutput::Image))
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
        if mode != CaptureMode::Color {
            dim_bitmap(desktop.pixels(), dimmed.pixels_mut());
        }
        let mut screen_cursor = POINT::default();
        let has_cursor = unsafe { GetCursorPos(&mut screen_cursor) } != 0;
        let cursor = has_cursor.then(|| POINT {
            x: screen_cursor.x - origin.x,
            y: screen_cursor.y - origin.y,
        });
        let monitor_pt = if has_cursor { screen_cursor } else { origin };
        let dpi = dpi_for_point(monitor_pt);
        let work_screen = work_area_for_point(monitor_pt);
        let work_client = RECT {
            left: (work_screen.left - origin.x).clamp(0, width),
            top: (work_screen.top - origin.y).clamp(0, height),
            right: (work_screen.right - origin.x).clamp(0, width),
            bottom: (work_screen.bottom - origin.y).clamp(0, height),
        };
        let hud = HudState::new(dpi, work_client, mode)?;
        let overlay = Box::new(Overlay {
            desktop,
            dimmed,
            frame: RefCell::new(frame),
            origin,
            width,
            height,
            dpi,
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
            hud: RefCell::new(hud),
            outcome: Cell::new(None),
            scroll_start: RefCell::new(None),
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
        let result = copy_region(target, screen, area, SRCCOPY | CAPTUREBLT);
        ReleaseDC(ptr::null_mut(), screen);
        result
    }
}

fn copy_region(target: &Bitmap, source: HDC, area: RECT, operation: u32) -> io::Result<()> {
    unsafe {
        let copied = BitBlt(
            target.dc(),
            0,
            0,
            area.right - area.left,
            area.bottom - area.top,
            source,
            area.left,
            area.top,
            operation,
        );
        if copied == 0 {
            return Err(io::Error::last_os_error());
        }
        // Complete the blit before reading the snapshot's pixels.
        GdiFlush();
    }
    Ok(())
}

struct HudState {
    fonts: UiFonts,
    dpi: i32,
    guide_surface: TopDownSurface,
    guide_rect: RECT,
    cursor_surface: TopDownSurface,
    size_surface: TopDownSurface,
    painted_rects: Vec<RECT>,
}

impl HudState {
    fn new(dpi: i32, work_client: RECT, mode: CaptureMode) -> io::Result<Self> {
        let s = |v: i32| scale_dpi(v, dpi);
        let fonts = UiFonts::new(dpi);
        let guide_text = if mode == CaptureMode::Color {
            "左键复制 HEX · Shift + 左键复制 RGB · Esc / 右键取消"
        } else {
            "左键拖拽框选 · 按住 Shift 贴图 · Esc / 右键 取消"
        };
        let probe = TopDownSurface::new(1, 1)?;
        let text_size = probe.measure_text(fonts.small, guide_text);
        let guide_w =
            (text_size.cx + s(28)).min((work_client.right - work_client.left - s(24)).max(s(120)));
        let guide_h = s(30);
        let mut guide_surface = TopDownSurface::new(guide_w as u32, guide_h as u32)?;
        guide_surface.fill_solid(surface::SURFACE);
        guide_surface.draw_text(
            fonts.small,
            guide_text,
            RECT {
                left: s(10),
                top: 0,
                right: guide_w - s(10),
                bottom: guide_h,
            },
            surface::TEXT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        guide_surface.apply_rounded_card_mask(guide_h / 2, 236, [255, 255, 255, 42]);

        let guide_x = (work_client.left + work_client.right - guide_w) / 2;
        let guide_y = (work_client.top + s(14)).min(work_client.bottom - guide_h);
        let guide_rect = RECT {
            left: guide_x,
            top: guide_y,
            right: guide_x + guide_w,
            bottom: guide_y + guide_h,
        };

        let (cursor_w, cursor_h) = if mode == CaptureMode::Color {
            (160, 122)
        } else {
            (190, 30)
        };
        let cursor_surface =
            TopDownSurface::new(s(cursor_w).max(1) as u32, s(cursor_h).max(1) as u32)?;
        let size_surface = TopDownSurface::new(s(220).max(1) as u32, s(28).max(1) as u32)?;

        Ok(Self {
            fonts,
            dpi,
            guide_surface,
            guide_rect,
            cursor_surface,
            size_surface,
            painted_rects: Vec::new(),
        })
    }

    fn render_size_pill(&mut self, sel: RECT, mode: CaptureMode, work: RECT) -> RECT {
        let dpi = self.dpi;
        let s = |v: i32| scale_dpi(v, dpi);
        let w = sel.right - sel.left;
        let h = sel.bottom - sel.top;
        let dim_text = format!("{w} × {h} px");
        let mode_text = short_mode_label(mode);
        let full_text = format!("{dim_text}  ·  {mode_text}");
        let sz = self.size_surface.measure_text(self.fonts.small, &full_text);
        let pill_w = (sz.cx + s(20)).min(self.size_surface.width as i32);
        let pill_h = self.size_surface.height as i32;

        self.size_surface.pixels_mut().fill(0);
        self.size_surface.fill_rounded_rect(
            RECT {
                left: 0,
                top: 0,
                right: pill_w,
                bottom: pill_h,
            },
            s(7),
            surface::SURFACE,
            surface::BORDER,
        );
        unsafe { GdiFlush() };
        let dim_sz = self.size_surface.measure_text(self.fonts.small, &dim_text);
        self.size_surface.draw_text(
            self.fonts.small,
            &dim_text,
            RECT {
                left: s(9),
                top: 0,
                right: s(9) + dim_sz.cx + s(4),
                bottom: pill_h,
            },
            surface::TEXT,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        self.size_surface.draw_text(
            self.fonts.small,
            &format!("·  {mode_text}"),
            RECT {
                left: s(13) + dim_sz.cx,
                top: 0,
                right: pill_w - s(8),
                bottom: pill_h,
            },
            mode_accent(mode),
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        mask_surface_prefix(&mut self.size_surface, pill_w, pill_h, s(7), 236);

        let gap = s(6);
        let x = clamp_i32(sel.left, work.left + s(4), work.right - pill_w - s(4));
        let y = if sel.top - gap - pill_h >= work.top {
            sel.top - gap - pill_h
        } else if w >= pill_w + s(16) && h >= pill_h + s(24) {
            (sel.top + gap).min(work.bottom - pill_h - s(4))
        } else if sel.bottom + gap + pill_h <= work.bottom {
            sel.bottom + gap
        } else {
            work.top + s(2)
        };
        RECT {
            left: x,
            top: y,
            right: x + pill_w,
            bottom: y + pill_h,
        }
    }

    fn render_cursor_hud(
        &mut self,
        cursor: POINT,
        origin: POINT,
        mode: CaptureMode,
        work: RECT,
    ) -> RECT {
        let dpi = self.dpi;
        let s = |v: i32| scale_dpi(v, dpi);
        let title = short_mode_label(mode);
        let coord = format!("{}, {}", origin.x + cursor.x, origin.y + cursor.y);
        let title_sz = self.cursor_surface.measure_text(self.fonts.small, title);
        let coord_sz = self.cursor_surface.measure_text(self.fonts.small, &coord);
        let pill_w =
            (s(28) + title_sz.cx + coord_sz.cx + s(12)).min(self.cursor_surface.width as i32);
        let pill_h = self.cursor_surface.height as i32;

        self.cursor_surface.pixels_mut().fill(0);
        self.cursor_surface.fill_rounded_rect(
            RECT {
                left: 0,
                top: 0,
                right: pill_w,
                bottom: pill_h,
            },
            s(8),
            surface::SURFACE,
            surface::BORDER,
        );
        self.cursor_surface
            .fill_circle(s(12), pill_h / 2, s(3).max(2), mode_accent(mode));
        unsafe { GdiFlush() };
        self.cursor_surface.draw_text(
            self.fonts.small,
            title,
            RECT {
                left: s(20),
                top: 0,
                right: s(20) + title_sz.cx + s(4),
                bottom: pill_h,
            },
            surface::TEXT,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        self.cursor_surface.draw_text(
            self.fonts.small,
            &coord,
            RECT {
                left: s(26) + title_sz.cx,
                top: 0,
                right: pill_w - s(8),
                bottom: pill_h,
            },
            surface::MUTED,
            DT_LEFT | DT_VCENTER | DT_SINGLELINE,
        );
        mask_surface_prefix(&mut self.cursor_surface, pill_w, pill_h, s(8), 232);

        let offset_x = s(16);
        let offset_y = s(18);
        let x = if cursor.x + offset_x + pill_w <= work.right {
            cursor.x + offset_x
        } else {
            (cursor.x - offset_x - pill_w).max(work.left)
        };
        let y = if cursor.y + offset_y + pill_h <= work.bottom {
            cursor.y + offset_y
        } else {
            (cursor.y - offset_y - pill_h).max(work.top)
        };
        RECT {
            left: x,
            top: y,
            right: x + pill_w,
            bottom: y + pill_h,
        }
    }

    fn color_hud_rect(&self, cursor: POINT, work: RECT) -> RECT {
        let width = self.cursor_surface.width as i32;
        let height = self.cursor_surface.height as i32;
        let offset = scale_dpi(18, self.dpi);
        let x = if cursor.x + offset + width <= work.right {
            cursor.x + offset
        } else {
            cursor.x - offset - width
        };
        let y = if cursor.y + offset + height <= work.bottom {
            cursor.y + offset
        } else {
            cursor.y - offset - height
        };
        let left = x.clamp(work.left, (work.right - width).max(work.left));
        let top = y.clamp(work.top, (work.bottom - height).max(work.top));
        RECT {
            left,
            top,
            right: left + width,
            bottom: top + height,
        }
    }

    fn render_color_hud(&mut self, overlay: &Overlay, cursor: POINT) -> RECT {
        let s = |v: i32| scale_dpi(v, self.dpi);
        let position = self.color_hud_rect(cursor, overlay.work_for_point(cursor));
        let panel = &mut self.cursor_surface;
        let width = panel.width as i32;
        let height = panel.height as i32;
        panel.fill_solid(surface::SURFACE);

        let cell = s(10).max(1);
        let x = (width - 9 * cell) / 2;
        let y = s(6);
        for row in 0..9 {
            for col in 0..9 {
                let point = POINT {
                    x: cursor.x + col - 4,
                    y: cursor.y + row - 4,
                };
                let rect = RECT {
                    left: x + col * cell,
                    top: y + row * cell,
                    right: x + (col + 1) * cell,
                    bottom: y + (row + 1) * cell,
                };
                let color = overlay.pixel_at(point).unwrap_or(surface::SURFACE);
                if (col, row) == (4, 4) {
                    let border =
                        if color.iter().map(|&channel| u32::from(channel)).sum::<u32>() > 380 {
                            [0, 0, 0]
                        } else {
                            [255, 255, 255]
                        };
                    panel.fill_rect_outline(rect, color, border);
                } else {
                    panel.fill_rect_solid(rect, color);
                }
            }
        }
        let label = overlay.pixel_at(cursor).map_or_else(
            || "屏幕外".into(),
            |color| {
                format!(
                    "{}  {}",
                    format_color(color, false),
                    format_color(color, true)
                )
            },
        );
        panel.draw_text(
            self.fonts.small,
            &label,
            RECT {
                left: 0,
                top: y + 9 * cell,
                right: width,
                bottom: height,
            },
            surface::TEXT,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
        // GDI text drawing can clear the alpha channel of the DIB.
        panel.apply_rounded_card_mask(s(8), 255, [255, 255, 255, 45]);
        position
    }
}

fn format_color([r, g, b]: [u8; 3], rgb: bool) -> String {
    if rgb {
        format!("rgb({r}, {g}, {b})")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

fn mask_surface_prefix(
    surface: &mut TopDownSurface,
    active_w: i32,
    active_h: i32,
    radius: i32,
    alpha: u8,
) {
    let stride = surface.width;
    let r = radius as f32;
    let pixels = surface.pixels_mut();
    for y in 0..active_h as usize {
        for x in 0..stride {
            let idx = (y * stride + x) * 4;
            if x >= active_w as usize {
                pixels[idx..idx + 4].fill(0);
                continue;
            }
            let sd =
                surface::rounded_box_sdf(x as i32, y as i32, active_w as f32, active_h as f32, r);
            if sd >= 0.7 {
                pixels[idx..idx + 4].fill(0);
            } else {
                let cov = (0.7 - sd).clamp(0.0, 1.0);
                let a = (f32::from(alpha) * cov).round() as u8;
                let a16 = u16::from(a);
                pixels[idx] = ((u16::from(pixels[idx]) * a16 + 127) / 255) as u8;
                pixels[idx + 1] = ((u16::from(pixels[idx + 1]) * a16 + 127) / 255) as u8;
                pixels[idx + 2] = ((u16::from(pixels[idx + 2]) * a16 + 127) / 255) as u8;
                pixels[idx + 3] = a;
            }
        }
    }
}

fn short_mode_label(mode: CaptureMode) -> &'static str {
    match mode {
        CaptureMode::Copy => "截图",
        CaptureMode::Pin => "贴图",
        CaptureMode::Scroll => "长截图",
        CaptureMode::Ocr => "识字",
        CaptureMode::Translate => "翻译",
        CaptureMode::Color => "取色",
    }
}

fn mode_accent(mode: CaptureMode) -> [u8; 3] {
    match mode {
        CaptureMode::Copy | CaptureMode::Pin => surface::MINT,
        CaptureMode::Scroll => surface::CYAN,
        CaptureMode::Ocr | CaptureMode::Translate => surface::AMBER,
        CaptureMode::Color => surface::MINT,
    }
}

struct Overlay {
    desktop: Bitmap,
    dimmed: Bitmap,
    frame: RefCell<Bitmap>,
    origin: POINT,
    width: i32,
    height: i32,
    dpi: i32,
    launcher: HWND,
    ctx: eframe::egui::Context,
    mode: CaptureMode,
    cursor: Cell<Option<POINT>>,
    drag: Cell<Option<SelectionDrag>>,
    drag_threshold: POINT,
    rect: Cell<Option<RECT>>,
    hud: RefCell<HudState>,
    // Outer None means running. Inner None means the user cancelled.
    outcome: Cell<Option<Option<Pick>>>,
    scroll_start: RefCell<Option<io::Result<scroll::ScrollCapture>>>,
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

    fn work_for_point(&self, client_pt: POINT) -> RECT {
        let screen_pt = POINT {
            x: self.origin.x + client_pt.x,
            y: self.origin.y + client_pt.y,
        };
        let work = work_area_for_point(screen_pt);
        RECT {
            left: (work.left - self.origin.x).clamp(0, self.width),
            top: (work.top - self.origin.y).clamp(0, self.height),
            right: (work.right - self.origin.x).clamp(0, self.width),
            bottom: (work.bottom - self.origin.y).clamp(0, self.height),
        }
    }

    fn selection_at(&self, cursor: POINT) -> Option<RECT> {
        if self.mode == CaptureMode::Color {
            return None;
        }
        let mut drag = self.drag.get()?;
        let rect = drag.selection_at(cursor, self.drag_threshold);
        self.drag.set(Some(drag));
        rect
    }

    fn invalidate_state(&self, window: HWND, prev_cursor: Option<POINT>, prev_rect: Option<RECT>) {
        let mut regions = Vec::new();
        if let Ok(mut hud) = self.hud.try_borrow_mut() {
            regions.append(&mut hud.painted_rects);
            if self.mode == CaptureMode::Color
                && let Some(cursor) = self.cursor.get()
            {
                regions.push(hud.color_hud_rect(cursor, self.work_for_point(cursor)));
            }
        }
        let cross_r = scale_dpi(8, self.dpi).max(1);
        for point in prev_cursor.into_iter().chain(self.cursor.get()) {
            for band in crosshair_bands(point, self.width, self.height, 1) {
                regions.push(band);
            }
            regions.push(RECT {
                left: (point.x - cross_r).max(0),
                top: (point.y - cross_r).max(0),
                right: (point.x + cross_r + 1).min(self.width),
                bottom: (point.y + cross_r + 1).min(self.height),
            });
        }
        for r in prev_rect.into_iter().chain(self.rect.get()) {
            regions.push(RECT {
                left: (r.left - 3).max(0),
                top: (r.top - 3).max(0),
                right: (r.right + 3).min(self.width),
                bottom: (r.bottom + 3).min(self.height),
            });
        }
        for r in regions {
            if r.right > r.left && r.bottom > r.top {
                unsafe { InvalidateRect(window, &r, 0) };
            }
        }
    }

    fn move_cursor(&self, window: HWND, cursor: POINT) {
        let prev_cursor = self.cursor.replace(Some(cursor));
        let next_rect = self.selection_at(cursor);
        let prev_rect = self.rect.replace(next_rect);

        let cursor_changed = match prev_cursor {
            Some(prev) => !eq_point(prev, cursor),
            None => true,
        };
        let rect_changed = match (prev_rect, next_rect) {
            (Some(a), Some(b)) => !eq_rect(a, b),
            (None, None) => false,
            _ => true,
        };
        if cursor_changed || rect_changed {
            self.invalidate_state(window, prev_cursor, prev_rect);
        }
    }

    fn finish(&self, window: HWND, result: Option<Pick>) {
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
        if matches!(result, Some(Pick::Region(_, CaptureMode::Scroll))) {
            // Start from the native message loop. The hidden launcher may defer redraws.
            if unsafe { PostMessageW(window, WM_START_SCROLL_CAPTURE, 0, 0) } != 0 {
                return;
            }
            self.scroll_start
                .replace(Some(Err(io::Error::last_os_error())));
        }
        wake_launcher(self.launcher, &self.ctx);
    }

    fn start_scroll(&self) {
        let Some(Some(Pick::Region(rect, CaptureMode::Scroll))) = self.outcome.get() else {
            return;
        };
        let result = scroll::ScrollCapture::start(
            self.launcher,
            self.ctx.clone(),
            RECT {
                left: self.origin.x + rect.left,
                top: self.origin.y + rect.top,
                right: self.origin.x + rect.right,
                bottom: self.origin.y + rect.bottom,
            },
            &self.desktop,
            rect,
        );
        self.scroll_start.replace(Some(result));
        wake_launcher(self.launcher, &self.ctx);
    }

    fn paint(&self, window: HWND) {
        let mut paint = PAINTSTRUCT::default();
        let Ok(mut frame_guard) = self.frame.try_borrow_mut() else {
            return;
        };
        let frame = frame_guard.dc();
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
                let background = if self.mode == CaptureMode::Color {
                    &self.desktop
                } else {
                    &self.dimmed
                };
                BitBlt(
                    frame,
                    dirty.left,
                    dirty.top,
                    width,
                    height,
                    background.dc(),
                    dirty.left,
                    dirty.top,
                    SRCCOPY,
                );
                let accent = mode_accent(self.mode);
                let dragging = self.mode != CaptureMode::Color && self.drag.get().is_some();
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
                    GdiFlush();
                    draw_selection_border(
                        frame_guard.pixels_mut(),
                        self.width as usize,
                        self.height as usize,
                        rect,
                        accent,
                    );
                }

                if !dragging && let Some(cursor) = self.cursor.get() {
                    GdiFlush();
                    draw_aim_crosshair(
                        frame_guard.pixels_mut(),
                        self.width as usize,
                        self.height as usize,
                        cursor,
                        accent,
                        scale_dpi(6, self.dpi).max(4),
                    );
                }

                if let Ok(mut hud) = self.hud.try_borrow_mut() {
                    hud.painted_rects.clear();
                    let dst_w = self.width as usize;
                    let dst_h = self.height as usize;
                    let dst = frame_guard.pixels_mut();
                    if let Some(sel) = self.rect.get() {
                        let center = POINT {
                            x: (sel.left + sel.right) / 2,
                            y: (sel.top + sel.bottom) / 2,
                        };
                        let work = self.work_for_point(center);
                        let size_rect = hud.render_size_pill(sel, self.mode, work);
                        hud.size_surface.blit_premul_onto_bottom_up(
                            dst,
                            dst_w,
                            dst_h,
                            size_rect.left,
                            size_rect.top,
                            Some(dirty),
                        );
                        hud.painted_rects.push(size_rect);
                    } else if !dragging {
                        let guide_rect = hud.guide_rect;
                        hud.guide_surface.blit_premul_onto_bottom_up(
                            dst,
                            dst_w,
                            dst_h,
                            guide_rect.left,
                            guide_rect.top,
                            Some(dirty),
                        );
                        hud.painted_rects.push(guide_rect);
                        if let Some(cursor) = self.cursor.get() {
                            let hud_rect = if self.mode == CaptureMode::Color {
                                hud.render_color_hud(self, cursor)
                            } else {
                                let work = self.work_for_point(cursor);
                                hud.render_cursor_hud(cursor, self.origin, self.mode, work)
                            };
                            hud.cursor_surface.blit_premul_onto_bottom_up(
                                dst,
                                dst_w,
                                dst_h,
                                hud_rect.left,
                                hud_rect.top,
                                Some(dirty),
                            );
                            hud.painted_rects.push(hud_rect);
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

    fn pixel_at(&self, point: POINT) -> Option<[u8; 3]> {
        snapshot_pixel(self.desktop.pixels(), self.width, self.height, point)
    }
}

fn snapshot_pixel(pixels: &[u8], width: i32, height: i32, point: POINT) -> Option<[u8; 3]> {
    if !(0..width).contains(&point.x) || !(0..height).contains(&point.y) {
        return None;
    }
    let row = (height - 1 - point.y) as usize;
    let offset = (row * width as usize + point.x as usize) * 4;
    Some([pixels[offset + 2], pixels[offset + 1], pixels[offset]])
}

fn draw_aim_crosshair(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    cursor: POINT,
    accent: [u8; 3],
    ring_r: i32,
) {
    let cx = cursor.x.clamp(0, width as i32 - 1);
    let cy = cursor.y.clamp(0, height as i32 - 1);
    let set = |px: &mut [u8], x: i32, y: i32, rgb: [u8; 3], alpha: u8| {
        if x < 0 || y < 0 || x as usize >= width || y as usize >= height {
            return;
        }
        let row = height - 1 - y as usize;
        let idx = (row * width + x as usize) * 4;
        let a = f32::from(alpha) / 255.0;
        px[idx] = surface::blend_u8(px[idx], rgb[2], a);
        px[idx + 1] = surface::blend_u8(px[idx + 1], rgb[1], a);
        px[idx + 2] = surface::blend_u8(px[idx + 2], rgb[0], a);
        px[idx + 3] = 255;
    };

    for x in 0..width as i32 {
        if (x - cx).abs() > ring_r && (x / 5) % 2 == 0 {
            set(pixels, x, cy, accent, 185);
        }
    }
    for y in 0..height as i32 {
        if (y - cy).abs() > ring_r && (y / 5) % 2 == 0 {
            set(pixels, cx, y, accent, 185);
        }
    }
    for dy in -ring_r - 1..=ring_r + 1 {
        for dx in -ring_r - 1..=ring_r + 1 {
            let d = ((dx * dx + dy * dy) as f32).sqrt();
            if (d - ring_r as f32).abs() <= 0.8 {
                set(pixels, cx + dx, cy + dy, accent, 240);
            }
        }
    }
}

fn draw_selection_border(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    rect: RECT,
    accent: [u8; 3],
) {
    let paint_px = |px: &mut [u8], x: i32, y: i32, rgb: [u8; 3]| {
        if x < 0 || y < 0 || x as usize >= width || y as usize >= height {
            return;
        }
        let row = height - 1 - y as usize;
        let idx = (row * width + x as usize) * 4;
        px[idx] = rgb[2];
        px[idx + 1] = rgb[1];
        px[idx + 2] = rgb[0];
        px[idx + 3] = 255;
    };

    // Outer 1px dark contrast halo just outside selection
    let dark = surface::BG;
    for x in (rect.left - 1)..=(rect.right) {
        paint_px(pixels, x, rect.top - 1, dark);
        paint_px(pixels, x, rect.bottom, dark);
    }
    for y in rect.top..rect.bottom {
        paint_px(pixels, rect.left - 1, y, dark);
        paint_px(pixels, rect.right, y, dark);
    }

    let inner_thick = if rect.right - rect.left >= 6 && rect.bottom - rect.top >= 6 {
        2
    } else {
        1
    };
    for t in 0..inner_thick {
        for x in rect.left..rect.right {
            paint_px(pixels, x, rect.top + t, accent);
            paint_px(pixels, x, rect.bottom - 1 - t, accent);
        }
        for y in rect.top..rect.bottom {
            paint_px(pixels, rect.left + t, y, accent);
            paint_px(pixels, rect.right - 1 - t, y, accent);
        }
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
        WM_START_SCROLL_CAPTURE => overlay.start_scroll(),
        WM_PAINT => overlay.paint(window),
        WM_LBUTTONDOWN if overlay.outcome.get().is_none() => {
            let cursor = overlay.client_point(lparam);
            overlay.drag.set(Some(SelectionDrag {
                start: cursor,
                dragged: false,
            }));
            overlay.move_cursor(window, cursor);
            overlay.invalidate_state(window, None, None);
            unsafe { SetCapture(window) };
        }
        WM_MOUSEMOVE if overlay.outcome.get().is_none() => {
            overlay.move_cursor(window, overlay.client_point(lparam));
        }
        WM_LBUTTONUP if overlay.mode == CaptureMode::Color && overlay.drag.get().is_some() => {
            let point = overlay.client_point(lparam);
            let screen = POINT {
                x: overlay.origin.x + point.x,
                y: overlay.origin.y + point.y,
            };
            let on_monitor = !unsafe { MonitorFromPoint(screen, MONITOR_DEFAULTTONULL) }.is_null();
            let color = on_monitor
                .then(|| overlay.pixel_at(point))
                .flatten()
                .map(|color| Pick::Color(color, unsafe { GetKeyState(i32::from(VK_SHIFT)) } < 0));
            overlay.finish(window, color);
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
                    Pick::Region(rect, mode)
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
    fn sampling_uses_original_bgra_pixels_in_top_left_coordinates() {
        let pixels = [30, 20, 10, 0, 3, 2, 1, 255, 60, 50, 40, 0, 6, 5, 4, 255];
        assert_eq!(
            snapshot_pixel(&pixels, 2, 2, POINT { x: 0, y: 0 }),
            Some([40, 50, 60])
        );
        assert_eq!(
            snapshot_pixel(&pixels, 2, 2, POINT { x: 1, y: 1 }),
            Some([1, 2, 3])
        );
        assert_eq!(snapshot_pixel(&pixels, 2, 2, POINT { x: 2, y: 0 }), None);
        assert_eq!(snapshot_pixel(&pixels, 2, 2, POINT { x: 0, y: -1 }), None);
        assert_eq!(format_color([1, 2, 255], false), "#0102FF");
        assert_eq!(format_color([1, 2, 255], true), "rgb(1, 2, 255)");
    }

    #[test]
    fn overlay_repaints_the_selection_and_clears_the_old_crosshair() {
        let (width, height) = (120, 90);
        let mut desktop = Bitmap::new(width, height).unwrap();
        desktop.pixels_mut().fill(200);
        let mut dimmed = Bitmap::new(width, height).unwrap();
        dim_bitmap(desktop.pixels(), dimmed.pixels_mut());
        let work_client = RECT {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        };
        let overlay = Box::new(Overlay {
            desktop,
            dimmed,
            frame: RefCell::new(Bitmap::new(width, height).unwrap()),
            origin: POINT::default(),
            width: width as i32,
            height: height as i32,
            dpi: 96,
            launcher: ptr::null_mut(),
            ctx: eframe::egui::Context::default(),
            mode: CaptureMode::Copy,
            cursor: Cell::new(None),
            drag: Cell::new(None),
            drag_threshold: POINT { x: 1, y: 1 },
            rect: Cell::new(None),
            hud: RefCell::new(HudState::new(96, work_client, CaptureMode::Copy).unwrap()),
            outcome: Cell::new(None),
            scroll_start: RefCell::new(None),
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

        // 1. Aiming phase paints crosshair and clears previous crosshair on move.
        overlay.move_cursor(window, POINT { x: 80, y: 70 });
        overlay.paint(window);
        let pixel = |x, y| unsafe { GetPixel(overlay.frame.borrow().dc(), x, y) };
        assert_ne!(pixel(80, 50), 0x646464);

        overlay.move_cursor(window, POINT { x: 40, y: 50 });
        overlay.paint(window);
        assert_eq!(pixel(80, 60), 0x646464);

        // 2. Dragging phase restores desktop inside selection and draws Mint border.
        overlay.drag.set(Some(SelectionDrag {
            start: POINT { x: 10, y: 20 },
            dragged: false,
        }));
        overlay.invalidate_state(window, None, None);
        overlay.move_cursor(window, POINT { x: 60, y: 70 });
        overlay.paint(window);
        assert_eq!(pixel(30, 45), 0xc8c8c8);
        let expected_mint = u32::from(surface::MINT[0])
            | (u32::from(surface::MINT[1]) << 8)
            | (u32::from(surface::MINT[2]) << 16);
        assert_eq!(pixel(10, 35), expected_mint);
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
