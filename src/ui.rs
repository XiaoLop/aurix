use eframe::egui::{
    self, Align2, Color32, Context, CornerRadius, FontData, FontFamily, FontId, Id, Key, Modifiers,
    Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo,
    WidgetType, pos2, vec2,
};

const ISLAND_BG: Color32 = Color32::from_rgb(12, 13, 17);
const ISLAND_SURFACE: Color32 = Color32::from_rgb(20, 22, 29);
const ISLAND_HOVER: Color32 = Color32::from_rgb(29, 32, 42);
const ISLAND_ACTIVE: Color32 = Color32::from_rgb(31, 41, 56);
const ISLAND_FIELD: Color32 = Color32::from_rgb(16, 18, 24);
const RIM: Color32 = Color32::from_rgba_unmultiplied(255, 255, 255, 28);
const RIM_SOFT: Color32 = Color32::from_rgba_unmultiplied(255, 255, 255, 14);
const TEXT: Color32 = Color32::from_rgb(245, 247, 252);
const MUTED: Color32 = Color32::from_rgb(150, 158, 176);
const DIM: Color32 = Color32::from_rgb(98, 106, 124);
const MINT: Color32 = Color32::from_rgb(110, 231, 183);
const CYAN: Color32 = Color32::from_rgb(96, 195, 255);
const VIOLET: Color32 = Color32::from_rgb(176, 148, 255);
const AMBER: Color32 = Color32::from_rgb(251, 191, 108);
const CORAL: Color32 = Color32::from_rgb(251, 113, 133);

pub fn configure(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(egui::Visuals {
        override_text_color: Some(TEXT),
        selection: egui::style::Selection {
            bg_fill: ISLAND_ACTIVE,
            stroke: Stroke::new(1.0_f32, MINT),
        },
        ..egui::Visuals::dark()
    });
    if let Some(windows) = std::env::var_os("WINDIR") {
        let fonts_dir = std::path::PathBuf::from(windows).join("Fonts");
        let mut fonts = egui::FontDefinitions::default();
        let mut loaded_count = 0_usize;
        for (name, file) in [("Segoe UI", "segoeui.ttf"), ("Microsoft YaHei", "msyh.ttc")] {
            if let Ok(bytes) = std::fs::read(fonts_dir.join(file)) {
                fonts
                    .font_data
                    .insert(name.into(), FontData::from_owned(bytes).into());
                fonts
                    .families
                    .entry(FontFamily::Proportional)
                    .or_default()
                    .push(name.into());
                loaded_count += 1;
            }
        }
        if loaded_count > 0 {
            if let Some(list) = fonts.families.get_mut(&FontFamily::Proportional) {
                // Keep Segoe UI / Microsoft YaHei ahead of built-in fallback fonts.
                list.rotate_right(loaded_count);
            }
            ctx.set_fonts(fonts);
        }
    }
}

pub enum Action {
    Search(&'static str),
    Hide,
    Quit,
}

pub fn window_keys(ctx: &Context) -> Option<Action> {
    ctx.input_mut(|input| {
        if input.consume_key(Modifiers::CTRL, Key::Q) {
            Some(Action::Quit)
        } else if input.consume_key(Modifiers::NONE, Key::Escape) {
            Some(Action::Hide)
        } else {
            None
        }
    })
}

fn child_window_keys(ctx: &Context) -> Option<Action> {
    window_keys(ctx)
        .or_else(|| ctx.input(|input| input.viewport().close_requested().then_some(Action::Hide)))
}

#[derive(Default)]
pub struct Palette {
    query: String,
    selected: usize,
    preview: Option<&'static str>,
}

impl Palette {
    pub fn search(&mut self, query: &str) {
        self.query = query.into();
        self.selected = 0;
        self.preview = None;
    }

    pub fn draw(
        &mut self,
        ctx: &Context,
        opacity: f32,
        morph: f32,
        time: f32,
        enabled: bool,
        focus: bool,
    ) -> Option<Action> {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                let bounds = ui.max_rect();

                let pill_w = 228.0_f32;
                let pill_h = 44.0_f32;
                let full_w = 556.0_f32;
                let full_h = 356.0_f32;

                let width = (pill_w + (full_w - pill_w) * morph).max(pill_w);
                let height = (pill_h + (full_h - pill_h) * morph).max(pill_h);
                let island = Rect::from_center_size(
                    pos2(bounds.center().x, bounds.top() + 10.0 + height * 0.5),
                    vec2(width, height),
                );
                let radius = (22.0 + 6.0 * morph.clamp(0.0, 1.0)).round() as u8;

                let painter = ui.painter();
                draw_ambient_glow(painter, island, radius, MINT, CYAN, opacity);
                painter.rect(
                    island.shrink(0.5),
                    radius,
                    ISLAND_BG,
                    Stroke::new(1.0_f32, RIM),
                    StrokeKind::Inside,
                );

                // Subtle top specular highlight inside the Dynamic Island capsule.
                let sheen_w = (island.width() * 0.45).max(80.0);
                painter.line_segment(
                    [
                        pos2(island.center().x - sheen_w * 0.5, island.top() + 1.5),
                        pos2(island.center().x + sheen_w * 0.5, island.top() + 1.5),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 36)),
                );

