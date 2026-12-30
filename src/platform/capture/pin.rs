use std::{
    cell::{Cell, RefCell},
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
            BeginPaint, BitBlt, DT_CENTER, DT_LEFT, DT_SINGLELINE, DT_VCENTER, EndPaint, GdiFlush,
            GetMonitorInfoW, HALFTONE, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
            MonitorFromPoint, PAINTSTRUCT, SRCCOPY, SetBrushOrgEx, SetStretchBltMode, StretchBlt,
            UpdateWindow,
        },
        System::SystemInformation::GetLocalTime,
        UI::{
            Controls::Dialogs::{
                CommDlgExtendedError, GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR,
                OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
            },
            Input::KeyboardAndMouse::{
                TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE,
            },
            WindowsAndMessaging::{
                CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GW_HWNDNEXT,
                GWL_EXSTYLE, GWLP_HINSTANCE, GWLP_USERDATA, GetClientRect, GetCursorPos,
                GetMessagePos, GetSystemMetrics, GetWindow, GetWindowLongPtrW, GetWindowRect,
                HTCAPTION, IDC_ARROW, IsWindowVisible, KillTimer, LWA_ALPHA, LoadCursorW,
                MB_ICONERROR, MB_OK, MessageBoxW, PostMessageW, RegisterClassW,
                SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
                SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow,
                SetLayeredWindowAttributes, SetTimer, SetWindowLongPtrW, SetWindowPos, ShowWindow,
                WA_INACTIVE, WM_ACTIVATE, WM_CLOSE, WM_CONTEXTMENU, WM_ERASEBKGND, WM_KEYDOWN,
                WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCREATE,
                WM_NCDESTROY, WM_NCLBUTTONDOWN, WM_PAINT, WM_RBUTTONUP, WM_TIMER,
                WM_WINDOWPOSCHANGED, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
                WS_EX_TRANSPARENT, WS_POPUP,
            },
        },
    },
    core::w,
};

use crate::ui::CaptureMode;

use super::{
    Bitmap, copy_image, save_image,
    surface::{
        self, TopDownSurface, UiFonts, clamp_i32, dpi_for_point, point_in_rect, scale_dpi,
        work_area_for_point,
    },
    wake_launcher,
};

const WM_MOUSELEAVE: u32 = 0x02A3;
const WM_PIN_MENU_ACTION: u32 = 0x8001;
const TIMER_HIDE_BADGE: usize = 1;
const BADGE_TIMEOUT_MS: u32 = 1100;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PinAction {
    Copy = 1,
    Save = 2,
    Close = 3,
    Ocr = 4,
    Translate = 5,
    PassThrough = 6,
}

