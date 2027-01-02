//! Non-activating, click-through native layered desktop toast for brief action feedback.
//! Renders directly via `UpdateLayeredWindowIndirect` on a persistent `WS_EX_LAYERED`
//! popup window so showing, replacing, and hiding never create an OpenGL window or flash.
//! Respects `Reduced` and `PowerSaving` modes and wakes once by remaining time during
//! the static hold phase.

use std::{
    cell::RefCell,
    io, ptr,
    sync::OnceLock,
    time::{Duration, Instant},
};

use aurix_plugin_sdk::theme;
use eframe::egui::Color32;
use windows_sys::{
    Win32::{
        Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute},
            Gdi::{
                ANTIALIASED_QUALITY, CreateFontW, DT_END_ELLIPSIS, DT_LEFT, DT_SINGLELINE,
                DT_VCENTER, DeleteObject, GdiFlush, HFONT,
            },
        },
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CREATESTRUCTW, CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA,
            HWND_TOPMOST, IsWindow, KillTimer, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetTimer, SetWindowLongPtrW, SetWindowPos,
            ShowWindow, WM_NCCREATE, WM_NCDESTROY, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
    core::w,
};

use crate::{
    AnimationMode,
    platform::{InkSurface as TopDownSurface, WorkArea},
};

const TIMER_TOAST: usize = 1;
const ANIM_TICK_MS: u32 = 16;
const PILL_HEIGHT_LOGICAL: i32 = 40;
const PILL_RADIUS_LOGICAL: i32 = 12;
const MIN_PILL_WIDTH_LOGICAL: i32 = 148;
const MAX_PILL_WIDTH_LOGICAL: i32 = 424;
const BOTTOM_MARGIN_LOGICAL: i32 = 36;
const ENTER_DURATION: Duration = Duration::from_millis(theme::PANEL_MS as u64);
const EXIT_DURATION: Duration = Duration::from_millis(theme::PANEL_MS as u64);
const DEFAULT_DURATION: Duration = Duration::from_millis(1700);
const ERROR_DURATION: Duration = Duration::from_millis(2600);

const fn rgb(color: Color32) -> [u8; 3] {
    [color.r(), color.g(), color.b()]
}

const BG: [u8; 3] = rgb(theme::ISLAND_BG);
const TEXT_RGB: [u8; 3] = rgb(theme::TEXT);
const MUTED_RGB: [u8; 3] = rgb(theme::MUTED);
const MINT_RGB: [u8; 3] = rgb(theme::MINT);
const CORAL_RGB: [u8; 3] = rgb(theme::CORAL);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Info,
    Warning,
    Color(Color32),
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ToastSpec {
    kind: ToastKind,
    title: String,
    detail: Option<String>,
    monospace_detail: bool,
    duration: Duration,
    animation_mode: AnimationMode,
}

struct ActiveToast {
    surface: TopDownSurface,
    base_pos: POINT,
    dpi: i32,
    shown_at: Instant,
    duration: Duration,
    animation_mode: AnimationMode,
    visible: bool,
}

#[derive(Default)]
struct NativeToastState {
    active: Option<ActiveToast>,
}

#[derive(Default)]
pub struct Toast {
    window: Option<HWND>,
    #[cfg(test)]
    last_spec: Option<ToastSpec>,
}

impl Drop for Toast {
    fn drop(&mut self) {
        if let Some(hwnd) = self.window.take()
            && !hwnd.is_null()
            && unsafe { IsWindow(hwnd) } != 0
        {
            unsafe {
                KillTimer(hwnd, TIMER_TOAST);
                DestroyWindow(hwnd);
            }
        }
    }
}

impl Toast {
    pub fn plugin(
        &mut self,
        area: WorkArea,
        animation_mode: AnimationMode,
        request: aurix_plugin_sdk::ToastRequest,
    ) {
        use aurix_plugin_sdk::ToastKind as Kind;
        let aurix_plugin_sdk::ToastRequest {
            kind,
            title,
            detail,
        } = request;
        match kind {
            Kind::Success => self.success(area, animation_mode, title, detail),
            Kind::Error => self.error(area, animation_mode, title, detail),
            Kind::Color => {
                if let Some(value) = detail {
                    self.color(area, animation_mode, title, &value);
                }
            }
            Kind::Warning | Kind::Info => {
                let warning = kind == Kind::Warning;
                self.show_spec(
                    area,
                    ToastSpec {
                        kind: if warning {
                            ToastKind::Warning
                        } else {
                            ToastKind::Info
                        },
                        title,
                        detail,
                        monospace_detail: false,
                        duration: if warning {
                            ERROR_DURATION
                        } else {
                            DEFAULT_DURATION
                        },
                        animation_mode,
                    },
                );
            }
        }
    }