                let input_id = Id::new("palette-search");
                if focus && enabled {
                    ui.memory_mut(|memory| memory.request_focus(input_id));
                }
                let keys = if enabled {
                    ctx.input_mut(|input| {
                        (
                            input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp),
                            input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown),
                            input.consume_key(Modifiers::NONE, Key::Enter),
                        )
                    })
                } else {
                    (0, 0, false)
                };

                // Header bar (always visible inside the morphing pill).
                let header_painter = painter.with_clip_rect(island.shrink(1.0));
                draw_daozai_orb(&header_painter, pos2(island.left() + 28.0, island.top() + 24.0), time);
                label(
                    &header_painter,
                    pos2(island.left() + 52.0, island.top() + 24.0),
                    Align2::LEFT_CENTER,
                    "XL Island",
                    14.5,
                    TEXT,
                );

                let pulse = 0.5 + 0.5 * (time * 3.0).sin();
                let status_pill = Rect::from_min_size(
                    pos2(island.left() + 118.0, island.top() + 14.0),
                    vec2(58.0, 20.0),
                );
                header_painter.rect(
                    status_pill,
                    10,
                    ISLAND_SURFACE,
                    Stroke::new(1.0_f32, RIM_SOFT),
                    StrokeKind::Inside,
                );
                header_painter.circle_filled(
                    pos2(status_pill.left() + 11.0, status_pill.center().y),
                    3.0,
                    MINT.gamma_multiply(0.65 + 0.35 * pulse),
                );
                label(
                    &header_painter,
                    pos2(status_pill.left() + 19.0, status_pill.center().y),
                    Align2::LEFT_CENTER,
                    "Live",
                    11.0,
                    MINT,
                );

                let body_alpha = ((morph - 0.22) / 0.55).clamp(0.0, 1.0);
                let mut hide_clicked = false;
                if body_alpha > 0.02 {
                    let body_rect = island.shrink(1.0);
                    hide_clicked = ui
                        .scope_builder(UiBuilder::new().max_rect(body_rect), |body_ui| {
                            body_ui.set_clip_rect(body_rect);
                            body_ui.multiply_opacity(body_alpha);

                            let bp = body_ui.painter().clone();
                            draw_spectrum(
                                &bp,
                                pos2(island.right() - 156.0, island.top() + 24.0),
                                5,
                                time,
                                CYAN,
                                VIOLET,
                            );

                            let shortcut = Rect::from_min_size(
                                pos2(island.right() - 114.0, island.top() + 13.0),
                                vec2(62.0, 22.0),
                            );
                            keycap(&bp, shortcut, "Alt + X");

                            let hide_rect = Rect::from_min_size(
                                pos2(island.right() - 44.0, island.top() + 11.0),
                                vec2(26.0, 26.0),
                            );
                            let hide =
                                pill_button(body_ui, hide_rect, "Hide windows", enabled, false, 13);
                            icon(&bp, Icon::Close, hide.rect.center(), 13.0, MUTED);

                            let search = Rect::from_min_size(
                                pos2(island.left() + 16.0, island.top() + 50.0),
                                vec2((island.width() - 32.0).max(80.0), 44.0),
                            );
                            let focused = body_ui.memory(|memory| memory.has_focus(input_id));
                            let focus_t =
                                ctx.animate_bool_responsive(input_id.with("focus-ring"), focused);
                            let search_stroke = RIM_SOFT
                                .lerp_to_gamma(MINT.lerp_to_gamma(CYAN, 0.35), focus_t);
                            bp.rect(
                                search,
                                15,
                                ISLAND_FIELD,
                                Stroke::new(1.0_f32 + 0.4 * focus_t, search_stroke),
                                StrokeKind::Inside,
                            );
                            icon(
                                &bp,
                                Icon::Search,
                                search.left_center() + vec2(21.0, 0.0),
                                17.0,
                                if focused { MINT } else { MUTED },
                            );

                            let input = body_ui.put(
                                search
                                    .shrink2(vec2(0.0, 5.0))
                                    .with_min_x(search.left() + 40.0)
                                    .with_max_x(search.right() - 14.0),
                                egui::TextEdit::singleline(&mut self.query)
                                    .id(input_id)
                                    .frame(false)
                                    .interactive(enabled && body_alpha > 0.6)
                                    .margin(Vec2::ZERO)
                                    .vertical_align(egui::Align::Center)
                                    .font(FontId::proportional(16.5))
                                    .text_color(TEXT)
                                    .hint_text(
                                        egui::RichText::new("Search apps, files, commands…")
                                            .color(DIM),
                                    ),
                            );
                            if input.changed() {
                                self.selected = 0;
                                self.preview = None;
                            }

                            let results = self.results();
                            if results.is_empty() {
                                let empty = Rect::from_min_size(
                                    pos2(island.left() + 16.0, island.top() + 110.0),
                                    vec2((island.width() - 32.0).max(80.0), 178.0),
                                );
                                bp.rect(
                                    empty,
                                    16,
                                    ISLAND_SURFACE,
                                    Stroke::new(1.0_f32, RIM_SOFT),
                                    StrokeKind::Inside,
                                );
                                label(
                                    &bp,
                                    empty.center() - vec2(0.0, 10.0),
                                    Align2::CENTER_CENTER,
                                    "No matching items",
                                    15.0,
                                    TEXT,
                                );
                                label(
                                    &bp,
                                    empty.center() + vec2(0.0, 14.0),
                                    Align2::CENTER_CENTER,
                                    "Try another keyword or clear your query.",
                                    12.5,
                                    MUTED,
                                );
                            } else {
                                let count = results.len();
                                self.selected =
                                    (self.selected + count + keys.1 % count - keys.0 % count)
                                        % count;
                                if keys.2 {
                                    self.preview = Some(results[self.selected].name);
                                }
                                for (index, item) in results.into_iter().enumerate() {
                                    let row = Rect::from_min_size(
                                        pos2(
                                            island.left() + 16.0,
                                            island.top() + 106.0 + index as f32 * 48.0,
                                        ),
                                        vec2((island.width() - 32.0).max(80.0), 43.0),
                                    );
                                    let selected = self.selected == index;
                                    if pill_button(body_ui, row, item.name, enabled, selected, 14)
                                        .clicked()
                                    {
                                        self.selected = index;
                                        self.preview = Some(item.name);
                                    }
                                    if selected {
                                        bp.rect_filled(
                                            Rect::from_center_size(
                                                row.left_center() + vec2(4.0, 0.0),
                                                vec2(3.0, 20.0),
                                            ),
                                            2,
                                            MINT,
                                        );
                                    }
                                    tile(&bp, item, row.left_center() + vec2(26.0, 0.0), 28.0);
                                    label(
                                        &bp,
                                        row.left_center() + vec2(50.0, 0.0),
                                        Align2::LEFT_CENTER,
                                        item.name,
                                        14.5,
                                        TEXT,
                                    );
                                    kind_badge(
                                        &bp,
                                        pos2(row.right() - 12.0, row.center().y),
                                        item.kind,
                                        item.color,
                                    );
                                }
                            }

                            // Footer bar
                            let footer_y = island.bottom() - 40.0;
                            bp.hline(
                                island.left() + 18.0..=island.right() - 18.0,
                                footer_y,
                                Stroke::new(1.0_f32, RIM_SOFT),
                            );
                            if let Some(preview) = self.preview {
                                let badge = Rect::from_min_size(
                                    pos2(island.left() + 16.0, footer_y + 9.0),
                                    vec2(170.0, 22.0),
                                );
                                bp.rect(
                                    badge,
                                    11,
                                    MINT.gamma_multiply(0.14),
                                    Stroke::new(1.0_f32, MINT.gamma_multiply(0.45)),
                                    StrokeKind::Inside,
                                );
                                label(
                                    &bp,
                                    badge.center(),
                                    Align2::CENTER_CENTER,
                                    &format!("Selected: {preview}"),
                                    11.5,
                                    MINT,
                                );
                            } else {
                                label(
                                    &bp,
                                    pos2(island.left() + 20.0, footer_y + 20.0),
                                    Align2::LEFT_CENTER,
                                    "↑ ↓  Navigate    ·    Enter  Select",
                                    11.5,
                                    MUTED,
                                );
                            }
                            label(
                                &bp,
                                pos2(island.right() - 20.0, footer_y + 20.0),
                                Align2::RIGHT_CENTER,
                                "Esc  Collapse",
                                11.5,
                                DIM,
                            );
                            hide.clicked()
                        })
                        .inner;
                }

                hide_clicked.then_some(Action::Hide)
            })
            .inner
    }

    fn results(&self) -> Vec<&'static Item> {
        let needle = self.query.trim().to_lowercase();
        if needle.is_empty() {
            return vec![&WORKBENCH, &PROJECTS, &SOURCE, &SPEC];
        }
        ITEMS
            .iter()
            .copied()
            .filter(|item| {
                item.name.to_lowercase().contains(&needle)
                    || item.kind.to_lowercase().contains(&needle)
            })
            .take(4)
            .collect()
    }
}

