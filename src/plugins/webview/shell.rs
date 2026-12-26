//! One native frame per WebView STA. The child controller never covers the caption.
use aurix_plugin_sdk::theme::{
    self as t, WINDOW_BUTTON_HEIGHT, WINDOW_BUTTON_WIDTH, WINDOW_HEADER,
};
use std::{
    cell::Cell,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::{Dwm::*, Gdi::*},
        UI::{
            Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
            HiDpi::*,
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
    core::w,
};

const CUSTOM: isize = 1;
const DARK: isize = 2;

const PIN: i32 = 100;
const MIN: i32 = 101;
const MAX: i32 = 102;
const CLOSE: i32 = 103;
thread_local! {
    static CLOSE_REQUEST: Cell<bool> = const { Cell::new(false) };
    static FOCUS_PAGE: Cell<Option<bool>> = const { Cell::new(None) };
    static PINNED: Cell<bool> = const { Cell::new(false) };
    static HOT: Cell<HWND> = const { Cell::new(null_mut()) };
}
pub fn request_close() {
    CLOSE_REQUEST.set(true);
}
pub fn take_close() -> bool {
    CLOSE_REQUEST.replace(false)
}

fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi as i32 + 48) / 96
}
fn edge(resizable: bool, maximized: bool, dpi: u32) -> i32 {
    if maximized {
        0
    } else {
        px(if resizable { 5 } else { 1 }, dpi)
    }
}
fn hit(x: i32, y: i32, width: i32, height: i32, b: i32, header: i32) -> u32 {
    match (x < b, x >= width - b, y < b, y >= height - b) {
        (true, _, true, _) => HTTOPLEFT,
        (_, true, true, _) => HTTOPRIGHT,
        (true, _, _, true) => HTBOTTOMLEFT,
        (_, true, _, true) => HTBOTTOMRIGHT,
        (true, ..) => HTLEFT,
        (_, true, ..) => HTRIGHT,
        (_, _, true, _) => HTTOP,
        (_, _, _, true) => HTBOTTOM,
        _ if y < header => HTCAPTION,
        _ => HTCLIENT,
    }
}

