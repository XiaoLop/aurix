use std::ptr;

use eframe::egui::{Pos2, Rect, Vec2, vec2};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
    },
    UI::{
        HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI},
        WindowsAndMessaging::{
            GetCursorPos, GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
        },
    },
};

#[derive(Clone, Copy)]
pub struct WorkArea {
    bounds: RECT,
    scale: f32,
}

impl WorkArea {
    pub(crate) fn for_cursor(window: HWND) -> Self {
        Self::cursor_bounds(window, false)
    }

    pub(super) fn cursor_bounds(window: HWND, full: bool) -> Self {
        let mut cursor = POINT::default();
        let monitor = unsafe {
            if GetCursorPos(&mut cursor) != 0 {
                MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST)
            }
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return Self::new(
                RECT {
                    left: 0,
                    top: 0,
                    right: 1280,
                    bottom: 720,
                },
                96,
            );
        }
        let (mut dpi_x, mut dpi_y) = (0, 0);
        if unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } < 0
            || dpi_x == 0
        {
            dpi_x = unsafe { GetDpiForWindow(window) }.max(96);
        }
        Self::new(if full { info.rcMonitor } else { info.rcWork }, dpi_x)
    }

    fn new(bounds: RECT, dpi: u32) -> Self {
        Self {
            bounds,
            scale: dpi as f32 / 96.0,
        }
    }

    pub fn logical(self) -> Rect {
        Rect::from_min_size(
            Pos2::ZERO,
            vec2(
                (self.bounds.right - self.bounds.left) as f32 / self.scale,
                (self.bounds.bottom - self.bounds.top) as f32 / self.scale,
            ),
        )
    }

    pub(crate) fn dpi(self) -> i32 {
        (self.scale * 96.0).round().max(72.0) as i32
    }

    pub(crate) fn physical_rect(self) -> RECT {
        self.bounds
    }

    pub fn cursor(self) -> Option<Pos2> {
        let mut p = POINT::default();
        (unsafe { GetCursorPos(&mut p) } != 0).then(|| {
            Pos2::new(
                (p.x - self.bounds.left) as f32 / self.scale,
                (p.y - self.bounds.top) as f32 / self.scale,
            )
        })
    }
    pub(crate) fn physical(self, position: Pos2) -> (i32, i32) {
        (
            self.bounds.left + (position.x * self.scale).round() as i32,
            self.bounds.top + (position.y * self.scale).round() as i32,
        )
    }

    pub(crate) fn place(self, window: HWND, position: Pos2, size: Option<Vec2>) {
        let mut current = RECT::default();
        if unsafe { GetWindowRect(window, &mut current) } == 0 {
            return;
        }
        let (x, y) = self.physical(position);
        let (mut width, mut height) = (current.right - current.left, current.bottom - current.top);
        let mut flags = SWP_NOACTIVATE | SWP_NOZORDER;
        if let Some(size) = size {
            width = (size.x * self.scale).round() as i32;
            height = (size.y * self.scale).round() as i32;
        } else {
            flags |= SWP_NOSIZE;
        }

        if current.left != x
            || current.top != y
            || current.right != x + width
            || current.bottom != y + height
        {
            // Viewport positions are converted using the window's current DPI. Passing
            // pixels lets us move directly between monitors with different scales.
            unsafe { SetWindowPos(window, ptr::null_mut(), x, y, width, height, flags) };
        }
    }

    pub fn place_named(self, title: &[u16], position: Pos2) -> bool {
        let window = super::find_process_window(title);
        if window.is_null() {
            return false;
        }
        self.place(window, position, None);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_negative_desktop_origin_and_scales_from_work_area() {
        let area = WorkArea::new(
            RECT {
                left: -1920,
                top: 60,
                right: 0,
                bottom: 1080,
            },
            144,
        );
        assert_eq!(area.logical().size(), vec2(1280.0, 680.0));
        assert_eq!(area.physical(Pos2::new(350.0, 8.0)), (-1395, 72));

        let area = WorkArea::new(
            RECT {
                left: 1920,
                top: -1620,
                right: 4480,
                bottom: -48,
            },
            192,
        );
        assert_eq!(area.logical().size(), vec2(1280.0, 786.0));
        assert_eq!(area.physical(Pos2::new(0.0, 8.0)), (1920, -1604));
    }
}