pub fn dock(
    ctx: &Context,
    opacity: f32,
    slide: f32,
    time: f32,
    enabled: bool,
) -> Option<Action> {
    edge_surface(ctx, opacity, Edge::Left, |ui, bounds| {
        let painter = ui.painter().clone();
        let mut action = child_window_keys(ctx);

        // Top live island indicator dot
        let pulse = 0.55 + 0.45 * (time * 2.6).sin();
        painter.circle_filled(
            pos2(bounds.center().x - 2.0, bounds.top() + 18.0),
            3.2,
            MINT.gamma_multiply(pulse),
        );

        let apps = [
            &WORKBENCH,
            &EDITOR,
            &TERMINAL,
            &PROJECTS,
            &NOTES,
            &CALCULATOR,
        ];
        for (index, item) in apps.into_iter().enumerate() {
            let item_t = ((slide - index as f32 * 0.04) / 0.76).clamp(0.0, 1.0);
            let offset_x = (1.0 - item_t) * -14.0;
            let rect = area(bounds, 15.0 + offset_x, 32.0 + index as f32 * 52.0, 50.0, 46.0);
            let response = pill_button(ui, rect, item.name, enabled, false, 14)
                .on_hover_text(item.name);
            let hover_t = ctx.animate_bool_responsive(Id::new(("dock-hover", index)), response.hovered());
            if hover_t > 0.01 {
                painter.rect_stroke(
                    rect,
                    14,
                    Stroke::new(1.0_f32, item.color.gamma_multiply(0.35 * hover_t)),
                    StrokeKind::Inside,
                );
            }
            if response.clicked() {
                action = Some(Action::Search(item.name));
            }
            let base_size = if index == 0 { 34.0 } else { 31.0 };
            tile(
                &painter,
                item,
                rect.center(),
                base_size + 3.0 * hover_t,
            );
        }

        painter.hline(
            bounds.left() + 18.0..=bounds.right() - 22.0,
            bounds.top() + 354.0,
            Stroke::new(1.0_f32, RIM_SOFT),
        );

        let quit_rect = area(bounds, 15.0, 366.0, 50.0, 40.0);
        let quit = pill_button(ui, quit_rect, "Quit XL Tools", enabled, false, 14)
            .on_hover_text("Quit XL Tools (Ctrl + Q)");
        let quit_hover = ctx.animate_bool_responsive(Id::new("dock-quit-hover"), quit.hovered());
        let power_color = MUTED.lerp_to_gamma(CORAL, quit_hover);
        if quit_hover > 0.01 {
            painter.rect_filled(
                quit_rect,
                14,
                CORAL.gamma_multiply(0.14 * quit_hover),
            );
        }
        icon(&painter, Icon::Power, quit.rect.center(), 19.0, power_color);
        if quit.clicked() {
            action = Some(Action::Quit);
        }

        // Subtle inner edge grip indicator
        painter.rect_filled(
            Rect::from_center_size(pos2(bounds.right() - 6.0, bounds.center().y), vec2(3.0, 34.0)),
            2,
            Color32::from_rgba_unmultiplied(255, 255, 255, 34),
        );

        action
    })
}

