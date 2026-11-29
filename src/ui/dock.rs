use std::{collections::HashMap, path::PathBuf};

use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, FontId, Id, Key, Modifiers,
    PointerButton, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
    ViewportBuilder, ViewportId, pos2, vec2,
};

use crate::{
    Edge,
    catalog::{AppId, Catalog},
    platform::{self, BuiltinApp},
};

use super::widgets::{Icon, edge_surface, icon, label, pill_button};
use super::{
    Action, CORAL, CYAN, DIM, ISLAND_BG, ISLAND_FIELD, ISLAND_HOVER, ISLAND_SURFACE, MINT, MUTED,
    RIM, RIM_SOFT, TEXT, child_window_keys,
};

const ICON_SIZE: f32 = 30.0;
const HOVER_SIZE: f32 = 36.0;
const HOVER_SHIFT_X: f32 = 6.0;
const USER_ROW_HEIGHT: f32 = 49.0;
const PANEL_TITLE: &str = "XL Tools · 应用";
const PANEL_RADIUS: u8 = 18;

pub struct Dock {
    icons: HashMap<IconKey, CachedIcon>,
    locate: Option<AppId>,
    highlighted: Option<AppId>,
    dragging: Option<AppId>,
    panel: Option<Panel>,
    panel_offset_y: f32,
    panel_window: platform::SideWindow,
}

