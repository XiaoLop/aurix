use std::f64::consts::PI;

use windows_sys::Win32::{
    Foundation::{COLORREF, POINT, RECT},
    Graphics::Gdi::{
        CreatePen, DC_BRUSH, DEFAULT_GUI_FONT, DT_CENTER, DT_END_ELLIPSIS, DT_NOPREFIX,
        DT_SINGLELINE, DT_VCENTER, DeleteObject, DrawTextW, FillRect, FrameRect, GetMonitorInfoW,
        GetStockObject, HDC, IntersectClipRect, MONITOR_DEFAULTTONEAREST, MONITORINFO,
        MonitorFromPoint, PS_SOLID, Polyline, RestoreDC, SaveDC, SelectObject, SetBkMode,
        SetDCBrushColor, SetTextColor, TRANSPARENT, TextOutW, WHITE_BRUSH,
    },
};

use crate::ui::CaptureMode;

use super::SelectionAction;

const PANEL: COLORREF = rgb([22, 26, 34]);
const BUTTON: COLORREF = rgb([42, 49, 61]);
const ACTIVE: COLORREF = rgb([31, 103, 87]);
const INK: COLORREF = rgb([255, 78, 86]);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Edges,
    Rectangle,
    Arrow,
    Pen,
    Mosaic,
    Text,
    Color,
}

pub(super) enum Mark {
    Rectangle(POINT, POINT),
    Arrow(POINT, POINT),
    Pen(Vec<POINT>),
    Mosaic(POINT, POINT),
    Text(POINT, Vec<u16>),
}

impl Mark {
    pub(super) fn start(tool: Tool, cursor: POINT) -> Option<Self> {
        match tool {
            Tool::Rectangle => Some(Self::Rectangle(cursor, cursor)),
            Tool::Arrow => Some(Self::Arrow(cursor, cursor)),
            Tool::Pen => Some(Self::Pen(vec![cursor])),
            Tool::Mosaic => Some(Self::Mosaic(cursor, cursor)),
            _ => None,
        }
    }

    pub(super) fn extend(&mut self, cursor: POINT) {
        match self {
            Self::Rectangle(_, end) | Self::Arrow(_, end) | Self::Mosaic(_, end) => *end = cursor,
            Self::Pen(points) => {
                if points
                    .last()
                    .is_some_and(|last| last.x != cursor.x || last.y != cursor.y)
                {
                    points.push(cursor);
                }
            }
            Self::Text(..) => {}
        }
    }

    pub(super) fn is_visible(&self) -> bool {
        match self {
            Self::Rectangle(start, end) | Self::Mosaic(start, end) => {
                start.x != end.x && start.y != end.y
            }
            Self::Arrow(start, end) => start.x != end.x || start.y != end.y,
            Self::Pen(points) => points.len() > 1,
            Self::Text(_, text) => !text.is_empty(),
        }
    }

    fn draw(&self, dc: HDC, selected: RECT, sample: &impl Fn(POINT) -> [u8; 3]) {
        match self {
            Self::Rectangle(start, end) => {
                let [left, right] = ordered(start.x, end.x);
                let [top, bottom] = ordered(start.y, end.y);
                stroke(
                    dc,
                    &[
                        POINT { x: left, y: top },
                        POINT { x: right, y: top },
                        POINT {
                            x: right,
                            y: bottom,
                        },
                        POINT { x: left, y: bottom },
                        POINT { x: left, y: top },
                    ],
                );
            }
            Self::Arrow(start, end) => {
                let dx = f64::from(end.x - start.x);
                let dy = f64::from(end.y - start.y);
                let angle = dy.atan2(dx);
                let size = (dx.hypot(dy) * 0.4).min(18.0);
                let wing = |direction: f64| POINT {
                    x: end.x - (size * direction.cos()).round() as i32,
                    y: end.y - (size * direction.sin()).round() as i32,
                };
                stroke(dc, &[*start, *end]);
                stroke(dc, &[wing(angle - PI / 6.0), *end, wing(angle + PI / 6.0)]);
            }
            Self::Pen(points) => stroke(dc, points),
            Self::Mosaic(start, end) => {
                let [left, right] = ordered(start.x, end.x);
                let [top, bottom] = ordered(start.y, end.y);
                let right = right.min(selected.right);
                let bottom = bottom.min(selected.bottom);
                const BLOCK: i32 = 12;
                for top in (top.max(selected.top)..bottom).step_by(BLOCK as usize) {
                    for left in (left.max(selected.left)..right).step_by(BLOCK as usize) {
                        let block = RECT {
                            left,
                            top,
                            right: (left + BLOCK).min(right),
                            bottom: (top + BLOCK).min(bottom),
                        };
                        let color = sample(POINT {
                            x: (block.left + block.right) / 2,
                            y: (block.top + block.bottom) / 2,
                        });
                        fill(dc, &block, rgb(color));
                    }
                }
            }
            Self::Text(point, text) => unsafe {
                SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, 0);
                TextOutW(
                    dc,
                    point.x + 1,
                    point.y + 1,
                    text.as_ptr(),
                    text.len() as i32,
                );
                SetTextColor(dc, INK);
                TextOutW(dc, point.x, point.y, text.as_ptr(), text.len() as i32);
            },
        }
    }
}