pub fn shelf(
    ctx: &Context,
    opacity: f32,
    slide: f32,
    time: f32,
    enabled: bool,
) -> Option<Action> {
    edge_surface(ctx, opacity, Edge::Right, |ui, bounds| {
        let painter = ui.painter().clone();
        let mut action = child_window_keys(ctx);

        let card_offset = (1.0 - slide) * 16.0;

        // Top Daozai-style Dynamic Live Activity Card (UI & animation showcase)
        let widget = area(bounds, 18.0 + card_offset, 16.0, bounds.width() - 32.0, 86.0);
        painter.rect(
            widget,
            18,
            ISLAND_SURFACE,
            Stroke::new(1.0_f32, RIM_SOFT),
            StrokeKind::Inside,
        );
        let orb_center = pos2(widget.left() + 28.0, widget.top() + 34.0);
        let ring_pulse = 0.5 + 0.5 * (time * 2.2).sin();
        painter.circle_filled(
            orb_center,
            16.0 + 2.0 * ring_pulse,
            VIOLET.gamma_multiply(0.16),
        );
        painter.circle_filled(orb_center, 13.0, VIOLET.lerp_to_gamma(CYAN, 0.35));
        icon(&painter, Icon::Wave, orb_center, 15.0, ISLAND_BG);

        label(
            &painter,
            pos2(widget.left() + 52.0, widget.top() + 26.0),
            Align2::LEFT_CENTER,
            "Focus · Ambient",
            13.5,
            TEXT,
        );
        label(
            &painter,
            pos2(widget.left() + 52.0, widget.top() + 44.0),
            Align2::LEFT_CENTER,
            "Dynamic Island Active",
            11.0,
            MINT,
        );
        draw_spectrum(
            &painter,
            pos2(widget.right() - 26.0, widget.top() + 34.0),
            5,
            time + 0.8,
            MINT,
            CYAN,
        );

        // Animated progress pill inside live widget
        let track = Rect::from_min_size(
            pos2(widget.left() + 14.0, widget.bottom() - 16.0),
            vec2(widget.width() - 28.0, 4.0),
        );
        painter.rect_filled(track, 2, ISLAND_FIELD);
        let progress = (0.35 + 0.30 * (time * 0.45).sin()).clamp(0.12, 0.92);
        painter.rect_filled(
            track.with_max_x(track.left() + track.width() * progress),
            2,
            CYAN.lerp_to_gamma(MINT, progress),
        );

        // Quick spaces grid
        label(
            &painter,
            pos2(bounds.left() + 20.0, 122.0),
            Align2::LEFT_CENTER,
            "Quick spaces",
            12.5,
            MUTED,
        );
        let col_gap = 8.0;
        let col_w = (bounds.width() - 32.0 - col_gap * 2.0) / 3.0;
        for (index, item) in [&PROJECTS, &DESKTOP, &DOWNLOADS].into_iter().enumerate() {
            let item_t = ((slide - (index + 1) as f32 * 0.05) / 0.78).clamp(0.0, 1.0);
            let item_offset = (1.0 - item_t) * 18.0;
            let rect = area(
                bounds,
                18.0 + index as f32 * (col_w + col_gap) + item_offset,
                136.0,
                col_w,
                74.0,
            );
            painter.rect(
                rect,
                16,
                ISLAND_SURFACE,
                Stroke::new(1.0_f32, RIM_SOFT),
                StrokeKind::Inside,
            );
            let resp = pill_button(ui, rect, item.name, enabled, false, 16);
            if resp.clicked() {
                action = Some(Action::Search(item.name));
            }
            let hover_t = ctx.animate_bool_responsive(Id::new(("shelf-space", index)), resp.hovered());
            if hover_t > 0.01 {
                painter.rect_stroke(
                    rect,
                    16,
                    Stroke::new(1.0_f32, item.color.gamma_multiply(0.45 * hover_t)),
                    StrokeKind::Inside,
                );
            }
            tile(
                &painter,
                item,
                rect.center_top() + vec2(0.0, 25.0 - 1.5 * hover_t),
                32.0,
            );
            label(
                &painter,
                rect.center_bottom() - vec2(0.0, 14.0),
                Align2::CENTER_CENTER,
                item.name,
                11.5,
                TEXT,
            );
        }

        // Quick files list
        label(
            &painter,
            pos2(bounds.left() + 20.0, 232.0),
            Align2::LEFT_CENTER,
            "Quick files",
            12.5,
            MUTED,
        );
        let count_pill = Rect::from_min_size(pos2(bounds.right() - 40.0, 223.0), vec2(24.0, 18.0));
        painter.rect(
            count_pill,
            9,
            ISLAND_SURFACE,
            Stroke::new(1.0_f32, RIM_SOFT),
            StrokeKind::Inside,
        );
        label(&painter, count_pill.center(), Align2::CENTER_CENTER, "3", 10.5, MUTED);

        for (index, item) in [&README, &SOURCE, &SPEC].into_iter().enumerate() {
            let item_t = ((slide - (index + 2) as f32 * 0.05) / 0.78).clamp(0.0, 1.0);
            let item_offset = (1.0 - item_t) * 20.0;
            let rect = area(
                bounds,
                18.0 + item_offset,
                248.0 + index as f32 * 44.0,
                bounds.width() - 32.0,
                39.0,
            );
            painter.rect(
                rect,
                13,
                ISLAND_SURFACE,
                Stroke::new(1.0_f32, RIM_SOFT),
                StrokeKind::Inside,
            );
            if pill_button(ui, rect, item.name, enabled, false, 13).clicked() {
                action = Some(Action::Search(item.name));
            }
            tile(&painter, item, rect.left_center() + vec2(20.0, 0.0), 25.0);
            label(
                &painter,
                rect.left_center() + vec2(40.0, 0.0),
                Align2::LEFT_CENTER,
                item.name,
                13.0,
                TEXT,
            );
            kind_badge(
                &painter,
                pos2(rect.right() - 10.0, rect.center().y),
                item.kind,
                item.color,
            );
        }

        // Subtle inner edge grip indicator
        painter.rect_filled(
            Rect::from_center_size(pos2(bounds.left() + 6.0, bounds.center().y), vec2(3.0, 34.0)),
            2,
            Color32::from_rgba_unmultiplied(255, 255, 255, 34),
        );

        action
    })
}

