//! Non-activating DWM thumbnail. The compositor owns the live image.
use super::{WindowTarget, WorkArea};
use eframe::egui::{Context, Pos2, Rect, Vec2, pos2, vec2};
use std::{
    ptr,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, RECT, SIZE},
        Graphics::Dwm::*,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

const SS_BLACKRECT: u32 = 4;
const DELAY: Duration = Duration::from_millis(300);
const SWITCH_DELAY: Duration = Duration::from_millis(80);
const CROSSING_GRACE: Duration = Duration::from_millis(180);

#[derive(Default)]
pub(crate) struct DockPreview {
    pending: Option<(WindowTarget, Instant)>,
    live: Option<Thumbnail>,
    // Carry preview intent across the gap between icons, not the previous window's pixels.
    warm_until: Option<Instant>,
    failed: bool,
}

impl DockPreview {
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn failed(&self) -> bool {
        self.failed
    }

    fn change_target(&mut self, now: Instant, target: Option<WindowTarget>) {
        if self.pending.map(|(previous, _)| previous) == target {
            return;
        }
        if self.live.take().is_some() {
            self.warm_until = Some(now + CROSSING_GRACE);
        }
        self.failed = false;
        let delay = if self.warm_until.is_some_and(|until| now < until) {
            SWITCH_DELAY
        } else {
            DELAY
        };
        self.pending = target.map(|target| (target, now + delay));
    }

    pub fn update(&mut self, ctx: &Context, area: WorkArea, hover: Option<(WindowTarget, Pos2)>) {
        let now = Instant::now();
        self.change_target(now, hover.map(|(target, _)| target));
        let Some((target, anchor)) = hover else { return };
        let (_, due) = self.pending.unwrap();
        if now < due {
            crate::request_repaint_in(ctx, due - now);
            return;
        }
        if self.failed {
            return;
        }
        let Some(source) = target.preview_handle() else {
            self.clear();
            return;
        };
        if self.live.is_none() {
            self.live = Thumbnail::new(source);
        }
        if !self
            .live
            .as_mut()
            .is_some_and(|preview| preview.place(area, anchor))
        {
            self.live = None;
            self.failed = true;
        }
    }
}

fn fitted(area: Rect, anchor: Pos2, source: Vec2) -> Option<Rect> {
    let available = vec2(
        (area.right() - anchor.x - 8.).min(312.),
        (area.height() - 16.).min(200.),
    );
    if available.min_elem() < 1. || source.min_elem() < 1. {
        return None;
    }
    let size = source * (available.x / source.x).min(available.y / source.y);
    let top = (anchor.y - size.y / 2.).clamp(
        area.top() + 8.,
        (area.bottom() - size.y - 8.).max(area.top() + 8.),
    );
    Some(Rect::from_min_size(pos2(anchor.x, top), size))
}

