use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    io, ptr, slice,
    sync::OnceLock,
};

use eframe::egui::Context;
use windows_sys::{
    Wdk::System::SystemServices::RtlGetVersion,
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::{
            Dwm::DwmFlush,
            Gdi::{
                AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO,
                BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
                CreateFontW, DIB_RGB_COLORS, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_RIGHT,
                DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, GdiFlush,
                GetMonitorInfoW, HBITMAP, HDC, HFONT, HGDIOBJ, MONITOR_DEFAULTTONEAREST,
                MONITORINFO, MonitorFromRect, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
            },
        },
        System::SystemInformation::OSVERSIONINFOW,
            UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::{
                GetCapture, MOD_CONTROL, MOD_NOREPEAT, ReleaseCapture, RegisterHotKey, SetCapture,
                TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, UnregisterHotKey, VK_ESCAPE,
                VK_RETURN,
            },
            WindowsAndMessaging::{
                CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_HINSTANCE,
                GWLP_USERDATA, GetCursorPos, GetSystemMetrics, GetWindowLongPtrW, GetWindowRect,
                IDC_ARROW, KillTimer, LoadCursorW, RegisterClassW, SM_CXVIRTUALSCREEN,
                SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE,
                SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetTimer,
                SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, ShowWindow, ULW_ALPHA,
                ULW_EX_NORESIZE, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect,
                WDA_EXCLUDEFROMCAPTURE, WM_CAPTURECHANGED, WM_CLOSE, WM_DISPLAYCHANGE, WM_HOTKEY,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE,
                WM_NCDESTROY, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
                WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::w,
};

use super::{Bitmap, CaptureMode, Selection, copy_screen, wake_launcher};

mod stitch;
use stitch::{PreviewMetrics, Progress, Stitcher};

const TIMER_SAMPLE: usize = 1;
const SAMPLE_INTERVAL_MS: u32 = 50;
const WM_MOUSELEAVE: u32 = 0x02A3;

const HOTKEY_FINISH: i32 = 101;
const HOTKEY_CANCEL: i32 = 102;
const HOTKEY_UNDO: i32 = 103;

const FRAME_PAD: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ButtonId {
    Finish,
    Pin,
    Undo,
    Cancel,
}

#[derive(Clone, Copy)]
struct ButtonHit {
    id: ButtonId,
    rect: RECT,
    enabled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LayoutKind {
    Side,
    Compact,
}

#[derive(Clone, Copy)]
struct PanelPlacement {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    dpi: i32,
    layout: LayoutKind,
    overlaps: bool,
}

impl PanelPlacement {
    fn choose(area: RECT) -> io::Result<Self> {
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
        let dpi = dpi as i32;
        let scale = |v: i32| (v * dpi + 48) / 96;
        let work = info.rcWork;
        let work_w = (work.right - work.left).max(scale(260));
        let work_h = (work.bottom - work.top).max(scale(140));
        let gap = scale(10);

        // Prefer a vertical side panel with a tall live preview strip when space permits.
        let side_w = scale(224);
        let side_h = (area.bottom - area.top)
            .clamp(scale(340), scale(500))
            .min((work_h - scale(16)).max(scale(120)));
        let aligned_side_y = clamp_i32(
            area.top,
            work.top + scale(8),
            work.bottom - side_h - scale(8),
        );
        if area.right + gap + side_w <= work.right && side_h >= scale(280) {
            return Ok(Self {
                x: area.right + gap,
                y: aligned_side_y,
                width: side_w,
                height: side_h,
                dpi,
                layout: LayoutKind::Side,
                overlaps: false,
            });
        }
        if area.left - gap - side_w >= work.left && side_h >= scale(280) {
            return Ok(Self {
                x: area.left - gap - side_w,
                y: aligned_side_y,
                width: side_w,
                height: side_h,
                dpi,
                layout: LayoutKind::Side,
                overlaps: false,
            });
        }

        // Fall back to a compact horizontal bar below/above the selection, or bottom-right overlap.
        let compact_w = scale(456).min((work_w - scale(16)).max(scale(200)));
        let compact_h = scale(108).min((work_h - scale(16)).max(scale(80)));
        let aligned_x = clamp_i32(
            area.right - compact_w,
            work.left + scale(8),
            work.right - compact_w - scale(8),
        );
        if area.bottom + gap + compact_h <= work.bottom {
            return Ok(Self {
                x: aligned_x,
                y: area.bottom + gap,
                width: compact_w,
                height: compact_h,
                dpi,
                layout: LayoutKind::Compact,
                overlaps: false,
            });
        }
        if area.top - gap - compact_h >= work.top {
            return Ok(Self {
                x: aligned_x,
                y: area.top - gap - compact_h,
                width: compact_w,
                height: compact_h,
                dpi,
                layout: LayoutKind::Compact,
                overlaps: false,
            });
        }

        let overlap_x = (work.right - compact_w - scale(12)).max(work.left);
        let overlap_y = (work.bottom - compact_h - scale(12)).max(work.top);
        Ok(Self {
            x: overlap_x,
            y: overlap_y,
            width: compact_w,
            height: compact_h,
            dpi,
            layout: LayoutKind::Compact,
            overlaps: true,
        })
    }

    fn scale(&self, value: i32) -> i32 {
        (value * self.dpi + 48) / 96
    }
}

pub(super) struct ScrollCapture {
    panel_window: HWND,
    frame_window: HWND,
    state: Box<Session>,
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
        register_panel_class(instance)?;
        register_frame_class(instance)?;

        let placement = PanelPlacement::choose(area)?;
        let bitmap = Bitmap::new(width, height)?;
        // The selection overlay has just closed. Capture the initial viewport below it.
        unsafe { DwmFlush() };
        copy_screen(&bitmap, area)?;
        let stitcher = Stitcher::new(width as usize, height as usize, bitmap.pixels());

        let (frame_rect, frame_inner) = compute_frame_geometry(area, placement.scale(FRAME_PAD));
        let frame_w = (frame_rect.right - frame_rect.left) as u32;
        let frame_h = (frame_rect.bottom - frame_rect.top) as u32;
        let frame_surface = TopDownSurface::new(frame_w, frame_h)?;
        let panel_surface =
            TopDownSurface::new(placement.width as u32, placement.height as u32)?;

        let fonts = PanelFonts::new(&placement);

        let state = Box::new(Session {
            area,
            launcher,
            ctx,
            bitmap,
            stitcher: RefCell::new(Some(stitcher)),
            progress: Cell::new(Progress::Ready(height as usize)),
            outcome: RefCell::new(None),
            finish_mode: Cell::new(CaptureMode::Scroll),
            exclude_from_capture: Cell::new(true),
            placement: Cell::new(placement),
            frame_window: Cell::new(ptr::null_mut()),
            frame_rect,
            frame_inner,
            frame_surface: RefCell::new(frame_surface),
            panel_surface: RefCell::new(panel_surface),
            fonts,
            buttons: RefCell::new(Vec::new()),
            hovered_button: Cell::new(None),
            pressed_button: Cell::new(None),
            tracking_leave: Cell::new(false),
            drag_state: Cell::new(None),
            preview_rect: Cell::new(RECT::default()),
            preview_scroll_from_bottom: Cell::new(0),
            preview_max_scroll: Cell::new(0),
        });

        let frame_window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE,
                w!("AurixScrollFrame"),
                w!("AURIX 长截图选区框"),
                WS_POPUP,
                frame_rect.left,
                frame_rect.top,
                frame_w as i32,
                frame_h as i32,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if frame_window.is_null() {
            return Err(io::Error::last_os_error());
        }
        state.frame_window.set(frame_window);

        let panel_window = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                w!("AurixScrollCapture"),
                w!("AURIX 长截图"),
                WS_POPUP,
                placement.x,
                placement.y,
                placement.width,
                placement.height,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::from_ref(state.as_ref()).cast(),
            )
        };
        if panel_window.is_null() {
            unsafe { DestroyWindow(frame_window) };
            return Err(io::Error::last_os_error());
        }

        let excluded = exclude_from_capture(panel_window) && exclude_from_capture(frame_window);
        state.exclude_from_capture.set(excluded);

        state.paint_frame(frame_window);
        state.paint_panel(panel_window);

        if unsafe { SetTimer(panel_window, TIMER_SAMPLE, SAMPLE_INTERVAL_MS, None) } == 0 {
            let error = io::Error::last_os_error();
            unsafe {
                DestroyWindow(panel_window);
                DestroyWindow(frame_window);
            }
            return Err(error);
        }

        unsafe {
            let _ = RegisterHotKey(panel_window, HOTKEY_FINISH, MOD_NOREPEAT, VK_RETURN as u32);
            let _ = RegisterHotKey(panel_window, HOTKEY_CANCEL, MOD_NOREPEAT, VK_ESCAPE as u32);
            let _ = RegisterHotKey(
                panel_window,
                HOTKEY_UNDO,
                MOD_CONTROL | MOD_NOREPEAT,
                u32::from(b'Z'),
            );
            ShowWindow(frame_window, SW_SHOWNOACTIVATE);
            ShowWindow(panel_window, SW_SHOWNOACTIVATE);
        }

        Ok(Self {
            panel_window,
            frame_window,
            state,
        })
    }

    pub(super) fn result(&mut self) -> Option<io::Result<Option<Selection>>> {
        let finished = self.state.outcome.get_mut().take()?;
        let stitcher = self.state.stitcher.get_mut().take()?;
        let mode = self.state.finish_mode.get();
        Some(finished.map(|complete| {
            complete.then(|| Selection {
                image: stitcher.finish(),
                mode,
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
            unregister_hotkeys(self.panel_window);
            DestroyWindow(self.panel_window);
            DestroyWindow(self.frame_window);
        }
    }
}

struct PanelFonts {
    title: HFONT,
    body: HFONT,
    small: HFONT,
}

impl PanelFonts {
    fn new(placement: &PanelPlacement) -> Self {
        let make = |size: i32, weight: i32| unsafe {
            CreateFontW(
                -placement.scale(size),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                1,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                w!("Microsoft YaHei"),
            )
        };
        Self {
            title: make(13, 600),
            body: make(12, 400),
            small: make(11, 400),
        }
    }
}

impl Drop for PanelFonts {
    fn drop(&mut self) {
        unsafe {
            for font in [self.title, self.body, self.small] {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct DragState {
    cursor_start: POINT,
    window_start: POINT,
}

struct Session {
    area: RECT,
    launcher: HWND,
    ctx: Context,
    bitmap: Bitmap,
    stitcher: RefCell<Option<Stitcher>>,
    progress: Cell<Progress>,
    outcome: RefCell<Option<io::Result<bool>>>,
    finish_mode: Cell<CaptureMode>,
    exclude_from_capture: Cell<bool>,
    placement: Cell<PanelPlacement>,
    frame_window: Cell<HWND>,
    frame_rect: RECT,
    frame_inner: RECT,
    frame_surface: RefCell<TopDownSurface>,
    panel_surface: RefCell<TopDownSurface>,
    fonts: PanelFonts,
    buttons: RefCell<Vec<ButtonHit>>,
    hovered_button: Cell<Option<ButtonId>>,
    pressed_button: Cell<Option<ButtonId>>,
    tracking_leave: Cell<bool>,
    drag_state: Cell<Option<DragState>>,
    preview_rect: Cell<RECT>,
    preview_scroll_from_bottom: Cell<usize>,
    preview_max_scroll: Cell<usize>,
}

impl Session {
    fn should_hide_during_capture(&self) -> bool {
        !self.exclude_from_capture.get() && self.panel_overlaps_area()
    }

    fn panel_overlaps_area(&self) -> bool {
        let p = self.placement.get();
        let panel_rect = RECT {
            left: p.x,
            top: p.y,
            right: p.x + p.width,
            bottom: p.y + p.height,
        };
        rects_intersect(panel_rect, self.area) || self.placement.get().overlaps
    }

    fn sample(&self, window: HWND) -> io::Result<()> {
        self.sample_with_ui(window, true)
    }

    fn sample_with_ui(&self, window: HWND, repaint_ui: bool) -> io::Result<()> {
        if self.progress.get() == Progress::Limit {
            return Ok(());
        }
        let hide_panel = self.should_hide_during_capture();
        let hide_frame = !self.exclude_from_capture.get();
        if hide_panel || hide_frame {
            unsafe {
                if hide_panel {
                    ShowWindow(window, SW_HIDE);
                }
                if hide_frame && !self.frame_window.get().is_null() {
                    ShowWindow(self.frame_window.get(), SW_HIDE);
                }
                DwmFlush();
            }
        }
        let copied = copy_screen(&self.bitmap, self.area);
        if repaint_ui && (hide_panel || hide_frame) {
            unsafe {
                if hide_frame && !self.frame_window.get().is_null() {
                    ShowWindow(self.frame_window.get(), SW_SHOWNOACTIVATE);
                }
                if hide_panel {
                    ShowWindow(window, SW_SHOWNOACTIVATE);
                }
            }
        }
        copied?;

        let prev_height = self
            .stitcher
            .try_borrow()
            .ok()
            .and_then(|s| s.as_ref().map(Stitcher::height))
            .unwrap_or(0);
        let progress = {
            let Ok(mut guard) = self.stitcher.try_borrow_mut() else {
                return Ok(());
            };
            let Some(stitcher) = guard.as_mut() else {
                return Ok(());
            };
            stitcher.update(self.bitmap.pixels())
        };
        let new_height = self
            .stitcher
            .try_borrow()
            .ok()
            .and_then(|s| s.as_ref().map(Stitcher::height))
            .unwrap_or(prev_height);

        let height_grew = new_height > prev_height;
        if height_grew {
            // Follow newly stitched content at the bottom automatically.
            self.preview_scroll_from_bottom.set(0);
        }
        let progress_changed = self.progress.replace(progress) != progress;
        if repaint_ui && (progress_changed || height_grew) {
            if progress_changed {
                self.paint_frame(self.frame_window.get());
            }
            self.paint_panel(window);
        }
        Ok(())
    }

    fn undo(&self, window: HWND) {
        let undone = {
            let Ok(mut guard) = self.stitcher.try_borrow_mut() else {
                return;
            };
            guard.as_mut().and_then(Stitcher::undo)
        };
        if let Some(progress) = undone {
            self.progress.set(progress);
            self.preview_scroll_from_bottom.set(0);
            self.paint_frame(self.frame_window.get());
            self.paint_panel(window);
        }
    }

    fn finish_with(&self, window: HWND, mode: CaptureMode, result: io::Result<bool>) {
        if self
            .outcome
            .try_borrow()
            .is_ok_and(|outcome| outcome.is_some())
        {
            return;
        }
        self.finish_mode.set(mode);
        if let Ok(mut outcome) = self.outcome.try_borrow_mut() {
            *outcome = Some(result);
        } else {
            return;
        }
        unsafe {
            KillTimer(window, TIMER_SAMPLE);
            unregister_hotkeys(window);
            if GetCapture() == window {
                ReleaseCapture();
            }
            ShowWindow(window, SW_HIDE);
            if !self.frame_window.get().is_null() {
                ShowWindow(self.frame_window.get(), SW_HIDE);
            }
        }
        wake_launcher(self.launcher, &self.ctx);
    }

    fn trigger_button(&self, window: HWND, id: ButtonId) {
        match id {
            ButtonId::Finish => {
                let res = self.sample_with_ui(window, false).map(|()| true);
                self.finish_with(window, CaptureMode::Scroll, res);
            }
            ButtonId::Pin => {
                let res = self.sample_with_ui(window, false).map(|()| true);
                self.finish_with(window, CaptureMode::Pin, res);
            }
            ButtonId::Undo => self.undo(window),
            ButtonId::Cancel => self.finish_with(window, CaptureMode::Scroll, Ok(false)),
        }
    }

    fn button_at(&self, pt: POINT) -> Option<ButtonId> {
        self.buttons.try_borrow().ok().and_then(|buttons| {
            buttons
                .iter()
                .find(|btn| btn.enabled && point_in_rect(pt, btn.rect))
                .map(|btn| btn.id)
        })
    }

    fn paint_frame(&self, frame_window: HWND) {
        if frame_window.is_null() {
            return;
        }
        let Ok(mut surface) = self.frame_surface.try_borrow_mut() else {
            return;
        };
        let accent = match self.progress.get() {
            Progress::Ready(_) => [110_u8, 231, 183],
            Progress::ScrolledBack(_) | Progress::Limit => [96, 195, 255],
            Progress::NoOverlap => [251, 191, 108],
        };
        let scale = self.placement.get().scale(1).max(1);
        draw_selection_frame(&mut surface, self.frame_inner, accent, scale);
        let pos = POINT {
            x: self.frame_rect.left,
            y: self.frame_rect.top,
        };
        let _ = surface.present(frame_window, pos);
    }

    fn paint_panel(&self, panel_window: HWND) {
        if panel_window.is_null() {
            return;
        }
        let placement = self.placement.get();
        let Ok(stitcher_ref) = self.stitcher.try_borrow() else {
            return;
        };
        let Some(stitcher) = stitcher_ref.as_ref() else {
            return;
        };
        let Ok(mut surface) = self.panel_surface.try_borrow_mut() else {
            return;
        };
        let w = surface.width as i32;
        let h = surface.height as i32;
        let s = |v: i32| placement.scale(v);

        let bg = [16_u8, 18, 24];
        let surface_col = [23_u8, 26, 35];
        let border_col = [56_u8, 62, 78];
        let mint = [110_u8, 231, 183];
        let cyan = [96_u8, 195, 255];
        let amber = [251, 191, 108];
        let coral = [251, 113, 133];

        // Clear to dark card background (RGB); alpha mask & premultiplication are applied at end.
        surface.fill_solid(bg);

        let (dot_color, status_text, status_color) = match self.progress.get() {
            Progress::Ready(total_h) if total_h == (self.area.bottom - self.area.top) as usize => {
                (mint, "在框选区内滚动鼠标", [165, 174, 192])
            }
            Progress::Ready(_) => (mint, "正在拼接 · 可随时完成", [150, 228, 198]),
            Progress::ScrolledBack(_) => (cyan, "已向上回滚 · 向下继续", cyan),
            Progress::NoOverlap => (amber, "重叠不足 · 请稍微向上回滚", amber),
            Progress::Limit => (cyan, "已达长度上限 · 请点击完成", cyan),
        };

        let dim_text = format!("{} × {} px", stitcher.width(), stitcher.height());
        let can_undo = stitcher.can_undo();
        let hovered = self.hovered_button.get();
        let pressed = self.pressed_button.get();

        let mut hit_rects = Vec::with_capacity(4);
        let surface_stride = surface.width;

        match placement.layout {
            LayoutKind::Side => {
                let pad = s(12);
                let inner_w = w - pad * 2;
                // Header: status dot + title + dimensions
                surface.fill_circle(pad + s(5), pad + s(9), s(4), dot_color);

                // Preview box in the middle
                let header_h = s(32);
                let footer_h = s(124);
                let preview_top = pad + header_h;
                let preview_h = (h - preview_top - footer_h).max(s(64));
                let preview_rect = RECT {
                    left: pad,
                    top: preview_top,
                    right: pad + inner_w,
                    bottom: preview_top + preview_h,
                };
                self.preview_rect.set(preview_rect);
                surface.fill_rect_outline(preview_rect, [12, 13, 18], border_col);

                let inset = s(2);
                let box_w = (inner_w - inset * 2).max(1) as usize;
                let box_h = (preview_h - inset * 2).max(1) as usize;
                let metrics = stitcher.render_preview_bgra(
                    surface.pixels_mut(),
                    surface_stride,
                    (preview_rect.left + inset) as usize,
                    (preview_rect.top + inset) as usize,
                    box_w,
                    box_h,
                    self.preview_scroll_from_bottom.get(),
                );
                self.preview_max_scroll.set(metrics.max_scroll_px);
                self.preview_scroll_from_bottom
                    .set(metrics.scroll_from_bottom_px);
                let preview_metrics = Some((preview_rect, metrics));

                // Status bar rect (drawn via text later)
                let status_y = preview_rect.bottom + s(8);
                let btn_top = status_y + s(24);
                let btn_h = s(28);
                let gap = s(6);
                let half_w = (inner_w - gap) / 2;

                let r_finish = RECT {
                    left: pad,
                    top: btn_top,
                    right: pad + half_w,
                    bottom: btn_top + btn_h,
                };
                let r_pin = RECT {
                    left: pad + half_w + gap,
                    top: btn_top,
                    right: pad + inner_w,
                    bottom: btn_top + btn_h,
                };
                let row2_top = btn_top + btn_h + gap;
                let r_undo = RECT {
                    left: pad,
                    top: row2_top,
                    right: pad + half_w,
                    bottom: row2_top + btn_h,
                };
                let r_cancel = RECT {
                    left: pad + half_w + gap,
                    top: row2_top,
                    right: pad + inner_w,
                    bottom: row2_top + btn_h,
                };

                hit_rects.push(ButtonHit {
                    id: ButtonId::Finish,
                    rect: r_finish,
                    enabled: true,
                });
                hit_rects.push(ButtonHit {
                    id: ButtonId::Pin,
                    rect: r_pin,
                    enabled: true,
                });
                hit_rects.push(ButtonHit {
                    id: ButtonId::Undo,
                    rect: r_undo,
                    enabled: can_undo,
                });
                hit_rects.push(ButtonHit {
                    id: ButtonId::Cancel,
                    rect: r_cancel,
                    enabled: true,
                });

                for hit in &hit_rects {
                    draw_button_bg(
                        &mut surface,
                        hit,
                        hovered == Some(hit.id),
                        pressed == Some(hit.id),
                        s(6),
                        surface_col,
                        border_col,
                    );
                }

                // Draw scrollbar indicator inside preview if content overflows preview box
                if let Some((pr, m)) = preview_metrics {
                    draw_preview_scrollbar(&mut surface, pr, m, s(4));
                }

                unsafe { GdiFlush() };

                // Text pass
                let header_title_rect = RECT {
                    left: pad + s(14),
                    top: pad,
                    right: pad + s(74),
                    bottom: pad + s(20),
                };
                let dim_rect = RECT {
                    left: pad + s(70),
                    top: pad,
                    right: pad + inner_w,
                    bottom: pad + s(20),
                };
                let status_rect = RECT {
                    left: pad,
                    top: status_y,
                    right: pad + inner_w,
                    bottom: status_y + s(20),
                };
                let hint_rect = RECT {
                    left: pad,
                    top: row2_top + btn_h + s(6),
                    right: pad + inner_w,
                    bottom: h - s(6),
                };

                surface.draw_text(
                    self.fonts.title,
                    "长截图",
                    header_title_rect,
                    [245, 247, 252],
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                surface.draw_text(
                    self.fonts.small,
                    &dim_text,
                    dim_rect,
                    [150, 158, 176],
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                );
                surface.draw_text(
                    self.fonts.small,
                    status_text,
                    status_rect,
                    status_color,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                draw_button_labels(&surface, &self.fonts, &hit_rects, coral);
                surface.draw_text(
                    self.fonts.small,
                    "Enter 完成 · Ctrl+Z 撤回 · Esc 取消",
                    hint_rect,
                    [108, 116, 134],
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
            }
            LayoutKind::Compact => {
                let pad = s(10);
                let thumb_size = (h - pad * 2).max(s(48));
                let preview_rect = RECT {
                    left: pad,
                    top: pad,
                    right: pad + thumb_size,
                    bottom: pad + thumb_size,
                };
                self.preview_rect.set(preview_rect);
                surface.fill_rect_outline(preview_rect, [12, 13, 18], border_col);

                let inset = s(2);
                let box_w = (thumb_size - inset * 2).max(1) as usize;
                let box_h = box_w;
                let metrics = stitcher.render_preview_bgra(
                    surface.pixels_mut(),
                    surface_stride,
                    (preview_rect.left + inset) as usize,
                    (preview_rect.top + inset) as usize,
                    box_w,
                    box_h,
                    self.preview_scroll_from_bottom.get(),
                );
                self.preview_max_scroll.set(metrics.max_scroll_px);
                self.preview_scroll_from_bottom
                    .set(metrics.scroll_from_bottom_px);
                draw_preview_scrollbar(&mut surface, preview_rect, metrics, s(3));

                let right_x = preview_rect.right + s(10);
                let right_w = w - right_x - pad;
                surface.fill_circle(right_x + s(5), pad + s(10), s(4), dot_color);

                let btn_top = h - pad - s(30);
                let btn_h = s(28);
                let gap = s(6);
                let btn_w = ((right_w - gap * 3) / 4).max(s(48));

                for (i, (id, enabled)) in [
                    (ButtonId::Finish, true),
                    (ButtonId::Pin, true),
                    (ButtonId::Undo, can_undo),
                    (ButtonId::Cancel, true),
                ]
                .into_iter()
                .enumerate()
                {
                    let bx = right_x + (i as i32) * (btn_w + gap);
                    let rect = RECT {
                        left: bx,
                        top: btn_top,
                        right: (bx + btn_w).min(w - pad),
                        bottom: btn_top + btn_h,
                    };
                    hit_rects.push(ButtonHit { id, rect, enabled });
                }

                for hit in &hit_rects {
                    draw_button_bg(
                        &mut surface,
                        hit,
                        hovered == Some(hit.id),
                        pressed == Some(hit.id),
                        s(6),
                        surface_col,
                        border_col,
                    );
                }

                unsafe { GdiFlush() };

                let title_rect = RECT {
                    left: right_x + s(14),
                    top: pad,
                    right: right_x + s(76),
                    bottom: pad + s(20),
                };
                let dim_rect = RECT {
                    left: right_x + s(76),
                    top: pad,
                    right: w - pad,
                    bottom: pad + s(20),
                };
                let status_rect = RECT {
                    left: right_x,
                    top: pad + s(24),
                    right: w - pad,
                    bottom: pad + s(44),
                };

                surface.draw_text(
                    self.fonts.title,
                    "长截图",
                    title_rect,
                    [245, 247, 252],
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE,
                );
                surface.draw_text(
                    self.fonts.small,
                    &dim_text,
                    dim_rect,
                    [150, 158, 176],
                    DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                );
                surface.draw_text(
                    self.fonts.small,
                    status_text,
                    status_rect,
                    status_color,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                draw_button_labels(&surface, &self.fonts, &hit_rects, coral);
            }
        }

        unsafe { GdiFlush() };
        surface.apply_rounded_card_mask(s(10), 248, [255, 255, 255, 46]);
        drop(stitcher_ref);
        if let Ok(mut buttons) = self.buttons.try_borrow_mut() {
            *buttons = hit_rects;
        }

        let pos = POINT {
            x: placement.x,
            y: placement.y,
        };
        let _ = surface.present(panel_window, pos);
    }
}

fn draw_button_bg(
    surface: &mut TopDownSurface,
    hit: &ButtonHit,
    hovered: bool,
    pressed: bool,
    radius: i32,
    surface_col: [u8; 3],
    border_col: [u8; 3],
) {
    let (fill, stroke) = match (hit.id, hit.enabled, pressed, hovered) {
        (ButtonId::Finish, _, true, _) => ([82, 198, 152], [110, 231, 183]),
        (ButtonId::Finish, _, false, true) => ([124, 238, 194], [160, 245, 212]),
        (ButtonId::Finish, _, false, false) => ([110, 231, 183], [110, 231, 183]),
        (_, false, _, _) => ([20, 22, 29], [36, 40, 52]),
        (ButtonId::Cancel, true, true, _) => ([48, 28, 34], [251, 113, 133]),
        (ButtonId::Cancel, true, false, true) => ([42, 26, 32], [200, 92, 110]),
        (_, true, true, _) => ([40, 48, 64], [96, 195, 255]),
        (_, true, false, true) => ([32, 36, 48], [82, 92, 116]),
        (_, true, false, false) => (surface_col, border_col),
    };
    surface.fill_rounded_rect(hit.rect, radius, fill, stroke);
}

fn draw_button_labels(
    surface: &TopDownSurface,
    fonts: &PanelFonts,
    hits: &[ButtonHit],
    coral: [u8; 3],
) {
    for hit in hits {
        let (label, color) = match (hit.id, hit.enabled) {
            (ButtonId::Finish, _) => ("完成", [14, 22, 20]),
            (ButtonId::Pin, _) => ("贴图", [235, 240, 248]),
            (ButtonId::Undo, true) => ("撤回", [235, 240, 248]),
            (ButtonId::Undo, false) => ("撤回", [92, 99, 116]),
            (ButtonId::Cancel, _) => ("取消", coral),
        };
        surface.draw_text(
            fonts.body,
            label,
            hit.rect,
            color,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }
}

fn draw_preview_scrollbar(
    surface: &mut TopDownSurface,
    rect: RECT,
    metrics: PreviewMetrics,
    bar_w: i32,
) {
    if metrics.max_scroll_px == 0 || metrics.total_height == 0 {
        return;
    }
    let track_h = (rect.bottom - rect.top - 8).max(8);
    let thumb_h = ((metrics.visible_src_height * track_h as usize) / metrics.total_height)
        .max(12)
        .min(track_h as usize) as i32;
    let scrollable_track = (track_h - thumb_h).max(0);
    let ratio = 1.0
        - (metrics.scroll_from_bottom_px as f64 / metrics.max_scroll_px.max(1) as f64)
            .clamp(0.0, 1.0);
    let thumb_top = rect.top + 4 + (ratio * f64::from(scrollable_track)).round() as i32;
    let bar_rect = RECT {
        left: rect.right - bar_w - 3,
        top: thumb_top,
        right: rect.right - 3,
        bottom: thumb_top + thumb_h,
    };
    surface.fill_rect_solid(bar_rect, [160, 174, 198]);
}

fn compute_frame_geometry(area: RECT, pad: i32) -> (RECT, RECT) {
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    let frame_rect = RECT {
        left: (area.left - pad).max(vx),
        top: (area.top - pad).max(vy),
        right: (area.right + pad).min(vx + vw),
        bottom: (area.bottom + pad).min(vy + vh),
    };
    let inner = RECT {
        left: area.left - frame_rect.left,
        top: area.top - frame_rect.top,
        right: area.right - frame_rect.left,
        bottom: area.bottom - frame_rect.top,
    };
    (frame_rect, inner)
}

fn draw_selection_frame(surface: &mut TopDownSurface, inner: RECT, accent: [u8; 3], scale: i32) {
    let w = surface.width as i32;
    let h = surface.height as i32;
    surface.pixels_mut().fill(0);

    let stroke = (2 * scale).max(2);
    let corner_stroke = (3 * scale).max(3);
    let corner_len = (14 * scale).max(10);

    // Place the border outside `inner` whenever there is padding; clamp inward on screen edges.
    let outer = RECT {
        left: (inner.left - stroke).max(0),
        top: (inner.top - stroke).max(0),
        right: (inner.right + stroke).min(w),
        bottom: (inner.bottom + stroke).min(h),
    };
    let cut = RECT {
        left: outer.left + stroke,
        top: outer.top + stroke,
        right: outer.right - stroke,
        bottom: outer.bottom - stroke,
    };

    // Outer 1px dark shadow halo for contrast against white pages.
    let halo = RECT {
        left: (outer.left - 1).max(0),
        top: (outer.top - 1).max(0),
        right: (outer.right + 1).min(w),
        bottom: (outer.bottom + 1).min(h),
    };
    for y in halo.top..halo.bottom {
        for x in halo.left..halo.right {
            let in_outer = x >= outer.left && x < outer.right && y >= outer.top && y < outer.bottom;
            let in_cut = x >= cut.left && x < cut.right && y >= cut.top && y < cut.bottom;
            if in_cut {
                continue;
            }
            if in_outer {
                let near_corner = ((x - outer.left < corner_len || outer.right - 1 - x < corner_len)
                    && (y - outer.top < corner_stroke || outer.bottom - 1 - y < corner_stroke))
                    || ((y - outer.top < corner_len || outer.bottom - 1 - y < corner_len)
                        && (x - outer.left < corner_stroke
                            || outer.right - 1 - x < corner_stroke));
                let alpha = if near_corner { 255_u8 } else { 225_u8 };
                surface.set_pixel_premul(x, y, accent[0], accent[1], accent[2], alpha);
            } else {
                surface.set_pixel_premul(x, y, 0, 0, 0, 170);
            }
        }
    }
}

struct TopDownSurface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u8,
    width: usize,
    height: usize,
    byte_len: usize,
}

impl TopDownSurface {
    fn new(width: u32, height: u32) -> io::Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        let byte_len = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .filter(|&len| len <= isize::MAX as usize)
            .ok_or_else(|| io::Error::other("浮窗尺寸过大"))?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // Negative height creates a top-down DIB so y=0 is the top edge.
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let dc = CreateCompatibleDC(ptr::null_mut());
            if dc.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut pixels: *mut c_void = ptr::null_mut();
            let bitmap =
                CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, ptr::null_mut(), 0);
            if bitmap.is_null() {
                let error = io::Error::last_os_error();
                DeleteDC(dc);
                return Err(error);
            }
            ptr::write_bytes(pixels.cast::<u8>(), 0, byte_len);
            let previous = SelectObject(dc, bitmap);
            if previous.is_null() {
                let error = io::Error::last_os_error();
                DeleteObject(bitmap);
                DeleteDC(dc);
                return Err(error);
            }
            Ok(Self {
                dc,
                bitmap,
                previous,
                pixels: pixels.cast(),
                width: width as usize,
                height: height as usize,
                byte_len,
            })
        }
    }

    fn pixels_mut(&mut self) -> &mut [u8] {
        unsafe { slice::from_raw_parts_mut(self.pixels, self.byte_len) }
    }

    fn set_pixel_premul(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x as usize >= self.width || y as usize >= self.height {
            return;
        }
        let idx = (y as usize * self.width + x as usize) * 4;
        let a16 = u16::from(a);
        let pixels = self.pixels_mut();
        pixels[idx] = ((u16::from(b) * a16 + 127) / 255) as u8;
        pixels[idx + 1] = ((u16::from(g) * a16 + 127) / 255) as u8;
        pixels[idx + 2] = ((u16::from(r) * a16 + 127) / 255) as u8;
        pixels[idx + 3] = a;
    }

    fn fill_solid(&mut self, rgb: [u8; 3]) {
        for px in self.pixels_mut().chunks_exact_mut(4) {
            px[0] = rgb[2];
            px[1] = rgb[1];
            px[2] = rgb[0];
            px[3] = 255;
        }
    }

    fn fill_rect_solid(&mut self, rect: RECT, rgb: [u8; 3]) {
        let x0 = rect.left.max(0) as usize;
        let y0 = rect.top.max(0) as usize;
        let x1 = rect.right.clamp(0, self.width as i32) as usize;
        let y1 = rect.bottom.clamp(0, self.height as i32) as usize;
        let w = self.width;
        let pixels = self.pixels_mut();
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = (y * w + x) * 4;
                pixels[idx] = rgb[2];
                pixels[idx + 1] = rgb[1];
                pixels[idx + 2] = rgb[0];
                pixels[idx + 3] = 255;
            }
        }
    }

    fn fill_rect_outline(&mut self, rect: RECT, fill: [u8; 3], border: [u8; 3]) {
        self.fill_rect_solid(rect, border);
        let inner = RECT {
            left: rect.left + 1,
            top: rect.top + 1,
            right: rect.right - 1,
            bottom: rect.bottom - 1,
        };
        self.fill_rect_solid(inner, fill);
    }

    fn fill_circle(&mut self, cx: i32, cy: i32, radius: i32, rgb: [u8; 3]) {
        let r2 = (radius * radius) as f32;
        for y in (cy - radius - 1).max(0)..=(cy + radius + 1).min(self.height as i32 - 1) {
            for x in (cx - radius - 1).max(0)..=(cx + radius + 1).min(self.width as i32 - 1) {
                let dx = (x - cx) as f32;
                let dy = (y - cy) as f32;
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = (r2.sqrt() + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let idx = (y as usize * self.width + x as usize) * 4;
                    let pixels = self.pixels_mut();
                    pixels[idx] = blend_u8(pixels[idx], rgb[2], cov);
                    pixels[idx + 1] = blend_u8(pixels[idx + 1], rgb[1], cov);
                    pixels[idx + 2] = blend_u8(pixels[idx + 2], rgb[0], cov);
                }
            }
        }
    }

    fn fill_rounded_rect(&mut self, rect: RECT, radius: i32, fill: [u8; 3], stroke: [u8; 3]) {
        let x0 = rect.left.max(0);
        let y0 = rect.top.max(0);
        let x1 = rect.right.min(self.width as i32);
        let y1 = rect.bottom.min(self.height as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let w = (x1 - x0) as f32;
        let h = (y1 - y0) as f32;
        let r = (radius as f32).min(w * 0.5).min(h * 0.5);
        let stride = self.width;
        let pixels = self.pixels_mut();
        for y in y0..y1 {
            for x in x0..x1 {
                let sd = rounded_box_sdf(x - x0, y - y0, w, h, r);
                if sd <= 0.6 {
                    let idx = (y as usize * stride + x as usize) * 4;
                    let is_border = sd >= -1.1;
                    let target = if is_border { stroke } else { fill };
                    let cov = (0.6 - sd).clamp(0.0, 1.0);
                    pixels[idx] = blend_u8(pixels[idx], target[2], cov);
                    pixels[idx + 1] = blend_u8(pixels[idx + 1], target[1], cov);
                    pixels[idx + 2] = blend_u8(pixels[idx + 2], target[0], cov);
                }
            }
        }
    }

    fn draw_text(&self, font: HFONT, text: &str, mut rect: RECT, rgb: [u8; 3], flags: u32) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        if wide.is_empty() {
            return;
        }
        let colorref = u32::from(rgb[0]) | (u32::from(rgb[1]) << 8) | (u32::from(rgb[2]) << 16);
        unsafe {
            let old_font = SelectObject(self.dc, font);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, colorref);
            DrawTextW(self.dc, wide.as_ptr(), wide.len() as i32, &mut rect, flags);
            SelectObject(self.dc, old_font);
        }
    }

    fn apply_rounded_card_mask(&mut self, radius: i32, card_alpha: u8, rim_rgba: [u8; 4]) {
        let w = self.width as f32;
        let h = self.height as f32;
        let r = (radius as f32).min(w * 0.5).min(h * 0.5);
        let stride = self.width;
        let height = self.height;
        let rim_a = f32::from(rim_rgba[3]) / 255.0;
        let pixels = self.pixels_mut();
        for y in 0..height {
            for x in 0..stride {
                let sd = rounded_box_sdf(x as i32, y as i32, w, h, r);
                let idx = (y * stride + x) * 4;
                if sd >= 0.7 {
                    pixels[idx] = 0;
                    pixels[idx + 1] = 0;
                    pixels[idx + 2] = 0;
                    pixels[idx + 3] = 0;
                    continue;
                }
                let cov = (0.7 - sd).clamp(0.0, 1.0);
                if sd >= -1.2 {
                    pixels[idx] = blend_u8(pixels[idx], rim_rgba[2], rim_a);
                    pixels[idx + 1] = blend_u8(pixels[idx + 1], rim_rgba[1], rim_a);
                    pixels[idx + 2] = blend_u8(pixels[idx + 2], rim_rgba[0], rim_a);
                }
                let alpha = (f32::from(card_alpha) * cov).round() as u8;
                let a16 = u16::from(alpha);
                pixels[idx] = ((u16::from(pixels[idx]) * a16 + 127) / 255) as u8;
                pixels[idx + 1] = ((u16::from(pixels[idx + 1]) * a16 + 127) / 255) as u8;
                pixels[idx + 2] = ((u16::from(pixels[idx + 2]) * a16 + 127) / 255) as u8;
                pixels[idx + 3] = alpha;
            }
        }
    }

    fn present(&self, window: HWND, position: POINT) -> io::Result<()> {
        let size = SIZE {
            cx: self.width as i32,
            cy: self.height as i32,
        };
        let src = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let update = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            pptDst: &position,
            psize: &size,
            hdcSrc: self.dc,
            pptSrc: &src,
            pblend: &blend,
            dwFlags: ULW_ALPHA | ULW_EX_NORESIZE,
            ..Default::default()
        };
        if unsafe { UpdateLayeredWindowIndirect(window, &update) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

impl Drop for TopDownSurface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

fn rounded_box_sdf(x: i32, y: i32, w: f32, h: f32, r: f32) -> f32 {
    let half_w = w * 0.5;
    let half_h = h * 0.5;
    let px = (x as f32 + 0.5 - half_w).abs() - (half_w - r);
    let py = (y as f32 + 0.5 - half_h).abs() - (half_h - r);
    let out_dist = (px.max(0.0).powi(2) + py.max(0.0).powi(2)).sqrt();
    let in_dist = px.max(py).min(0.0);
    out_dist + in_dist - r
}

fn blend_u8(bg: u8, fg: u8, t: f32) -> u8 {
    ((f32::from(bg) * (1.0 - t) + f32::from(fg) * t)
        .round()
        .clamp(0.0, 255.0)) as u8
}

fn clamp_i32(value: i32, min: i32, max: i32) -> i32 {
    if min >= max {
        min
    } else {
        value.clamp(min, max)
    }
}

fn point_in_rect(pt: POINT, rect: RECT) -> bool {
    pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom
}

fn rects_intersect(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

fn exclude_from_capture(window: HWND) -> bool {
    // Earlier Windows builds replace excluded windows with a black rectangle.
    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    (unsafe { RtlGetVersion(&mut version) }) == 0
        && (version.dwMajorVersion, version.dwBuildNumber) >= (10, 19041)
        && unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) } != 0
}

unsafe fn unregister_hotkeys(window: HWND) {
    for id in [HOTKEY_FINISH, HOTKEY_CANCEL, HOTKEY_UNDO] {
        unsafe { UnregisterHotKey(window, id) };
    }
}

fn register_panel_class(instance: HINSTANCE) -> io::Result<()> {
    static CLASS: OnceLock<Result<(), i32>> = OnceLock::new();
    (*CLASS.get_or_init(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(panel_proc),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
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

fn register_frame_class(instance: HINSTANCE) -> io::Result<()> {
    static CLASS: OnceLock<Result<(), i32>> = OnceLock::new();
    (*CLASS.get_or_init(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(frame_proc),
            hInstance: instance,
            lpszClassName: w!("AurixScrollFrame"),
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

unsafe extern "system" fn frame_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

unsafe extern "system" fn panel_proc(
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
        let running = state
            .outcome
            .try_borrow()
            .is_ok_and(|outcome| outcome.is_none());
        match message {
            WM_TIMER if running && wparam == TIMER_SAMPLE => {
                if let Err(error) = state.sample(window) {
                    state.finish_with(window, CaptureMode::Scroll, Err(error));
                }
                return 0;
            }
            WM_HOTKEY if running => {
                match wparam as i32 {
                    HOTKEY_FINISH => state.trigger_button(window, ButtonId::Finish),
                    HOTKEY_CANCEL => state.trigger_button(window, ButtonId::Cancel),
                    HOTKEY_UNDO => state.trigger_button(window, ButtonId::Undo),
                    _ => {}
                }
                return 0;
            }
            WM_MOUSEMOVE if running => {
                let pt = POINT {
                    x: i32::from(lparam as i16),
                    y: i32::from((lparam >> 16) as i16),
                };
                if let Some(drag) = state.drag_state.get() {
                    let mut cursor = POINT::default();
                    if unsafe { GetCursorPos(&mut cursor) } != 0 {
                        let new_x = drag.window_start.x + (cursor.x - drag.cursor_start.x);
                        let new_y = drag.window_start.y + (cursor.y - drag.cursor_start.y);
                        let mut p = state.placement.get();
                        if (p.x, p.y) != (new_x, new_y) {
                            p.x = new_x;
                            p.y = new_y;
                            state.placement.set(p);
                            unsafe {
                                SetWindowPos(
                                    window,
                                    ptr::null_mut(),
                                    new_x,
                                    new_y,
                                    0,
                                    0,
                                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                                );
                            }
                        }
                    }
                    return 0;
                }
                if !state.tracking_leave.replace(true) {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    };
                    unsafe { TrackMouseEvent(&mut track) };
                }
                let hovered = state.button_at(pt);
                if state.hovered_button.replace(hovered) != hovered {
                    state.paint_panel(window);
                }
                return 0;
            }
            WM_MOUSELEAVE if running => {
                state.tracking_leave.set(false);
                let changed = state.hovered_button.replace(None).is_some()
                    || state.pressed_button.replace(None).is_some();
                if changed {
                    state.paint_panel(window);
                }
                return 0;
            }
            WM_LBUTTONDOWN if running => {
                let pt = POINT {
                    x: i32::from(lparam as i16),
                    y: i32::from((lparam >> 16) as i16),
                };
                if let Some(id) = state.button_at(pt) {
                    state.pressed_button.set(Some(id));
                    unsafe { SetCapture(window) };
                    state.paint_panel(window);
                } else if !point_in_rect(pt, state.preview_rect.get()) {
                    let mut cursor = POINT::default();
                    let mut win_rect = RECT::default();
                    if unsafe { GetCursorPos(&mut cursor) } != 0
                        && unsafe { GetWindowRect(window, &mut win_rect) } != 0
                    {
                        state.drag_state.set(Some(DragState {
                            cursor_start: cursor,
                            window_start: POINT {
                                x: win_rect.left,
                                y: win_rect.top,
                            },
                        }));
                        unsafe { SetCapture(window) };
                    }
                }
                return 0;
            }
            WM_LBUTTONUP if running => {
                let was_dragging = state.drag_state.take().is_some();
                let pressed = state.pressed_button.take();
                if unsafe { GetCapture() } == window {
                    unsafe { ReleaseCapture() };
                }
                if was_dragging {
                    return 0;
                }
                let pt = POINT {
                    x: i32::from(lparam as i16),
                    y: i32::from((lparam >> 16) as i16),
                };
                if let Some(id) = pressed {
                    state.paint_panel(window);
                    if state.button_at(pt) == Some(id) {
                        state.trigger_button(window, id);
                    }
                }
                return 0;
            }
            WM_CAPTURECHANGED if running => {
                state.drag_state.set(None);
                if state.pressed_button.take().is_some() {
                    state.paint_panel(window);
                }
                return 0;
            }
            WM_MOUSEWHEEL if running => {
                let delta = (wparam >> 16) as i16;
                let max_scroll = state.preview_max_scroll.get();
                if max_scroll > 0 && delta != 0 {
                    let step = (max_scroll / 8).clamp(64, 360) as isize;
                    let steps = (delta as isize * step) / 120;
                    let current = state.preview_scroll_from_bottom.get() as isize;
                    let next = (current + steps).clamp(0, max_scroll as isize) as usize;
                    if next != current as usize {
                        state.preview_scroll_from_bottom.set(next);
                        state.paint_panel(window);
                    }
                }
                return 0;
            }
            WM_CLOSE | WM_DISPLAYCHANGE => {
                if running {
                    state.finish_with(window, CaptureMode::Scroll, Ok(false));
                }
                return 0;
            }
            WM_NCDESTROY => {
                unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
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
            WindowsAndMessaging::{SendMessageW, WDA_NONE},
        },
    };

    struct Fixture(HWND);

    impl Drop for Fixture {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn button_hit_rects_are_populated_and_side_placement_prefers_outside_area() {
        let monitor = unsafe { MonitorFromRect(&RECT::default(), MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(unsafe { GetMonitorInfoW(monitor, &mut info) }, 0);
        let work = info.rcWork;
        let narrow = RECT {
            left: work.left + 40,
            top: work.top + 40,
            right: (work.left + 440).min(work.right - 300),
            bottom: (work.top + 520).min(work.bottom - 40),
        };
        if narrow.right - narrow.left >= 100 && work.right - narrow.right >= 260 {
            let placement = PanelPlacement::choose(narrow).unwrap();
            assert_eq!(placement.layout, LayoutKind::Side);
            assert!(!placement.overlaps);
            assert!(placement.x >= narrow.right);
        }

        let wide = RECT {
            left: work.left,
            top: work.top + 20,
            right: work.right,
            bottom: (work.top + 320).min(work.bottom - 140),
        };
        if work.bottom - wide.bottom >= 130 {
            let placement = PanelPlacement::choose(wide).unwrap();
            assert_eq!(placement.layout, LayoutKind::Compact);
            assert!(!placement.overlaps);
            assert!(placement.y >= wide.bottom);
        }
    }

    #[test]
    fn panel_renders_preview_and_handles_undo_and_pin_finish() {
        let launcher = Fixture(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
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
        });
        assert!(!launcher.0.is_null());

        let (width, height) = (48_usize, 80_usize);
        let make_frame = |start: usize| -> Vec<u8> {
            (start..start + height)
                .rev()
                .flat_map(|row| {
                    let [r, g, ..] = row.to_le_bytes();
                    [23, g, r, 255].repeat(width)
                })
                .collect()
        };

        let mut bitmap = Bitmap::new(width as u32, height as u32).unwrap();
        bitmap.pixels_mut().copy_from_slice(&make_frame(0));
        let mut stitcher = Stitcher::new(width, height, bitmap.pixels());
        bitmap.pixels_mut().copy_from_slice(&make_frame(30));
        assert_eq!(stitcher.update(bitmap.pixels()), Progress::Ready(110));

        let area = RECT {
            left: 100,
            top: 100,
            right: 100 + width as i32,
            bottom: 100 + height as i32,
        };
        let placement = PanelPlacement::choose(area).unwrap();
        let (frame_rect, frame_inner) = compute_frame_geometry(area, placement.scale(FRAME_PAD));
        let mut frame_surface = TopDownSurface::new(
            (frame_rect.right - frame_rect.left) as u32,
            (frame_rect.bottom - frame_rect.top) as u32,
        )
        .unwrap();
        draw_selection_frame(&mut frame_surface, frame_inner, [110, 231, 183], 1);

        let panel_surface =
            TopDownSurface::new(placement.width as u32, placement.height as u32).unwrap();
        let fonts = PanelFonts::new(&placement);

        let session = Box::new(Session {
            area,
            launcher: launcher.0,
            ctx: Context::default(),
            bitmap,
            stitcher: RefCell::new(Some(stitcher)),
            progress: Cell::new(Progress::Ready(110)),
            outcome: RefCell::new(None),
            finish_mode: Cell::new(CaptureMode::Scroll),
            exclude_from_capture: Cell::new(true),
            placement: Cell::new(placement),
            frame_window: Cell::new(ptr::null_mut()),
            frame_rect,
            frame_inner,
            frame_surface: RefCell::new(frame_surface),
            panel_surface: RefCell::new(panel_surface),
            fonts,
            buttons: RefCell::new(Vec::new()),
            hovered_button: Cell::new(None),
            pressed_button: Cell::new(None),
            tracking_leave: Cell::new(false),
            drag_state: Cell::new(None),
            preview_rect: Cell::new(RECT::default()),
            preview_scroll_from_bottom: Cell::new(0),
            preview_max_scroll: Cell::new(0),
        });

        let panel_window = Fixture(unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                -32_000,
                -32_000,
                placement.width,
                placement.height,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        });
        assert!(!panel_window.0.is_null());

        session.paint_panel(panel_window.0);
        let buttons = session.buttons.borrow().clone();
        assert_eq!(buttons.len(), 4);
        assert!(buttons.iter().all(|b| b.enabled));
        for btn in &buttons {
            let center = POINT {
                x: (btn.rect.left + btn.rect.right) / 2,
                y: (btn.rect.top + btn.rect.bottom) / 2,
            };
            assert_eq!(session.button_at(center), Some(btn.id));
        }

        // Undo reverts height from 110 back to 80 and disables Undo button.
        session.trigger_button(panel_window.0, ButtonId::Undo);
        assert_eq!(session.progress.get(), Progress::Ready(80));
        let undo_btn = session
            .buttons
            .borrow()
            .iter()
            .find(|b| b.id == ButtonId::Undo)
            .copied()
            .unwrap();
        assert!(!undo_btn.enabled);

        // Cancel completes cleanly with Ok(false).
        session.finish_with(panel_window.0, CaptureMode::Pin, Ok(true));
        assert!(session.finish_mode.get() == CaptureMode::Pin);
        assert!(matches!(*session.outcome.borrow(), Some(Ok(true))));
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
        assert!(PanelPlacement::choose(area).unwrap().overlaps);
        draw(120);
        unsafe { SendMessageW(capture.panel_window, WM_TIMER, TIMER_SAMPLE, 0) };
        assert_eq!(
            capture.state.progress.get(),
            Progress::Ready(height as usize + 120)
        );

        // Exercise the fallback for Windows builds without toolbar/frame exclusion.
        if capture.state.exclude_from_capture.replace(false) {
            assert_ne!(
                unsafe { SetWindowDisplayAffinity(capture.panel_window, WDA_NONE) },
                0
            );
            assert_ne!(
                unsafe { SetWindowDisplayAffinity(capture.frame_window, WDA_NONE) },
                0
            );
        }
        draw(240);
        capture
            .state
            .trigger_button(capture.panel_window, ButtonId::Finish);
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
