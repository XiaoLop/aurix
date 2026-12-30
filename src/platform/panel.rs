//! Native maximize for borderless egui and WebView windows.
use eframe::egui::Color32;
use std::ptr;
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{
            Dwm::{
                DWMNCRP_DISABLED, DWMWA_NCRENDERING_POLICY, DWMWA_TRANSITIONS_FORCEDISABLED,
                DwmSetWindowAttribute,
            },
            Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, ClientToScreen, DIB_RGB_COLORS, GetWindowDC,
                ReleaseDC, SRCCOPY, StretchDIBits,
            },
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

// Physical pixels. A monitor-sized OpenGL client can stall presentation on
// entry and exit. Keep the entire native window and paint its last two rows
// as non-client chrome, even when the auto-hidden taskbar reserves no space.
const FRAME_HEIGHT: i32 = 2;
// Undocumented Win32 messages used by uxtheme/user32 to paint the classic caption
// and frame when DWM non-client rendering is disabled, bypassing WM_NCPAINT and
// WM_NCACTIVATE(lParam = -1).
const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
const WM_NCUAHDRAWFRAME: u32 = 0x00AF;
const FRAMELESS_SUBCLASS_ID: usize = 2;

fn trace_panel(h: HWND, tag: &str, msg: u32, w: WPARAM, l: LPARAM) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    if COUNT.fetch_add(1, Ordering::Relaxed) >= 300 {
        return;
    }
    let (style, ex_style, zoomed, iconic, visible, wr, cr) = unsafe {
        let mut wr = RECT::default();
        let mut cr = RECT::default();
        GetWindowRect(h, &mut wr);
        GetClientRect(h, &mut cr);
        (
            GetWindowLongPtrW(h, GWL_STYLE) as u32,
            GetWindowLongPtrW(h, GWL_EXSTYLE) as u32,
            IsZoomed(h),
            IsIconic(h),
            IsWindowVisible(h),
            wr,
            cr,
        )
    };
    let line = format!(
        "{tag} h={h:?} msg=0x{msg:04x} w=0x{w:x} l=0x{l:x} st=0x{style:08x} ex=0x{ex_style:08x} z={zoomed} i={iconic} v={visible} wr={}x{} cr={}x{}\n",
        wr.right - wr.left,
        wr.bottom - wr.top,
        cr.right - cr.left,
        cr.bottom - cr.top,
    );
    if let Some(dir) = crate::platform::data_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("panel-trace.log"))
            .and_then(|mut f| std::io::Write::write_all(&mut f, line.as_bytes()));
    }
}

pub(crate) fn install(h: HWND, background: Color32) {
    unsafe {
        for (attribute, value) in [
            (DWMWA_TRANSITIONS_FORCEDISABLED, 1_i32),
            (DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED),
        ] {
            DwmSetWindowAttribute(
                h,
                attribute as u32,
                ptr::from_ref(&value).cast(),
                size_of::<i32>() as u32,
            );
        }
        // Keep the taskbar accessible when the window covers the monitor.
        SetPropW(h, w!("NonRudeHWND"), 1usize as _);
    }
    set_background(h, background);
    trace_panel(h, "install", 0, 0, 0);
}