    pub fn success(
        &mut self,
        area: WorkArea,
        animation_mode: AnimationMode,
        title: impl Into<String>,
        detail: Option<String>,
    ) {
        self.show_spec(
            area,
            ToastSpec {
                kind: ToastKind::Success,
                title: title.into(),
                detail: detail.filter(|text| !text.trim().is_empty()),
                monospace_detail: false,
                duration: DEFAULT_DURATION,
                animation_mode,
            },
        );
    }

    pub fn color(
        &mut self,
        area: WorkArea,
        animation_mode: AnimationMode,
        title: impl Into<String>,
        value: &str,
    ) {
        let kind = parse_color(value).map_or(ToastKind::Success, ToastKind::Color);
        self.show_spec(
            area,
            ToastSpec {
                kind,
                title: title.into(),
                detail: Some(value.to_owned()),
                monospace_detail: true,
                duration: DEFAULT_DURATION,
                animation_mode,
            },
        );
    }

    pub fn error(
        &mut self,
        area: WorkArea,
        animation_mode: AnimationMode,
        title: impl Into<String>,
        detail: Option<String>,
    ) {
        self.show_spec(
            area,
            ToastSpec {
                kind: ToastKind::Error,
                title: title.into(),
                detail: detail.filter(|text| !text.trim().is_empty()),
                monospace_detail: false,
                duration: ERROR_DURATION,
                animation_mode,
            },
        );
    }

    /// Hide any active toast immediately (for example, right before capturing the screen).
    pub fn dismiss(&mut self) {
        #[cfg(test)]
        {
            self.last_spec = None;
        }
        let Some(hwnd) = self.window else {
            return;
        };
        if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
            self.window = None;
            return;
        }
        unsafe {
            KillTimer(hwnd, TIMER_TOAST);
            ShowWindow(hwnd, SW_HIDE);
            if let Some(state) = window_state(hwnd) {
                state.borrow_mut().active = None;
            }
        }
    }

    fn show_spec(&mut self, area: WorkArea, spec: ToastSpec) {
        #[cfg(test)]
        {
            self.last_spec = Some(spec.clone());
        }
        let hwnd = match self.ensure_window() {
            Ok(hwnd) => hwnd,
            Err(error) => {
                eprintln!("[Toast] 无法创建提示窗口：{error}");
                return;
            }
        };
        let dpi = area.dpi();
        let work = area.physical_rect();
        let max_w = (work.right - work.left - scale_dpi(24, dpi)).max(scale_dpi(120, dpi));
        let surface = match render_toast_surface(&spec, dpi, max_w) {
            Ok(surface) => surface,
            Err(error) => {
                eprintln!("[Toast] 无法绘制提示画面：{error}");
                return;
            }
        };
        let base_pos = toast_position(work, surface.width as i32, surface.height as i32, dpi);
        let now = Instant::now();
        let phase = toast_phase(Duration::ZERO, spec.duration, spec.animation_mode);
        let initial_alpha = if spec.animation_mode == AnimationMode::Normal {
            // Start near-transparent on frame 0 so the first paint smoothly rises in.
            (phase.alpha.max(0.06) * 255.0).round() as u8
        } else {
            255
        };
        let initial_pos = POINT {
            x: base_pos.x,
            y: base_pos.y + scale_dpi_f32(phase.offset_y, dpi),
        };

        unsafe {
            KillTimer(hwnd, TIMER_TOAST);
            let Some(state_cell) = window_state(hwnd) else {
                return;
            };
            let was_visible = state_cell
                .borrow()
                .active
                .as_ref()
                .is_some_and(|active| active.visible);
            // Upload the premultiplied bitmap, exact size, position, and alpha atomically
            // BEFORE showing the window so no opaque or black frame can ever flash.
            if let Err(error) = surface.present_alpha(hwnd, initial_pos, initial_alpha, false) {
                eprintln!("[Toast] 无法更新提示窗口：{error}");
                return;
            }
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            if !was_visible {
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            }
            state_cell.borrow_mut().active = Some(ActiveToast {
                surface,
                base_pos,
                dpi,
                shown_at: now,
                duration: spec.duration,
                animation_mode: spec.animation_mode,
                visible: true,
            });
            schedule_timer(hwnd, phase.next_repaint);
        }
    }

    fn ensure_window(&mut self) -> io::Result<HWND> {
        if let Some(hwnd) = self.window
            && !hwnd.is_null()
            && unsafe { IsWindow(hwnd) } != 0
        {
            return Ok(hwnd);
        }
        let instance = unsafe { GetModuleHandleW(ptr::null()) as HINSTANCE };
        register_class(instance)?;
        let state = Box::into_raw(Box::new(RefCell::new(NativeToastState::default())));
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW,
                w!("AurixToast"),
                w!("AURIX Toast"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                state.cast(),
            )
        };
        if hwnd.is_null() {
            unsafe { drop(Box::from_raw(state)) };
            return Err(io::Error::last_os_error());
        }
        let disable_transitions = 1_i32;
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                ptr::from_ref(&disable_transitions).cast(),
                size_of::<i32>() as u32,
            );
        }
        self.window = Some(hwnd);
        Ok(hwnd)
    }
}

