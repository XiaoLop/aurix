use super::*;
use windows_sys::Win32::{
    Graphics::{
        Gdi::{
            CreateFontW, DC_BRUSH, DeleteObject, GetStockObject, HDC, HFONT,
            NONANTIALIASED_QUALITY, SetBkColor, SetDCBrushColor, SetTextColor,
        },
        GdiPlus::{
            GdipCreateFont, GdipCreateFontFamilyFromName, GdipCreateSolidFill, GdipDeleteBrush,
            GdipDeleteFont, GdipDeleteFontFamily, GdipDrawString, GdipSetTextRenderingHint, RectF,
            TextRenderingHintAntiAliasGridFit,
        },
    },
    UI::Input::KeyboardAndMouse::SetFocus,
};

pub(super) const FINISH: u32 = SYNC + 4;
const FACE: windows_sys::core::PCWSTR = windows_sys::core::w!("Microsoft YaHei");

pub(super) struct Editor {
    hwnd: HWND,
    font: HFONT,
    pos: Pos2,
    color: Color32,
    label: Label,
}

impl Editor {
    fn foreground(&self) -> u32 {
        u32::from_le_bytes([self.color.r(), self.color.g(), self.color.b(), 0])
    }

    // The native caret inverts the background, so it inherits the chosen ink color.
    fn background(&self) -> u32 {
        self.foreground() ^ 0x00ff_ffff
    }

    pub(super) fn colors(&self, dc: HDC) -> LRESULT {
        unsafe {
            SetTextColor(dc, self.foreground());
            SetBkColor(dc, self.background());
            SetDCBrushColor(dc, self.background());
            GetStockObject(DC_BRUSH) as LRESULT
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.hwnd) != 0 {
                RemoveWindowSubclass(self.hwnd, Some(edit_proc), 1);
                DestroyWindow(self.hwnd);
            }
            DeleteObject(self.font);
        }
    }
}

unsafe extern "system" fn edit_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    owner: usize,
) -> LRESULT {
    unsafe {
        if msg == WM_RBUTTONUP {
            PostMessageW(owner as HWND, WM_RBUTTONUP, w, 0);
            return 0;
        }
        // Defer destruction until the native EDIT has completed focus processing.
        let shortcut =
            msg == WM_KEYDOWN && (w == 27 || (w == 13 && GetKeyState(VK_CONTROL as i32) < 0));
        if shortcut || msg == WM_KILLFOCUS {
            PostMessageW(
                owner as HWND,
                FINISH,
                h as usize,
                (msg == WM_KILLFOCUS || w == 13) as isize,
            );
            if shortcut {
                return 0;
            }
        }
        if msg == WM_CHAR && matches!(w, 10 | 27) {
            return 0;
        }
        DefSubclassProc(h, msg, w, l)
    }
}

pub(super) fn start(cell: &RefCell<Scene>, owner: HWND, pos: Pos2) {
    let (origin, bounds, scale, color, label) = {
        let s = cell.borrow();
        let c = s.controls.lock().unwrap();
        let surface = &s.raster.surface;
        (
            s.origin,
            vec2(surface.width as f32, surface.height as f32),
            s.scale,
            c.color,
            Label {
                value: String::new(),
                size: c.font_size * s.scale,
                bold: c.bold,
            },
        )
    };
    let width = (360. * scale).min(bounds.x);
    let height = (label.size * 4.8 + 12.).min(bounds.y);
    let x = pos.x.min(bounds.x - width).max(0.);
    let y = pos.y.min(bounds.y - height).max(0.);
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED,
            windows_sys::core::w!("EDIT"),
            null(),
            WS_POPUP
                | (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL | ES_AUTOHSCROLL) as u32,
            origin.x + x as i32,
            origin.y + y as i32,
            width as i32,
            height as i32,
            owner,
            null_mut(),
            null_mut(),
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        if SetWindowSubclass(hwnd, Some(edit_proc), 1, owner as usize) == 0 {
            DestroyWindow(hwnd);
            return;
        }
        let font = CreateFontW(
            -label.size.round() as i32,
            0,
            0,
            0,
            if label.bold { 700 } else { 400 },
            0,
            0,
            0,
            1,
            0,
            0,
            // Blended edges would retain the color key on the native EDIT.
            NONANTIALIASED_QUALITY as u32,
            0,
            FACE,
        );
        SendMessageW(hwnd, WM_SETFONT, font as usize, 0);
        let editor = Editor {
            hwnd,
            font,
            pos: pos2(x, y),
            color,
            label,
        };
        if SetLayeredWindowAttributes(hwnd, editor.background(), 255, LWA_COLORKEY) == 0 {
            return;
        }
        cell.borrow_mut().editor = Some(editor);
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
        SetFocus(hwnd);
    }
}

pub(super) fn finish(cell: &RefCell<Scene>, owner: HWND, expected: HWND, commit: bool) -> bool {
    let editor = {
        let mut s = cell.borrow_mut();
        let Some(active) = &s.editor else {
            return false;
        };
        if !expected.is_null() && active.hwnd != expected {
            return false;
        }
        s.editor.take().unwrap()
    };
    if commit {
        let value = unsafe {
            let mut buf = vec![0; GetWindowTextLengthW(editor.hwnd) as usize + 1];
            let n = GetWindowTextW(editor.hwnd, buf.as_mut_ptr(), buf.len() as i32);
            String::from_utf16_lossy(&buf[..n as usize]).replace("\r\n", "\n")
        };
        if !value.trim().is_empty() {
            let mark = Mark {
                tool: Tool::Text,
                points: vec![editor.pos],
                stroke: Stroke::new(1_f32, editor.color),
                label: Some(Label {
                    value,
                    size: editor.label.size,
                    bold: editor.label.bold,
                }),
            };
            let mut s = cell.borrow_mut();
            s.raster.paint(&mark, 0);
            s.drawing.draft = Some(mark);
            s.drawing.commit();
            unsafe {
                InvalidateRect(owner, null(), 0);
            }
        }
    }
    true
}

pub(super) fn paint(g: *mut GpGraphics, mark: &Mark, label: &Label) {
    let text: Vec<u16> = label.value.encode_utf16().collect();
    let p = mark.points[0];
    let rect = RectF {
        X: p.x,
        Y: p.y,
        Width: 0.,
        Height: 0.,
    };
    let c = mark.stroke.color;
    let argb = u32::from_be_bytes([255, c.r(), c.g(), c.b()]);
    unsafe {
        let mut family = null_mut();
        let mut font = null_mut();
        let mut brush = null_mut();
        if GdipCreateFontFamilyFromName(FACE, null_mut(), &mut family) != 0 {
            return;
        }
        if GdipCreateFont(family, label.size, label.bold as i32, UnitPixel, &mut font) == 0 {
            if GdipCreateSolidFill(argb, &mut brush) == 0 {
                // Use grayscale coverage instead of ClearType on the transparent DIB.
                GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
                GdipDrawString(
                    g,
                    text.as_ptr(),
                    text.len() as i32,
                    font,
                    &rect,
                    null(),
                    brush.cast(),
                );
                GdipDeleteBrush(brush.cast());
            }
            GdipDeleteFont(font);
        }
        GdipDeleteFontFamily(family);
    }
}