fn color(c: eframe::egui::Color32) -> u32 {
    u32::from_le_bytes([c.r(), c.g(), c.b(), 0])
}
fn fill(dc: HDC, r: &RECT, c: u32) {
    unsafe {
        let brush = CreateSolidBrush(c);
        FillRect(dc, r, brush);
        DeleteObject(brush);
    }
}
// The button DC clips this shared capsule to its own slot. Native child
// buttons retain keyboard focus, hit testing and accessible names.
fn rounded(dc: HDC, rect: RECT, diameter: i32, fill: u32, border: u32) {
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, 1, border);
        let old_brush = SelectObject(dc, brush);
        let old_pen = SelectObject(dc, pen);
        RoundRect(
            dc,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            diameter,
            diameter,
        );
        SelectObject(dc, old_pen);
        SelectObject(dc, old_brush);
        DeleteObject(brush);
        DeleteObject(pen);
    }
}
fn label(dc: HDC, mut r: RECT, text: &str, size: i32, c: u32, center: bool) {
    unsafe {
        let mut chars: Vec<_> = text.encode_utf16().collect();
        let font = CreateFontW(
            -size,
            0,
            0,
            0,
            500,
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            0,
            0,
            CLEARTYPE_QUALITY as _,
            0,
            w!("Segoe UI"),
        );
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, c);
        DrawTextW(
            dc,
            chars.as_mut_ptr(),
            chars.len() as _,
            &mut r,
            DT_SINGLELINE
                | DT_VCENTER
                | DT_NOPREFIX
                | DT_END_ELLIPSIS
                | if center { DT_CENTER } else { 0 },
        );
        SelectObject(dc, old);
        DeleteObject(font);
    }
}
fn action_ids(flexible: bool) -> &'static [i32] {
    if flexible {
        &[PIN, MIN, MAX, CLOSE]
    } else {
        &[PIN, MIN, CLOSE]
    }
}
fn flexible(h: HWND) -> bool {
    unsafe { GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME != 0 }
}
fn flags(h: HWND) -> isize {
    unsafe { GetWindowLongPtrW(h, GWLP_USERDATA) }
}
pub fn focus_button(h: HWND, back: bool) -> bool {
    unsafe {
        let btn = GetDlgItem(h, if back { CLOSE } else { PIN });
        if btn.is_null() {
            return false;
        }
        SetFocus(btn);
        true
    }
}
pub fn take_focus() -> Option<bool> {
    FOCUS_PAGE.take()
}
pub fn key(h: HWND, child: HWND, key: usize) -> bool {
    unsafe {
        if GetParent(child) != h || flags(h) & CUSTOM == 0 {
            return false;
        }
        let ids = action_ids(flexible(h));
        let Some(i) = ids.iter().position(|id| GetDlgItem(h, *id) == child) else {
            return false;
        };
        if key == VK_RETURN as usize {
            SendMessageW(child, BM_CLICK, 0, 0);
            return true;
        }
        if key != VK_TAB as usize {
            return false;
        }
        let back = GetKeyState(VK_SHIFT as i32) < 0;
        if let Some(&id) = ids.get(if back { i.wrapping_sub(1) } else { i + 1 }) {
            SetFocus(GetDlgItem(h, id));
        } else {
            FOCUS_PAGE.set(Some(back));
        }
        true
    }
}
fn layout(h: HWND) {
    unsafe {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let dpi = GetDpiForWindow(h);
        let ids = action_ids(flexible(h));
        let w = px(WINDOW_BUTTON_WIDTH, dpi);
        let right = r.right - px(12, dpi);
        for (i, &id) in ids.iter().rev().enumerate() {
            let button = GetDlgItem(h, id);
            if button.is_null() {
                continue;
            }
            MoveWindow(
                button,
                right - w * (i as i32 + 1),
                px((WINDOW_HEADER - WINDOW_BUTTON_HEIGHT) / 2, dpi),
                w,
                px(WINDOW_BUTTON_HEIGHT, dpi),
                1,
            );
            if id == MAX {
                SetWindowTextW(
                    button,
                    if IsZoomed(h) != 0 {
                        w!("还原")
                    } else {
                        w!("最大化")
                    },
                );
            }
        }
        InvalidateRect(h, null(), 0);
    }
}
pub fn theme(h: HWND, dark: bool) {
    unsafe {
        SetWindowLongPtrW(
            h,
            GWLP_USERDATA,
            (flags(h) & !DARK) | if dark { DARK } else { 0 },
        );
        let night = dark as i32;
        DwmSetWindowAttribute(
            h,
            DWMWA_USE_IMMERSIVE_DARK_MODE as _,
            (&night as *const i32).cast(),
            4,
        );
        RedrawWindow(h, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
}
pub fn bounds(h: HWND) -> windows::Win32::Foundation::RECT {
    unsafe {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let custom = flags(h) & CUSTOM != 0;
        let dpi = GetDpiForWindow(h);
        let b = if custom {
            edge(flexible(h), IsZoomed(h) != 0, dpi)
        } else {
            0
        };
        let top = if custom { px(WINDOW_HEADER, dpi) } else { 0 };
        windows::Win32::Foundation::RECT {
            left: b,
            top,
            right: (r.right - b).max(b + 1),
            bottom: (r.bottom - b).max(top + 1),
        }
    }
}
pub fn install(h: HWND, win: &super::Window) {
    unsafe {
        let area = crate::platform::WorkArea::for_cursor(h);
        let work = area.logical();
        let mut size = eframe::egui::vec2(win.width as f32, win.height as f32).min(work.size());
        area.place(h, work.center() - size * 0.5, Some(size));
        let dpi = GetDpiForWindow(h).max(96);
        // Preserve the standard non-client sizing until every accessible control exists.
        for &id in action_ids(win.resizable) {
            let name = match id {
                PIN => w!("置顶"),
                MIN => w!("最小化"),
                MAX => w!("最大化"),
                _ => w!("关闭"),
            };
            let btn = CreateWindowExW(
                0,
                w!("BUTTON"),
                name,
                WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
                0,
                0,
                0,
                0,
                h,
                id as usize as _,
                null_mut(),
                null(),
            );
            if btn.is_null() {
                for &old in action_ids(win.resizable) {
                    let child = GetDlgItem(h, old);
                    if !child.is_null() {
                        DestroyWindow(child);
                    }
                }
                return;
            }
        }
        if win.init["style"] == "legacy" {
            let mut nc = RECT::default();
            let style = GetWindowLongW(h, GWL_STYLE) as u32;
            if AdjustWindowRectExForDpi(&mut nc, style, 0, 0, dpi) != 0 {
                let extra =
                    px(WINDOW_HEADER, dpi) + edge(win.resizable, false, dpi) - (nc.bottom - nc.top);
                size.y = (size.y + extra.max(0) as f32 * 96.0 / dpi as f32).min(work.height());
            }
        }
        SetWindowLongPtrW(h, GWLP_USERDATA, CUSTOM);
        let round = DWMWCP_ROUND;
        DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE as _,
            (&round as *const i32).cast(),
            4,
        );
        theme(h, win.init["dark"] == true);
        SetWindowPos(
            h,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOSIZE | SWP_NOMOVE | SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER,
        );
        area.place(h, work.center() - size * 0.5, Some(size));
        layout(h);
        for &id in action_ids(win.resizable) {
            ShowWindow(GetDlgItem(h, id), SW_SHOWNA);
        }
    }
}
fn paint(h: HWND, dark: bool, dpi: u32) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(h, &mut ps);
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        fill(
            dc,
            &r,
            if dark {
                color(t::ISLAND_BG)
            } else {
                color(super::LIGHT_BG)
            },
        );
        let mut name = vec![0; GetWindowTextLengthW(h).clamp(0, 4096) as usize + 1];
        let n = GetWindowTextW(h, name.as_mut_ptr(), name.len() as _);
        let title = String::from_utf16_lossy(&name[..n.max(0) as usize]);
        let (name, id) = title.rsplit_once(" (").unwrap_or((&title, ""));
        r.bottom = px(WINDOW_HEADER, dpi);
        r.left = px(16, dpi);
        r.right -=
            px(20, dpi) + action_ids(flexible(h)).len() as i32 * px(WINDOW_BUTTON_WIDTH, dpi);
        let mut badge = r;
        badge.right = badge.left + px(28, dpi);
        badge.top = px(10, dpi);
        badge.bottom = px(38, dpi);
        let tint = if dark {
            color(t::ISLAND_ACTIVE)
        } else {
            0xe9f3d9
        };
        rounded(dc, badge, px(16, dpi), tint, tint);
        label(
            dc,
            badge,
            "A",
            px(16, dpi),
            if dark {
                color(t::MINT)
            } else {
                color(super::LIGHT_ACCENT)
            },
            true,
        );
        r.left += px(38, dpi);
        let mut second = r;
        second.top = px(24, dpi);
        second.bottom = px(42, dpi);
        r.top = px(5, dpi);
        r.bottom = px(26, dpi);
        label(
            dc,
            r,
            name.strip_prefix("AURIX · ").unwrap_or(name),
            px(14, dpi),
            if dark {
                color(t::TEXT)
            } else {
                color(super::LIGHT_TEXT)
            },
            false,
        );
        label(
            dc,
            second,
            &format!("AURIX  ·  {}", id.trim_end_matches(')')),
            px(12, dpi),
            if dark {
                color(t::MUTED)
            } else {
                color(super::LIGHT_MUTED)
            },
            false,
        );
        EndPaint(h, &ps);
    }
}

