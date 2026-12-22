use super::*;
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    UI::WindowsAndMessaging::{
        GWLP_HWNDPARENT, GetCursorPos, GetWindowRect, PostMessageW, SWP_NOACTIVATE,
        SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
    },
};

// Keep the whole window, including the color and font panel, on the canvas monitor.
fn constrain(x: i32, y: i32, width: i32, height: i32, bounds: RECT) -> (i32, i32) {
    (
        x.clamp(bounds.left, (bounds.right - width).max(bounds.left)),
        y.clamp(bounds.top, (bounds.bottom - height).max(bounds.top)),
    )
}

fn drag_toolbar(canvas: usize, grab: Vec2) {
    let hwnd = bar_window();
    let mut bounds = RECT::default();
    let mut rect = RECT::default();
    let mut cursor = POINT::default();
    unsafe {
        if hwnd.is_null()
            || GetWindowRect(canvas as _, &mut bounds) == 0
            || GetWindowRect(hwnd, &mut rect) == 0
            || GetCursorPos(&mut cursor) == 0
        {
            return;
        }
        // Use physical coordinates throughout, including the rounded viewport size.
        let (x, y) = constrain(
            cursor.x - grab.x.round() as i32,
            cursor.y - grab.y.round() as i32,
            rect.right - rect.left,
            rect.bottom - rect.top,
            bounds,
        );
        if (x, y) != (rect.left, rect.top) {
            SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
            );
        }
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Pointer,
    Draw(Tool),
    Undo,
    Redo,
    Clear,
    Exit,
}

fn button(ui: &mut Ui, icon: Icon, name: &str, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(36., 34.), Sense::click());
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(name);
    let p = ui.painter();
    let mint = Color32::from_rgb(102, 231, 196);
    let color = if selected {
        mint
    } else if response.hovered() && matches!(icon, Icon::Exit | Icon::Clear) {
        Color32::from_rgb(255, 132, 130)
    } else {
        Color32::from_rgb(228, 232, 244)
    };
    if selected || response.hovered() {
        p.rect_filled(
            rect,
            8,
            if selected {
                Color32::from_rgba_unmultiplied(102, 231, 196, 36)
            } else {
                Color32::from_white_alpha(25)
            },
        );
    }
    let at = |x: f32, y: f32| rect.center() + vec2(x, y);
    let stroke = Stroke::new(1.7_f32, color);
    let line = |points: &[(f32, f32)]| {
        p.add(Shape::line(
            points.iter().map(|&(x, y)| at(x, y)).collect(),
            stroke,
        ));
    };
    match icon {
        Icon::Pointer => line(&[
            (-7., -9.),
            (8., 1.),
            (2., 2.),
            (5., 8.),
            (2., 9.),
            (-1., 3.),
            (-5., 8.),
            (-7., -9.),
        ]),
        Icon::Draw(Tool::Text) => {
            line(&[(-7., -5.), (-7., -8.), (7., -8.), (7., -5.)]);
            line(&[(0., -8.), (0., 8.)]);
            line(&[(-4., 8.), (4., 8.)]);
        }
        Icon::Draw(Tool::Pen) => {
            line(&[
                (-8., 8.),
                (-7., 4.),
                (5., -8.),
                (8., -5.),
                (-4., 7.),
                (-8., 8.),
            ]);
            line(&[(2., -5.), (5., -2.)]);
        }
        Icon::Draw(Tool::Line) => line(&[(-7., 7.), (7., -7.)]),
        Icon::Draw(Tool::Arrow) => {
            line(&[(-7., 7.), (7., -7.)]);
            line(&[(-1., -7.), (7., -7.), (7., 1.)]);
        }
        Icon::Draw(Tool::Box) => {
            p.rect_stroke(
                Rect::from_center_size(rect.center(), vec2(17., 14.)),
                2,
                stroke,
                StrokeKind::Middle,
            );
        }
        Icon::Draw(Tool::Oval) => {
            p.add(Shape::ellipse_stroke(rect.center(), vec2(9., 7.), stroke));
        }
        Icon::Undo | Icon::Redo => {
            let k = if matches!(icon, Icon::Undo) { 1. } else { -1. };
            line(&[(-3. * k, -8.), (-8. * k, -3.), (-3. * k, 2.)]);
            line(&[
                (-8. * k, -3.),
                (2. * k, -3.),
                (5. * k, -2.),
                (7. * k, 0.),
                (8. * k, 3.),
                (8. * k, 7.),
            ]);
        }
        Icon::Clear => {
            line(&[(-6., -3.), (-5., 8.), (5., 8.), (6., -3.)]);
            line(&[(-8., -5.), (8., -5.)]);
            line(&[(-2., -8.), (2., -8.)]);
            for x in [-2., 2.] {
                line(&[(x, -1.), (x, 5.)]);
            }
        }
        Icon::Exit => {
            line(&[(-6., -6.), (6., 6.)]);
            line(&[(-6., 6.), (6., -6.)]);
        }
    }
    response.clicked()
}