impl Default for Dock {
    fn default() -> Self {
        Self {
            icons: HashMap::new(),
            locate: None,
            highlighted: None,
            dragging: None,
            panel: None,
            panel_offset_y: 0.0,
            panel_window: platform::SideWindow::floating(PANEL_TITLE, PANEL_RADIUS),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum IconKey {
    Builtin(BuiltinApp),
    App(AppId),
}

struct CachedIcon {
    pixels: u32,
    texture: Option<TextureHandle>,
}

enum Panel {
    Manage(AppId),
    Edit(Edit),
    Notice {
        title: String,
        detail: String,
        failed_app: Option<AppId>,
    },
}

struct Edit {
    id: AppId,
    name: String,
    path: String,
    error: String,
}

impl Dock {
    #[cfg(test)]
    pub fn has_panel(&self) -> bool {
        self.panel.is_some()
    }

    #[cfg(test)]
    pub fn remove_app(&mut self, catalog: &mut Catalog, id: AppId) -> bool {
        let existed = catalog.get(id).is_some();
        self.remove(catalog, id);
        existed && catalog.get(id).is_none()
    }

    pub fn set_notice(&mut self, title: impl Into<String>, detail: impl Into<String>) {
        self.panel_offset_y = 0.0;
        self.panel = Some(Panel::Notice {
            title: title.into(),
            detail: detail.into(),
            failed_app: None,
        });
    }

    pub fn launch(&mut self, catalog: &Catalog, id: AppId) -> bool {
        if let Some(app) = catalog.get(id) {
            let result = platform::launch_app(&app.path);
            let target = app.path.display().to_string();
            let launched = self.handle_launch_result(&app.name, &target, Some(id), result);
            if !launched {
                self.locate = Some(id);
            }
            return launched;
        }
        false
    }

    pub fn launch_builtin(&mut self, builtin: BuiltinApp) -> bool {
        let result = platform::launch_builtin(builtin);
        self.handle_launch_result(builtin.label(), builtin.label(), None, result)
    }

    fn handle_launch_result(
        &mut self,
        name: &str,
        target: &str,
        failed_app: Option<AppId>,
        result: Result<platform::LaunchOutcome, platform::LaunchError>,
    ) -> bool {
        match result {
            Ok(outcome) => {
                let message = match outcome {
                    platform::LaunchOutcome::ExplorerAccepted => "Explorer 已接受启动请求",
                    platform::LaunchOutcome::ShellAccepted => "Windows Shell 已接受启动请求",
                };
                eprintln!("[启动] {target}：{message}");
                self.panel = None;
                true
            }
            Err(error) => {
                let mut detail = format!(
                    "目标：{target}\n阶段：{}\n错误：{}",
                    error.stage, error.source,
                );
                if let Some(explorer_error) = error.explorer_error {
                    detail.push_str(&format!("\nExplorer 委托错误：{explorer_error}"));
                }
                eprintln!("[启动失败]\n{detail}");
                self.panel = Some(Panel::Notice {
                    title: format!("无法打开 {name}"),
                    detail,
                    failed_app,
                });
                false
            }
        }
    }

    pub fn draw(
        &mut self,
        ctx: &Context,
        catalog: &mut Catalog,
        slide: f32,
        enabled: bool,
        alpha: bool,
        mut drops: platform::AppDrops,
    ) -> Option<Action> {
        edge_surface(ctx, Edge::Left, alpha, |ui, bounds| {
            let mut action = child_window_keys(ctx);
            if !enabled {
                self.dragging = None;
            } else {
                if !drops.paths.is_empty() || drops.unsupported != 0 {
                    self.import(catalog, std::mem::take(&mut drops.paths), drops.unsupported);
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                if drops.hovering {
                    ui.painter().rect_stroke(
                        bounds.shrink(5.0),
                        18,
                        Stroke::new(2.0_f32, MINT),
                        StrokeKind::Inside,
                    );
                }
            }

            let list_bounds =
                Rect::from_min_max(bounds.min + vec2(6.0, 16.0), bounds.max - vec2(6.0, 16.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(list_bounds), |ui| {
                ui.set_clip_rect(list_bounds);
                self.draw_contents(ui, catalog, slide, enabled, bounds, &mut action);
            });
            action
        })
    }

    fn import(&mut self, catalog: &mut Catalog, paths: Vec<PathBuf>, unsupported: usize) {
        match catalog.import(paths) {
            Ok(mut report) => {
                self.locate = match report.last_existing {
                    None if report.added > 0 => catalog.apps().last().map(|app| app.id),
                    existing => existing,
                };
                self.highlighted = report.last_existing;
                let failures = report.rejected.len() + unsupported;
                if unsupported != 0 {
                    report
                        .rejected
                        .push(format!("{unsupported} 项没有可固定的文件路径"));
                }
                if failures != 0 {
                    self.set_notice(
                        format!(
                            "已添加 {} 项，已有 {} 项，{} 项无法添加",
                            report.added, report.duplicates, failures
                        ),
                        report.rejected.join("\n"),
                    );
                }
            }
            Err(error) => self.set_notice("无法保存拖入的应用", error.to_string()),
        }
    }

    fn draw_contents(
        &mut self,
        ui: &mut Ui,
        catalog: &mut Catalog,
        slide: f32,
        enabled: bool,
        bounds: Rect,
        action: &mut Option<Action>,
    ) {
        for (idx, builtin) in BuiltinApp::ALL.into_iter().enumerate() {
            let (slot, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
            let row = Rect::from_center_size(
                slot.center(),
                vec2(50.0_f32.min(slot.width()), 44.0),
            );
            let response = ui.interact(
                row,
                Id::new(("builtin-app", builtin)),
                if enabled { Sense::click() } else { Sense::hover() },
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, builtin.label())
            });
            let hovered = enabled && self.dragging.is_none() && response.hovered();
            let key = IconKey::Builtin(builtin);
            let scale = ui.ctx().pixels_per_point();
            let pixels = (HOVER_SIZE * scale).round().clamp(1.0, 256.0) as u32;
            self.ensure_icon(
                ui.ctx(),
                key,
                match builtin {
                    BuiltinApp::ThisPc => "builtin-this-pc",
                    BuiltinApp::Cmd => "builtin-cmd",
                },
                pixels,
                || platform::builtin_icon(builtin),
            );
            if ui.is_rect_visible(row) {
                let fallback = match builtin {
                    BuiltinApp::ThisPc => Icon::Computer,
                    BuiltinApp::Cmd => Icon::Terminal,
                };
                self.paint_slot(ui, key, idx, slide, row, hovered, false, fallback);
            }
            if enabled && response.clicked() {
                self.highlighted = None;
                *action = Some(Action::OpenBuiltin(builtin));
            }
            response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }

        let (divider_rect, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
        let (_, div_scale, div_alpha) = item_motion(slide, BuiltinApp::ALL.len());
        if div_alpha > 0.01 {
            let half_w = 18.0 * div_scale;
            let y = divider_rect.center().y;
            let cx = divider_rect.center().x;
            ui.painter().line_segment(
                [pos2(cx - half_w, y), pos2(cx + half_w, y)],
                Stroke::new(1.0_f32, RIM.gamma_multiply(0.85 * div_alpha)),
            );
        }

        let mut rows = Vec::new();
        let mut released_at = None;
        let drag_pointer = if enabled {
            self.dragging.and(ui.ctx().pointer_hover_pos())
        } else {
            None
        };
        let list = ScrollArea::vertical()
            .id_salt("pinned-apps")
            .max_height(ui.available_height())
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: false,
                ..Default::default()
            })
            .show(ui, |ui| {
                let first_top = ui.cursor().top();
                let count = catalog.apps().len();
                let dragged_idx = self.dragging.and_then(|drag_id| {
                    catalog.apps().iter().position(|app| app.id == drag_id)
                });
                let preview_destination = dragged_idx.zip(drag_pointer).and_then(|(from, pos)| {
                    if !ui.clip_rect().contains(pos) {
                        return None;
                    }
                    let boundary = (0..count)
                        .take_while(|&i| {
                            first_top + i as f32 * USER_ROW_HEIGHT + USER_ROW_HEIGHT * 0.5 < pos.y
                        })
                        .count();
                    Some(boundary - usize::from(boundary > from))
                });

                if let Some(destination) = preview_destination {
                    let gap_center = pos2(
                        ui.clip_rect().center().x,
                        first_top + destination as f32 * USER_ROW_HEIGHT + USER_ROW_HEIGHT * 0.5,
                    );
                    let gap_rect = Rect::from_center_size(
                        gap_center,
                        vec2(50.0_f32.min(ui.available_width()), 45.0),
                    );
                    ui.painter().rect(
                        gap_rect,
                        14,
                        MINT.gamma_multiply(0.08),
                        Stroke::new(1.2_f32, MINT.gamma_multiply(0.55)),
                        StrokeKind::Inside,
                    );
                    let bar = Rect::from_center_size(
                        pos2(gap_rect.left() + 2.0, gap_rect.center().y),
                        vec2(2.5, 14.0),
                    );
                    ui.painter().rect_filled(bar, 2, MINT);
                }

                for (app_index, app) in catalog.apps().iter().enumerate() {
                    let (slot, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), USER_ROW_HEIGHT),
                        Sense::hover(),
                    );
                    let row = Rect::from_center_size(
                        slot.center(),
                        vec2(50.0_f32.min(slot.width()), 45.0),
                    );
                    rows.push(row);
                    let response = ui.interact(
                        row,
                        Id::new(("pinned-app", app.id)),
                        if enabled {
                            Sense::click_and_drag()
                        } else {
                            Sense::hover()
                        },
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &app.name)
                    });
                    if enabled && response.drag_started_by(PointerButton::Primary) {
                        self.dragging = Some(app.id);
                        self.highlighted = None;
                    }
                    if enabled
                        && response.drag_stopped_by(PointerButton::Primary)
                        && self.dragging == Some(app.id)
                    {
                        released_at = response.interact_pointer_pos();
                    }
                    if self.locate == Some(app.id) {
                        response.scroll_to_me(Some(Align::Center));
                        self.locate = None;
                    }
                    let key = IconKey::App(app.id);
                    let scale = ui.ctx().pixels_per_point();
                    let pixels = (HOVER_SIZE * scale).round().clamp(1.0, 256.0) as u32;
                    let path = &app.path;
                    self.ensure_icon(
                        ui.ctx(),
                        key,
                        &format!("pinned-app-icon-{}", app.id),
                        pixels,
                        || platform::app_icon(path),
                    );

                    let target_slots = match (dragged_idx, preview_destination) {
                        (Some(from), Some(to)) => reorder_shift_slots(app_index, from, to),
                        _ => 0.0,
                    };
                    let reorder_y = ui.ctx().animate_value_with_time(
                        Id::new(("dock-reorder-y", app.id)),
                        target_slots * USER_ROW_HEIGHT,
                        0.14,
                    );
                    let visual_row = row.translate(vec2(0.0, reorder_y));

                    if self.dragging == Some(app.id) {
                        if preview_destination.is_none() && ui.is_rect_visible(row) {
                            ui.painter().rect(
                                row,
                                14,
                                ISLAND_HOVER.gamma_multiply(0.35),
                                Stroke::new(1.0_f32, RIM_SOFT),
                                StrokeKind::Inside,
                            );
                        }
                    } else if ui.is_rect_visible(visual_row) {
                        let hovered = enabled && self.dragging.is_none() && response.hovered();
                        let highlighted = self.highlighted == Some(app.id);
                        self.paint_slot(
                            ui,
                            key,
                            BuiltinApp::ALL.len() + 1 + app_index,
                            slide,
                            visual_row,
                            hovered,
                            highlighted,
                            Icon::Terminal,
                        );
                    }
                    if enabled && response.clicked() {
                        self.highlighted = None;
                        *action = Some(Action::OpenApp(app.id));
                    } else if enabled && response.secondary_clicked() {
                        self.highlighted = None;
                        self.panel_offset_y = (row.top() - bounds.top() - 12.0)
                            .clamp(0.0, (bounds.height() - 258.0).max(0.0));
                        self.panel = Some(Panel::Manage(app.id));
                    }
                    response.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
            });

        if !enabled {
            return;
        }
        let Some(id) = self.dragging else { return };
        let pointer = released_at.or_else(|| ui.ctx().pointer_hover_pos());
        let Some(pos) = pointer else {
            if !ui.input(|input| input.pointer.primary_down()) {
                self.dragging = None;
            }
            return;
        };
        let in_list = list.inner_rect.contains(pos);
        let boundary = rows.partition_point(|row| row.center().y < pos.y);
        if released_at.is_none() {
            let drag_center = pos2(
                pos.x.clamp(bounds.left() + 26.0, bounds.right() - 26.0),
                pos.y.clamp(bounds.top() + 24.0, bounds.bottom() - 24.0),
            );
            self.paint_dragged_icon(ui, id, drag_center);
        }
        if released_at.is_some() {
            if in_list {
                match catalog.reorder(id, boundary) {
                    Ok(()) => {
                        for app in catalog.apps() {
                            ui.ctx().animate_value_with_time(
                                Id::new(("dock-reorder-y", app.id)),
                                0.0,
                                0.0,
                            );
                        }
                    }
                    Err(error) => self.set_notice("无法调整应用顺序", error.to_string()),
                }
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        if released_at.is_some() || !ui.input(|input| input.pointer.primary_down()) {
            self.dragging = None;
        }
    }

    fn paint_dragged_icon(&self, ui: &Ui, id: AppId, center: Pos2) {
        let overlay = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            Id::new("dock-drag-overlay"),
        ));
        let card = Rect::from_center_size(center, vec2(50.0, 45.0));
        overlay.rect(
            card,
            14,
            ISLAND_HOVER.gamma_multiply(0.95),
            Stroke::new(1.4_f32, MINT),
            StrokeKind::Inside,
        );

        if let Some(texture) = self
            .icons
            .get(&IconKey::App(id))
            .and_then(|cached| cached.texture.as_ref())
        {
            let scale = ui.ctx().pixels_per_point();
            let corner = (center - vec2(HOVER_SIZE, HOVER_SIZE) / 2.0).to_vec2();
            let corner = (corner * scale).round() / scale;
            let image = Rect::from_min_size(corner.to_pos2(), vec2(HOVER_SIZE, HOVER_SIZE));
            overlay.image(
                texture.id(),
                image,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::from_white_alpha(250),
            );
        } else {
            icon(
                &overlay,
                Icon::Terminal,
                center,
                25.0 * (HOVER_SIZE / ICON_SIZE),
                MUTED,
            );
        }
    }

