mod side_frames;

use side_frames::SideSurface;
use std::{
    ffi::c_void,
    io, ptr, slice,
    sync::{Arc, Mutex, Once},
};

use eframe::{
    egui,
    egui_glow::CallbackFn,
    glow::{self, HasContext},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, SetLastError, WPARAM},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, HBITMAP, HDC,
        HGDIOBJ, SelectObject,
    },
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, STYLESTRUCT, SetWindowLongPtrW, ULW_ALPHA,
            ULW_EX_NORESIZE, UPDATELAYEREDWINDOWINFO, UpdateLayeredWindowIndirect, WM_NCDESTROY,
            WM_STYLECHANGING, WS_EX_LAYERED,
        },
    },
};

const PALETTE_SUBCLASS_ID: usize = 1;

pub(crate) struct LayeredWindow {
    callback: Arc<CallbackFn>,
    side: Option<Arc<SideSurface>>,
}

impl LayeredWindow {
    pub fn new(window: HWND, preserve_style: bool) -> Self {
        // eframe runs the paint callback on the thread that owns the window.
        let window = window.addr();
        let frame = Mutex::new(None);
        let last_error = Mutex::new(None);
        let installed = Once::new();
        // Dock and Shelf use independent immediate viewports. The palette and ink
        // toolbar must always submit their final (possibly transparent) frame.
        let side = (!preserve_style).then(|| Arc::new(SideSurface::new(window)));
        let surface = side.clone();
        let callback = Arc::new(CallbackFn::new(move |info, painter| {
            let [width, height] = info.screen_size_px;
            if width == 0 || height == 0 {
                return;
            }
            let mut frame = frame.lock().unwrap();
            let result = (|| -> io::Result<()> {
                if frame
                    .as_ref()
                    .is_none_or(|bitmap: &Bitmap| bitmap.size[0] != width || bitmap.size[1] < height)
                {
                    // Keep the stride exact but grow in blocks. Shrinking the result list
                    // no longer creates a new GDI bitmap on every animation frame.
                    let capacity = height.checked_next_multiple_of(64).unwrap_or(height);
                    *frame = Some(Bitmap::new(width, capacity)?);
                }
                let bitmap = frame.as_mut().unwrap();
                let read_start = std::time::Instant::now();
                bitmap.read(painter.gl(), height);
                let read_ms = read_start.elapsed().as_secs_f32() * 1000.0;
                let pres_start = std::time::Instant::now();
                let res = bitmap.present(window as HWND, height);
                let pres_ms = pres_start.elapsed().as_secs_f32() * 1000.0;
                super::perf::record_layer(preserve_style, read_ms, pres_ms);
                res
            })();
            let mut last_error = last_error.lock().unwrap();
            if let Err(error) = result {
                let message = error.to_string();
                if last_error.as_ref() != Some(&message) {
                    eprintln!("无法合成透明窗口：{message}");
                }
                *last_error = Some(message);
            } else {
                *last_error = None;
                if let Some(surface) = &surface {
                    surface.presented([width, height]);
                }
                if preserve_style {
                    installed.call_once(|| {
                        // winit rewrites GWL_EXSTYLE after painting when it shows or hides
                        // the viewport. Keep the layered style once the first bitmap is ready.
                        if unsafe {
                            SetWindowSubclass(
                                window as HWND,
                                Some(preserve_layered_style),
                                PALETTE_SUBCLASS_ID,
                                0,
                            )
                        } == 0
                        {
                            eprintln!("无法保留命令面板的透明窗口样式");
                        }
                    });
                }
            }
        }));
        Self { callback, side }
    }

    pub fn paint(&self, ctx: &egui::Context) {
        if let Some(side) = &self.side {
            side.register(ctx);
        }
        // The debug layer paints after the panel, tooltips and other UI layers.
        ctx.debug_painter().add(egui::PaintCallback {
            rect: ctx.viewport_rect(),
            callback: self.callback.clone(),
        });
    }
}