impl PinAction {
    fn from_raw(value: usize) -> Option<Self> {
        match value {
            1 => Some(Self::Copy),
            2 => Some(Self::Save),
            3 => Some(Self::Close),
            4 => Some(Self::Ocr),
            5 => Some(Self::Translate),
            6 => Some(Self::PassThrough),
            _ => None,
        }
    }
}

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
        let dpi = dpi_for_point(position);
        let view = Rc::new(PinView {
            bitmap,
            image,
            opacity: Cell::new(1.0),
            scale: Cell::new(initial_scale),
            dpi,
            fonts: UiFonts::new(dpi),
            paint_surface: RefCell::new(None),
            hud_buttons: RefCell::new(Vec::new()),
            hovered_hud: Cell::new(None),
            hovering: Cell::new(false),
            tracking_leave: Cell::new(false),
            show_badge: Cell::new(false),
            menu_window: Cell::new(ptr::null_mut()),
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
        self.view.close_menu();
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

#[derive(Clone, Copy)]
struct HudButton {
    action: PinAction,
    rect: RECT,
    label: &'static str,
}

struct PinView {
    bitmap: Bitmap,
    image: Arc<RgbaImage>,
    opacity: Cell<f64>,
    scale: Cell<f64>,
    dpi: i32,
    fonts: UiFonts,
    paint_surface: RefCell<Option<TopDownSurface>>,
    hud_buttons: RefCell<Vec<HudButton>>,
    hovered_hud: Cell<Option<usize>>,
    hovering: Cell<bool>,
    tracking_leave: Cell<bool>,
    show_badge: Cell<bool>,
    menu_window: Cell<HWND>,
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
    fn s(&self, v: i32) -> i32 {
        scale_dpi(v, self.dpi)
    }

    fn close_menu(&self) {
        let menu = self.menu_window.replace(ptr::null_mut());
        if !menu.is_null() {
            unsafe { DestroyWindow(menu) };
        }
    }

    fn close(&self, window: HWND) {
        self.close_menu();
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
            if GetClientRect(window, &mut rect) != 0 && rect.right > 0 && rect.bottom > 0 {
                let w = rect.right;
                let h = rect.bottom;
                let mut guard = self.paint_surface.borrow_mut();
                let needs_new = guard
                    .as_ref()
                    .is_none_or(|s| s.width != w as usize || s.height != h as usize);
                if needs_new {
                    *guard = TopDownSurface::new(w as u32, h as u32).ok();
                }
                if let Some(surface) = guard.as_mut() {
                    let s_dc = surface.dc();
                    SetStretchBltMode(s_dc, HALFTONE);
                    SetBrushOrgEx(s_dc, 0, 0, ptr::null_mut());
                    StretchBlt(
                        s_dc,
                        0,
                        0,
                        w,
                        h,
                        self.bitmap.dc(),
                        0,
                        0,
                        self.image.width() as i32,
                        self.image.height() as i32,
                        SRCCOPY,
                    );
                    GdiFlush();

                    // Crisp 1px perimeter border so the pin never disappears into matching backgrounds.
                    let border_col = if self.hovering.get() {
                        surface::MINT
                    } else {
                        surface::BORDER
                    };
                    surface.fill_rect_solid(RECT { left: 0, top: 0, right: w, bottom: 1 }, border_col);
                    surface.fill_rect_solid(RECT { left: 0, top: h - 1, right: w, bottom: h }, border_col);
                    surface.fill_rect_solid(RECT { left: 0, top: 0, right: 1, bottom: h }, border_col);
                    surface.fill_rect_solid(RECT { left: w - 1, top: 0, right: w, bottom: h }, border_col);

                    let mut buttons = self.hud_buttons.borrow_mut();
                    buttons.clear();
                    let s = |v: i32| self.s(v);
                    if self.hovering.get() && w >= s(172) && h >= s(52) {
                        let pad = s(4);
                        let gap = s(2);
                        let btn_h = s(22);
                        let pill_h = btn_h + pad * 2;
                        let specs = [
                            (PinAction::Copy, "复制"),
                            (PinAction::Ocr, "识字"),
                            (PinAction::Translate, "翻译"),
                            (PinAction::Close, "✕"),
                        ];
                        let mut widths = [0_i32; 4];
                        let mut total_w = pad * 2 + gap * 3;
                        for (i, (_, label)) in specs.iter().enumerate() {
                            let sz = surface.measure_text(self.fonts.small, label);
                            let bw = (sz.cx + s(12)).max(s(24));
                            widths[i] = bw;
                            total_w += bw;
                        }
                        let margin = s(8);
                        let pill_rect = RECT {
                            left: w - margin - total_w,
                            top: margin,
                            right: w - margin,
                            bottom: margin + pill_h,
                        };
                        surface.fill_rounded_rect(pill_rect, s(7), surface::BG, surface::BORDER);
                        let mut bx = pill_rect.left + pad;
                        let hovered = self.hovered_hud.get();
                        for (i, (action, label)) in specs.iter().enumerate() {
                            let b_rect = RECT {
                                left: bx,
                                top: pill_rect.top + pad,
                                right: bx + widths[i],
                                bottom: pill_rect.top + pad + btn_h,
                            };
                            if hovered == Some(i) {
                                let (fill, stroke) = if *action == PinAction::Close {
                                    ([52, 28, 36], surface::CORAL)
                                } else {
                                    (surface::HOVER, surface::BORDER)
                                };
                                surface.fill_rounded_rect(b_rect, s(5), fill, stroke);
                            }
                            buttons.push(HudButton {
                                action: *action,
                                rect: b_rect,
                                label,
                            });
                            bx += widths[i] + gap;
                        }
                        GdiFlush();
                        for (i, btn) in buttons.iter().enumerate() {
                            let col = if btn.action == PinAction::Close {
                                surface::CORAL
                            } else if hovered == Some(i) {
                                surface::MINT
                            } else {
                                surface::TEXT
                            };
                            surface.draw_text(
                                self.fonts.small,
                                btn.label,
                                btn.rect,
                                col,
                                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                            );
                        }
                    }

                    if self.show_badge.get() && w >= s(90) && h >= s(38) {
                        let scale_pct = (self.scale.get() * 100.0).round() as i32;
                        let opacity_pct = (self.opacity.get() * 100.0).round() as i32;
                        let text = if opacity_pct < 99 {
                            format!("{scale_pct}% · α {opacity_pct}%")
                        } else {
                            format!("{scale_pct}%")
                        };
                        let sz = surface.measure_text(self.fonts.small, &text);
                        let bw = sz.cx + s(16);
                        let bh = s(24);
                        let margin = s(8);
                        let badge_rect = RECT {
                            left: margin,
                            top: h - margin - bh,
                            right: margin + bw,
                            bottom: h - margin,
                        };
                        surface.fill_rounded_rect(badge_rect, s(6), surface::BG, surface::BORDER);
                        GdiFlush();
                        surface.draw_text(
                            self.fonts.small,
                            &text,
                            badge_rect,
                            surface::CYAN,
                            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                        );
                    }

                    GdiFlush();
                    BitBlt(dc, 0, 0, w, h, s_dc, 0, 0, SRCCOPY);
                } else {
                    SetStretchBltMode(dc, HALFTONE);
                    SetBrushOrgEx(dc, 0, 0, ptr::null_mut());
                    StretchBlt(
                        dc,
                        0,
                        0,
                        w,
                        h,
                        self.bitmap.dc(),
                        0,
                        0,
                        self.image.width() as i32,
                        self.image.height() as i32,
                        SRCCOPY,
                    );
                }
            }
            EndPaint(window, &paint);
        }
    }

    fn show_hud_badge(&self, window: HWND) {
        self.show_badge.set(true);
        unsafe {
            SetTimer(window, TIMER_HIDE_BADGE, BADGE_TIMEOUT_MS, None);
            InvalidateRect(window, ptr::null(), 0);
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
            self.set_opacity(window, (self.opacity.get() + 0.08 * steps).clamp(0.2, 1.0))?;
            self.show_hud_badge(window);
            return Ok(());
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
        self.show_hud_badge(window);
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
        if enabled {
            self.hovering.set(false);
            self.hovered_hud.set(None);
            unsafe { InvalidateRect(window, ptr::null(), 0) };
        }
        Ok(())
    }

    fn request_result(&self, mode: CaptureMode) {
        self.result_request.set(Some(mode));
        wake_launcher(self.launcher, &self.ctx);
    }

    fn execute_action(&self, window: HWND, action: PinAction) -> io::Result<()> {
        if self.closed.get() {
            return Ok(());
        }
        match action {
            PinAction::Copy => copy_image(&self.image)?,
            PinAction::Save => {
                save_image(window, &self.image)?;
            }
            PinAction::Ocr => self.request_result(CaptureMode::Ocr),
            PinAction::Translate => self.request_result(CaptureMode::Translate),
            PinAction::PassThrough => self.set_pass_through(window, true)?,
            PinAction::Close => self.close(window),
        }
        Ok(())
    }

    fn menu(&self, window: HWND) -> io::Result<()> {
        self.close_menu();
        let mut cursor = POINT::default();
        if unsafe { GetCursorPos(&mut cursor) } == 0 {
            return Err(io::Error::last_os_error());
        }
        let instance = unsafe { GetWindowLongPtrW(window, GWLP_HINSTANCE) as HINSTANCE };
        register_menu_class(instance)?;
        let dpi = dpi_for_point(cursor);
        let work = work_area_for_point(cursor);
        let s = |v: i32| scale_dpi(v, dpi);
        let width = s(198);
        let row_h = s(30);
        let pad = s(6);
        let sep_h = s(7);
        let items = [
            (PinAction::Copy, "复制"),
            (PinAction::Save, "保存"),
            (PinAction::Ocr, "识别文字 (OCR)"),
            (PinAction::Translate, "翻译"),
            (PinAction::PassThrough, "鼠标穿透（在托盘恢复）"),
            (PinAction::Close, "关闭"),
        ];
        let height = pad * 2 + row_h * items.len() as i32 + sep_h;
        let x = clamp_i32(cursor.x, work.left + s(4), work.right - width - s(4));
        let y = if cursor.y + height <= work.bottom - s(4) {
            cursor.y
        } else {
            (cursor.y - height).max(work.top + s(4))
        };

        let mut hit_rects = Vec::with_capacity(items.len());
        let mut cy = pad;
        for (idx, (action, label)) in items.into_iter().enumerate() {
            if idx == 5 {
                cy += sep_h;
            }
            hit_rects.push((
                action,
                label,
                RECT {
                    left: pad,
                    top: cy,
                    right: width - pad,
                    bottom: cy + row_h,
                },
            ));
            cy += row_h;
        }

        let menu_state = Box::new(PinMenu {
            owner: window,
            dpi,
            pos: POINT { x, y },
            fonts: UiFonts::new(dpi),
            surface: RefCell::new(TopDownSurface::new(width as u32, height as u32)?),
            items: hit_rects,
            sep_y: pad + row_h * 5 + sep_h / 2,
            hovered: Cell::new(None),
            tracking_leave: Cell::new(false),
        });
        let menu_hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                w!("AurixPinMenu"),
                w!(""),
                WS_POPUP,
                x,
                y,
                width,
                height,
                window,
                ptr::null_mut(),
                instance,
                ptr::from_ref(menu_state.as_ref()).cast(),
            )
        };
        if menu_hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        // Ownership transfers to `WM_NCDESTROY` on `menu_hwnd`.
        let raw = Box::into_raw(menu_state);
        unsafe { (*raw).paint(menu_hwnd) };
        self.menu_window.set(menu_hwnd);
        unsafe {
            ShowWindow(menu_hwnd, SW_SHOWNOACTIVATE);
            SetForegroundWindow(menu_hwnd);
        }
        Ok(())
    }
}