struct Thumbnail {
    window: HWND,
    id: isize,
    last: Option<(i32, i32, i32, i32)>,
}
impl Thumbnail {
    fn new(source: HWND) -> Option<Self> {
        // Standard static control as a borderless top-level destination, hidden until ready.
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP | SS_BLACKRECT,
                0,
                0,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if window.is_null() {
                return None;
            }
            let mut id = 0;
            if DwmRegisterThumbnail(window, source, &mut id) < 0 {
                DestroyWindow(window);
                return None;
            }
            let corners = DWMWCP_ROUND;
            DwmSetWindowAttribute(
                window,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                ptr::from_ref(&corners).cast(),
                size_of_val(&corners) as u32,
            );
            Some(Self {
                window,
                id,
                last: None,
            })
        }
    }

    fn place(&mut self, area: WorkArea, anchor: Pos2) -> bool {
        let mut source = SIZE::default();
        if unsafe { DwmQueryThumbnailSourceSize(self.id, &mut source) } < 0 {
            return false;
        }
        let Some(rect) = fitted(
            area.logical(),
            anchor,
            vec2(source.cx as f32, source.cy as f32),
        ) else {
            return false;
        };
        let (x, y) = area.physical(rect.min);
        let (right, bottom) = area.physical(rect.max);
        let bounds = (x, y, right - x, bottom - y);
        if self.last == Some(bounds) {
            return true;
        }
        let (_, _, width, height) = bounds;
        if width < 5 || height < 5 {
            return false;
        }
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_VISIBLE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY,
            rcDestination: RECT {
                left: 1,
                top: 1,
                right: width - 1,
                bottom: height - 1,
            },
            opacity: 255,
            fVisible: 1,
            ..Default::default()
        };
        unsafe {
            if SetWindowPos(
                self.window,
                HWND_TOPMOST,
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE,
            ) == 0
                || DwmUpdateThumbnailProperties(self.id, &props) < 0
            {
                return false;
            }
            if self.last.is_none() {
                ShowWindow(self.window, SW_SHOWNOACTIVATE);
            }
        }
        self.last = Some(bounds);
        true
    }
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        unsafe {
            DwmUnregisterThumbnail(self.id);
            DestroyWindow(self.window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a composited Windows desktop"]
    fn native_preview_opens_without_focus_and_releases_window() {
        unsafe {
            let source = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP | SS_BLACKRECT,
                0,
                0,
                640,
                360,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            assert!(!source.is_null());
            let foreground = GetForegroundWindow();
            let mut thumbnail = Thumbnail::new(source).expect("register DWM thumbnail");
            let window = thumbnail.window;
            assert!(thumbnail.place(WorkArea::for_cursor(source), pos2(90., 240.)));
            assert_ne!(IsWindowVisible(window), 0);
            assert_eq!(GetForegroundWindow(), foreground);
            drop(thumbnail);
            assert_eq!(IsWindow(window), 0);
            DestroyWindow(source);
        }
    }
    #[test]
    fn preview_fits_at_screen_edges() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(390., 320.));
        for y in [0., 160., 320.] {
            for size in [vec2(1920., 1080.), vec2(900., 1600.)] {
                let r = fitted(area, pos2(90., y), size).unwrap();
                assert!(area.contains_rect(r) && r.left() == 90.);
                assert!((r.width() / r.height() - size.x / size.y).abs() < 0.001);
            }
        }
        assert!(fitted(area, pos2(90., 40.), Vec2::ZERO).is_none());
    }
    #[test]
    fn preview_switch_only_accelerates_after_a_live_preview() {
        let mut preview = DockPreview::default();
        let now = Instant::now();
        let a = WindowTarget::for_test(1);
        let b = WindowTarget::for_test(2);
        preview.change_target(now, Some(a));
        preview.change_target(now, Some(b));
        assert_eq!(preview.pending, Some((b, now + DELAY)));
        preview.warm_until = Some(now + CROSSING_GRACE);
        preview.change_target(now, None);
        preview.change_target(now, Some(a));
        assert_eq!(preview.pending, Some((a, now + SWITCH_DELAY)));
        preview.change_target(now + SWITCH_DELAY, Some(a));
        assert_eq!(preview.pending, Some((a, now + SWITCH_DELAY)));
        preview.change_target(now + CROSSING_GRACE, Some(b));
        assert_eq!(preview.pending, Some((b, now + CROSSING_GRACE + DELAY)));
        preview.clear();
        assert!(preview.warm_until.is_none());
    }

    #[test]
    fn hover_is_delayed_and_cancelled_on_leave() {
        let mut preview = DockPreview::default();
        let area = WorkArea::for_cursor(ptr::null_mut());
        let ctx = Context::default();
        for i in [1, 2] {
            let target = WindowTarget::for_test(i);
            preview.update(&ctx, area, Some((target, Pos2::ZERO)));
            assert_eq!(preview.pending.unwrap().0, target);
            assert!(preview.live.is_none());
        }
        preview.update(&ctx, area, None);
        assert!(preview.pending.is_none());
    }
}