unsafe extern "system" fn preserve_layered_style(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    subclass_id: usize,
    _reference: usize,
) -> LRESULT {
    if message == WM_STYLECHANGING && wparam as i32 == GWL_EXSTYLE {
        let style = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
        style.styleNew |= style.styleOld & WS_EX_LAYERED;
    } else if message == WM_NCDESTROY {
        unsafe { RemoveWindowSubclass(window, Some(preserve_layered_style), subclass_id) };
    }
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

pub(super) struct Bitmap {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u8,
    size: [u32; 2],
    byte_len: usize,
}

// The callback owns this memory DC and its selected bitmap. The mutex serializes all use,
// and DeleteDC/DeleteObject do not require the thread that created the memory DC.
unsafe impl Send for Bitmap {}

impl Bitmap {
    pub(super) fn new(width: u32, height: u32) -> io::Result<Self> {
        let byte_len = i32::try_from(width)
            .ok()
            .zip(i32::try_from(height).ok())
            .and_then(|(width, height)| (width as usize).checked_mul(height as usize))
            .and_then(|pixels| pixels.checked_mul(4))
            .filter(|&size| size <= isize::MAX as usize)
            .ok_or_else(|| io::Error::other("窗口位图尺寸过大"))?;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // OpenGL and a positive-height DIB both store rows bottom to top.
                biHeight: height as i32,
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
                size: [width, height],
                byte_len,
            })
        }
    }

    pub(super) fn dc(&self) -> HDC {
        self.dc
    }

    pub(super) fn pixels(&self) -> &[u8] {
        unsafe { slice::from_raw_parts(self.pixels, self.byte_len) }
    }

    pub(super) fn pixels_mut(&mut self) -> &mut [u8] {
        unsafe { slice::from_raw_parts_mut(self.pixels, self.byte_len) }
    }

    fn top_rows_mut(&mut self, height: u32) -> &mut [u8] {
        // Positive-height DIBs start at the bottom. UpdateLayeredWindow reads from
        // (0, 0) at the top, so only the tail of the allocation is the active frame.
        let [width, capacity] = self.size;
        let start = (capacity - height) as usize * width as usize * 4;
        &mut self.pixels_mut()[start..]
    }

    fn read(&mut self, gl: &glow::Context, height: u32) {
        let width = self.size[0];
        let embedded = gl.version().is_embedded;
        let pixels = self.top_rows_mut(height);
        unsafe {
            gl.read_pixels(
                0,
                0,
                width as i32,
                height as i32,
                if embedded { glow::RGBA } else { glow::BGRA },
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(pixels)),
            );
            if embedded {
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
            }
        }
    }

    fn present(&self, window: HWND, height: u32) -> io::Result<()> {
        let size = SIZE {
            cx: self.size[0] as i32,
            cy: height as i32,
        };
        let origin = POINT::default();
        // egui has already blended the frame into premultiplied color and alpha.
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        let update = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            psize: &size,
            hdcSrc: self.dc,
            pptSrc: &origin,
            pblend: &blend,
            dwFlags: ULW_ALPHA | ULW_EX_NORESIZE,
            ..Default::default()
        };
        unsafe {
            let previous = GetWindowLongPtrW(window, GWL_EXSTYLE);
            let newly_layered = previous & WS_EX_LAYERED as isize == 0;
            if newly_layered {
                SetLastError(0);
                if SetWindowLongPtrW(window, GWL_EXSTYLE, previous | WS_EX_LAYERED as isize) == 0 {
                    let error = io::Error::last_os_error();
                    if error.raw_os_error() != Some(0) {
                        return Err(error);
                    }
                }
            }
            if UpdateLayeredWindowIndirect(window, &update) == 0 {
                let error = io::Error::last_os_error();
                if newly_layered {
                    SetWindowLongPtrW(window, GWL_EXSTYLE, previous);
                }
                return Err(error);
            }
        }
        Ok(())
    }
}

impl Drop for Bitmap {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};

    #[test]
    fn smaller_frames_reuse_the_top_of_the_bottom_up_dib() {
        use windows_sys::Win32::Graphics::Gdi::GetPixel;

        let mut bitmap = Bitmap::new(5, 64).unwrap();
        bitmap.pixels_mut().fill(255);
        let frame = bitmap.top_rows_mut(3);
        assert_eq!(frame.len(), 5 * 3 * 4);
        frame.fill(0);
        frame[0..4].copy_from_slice(&[0, 0, 255, 255]);
        assert_eq!(unsafe { GetPixel(bitmap.dc(), 0, 0) }, 0);
        assert_eq!(unsafe { GetPixel(bitmap.dc(), 0, 2) }, 0x0000ff);
        assert_eq!(unsafe { GetPixel(bitmap.dc(), 0, 3) }, 0xffffff);
    }

    #[test]
    fn native_style_rewrite_keeps_the_layered_flag() {
        let class = "STATIC\0".encode_utf16().collect::<Vec<_>>();
        unsafe {
            let window = CreateWindowExW(
                WS_EX_LAYERED,
                class.as_ptr(),
                ptr::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            assert!(!window.is_null(), "{}", io::Error::last_os_error());
            let installed =
                SetWindowSubclass(window, Some(preserve_layered_style), PALETTE_SUBCLASS_ID, 0);
            SetWindowLongPtrW(window, GWL_EXSTYLE, 0);
            let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
            DestroyWindow(window);

            assert_ne!(installed, 0);
            assert_ne!(style & WS_EX_LAYERED as isize, 0);
        }
    }
}