struct PinMenu {
    owner: HWND,
    dpi: i32,
    pos: POINT,
    fonts: UiFonts,
    surface: RefCell<TopDownSurface>,
    items: Vec<(PinAction, &'static str, RECT)>,
    sep_y: i32,
    hovered: Cell<Option<usize>>,
    tracking_leave: Cell<bool>,
}

impl PinMenu {
    fn item_at(&self, pt: POINT) -> Option<usize> {
        self.items
            .iter()
            .position(|(_, _, rect)| point_in_rect(pt, *rect))
    }

    fn paint(&self, window: HWND) {
        let Ok(mut surface) = self.surface.try_borrow_mut() else {
            return;
        };
        let s = |v: i32| scale_dpi(v, self.dpi);
        let w = surface.width as i32;
        surface.fill_solid(surface::SURFACE);
        let hovered = self.hovered.get();
        for (idx, (action, _, rect)) in self.items.iter().enumerate() {
            if hovered == Some(idx) {
                let (fill, stroke) = if *action == PinAction::Close {
                    ([46, 26, 33], [140, 68, 82])
                } else {
                    (surface::HOVER, surface::BORDER)
                };
                surface.fill_rounded_rect(*rect, s(6), fill, stroke);
            }
        }
        surface.fill_rect_solid(
            RECT {
                left: s(10),
                top: self.sep_y,
                right: w - s(10),
                bottom: self.sep_y + 1,
            },
            surface::BORDER,
        );
        unsafe { GdiFlush() };
        for (idx, (action, label, rect)) in self.items.iter().enumerate() {
            let color = if *action == PinAction::Close {
                surface::CORAL
            } else if hovered == Some(idx) {
                surface::MINT
            } else {
                surface::TEXT
            };
            let mut text_rect = *rect;
            text_rect.left += s(10);
            surface.draw_text(
                self.fonts.small,
                label,
                text_rect,
                color,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE,
            );
        }
        unsafe { GdiFlush() };
        surface.apply_rounded_card_mask(s(10), 248, [255, 255, 255, 42]);
        let _ = surface.present(window, self.pos);
    }
}

fn register_menu_class(instance: HINSTANCE) -> io::Result<()> {
    static CLASS: OnceLock<Result<(), i32>> = OnceLock::new();
    (*CLASS.get_or_init(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(menu_proc),
            hInstance: instance,
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_ARROW) },
            lpszClassName: w!("AurixPinMenu"),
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

unsafe extern "system" fn menu_proc(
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
    let ptr_menu = unsafe { GetWindowLongPtrW(window, GWLP_USERDATA) } as *mut PinMenu;
    let Some(menu) = (unsafe { ptr_menu.as_ref() }) else {
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    };
    match message {
        WM_MOUSEMOVE => {
            if !menu.tracking_leave.replace(true) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window,
                    dwHoverTime: 0,
                };
                unsafe { TrackMouseEvent(&mut track) };
            }
            let pt = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            let hovered = menu.item_at(pt);
            if menu.hovered.replace(hovered) != hovered {
                menu.paint(window);
            }
        }
        WM_MOUSELEAVE => {
            menu.tracking_leave.set(false);
            if menu.hovered.replace(None).is_some() {
                menu.paint(window);
            }
        }
        WM_LBUTTONUP => {
            let pt = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            let action = menu.item_at(pt).map(|i| menu.items[i].0);
            let owner = menu.owner;
            unsafe { DestroyWindow(window) };
            if let Some(action) = action {
                unsafe { PostMessageW(owner, WM_PIN_MENU_ACTION, action as usize, 0) };
            }
        }
        WM_KEYDOWN if wparam == usize::from(VK_ESCAPE) => {
            unsafe { DestroyWindow(window) };
        }
        WM_ACTIVATE if (wparam & 0xffff) as u32 == WA_INACTIVE => {
            unsafe { DestroyWindow(window) };
        }
        WM_NCDESTROY => {
            unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, 0) };
            unsafe { drop(Box::from_raw(ptr_menu)) };
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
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
    save_png_path(window, w!("保存截图"), &default_save_filename())
}