fn register_class(instance: HINSTANCE) -> io::Result<()> {
    static CLASS: OnceLock<io::Result<()>> = OnceLock::new();
    match CLASS.get_or_init(|| {
        let class = WNDCLASSW {
            lpfnWndProc: Some(toast_wnd_proc),
            hInstance: instance,
            lpszClassName: w!("AurixToast"),
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }) {
        Ok(()) => Ok(()),
        Err(error) => Err(io::Error::new(error.kind(), error.to_string())),
    }
}

unsafe fn window_state<'a>(hwnd: HWND) -> Option<&'a RefCell<NativeToastState>> {
    let raw = unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, GWLP_USERDATA)
    } as *const RefCell<NativeToastState>;
    unsafe { raw.as_ref() }
}

unsafe fn schedule_timer(hwnd: HWND, next: Option<Duration>) {
    match next {
        Some(Duration::ZERO) => {
            unsafe { SetTimer(hwnd, TIMER_TOAST, ANIM_TICK_MS, None) };
        }
        Some(delay) => {
            let ms = delay.as_millis().clamp(ANIM_TICK_MS as u128, u32::MAX as u128) as u32;
            unsafe { SetTimer(hwnd, TIMER_TOAST, ms, None) };
        }
        None => {
            unsafe { KillTimer(hwnd, TIMER_TOAST) };
        }
    }
}