fn toolbar(ctx: &Context, c: &mut Controls, canvas: usize) {
    let send = |msg| unsafe {
        PostMessageW(canvas as _, msg, 0, 0);
    };
    let id = Id::new((BAR, canvas, "palette"));
    let mut open = ctx.data(|d| d.get_temp::<bool>(id).unwrap_or_default());
    let escape = ctx.input(|i| i.key_pressed(Key::Escape));
    if ctx.input(|i| i.viewport().close_requested())
        || (escape && !open)
        || (!c.pass && ctx.input(|i| i.pointer.secondary_clicked()))
    {
        c.closed = true;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z)) {
        send(native::UNDO);
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Y)) {
        send(native::REDO);
    }
    if escape {
        open = false;
    }
    let frame = Frame::new()
        .fill(Color32::from_rgb(34, 37, 45))
        .stroke(Stroke::new(1_f32, Color32::from_gray(76)))
        .corner_radius(16)
        .inner_margin(7);
    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
        // Transparent pixels outside the panels pass clicks through the layered window.
        let origin = ui.max_rect().right_top() - vec2(52., 0.);
        let mut rail =
            ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(origin, vec2(52., 486.))));
        frame.show(&mut rail, |ui| {
            ui.spacing_mut().item_spacing = vec2(2., 2.);
            ui.spacing_mut().interact_size.y = 0.;
            let (handle, r) = ui.allocate_exact_size(vec2(36., 14.), Sense::drag());
            ui.painter().rect_filled(
                Rect::from_center_size(handle.center(), vec2(20., 3.)),
                2,
                Color32::from_gray(139),
            );
            if r.on_hover_cursor(CursorIcon::Grab).dragged_by(PointerButton::Primary)
                && let Some(origin) = ctx.input(|i| i.pointer.press_origin())
            {
                drag_toolbar(canvas, origin.to_vec2() * ctx.pixels_per_point());
            }
            for (name, tool) in [
                ("鼠标穿透", None),
                ("画笔", Some(Tool::Pen)),
                ("直线", Some(Tool::Line)),
                ("箭头", Some(Tool::Arrow)),
                ("矩形", Some(Tool::Box)),
                ("椭圆", Some(Tool::Oval)),
                ("文字", Some(Tool::Text)),
            ] {
                if button(
                    ui,
                    tool.map_or(Icon::Pointer, Icon::Draw),
                    name,
                    tool == (!c.pass).then_some(c.tool),
                ) {
                    if let Some(t) = tool {
                        c.tool = t;
                    }
                    c.pass = tool.is_none();
                    send(native::SYNC);
                }
            }
            let divider = |ui: &mut Ui| {
                let (r, _) = ui.allocate_exact_size(vec2(36., 7.), Sense::hover());
                ui.painter().hline(
                    r.x_range(),
                    r.center().y,
                    Stroke::new(1_f32, Color32::from_white_alpha(30)),
                );
            };
            divider(ui);
            let (rect, toggle) = ui.allocate_exact_size(vec2(36., 34.), Sense::click());
            let toggle = toggle
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if c.tool == Tool::Text {
                    "颜色与字体"
                } else {
                    "颜色与粗细"
                });
            if toggle.clicked() {
                open = !open;
            }
            if open || toggle.hovered() {
                ui.painter()
                    .rect_filled(rect, 9, Color32::from_white_alpha(24));
            }
            ui.painter().circle_filled(rect.center(), 8., c.color);
            ui.painter()
                .circle_stroke(rect.center(), 11., Stroke::new(1.5_f32, c.color));
            divider(ui);
            for (icon, name, msg) in [
                (Icon::Undo, "撤销", native::UNDO),
                (Icon::Redo, "重做", native::REDO),
                (Icon::Clear, "清空", native::CLEAR),
            ] {
                if button(ui, icon, name, false) {
                    send(msg);
                }
            }
            if button(ui, Icon::Exit, "退出画笔", false) {
                c.closed = true;
            }
            if open {
                let pos = pos2(origin.x - 108., rect.center().y - 50.);
                let mut fly = ui.new_child(
                    UiBuilder::new().max_rect(Rect::from_min_size(pos, vec2(96., 105.))),
                );
                let popup = frame.show(&mut fly, |ui| {
                    ui.spacing_mut().item_spacing = vec2(4., 4.);
                    ui.spacing_mut().interact_size.y = 0.;
                    for row in [
                        [
                            RED,
                            Color32::from_rgb(255, 155, 57),
                            Color32::from_rgb(255, 222, 89),
                        ],
                        [
                            Color32::from_rgb(79, 224, 163),
                            Color32::from_rgb(90, 163, 255),
                            Color32::WHITE,
                        ],
                    ] {
                        ui.horizontal(|ui| {
                            for color in row {
                                let (r, res) =
                                    ui.allocate_exact_size(vec2(24., 24.), Sense::click());
                                if res.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                                    c.color = color;
                                }
                                ui.painter().circle_filled(r.center(), 7.5, color);
                                if c.color == color {
                                    ui.painter().circle_stroke(
                                        r.center(),
                                        10.5,
                                        Stroke::new(1.5_f32, color),
                                    );
                                }
                            }
                        });
                    }
                    if c.tool == Tool::Text {
                        for row in [[16., 24.], [32., 48.]] {
                            ui.horizontal(|ui| {
                                for size in row {
                                    if ui
                                        .add_sized(
                                            [38., 23.],
                                            Button::new(format!("{size}"))
                                                .selected(c.font_size == size),
                                        )
                                        .clicked()
                                    {
                                        c.font_size = size;
                                    }
                                }
                            });
                        }
                        ui.toggle_value(&mut c.bold, RichText::new("B  加粗").strong());
                    } else {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.;
                            for width in [2., 3., 6., 10.] {
                                let (r, res) =
                                    ui.allocate_exact_size(vec2(20., 25.), Sense::click());
                                if res
                                    .on_hover_cursor(CursorIcon::PointingHand)
                                    .on_hover_text(format!("{width} px"))
                                    .clicked()
                                {
                                    c.width = width;
                                }
                                if c.width == width {
                                    ui.painter()
                                        .rect_filled(r, 5, Color32::from_white_alpha(30));
                                }
                                ui.painter().circle_filled(r.center(), width / 2., c.color);
                            }
                        });
                    }
                });
                if !toggle.clicked() && popup.response.clicked_elsewhere() {
                    open = false;
                }
            }
        });
    });
    ctx.data_mut(|d| d.insert_temp(id, open));
}

