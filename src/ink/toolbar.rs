use super::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWLP_HWNDPARENT, PostMessageW, SetWindowLongPtrW,
};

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
    let (rect, response) = ui.allocate_exact_size(vec2(38., 34.), Sense::click());
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(name);
    let p = ui.painter();
    let mint = Color32::from_rgb(102, 231, 196);
    let color = if selected {
        Color32::from_rgb(12, 45, 44)
    } else if matches!(icon, Icon::Exit) {
        Color32::from_rgb(255, 132, 130)
    } else {
        Color32::from_rgb(228, 232, 244)
    };
    if selected || response.hovered() {
        p.rect_filled(
            rect,
            8,
            if selected {
                mint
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
    if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(Key::Escape)) {
        c.closed = true;
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Z)) {
        send(native::UNDO);
    }
    if ctx.input_mut(|i| i.consume_key(Modifiers::CTRL, Key::Y)) {
        send(native::REDO);
    }
    CentralPanel::default()
        .frame(
            Frame::new()
                .fill(Color32::from_rgb(29, 32, 41))
                .stroke(Stroke::new(1_f32, Color32::from_gray(76)))
                .corner_radius(15)
                .inner_margin(8),
        )
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = vec2(4., 4.);
            ui.spacing_mut().interact_size.y = 0.;
            let (handle, r) = ui.allocate_exact_size(vec2(80., 14.), Sense::drag());
            ui.painter().rect_filled(
                Rect::from_center_size(handle.center(), vec2(28., 3.)),
                2,
                Color32::from_gray(139),
            );
            if r.on_hover_cursor(CursorIcon::Grab).drag_started() {
                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
            }
            for row in [
                [("鼠标穿透", None), ("画笔", Some(Tool::Pen))],
                [("直线", Some(Tool::Line)), ("箭头", Some(Tool::Arrow))],
                [("矩形", Some(Tool::Box)), ("椭圆", Some(Tool::Oval))],
            ] {
                ui.horizontal(|ui| {
                    for (name, tool) in row {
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
                });
            }
            let divider = |ui: &mut Ui| {
                let (r, _) = ui.allocate_exact_size(vec2(80., 7.), Sense::hover());
                ui.painter().hline(
                    r.x_range(),
                    r.center().y,
                    Stroke::new(1_f32, Color32::from_white_alpha(30)),
                );
            };
            divider(ui);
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
                        let (r, res) = ui.allocate_exact_size(vec2(24., 24.), Sense::click());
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
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.;
                for width in [2., 3., 6., 10.] {
                    let (r, res) = ui.allocate_exact_size(vec2(20., 25.), Sense::click());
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
                    ui.painter()
                        .circle_filled(r.center(), width / 2., Color32::WHITE);
                }
            });
            divider(ui);
            ui.horizontal(|ui| {
                if button(ui, Icon::Undo, "撤销", false) {
                    send(native::UNDO);
                }
                if button(ui, Icon::Redo, "重做", false) {
                    send(native::REDO);
                }
            });
            ui.horizontal(|ui| {
                if button(ui, Icon::Clear, "清空", false) {
                    send(native::CLEAR);
                }
                if button(ui, Icon::Exit, "退出画笔", false) {
                    c.closed = true;
                }
            });
        });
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
        let size = vec2(98., 330.);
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
