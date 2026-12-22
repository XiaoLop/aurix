use super::*;
mod text;
use std::{
    cell::RefCell,
    io,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::{
        Gdi::{InvalidateRect, ValidateRect},
        GdiPlus::{
            DashCapRound, GdipCreateBitmapFromScan0, GdipCreatePen1, GdipDeleteGraphics,
            GdipDeletePen, GdipDisposeImage, GdipDrawEllipse, GdipDrawLine, GdipDrawRectangle,
            GdipGetImageGraphicsContext, GdipGraphicsClear, GdipSetPenLineCap197819,
            GdipSetSmoothingMode, GdiplusShutdown, GdiplusStartup, GdiplusStartupInput, GpBitmap,
            GpGraphics, LineCapRound, SmoothingModeAntiAlias, UnitPixel,
        },
    },
    UI::{
        Input::KeyboardAndMouse::{
            GetCapture, GetKeyState, ReleaseCapture, SetCapture, VK_CONTROL, VK_SHIFT,
        },
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

pub(super) const SYNC: u32 = WM_APP + 65;
pub(super) const UNDO: u32 = SYNC + 1;
pub(super) const REDO: u32 = SYNC + 2;
pub(super) const CLEAR: u32 = SYNC + 3;

// The DIB owns the pixels. GDI+ draws directly into it in premultiplied BGRA.
struct Raster {
    surface: platform::InkSurface,
    token: usize,
    image: *mut GpBitmap,
    graphics: *mut GpGraphics,
}
impl Raster {
    fn new(w: i32, h: i32) -> io::Result<Self> {
        let mut r = Self {
            surface: platform::InkSurface::new(w as u32, h as u32)?,
            token: 0,
            image: null_mut(),
            graphics: null_mut(),
        };
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..Default::default()
        };
        const PARGB: i32 = 0x000e200b;
        unsafe {
            if GdiplusStartup(&mut r.token, &input, null_mut()) != 0
                || GdipCreateBitmapFromScan0(
                    w,
                    h,
                    w * 4,
                    PARGB,
                    r.surface.pixels_mut().as_mut_ptr(),
                    &mut r.image,
                ) != 0
                || GdipGetImageGraphicsContext(r.image.cast(), &mut r.graphics) != 0
            {
                return Err(io::Error::other("无法初始化画布"));
            }
            GdipSetSmoothingMode(r.graphics, SmoothingModeAntiAlias);
        }
        r.clear();
        Ok(r)
    }
    fn clear(&mut self) {
        // Windows hit-tests nonzero alpha. One level keeps empty space interactive.
        unsafe {
            GdipGraphicsClear(self.graphics, 0x01000000);
        }
    }
    // Restore only the old preview, including arrow wings and antialiasing.
    fn restore(&mut self, m: &Mark, saved: &[u8]) {
        let padding = if m.tool == Tool::Arrow {
            16. + 3. * m.stroke.width
        } else {
            m.stroke.width + 2.
        };
        let bounds = Rect::from_two_pos(m.points[0], *m.points.last().unwrap()).expand(padding);
        let w = self.surface.width;
        let h = self.surface.height;
        let left = (bounds.left() as usize).min(w);
        let right = (bounds.right().ceil() as usize).min(w);
        let pixels = self.surface.pixels_mut();
        for row in bounds.top() as usize..(bounds.bottom().ceil() as usize).min(h) {
            let range = 4 * (row * w + left)..4 * (row * w + right);
            pixels[range.clone()].copy_from_slice(&saved[range]);
        }
    }
    fn paint(&mut self, m: &Mark, from: usize) {
        if let Some(label) = &m.label {
            text::paint(self.graphics, m, label);
            return;
        }
        let g = self.graphics;
        let mut pen = null_mut();
        let c = m.stroke.color;
        let a = m.points[0];
        let b = *m.points.last().unwrap();
        let r = Rect::from_two_pos(a, b);
        unsafe {
            if GdipCreatePen1(
                u32::from_be_bytes([255, c.r(), c.g(), c.b()]),
                m.stroke.width,
                UnitPixel,
                &mut pen,
            ) != 0
            {
                return;
            }
            GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
            let line = |p: Pos2, q: Pos2| {
                GdipDrawLine(g, pen, p.x, p.y, q.x, q.y);
            };
            if m.points.len() == 1 || (m.tool != Tool::Pen && a == b) {
                line(a, a + vec2(0.1, 0.));
            } else {
                match m.tool {
                    Tool::Pen => {
                        for pair in m.points[from..].windows(2) {
                            line(pair[0], pair[1]);
                        }
                    }
                    Tool::Line => line(a, b),
                    Tool::Arrow => {
                        line(a, b);
                        let v = (a - b).normalized()
                            * (m.stroke.width * 2. + 12.).min(a.distance(b) * 0.55);
                        line(b, b + v + v.rot90() * 0.5);
                        line(b, b + v - v.rot90() * 0.5);
                    }
                    Tool::Box => {
                        GdipDrawRectangle(g, pen, r.left(), r.top(), r.width(), r.height());
                    }
                    Tool::Text => unreachable!(),
                    Tool::Oval => {
                        GdipDrawEllipse(g, pen, r.left(), r.top(), r.width(), r.height());
                    }
                }
            }
            GdipDeletePen(pen);
        }
    }
}
impl Drop for Raster {
    fn drop(&mut self) {
        unsafe {
            if !self.graphics.is_null() {
                GdipDeleteGraphics(self.graphics);
            }
            if !self.image.is_null() {
                GdipDisposeImage(self.image.cast());
            }
            if self.token != 0 {
                GdiplusShutdown(self.token);
            }
        }
    }
}

struct Scene {
    editor: Option<text::Editor>,
    raster: Raster,
    drawing: Drawing,
    snapshot: Vec<u8>,
    origin: POINT,
    scale: f32,
    pass: bool,
    controls: Arc<Mutex<Controls>>,
    wake: Box<dyn Fn()>,
}
impl Scene {
    fn close(&self) {
        self.controls.lock().unwrap().closed = true;
        (self.wake)();
    }
    fn edit(&mut self, msg: u32) {
        self.drawing.commit();
        match msg {
            UNDO => self.drawing.undo(),
            REDO => self.drawing.redo(),
            CLEAR => self.drawing.clear(),
            _ => return,
        }
        self.raster.clear();
        for m in &self.drawing.marks {
            self.raster.paint(m, 0);
        }
    }
    fn begin(&mut self, pos: Pos2) {
        if self.pass {
            return;
        }
        let c = self.controls.lock().unwrap();
        if c.tool != Tool::Pen {
            self.snapshot.clear();
            self.snapshot
                .extend_from_slice(self.raster.surface.pixels());
        }
        let mark = Mark {
            label: None,
            tool: c.tool,
            stroke: Stroke::new(c.width * self.scale, c.color),
            points: vec![pos],
        };
        self.raster.paint(&mark, 0);
        self.drawing.draft = Some(mark);
    }
    fn extend(&mut self, pos: Pos2, shift: bool) {
        if let Some(m) = self.drawing.draft.as_mut() {
            let start = m.points.len() - 1;
            if m.tool != Tool::Pen {
                self.raster.restore(m, &self.snapshot);
            }
            m.extend(pos, shift);
            self.raster.paint(m, start);
        }
    }
}

pub(super) struct Canvas {
    pub hwnd: HWND,
    // The subclass borrows this stable allocation until detached in Drop.
    scene: Box<RefCell<Scene>>,
}
impl Canvas {
    pub fn new(
        area: WorkArea,
        controls: Arc<Mutex<Controls>>,
        wake: impl Fn() + 'static,
    ) -> io::Result<Self> {
        let (x, y) = area.physical(Pos2::ZERO);
        let (right, bottom) = area.physical(area.logical().max);
        let (w, h) = (right - x, bottom - y);
        let scene = Box::new(RefCell::new(Scene {
            editor: None,
            raster: Raster::new(w, h)?,
            origin: POINT { x, y },
            drawing: Drawing::default(),
            snapshot: vec![],
            scale: w as f32 / area.logical().width(),
            pass: false,
            controls,
            wake: Box::new(wake),
        }));
        unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                windows_sys::core::w!("STATIC"),
                windows_sys::core::w!("Aurix Ink Canvas"),
                WS_POPUP,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            if hwnd.is_null() {
                return Err(io::Error::last_os_error());
            }
            let result = Self { hwnd, scene };
            if SetWindowSubclass(
                hwnd,
                Some(proc),
                1,
                (&*result.scene as *const RefCell<Scene>) as usize,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            {
                let s = result.scene.borrow();
                s.raster.surface.present(hwnd, s.origin)?;
            }
            ShowWindow(hwnd, SW_SHOW);
            SetForegroundWindow(hwnd);
            Ok(result)
        }
    }
}
impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            RemoveWindowSubclass(self.hwnd, Some(proc), 1);
            DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    unsafe {
        let cell = &*(data as *const RefCell<Scene>);
        let pos = pos2(l as i16 as f32, (l >> 16) as i16 as f32);
        match msg {
            WM_CTLCOLOREDIT => {
                if let Some(editor) = &cell.borrow().editor {
                    return editor.colors(w as _);
                }
                return DefSubclassProc(h, msg, w, l);
            }
            WM_NCHITTEST => return HTCLIENT as isize,
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
                return 1;
            }
            WM_ERASEBKGND => return 1,
            WM_PAINT => {
                ValidateRect(h, null());
                if let Ok(s) = cell.try_borrow() {
                    if s.raster.surface.present(h, s.origin).is_err() {
                        s.close();
                    }
                }
                return 0;
            }
            text::FINISH => {
                text::finish(cell, h, w as HWND, l != 0);
                return 0;
            }
            SYNC => {
                text::finish(cell, h, null_mut(), true);
                let pass = {
                    let mut s = cell.borrow_mut();
                    s.drawing.commit();
                    let pass = s.controls.lock().unwrap().pass;
                    s.pass = pass;
                    pass
                };
                if GetCapture() == h {
                    ReleaseCapture();
                }
                let style = GetWindowLongPtrW(h, GWL_EXSTYLE);
                let flag = WS_EX_TRANSPARENT as isize;
                SetWindowLongPtrW(
                    h,
                    GWL_EXSTYLE,
                    if pass { style | flag } else { style & !flag },
                );
                if !pass {
                    SetForegroundWindow(h);
                }
                return 0;
            }
            WM_RBUTTONUP => {
                let scene = cell.borrow();
                if !scene.pass {
                    scene.close();
                }
                return 0;
            }
            WM_CLOSE | WM_DISPLAYCHANGE => {
                cell.borrow().close();
                return 0;
            }
            WM_KEYDOWN => {
                if w == 27 {
                    cell.borrow().close();
                    return 0;
                }
                if GetKeyState(VK_CONTROL as i32) < 0 && (w == 90 || w == 89) {
                    cell.borrow_mut().edit(if w == 90 { UNDO } else { REDO });
                } else {
                    return DefSubclassProc(h, msg, w, l);
                }
            }
            UNDO | REDO | CLEAR => {
                text::finish(cell, h, null_mut(), true);
                cell.borrow_mut().edit(msg);
            }
            WM_LBUTTONDOWN => {
                if cell.borrow().pass {
                    return 0;
                }
                if text::finish(cell, h, null_mut(), true) {
                    return 0;
                }
                if cell.borrow().controls.lock().unwrap().tool == Tool::Text {
                    text::start(cell, h, pos);
                    return 0;
                }
                SetCapture(h);
                cell.borrow_mut().begin(pos);
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                if cell.borrow().drawing.draft.is_none() {
                    return 0;
                }
                cell.borrow_mut()
                    .extend(pos, GetKeyState(VK_SHIFT as i32) < 0);
                if msg == WM_LBUTTONUP {
                    cell.borrow_mut().drawing.commit();
                    ReleaseCapture();
                }
            }
            WM_CAPTURECHANGED => {
                cell.borrow_mut().drawing.commit();
                return 0;
            }
            _ => return DefSubclassProc(h, msg, w, l),
        }
        // Coalesce mouse messages into one compositor update without discarding samples.
        InvalidateRect(h, null(), 0);
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_pixels_accept_input_without_obscuring_desktop() {
        let mut r = Raster::new(120, 100).unwrap();
        let original = r.surface.pixels().to_vec();
        assert!(original.chunks_exact(4).all(|p| p == [0, 0, 0, 1]));
        for tool in [Tool::Pen, Tool::Line, Tool::Arrow, Tool::Box, Tool::Oval] {
            let mut mark = Mark {
                label: None,
                tool,
                stroke: Stroke::new(4_f32, RED),
                points: vec![pos2(10., 10.)],
            };
            mark.extend(pos2(80., 70.), false);
            r.paint(&mark, 0);
            assert!(
                r.surface
                    .pixels()
                    .chunks_exact(4)
                    .any(|p| p == [74, 65, 255, 255])
            );
            r.restore(&mark, &original);
            assert_eq!(r.surface.pixels(), original);
        }
    }

    #[test]
    fn incremental_drawing_matches_replay_after_undo() {
        let mut r = Raster::new(100, 100).unwrap();
        let mut mark = Mark {
            label: None,
            tool: Tool::Pen,
            stroke: Stroke::new(3_f32, RED),
            points: vec![pos2(6., 7.)],
        };
        for pos in [pos2(30., 15.), pos2(54., 67.), pos2(20., 80.)] {
            let start = mark.points.len() - 1;
            mark.extend(pos, false);
            r.paint(&mark, start);
        }
        let saved = r.surface.pixels().to_vec();
        r.clear();
        r.paint(&mark, 0);
        assert!(r.surface.pixels() == saved);
    }
}