/// For egui borderless panels: strip WS_CAPTION / WS_EX_WINDOWEDGE so Windows 11
/// cannot flash a classic frame on focus transitions, while still letting
/// WM_NCACTIVATE reach winit (via panel_proc with lParam = -1) so winit tracks
/// active focus and allows drag_window().
pub(crate) fn install_frameless(h: HWND, background: Color32) {
    install(h, background);
    let bgra = u32::from_le_bytes([background.b(), background.g(), background.r(), 255]);
    unsafe {
        let style = GetWindowLongPtrW(h, GWL_STYLE);
        let new_style = style & !(WS_CAPTION as isize);
        if new_style != style {
            SetWindowLongPtrW(h, GWL_STYLE, new_style);
        }
        let ex_style = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let new_ex_style = ex_style & !(WS_EX_WINDOWEDGE as isize);
        if new_ex_style != ex_style {
            SetWindowLongPtrW(h, GWL_EXSTYLE, new_ex_style);
        }
        SetWindowPos(
            h,
            ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        if SetWindowSubclass(h, Some(frameless_proc), FRAMELESS_SUBCLASS_ID, bgra as usize) == 0 {
            eprintln!("无法安装无边框样式处理程序");
        }
    }
    trace_panel(h, "frameless", 0, 0, 0);
}

unsafe extern "system" fn frameless_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _color: usize,
) -> LRESULT {
    match msg {
        WM_NCDESTROY => unsafe {
            RemoveWindowSubclass(h, Some(frameless_proc), id);
            DefSubclassProc(h, msg, w, l)
        },
        WM_STYLECHANGING if l != 0 => unsafe {
            let styles = &mut *(l as *mut STYLESTRUCT);
            if w == GWL_STYLE as usize {
                styles.styleNew &= !WS_CAPTION;
            } else if w == GWL_EXSTYLE as usize {
                styles.styleNew &= !WS_EX_WINDOWEDGE;
            }
            DefSubclassProc(h, msg, w, l)
        },
        WM_NCLBUTTONDOWN => {
            trace_panel(h, "nclbtn", msg, w, l);
            unsafe { DefSubclassProc(h, msg, w, l) }
        }
        _ => unsafe { DefSubclassProc(h, msg, w, l) },
    }
}

pub(crate) fn set_background(h: HWND, background: Color32) {
    let bgra = u32::from_le_bytes([background.b(), background.g(), background.r(), 255]);
    // Updating the same subclass ID replaces only the color, including on a
    // live WebView theme change.
    if unsafe { SetWindowSubclass(h, Some(panel_proc), 1, bgra as usize) } == 0 {
        eprintln!("无法安装窗口边框处理程序");
    }
}

fn reserve_frame(client: &mut RECT) {
    if client.bottom - client.top > FRAME_HEIGHT {
        client.bottom -= FRAME_HEIGHT;
    }
}

fn paint_frame(h: HWND, color: u32) {
    let mut window = RECT::default();
    let mut client = RECT::default();
    let mut origin = POINT::default();
    unsafe {
        // A maximized Win32 window can extend past the work area on every side.
        // Use the actual client origin in window coordinates, including at high DPI.
        if GetWindowRect(h, &mut window) == 0
            || GetClientRect(h, &mut client) == 0
            || ClientToScreen(h, &mut origin) == 0
        {
            return;
        }
        let left = origin.x - window.left;
        let top = origin.y - window.top + client.bottom;
        let dc = GetWindowDC(h);
        if !dc.is_null() {
            // GDI solid brushes clear alpha on a transparent OpenGL window.
            // Copy a 32-bit BGRA pixel with explicit opaque alpha instead.
            let bitmap = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 1,
                    biHeight: 1,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            StretchDIBits(
                dc,
                left,
                top,
                client.right,
                FRAME_HEIGHT,
                0,
                0,
                1,
                1,
                ptr::from_ref(&color).cast(),
                &bitmap,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            ReleaseDC(h, dc);
        }
    }
}

unsafe extern "system" fn panel_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    color: usize,
) -> LRESULT {
    if matches!(
        msg,
        WM_NCCALCSIZE
            | WM_NCPAINT
            | WM_NCACTIVATE
            | WM_NCUAHDRAWCAPTION
            | WM_NCUAHDRAWFRAME
            | WM_STYLECHANGING
            | WM_STYLECHANGED
            | WM_SHOWWINDOW
            | WM_ACTIVATE
            | WM_SYSCOMMAND
            | 0x0088 // WM_SYNCPAINT
            | 0x031A // WM_THEMECHANGED
            | 0x031E // WM_DWMCOMPOSITIONCHANGED
    ) {
        trace_panel(h, "msg", msg, w, l);
    }
    if msg == WM_NCDESTROY {
        unsafe {
            RemoveWindowSubclass(h, Some(panel_proc), id);
            RemovePropW(h, w!("NonRudeHWND"));
            return DefSubclassProc(h, msg, w, l);
        }
    }
    // winit keeps WS_CAPTION | WS_BORDER | WS_SYSMENU on borderless windows for snap
    // and maximize. Passing lParam = -1 on WM_NCACTIVATE lets winit track active state
    // without asking DefWindowProc to repaint the native caption or borders.
    if msg == WM_NCACTIVATE {
        let result = unsafe { DefSubclassProc(h, msg, w, -1) };
        if unsafe { IsZoomed(h) != 0 && IsIconic(h) == 0 } {
            paint_frame(h, color as u32);
        }
        return result;
    }
    if matches!(msg, WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME) {
        if unsafe { IsZoomed(h) != 0 && IsIconic(h) == 0 } {
            paint_frame(h, color as u32);
        }
        return 0;
    }
    if msg == WM_ERASEBKGND {
        return 1;
    }
    // Let Windows/winit handle maximize, restore, snapping and monitor selection.
    let result = unsafe { DefSubclassProc(h, msg, w, l) };
    if !matches!(
        msg,
        WM_NCCALCSIZE | WM_SIZE | WM_WINDOWPOSCHANGED
    ) || unsafe { IsZoomed(h) == 0 || IsIconic(h) != 0 }
    {
        return result;
    }
    match msg {
        WM_NCCALCSIZE if w != 0 && l != 0 => {
            let params = unsafe { &mut *(l as *mut NCCALCSIZE_PARAMS) };
            use windows_sys::Win32::Graphics::Gdi::{
                GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromRect,
            };
            // Windows may propose an oversized outer rectangle for the resize
            // borders. Use the destination monitor, including during Win+Shift+Arrow.
            let client = &mut params.rgrc[0];
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = unsafe { MonitorFromRect(client, MONITOR_DEFAULTTONEAREST) };
            if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
                *client = info.rcWork;
            }
            reserve_frame(client);
            return 0;
        }
        WM_SIZE | WM_WINDOWPOSCHANGED => paint_frame(h, color as u32),
        _ => {}
    }
    result
}