    fn ensure_icon(
        &mut self,
        ctx: &Context,
        key: IconKey,
        texture_prefix: &str,
        pixels: u32,
        load: impl FnOnce() -> Option<egui::ColorImage>,
    ) {
        if self
            .icons
            .get(&key)
            .is_none_or(|cached| cached.pixels != pixels)
        {
            let texture = load().map(|source| {
                let bytes: Vec<_> = source
                    .pixels
                    .iter()
                    .flat_map(|pixel| pixel.to_array())
                    .collect();
                let bitmap = image::RgbaImage::from_raw(
                    source.width() as u32,
                    source.height() as u32,
                    bytes,
                )
                .expect("egui icon has four channels per pixel");
                let resized = image::imageops::resize(
                    &bitmap,
                    pixels,
                    pixels,
                    image::imageops::FilterType::Lanczos3,
                );
                let side = pixels as usize;
                ctx.load_texture(
                    format!("{texture_prefix}-{pixels}"),
                    egui::ColorImage::from_rgba_premultiplied([side, side], resized.as_raw()),
                    egui::TextureOptions::LINEAR,
                )
            });
            self.icons.insert(key, CachedIcon { pixels, texture });
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_slot(
        &mut self,
        ui: &Ui,
        key: IconKey,
        index: usize,
        slide: f32,
        rect: Rect,
        hovered: bool,
        highlighted: bool,
        fallback: Icon,
    ) {
        let hover_t = ui
            .ctx()
            .animate_bool_responsive(Id::new(("dock-hover", key)), hovered);
        let (enter_x, enter_scale, enter_alpha) = item_motion(slide, index);
        if enter_alpha <= 0.01 {
            return;
        }
        let painter = ui.painter();
        let card_rect = rect.translate(vec2(enter_x + 2.5 * hover_t, 0.0));
        let card_alpha = if highlighted { 1.0 } else { hover_t };
        if card_alpha > 0.01 {
            let stroke_color = if highlighted {
                MINT.gamma_multiply(enter_alpha)
            } else {
                RIM_SOFT.gamma_multiply(hover_t * enter_alpha)
            };
            painter.rect(
                card_rect,
                14,
                ISLAND_HOVER.gamma_multiply(card_alpha * enter_alpha),
                Stroke::new(1.0_f32, stroke_color),
                StrokeKind::Inside,
            );
        }
        if hover_t > 0.01 {
            let bar_h = 16.0 * hover_t * enter_scale;
            let bar = Rect::from_center_size(
                pos2(card_rect.left() + 2.0, card_rect.center().y),
                vec2(2.5, bar_h),
            );
            painter.rect_filled(
                bar,
                2,
                MINT.lerp_to_gamma(CYAN, 0.4)
                    .gamma_multiply(hover_t * enter_alpha),
            );
        }

        let icon_center = rect.center() + vec2(enter_x + HOVER_SHIFT_X * hover_t, 0.0);
        let icon_size = (ICON_SIZE + (HOVER_SIZE - ICON_SIZE) * hover_t) * enter_scale;
        let tint = Color32::from_white_alpha((255.0 * enter_alpha).round() as u8);
        if let Some(texture) = self
            .icons
            .get(&key)
            .and_then(|cached| cached.texture.as_ref())
        {
            let scale = ui.ctx().pixels_per_point();
            let corner = (icon_center - vec2(icon_size, icon_size) / 2.0).to_vec2();
            let corner = (corner * scale).round() / scale;
            let image = Rect::from_min_size(corner.to_pos2(), vec2(icon_size, icon_size));
            painter.image(
                texture.id(),
                image,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                tint,
            );
        } else {
            icon(
                painter,
                fallback,
                icon_center,
                25.0 * (icon_size / ICON_SIZE),
                MUTED.gamma_multiply(enter_alpha),
            );
        }
    }

    fn remove(&mut self, catalog: &mut Catalog, id: AppId) {
        match catalog.remove(id) {
            Ok(()) => {
                self.icons.remove(&IconKey::App(id));
                self.panel = None;
            }
            Err(error) => self.set_notice("无法取消固定", error.to_string()),
        }
    }

    fn edit(catalog: &Catalog, id: AppId) -> Option<Panel> {
        catalog.get(id).map(|app| {
            Panel::Edit(Edit {
                id,
                name: app.name.clone(),
                path: app.path.to_string_lossy().into_owned(),
                error: String::new(),
            })
        })
    }

    pub fn draw_panel(
        &mut self,
        ctx: &Context,
        catalog: &mut Catalog,
        position: Pos2,
        enabled: bool,
    ) -> Option<Action> {
        if !enabled {
            self.panel = None;
            return None;
        }
        let mut panel = self.panel.take()?;
        let mut keep_open = true;
        let mut action = None;
        let panel_size = match &panel {
            Panel::Manage(_) => vec2(296.0, 260.0),
            Panel::Edit(_) => vec2(336.0, 266.0),
            Panel::Notice { .. } => vec2(336.0, 238.0),
        };
        let panel_pos = pos2(position.x, position.y + self.panel_offset_y);
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("xl-tools-dock-management"),
            ViewportBuilder::default()
                .with_title(PANEL_TITLE)
                .with_inner_size(panel_size)
                .with_position(panel_pos)
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false),
            |ctx, _| {
                let alpha = self.panel_window.prepare();
                if ctx.input_mut(|input| {
                    input.viewport().close_requested()
                        || input.consume_key(Modifiers::NONE, Key::Escape)
                }) {
                    keep_open = false;
                    ctx.request_repaint_of(ViewportId::ROOT);
                    return;
                }
                draw_panel_shell(ctx, alpha, |ui| match &mut panel {
                    Panel::Manage(id) => {
                        let Some(app) = catalog.get(*id).cloned() else {
                            keep_open = false;
                            return;
                        };
                        let close_clicked = ui
                            .horizontal(|ui| {
                                let (badge, _) =
                                    ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
                                ui.painter().rect(
                                    badge,
                                    12,
                                    ISLAND_SURFACE,
                                    Stroke::new(1.0_f32, RIM_SOFT),
                                    StrokeKind::Inside,
                                );
                                if let Some(texture) = self
                                    .icons
                                    .get(&IconKey::App(app.id))
                                    .and_then(|cached| cached.texture.as_ref())
                                {
                                    let image = Rect::from_center_size(badge.center(), vec2(26.0, 26.0));
                                    ui.painter().image(
                                        texture.id(),
                                        image,
                                        Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                } else {
                                    icon(ui.painter(), Icon::Terminal, badge.center(), 20.0, MUTED);
                                }
                                ui.add_space(6.0);
                                let meta_w = (ui.available_width() - 34.0).max(60.0);
                                ui.allocate_ui_with_layout(
                                    vec2(meta_w, 40.0),
                                    egui::Layout::top_down(Align::LEFT),
                                    |ui| {
                                        ui.add_space(2.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&app.name)
                                                    .size(14.5)
                                                    .strong()
                                                    .color(TEXT),
                                            )
                                            .truncate(),
                                        );
                                        let kind = app
                                            .path
                                            .extension()
                                            .and_then(|ext| ext.to_str())
                                            .map(|ext| ext.to_ascii_uppercase())
                                            .unwrap_or_else(|| "APP".into());
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!("已固定 · {kind}"))
                                                    .size(11.0)
                                                    .color(MUTED),
                                            )
                                            .truncate(),
                                        );
                                    },
                                );
                                panel_close_button(ui)
                            })
                            .inner;
                        if close_clicked {
                            keep_open = false;
                            return;
                        }

                        ui.add_space(8.0);
                        let path_text = app.path.display().to_string();
                        let (path_rect, path_resp) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
                        ui.painter().rect(
                            path_rect,
                            9,
                            ISLAND_FIELD,
                            Stroke::new(1.0_f32, RIM_SOFT),
                            StrokeKind::Inside,
                        );
                        ui.scope_builder(
                            egui::UiBuilder::new().max_rect(path_rect.shrink2(vec2(10.0, 4.0))),
                            |ui| {
                                ui.centered_and_justified(|ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&path_text).size(11.0).color(DIM),
                                        )
                                        .truncate(),
                                    );
                                });
                            },
                        );
                        path_resp.on_hover_text(path_text);

                        ui.add_space(10.0);
                        if panel_action_row(
                            ui,
                            "manage-edit",
                            Icon::Code,
                            CYAN,
                            "重命名或修改路径",
                            false,
                        )
                        .clicked()
                        {
                            self.panel = Self::edit(catalog, app.id);
                            keep_open = false;
                        }
                        ui.add_space(6.0);
                        if panel_action_row(
                            ui,
                            "manage-folder",
                            Icon::Folder,
                            MINT,
                            "打开所在位置",
                            false,
                        )
                        .clicked()
                        {
                            if let Some(parent) = app.path.parent()
                                && let Err(error) = platform::open_path(parent)
                            {
                                self.set_notice("无法打开所在位置", error.to_string());
                            }
                            keep_open = false;
                        }
                        ui.add_space(8.0);
                        if panel_action_row(
                            ui,
                            "manage-unpin",
                            Icon::Close,
                            CORAL,
                            "取消固定",
                            true,
                        )
                        .clicked()
                        {
                            self.remove(catalog, app.id);
                            keep_open = false;
                        }
                    }
                    Panel::Edit(edit) => {
                        let close_clicked = ui
                            .horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("编辑应用")
                                        .size(15.0)
                                        .strong()
                                        .color(TEXT),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    panel_close_button(ui)
                                })
                                .inner
                            })
                            .inner;
                        if close_clicked {
                            keep_open = false;
                            return;
                        }
                        ui.add_space(8.0);
                        panel_text_field(ui, "edit-name", "显示名称", &mut edit.name);
                        ui.add_space(8.0);
                        let enter_pressed =
                            panel_text_field(ui, "edit-path", "应用路径", &mut edit.path);
                        if !edit.error.is_empty() {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(&edit.error).size(11.5).color(CORAL),
                            );
                        }
                        ui.add_space(12.0);
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            let save_clicked =
                                panel_pill_button(ui, "edit-save", "保存", Some(MINT)).clicked();
                            ui.add_space(8.0);
                            let cancel_clicked =
                                panel_pill_button(ui, "edit-cancel", "取消", None).clicked();
                            if cancel_clicked {
                                keep_open = false;
                            } else if save_clicked || enter_pressed {
                                let path = PathBuf::from(edit.path.trim().trim_matches('"'));
                                match catalog.edit(edit.id, &edit.name, path) {
                                    Ok(()) => {
                                        self.icons.remove(&IconKey::App(edit.id));
                                        self.locate = Some(edit.id);
                                        keep_open = false;
                                    }
                                    Err(error) => edit.error = error.to_string(),
                                }
                            }
                        });
                    }
                    Panel::Notice {
                        title,
                        detail,
                        failed_app,
                    } => {
                        let close_clicked = ui
                            .horizontal(|ui| {
                                let (dot, _) =
                                    ui.allocate_exact_size(vec2(10.0, 20.0), Sense::hover());
                                ui.painter().circle_filled(dot.center(), 4.0, CORAL);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(title.as_str())
                                            .size(14.5)
                                            .strong()
                                            .color(TEXT),
                                    )
                                    .truncate(),
                                );
                                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                    panel_close_button(ui)
                                })
                                .inner
                            })
                            .inner;
                        if close_clicked {
                            keep_open = false;
                            return;
                        }
                        if let Some(id) = *failed_app {
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                if panel_pill_button(ui, "notice-retry", "重试", Some(MINT))
                                    .clicked()
                                {
                                    action = Some(Action::OpenApp(id));
                                    keep_open = false;
                                }
                                ui.add_space(6.0);
                                if panel_pill_button(ui, "notice-edit", "修改路径", Some(CYAN))
                                    .clicked()
                                {
                                    self.panel = Self::edit(catalog, id);
                                    keep_open = false;
                                }
                            });
                        }
                        ui.add_space(8.0);
                        let detail_rect = ui.available_rect_before_wrap();
                        ui.painter().rect(
                            detail_rect,
                            12,
                            ISLAND_FIELD,
                            Stroke::new(1.0_f32, RIM_SOFT),
                            StrokeKind::Inside,
                        );
                        ui.scope_builder(
                            egui::UiBuilder::new().max_rect(detail_rect.shrink(10.0)),
                            |ui| {
                                ScrollArea::vertical().show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(detail.as_str())
                                            .size(11.5)
                                            .color(MUTED),
                                    );
                                });
                            },
                        );
                    }
                });
                if !keep_open {
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
            },
        );
        if keep_open {
            self.panel = Some(panel);
        }
        action
    }
}

