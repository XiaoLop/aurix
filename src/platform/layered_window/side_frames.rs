//! Windows retains the last successfully submitted layered bitmap when an HWND moves.
//! Compare the complete side-panel paint list *after* tooltips and overlays, before
//! tessellation. Input, viewport commands and texture uploads still run every pass.
use std::sync::{Arc, Mutex};

use eframe::egui::{self, ViewportId, ViewportIdMap, epaint::ClippedShape};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, WS_EX_LAYERED},
};

pub(super) struct SideSurface {
    window: usize,
    presented_size: Mutex<Option<[u32; 2]>>,
}

impl SideSurface {
    pub fn new(window: usize) -> Self {
        Self {
            window,
            presented_size: Mutex::new(None),
        }
    }

    pub fn register(self: &Arc<Self>, ctx: &egui::Context) {
        let id = ctx.viewport_id();
        if id != ViewportId::ROOT {
            let plugin = ctx.plugin_or_default::<SideFrames>();
            plugin.lock().frames.entry(id).or_default().surface = Some(self.clone());
        }
    }

    pub fn presented(&self, size: [u32; 2]) {
        *self.presented_size.lock().unwrap() = Some(size);
    }

    fn still_layered(&self) -> bool {
        let Some([w, h]) = *self.presented_size.lock().unwrap() else {
            return false;
        };
        let hwnd = self.window as HWND;
        let mut rect = RECT::default();
        // winit may rewrite the extended style on show, or resize the native window
        // before egui receives the new logical viewport size.
        unsafe {
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_LAYERED as isize != 0
                && GetWindowRect(hwnd, &mut rect) != 0
                && rect.right - rect.left == w as i32
                && rect.bottom - rect.top == h as i32
        }
    }
}

#[derive(Default)]
struct Frame {
    surface: Option<Arc<SideSurface>>,
    scale: f32,
    shapes: Vec<ClippedShape>,
}

#[derive(Default)]
struct SideFrames {
    viewport: ViewportId,
    frames: ViewportIdMap<Frame>,
}

impl egui::Plugin for SideFrames {
    fn debug_name(&self) -> &'static str {
        "AURIX side windows"
    }

    fn on_end_pass(&mut self, ctx: &egui::Context) {
        self.viewport = ctx.viewport_id();
    }

    fn output_hook(&mut self, output: &mut egui::FullOutput) {
        // Textures (including the font atlas) are shared by all egui viewports.
        if !output.textures_delta.is_empty() {
            super::super::perf::record_tex_invalidation();
            for frame in self.frames.values_mut() {
                frame.shapes.clear();
            }
        }
        let Some(frame) = self.frames.get_mut(&self.viewport) else {
            return;
        };
        let Some(surface) = frame.surface.take() else {
            // The native viewport is kept alive while hidden, without a paint callback.
            self.frames.remove(&self.viewport);
            return;
        };
        if output.platform_output.requested_discard() {
            frame.shapes.clear();
            return;
        }
        // Shape equality also checks clip regions and the identity of the GL callback.
        if frame.scale == output.pixels_per_point
            && frame.shapes == output.shapes
            && surface.still_layered()
        {
            output.shapes.clear();
        } else {
            // A skipped callback or failed present must never count as a hit.
            *surface.presented_size.lock().unwrap() = None;
            frame.scale = output.pixels_per_point;
            frame.shapes.clone_from(&output.shapes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::LayeredWindow;
    use egui::{Color32, Pos2, Rect, TextureId, pos2, vec2};
    use windows_sys::{
        Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, SetWindowLongPtrW, WS_POPUP,
        },
        core::w,
    };

    #[test]
    fn only_reuse_a_successful_unchanged_side_frame() {
        let window = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED,
                w!("STATIC"),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                96,
                96,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!window.is_null());
        let ctx = egui::Context::default();
        let side = LayeredWindow::new(window, false);
        let surface = side.side.as_ref().unwrap();
        let id = ViewportId::from_hash_of("test-side");
        let draw = |visible, label: &str, scale| {
            let mut input = egui::RawInput {
                viewport_id: id,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(96., 96.))),
                ..Default::default()
            };
            input
                .viewports
                .entry(id)
                .or_default()
                .native_pixels_per_point = Some(scale);
            ctx.run(input, |ctx| {
                if visible {
                    side.paint(ctx);
                }
                ctx.layer_painter(egui::LayerId::background()).text(
                    pos2(8., 8.),
                    egui::Align2::LEFT_TOP,
                    label,
                    egui::FontId::default(),
                    Color32::WHITE,
                );
            })
            .shapes
            .is_empty()
        };
        assert!(!draw(true, "AB", 1.));
        assert!(!draw(true, "AB", 1.), "no successful callback");
        surface.presented([96, 96]);
        assert!(draw(true, "AB", 1.));
        assert!(!draw(true, "BA", 1.), "text changed");
        surface.presented([96, 96]);
        assert!(draw(true, "BA", 1.));
        // An upload/free reported by a different viewport invalidates both side scenes.
        let mut other = egui::FullOutput::default();
        other.textures_delta.free.push(TextureId::Managed(7));
        ctx.with_plugin::<SideFrames, _>(|frames| {
            frames.viewport = ViewportId::ROOT;
            egui::Plugin::output_hook(frames, &mut other);
        });
        assert!(!draw(true, "BA", 1.));
        surface.presented([96, 96]);
        assert!(!draw(true, "BA", 1.5), "DPI changed");
        surface.presented([48, 48]);
        assert!(!draw(true, "BA", 1.5), "native size changed");
        surface.presented([96, 96]);
        assert!(!draw(false, "BA", 1.5));
        assert!(!draw(true, "BA", 1.5), "hidden and reopened");
        surface.presented([96, 96]);
        assert!(draw(true, "BA", 1.5));
        unsafe { SetWindowLongPtrW(window, GWL_EXSTYLE, 0) };
        assert!(!draw(true, "BA", 1.5), "style lost");
        unsafe { DestroyWindow(window) };
    }
}