#[derive(Clone, Copy)]
enum Edge {
    Left,
    Right,
}

fn edge_surface<T>(
    ctx: &Context,
    opacity: f32,
    edge: Edge,
    draw: impl FnOnce(&mut Ui, Rect) -> T,
) -> T {
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE)
        .show(ctx, |ui| {
            ui.set_opacity(opacity);
            let bounds = ui.max_rect();
            let (shell_rect, radius) = match edge {
                Edge::Left => (
                    Rect::from_min_max(
                        pos2(bounds.left() - 2.0, bounds.top() + 0.5),
                        pos2(bounds.right() - 0.5, bounds.bottom() - 0.5),
                    ),
                    CornerRadius {
                        nw: 0,
                        sw: 0,
                        ne: 28,
                        se: 28,
                    },
                ),
                Edge::Right => (
                    Rect::from_min_max(
                        pos2(bounds.left() + 0.5, bounds.top() + 0.5),
                        pos2(bounds.right() + 2.0, bounds.bottom() - 0.5),
                    ),
                    CornerRadius {
                        nw: 28,
                        sw: 28,
                        ne: 0,
                        se: 0,
                    },
                ),
            };
            let clipped = ui.painter().with_clip_rect(bounds);
            clipped.rect(
                shell_rect,
                radius,
                ISLAND_BG,
                Stroke::new(1.0_f32, RIM),
                StrokeKind::Inside,
            );
            draw(ui, bounds)
        })
        .inner
}

