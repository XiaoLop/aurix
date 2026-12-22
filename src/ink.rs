use crate::platform::{self, Hotkey, WorkArea};
use eframe::egui::*;
use std::sync::{Arc, Mutex};
mod native;
use native::Canvas;

const RED: Color32 = Color32::from_rgb(255, 65, 74);

const BAR: &str = "Aurix Ink Tools";

#[derive(Clone, Copy, PartialEq, Default)]
enum Tool {
    #[default]
    Pen,
    Line,
    Arrow,
    Box,
    Oval,
    Text,
}

struct Label {
    value: String,
    size: f32,
    bold: bool,
}

struct Mark {
    label: Option<Label>,
    tool: Tool,
    stroke: Stroke,
    points: Vec<Pos2>,
}

impl Mark {
    fn extend(&mut self, mut end: Pos2, shift: bool) {
        let start = self.points[0];
        if self.tool == Tool::Pen {
            if self.points.last() != Some(&end) {
                self.points.push(end);
            }
            return;
        }
        let d = end - start;
        if shift {
            end = start
                + match self.tool {
                    Tool::Box | Tool::Oval => {
                        let side = d.x.abs().max(d.y.abs());
                        vec2(side.copysign(d.x), side.copysign(d.y))
                    }
                    _ => {
                        let step = std::f32::consts::FRAC_PI_4;
                        Vec2::angled((d.angle() / step).round() * step) * d.length()
                    }
                };
        }
        self.points.truncate(1);
        self.points.push(end);
    }
}

enum Edit {
    Draw(Mark),
    Clear,
}
#[derive(Default)]
struct Drawing {
    marks: Vec<Mark>,
    // Each clear moves the current page here. Undo reaches it after later strokes.
    cleared: Vec<Vec<Mark>>,
    redo: Vec<Edit>,
    draft: Option<Mark>,
}

impl Drawing {
    fn commit(&mut self) {
        if let Some(m) = self.draft.take() {
            self.redo.clear();
            self.marks.push(m);
        }
    }
    fn clear(&mut self) {
        if !self.marks.is_empty() {
            self.redo.clear();
            self.cleared.push(std::mem::take(&mut self.marks));
        }
    }
    fn undo(&mut self) {
        if let Some(m) = self.marks.pop() {
            self.redo.push(Edit::Draw(m));
        } else if let Some(previous) = self.cleared.pop() {
            self.marks = previous;
            self.redo.push(Edit::Clear);
        }
    }
    fn redo(&mut self) {
        match self.redo.pop() {
            None => (),
            Some(Edit::Draw(m)) => self.marks.push(m),
            Some(Edit::Clear) => self.cleared.push(std::mem::take(&mut self.marks)),
        }
    }
}

mod toolbar;

struct Controls {
    tool: Tool,
    color: Color32,
    width: f32,
    font_size: f32,
    bold: bool,
    pass: bool,
    closed: bool,
}

pub struct Ink {
    area: WorkArea,
    controls: Arc<Mutex<Controls>>,
    layer: Arc<Mutex<Option<platform::LayeredWindow>>>,
    canvas: Canvas,
}

impl Ink {
    pub fn new(area: WorkArea, wake: impl Fn() + 'static) -> std::io::Result<Self> {
        let controls = Arc::new(Mutex::new(Controls {
            tool: Tool::Pen,
            color: RED,
            width: 3.,
            font_size: 24.,
            bold: false,
            pass: false,
            closed: false,
        }));
        let canvas = Canvas::new(area, controls.clone(), wake)?;
        Ok(Self {
            area,
            controls,
            canvas,
            layer: Default::default(),
        })
    }
    pub fn activate(&self, ctx: &Context, toggle: bool) {
        let mut c = self.controls.lock().unwrap();
        c.pass = toggle && !c.pass;
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                self.canvas.hwnd,
                native::SYNC,
                0,
                0,
            );
        }
        ctx.request_repaint_of(ViewportId::from_hash_of(BAR));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(tool: Tool) -> Mark {
        Mark {
            label: None,
            tool,
            stroke: Stroke::new(3_f32, RED),
            points: vec![pos2(10., 10.)],
        }
    }

    #[test]
    fn shift_constrains_shapes_and_keeps_only_latest_endpoint() {
        for tool in [Tool::Box, Tool::Oval] {
            let mut m = mark(tool);
            m.extend(pos2(80., 20.), false);
            m.extend(pos2(3., 30.), true);
            assert_eq!(m.points, [pos2(10., 10.), pos2(-10., 30.)]);
        }
        for tool in [Tool::Arrow, Tool::Line] {
            let mut m = mark(tool);
            m.extend(pos2(40., 11.), true);
            assert_eq!(m.points[1].y, 10.);
        }
    }

    #[test]
    fn text_history_preserves_style_and_lines() {
        let mut d = Drawing::default();
        let mut m = mark(Tool::Text);
        m.label = Some(Label {
            value: "第一行\n第二行".into(),
            size: 32.,
            bold: true,
        });
        d.draft = Some(m);
        d.commit();
        d.undo();
        assert!(d.marks.is_empty());
        d.redo();
        d.clear();
        d.undo();
        let label = d.marks[0].label.as_ref().unwrap();
        assert_eq!(label.value, "第一行\n第二行");
        assert!(label.bold && label.size == 32.);
    }

    #[test]
    fn undo_across_clear_and_branch() {
        let mut d = Drawing::default();
        d.draft = Some(mark(Tool::Pen));
        d.commit();
        d.clear();
        d.draft = Some(mark(Tool::Oval));
        d.commit();
        d.undo();
        d.undo();
        assert!(d.marks[0].tool == Tool::Pen);
        d.redo();
        assert!(d.marks.is_empty());
        d.redo();
        assert!(d.marks[0].tool == Tool::Oval);
        d.undo();
        d.draft = Some(mark(Tool::Arrow));
        d.commit();
        assert!(d.redo.is_empty());
    }
}