unsafe extern "system" fn toast_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCCREATE => {
            let create = unsafe { &*(lparam as *const CREATESTRUCTW) };
            unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.lpCreateParams as isize) };
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_TIMER if wparam == TIMER_TOAST => {
            if let Some(state_cell) = unsafe { window_state(hwnd) } {
                let mut state = state_cell.borrow_mut();
                let mut expired = false;
                if let Some(active) = state.active.as_ref() {
                    let phase = toast_phase(
                        Instant::now().saturating_duration_since(active.shown_at),
                        active.duration,
                        active.animation_mode,
                    );
                    if phase.expired {
                        expired = true;
                    } else {
                        let pos = POINT {
                            x: active.base_pos.x,
                            y: active.base_pos.y + scale_dpi_f32(phase.offset_y, active.dpi),
                        };
                        let alpha = (phase.alpha * 255.0).round().clamp(0.0, 255.0) as u8;
                        let _ = active.surface.present_alpha(hwnd, pos, alpha, true);
                        unsafe { schedule_timer(hwnd, phase.next_repaint) };
                    }
                } else {
                    expired = true;
                }
                if expired {
                    state.active = None;
                    unsafe {
                        KillTimer(hwnd, TIMER_TOAST);
                        ShowWindow(hwnd, SW_HIDE);
                    }
                }
            }
            0
        }
        WM_NCDESTROY => {
            let raw = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) }
                as *mut RefCell<NativeToastState>;
            if !raw.is_null() {
                unsafe { drop(Box::from_raw(raw)) };
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

struct ToastFonts {
    title: HFONT,
    detail: HFONT,
    mono: HFONT,
}

impl ToastFonts {
    fn new(dpi: i32) -> Self {
        let make = |size: i32, weight: i32, face: *const u16| unsafe {
            CreateFontW(
                -scale_dpi(size, dpi),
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
                face,
            )
        };
        Self {
            title: make(13, 600, w!("Microsoft YaHei")),
            detail: make(12, 400, w!("Microsoft YaHei")),
            mono: make(13, 500, w!("Consolas")),
        }
    }
}

impl Drop for ToastFonts {
    fn drop(&mut self) {
        unsafe {
            for font in [self.title, self.detail, self.mono] {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
        }
    }
}

fn render_toast_surface(
    spec: &ToastSpec,
    dpi: i32,
    max_width_px: i32,
) -> io::Result<TopDownSurface> {
    let s = |v: i32| scale_dpi(v, dpi);
    let fonts = ToastFonts::new(dpi);
    let scratch = TopDownSurface::new(1, 1)?;
    let detail_font = if spec.monospace_detail {
        fonts.mono
    } else {
        fonts.detail
    };

    let left_pad = s(12);
    let right_pad = s(14);
    let badge_size = s(22);
    let badge_gap = s(9);
    let sep_gap = s(12);
    let height = s(PILL_HEIGHT_LOGICAL);

    let title_size = scratch.measure_text(fonts.title, &spec.title);
    let detail_size = spec
        .detail
        .as_deref()
        .map(|detail| scratch.measure_text(detail_font, detail));

    let chrome_w = left_pad + badge_size + badge_gap + right_pad;
    let desired_text_w = title_size.cx + detail_size.map_or(0, |size| sep_gap + size.cx);
    let min_w = s(MIN_PILL_WIDTH_LOGICAL);
    let max_w = s(MAX_PILL_WIDTH_LOGICAL).min(max_width_px).max(min_w);
    let width = (chrome_w + desired_text_w).clamp(min_w, max_w);
    let text_budget = (width - chrome_w).max(s(24));

    let (title_w, detail_w) = if let Some(detail_sz) = detail_size {
        if title_size.cx + sep_gap + detail_sz.cx <= text_budget {
            (title_size.cx, detail_sz.cx)
        } else {
            let avail = (text_budget - sep_gap).max(s(24));
            let title_cap = title_size.cx.min((avail * 52) / 100).max(s(24));
            let detail_cap = (avail - title_cap).max(s(24));
            (title_cap, detail_cap)
        }
    } else {
        (text_budget, 0)
    };

    let mut surface = TopDownSurface::new(width as u32, height as u32)?;
    surface.fill_solid(BG);

    // Subtle top specular sheen matching Palette and Side panels.
    let radius = s(PILL_RADIUS_LOGICAL);
    let sheen_y = 1.min(height - 1);
    for x in radius..(width - radius).max(radius) {
        blend_pixel(&mut surface, x, sheen_y, [255, 255, 255], 0.11);
    }

    let (accent, title_rgb, rim_rgba) = match spec.kind {
        ToastKind::Success | ToastKind::Color(_) => (MINT_RGB, TEXT_RGB, [156, 236, 206, 56]),
        ToastKind::Info => (rgb(theme::CYAN), TEXT_RGB, [96, 195, 255, 80]),
        ToastKind::Warning => (rgb(theme::AMBER), TEXT_RGB, [251, 191, 108, 96]),
        ToastKind::Error => (CORAL_RGB, CORAL_RGB, [244, 125, 131, 108]),
    };

    let badge_cx = left_pad + badge_size / 2;
    let badge_cy = height / 2;
    match spec.kind {
        ToastKind::Color(color) => {
            let swatch = s(16);
            let half = swatch / 2;
            let rect = RECT {
                left: badge_cx - half,
                top: badge_cy - half,
                right: badge_cx - half + swatch,
                bottom: badge_cy - half + swatch,
            };
            let swatch_border = blend_rgb(BG, [255, 255, 255], 0.22);
            surface.fill_rounded_rect(rect, s(5), rgb(color), swatch_border);
        }
        ToastKind::Success | ToastKind::Error | ToastKind::Info | ToastKind::Warning => {
            let half = badge_size / 2;
            let rect = RECT {
                left: badge_cx - half,
                top: badge_cy - half,
                right: badge_cx - half + badge_size,
                bottom: badge_cy - half + badge_size,
            };
            let badge_fill = blend_rgb(BG, accent, 0.14);
            surface.fill_rounded_rect(rect, s(7), badge_fill, badge_fill);
            let stroke_w = (dpi as f32 / 96.0 * 1.65).max(1.4);
            let unit = s(13) as f32 / 24.0;
            let pt = |x: f32, y: f32| {
                (
                    badge_cx as f32 + (x - 12.0) * unit,
                    badge_cy as f32 + (y - 12.0) * unit,
                )
            };
            match spec.kind {
                ToastKind::Success => {
                    let p0 = pt(4.5, 12.5);
                    let p1 = pt(9.5, 17.5);
                    let p2 = pt(19.5, 7.0);
                    draw_aa_segment(&mut surface, p0, p1, stroke_w, accent);
                    draw_aa_segment(&mut surface, p1, p2, stroke_w, accent);
                }
                ToastKind::Error | ToastKind::Warning | ToastKind::Info => {
                    let info = spec.kind == ToastKind::Info;
                    let p0 = pt(12.0, if info { 10.5 } else { 5.5 });
                    let p1 = pt(12.0, if info { 18.5 } else { 13.5 });
                    draw_aa_segment(&mut surface, p0, p1, stroke_w, accent);
                    let dot = pt(12.0, if info { 6.2 } else { 17.8 });
                    draw_aa_disc(&mut surface, dot.0, dot.1, stroke_w * 0.72, accent);
                }
                ToastKind::Color(_) => unreachable!(),
            }
        }
    }

    let title_x = left_pad + badge_size + badge_gap;
    let title_rect = RECT {
        left: title_x,
        top: 0,
        right: (title_x + title_w + 1).min(width - right_pad),
        bottom: height,
    };
    let text_flags = DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
    surface.draw_text(fonts.title, &spec.title, title_rect, title_rgb, text_flags);

    if let Some(detail) = spec.detail.as_deref() {
        let dot_x = title_x + title_w + sep_gap / 2;
        let dot_color = blend_rgb(BG, MUTED_RGB, 0.60);
        draw_aa_disc(
            &mut surface,
            dot_x as f32,
            height as f32 * 0.5,
            (dpi as f32 / 96.0 * 1.5).max(1.2),
            dot_color,
        );
        let detail_x = title_x + title_w + sep_gap;
        let detail_rect = RECT {
            left: detail_x,
            top: 0,
            right: (detail_x + detail_w + 1).min(width - right_pad),
            bottom: height,
        };
        let detail_rgb = if spec.monospace_detail {
            MINT_RGB
        } else {
            MUTED_RGB
        };
        surface.draw_text(detail_font, detail, detail_rect, detail_rgb, text_flags);
    }

    unsafe { GdiFlush() };
    surface.apply_rounded_card_mask(radius, 250, rim_rgba);
    Ok(surface)
}

fn scale_dpi(value: i32, dpi: i32) -> i32 {
    (value * dpi + 48) / 96
}

fn scale_dpi_f32(value: f32, dpi: i32) -> i32 {
    (value * dpi as f32 / 96.0).round() as i32
}

fn blend_rgb(bg: [u8; 3], fg: [u8; 3], t: f32) -> [u8; 3] {
    let mix = |a: u8, b: u8| ((f32::from(a) * (1.0 - t) + f32::from(b) * t).round().clamp(0.0, 255.0)) as u8;
    [mix(bg[0], fg[0]), mix(bg[1], fg[1]), mix(bg[2], fg[2])]
}

fn blend_pixel(surface: &mut TopDownSurface, x: i32, y: i32, fg: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x as usize >= surface.width || y as usize >= surface.height || alpha <= 0.0 {
        return;
    }
    let idx = (y as usize * surface.width + x as usize) * 4;
    let pixels = surface.pixels_mut();
    let t = alpha.clamp(0.0, 1.0);
    pixels[idx] = ((f32::from(pixels[idx]) * (1.0 - t) + f32::from(fg[2]) * t).round().clamp(0.0, 255.0)) as u8;
    pixels[idx + 1] = ((f32::from(pixels[idx + 1]) * (1.0 - t) + f32::from(fg[1]) * t).round().clamp(0.0, 255.0)) as u8;
    pixels[idx + 2] = ((f32::from(pixels[idx + 2]) * (1.0 - t) + f32::from(fg[0]) * t).round().clamp(0.0, 255.0)) as u8;
}

fn draw_aa_disc(surface: &mut TopDownSurface, cx: f32, cy: f32, radius: f32, color: [u8; 3]) {
    let x0 = (cx - radius - 1.5).floor() as i32;
    let x1 = (cx + radius + 1.5).ceil() as i32;
    let y0 = (cy - radius - 1.5).floor() as i32;
    let y1 = (cy + radius + 1.5).ceil() as i32;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(surface, x, y, color, cov);
            }
        }
    }
}