fn draw_ambient_glow(
    painter: &Painter,
    rect: Rect,
    radius: u8,
    left_tint: Color32,
    right_tint: Color32,
    opacity: f32,
) {
    let alpha = (opacity * 0.20).clamp(0.0, 1.0);
    if alpha <= 0.01 {
        return;
    }
    painter.rect_stroke(
        rect.expand(2.5),
        radius.saturating_add(2),
        Stroke::new(
            4.0,
            left_tint.lerp_to_gamma(right_tint, 0.5).gamma_multiply(alpha),
        ),
        StrokeKind::Outside,
    );
}

fn draw_daozai_orb(painter: &Painter, center: Pos2, time: f32) {
    let bob = (time * 2.4).sin() * 1.1;
    let body = Rect::from_center_size(center + vec2(0.0, bob), vec2(28.0, 20.0));
    painter.rect(
        body,
        10,
        ISLAND_SURFACE,
        Stroke::new(1.0_f32, MINT.gamma_multiply(0.55)),
        StrokeKind::Inside,
    );
    // Blink every ~3.4 seconds just like Daozai's idle companion micro-animation.
    let cycle = time % 3.4;
    let blinking = cycle > 3.22 && cycle < 3.36;
    for dx in [-4.5_f32, 4.5_f32] {
        let eye = body.center() + vec2(dx, -0.5);
        if blinking {
            painter.line_segment(
                [eye - vec2(2.0, 0.0), eye + vec2(2.0, 0.0)],
                Stroke::new(1.5, MINT),
            );
        } else {
            painter.circle_filled(eye, 1.9, MINT);
        }
    }
}

