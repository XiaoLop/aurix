//! Resizable egui panels. The launcher, Dock and Shelf use LayeredWindow directly.
use std::{cell::RefCell, collections::HashMap, io, ptr, rc::Rc, sync::Arc};

use eframe::{egui, egui_glow::CallbackFn};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::{
        Gdi::{SetWindowRgn, WindowFromDC},
        OpenGL::wglGetCurrentDC,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GetClientRect, GetWindowLongPtrW, IsIconic, IsZoomed, SetWindowLongPtrW,
            WM_NCDESTROY, WS_EX_LAYERED,
        },
    },
};

use super::{LayeredFrame, preserve_layered_style};
use crate::platform::{apply_popup_region, enable_redirection_alpha};

enum Surface {
    Dwm,
    Layered(LayeredFrame),
    Region(Option<(i32, i32, u32)>),
}

// A detached plugin's viewport id can outlive its HWND. Release the bitmap on
// native destruction, even while egui keeps the viewport's UI state.
thread_local! {
    static SURFACES: RefCell<HashMap<HWND, Rc<RefCell<Surface>>>> = RefCell::default();
}

unsafe extern "system" fn release_surface(
    window: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        SURFACES.with_borrow_mut(|surfaces| surfaces.remove(&window));
        unsafe { RemoveWindowSubclass(window, Some(release_surface), id) };
    }
    unsafe { DefSubclassProc(window, msg, w, l) }
}

fn surface_for(window: HWND) -> Rc<RefCell<Surface>> {
    if let Some(surface) = SURFACES.with_borrow(|surfaces| surfaces.get(&window).cloned()) {
        return surface;
    }
    let alpha = enable_redirection_alpha(window);
    if unsafe { SetWindowSubclass(window, Some(release_surface), 1, 0) } == 0 {
        // Without lifetime tracking we cannot safely retain a bitmap or the layered style.
        return Rc::new(RefCell::new(if alpha {
            Surface::Dwm
        } else {
            Surface::Region(None)
        }));
    }
    let surface = Rc::new(RefCell::new(if alpha {
        Surface::Dwm
    } else {
        Surface::Layered(LayeredFrame::default())
    }));
    SURFACES.with_borrow_mut(|surfaces| surfaces.insert(window, surface.clone()));
    surface
}

fn stop_layering(window: HWND) {
    unsafe {
        RemoveWindowSubclass(window, Some(preserve_layered_style), 1);
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        if style & WS_EX_LAYERED as isize != 0 {
            SetWindowLongPtrW(window, GWL_EXSTYLE, style & !(WS_EX_LAYERED as isize));
        }
    }
}

impl Surface {
    fn paint(
        &mut self,
        window: HWND,
        radius: u8,
        size: [u32; 2],
        present: impl FnOnce(&mut LayeredFrame) -> io::Result<()>,
    ) {
        if matches!(self, Self::Dwm) || size.contains(&0) || unsafe { IsIconic(window) } != 0 {
            return;
        }
        // Maximized panels are opaque. Their non-client strip also makes the
        // client bitmap smaller than the HWND, which ULW_EX_NORESIZE rejects.
        if unsafe { IsZoomed(window) } != 0 {
            match self {
                Self::Layered(frame) if frame.0.is_some() => {
                    stop_layering(window);
                    *frame = LayeredFrame::default();
                }
                Self::Region(cache) if cache.is_some() => {
                    if unsafe { SetWindowRgn(window, ptr::null_mut(), 1) } != 0 {
                        *cache = None;
                    }
                }
                _ => {}
            }
            return;
        }
        if let Self::Layered(frame) = self {
            // Ignore stale frames during interactive resize or a DPI change.
            let mut client = RECT::default();
            if unsafe { GetClientRect(window, &mut client) } == 0
                || [client.right as u32, client.bottom as u32] != size
            {
                return;
            }
            let first = frame.0.is_none();
            match present(frame) {
                Ok(()) => {
                    if first {
                        unsafe { SetWindowSubclass(window, Some(preserve_layered_style), 1, 0) };
                    }
                    return;
                }
                Err(error) => {
                    eprintln!("分层窗口合成失败，改用圆角裁剪：{error}");
                    stop_layering(window);
                    *self = Self::Region(None);
                }
            }
        }
        if let Self::Region(cache) = self {
            apply_popup_region(window, radius, cache);
        }
    }
}

pub(crate) fn round_viewport(ctx: &egui::Context, radius: u8) {
    ctx.debug_painter().add(egui::PaintCallback {
        rect: ctx.viewport_rect(),
        callback: Arc::new(CallbackFn::new(move |info, painter| {
            // Resolve the actual viewport during painting. Plugins can share a title.
            let window = unsafe { WindowFromDC(wglGetCurrentDC()) };
            if !window.is_null() {
                let size = info.screen_size_px;
                surface_for(window)
                    .borrow_mut()
                    .paint(window, radius, size, |frame| {
                        frame.present(window, size, painter.gl())
                    });
            }
        })),
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::layered_window::Bitmap;
    use windows_sys::{
        Win32::{
            Graphics::Gdi::{CreateRectRgn, DeleteObject, GetWindowRgn, PtInRegion},
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, GWL_STYLE, WS_MAXIMIZE, WS_POPUP,
            },
        },
        core::w,
    };

    #[test]
    fn layered_panel_falls_back_to_a_region_only_on_present_failure() {
        let window = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                160,
                100,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            )
        };
        assert!(!window.is_null(), "{}", io::Error::last_os_error());
        let surface = surface_for(window);
        let size = [160, 100];
        let layered =
            || unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) & WS_EX_LAYERED as isize != 0 };
        {
            let mut surface = surface.borrow_mut();
            *surface = Surface::Dwm;
            surface.paint(window, 16, size, |_| panic!("DWM must skip readback"));
            *surface = Surface::Layered(LayeredFrame::default());
            surface.paint(window, 16, [159, 100], |_| panic!("stale frame"));
            let present = |frame: &mut LayeredFrame| {
                let bitmap = frame.0.insert(Bitmap::new(160, 128)?);
                bitmap.present(window, size[1])
            };
            surface.paint(window, 16, size, present);
            assert!(layered());
            // Toggle the native state without showing or activating a test window.
            let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) };
            unsafe { SetWindowLongPtrW(window, GWL_STYLE, style | WS_MAXIMIZE as isize) };
            surface.paint(window, 16, size, |_| panic!("maximized must skip readback"));
            assert!(!layered());
            unsafe { SetWindowLongPtrW(window, GWL_STYLE, style) };
            surface.paint(window, 16, size, present);
            assert!(layered());
            surface.paint(window, 16, size, |_| Err(io::Error::other("test failure")));
            assert!(!layered());
            surface.paint(window, 16, size, |_| panic!("region must skip readback"));
        }
        unsafe {
            let region = CreateRectRgn(0, 0, 0, 0);
            assert_ne!(GetWindowRgn(window, region), 0);
            assert_eq!(PtInRegion(region, 0, 0), 0);
            assert_ne!(PtInRegion(region, 80, 50), 0);
            DeleteObject(region);
            DestroyWindow(window);
        }
        assert_eq!(Rc::strong_count(&surface), 1);
    }
}