fn draw_aa_segment(
    surface: &mut TopDownSurface,
    a: (f32, f32),
    b: (f32, f32),
    thickness: f32,
    color: [u8; 3],
) {
    let half = thickness * 0.5;
    let pad = half + 1.5;
    let x0 = a.0.min(b.0).floor() as i32 - pad.ceil() as i32;
    let x1 = a.0.max(b.0).ceil() as i32 + pad.ceil() as i32;
    let y0 = a.1.min(b.1).floor() as i32 - pad.ceil() as i32;
    let y1 = a.1.max(b.1).ceil() as i32 + pad.ceil() as i32;
    let vx = b.0 - a.0;
    let vy = b.1 - a.1;
    let len_sq = vx * vx + vy * vy;
    for y in y0..=y1 {
        for x in x0..=x1 {
            let px = x as f32 + 0.5 - a.0;
            let py = y as f32 + 0.5 - a.1;
            let t = if len_sq > 1e-6 {
                ((px * vx + py * vy) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let dx = px - vx * t;
            let dy = py - vy * t;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (half + 0.5 - dist).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_pixel(surface, x, y, color, cov);
            }
        }
    }
}

pub(crate) fn copy_excerpt(text: &str) -> Option<String> {
    let mut compact = String::new();
    let mut truncated = false;
    let mut count = 0usize;
    for part in text.split_whitespace() {
        if !compact.is_empty() {
            if count >= 32 {
                truncated = true;
                break;
            }
            compact.push(' ');
            count += 1;
        }
        for ch in part.chars() {
            if count >= 32 {
                truncated = true;
                break;
            }
            compact.push(ch);
            count += 1;
        }
        if truncated {
            break;
        }
    }
    if compact.is_empty() {
        return None;
    }
    if truncated {
        compact.push('…');
    }
    Some(compact)
}

pub(crate) fn parse_color(text: &str) -> Option<Color32> {
    let trimmed = text.trim();
    if let Some(hex) = trimmed.strip_prefix('#')
        && hex.len() == 6
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
        let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
        return Some(Color32::from_rgb(r, g, b));
    }
    if let Some(inner) = trimmed
        .strip_prefix("rgb(")
        .and_then(|rest| rest.strip_suffix(')'))
    {
        let mut parts = inner.split(',').map(|part| part.trim().parse::<u8>().ok());
        let (Some(r), Some(g), Some(b), None) =
            (parts.next()?, parts.next()?, parts.next()?, parts.next())
        else {
            return None;
        };
        return Some(Color32::from_rgb(r, g, b));
    }
    None
}