fn draw_spectrum(
    painter: &Painter,
    center: Pos2,
    bars: usize,
    time: f32,
    from: Color32,
    to: Color32,
) {
    let spacing = 5.0_f32;
    let start_x = center.x - (bars as f32 - 1.0) * spacing * 0.5;
    for i in 0..bars {
        let phase = time * 5.2 + i as f32 * 0.95;
        let h = 5.0 + 11.0 * (0.5 + 0.5 * phase.sin());
        let x = start_x + i as f32 * spacing;
        let t = if bars > 1 {
            i as f32 / (bars - 1) as f32
        } else {
            0.0
        };
        painter.rect_filled(
            Rect::from_center_size(pos2(x, center.y), vec2(2.6, h)),
            2,
            from.lerp_to_gamma(to, t),
        );
    }
}

fn pill_button(
    ui: &mut Ui,
    rect: Rect,
    name: &str,
    enabled: bool,
    selected: bool,
    radius: u8,
) -> Response {
    let id = ui.id().with(name);
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(rect, id, sense);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
    let hover_t = ui
        .ctx()
        .animate_bool_responsive(id.with("hover"), response.hovered() && !selected);
    if selected {
        ui.painter().rect(
            rect,
            radius,
            ISLAND_ACTIVE,
            Stroke::new(1.0_f32, MINT.gamma_multiply(0.45)),
            StrokeKind::Inside,
        );
    } else if hover_t > 0.01 {
        ui.painter()
            .rect_filled(rect, radius, ISLAND_HOVER.gamma_multiply(hover_t));
    }
    if response.has_focus() {
        ui.painter()
            .rect_stroke(rect, radius, Stroke::new(1.0_f32, MINT), StrokeKind::Inside);
    }
    response
}

fn kind_badge(painter: &Painter, right_center: Pos2, text: &str, color: Color32) {
    let width = (text.len() as f32 * 6.4 + 14.0).max(38.0);
    let rect = Rect::from_min_size(
        pos2(right_center.x - width, right_center.y - 10.0),
        vec2(width, 20.0),
    );
    painter.rect(
        rect,
        10,
        color.gamma_multiply(0.12),
        Stroke::new(1.0_f32, color.gamma_multiply(0.28)),
        StrokeKind::Inside,
    );
    label(painter, rect.center(), Align2::CENTER_CENTER, text, 10.5, color);
}

fn area(bounds: Rect, x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(bounds.min + vec2(x, y), vec2(w, h))
}

fn label(painter: &Painter, position: Pos2, align: Align2, text: &str, size: f32, color: Color32) {
    painter.text(position, align, text, FontId::proportional(size), color);
}

fn keycap(painter: &Painter, rect: Rect, text: &str) {
    painter.rect(
        rect,
        10,
        ISLAND_SURFACE,
        Stroke::new(1.0_f32, RIM_SOFT),
        StrokeKind::Inside,
    );
    label(
        painter,
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        10.5,
        MUTED,
    );
}

struct Item {
    name: &'static str,
    kind: &'static str,
    icon: Icon,
    color: Color32,
}

const WORKBENCH: Item = Item {
    name: "Workbench",
    kind: "App",
    icon: Icon::Mark,
    color: MINT,
};
const EDITOR: Item = Item {
    name: "Code Editor",
    kind: "App",
    icon: Icon::Code,
    color: VIOLET,
};
const TERMINAL: Item = Item {
    name: "Terminal",
    kind: "App",
    icon: Icon::Terminal,
    color: CYAN,
};
const PROJECTS: Item = Item {
    name: "Projects",
    kind: "Folder",
    icon: Icon::Folder,
    color: CYAN,
};
const DESKTOP: Item = Item {
    name: "Desktop",
    ..PROJECTS
};
const DOWNLOADS: Item = Item {
    name: "Downloads",
    ..PROJECTS
};
const NOTES: Item = Item {
    name: "Notes",
    kind: "App",
    icon: Icon::Document,
    color: AMBER,
};
const CALCULATOR: Item = Item {
    name: "Calculator",
    kind: "App",
    icon: Icon::Calculator,
    color: MINT,
};
const README: Item = Item {
    name: "README.md",
    kind: "Markdown",
    icon: Icon::Document,
    color: AMBER,
};
const SOURCE: Item = Item {
    name: "main.rs",
    kind: "Rust",
    icon: Icon::Code,
    color: VIOLET,
};
const SPEC: Item = Item {
    name: "spec.pdf",
    kind: "PDF",
    icon: Icon::Document,
    color: CYAN,
};

const ITEMS: &[&Item] = &[
    &WORKBENCH,
    &PROJECTS,
    &SOURCE,
    &SPEC,
    &EDITOR,
    &TERMINAL,
    &NOTES,
    &CALCULATOR,
    &DESKTOP,
    &DOWNLOADS,
    &README,
];