fn draw_panel_shell(ctx: &Context, alpha: bool, body: impl FnOnce(&mut Ui)) {
    let frame_fill = if alpha {
        Color32::TRANSPARENT
    } else {
        ISLAND_BG
    };
    egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(frame_fill))
        .show(ctx, |ui| {
            let bounds = ui.max_rect();
            let shell = bounds.shrink(1.5);
            let radius = CornerRadius::same(PANEL_RADIUS - 2);
            ui.painter().rect(
                shell,
                radius,
                ISLAND_BG,
                Stroke::new(1.1_f32, ISLAND_BG.blend(RIM)),
                StrokeKind::Inside,
            );
            let sheen_inset = f32::from(PANEL_RADIUS);
            if shell.width() > sheen_inset * 2.0 {
                ui.painter().line_segment(
                    [
                        pos2(shell.left() + sheen_inset, shell.top() + 0.5),
                        pos2(shell.right() - sheen_inset, shell.top() + 0.5),
                    ],
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 34)),
                );
            }
            let content_rect = shell.shrink(14.0);
            ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                ui.set_clip_rect(content_rect);
                body(ui);
            });
        });
}

fn panel_close_button(ui: &mut Ui) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
    let resp = pill_button(ui, rect, "关闭弹窗", true, false, 13);
    icon(ui.painter(), Icon::Close, rect.center(), 12.0, MUTED);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