#[derive(Debug, PartialEq)]
struct ToastPhase {
    alpha: f32,
    offset_y: f32,
    expired: bool,
    next_repaint: Option<Duration>,
}

fn toast_phase(elapsed: Duration, duration: Duration, mode: AnimationMode) -> ToastPhase {
    if elapsed >= duration {
        return ToastPhase {
            alpha: 0.0,
            offset_y: 0.0,
            expired: true,
            next_repaint: None,
        };
    }
    if mode != AnimationMode::Normal || duration <= ENTER_DURATION + EXIT_DURATION {
        return ToastPhase {
            alpha: 1.0,
            offset_y: 0.0,
            expired: false,
            next_repaint: Some(duration.saturating_sub(elapsed)),
        };
    }
    let exit_start = duration.saturating_sub(EXIT_DURATION);
    if elapsed < ENTER_DURATION {
        let t = elapsed.div_duration_f32(ENTER_DURATION).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - t).powi(3);
        ToastPhase {
            alpha: ease,
            offset_y: (1.0 - ease) * 10.0,
            expired: false,
            next_repaint: Some(Duration::ZERO),
        }
    } else if elapsed < exit_start {
        ToastPhase {
            alpha: 1.0,
            offset_y: 0.0,
            expired: false,
            next_repaint: Some(exit_start.saturating_sub(elapsed)),
        }
    } else {
        let t = elapsed
            .saturating_sub(exit_start)
            .div_duration_f32(EXIT_DURATION)
            .clamp(0.0, 1.0);
        let remaining = 1.0 - t;
        ToastPhase {
            alpha: remaining * remaining,
            offset_y: t * 4.0,
            expired: false,
            next_repaint: Some(Duration::ZERO),
        }
    }
}