pub(super) fn save_png_path(
    window: HWND,
    title: windows_sys::core::PCWSTR,
    default_name: &str,
) -> io::Result<Option<PathBuf>> {
    let mut path = vec![0u16; 32768];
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
        lpstrTitle: title,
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

fn show_pin_error(window: HWND, error: &io::Error) {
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
        WM_TIMER if wparam == TIMER_HIDE_BADGE => {
            unsafe { KillTimer(window, TIMER_HIDE_BADGE) };
            view.show_badge.set(false);
            unsafe { InvalidateRect(window, ptr::null(), 0) };
        }
        WM_MOUSEMOVE => {
            if !view.tracking_leave.replace(true) {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: window,
                    dwHoverTime: 0,
                };
                unsafe { TrackMouseEvent(&mut track) };
            }
            let pt = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            let hovered = view
                .hud_buttons
                .borrow()
                .iter()
                .position(|btn| point_in_rect(pt, btn.rect));
            let changed = !view.hovering.replace(true) || view.hovered_hud.replace(hovered) != hovered;
            if changed {
                unsafe { InvalidateRect(window, ptr::null(), 0) };
            }
        }
        WM_MOUSELEAVE => {
            view.tracking_leave.set(false);
            let changed = view.hovering.replace(false) || view.hovered_hud.take().is_some();
            if changed {
                unsafe { InvalidateRect(window, ptr::null(), 0) };
            }
        }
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
            let pt = POINT {
                x: i32::from(lparam as i16),
                y: i32::from((lparam >> 16) as i16),
            };
            let clicked = view
                .hud_buttons
                .borrow()
                .iter()
                .find(|btn| point_in_rect(pt, btn.rect))
                .map(|btn| btn.action);
            if let Some(action) = clicked {
                if let Err(error) = view.execute_action(window, action) {
                    show_pin_error(window, &error);
                }
                return 0;
            }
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
        WM_LBUTTONUP => {}
        WM_RBUTTONUP | WM_CONTEXTMENU => {
            if let Err(error) = view.menu(window) {
                show_pin_error(window, &error);
            }
        }
        WM_PIN_MENU_ACTION => {
            view.menu_window.set(ptr::null_mut());
            if let Some(action) = PinAction::from_raw(wparam)
                && let Err(error) = view.execute_action(window, action)
            {
                show_pin_error(window, &error);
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
            view.close_menu();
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
        GetLayeredWindowAttributes, HWND_TOPMOST, SWP_SHOWWINDOW,
    };

    // Concurrent tests and desktop apps can interleave unrelated topmost windows.
    fn assert_order(expected: &[HWND]) {
        let mut window = expected[0];
        let mut actual = Vec::new();
        while !window.is_null() {
            if expected.contains(&window) {
                actual.push(window);
                if actual.len() == expected.len() {
                    break;
                }
            }
            window = unsafe { GetWindow(window, GW_HWNDNEXT) };
        }
        assert_eq!(actual, expected);
    }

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
    fn waking_launcher_raises_all_visible_windows_above_tools() {
        let palette = TestWindow::open();
        let dock = TestWindow::open();
        let shelf = TestWindow::open();
        let plugin = TestWindow::open();
        let windows = [palette.0, dock.0, shelf.0];
        assert!(crate::platform::raise_launcher(windows, false));
        assert_order(&[palette.0, dock.0, plugin.0, shelf.0]);
        let settings = TestWindow::open();
        assert_order(&[settings.0, palette.0, dock.0, plugin.0, shelf.0]);
        assert!(crate::platform::raise_launcher(windows, true));
        assert_order(&[palette.0, dock.0, shelf.0, settings.0, plugin.0]);
    }

    #[test]
    fn an_activated_pin_is_restacked_below_all_three_launcher_windows() {
        let main = [TestWindow::open(), TestWindow::open(), TestWindow::open()];
        let pin = TestWindow::open();
        assert_order(&[pin.0, main[2].0, main[1].0, main[0].0]);
        keep_below_launcher(pin.0, [main[0].0, main[1].0, main[2].0]);
        assert_order(&[main[2].0, main[1].0, main[0].0, pin.0]);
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