fn tile(painter: &Painter, item: &Item, center: Pos2, size: f32) {
    let accent = matches!(item.icon, Icon::Mark);
    let fill = if accent {
        MINT
    } else {
        ISLAND_BG.lerp_to_gamma(item.color, 0.16)
    };
    let ink = if accent { ISLAND_BG } else { item.color };
    painter.rect_filled(
        Rect::from_center_size(center, Vec2::splat(size)),
        CornerRadius::same((size * 0.28) as u8),
        fill,
    );
    icon(painter, item.icon, center, size * 0.58, ink);
}

#[derive(Clone, Copy)]
enum Icon {
    Mark,
    Search,
    Close,
    Code,
    Terminal,
    Folder,
    Document,
    Calculator,
    Power,
    Wave,
}

fn icon(painter: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let unit = size / 24.0;
    let point = |x: f32, y: f32| center + vec2((x - 12.0) * unit, (y - 12.0) * unit);
    let stroke = Stroke::new((2.0 * unit).max(1.2), color);
    let line = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(
            points.iter().map(|&(x, y)| point(x, y)).collect(),
            stroke,
        ));
    };
    let rectangle = |x1, y1, x2, y2| {
        painter.rect_stroke(
            Rect::from_min_max(point(x1, y1), point(x2, y2)),
            2,
            stroke,
            StrokeKind::Middle,
        );
    };
    match icon {
        Icon::Mark => {
            line(&[(4.0, 4.0), (20.0, 20.0)]);
            line(&[(16.0, 4.0), (4.0, 16.0), (4.0, 20.0), (8.0, 20.0)]);
        }
        Icon::Search => {
            painter.circle_stroke(point(10.0, 10.0), 6.1 * unit, stroke);
            line(&[(14.5, 14.5), (20.0, 20.0)]);
        }
        Icon::Close => {
            line(&[(5.0, 5.0), (19.0, 19.0)]);
            line(&[(19.0, 5.0), (5.0, 19.0)]);
        }
        Icon::Code => {
            line(&[(7.0, 7.0), (2.0, 12.0), (7.0, 17.0)]);
            line(&[(17.0, 7.0), (22.0, 12.0), (17.0, 17.0)]);
            line(&[(14.5, 4.0), (9.5, 20.0)]);
        }
        Icon::Terminal => {
            rectangle(2.0, 4.0, 22.0, 20.0);
            line(&[(6.0, 8.0), (9.5, 11.5), (6.0, 15.0)]);
            line(&[(12.0, 15.0), (17.5, 15.0)]);
        }
        Icon::Folder => line(&[
            (2.0, 20.0),
            (2.0, 5.0),
            (9.5, 5.0),
            (12.0, 8.0),
            (22.0, 8.0),
            (22.0, 20.0),
            (2.0, 20.0),
        ]),
        Icon::Document => {
            line(&[
                (5.0, 2.0),
                (14.0, 2.0),
                (19.0, 7.0),
                (19.0, 22.0),
                (5.0, 22.0),
                (5.0, 2.0),
            ]);
            line(&[(13.0, 2.0), (13.0, 8.0), (19.0, 8.0)]);
            line(&[(8.0, 13.0), (16.0, 13.0)]);
            line(&[(8.0, 17.0), (14.0, 17.0)]);
        }
        Icon::Calculator => {
            rectangle(4.0, 2.0, 20.0, 22.0);
            line(&[(7.0, 8.0), (17.0, 8.0)]);
            for (x, y) in [
                (8.0, 13.0),
                (12.0, 13.0),
                (16.0, 13.0),
                (8.0, 17.0),
                (12.0, 17.0),
                (16.0, 17.0),
            ] {
                painter.circle_filled(point(x, y), unit, color);
            }
        }
        Icon::Power => {
            let points: Vec<_> = (0..=24)
                .map(|i| {
                    let angle = -0.94 + i as f32 * 5.0 / 24.0;
                    point(12.0 + angle.cos() * 8.0, 13.0 + angle.sin() * 8.0)
                })
                .collect();
            painter.add(egui::Shape::line(points, stroke));
            line(&[(12.0, 2.0), (12.0, 11.0)]);
        }
        Icon::Wave => {
            for (dx, half_h) in [(-5.0_f32, 4.0_f32), (0.0, 7.0), (5.0, 5.0)] {
                line(&[(12.0 + dx, 12.0 - half_h), (12.0 + dx, 12.0 + half_h)]);
            }
        }
    }
}