#[cfg(test)]
pub(crate) fn assert_maximized(h: HWND) {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        use windows_sys::Win32::UI::HiDpi::*;
        // A test host querying the WebView child otherwise receives virtualized coordinates.
        struct RestoreDpi(DPI_AWARENESS_CONTEXT);
        impl Drop for RestoreDpi {
            fn drop(&mut self) {
                unsafe {
                    SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
        let _dpi = RestoreDpi(SetThreadDpiAwarenessContext(
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ));
        assert_ne!(IsZoomed(h), 0);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert_ne!(
            GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info),
            0
        );
        let work = info.rcWork;
        let mut client = RECT::default();
        let mut origin = POINT::default();
        let mut outer = RECT::default();
        assert_ne!(GetWindowRect(h, &mut outer), 0);
        assert_ne!(GetClientRect(h, &mut client), 0);
        assert_ne!(ClientToScreen(h, &mut origin), 0);
        assert!(
            outer.left <= work.left
                && outer.top <= work.top
                && outer.right >= work.right
                && outer.bottom >= work.bottom
        );
        assert_eq!(
            [
                origin.x,
                origin.y,
                origin.x + client.right,
                origin.y + client.bottom + FRAME_HEIGHT
            ],
            [work.left, work.top, work.right, work.bottom]
        );
        eprintln!(
            "native maximize: work {}x{}, client {}x{}",
            work.right - work.left,
            work.bottom - work.top,
            client.right,
            client.bottom
        );
        // Sample only a visible portion of this window after composition.
        let x = work.left + (work.right - work.left) / 2;
        let y = work.bottom;
        windows_sys::Win32::Graphics::Dwm::DwmFlush();
        if WindowFromPoint(POINT { x, y: y - 1 }) == h {
            let dc = GetDC(ptr::null_mut());
            let rows = [GetPixel(dc, x, y - 2), GetPixel(dc, x, y - 1)];
            ReleaseDC(ptr::null_mut(), dc);
            eprintln!("native border rows: {rows:06x?}");
            assert_eq!(rows[0], rows[1]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_uses_two_physical_rows_on_offset_displays() {
        let mut r = RECT {
            left: -1920,
            top: -120,
            right: 0,
            bottom: 960,
        };
        reserve_frame(&mut r);
        assert_eq!([r.left, r.top, r.right, r.bottom], [-1920, -120, 0, 958]);
    }

    #[test]
    fn tiny_client_never_inverts() {
        let mut r = RECT {
            bottom: 1,
            ..Default::default()
        };
        reserve_frame(&mut r);
        assert_eq!(r.bottom, 1);
    }
}
