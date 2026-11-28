use super::demo::{ITEMS, Item, PROJECTS, SOURCE, SPEC, tile};
use super::widgets::{Icon, draw_spectrum, icon, kind_badge, label, pill_button};
use super::{
    Action, CYAN, DIM, ISLAND_BG, ISLAND_FIELD, ISLAND_SURFACE, MINT, MUTED, RIM, RIM_SOFT, TEXT,
    VIOLET,
};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Id, Key, Modifiers, Painter, Pos2, Rect, Stroke,
    StrokeKind, UiBuilder, Vec2, pos2, vec2,
};

use crate::catalog::App;

#[derive(Clone, Copy)]
enum SearchResult<'a> {
    App(&'a App),
    Sample(&'static Item),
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
        apps: &[App],
        opacity: f32,
        morph: f32,
        time: f32,
        enabled: bool,
        focus: bool,
    ) -> Option<Action> {
        let mut action = None;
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
                draw_daozai_orb(
                    &header_painter,
                    pos2(island.left() + 28.0, island.top() + 24.0),
                    time,
                );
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
                            let search_stroke =
                                RIM_SOFT.lerp_to_gamma(MINT.lerp_to_gamma(CYAN, 0.35), focus_t);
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

                            let results = self.results(apps);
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
                                self.selected = (self.selected + count + keys.1 % count
                                    - keys.0 % count)
                                    % count;
                                if keys.2 {
                                    action = self.activate(results[self.selected]);
                                }
                                const VISIBLE_RESULTS: usize = 4;
                                let first_visible =
                                    self.selected.saturating_sub(VISIBLE_RESULTS - 1);
                                for (row_index, result) in results
                                    .into_iter()
                                    .skip(first_visible)
                                    .take(VISIBLE_RESULTS)
                                    .enumerate()
                                {
                                    let index = first_visible + row_index;
                                    let (name, kind, color) = match result {
                                        SearchResult::App(app) => (app.name.as_str(), "App", MINT),
                                        SearchResult::Sample(item) => {
                                            (item.name, item.kind, item.color)
                                        }
                                    };
                                    let row = Rect::from_min_size(
                                        pos2(
                                            island.left() + 16.0,
                                            island.top() + 106.0 + row_index as f32 * 48.0,
                                        ),
                                        vec2((island.width() - 32.0).max(80.0), 43.0),
                                    );
                                    let selected = self.selected == index;
                                    let mut response =
                                        pill_button(body_ui, row, name, enabled, selected, 14);
                                    if let SearchResult::App(app) = result {
                                        response =
                                            response.on_hover_text(app.path.display().to_string());
                                    }
                                    if response.clicked() {
                                        self.selected = index;
                                        action = self.activate(result);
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
                                    let icon_center = row.left_center() + vec2(26.0, 0.0);
                                    match result {
                                        SearchResult::App(_) => {
                                            icon(&bp, Icon::Terminal, icon_center, 20.0, MINT)
                                        }
                                        SearchResult::Sample(item) => {
                                            tile(&bp, item, icon_center, 28.0)
                                        }
                                    }
                                    let name_painter = bp.with_clip_rect(Rect::from_min_max(
                                        pos2(row.left() + 50.0, row.top()),
                                        pos2(row.right() - 82.0, row.bottom()),
                                    ));
                                    label(
                                        &name_painter,
                                        row.left_center() + vec2(50.0, 0.0),
                                        Align2::LEFT_CENTER,
                                        name,
                                        14.5,
                                        TEXT,
                                    );
                                    kind_badge(
                                        &bp,
                                        pos2(row.right() - 12.0, row.center().y),
                                        kind,
                                        color,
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

                hide_clicked.then_some(Action::Hide).or(action)
            })
            .inner
    }

    fn results<'a>(&self, apps: &'a [App]) -> Vec<SearchResult<'a>> {
        let needle = self.query.trim().to_lowercase();
        let samples: &[&Item] = if needle.is_empty() {
            &[&PROJECTS, &SOURCE, &SPEC]
        } else {
            ITEMS
        };
        let mut apps: Vec<_> = apps
            .iter()
            .filter_map(|app| {
                let name = app.name.to_lowercase();
                let rank = if name == needle {
                    0
                } else if name.starts_with(&needle) {
                    1
                } else if name.contains(&needle) {
                    2
                } else {
                    return None;
                };
                Some((rank, app))
            })
            .collect();
        apps.sort_by_key(|(rank, _)| *rank);
        apps.into_iter()
            .map(|(_, app)| SearchResult::App(app))
            .chain(
                samples
                    .iter()
                    .copied()
                    .filter(|item| {
                        item.name.to_lowercase().contains(&needle)
                            || item.kind.to_lowercase().contains(&needle)
                    })
                    .map(SearchResult::Sample),
            )
            .collect()
    }

    fn activate(&mut self, result: SearchResult<'_>) -> Option<Action> {
        match result {
            SearchResult::App(app) => {
                self.preview = None;
                Some(Action::OpenApp(app.id))
            }
            SearchResult::Sample(item) => {
                self.preview = Some(item.name);
                None
            }
        }
    }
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
                Stroke::new(1.5_f32, MINT),
            );
        } else {
            painter.circle_filled(eye, 1.9, MINT);
        }
    }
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