fn panel_action_row(
    ui: &mut Ui,
    id_salt: &str,
    accent_icon: Icon,
    accent: Color32,
    text: &str,
    destructive: bool,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::hover());
    let id = ui.id().with(id_salt);
    let response = ui.interact(rect, id, Sense::click());
    let hover_t = ui
        .ctx()
        .animate_bool_responsive(id.with("hover"), response.hovered());
    let fill = if destructive {
        CORAL.gamma_multiply(0.08 + 0.12 * hover_t)
    } else {
        ISLAND_SURFACE.lerp_to_gamma(ISLAND_HOVER, hover_t)
    };
    let stroke_color = if destructive {
        CORAL.gamma_multiply(0.28 + 0.45 * hover_t)
    } else {
        RIM_SOFT.lerp_to_gamma(accent.gamma_multiply(0.55), hover_t)
    };
    ui.painter()
        .rect(rect, 11, fill, Stroke::new(1.0_f32, stroke_color), StrokeKind::Inside);

    let badge = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(24.0, 24.0));
    ui.painter().rect_filled(
        badge,
        8,
        accent.gamma_multiply(if destructive { 0.14 } else { 0.12 + 0.08 * hover_t }),
    );
    icon(ui.painter(), accent_icon, badge.center(), 13.5, accent);
    label(
        ui.painter(),
        pos2(rect.left() + 40.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        13.0,
        if destructive { CORAL } else { TEXT },
    );
    if hover_t > 0.05 {
        label(
            ui.painter(),
            pos2(rect.right() - 12.0, rect.center().y),
            Align2::RIGHT_CENTER,
            "›",
            15.0,
            accent.gamma_multiply(hover_t),
        );
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn panel_text_field(ui: &mut Ui, id_salt: &str, heading: &str, value: &mut String) -> bool {
    ui.label(egui::RichText::new(heading).size(11.5).color(MUTED));
    ui.add_space(4.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
    let id = ui.id().with(id_salt);
    let focused = ui.memory(|memory| memory.has_focus(id));
    let focus_t = ui.ctx().animate_bool_responsive(id.with("focus"), focused);
    ui.painter().rect(
        rect,
        10,
        ISLAND_FIELD,
        Stroke::new(
            1.0_f32 + 0.3 * focus_t,
            RIM_SOFT.lerp_to_gamma(MINT.lerp_to_gamma(CYAN, 0.35), focus_t),
        ),
        StrokeKind::Inside,
    );
    let output = ui.put(
        rect.shrink2(vec2(10.0, 4.0)),
        egui::TextEdit::singleline(value)
            .id(id)
            .frame(false)
            .margin(Vec2::ZERO)
            .vertical_align(Align::Center)
            .font(FontId::proportional(13.0))
            .text_color(TEXT),
    );
    output.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
}

fn panel_pill_button(
    ui: &mut Ui,
    id_salt: &str,
    text: &str,
    accent: Option<Color32>,
) -> egui::Response {
    let width = (text.chars().count() as f32 * 14.0 + 34.0).max(74.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 32.0), Sense::hover());
    let id = ui.id().with(id_salt);
    let response = ui.interact(rect, id, Sense::click());
    let hover_t = ui
        .ctx()
        .animate_bool_responsive(id.with("hover"), response.hovered());
    let (fill, stroke, text_color) = match accent {
        Some(color) => (
            color.gamma_multiply(0.14 + 0.10 * hover_t),
            color.gamma_multiply(0.45 + 0.40 * hover_t),
            color,
        ),
        None => (
            ISLAND_SURFACE.lerp_to_gamma(ISLAND_HOVER, hover_t),
            RIM_SOFT.lerp_to_gamma(RIM, hover_t),
            TEXT,
        ),
    };
    ui.painter()
        .rect(rect, 10, fill, Stroke::new(1.0_f32, stroke), StrokeKind::Inside);
    label(
        ui.painter(),
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        12.5,
        text_color,
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub(super) fn reorder_shift_slots(index: usize, from: usize, to: usize) -> f32 {
    if to > from && index > from && index <= to {
        -1.0
    } else if to < from && index < from && index >= to {
        1.0
    } else {
        0.0
    }
}

fn item_motion(slide: f32, index: usize) -> (f32, f32, f32) {
    let delay = (index.min(8) as f32) * 0.045;
    let t = ((slide - delay) / (1.0 - delay)).clamp(0.0, 1.0);
    let ease = 1.0 - (1.0 - t).powi(3);
    let offset_x = (1.0 - ease) * -22.0;
    let scale = 0.55 + 0.45 * ease;
    let alpha = t.powf(0.65);
    (offset_x, scale, alpha)
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, Rect, vec2};

    #[test]
    fn item_motion_staggers_show_and_hide_transforms() {
        let (x0_hidden, s0_hidden, a0_hidden) = item_motion(0.0, 0);
        assert_eq!(x0_hidden, -22.0);
        assert!((s0_hidden - 0.55).abs() < 1e-5);
        assert_eq!(a0_hidden, 0.0);

        let (x0_mid, s0_mid, a0_mid) = item_motion(0.25, 0);
        let (x2_mid, s2_mid, a2_mid) = item_motion(0.25, 2);
        assert!(x0_mid > x2_mid);
        assert!(s0_mid > s2_mid);
        assert!(a0_mid > a2_mid);

        for index in 0..6 {
            assert_eq!(item_motion(1.0, index), (0.0, 1.0, 1.0));
        }
    }

    #[test]
    fn builtin_items_appear_above_user_apps_and_emit_builtin_actions() {
        let mut dock = Dock::default();
        let (mut catalog, _) = Catalog::load();
        let ctx = egui::Context::default();
        let run = |dock: &mut Dock, catalog: &mut Catalog, events| {
            let mut action = None;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(76.0, 424.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    action = dock.draw(
                        ctx,
                        catalog,
                        1.0,
                        true,
                        true,
                        platform::AppDrops::default(),
                    );
                },
            );
            action
        };

        run(&mut dock, &mut catalog, vec![]);
        let this_pc_rect = ctx
            .read_response(Id::new(("builtin-app", BuiltinApp::ThisPc)))
            .unwrap()
            .rect;
        let cmd_rect = ctx
            .read_response(Id::new(("builtin-app", BuiltinApp::Cmd)))
            .unwrap()
            .rect;
        assert!(this_pc_rect.bottom() < cmd_rect.top());

        let mut click_at = |pos| {
            run(
                &mut dock,
                &mut catalog,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            run(
                &mut dock,
                &mut catalog,
                vec![Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }],
            )
        };

        assert!(matches!(
            click_at(this_pc_rect.center()),
            Some(Action::OpenBuiltin(BuiltinApp::ThisPc))
        ));
        assert!(matches!(
            click_at(cmd_rect.center()),
            Some(Action::OpenBuiltin(BuiltinApp::Cmd))
        ));
    }

    #[test]
    fn reorder_shift_slots_makes_room_for_dragged_item() {
        // Moving index 0 down to slot 2: indices 1 and 2 shift up by 1 slot.
        assert_eq!(
            (0..4)
                .map(|i| reorder_shift_slots(i, 0, 2))
                .collect::<Vec<_>>(),
            vec![0.0, -1.0, -1.0, 0.0]
        );
        // Moving index 3 up to slot 1: indices 1 and 2 shift down by 1 slot.
        assert_eq!(
            (0..4)
                .map(|i| reorder_shift_slots(i, 3, 1))
                .collect::<Vec<_>>(),
            vec![0.0, 1.0, 1.0, 0.0]
        );
        // Hovering over original slot: nobody shifts.
        assert_eq!(
            (0..4)
                .map(|i| reorder_shift_slots(i, 1, 1))
                .collect::<Vec<_>>(),
            vec![0.0, 0.0, 0.0, 0.0]
        );
    }
}
