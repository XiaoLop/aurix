use std::{ffi::c_void, io, ptr, slice};

use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, ANTIALIASED_QUALITY, BI_RGB, BITMAPINFO, BITMAPINFOHEADER,
        BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, CreateFontW, DIB_RGB_COLORS,
        DT_CALCRECT, DT_SINGLELINE, DeleteDC, DeleteObject, DrawTextW, GdiFlush, GetMonitorInfoW,
        HBITMAP, HDC, HFONT, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
        SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    },
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{ULW_ALPHA, ULW_EX_NORESIZE, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect},
    },
};
use windows_sys::core::w;

use aurix_plugin_sdk::theme;

// Windows surfaces consume opaque RGB rather than egui's premultiplied RGBA.
const fn rgb(color: eframe::egui::Color32) -> [u8; 3] {
    [color.r(), color.g(), color.b()]
}

pub(super) const BUTTON: [u8; 3] = rgb(theme::BUTTON_BG);
pub(super) const ON_MINT: [u8; 3] = rgb(theme::ON_MINT);
pub(super) const BG: [u8; 3] = rgb(theme::ISLAND_BG);
pub(super) const SURFACE: [u8; 3] = rgb(theme::ISLAND_SURFACE);
pub(super) const HOVER: [u8; 3] = rgb(theme::ISLAND_HOVER);
pub(super) const BORDER: [u8; 3] = [61, 63, 70];
pub(super) const TEXT: [u8; 3] = rgb(theme::TEXT);
pub(super) const MUTED: [u8; 3] = rgb(theme::MUTED);
pub(super) const DIM: [u8; 3] = rgb(theme::DIM);
pub(super) const MINT: [u8; 3] = rgb(theme::MINT);
pub(super) const CYAN: [u8; 3] = rgb(theme::CYAN);
pub(super) const AMBER: [u8; 3] = rgb(theme::AMBER);
pub(super) const CORAL: [u8; 3] = rgb(theme::CORAL);

pub(super) fn scale_dpi(value: i32, dpi: i32) -> i32 {
    (value * dpi + 48) / 96
}

pub(super) fn dpi_for_point(pt: POINT) -> i32 {
    let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    dpi_for_monitor(monitor)
}

pub(super) fn work_area_for_point(pt: POINT) -> RECT {
    let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
        info.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        }
    }
}

fn dpi_for_monitor(monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR) -> i32 {
    let (mut dpi_x, mut dpi_y) = (96_u32, 96_u32);
    if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } < 0 {
        96
    } else {
        dpi_x.max(72) as i32
    }
}

pub(super) struct UiFonts {
    pub title: HFONT,
    pub body: HFONT,
    pub small: HFONT,
}

