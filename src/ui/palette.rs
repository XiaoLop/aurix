use super::demo::{ITEMS, Item, tile};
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

const PILL_WIDTH: f32 = 228.0;
const PILL_HEIGHT: f32 = 44.0;
const FULL_WIDTH: f32 = 556.0;
const COMPACT_HEIGHT: f32 = 110.0;
const EMPTY_CARD_HEIGHT: f32 = 96.0;
const FOOTER_HEIGHT: f32 = 40.0;
const ROW_TOP_OFFSET: f32 = 106.0;
const ROW_HEIGHT: f32 = 43.0;
const ROW_STEP: f32 = 48.0;
const VISIBLE_RESULTS: usize = 4;
const SEARCH_INPUT_ID: &str = "palette-search";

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

    pub fn is_focused(&self, ctx: &Context) -> bool {
        ctx.memory(|memory| memory.has_focus(Id::new(SEARCH_INPUT_ID)))
    }

    fn should_show_list(&self) -> bool {
        !self.query.trim().is_empty()
    }

    fn target_height(show_list: bool, result_count: usize) -> f32 {
        if !show_list {
            return COMPACT_HEIGHT;
        }
        if result_count == 0 {
            return ROW_TOP_OFFSET + EMPTY_CARD_HEIGHT + 14.0 + FOOTER_HEIGHT;
        }
        let visible_rows = result_count.min(VISIBLE_RESULTS) as f32;
        ROW_TOP_OFFSET + visible_rows * ROW_STEP - (ROW_STEP - ROW_HEIGHT) + 14.0 + FOOTER_HEIGHT
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        ctx: &Context,
        apps: &[App],
        opacity: f32,
        morph: f32,
        time: f32,
        enabled: bool,
        focus: bool,
        reduce_motion: bool,
    ) -> Option<Action> {
        let mut action = None;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                let bounds = ui.max_rect();

                let show_list = self.should_show_list();
                let results = if show_list {
                    self.results(apps)
                } else {
                    self.selected = 0;
                    self.preview = None;
                    Vec::new()
                };

                let anim_time = if reduce_motion { 0.0 } else { 0.16 };
                let target_h = Self::target_height(show_list, results.len());
                let panel_h =
                    ctx.animate_value_with_time(Id::new("palette-height"), target_h, anim_time);
                let list_alpha =
                    ctx.animate_bool_with_time(Id::new("palette-list-alpha"), show_list, anim_time);

                let width = (PILL_WIDTH + (FULL_WIDTH - PILL_WIDTH) * morph).max(PILL_WIDTH);
                let height = (PILL_HEIGHT + (panel_h - PILL_HEIGHT) * morph).max(PILL_HEIGHT);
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

                let input_id = Id::new(SEARCH_INPUT_ID);
                let keys = if enabled && show_list {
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
                if enabled || body_alpha > 0.02 {
                    let body_rect = island.shrink(1.0);
                    hide_clicked = ui
                        .scope_builder(UiBuilder::new().max_rect(body_rect), |body_ui| {
                            body_ui.set_clip_rect(body_rect);
                            // Keep opacity non-zero while open so egui treats TextEdit as visible and focusable on Frame 1.
                            body_ui.multiply_opacity(if body_alpha > 0.02 { body_alpha } else { 0.01 });

                            let visible_body = body_alpha > 0.02;
                            let mut hide_now = false;
                            let search = Rect::from_min_size(
                                pos2(island.left() + 16.0, island.top() + 50.0),
                                vec2((island.width() - 32.0).max(80.0), 44.0),
                            );
                            let has_query = !self.query.is_empty();
                            let input_right_inset = if has_query { 38.0 } else { 14.0 };

                            if visible_body {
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
                                let hide = pill_button(
                                    body_ui,
                                    hide_rect,
                                    "Hide windows",
                                    enabled,
                                    false,
                                    13,
                                );
                                icon(&bp, Icon::Close, hide.rect.center(), 13.0, MUTED);
                                hide_now = hide.clicked();

                                let focused =
                                    focus || body_ui.memory(|memory| memory.has_focus(input_id));
                                let focus_t = ctx
                                    .animate_bool_responsive(input_id.with("focus-ring"), focused);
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
                            }

                            // Keep the input mounted while open so Frame 1 focus and early typing work during unfold.
                            let input = body_ui.put(
                                search
                                    .shrink2(vec2(0.0, 5.0))
                                    .with_min_x(search.left() + 40.0)
                                    .with_max_x(search.right() - input_right_inset),
                                egui::TextEdit::singleline(&mut self.query)
                                    .id(input_id)
                                    .frame(false)
                                    .interactive(enabled)
                                    .return_key(None)
                                    .margin(Vec2::ZERO)
                                    .vertical_align(egui::Align::Center)
                                    .font(FontId::proportional(16.5))
                                    .text_color(TEXT)
                                    .hint_text(
                                        egui::RichText::new("Search apps, files, commands…")
                                            .color(DIM),
                                    ),
                            );
                            if focus && enabled {
                                input.request_focus();
                            }
                            if input.changed() {
                                self.selected = 0;
                                self.preview = None;
                            }
                            if visible_body && has_query {
                                let bp = body_ui.painter().clone();
                                let clear_rect = Rect::from_center_size(
                                    search.right_center() - vec2(20.0, 0.0),
                                    vec2(24.0, 24.0),
                                );
                                let clear = pill_button(
                                    body_ui,
                                    clear_rect,
                                    "Clear search",
                                    enabled && body_alpha > 0.6,
                                    false,
                                    12,
                                );
                                icon(&bp, Icon::Close, clear_rect.center(), 11.0, MUTED);
                                if clear.clicked() {
                                    self.search("");
                                    body_ui.memory_mut(|memory| memory.request_focus(input_id));
                                }
                            }

                            if visible_body && show_list && list_alpha > 0.02 {
                                let footer_y = (island.bottom() - FOOTER_HEIGHT)
                                    .max(island.top() + target_h - FOOTER_HEIGHT);
                                let list_clip = Rect::from_min_max(
                                    body_rect.min,
                                    pos2(body_rect.right(), footer_y.min(body_rect.bottom())),
                                );
                                body_ui.scope_builder(
                                    UiBuilder::new().max_rect(body_rect),
                                    |list_ui| {
                                        list_ui.multiply_opacity(list_alpha);
                                        let lp = list_ui.painter().clone();

                                        list_ui.scope_builder(
                                            UiBuilder::new().max_rect(list_clip),
                                            |rows_ui| {
                                                rows_ui.set_clip_rect(list_clip);
                                                let rp = rows_ui.painter().clone();
                                                if results.is_empty() {
                                                    let empty = Rect::from_min_size(
                                                        pos2(
                                                            island.left() + 16.0,
                                                            island.top() + ROW_TOP_OFFSET,
                                                        ),
                                                        vec2(
                                                            (island.width() - 32.0).max(80.0),
                                                            EMPTY_CARD_HEIGHT,
                                                        ),
                                                    );
                                                    rp.rect(
                                                        empty,
                                                        16,
                                                        ISLAND_SURFACE,
                                                        Stroke::new(1.0_f32, RIM_SOFT),
                                                        StrokeKind::Inside,
                                                    );
                                                    label(
                                                        &rp,
                                                        empty.center() - vec2(0.0, 10.0),
                                                        Align2::CENTER_CENTER,
                                                        "No matching items",
                                                        15.0,
                                                        TEXT,
                                                    );
                                                    label(
                                                        &rp,
                                                        empty.center() + vec2(0.0, 14.0),
                                                        Align2::CENTER_CENTER,
                                                        "Try another keyword or clear your query.",
                                                        12.5,
                                                        MUTED,
                                                    );
                                                } else {
                                                    let count = results.len();
                                                    self.selected = (self.selected
                                                        + count
                                                        + keys.1 % count
                                                        - keys.0 % count)
                                                        % count;
                                                    if keys.2 {
                                                        action =
                                                            self.activate(results[self.selected]);
                                                    }
                                                    let first_visible = self
                                                        .selected
                                                        .saturating_sub(VISIBLE_RESULTS - 1);
                                                    for (row_index, result) in results
                                                        .into_iter()
                                                        .skip(first_visible)
                                                        .take(VISIBLE_RESULTS)
                                                        .enumerate()
                                                    {
                                                        let index = first_visible + row_index;
                                                        let (name, kind, color) = match result {
                                                            SearchResult::App(app) => {
                                                                (app.name.as_str(), "App", MINT)
                                                            }
                                                            SearchResult::Sample(item) => {
                                                                (item.name, item.kind, item.color)
                                                            }
                                                        };
                                                        let row = Rect::from_min_size(
                                                            pos2(
                                                                island.left() + 16.0,
                                                                island.top()
                                                                    + ROW_TOP_OFFSET
                                                                    + row_index as f32 * ROW_STEP,
                                                            ),
                                                            vec2(
                                                                (island.width() - 32.0).max(80.0),
                                                                ROW_HEIGHT,
                                                            ),
                                                        );
                                                        let selected = self.selected == index;
                                                        let mut response = pill_button(
                                                            rows_ui, row, name, enabled, selected,
                                                            14,
                                                        );
                                                        if let SearchResult::App(app) = result {
                                                            response = response.on_hover_text(
                                                                app.path.display().to_string(),
                                                            );
                                                        }
                                                        if response.clicked() {
                                                            self.selected = index;
                                                            action = self.activate(result);
                                                        }
                                                        if selected {
                                                            rp.rect_filled(
                                                                Rect::from_center_size(
                                                                    row.left_center()
                                                                        + vec2(4.0, 0.0),
                                                                    vec2(3.0, 20.0),
                                                                ),
                                                                2,
                                                                MINT,
                                                            );
                                                        }
                                                        let icon_center =
                                                            row.left_center() + vec2(26.0, 0.0);
                                                        match result {
                                                            SearchResult::App(_) => icon(
                                                                &rp,
                                                                Icon::Terminal,
                                                                icon_center,
                                                                20.0,
                                                                MINT,
                                                            ),
                                                            SearchResult::Sample(item) => {
                                                                tile(&rp, item, icon_center, 28.0)
                                                            }
                                                        }
                                                        let name_painter =
                                                            rp.with_clip_rect(Rect::from_min_max(
                                                                pos2(row.left() + 50.0, row.top()),
                                                                pos2(
                                                                    row.right() - 82.0,
                                                                    row.bottom(),
                                                                ),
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
                                                            &rp,
                                                            pos2(
                                                                row.right() - 12.0,
                                                                row.center().y,
                                                            ),
                                                            kind,
                                                            color,
                                                        );
                                                    }
                                                }
                                            },
                                        );

                                        // Footer bar
                                        list_ui.set_clip_rect(body_rect);
                                        lp.hline(
                                            island.left() + 18.0..=island.right() - 18.0,
                                            footer_y,
                                            Stroke::new(1.0_f32, RIM_SOFT),
                                        );
                                        if let Some(preview) = self.preview {
                                            let badge = Rect::from_min_size(
                                                pos2(island.left() + 16.0, footer_y + 9.0),
                                                vec2(170.0, 22.0),
                                            );
                                            lp.rect(
                                                badge,
                                                11,
                                                MINT.gamma_multiply(0.14),
                                                Stroke::new(1.0_f32, MINT.gamma_multiply(0.45)),
                                                StrokeKind::Inside,
                                            );
                                            label(
                                                &lp,
                                                badge.center(),
                                                Align2::CENTER_CENTER,
                                                &format!("Selected: {preview}"),
                                                11.5,
                                                MINT,
                                            );
                                        } else {
                                            label(
                                                &lp,
                                                pos2(island.left() + 20.0, footer_y + 20.0),
                                                Align2::LEFT_CENTER,
                                                "↑ ↓  Navigate    ·    Enter  Select",
                                                11.5,
                                                MUTED,
                                            );
                                        }
                                        label(
                                            &lp,
                                            pos2(island.right() - 20.0, footer_y + 20.0),
                                            Align2::RIGHT_CENTER,
                                            "Esc  Collapse",
                                            11.5,
                                            DIM,
                                        );
                                    },
                                );
                            }
                            hide_now
                        })
                        .inner;
                }

                hide_clicked.then_some(Action::Hide).or(action)
            })
            .inner
    }

    fn results<'a>(&self, apps: &'a [App]) -> Vec<SearchResult<'a>> {
        let needle = self.query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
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
                ITEMS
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_apps() -> Vec<App> {
        vec![
            App {
                id: 1,
                path: PathBuf::from("C:/Apps/Notepad.exe"),
                name: "Notepad".into(),
            },
            App {
                id: 2,
                path: PathBuf::from("C:/Apps/Notes.exe"),
                name: "Notes".into(),
            },
            App {
                id: 3,
                path: PathBuf::from("C:/Apps/Code.exe"),
                name: "VS Code".into(),
            },
        ]
    }

    fn draw_frame(
        ctx: &Context,
        palette: &mut Palette,
        apps: &[App],
        events: Vec<egui::Event>,
    ) -> Option<Action> {
        let mut action = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                events,
                ..Default::default()
            },
            |ctx| {
                action = palette.draw(ctx, apps, 1.0, 1.0, 0.0, true, true, true);
            },
        );
        action
    }

    #[test]
    fn default_empty_query_hides_list_and_uses_compact_height() {
        let apps = sample_apps();
        let mut palette = Palette::default();

        assert!(!palette.should_show_list());
        assert!(palette.results(&apps).is_empty());
        assert_eq!(Palette::target_height(false, 0), COMPACT_HEIGHT);

        palette.search("   ");
        assert!(!palette.should_show_list());
        assert!(palette.results(&apps).is_empty());
        assert_eq!(Palette::target_height(false, 3), COMPACT_HEIGHT);
    }

    #[test]
    fn non_empty_query_returns_ranked_results_and_expands_height() {
        let apps = sample_apps();
        let mut palette = Palette::default();

        palette.search("note");
        assert!(palette.should_show_list());
        let results = palette.results(&apps);
        assert_eq!(results.len(), 2);
        assert!(matches!(results[0], SearchResult::App(app) if app.id == 1));
        assert!(matches!(results[1], SearchResult::App(app) if app.id == 2));

        let h1 = Palette::target_height(true, 1);
        let h2 = Palette::target_height(true, 2);
        let h4 = Palette::target_height(true, 4);
        let h6 = Palette::target_height(true, 6);
        assert!(h1 > COMPACT_HEIGHT);
        assert_eq!(h2 - h1, ROW_STEP);
        assert_eq!(h6, h4);

        palette.search("not-found-keyword");
        assert!(palette.should_show_list());
        assert!(palette.results(&apps).is_empty());
        assert!(Palette::target_height(true, 0) > COMPACT_HEIGHT);
    }

    #[test]
    fn enter_does_nothing_when_list_is_hidden_and_launches_when_searching() {
        let apps = sample_apps();
        let mut palette = Palette::default();
        let ctx = Context::default();

        let enter = egui::Event::Key {
            key: Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };

        // Default empty query: list is hidden, so Enter must not trigger an app launch.
        let action = draw_frame(&ctx, &mut palette, &apps, vec![enter.clone()]);
        assert!(action.is_none());

        // Non-matching query: empty state is shown, so Enter must not trigger an app launch.
        palette.search("zzzzzz");
        let action = draw_frame(&ctx, &mut palette, &apps, vec![enter.clone()]);
        assert!(action.is_none());

        // Matching query: Enter launches the selected matching app.
        palette.search("code");
        let action = draw_frame(&ctx, &mut palette, &apps, vec![enter]);
        assert!(matches!(action, Some(Action::OpenApp(3))));
    }

    #[test]
    fn focus_succeeds_on_first_opening_frame_before_unfold_completes() {
        let apps = sample_apps();
        let mut palette = Palette::default();
        let ctx = Context::default();

        // Frame 1 of open animation: morph = 0.0 (body_alpha = 0.0), focus requested.
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                ..Default::default()
            },
            |ctx| {
                let _ = palette.draw(ctx, &apps, 0.2, 0.0, 0.0, true, true, false);
            },
        );
        assert!(palette.is_focused(&ctx));

        // Frame 2: focus flag is already consumed, user types immediately while unfolding.
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                events: vec![egui::Event::Text("code".into())],
                ..Default::default()
            },
            |ctx| {
                let _ = palette.draw(ctx, &apps, 1.0, 0.5, 0.1, true, false, false);
            },
        );
        assert!(palette.is_focused(&ctx));
        assert_eq!(palette.query, "code");

        // Frame 3: pressing Enter launches the matching item while keeping input focused.
        let mut action = None;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(580.0, 384.0))),
                events: vec![egui::Event::Key {
                    key: Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ctx| {
                action = palette.draw(ctx, &apps, 1.0, 1.0, 0.2, true, false, false);
            },
        );
        assert!(palette.is_focused(&ctx));
        assert!(matches!(action, Some(Action::OpenApp(3))));
    }
}