impl Ink {
    pub fn show(&self, ctx: &Context, hotkey: &Hotkey) -> bool {
        if self.controls.lock().unwrap().closed {
            let h = bar_window();
            if !h.is_null() {
                unsafe {
                    SetWindowLongPtrW(h, GWLP_HWNDPARENT, 0);
                }
            }
            return false;
        }
        let controls = self.controls.clone();
        let canvas = self.canvas.hwnd as usize;
        let wake = hotkey.repaint_callback(ctx);
        let layer = self.layer.clone();
        let area = self.area;
        let size = vec2(160., 486.);
        let builder = ViewportBuilder::default()
            .with_title(BAR)
            .with_inner_size(size)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_always_on_top()
            .with_taskbar(false)
            .with_drag_and_drop(false);
        ctx.show_viewport_deferred(ViewportId::from_hash_of(BAR), builder, move |ctx, _| {
            let mut layer = layer.lock().unwrap();
            if layer.is_none() {
                let hwnd = bar_window();
                if hwnd.is_null() {
                    ctx.request_repaint();
                    return;
                }
                let s = area.logical().size();
                area.place(
                    hwnd,
                    pos2((s.x - size.x - 24.).max(0.), ((s.y - size.y) / 2.).max(0.)),
                    Some(size),
                );
                unsafe {
                    SetWindowLongPtrW(hwnd, GWLP_HWNDPARENT, canvas as isize);
                }
                *layer = Some(platform::LayeredWindow::new(hwnd, true));
            }
            let mut c = controls.lock().unwrap();
            toolbar(ctx, &mut c, canvas);
            if c.closed {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
                wake();
            }
            layer.as_ref().unwrap().paint(ctx);
        });
        true
    }
}
fn bar_window() -> windows_sys::Win32::Foundation::HWND {
    platform::find_process_window(&BAR.encode_utf16().chain([0]).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_stays_on_its_monitor_even_with_negative_coordinates() {
        let bounds = RECT {
            left: -1920,
            top: -120,
            right: 0,
            bottom: 960,
        };
        let drag = |x, y| constrain(x, y, 200, 608, bounds);
        assert_eq!(drag(-2100, -200), (-1920, -120));
        assert_eq!(drag(100, -200), (-200, -120));
        assert_eq!(drag(-2100, 1000), (-1920, 352));
        assert_eq!(drag(100, 1000), (-200, 352));
        assert_eq!(drag(-800, 200), (-800, 200));
        assert_eq!(constrain(-800, 200, 200, 1200, bounds), (-800, -120));
    }
}