fn toast_position(work: RECT, width: i32, height: i32, dpi: i32) -> POINT {
    let margin = scale_dpi(BOTTOM_MARGIN_LOGICAL, dpi);
    let top_pad = scale_dpi(8, dpi);
    let max_x = (work.right - width).max(work.left);
    let max_y = (work.bottom - height).max(work.top);
    let x = (work.left + (work.right - work.left - width) / 2).clamp(work.left, max_x);
    let y = (work.bottom - height - margin).clamp((work.top + top_pad).min(max_y), max_y);
    POINT { x, y }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_and_rgb_capture_colors() {
        assert_eq!(parse_color("#6EE7B7"), Some(Color32::from_rgb(110, 231, 183)));
        assert_eq!(parse_color("  #0102ff "), Some(Color32::from_rgb(1, 2, 255)));
        assert_eq!(
            parse_color("rgb(110, 231, 183)"),
            Some(Color32::from_rgb(110, 231, 183))
        );
        assert_eq!(parse_color("rgb(0,0,0)"), Some(Color32::from_rgb(0, 0, 0)));
        assert_eq!(parse_color("#fff"), None);
        assert_eq!(parse_color("rgb(300, 0, 0)"), None);
        assert_eq!(parse_color("not a color"), None);
    }

    #[test]
    fn copy_excerpt_compacts_whitespace_and_truncates_long_text() {
        assert_eq!(copy_excerpt("   \n\t  "), None);
        assert_eq!(copy_excerpt("3"), Some("3".into()));
        assert_eq!(copy_excerpt("hello\n  world\t!"), Some("hello world !".into()));
        let long = "a".repeat(60);
        let excerpt = copy_excerpt(&long).unwrap();
        assert!(excerpt.ends_with('…'));
        assert_eq!(excerpt.chars().count(), 33);
    }

    #[test]
    fn phase_wakes_once_during_hold_and_skips_animation_in_reduced_and_power_saving() {
        let total = DEFAULT_DURATION;
        let enter = toast_phase(Duration::from_millis(80), total, AnimationMode::Normal);
        assert!(!enter.expired);
        assert!(enter.alpha > 0.0 && enter.alpha < 1.0);
        assert!(enter.offset_y > 0.0);
        assert_eq!(enter.next_repaint, Some(Duration::ZERO));

        let hold = toast_phase(Duration::from_millis(500), total, AnimationMode::Normal);
        assert!(!hold.expired);
        assert_eq!(hold.alpha, 1.0);
        assert_eq!(hold.offset_y, 0.0);
        assert_eq!(
            hold.next_repaint,
            Some(total - EXIT_DURATION - Duration::from_millis(500))
        );

        let exit = toast_phase(total - Duration::from_millis(80), total, AnimationMode::Normal);
        assert!(!exit.expired);
        assert!(exit.alpha > 0.0 && exit.alpha < 1.0);
        assert_eq!(exit.next_repaint, Some(Duration::ZERO));

        let done = toast_phase(total, total, AnimationMode::Normal);
        assert!(done.expired);
        assert_eq!(done.next_repaint, None);

        for mode in [AnimationMode::PowerSaving, AnimationMode::Reduced] {
            let start = toast_phase(Duration::from_millis(20), total, mode);
            assert!(!start.expired);
            assert_eq!(start.alpha, 1.0);
            assert_eq!(start.offset_y, 0.0);
            assert_eq!(start.next_repaint, Some(total - Duration::from_millis(20)));
        }
    }

    #[test]
    fn toast_position_centers_horizontally_and_clamps_on_offset_and_small_displays() {
        let work = RECT {
            left: -1920,
            top: 40,
            right: 0,
            bottom: 1080,
        };
        let pos = toast_position(work, 300, 60, 144);
        assert_eq!(pos.x, -1920 + (1920 - 300) / 2);
        assert_eq!(pos.y, 1080 - 60 - scale_dpi(BOTTOM_MARGIN_LOGICAL, 144));

        let narrow = RECT {
            left: 0,
            top: 0,
            right: 260,
            bottom: 120,
        };
        let pos = toast_position(narrow, 300, 40, 96);
        assert_eq!(pos.x, 0);
        assert!(pos.y >= 8);
    }

    #[test]
    fn rendered_toast_surface_has_transparent_corners_and_clamped_width_across_dpi() {
        let spec = ToastSpec {
            kind: ToastKind::Color(Color32::from_rgb(110, 231, 183)),
            title: "已复制非常长的提示标题名称".repeat(5),
            detail: Some("C:\\Users\\Demo\\Documents\\非常长的文件路径\\报告.pdf".repeat(3)),
            monospace_detail: false,
            duration: DEFAULT_DURATION,
            animation_mode: AnimationMode::Normal,
        };
        for dpi in [96, 120, 144, 192] {
            let surface = render_toast_surface(&spec, dpi, 2000).unwrap();
            assert_eq!(surface.height as i32, scale_dpi(PILL_HEIGHT_LOGICAL, dpi));
            assert!(surface.width as i32 <= scale_dpi(MAX_PILL_WIDTH_LOGICAL, dpi));
            assert!(surface.width as i32 >= scale_dpi(MIN_PILL_WIDTH_LOGICAL, dpi));
            // Outer corner pixel must be fully transparent (premultiplied alpha == 0).
            assert_eq!(surface.pixels()[3], 0);
            // Center pixel must be opaque inside the rounded card.
            let mid = (surface.height / 2 * surface.width + surface.width / 2) * 4;
            assert!(surface.pixels()[mid + 3] >= 240);
        }
    }

    #[test]
    fn plugin_toast_preserves_detail_and_respects_motion_and_duration() {
        let mut toast = Toast::default();
        let area = WorkArea::for_cursor(ptr::null_mut());
        use aurix_plugin_sdk::{ToastKind as Kind, ToastRequest};
        for (kind, expected, duration) in [
            (Kind::Info, ToastKind::Info, DEFAULT_DURATION),
            (Kind::Warning, ToastKind::Warning, ERROR_DURATION),
            (Kind::Success, ToastKind::Success, DEFAULT_DURATION),
            (Kind::Error, ToastKind::Error, ERROR_DURATION),
            (Kind::Color, ToastKind::Color(theme::MINT), DEFAULT_DURATION),
        ] {
            toast.plugin(
                area,
                AnimationMode::Reduced,
                ToastRequest {
                    kind,
                    title: "测试".into(),
                    detail: Some("#6EE7B7".into()),
                },
            );
            let spec = toast.last_spec.as_ref().unwrap();
            assert_eq!(spec.kind, expected);
            assert_eq!(spec.duration, duration);
            assert_eq!(spec.detail.as_deref(), Some("#6EE7B7"));
            assert_eq!(spec.animation_mode, AnimationMode::Reduced);
        }
    }

    #[test]
    fn push_replaces_active_toast_and_dismiss_clears_state() {
        let mut toast = Toast::default();
        let area = WorkArea::for_cursor(ptr::null_mut());
        toast.color(area, AnimationMode::Normal, "已复制色值", "#6EE7B7");
        let spec = toast.last_spec.as_ref().expect("active toast");
        assert_eq!(spec.title, "已复制色值");
        assert_eq!(spec.detail.as_deref(), Some("#6EE7B7"));
        assert_eq!(spec.kind, ToastKind::Color(Color32::from_rgb(110, 231, 183)));

        toast.success(
            area,
            AnimationMode::PowerSaving,
            "截图已复制到剪贴板",
            Some("1280 × 720".into()),
        );
        let spec = toast.last_spec.as_ref().expect("replaced toast");
        assert_eq!(spec.title, "截图已复制到剪贴板");
        assert_eq!(spec.detail.as_deref(), Some("1280 × 720"));
        assert_eq!(spec.kind, ToastKind::Success);
        assert_eq!(spec.animation_mode, AnimationMode::PowerSaving);

        toast.dismiss();
        assert!(toast.last_spec.is_none());
    }
}