pub unsafe extern "system" fn procedure(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if msg == crate::platform::outside_click::MINIMIZE_PANEL {
            if !PINNED.get() && IsIconic(h) == 0 && IsWindowEnabled(h) != 0 {
                ShowWindow(h, SW_SHOWMINNOACTIVE);
            }
            return 0;
        }
        if msg == WM_CLOSE {
            request_close();
            return 0;
        }
        if msg == WM_DPICHANGED && l != 0 {
            let r = &*(l as *const RECT);
            SetWindowPos(
                h,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            return 0;
        }
        let state = flags(h);
        if state & CUSTOM == 0 {
            return DefWindowProcW(h, msg, w, l);
        }
        let dark = state & DARK != 0;
        let dpi = GetDpiForWindow(h).max(96);
        match msg {
            WM_NCCALCSIZE | WM_NCPAINT => return 0,
            WM_NCACTIVATE => return DefWindowProcW(h, msg, w, -1),
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                paint(h, dark, dpi);
                return 0;
            }
            WM_SIZE => {
                if IsIconic(h) == 0 {
                    layout(h);
                }
            }
            WM_GETMINMAXINFO if l != 0 => {
                let mm = &mut *(l as *mut MINMAXINFO);
                mm.ptMinTrackSize = POINT {
                    x: px(320, dpi),
                    y: px(240, dpi),
                };
                let mut mi = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                    mm.ptMaxPosition = POINT {
                        x: mi.rcWork.left - mi.rcMonitor.left,
                        y: mi.rcWork.top - mi.rcMonitor.top,
                    };
                    mm.ptMaxSize = POINT {
                        x: mi.rcWork.right - mi.rcWork.left,
                        y: mi.rcWork.bottom - mi.rcWork.top,
                    };
                }
                return 0;
            }
            WM_NCHITTEST => {
                let mut pt = POINT {
                    x: l as i16 as i32,
                    y: (l >> 16) as i16 as i32,
                };
                ScreenToClient(h, &mut pt);
                let mut r = RECT::default();
                GetClientRect(h, &mut r);
                let b = if flexible(h) && IsZoomed(h) == 0 {
                    px(5, dpi)
                } else {
                    0
                };
                return hit(pt.x, pt.y, r.right, r.bottom, b, px(WINDOW_HEADER, dpi)) as _;
            }
            WM_NCLBUTTONDBLCLK if !flexible(h) => return 0,
            WM_SYSCOMMAND
                if !flexible(h) && matches!((w as u32) & 0xfff0, SC_SIZE | SC_MAXIMIZE) =>
            {
                return 0;
            }
            WM_COMMAND if l != 0 && w >> 16 == 0 => {
                let cmd = match w as i32 {
                    PIN => {
                        let pinned = !PINNED.get();
                        PINNED.set(pinned);
                        SetWindowPos(h, if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST },
                            0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                        InvalidateRect(l as HWND, null(), 1);
                        return 0;
                    }
                    MIN => SC_MINIMIZE,
                    MAX if flexible(h) => {
                        if IsZoomed(h) != 0 { SC_RESTORE } else { SC_MAXIMIZE }
                    }
                    CLOSE => SC_CLOSE,
                    _ => return 0,
                };
                PostMessageW(h, WM_SYSCOMMAND, cmd as _, 0);
                return 0;
            }
            WM_TIMER if w == 1 => {
                let mut pos = POINT::default();
                GetCursorPos(&mut pos);
                let child = WindowFromPoint(pos);
                let hot = if !child.is_null()
                    && GetParent(child) == h
                    && action_ids(flexible(h)).contains(&GetDlgCtrlID(child))
                {
                    child
                } else {
                    null_mut()
                };
                let old = HOT.replace(hot);
                if old != hot {
                    if !old.is_null() {
                        InvalidateRect(old, null(), 0);
                    }
                    if !hot.is_null() {
                        InvalidateRect(hot, null(), 0);
                    }
                }
            }
            WM_DRAWITEM if l != 0 => {
                let item = &*(l as *const DRAWITEMSTRUCT);
                let pressed =
                    item.itemState & (ODS_SELECTED | ODS_FOCUS) != 0 || HOT.get() == item.hwndItem;
                let id = item.CtlID as i32;
                let bg = match (pressed, id == CLOSE, dark) {
                    (true, true, _) => 0x4545c0,
                    (true, _, true) => color(t::ISLAND_HOVER),
                    (true, _, false) => color(super::LIGHT_HOVER),
                    (_, _, true) => color(t::ISLAND_SURFACE),
                    _ => color(super::LIGHT_BUTTON),
                };
                let ids = action_ids(flexible(h));
                let Some(index) = ids.iter().position(|v| *v == id) else {
                    return 0;
                };
                let width = item.rcItem.right;
                let capsule = RECT {
                    left: -(index as i32) * width,
                    right: (ids.len() - index) as i32 * width,
                    ..item.rcItem
                };
                fill(
                    item.hDC,
                    &item.rcItem,
                    if dark {
                        color(t::ISLAND_BG)
                    } else {
                        color(super::LIGHT_BG)
                    },
                );
                rounded(
                    item.hDC,
                    capsule,
                    item.rcItem.bottom,
                    bg,
                    if dark { 0x403c3a } else { 0xeae2dc },
                );
                let ink = if id == PIN && PINNED.get() {
                    color(t::MINT)
                } else if dark || pressed && id == CLOSE {
                    color(t::TEXT)
                } else {
                    color(super::LIGHT_TEXT)
                };
                let x = width / 2;
                let y = item.rcItem.bottom / 2;
                let d = px(5, dpi);
                let pen = CreatePen(PS_SOLID, px(1, dpi), ink);
                let old = SelectObject(item.hDC, pen);
                let line = |a, b, c, d| {
                    MoveToEx(item.hDC, a, b, null_mut());
                    LineTo(item.hDC, c, d);
                };
                match id {
                    PIN => {
                        line(x - d, y - d, x + d, y - d);
                        line(x - d/2, y - d, x - d/2, y);
                        line(x + d/2, y - d, x + d/2, y);
                        line(x - d, y, x + d, y);
                        line(x, y, x, y + d + 1);
                    }
                    MIN => line(x - d, y, x + d + 1, y),
                    MAX => {
                        let off = if IsZoomed(h) != 0 { px(2, dpi) } else { 0 };
                        let brush = SelectObject(item.hDC, GetStockObject(NULL_BRUSH));
                        Rectangle(item.hDC, x - d, y - d + off, x + d + 1 - off, y + d + 1);
                        if off > 0 {
                            line(x - d + off, y - d, x + d, y - d);
                            line(x + d, y - d, x + d, y + d - off);
                        }
                        SelectObject(item.hDC, brush);
                    }
                    _ => {
                        line(x - d, y - d, x + d + 1, y + d + 1);
                        line(x - d, y + d, x + d + 1, y - d - 1);
                    }
                }
                SelectObject(item.hDC, old);
                DeleteObject(pen);
                if item.itemState & ODS_FOCUS != 0 {
                    DrawFocusRect(item.hDC, &item.rcItem);
                }
                return 1;
            }
            _ => {}
        }
        DefWindowProcW(h, msg, w, l)
    }
}

#[test]
fn frame_hit_regions_follow_scale() {
    for dpi in [96, 120, 144, 192] {
        let (w, h, b, top) = (
            px(480, dpi),
            px(320, dpi),
            edge(true, false, dpi),
            px(WINDOW_HEADER, dpi),
        );
        assert_eq!(hit(0, 0, w, h, b, top), HTTOPLEFT);
        assert_eq!(hit(w - 1, h - 1, w, h, b, top), HTBOTTOMRIGHT);
        assert_eq!(hit(40, top - 1, w, h, b, top), HTCAPTION);
        assert_eq!(hit(40, top, w, h, b, top), HTCLIENT);
        assert_eq!(hit(0, 0, w, h, 0, top), HTCAPTION);
    }
}