impl UiFonts {
    pub fn new(dpi: i32) -> Self {
        let make = |size: i32, weight: i32| unsafe {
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

impl Drop for UiFonts {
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

pub(crate) struct TopDownSurface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u8,
    pub width: usize,
    pub height: usize,
    byte_len: usize,
}

impl TopDownSurface {
    pub fn new(width: u32, height: u32) -> io::Result<Self> {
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

    pub fn dc(&self) -> HDC {
        self.dc
    }

    pub fn pixels(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.pixels, self.byte_len) }
    }

    pub fn pixels_mut(&mut self) -> &mut [u8] {
        unsafe { slice::from_raw_parts_mut(self.pixels, self.byte_len) }
    }

    pub fn set_pixel_premul(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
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

    pub fn fill_solid(&mut self, rgb: [u8; 3]) {
        for px in self.pixels_mut().chunks_exact_mut(4) {
            px[0] = rgb[2];
            px[1] = rgb[1];
            px[2] = rgb[0];
            px[3] = 255;
        }
    }

    pub fn fill_rect_solid(&mut self, rect: RECT, rgb: [u8; 3]) {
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

    pub fn fill_rect_outline(&mut self, rect: RECT, fill: [u8; 3], border: [u8; 3]) {
        self.fill_rect_solid(rect, border);
        let inner = RECT {
            left: rect.left + 1,
            top: rect.top + 1,
            right: rect.right - 1,
            bottom: rect.bottom - 1,
        };
        self.fill_rect_solid(inner, fill);
    }

    pub fn fill_circle(&mut self, cx: i32, cy: i32, radius: i32, rgb: [u8; 3]) {
        let r_f = radius as f32;
        for y in (cy - radius - 1).max(0)..=(cy + radius + 1).min(self.height as i32 - 1) {
            for x in (cx - radius - 1).max(0)..=(cx + radius + 1).min(self.width as i32 - 1) {
                let dx = (x - cx) as f32;
                let dy = (y - cy) as f32;
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = (r_f + 0.5 - dist).clamp(0.0, 1.0);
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

    pub fn fill_rounded_rect(&mut self, rect: RECT, radius: i32, fill: [u8; 3], stroke: [u8; 3]) {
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

    pub fn draw_text(&self, font: HFONT, text: &str, mut rect: RECT, rgb: [u8; 3], flags: u32) {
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

    pub fn measure_text(&self, font: HFONT, text: &str) -> SIZE {
        let wide: Vec<u16> = text.encode_utf16().collect();
        if wide.is_empty() {
            return SIZE::default();
        }
        let mut rect = RECT::default();
        unsafe {
            let old_font = SelectObject(self.dc, font);
            DrawTextW(
                self.dc,
                wide.as_ptr(),
                wide.len() as i32,
                &mut rect,
                DT_CALCRECT | DT_SINGLELINE,
            );
            SelectObject(self.dc, old_font);
        }
        SIZE {
            cx: rect.right - rect.left,
            cy: rect.bottom - rect.top,
        }
    }

    pub fn apply_rounded_card_mask(&mut self, radius: i32, card_alpha: u8, rim_rgba: [u8; 4]) {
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

    /// Composite this premultiplied top-down surface onto a bottom-up 32-bit DIB buffer.
    pub fn blit_premul_onto_bottom_up(
        &self,
        dst_pixels: &mut [u8],
        dst_w: usize,
        dst_h: usize,
        dst_x: i32,
        dst_y: i32,
        clip: Option<RECT>,
    ) {
        unsafe { GdiFlush() };
        let clip_rect = clip.unwrap_or(RECT {
            left: 0,
            top: 0,
            right: dst_w as i32,
            bottom: dst_h as i32,
        });
        let x0 = dst_x.max(clip_rect.left).max(0);
        let y0 = dst_y.max(clip_rect.top).max(0);
        let x1 = (dst_x + self.width as i32)
            .min(clip_rect.right)
            .min(dst_w as i32);
        let y1 = (dst_y + self.height as i32)
            .min(clip_rect.bottom)
            .min(dst_h as i32);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let src = self.pixels();
        for dy in y0..y1 {
            let sy = (dy - dst_y) as usize;
            let dst_row = dst_h - 1 - dy as usize;
            for dx in x0..x1 {
                let sx = (dx - dst_x) as usize;
                let s_idx = (sy * self.width + sx) * 4;
                let sa = src[s_idx + 3];
                if sa == 0 {
                    continue;
                }
                let d_idx = (dst_row * dst_w + dx as usize) * 4;
                if sa == 255 {
                    dst_pixels[d_idx] = src[s_idx];
                    dst_pixels[d_idx + 1] = src[s_idx + 1];
                    dst_pixels[d_idx + 2] = src[s_idx + 2];
                    dst_pixels[d_idx + 3] = 255;
                } else {
                    let inv_a = u16::from(255 - sa);
                    dst_pixels[d_idx] = src[s_idx]
                        .saturating_add(((u16::from(dst_pixels[d_idx]) * inv_a + 127) / 255) as u8);
                    dst_pixels[d_idx + 1] = src[s_idx + 1]
                        .saturating_add(((u16::from(dst_pixels[d_idx + 1]) * inv_a + 127) / 255) as u8);
                    dst_pixels[d_idx + 2] = src[s_idx + 2]
                        .saturating_add(((u16::from(dst_pixels[d_idx + 2]) * inv_a + 127) / 255) as u8);
                    dst_pixels[d_idx + 3] = 255;
                }
            }
        }
    }

    pub fn present(&self, window: HWND, position: POINT) -> io::Result<()> {
        self.present_alpha(window, position, 255, true)
    }

    pub fn present_alpha(
        &self,
        window: HWND,
        position: POINT,
        source_alpha: u8,
        no_resize: bool,
    ) -> io::Result<()> {
        let size = SIZE {
            cx: self.width as i32,
            cy: self.height as i32,
        };
        let src = POINT::default();
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: source_alpha,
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
            dwFlags: if no_resize {
                ULW_ALPHA | ULW_EX_NORESIZE
            } else {
                ULW_ALPHA
            },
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

pub(super) fn rounded_box_sdf(x: i32, y: i32, w: f32, h: f32, r: f32) -> f32 {
    let half_w = w * 0.5;
    let half_h = h * 0.5;
    let px = (x as f32 + 0.5 - half_w).abs() - (half_w - r);
    let py = (y as f32 + 0.5 - half_h).abs() - (half_h - r);
    let out_dist = (px.max(0.0).powi(2) + py.max(0.0).powi(2)).sqrt();
    let in_dist = px.max(py).min(0.0);
    out_dist + in_dist - r
}

pub(super) fn blend_u8(bg: u8, fg: u8, t: f32) -> u8 {
    ((f32::from(bg) * (1.0 - t) + f32::from(fg) * t)
        .round()
        .clamp(0.0, 255.0)) as u8
}

pub(super) fn clamp_i32(value: i32, min: i32, max: i32) -> i32 {
    if min >= max {
        min
    } else {
        value.clamp(min, max)
    }
}

pub(super) fn point_in_rect(pt: POINT, rect: RECT) -> bool {
    pt.x >= rect.left && pt.x < rect.right && pt.y >= rect.top && pt.y < rect.bottom
}

pub(super) fn rects_intersect(a: RECT, b: RECT) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

pub(super) fn eq_point(a: POINT, b: POINT) -> bool {
    a.x == b.x && a.y == b.y
}

pub(super) fn eq_rect(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}