pub(super) fn draw_marks<'a>(
    dc: HDC,
    selected: RECT,
    marks: impl Iterator<Item = &'a Mark>,
    sample: impl Fn(POINT) -> [u8; 3],
) {
    unsafe {
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        IntersectClipRect(
            dc,
            selected.left,
            selected.top,
            selected.right,
            selected.bottom,
        );
        for mark in marks.filter(|mark| mark.is_visible()) {
            mark.draw(dc, selected, &sample);
        }
        RestoreDC(dc, saved);
    }
}

fn stroke(dc: HDC, points: &[POINT]) {
    unsafe {
        let pen = CreatePen(PS_SOLID, 3, INK);
        if !pen.is_null() {
            let previous = SelectObject(dc, pen);
            Polyline(dc, points.as_ptr(), points.len() as i32);
            SelectObject(dc, previous);
            DeleteObject(pen);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    Tool(Tool),
    Action(SelectionAction),
}

pub(super) struct Toolbar {
    pub(super) bounds: RECT,
    buttons: Vec<(RECT, Button, &'static str)>,
}

impl Toolbar {
    pub(super) fn new(selected: RECT, screen: RECT) -> Self {
        let tools = [
            (Tool::Edges, "调整选区"),
            (Tool::Rectangle, "矩形"),
            (Tool::Arrow, "箭头"),
            (Tool::Pen, "画笔"),
            (Tool::Mosaic, "马赛克"),
            (Tool::Text, "文字"),
            (Tool::Color, "取色"),
        ];
        let actions = [
            (SelectionAction::Mode(CaptureMode::Copy), "复制"),
            (SelectionAction::Mode(CaptureMode::Pin), "贴图"),
            (SelectionAction::Mode(CaptureMode::Ocr), "OCR"),
            (SelectionAction::Mode(CaptureMode::Translate), "翻译"),
            (SelectionAction::Save, "保存"),
        ];
        const PADDING: i32 = 4;
        const BUTTON_HEIGHT: i32 = 28;
        let width = (screen.right - screen.left).max(1).min(456);
        let height = 2 * BUTTON_HEIGHT + 3 * PADDING;
        let top = if selected.bottom + height + 6 <= screen.bottom {
            selected.bottom + 6
        } else if selected.top - height - 6 >= screen.top {
            selected.top - height - 6
        } else {
            selected.bottom - height - 6
        };
        let bounds = place(selected.right - width, top, width, height, screen);
        let mut buttons = Vec::with_capacity(tools.len() + actions.len());
        for (row, items) in [
            tools
                .into_iter()
                .map(|(tool, name)| (Button::Tool(tool), name))
                .collect::<Vec<_>>(),
            actions
                .into_iter()
                .map(|(action, name)| (Button::Action(action), name))
                .collect(),
        ]
        .into_iter()
        .enumerate()
        {
            let width = ((width - PADDING) / items.len() as i32).max(PADDING + 1);
            let top = bounds.top + PADDING + row as i32 * (BUTTON_HEIGHT + PADDING);
            for (index, (button, name)) in items.into_iter().enumerate() {
                let left = bounds.left + PADDING + index as i32 * width;
                buttons.push((
                    RECT {
                        left,
                        top,
                        right: left + width - PADDING,
                        bottom: top + BUTTON_HEIGHT,
                    },
                    button,
                    name,
                ));
            }
        }
        Self { bounds, buttons }
    }

    pub(super) fn hit(&self, cursor: POINT) -> Option<Button> {
        self.buttons
            .iter()
            .find_map(|(rect, button, _)| contains(*rect, cursor).then_some(*button))
    }

    pub(super) fn draw(&self, dc: HDC, cursor: Option<POINT>, tool: Tool, mode: CaptureMode) {
        fill(dc, &self.bounds, PANEL);
        for &(rect, button, name) in &self.buttons {
            let selected = button == Button::Tool(tool)
                || button == Button::Action(SelectionAction::Mode(mode));
            let hover = cursor.is_some_and(|cursor| contains(rect, cursor));
            let color = if selected {
                ACTIVE
            } else if hover {
                rgb([65, 77, 92])
            } else {
                BUTTON
            };
            fill(dc, &rect, color);
            label(dc, rect, name);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Edges {
    horizontal: i32,
    vertical: i32,
}

impl Edges {
    pub(super) fn hit(rect: RECT, cursor: POINT) -> Option<Self> {
        const RADIUS: i32 = 6;
        if cursor.x < rect.left - RADIUS
            || cursor.x > rect.right + RADIUS
            || cursor.y < rect.top - RADIUS
            || cursor.y > rect.bottom + RADIUS
        {
            return None;
        }
        let nearest = |point: i32, start: i32, end: i32| {
            let a = (point - start).abs();
            let b = (point - end).abs();
            if a.min(b) > RADIUS {
                0
            } else if a <= b {
                -1
            } else {
                1
            }
        };
        let horizontal = nearest(cursor.x, rect.left, rect.right);
        let vertical = nearest(cursor.y, rect.top, rect.bottom);
        (horizontal != 0 || vertical != 0).then_some(Self {
            horizontal,
            vertical,
        })
    }

    pub(super) fn adjust(
        self,
        mut rect: RECT,
        start: POINT,
        cursor: POINT,
        width: i32,
        height: i32,
    ) -> RECT {
        let dx = cursor.x - start.x;
        let dy = cursor.y - start.y;
        match self.horizontal {
            -1 => rect.left = (rect.left + dx).clamp(0, rect.right - 1),
            1 => rect.right = (rect.right + dx).clamp(rect.left + 1, width),
            _ => {}
        }
        match self.vertical {
            -1 => rect.top = (rect.top + dy).clamp(0, rect.bottom - 1),
            1 => rect.bottom = (rect.bottom + dy).clamp(rect.top + 1, height),
            _ => {}
        }
        rect
    }
}

pub(super) fn monitor_rect(origin: POINT, point: POINT, fallback: RECT) -> RECT {
    let monitor = unsafe {
        MonitorFromPoint(
            POINT {
                x: origin.x + point.x,
                y: origin.y + point.y,
            },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if monitor.is_null() || unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
        return fallback;
    }
    RECT {
        left: info.rcMonitor.left - origin.x,
        right: info.rcMonitor.right - origin.x,
        top: info.rcMonitor.top - origin.y,
        bottom: info.rcMonitor.bottom - origin.y,
    }
}

pub(super) fn place(left: i32, top: i32, width: i32, height: i32, screen: RECT) -> RECT {
    let left = left.clamp(screen.left, (screen.right - width).max(screen.left));
    let top = top.clamp(screen.top, (screen.bottom - height).max(screen.top));
    RECT {
        left,
        top,
        right: (left + width).min(screen.right),
        bottom: (top + height).min(screen.bottom),
    }
}

pub(super) fn contains(rect: RECT, point: POINT) -> bool {
    (rect.left..rect.right).contains(&point.x) && (rect.top..rect.bottom).contains(&point.y)
}

fn ordered(a: i32, b: i32) -> [i32; 2] {
    [a.min(b), a.max(b)]
}

pub(super) fn color_text([r, g, b]: [u8; 3], rgb_format: bool) -> String {
    if rgb_format {
        format!("rgb({r}, {g}, {b})")
    } else {
        format!("#{r:02X}{g:02X}{b:02X}")
    }
}

const fn rgb([r, g, b]: [u8; 3]) -> COLORREF {
    r as COLORREF | ((g as COLORREF) << 8) | ((b as COLORREF) << 16)
}

fn fill(dc: HDC, rect: &RECT, color: COLORREF) {
    unsafe {
        SetDCBrushColor(dc, color);
        FillRect(dc, rect, GetStockObject(DC_BRUSH));
    }
}

fn label(dc: HDC, mut rect: RECT, text: &str) {
    let text: Vec<_> = text.encode_utf16().collect();
    unsafe {
        let font = SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, rgb([244, 247, 250]));
        DrawTextW(
            dc,
            text.as_ptr(),
            text.len() as i32,
            &mut rect,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
        if !font.is_null() {
            SelectObject(dc, font);
        }
    }
}

pub(super) fn draw_dimensions(dc: HDC, bounds: RECT, selected: RECT, origin: POINT) {
    fill(dc, &bounds, PANEL);
    label(
        dc,
        bounds,
        &format!(
            "({}, {})   {} × {} px",
            origin.x + selected.left,
            origin.y + selected.top,
            selected.right - selected.left,
            selected.bottom - selected.top,
        ),
    );
}

pub(super) fn draw_magnifier(
    dc: HDC,
    bounds: RECT,
    cursor: POINT,
    sample: impl Fn(POINT) -> [u8; 3],
) {
    const CELL: i32 = 11;
    const GRID: i32 = 9;
    let left = bounds.left + (bounds.right - bounds.left - GRID * CELL) / 2;
    let top = bounds.top + 4;
    fill(dc, &bounds, PANEL);
    for y in 0..GRID {
        for x in 0..GRID {
            let cell = RECT {
                left: left + x * CELL,
                top: top + y * CELL,
                right: left + (x + 1) * CELL,
                bottom: top + (y + 1) * CELL,
            };
            fill(
                dc,
                &cell,
                rgb(sample(POINT {
                    x: cursor.x + x - GRID / 2,
                    y: cursor.y + y - GRID / 2,
                })),
            );
            if x == GRID / 2 && y == GRID / 2 {
                unsafe { FrameRect(dc, &cell, GetStockObject(WHITE_BRUSH)) };
            }
        }
    }
    let color = sample(cursor);
    label(
        dc,
        RECT {
            top: top + GRID * CELL,
            bottom: bounds.bottom - 17,
            ..bounds
        },
        &format!("{}  {}", color_text(color, false), color_text(color, true)),
    );
    label(
        dc,
        RECT {
            top: bounds.bottom - 17,
            ..bounds
        },
        "C 复制 HEX   Shift+C 复制 RGB",
    );
}
