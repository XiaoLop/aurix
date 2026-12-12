use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::mpsc,
};

use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, FontId, Id, Key, Modifiers, PointerButton,
    Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, ViewportBuilder,
    ViewportCommand, ViewportId, pos2, vec2,
};

use crate::{
    Edge,
    catalog::{AppId, Catalog, Target, is_app_path},
    platform::{self, BuiltinApp},
};

use super::widgets::{Icon, edge_surface, icon, label, load_logo, pill_button};
use super::{
    Action, CORAL, CYAN, DIM, ISLAND_BG, ISLAND_FIELD, ISLAND_HOVER, ISLAND_SURFACE, MINT, MUTED,
    RIM, RIM_SOFT, TEXT, child_window_keys,
};

const ICON_SIZE: f32 = 30.0;
const HOVER_SIZE: f32 = 36.0;
const HOVER_SHIFT_X: f32 = 6.0;
const APP_HEIGHT: f32 = 52.0;
const SEPARATOR_HEIGHT: f32 = 22.0;
const PINNED_FOOTER_SEPARATOR_HEIGHT: f32 = 12.0;
const PINNED_FOOTER_HEIGHT: f32 = PINNED_FOOTER_SEPARATOR_HEIGHT + APP_HEIGHT;
const FIXED_APP_ID: &str = "dock-fixed-app-placeholder";
const LIST_PADDING: f32 = 16.0;
const ANIM_TAU: f32 = 0.045;
const MAX_PREVIEW_ICON_CACHE: usize = 24;
const PANEL_TITLE: &str = "AURIX · 应用";
const PANEL_RADIUS: u8 = 18;

type LoadedPreviewIcon = (PathBuf, u32, Option<egui::ColorImage>);

pub struct Dock {
    pub preview: platform::DockPreview,
    pub hovered_window: Option<(platform::WindowTarget, f32)>,
    running: HashMap<AppId, platform::WindowTarget>,
    active: Option<platform::WindowTarget>,
    pub target: Option<AppId>,
    pub insert: Option<usize>,
    icons: HashMap<AppId, CachedIcon>,
    fixed_app_icon: Option<TextureHandle>,
    locate: Option<AppId>,
    highlighted: Option<AppId>,
    dragging: Option<AppId>,
    drop_preview: Vec<PathBuf>,
    drop_preview_rel_y: Option<f32>,
    preview_icons: HashMap<PathBuf, CachedIcon>,
    loading_preview_icons: HashSet<(PathBuf, u32)>,
    preview_icon_tx: mpsc::Sender<LoadedPreviewIcon>,
    preview_icon_rx: mpsc::Receiver<LoadedPreviewIcon>,
    row_centers: Vec<f32>,
    item_visual_rel_y: HashMap<AppId, f32>,
    panel: Option<Panel>,
    panel_offset_y: f32,
    panel_focused: bool,
    panel_opened_this_frame: bool,
    panel_window: platform::SideWindow,
}

impl Default for Dock {
    fn default() -> Self {
        let (preview_icon_tx, preview_icon_rx) = mpsc::channel();
        Self {
            preview: Default::default(),
            hovered_window: None,
            running: HashMap::new(),
            active: None,
            target: None,
            insert: None,
            icons: HashMap::new(),
            fixed_app_icon: None,
            locate: None,
            highlighted: None,
            dragging: None,
            drop_preview: Vec::new(),
            drop_preview_rel_y: None,
            preview_icons: HashMap::new(),
            loading_preview_icons: HashSet::new(),
            preview_icon_tx,
            preview_icon_rx,
            row_centers: Vec::new(),
            item_visual_rel_y: HashMap::new(),
            panel: None,
            panel_offset_y: 0.0,
            panel_focused: false,
            panel_opened_this_frame: false,
            panel_window: platform::SideWindow::floating(PANEL_TITLE, PANEL_RADIUS),
        }
    }
}

struct CachedIcon {
    pixels: u32,
    texture: Option<TextureHandle>,
}

impl CachedIcon {
    fn load(ctx: &Context, name: &str, pixels: u32, source: Option<egui::ColorImage>) -> Self {
        let resized = resize_icon(pixels, source);
        Self::from_resized(ctx, name, pixels, resized)
    }

    fn from_resized(
        ctx: &Context,
        name: &str,
        pixels: u32,
        resized: Option<egui::ColorImage>,
    ) -> Self {
        let texture = resized.map(|image| {
            ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
        });
        Self { pixels, texture }
    }
}

fn resize_icon(pixels: u32, source: Option<egui::ColorImage>) -> Option<egui::ColorImage> {
    source.map(|source| {
        let bytes: Vec<_> = source
            .pixels
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        let bitmap =
            image::RgbaImage::from_raw(source.width() as u32, source.height() as u32, bytes)
                .expect("egui icon has four channels per pixel");
        let resized = image::imageops::resize(
            &bitmap,
            pixels,
            pixels,
            image::imageops::FilterType::Lanczos3,
        );
        let side = pixels as usize;
        egui::ColorImage::from_rgba_premultiplied([side, side], resized.as_raw())
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeparatorPanel {
    InsertAt(usize),
    Remove(AppId),
}

enum Panel {
    Manage(AppId),
    Separator(SeparatorPanel),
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
    path: Option<String>,
    error: String,
}

impl Dock {
    pub const MIN_HEIGHT: f32 = 56.0;

    pub fn refresh(
        &mut self,
        catalog: &Catalog,
        windows: &[platform::RunningWindow],
        active: Option<platform::WindowTarget>,
    ) {
        self.active = active;
        self.running.clear();
        for item in catalog.items() {
            let Some(path) = item.target.path() else {
                continue;
            };
            let exe = platform::resolve_shortcut(path).unwrap_or_else(|| path.to_owned());
            if let Some(w) = windows.iter().find(|w| {
                w.context
                    .executable()
                    .is_some_and(|p| platform::same_path(p, &exe))
            }) {
                self.running.insert(item.id, w.target);
            }
        }
    }
    #[cfg(test)]
    pub fn test_centers(&mut self, centers: Vec<f32>) {
        self.row_centers = centers;
    }
    pub fn boundary(&self, y: f32) -> usize {
        self.row_centers.partition_point(|c| *c < y)
    }
    pub fn hit(&self, y: f32) -> Option<usize> {
        self.row_centers.iter().position(|c| (*c - y).abs() <= 22.5)
    }
    pub fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    pub fn height(&self, catalog: &Catalog) -> f32 {
        let rows = catalog
            .items()
            .iter()
            .map(|item| row_height(&item.target))
            .sum::<f32>();
        (rows
            + self.drop_preview.len() as f32 * APP_HEIGHT
            + PINNED_FOOTER_HEIGHT
            + LIST_PADDING * 2.0)
            .max(Self::MIN_HEIGHT)
    }

    pub fn has_menu_panel(&self) -> bool {
        matches!(self.panel, Some(Panel::Separator(_) | Panel::Manage(_)))
    }

    pub fn close_menu(&mut self) {
        if self.has_menu_panel() {
            self.panel = None;
            self.panel_focused = false;
            self.panel_opened_this_frame = false;
        }
    }

    pub fn sync_drop_preview(
        &mut self,
        catalog: &Catalog,
        enabled: bool,
        hovering: bool,
        hovered_paths: &[PathBuf],
        has_dropped_paths: bool,
    ) -> bool {
        if enabled && !hovering && has_dropped_paths {
            return false;
        }
        let mut preview = Vec::new();
        if enabled && hovering {
            for path in hovered_paths.iter().filter(|path| is_app_path(path)) {
                if !catalog.items().iter().any(|item| {
                    item.target
                        .path()
                        .is_some_and(|p| platform::same_path(p, path))
                }) && !preview
                    .iter()
                    .any(|p: &PathBuf| platform::same_path(p, path))
                {
                    preview.push(path.clone());
                }
            }
        }
        if self.drop_preview != preview {
            self.drop_preview = preview;
            if self.drop_preview.is_empty() {
                self.drop_preview_rel_y = None;
            }
            true
        } else {
            false
        }
    }

    fn drain_preview_icons(&mut self, ctx: &Context) -> bool {
        let mut loaded_any = false;
        while let Ok((path, pixels, resized)) = self.preview_icon_rx.try_recv() {
            self.loading_preview_icons.remove(&(path.clone(), pixels));
            self.preview_icons.insert(
                path,
                CachedIcon::from_resized(ctx, "dock-drop-preview", pixels, resized),
            );
            loaded_any = true;
        }
        if self.preview_icons.len() > MAX_PREVIEW_ICON_CACHE {
            let active = &self.drop_preview;
            let mut removals: Vec<PathBuf> = self
                .preview_icons
                .keys()
                .filter(|path| !active.contains(path))
                .cloned()
                .collect();
            let excess = self.preview_icons.len() - MAX_PREVIEW_ICON_CACHE;
            removals.truncate(excess);
            for path in removals {
                self.preview_icons.remove(&path);
            }
        }
        loaded_any
    }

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
        self.panel_focused = false;
        self.panel_opened_this_frame = true;
        self.panel = Some(Panel::Notice {
            title: title.into(),
            detail: detail.into(),
            failed_app: None,
        });
    }

    pub fn launch(&mut self, catalog: &Catalog, id: AppId) -> bool {
        let Some(app) = catalog.get(id) else {
            return false;
        };
        let (target, result) = match &app.target {
            Target::Path(path) => (path.display().to_string(), platform::launch_app(path)),
            Target::Builtin(app) => (app.label().into(), platform::launch_builtin(*app)),
            Target::Separator => return false,
        };
        let launched = self.handle_launch_result(&app.name, &target, Some(id), result);
        if !launched {
            self.locate = Some(id);
        }
        launched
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
        self.hovered_window = None;
        if self.drain_preview_icons(ctx) {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let boundary = drops
            .position
            .map(|pos| self.row_centers.partition_point(|center| *center < pos.y));
        if enabled && (!drops.paths.is_empty() || drops.unsupported != 0) {
            self.import(
                catalog,
                std::mem::take(&mut drops.paths),
                drops.unsupported,
                boundary,
            );
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        if self.sync_drop_preview(catalog, enabled, drops.hovering, &drops.hovered_paths, false) {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
        let boundary = boundary
            .unwrap_or(catalog.items().len())
            .min(catalog.items().len());

        edge_surface(ctx, Edge::Left, alpha, |ui, bounds| {
            let mut action = child_window_keys(ctx);
            if !enabled {
                self.dragging = None;
            } else if drops.hovering {
                ui.painter().rect_stroke(
                    bounds.shrink(5.0),
                    18,
                    Stroke::new(2.0_f32, MINT),
                    StrokeKind::Inside,
                );
            }

            if enabled {
                if self.has_menu_panel() && ui.input(|input| input.pointer.primary_pressed()) {
                    self.close_menu();
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
                let background = ui.interact(bounds, Id::new("dock-background"), Sense::click());
                if background.secondary_clicked()
                    && let Some(pos) = background.interact_pointer_pos()
                {
                    let insert_boundary = self
                        .row_centers
                        .partition_point(|center| *center < pos.y)
                        .min(catalog.items().len());
                    self.open_panel(
                        ui,
                        Panel::Separator(SeparatorPanel::InsertAt(insert_boundary)),
                        pos.y - bounds.top(),
                    );
                }
            }
            let inset = vec2(6.0, LIST_PADDING);
            let list_bounds = Rect::from_min_max(bounds.min + inset, bounds.max - inset);
            ui.scope_builder(egui::UiBuilder::new().max_rect(list_bounds), |ui| {
                ui.set_clip_rect(list_bounds);
                self.draw_contents(ui, catalog, slide, enabled, bounds, boundary, &mut action);
            });
            action
        })
    }

    pub fn import(
        &mut self,
        catalog: &mut Catalog,
        paths: Vec<PathBuf>,
        unsupported: usize,
        boundary: Option<usize>,
    ) {
        let preview_rel_y = self.drop_preview_rel_y;
        let position = boundary
            .unwrap_or(catalog.items().len())
            .min(catalog.items().len());
        match catalog.import(paths, boundary) {
            Ok(mut report) => {
                if let Some(base_y) = preview_rel_y
                    && report.added > 0
                {
                    let end = (position + report.added).min(catalog.items().len());
                    for (offset, item) in catalog.items()[position..end].iter().enumerate() {
                        self.item_visual_rel_y
                            .insert(item.id, base_y + offset as f32 * APP_HEIGHT);
                    }
                }
                self.locate = match report.last_existing {
                    None => report.last_added,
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

    #[allow(clippy::too_many_arguments)]
    fn draw_contents(
        &mut self,
        ui: &mut Ui,
        catalog: &mut Catalog,
        slide: f32,
        enabled: bool,
        bounds: Rect,
        drop_boundary: usize,
        action: &mut Option<Action>,
    ) {
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut rows = Vec::new();
        let mut released_at = None;
        let mut any_animating = false;
        let dragged_idx = self
            .dragging
            .and_then(|id| catalog.items().iter().position(|item| item.id == id));
        let dragged_height = dragged_idx
            .map(|idx| row_height(&catalog.items()[idx].target))
            .unwrap_or(APP_HEIGHT);
        let dt = ui.input(|input| input.stable_dt).clamp(0.0, 0.05);
        let reduce_motion = platform::reduce_motion();
        let insert_preview_boundary = match self.panel {
            Some(Panel::Separator(SeparatorPanel::InsertAt(b))) => Some(b),
            _ => None,
        };
        if self.drop_preview.is_empty() {
            ui.ctx()
                .animate_bool_with_time(Id::new("dock-drop-preview-alpha"), false, 0.0);
        }
        if self.item_visual_rel_y.len() > catalog.items().len() {
            self.item_visual_rel_y
                .retain(|id, _| catalog.get(*id).is_some());
        }

        let list = ScrollArea::vertical()
            .id_salt("pinned-apps")
            .max_height((ui.available_height() - PINNED_FOOTER_HEIGHT).max(0.0))
            .auto_shrink([false, true])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: false,
                ..Default::default()
            })
            .show(ui, |ui| {
                let content_top = ui.cursor().top();
                let preview = dragged_idx.and_then(|from| {
                    let pointer = ui.ctx().pointer_hover_pos()?;
                    if !ui.clip_rect().contains(pointer) {
                        return None;
                    }
                    let mut top = content_top;
                    let boundary = catalog
                        .items()
                        .iter()
                        .take_while(|item| {
                            let height = row_height(&item.target);
                            if top + height * 0.5 >= pointer.y {
                                return false;
                            }
                            top += height;
                            true
                        })
                        .count();
                    if boundary > from {
                        top -= dragged_height;
                    }
                    Some((boundary - usize::from(boundary > from), top))
                });

                if let Some((_, top)) = preview {
                    let is_separator = dragged_idx.is_some_and(|idx| {
                        matches!(catalog.items()[idx].target, Target::Separator)
                    });
                    let (gap_h, gap_radius) = if is_separator {
                        ((dragged_height - 4.0).max(14.0), 9)
                    } else {
                        (45.0, 14)
                    };
                    let gap_rect = Rect::from_center_size(
                        pos2(ui.clip_rect().center().x, top + dragged_height * 0.5),
                        vec2(50.0_f32.min(ui.available_width()), gap_h),
                    );
                    ui.painter().rect(
                        gap_rect,
                        gap_radius,
                        MINT.gamma_multiply(0.08),
                        Stroke::new(1.2_f32, MINT.gamma_multiply(0.55)),
                        StrokeKind::Inside,
                    );
                    let bar = Rect::from_center_size(
                        pos2(gap_rect.left() + 2.0, gap_rect.center().y),
                        vec2(2.5, if is_separator { 8.0 } else { 14.0 }),
                    );
                    ui.painter().rect_filled(bar, 2, MINT);
                }

                for (index, item) in catalog.items().iter().enumerate() {
                    if index == drop_boundary {
                        self.draw_drop_preview(ui, content_top, dt, reduce_motion, &mut any_animating);
                    }
                    let height = row_height(&item.target);
                    let (slot, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                    rows.push(slot);

                    let shift = match (dragged_idx, preview) {
                        (Some(from), Some((to, _))) => reorder_shift_slots(index, from, to),
                        _ => 0.0,
                    };
                    let target_rel_y = (slot.top() - content_top) + shift * dragged_height;
                    let current_rel_y = match self.item_visual_rel_y.get(&item.id).copied() {
                        Some(prev_rel_y) => {
                            if reduce_motion || dt <= 0.0 || (prev_rel_y - target_rel_y).abs() < 0.25
                            {
                                target_rel_y
                            } else {
                                any_animating = true;
                                let factor = 1.0 - (-dt / ANIM_TAU).exp();
                                prev_rel_y + (target_rel_y - prev_rel_y) * factor
                            }
                        }
                        None => target_rel_y,
                    };
                    self.item_visual_rel_y.insert(item.id, current_rel_y);
                    let visual_delta_y = (current_rel_y + content_top) - slot.top();

                    if matches!(item.target, Target::Separator) {
                        let sep_rect = Rect::from_center_size(
                            slot.center(),
                            vec2(50.0_f32.min(slot.width()), (SEPARATOR_HEIGHT - 4.0).max(14.0)),
                        );
                        let response = ui.interact(
                            sep_rect,
                            Id::new(("dock-separator", item.id)),
                            if enabled {
                                Sense::click_and_drag()
                            } else {
                                Sense::hover()
                            },
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "分隔线")
                        });
                        if enabled && response.drag_started_by(PointerButton::Primary) {
                            self.dragging = Some(item.id);
                            self.highlighted = None;
                            self.close_menu();
                        }
                        if enabled
                            && response.drag_stopped_by(PointerButton::Primary)
                            && self.dragging == Some(item.id)
                        {
                            released_at = response.interact_pointer_pos();
                        }
                        let visual_rect = sep_rect.translate(vec2(0.0, visual_delta_y));
                        if self.dragging == Some(item.id) {
                            if preview.is_none() && ui.is_rect_visible(sep_rect) {
                                ui.painter().rect(
                                    sep_rect,
                                    9,
                                    ISLAND_HOVER.gamma_multiply(0.35),
                                    Stroke::new(1.0_f32, RIM_SOFT),
                                    StrokeKind::Inside,
                                );
                            }
                        } else if ui.is_rect_visible(visual_rect) {
                            let hovered = enabled && self.dragging.is_none() && response.hovered();
                            let hover_t = ui
                                .ctx()
                                .animate_bool_responsive(Id::new(("dock-sep-hover", item.id)), hovered);
                            if hover_t > 0.0 && hover_t < 1.0 {
                                any_animating = true;
                            }
                            let (enter_x, scale, alpha) = item_motion(slide, index);
                            paint_separator(
                                ui.painter(),
                                visual_rect.translate(vec2(enter_x, 0.0)),
                                scale,
                                alpha,
                                hover_t,
                            );
                        }
                        if enabled && response.secondary_clicked() {
                            self.open_panel(
                                ui,
                                Panel::Separator(SeparatorPanel::Remove(item.id)),
                                slot.top() - bounds.top(),
                            );
                        }
                        if self.dragging == Some(item.id) {
                            response.on_hover_cursor(egui::CursorIcon::Grabbing);
                        } else {
                            response.on_hover_cursor(egui::CursorIcon::Grab);
                        }
                        continue;
                    }

                    let row = Rect::from_center_size(
                        slot.center(),
                        vec2(50.0_f32.min(slot.width()), 45.0),
                    );
                    let response = ui.interact(
                        row,
                        Id::new(("pinned-app", item.id)),
                        if enabled {
                            Sense::click_and_drag()
                        } else {
                            Sense::hover()
                        },
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &item.name)
                    });
                    if enabled && response.drag_started_by(PointerButton::Primary) {
                        self.dragging = Some(item.id);
                        self.highlighted = None;
                        self.close_menu();
                    }
                    if enabled
                        && response.drag_stopped_by(PointerButton::Primary)
                        && self.dragging == Some(item.id)
                    {
                        released_at = response.interact_pointer_pos();
                    }
                    if self.locate == Some(item.id) {
                        response.scroll_to_me(Some(Align::Center));
                        self.locate = None;
                    }

                    let visual_row = row.translate(vec2(0.0, visual_delta_y));
                    if self.dragging == Some(item.id) {
                        if preview.is_none() && ui.is_rect_visible(row) {
                            ui.painter().rect(
                                row,
                                14,
                                ISLAND_HOVER.gamma_multiply(0.35),
                                Stroke::new(1.0_f32, RIM_SOFT),
                                StrokeKind::Inside,
                            );
                        }
                    } else if ui.is_rect_visible(visual_row) {
                        let pixels = (HOVER_SIZE * ui.ctx().pixels_per_point())
                            .round()
                            .clamp(1.0, 256.0) as u32;
                        self.ensure_icon(ui.ctx(), item.id, pixels, || match &item.target {
                            Target::Path(path) => platform::app_icon(path),
                            Target::Builtin(app) => platform::builtin_icon(*app),
                            Target::Separator => None,
                        });
                        let hovered = enabled && self.dragging.is_none() && response.hovered();
                        if hovered
                            && self.panel.is_none()
                            && !ui.input(|i| i.pointer.any_down())
                            && let Some(&target) = self.running.get(&item.id)
                        {
                            self.hovered_window = Some((target, visual_row.center().y));
                        }
                        let fallback = match item.target {
                            Target::Builtin(BuiltinApp::ThisPc) => Icon::Computer,
                            _ => Icon::Terminal,
                        };
                        let hover_animating = self.paint_slot(
                            ui,
                            item.id,
                            index,
                            slide,
                            visual_row,
                            hovered,
                            self.highlighted == Some(item.id),
                            fallback,
                        );
                        if hover_animating {
                            any_animating = true;
                        }
                    }
                    if self.target == Some(item.id) {
                        ui.painter().rect_stroke(
                            row,
                            12,
                            Stroke::new(2_f32, MINT),
                            StrokeKind::Inside,
                        );
                    }
                    if let Some(w) = self.running.get(&item.id) {
                        let pos = visual_row.right_center() - vec2(2., 0.);
                        if Some(*w) == self.active {
                            ui.painter().rect_filled(
                                Rect::from_center_size(pos, vec2(3., 14.)),
                                2,
                                MINT,
                            );
                        } else {
                            ui.painter().circle_filled(pos, 2.4, MINT);
                        }
                    }
                    if enabled && (response.clicked() || response.middle_clicked()) {
                        self.highlighted = None;
                        if response.middle_clicked()
                            || !self.running.get(&item.id).is_some_and(|w| w.activate())
                        {
                            *action = Some(Action::OpenApp(item.id));
                        } else {
                            *action = Some(Action::Hide);
                        }
                    } else if enabled && response.secondary_clicked() {
                        self.highlighted = None;
                        self.open_panel(ui, Panel::Manage(item.id), row.top() - bounds.top());
                    }
                    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    if !self.running.contains_key(&item.id) || self.preview.failed() {
                        response.on_hover_text(&item.name);
                    }
                }

                if drop_boundary == catalog.items().len() {
                    self.draw_drop_preview(ui, content_top, dt, reduce_motion, &mut any_animating);
                }

                if let Some(insert_boundary) = insert_preview_boundary {
                    let y = if rows.is_empty() {
                        content_top + 6.0
                    } else if insert_boundary == 0 {
                        rows[0].top()
                    } else if insert_boundary >= rows.len() {
                        rows.last().unwrap().bottom()
                    } else {
                        (rows[insert_boundary - 1].bottom() + rows[insert_boundary].top()) * 0.5
                    };
                    paint_separator_insert_indicator(
                        ui.painter(),
                        pos2(ui.clip_rect().center().x, y),
                    );
                }

                if let Some(id) = self.dragging
                    && released_at.is_none()
                    && let Some(pos) = ui.ctx().pointer_hover_pos()
                {
                    let drag_center_y = pos.y.clamp(bounds.top() + 24.0, bounds.bottom() - 24.0);
                    self.item_visual_rel_y
                        .insert(id, drag_center_y - dragged_height * 0.5 - content_top);
                }
            });

        let (animating, clicked) =
            self.draw_fixed_app_slot(ui, catalog.items().len(), slide, enabled);
        any_animating |= animating;
        if clicked {
            *action = Some(Action::OpenSettings);
        }

        if let Some(i) = self.insert {
            let y = rows
                .get(i)
                .map(|r| r.top())
                .or_else(|| rows.last().map(|r| r.bottom()))
                .unwrap_or(bounds.top() + 16.);
            ui.painter()
                .hline(bounds.x_range().shrink(10.), y, Stroke::new(2_f32, MINT));
        }
        self.row_centers.clear();
        self.row_centers
            .extend(rows.iter().map(|row| row.center().y));
        if any_animating {
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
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
            self.paint_dragged_item(ui, catalog, id, drag_center);
        }
        if released_at.is_some() {
            if in_list && let Err(error) = catalog.reorder(id, boundary) {
                self.set_notice("无法调整应用顺序", error.to_string());
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        if released_at.is_some() || !ui.input(|input| input.pointer.primary_down()) {
            self.dragging = None;
        }
    }

    fn draw_drop_preview(
        &mut self,
        ui: &mut Ui,
        content_top: f32,
        dt: f32,
        reduce_motion: bool,
        any_animating: &mut bool,
    ) {
        if self.drop_preview.is_empty() {
            return;
        }
        let pixels = (HOVER_SIZE * ui.ctx().pixels_per_point())
            .round()
            .clamp(1.0, 256.0) as u32;
        let mut slots = Vec::with_capacity(self.drop_preview.len());
        for _ in &self.drop_preview {
            let (slot, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), APP_HEIGHT), Sense::hover());
            slots.push(slot);
        }
        let target_rel_y = slots[0].top() - content_top;
        let current_rel_y = match self.drop_preview_rel_y {
            Some(prev_rel_y) => {
                if reduce_motion || dt <= 0.0 || (prev_rel_y - target_rel_y).abs() < 0.25 {
                    target_rel_y
                } else {
                    *any_animating = true;
                    let factor = 1.0 - (-dt / ANIM_TAU).exp();
                    prev_rel_y + (target_rel_y - prev_rel_y) * factor
                }
            }
            None => target_rel_y,
        };
        self.drop_preview_rel_y = Some(current_rel_y);

        let alpha = ui.ctx().animate_bool_with_time(
            Id::new("dock-drop-preview-alpha"),
            true,
            if reduce_motion { 0.0 } else { 0.14 },
        );
        if alpha < 1.0 {
            *any_animating = true;
        }
        let scale = 0.86 + 0.14 * alpha;
        let visual_offset = (current_rel_y + content_top) - slots[0].top();

        for (index, slot) in slots.iter().enumerate() {
            let visual_slot = slot.translate(vec2(0.0, visual_offset));
            if !ui.is_rect_visible(visual_slot) {
                continue;
            }
            let card = Rect::from_center_size(
                visual_slot.center(),
                vec2(50.0_f32.min(visual_slot.width()) * scale, 45.0 * scale),
            );
            ui.painter().rect(
                card,
                14,
                MINT.gamma_multiply(0.12 * alpha),
                Stroke::new(1.2_f32, MINT.gamma_multiply(0.70 * alpha)),
                StrokeKind::Inside,
            );
            let bar = Rect::from_center_size(
                pos2(card.left() + 2.0, card.center().y),
                vec2(2.5, 14.0 * scale),
            );
            ui.painter()
                .rect_filled(bar, 2, MINT.gamma_multiply(alpha));

            let path = self.drop_preview[index].clone();
            self.request_preview_icon(ui.ctx(), &path, pixels);
            let texture = self
                .preview_icons
                .get(&path)
                .filter(|cached| cached.pixels == pixels)
                .and_then(|cached| cached.texture.as_ref());
            paint_app_icon(
                ui,
                texture,
                card.center(),
                ICON_SIZE * scale,
                0.9 * alpha,
                Icon::Terminal,
            );
        }
    }

    fn request_preview_icon(&mut self, ctx: &Context, path: &PathBuf, pixels: u32) {
        if self
            .preview_icons
            .get(path)
            .is_some_and(|cached| cached.pixels == pixels)
        {
            return;
        }
        let key = (path.clone(), pixels);
        if !self.loading_preview_icons.insert(key) {
            return;
        }
        let tx = self.preview_icon_tx.clone();
        let ctx = ctx.clone();
        let path = path.clone();
        std::thread::spawn(move || {
            let resized = resize_icon(pixels, platform::app_icon(&path));
            let _ = tx.send((path, pixels, resized));
            ctx.request_repaint_of(ViewportId::ROOT);
        });
    }

    fn open_panel(&mut self, ui: &Ui, panel: Panel, offset_y: f32) {
        self.panel_offset_y = (offset_y - 12.0).max(0.0);
        self.panel = Some(panel);
        self.panel_focused = false;
        self.panel_opened_this_frame = true;
        ui.ctx().request_repaint_of(ViewportId::ROOT);
    }

    fn paint_dragged_item(&self, ui: &Ui, catalog: &Catalog, id: AppId, center: Pos2) {
        let overlay = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            Id::new("dock-drag-overlay"),
        ));
        if catalog
            .get(id)
            .is_some_and(|item| matches!(item.target, Target::Separator))
        {
            let pill = Rect::from_center_size(center, vec2(50.0, 20.0));
            overlay.rect(
                pill,
                10,
                ISLAND_HOVER.gamma_multiply(0.95),
                Stroke::new(1.4_f32, MINT),
                StrokeKind::Inside,
            );
            paint_separator(&overlay, pill, 1.0, 1.0, 1.0);
            return;
        }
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
            .get(&id)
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
        key: AppId,
        pixels: u32,
        load: impl FnOnce() -> Option<egui::ColorImage>,
    ) {
        if self
            .icons
            .get(&key)
            .is_none_or(|cached| cached.pixels != pixels)
        {
            let cached = CachedIcon::load(ctx, "dock-app", pixels, load());
            self.icons.insert(key, cached);
        }
    }

    /// Draw the permanent, non-removable fixed app icon anchored below the catalog list.
    fn draw_fixed_app_slot(
        &mut self,
        ui: &mut Ui,
        index: usize,
        slide: f32,
        enabled: bool,
    ) -> (bool, bool) {
        let (sep_slot, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), PINNED_FOOTER_SEPARATOR_HEIGHT),
            Sense::hover(),
        );
        let (_, _, enter_alpha) = item_motion(slide, index);
        if enter_alpha > 0.01 && ui.is_rect_visible(sep_slot) {
            let y = sep_slot.center().y;
            let half_w = 17.0_f32.min(sep_slot.width() * 0.35);
            ui.painter().line_segment(
                [
                    pos2(sep_slot.center().x - half_w, y),
                    pos2(sep_slot.center().x + half_w, y),
                ],
                Stroke::new(1.0_f32, RIM_SOFT.gamma_multiply(enter_alpha)),
            );
        }

        let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), APP_HEIGHT), Sense::hover());
        let row = Rect::from_center_size(slot.center(), vec2(50.0_f32.min(slot.width()), 45.0));
        let response = ui.interact(
            row,
            Id::new(FIXED_APP_ID),
            if enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, "设置 AURIX")
        });
        let hovered = enabled && self.dragging.is_none() && response.hovered();
        let texture = self
            .fixed_app_icon
            .get_or_insert_with(|| load_logo(ui.ctx()))
            .clone();
        let animating = ui.is_rect_visible(row)
            && paint_dock_tile(
                ui,
                Id::new("dock-fixed-app-hover"),
                index,
                slide,
                row,
                hovered,
                false,
                Some(&texture),
                Icon::Terminal,
            );
        let response = response
            .on_hover_text("打开 AURIX 设置与工具中心")
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        (animating, enabled && response.clicked())
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_slot(
        &mut self,
        ui: &Ui,
        key: AppId,
        index: usize,
        slide: f32,
        rect: Rect,
        hovered: bool,
        highlighted: bool,
        fallback: Icon,
    ) -> bool {
        let texture = self
            .icons
            .get(&key)
            .and_then(|cached| cached.texture.as_ref());
        paint_dock_tile(
            ui,
            Id::new(("dock-hover", key)),
            index,
            slide,
            rect,
            hovered,
            highlighted,
            texture,
            fallback,
        )
    }

    fn remove(&mut self, catalog: &mut Catalog, id: AppId) {
        match catalog.remove(id) {
            Ok(()) => {
                self.icons.remove(&id);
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
                path: app
                    .target
                    .path()
                    .map(|path| path.to_string_lossy().into_owned()),
                error: String::new(),
            })
        })
    }

    pub fn draw_panel(
        &mut self,
        ctx: &Context,
        catalog: &mut Catalog,
        position: Pos2,
        work_area: crate::platform::WorkArea,
        enabled: bool,
    ) -> Option<Action> {
        if !enabled {
            self.panel = None;
            self.panel_focused = false;
            self.panel_opened_this_frame = false;
            return None;
        }
        let mut panel = self.panel.take()?;
        let mut keep_open = true;
        let mut action = None;
        let is_menu = matches!(panel, Panel::Separator(_) | Panel::Manage(_));
        let panel_size = match &panel {
            Panel::Manage(id) => {
                let has_path = catalog
                    .get(*id)
                    .is_some_and(|item| item.target.path().is_some());
                vec2(296.0, if has_path { 306.0 } else { 230.0 })
            }
            Panel::Separator(_) => vec2(224.0, 68.0),
            Panel::Edit(edit) => vec2(336.0, if edit.path.is_some() { 266.0 } else { 200.0 }),
            Panel::Notice { .. } => vec2(336.0, 238.0),
        };
        let area = work_area.logical();
        let panel_x = position
            .x
            .clamp(area.left(), (area.right() - panel_size.x).max(area.left()));
        let panel_y = (position.y + self.panel_offset_y)
            .clamp(area.top(), (area.bottom() - panel_size.y).max(area.top()));
        let panel_pos = pos2(panel_x, panel_y);
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("aurix-dock-management"),
            ViewportBuilder::default()
                .with_title(PANEL_TITLE)
                .with_inner_size(panel_size)
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(false)
                .with_always_on_top()
                .with_taskbar(false),
            |ctx, _| {
                let alpha = self.panel_window.prepare();
                self.panel_window.place(work_area, panel_pos, None);
                if self.panel_opened_this_frame {
                    if is_menu {
                        ctx.send_viewport_cmd(ViewportCommand::Focus);
                    }
                    self.panel_opened_this_frame = false;
                }
                let focused = ctx.input(|input| input.viewport().focused);
                if focused == Some(true) {
                    self.panel_focused = true;
                } else if is_menu && self.panel_focused && focused == Some(false) {
                    keep_open = false;
                    self.panel_focused = false;
                    ctx.request_repaint_of(ViewportId::ROOT);
                    return;
                }
                if ctx.input_mut(|input| {
                    input.viewport().close_requested()
                        || input.consume_key(Modifiers::NONE, Key::Escape)
                }) {
                    keep_open = false;
                    self.panel_focused = false;
                    ctx.request_repaint_of(ViewportId::ROOT);
                    return;
                }
                draw_panel_shell(ctx, alpha, |ui| match &mut panel {
                    Panel::Separator(sep_action) => {
                        let removing = matches!(sep_action, SeparatorPanel::Remove(_));
                        let title = if removing {
                            "移除分隔线"
                        } else {
                            "在此处添加分隔线"
                        };
                        if panel_action_row(
                            ui,
                            "dock-separator-action",
                            if removing { Icon::Close } else { Icon::Plus },
                            if removing { CORAL } else { MINT },
                            title,
                            removing,
                        )
                        .clicked()
                        {
                            let result = match *sep_action {
                                SeparatorPanel::Remove(id) => catalog.remove(id),
                                SeparatorPanel::InsertAt(boundary) => {
                                    catalog.insert_separator_at(boundary)
                                }
                            };
                            if let Err(error) = result {
                                self.set_notice(format!("无法{title}"), error.to_string());
                            }
                            keep_open = false;
                            self.panel_focused = false;
                        }
                    }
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
                                    .get(&app.id)
                                    .and_then(|cached| cached.texture.as_ref())
                                {
                                    let image =
                                        Rect::from_center_size(badge.center(), vec2(26.0, 26.0));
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
                                            .target
                                            .path()
                                            .and_then(|path| path.extension())
                                            .and_then(|ext| ext.to_str())
                                            .map(|ext| ext.to_ascii_uppercase())
                                            .unwrap_or_else(|| "系统应用".into());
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
                        let path = app.target.path();
                        if let Some(path) = path {
                            let path_text = path.display().to_string();
                            let (path_rect, path_resp) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 28.0),
                                Sense::hover(),
                            );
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
                                                egui::RichText::new(&path_text)
                                                    .size(11.0)
                                                    .color(DIM),
                                            )
                                            .truncate(),
                                        );
                                    });
                                },
                            );
                            path_resp.on_hover_text(path_text);
                        }

                        ui.add_space(10.0);
                        if panel_action_row(
                            ui,
                            "manage-edit",
                            Icon::Code,
                            CYAN,
                            if path.is_some() {
                                "重命名或修改路径"
                            } else {
                                "重命名"
                            },
                            false,
                        )
                        .clicked()
                        {
                            self.panel = Self::edit(catalog, app.id);
                            keep_open = false;
                        }
                        if let Some(parent) = path.and_then(|path| path.parent()) {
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
                                if let Err(error) = platform::open_path(parent) {
                                    self.set_notice("无法打开所在位置", error.to_string());
                                }
                                keep_open = false;
                            }
                        }
                        ui.add_space(6.0);
                        if panel_action_row(
                            ui,
                            "manage-separator",
                            Icon::Plus,
                            MINT,
                            "在下方添加分隔线",
                            false,
                        )
                        .clicked()
                        {
                            if let Err(error) = catalog.insert_separator_after(Some(app.id)) {
                                self.set_notice("无法添加分隔线", error.to_string());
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
                        let name_enter =
                            panel_text_field(ui, "edit-name", "显示名称", &mut edit.name);
                        let enter_pressed = if let Some(path) = &mut edit.path {
                            ui.add_space(8.0);
                            panel_text_field(ui, "edit-path", "应用路径", path) || name_enter
                        } else {
                            name_enter
                        };
                        if !edit.error.is_empty() {
                            ui.add_space(6.0);
                            ui.label(egui::RichText::new(&edit.error).size(11.5).color(CORAL));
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
                                let path = edit
                                    .path
                                    .as_deref()
                                    .map(|path| PathBuf::from(path.trim().trim_matches('"')));
                                match catalog.edit(edit.id, &edit.name, path) {
                                    Ok(()) => {
                                        self.icons.remove(&edit.id);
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
                                let can_edit_path = catalog
                                    .get(id)
                                    .is_some_and(|item| item.target.path().is_some());
                                if can_edit_path
                                    && panel_pill_button(ui, "notice-edit", "修改路径", Some(CYAN))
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

fn paint_separator(
    painter: &egui::Painter,
    rect: Rect,
    scale: f32,
    alpha: f32,
    hover_t: f32,
) {
    if alpha <= 0.01 {
        return;
    }
    let center = rect.center();
    if hover_t > 0.01 {
        painter.rect(
            rect,
            9,
            ISLAND_HOVER.gamma_multiply(0.85 * hover_t * alpha),
            Stroke::new(
                1.0_f32,
                RIM_SOFT
                    .lerp_to_gamma(MINT.gamma_multiply(0.45), hover_t)
                    .gamma_multiply(alpha),
            ),
            StrokeKind::Inside,
        );
    }

    let wing_outer = 19.0 * scale;
    let wing_inner = (7.5 + 2.5 * hover_t) * scale;
    let wing_color = RIM
        .gamma_multiply(0.55)
        .lerp_to_gamma(MINT.gamma_multiply(0.75), hover_t)
        .gamma_multiply(alpha);
    if wing_outer > wing_inner {
        painter.line_segment(
            [
                pos2(center.x - wing_outer, center.y),
                pos2(center.x - wing_inner, center.y),
            ],
            Stroke::new(1.0_f32, wing_color),
        );
        painter.line_segment(
            [
                pos2(center.x + wing_inner, center.y),
                pos2(center.x + wing_outer, center.y),
            ],
            Stroke::new(1.0_f32, wing_color),
        );
    }

    let pill_w = (10.0 + 4.0 * hover_t) * scale;
    let pill_h = (4.0 + 0.5 * hover_t) * scale;
    let pill = Rect::from_center_size(center, vec2(pill_w, pill_h));
    if hover_t > 0.01 {
        painter.rect_filled(
            pill.expand2(vec2(2.5, 2.0)),
            4,
            MINT.gamma_multiply(0.18 * hover_t * alpha),
        );
    }
    let rest_fill = ISLAND_SURFACE.lerp_to_gamma(DIM, 0.65);
    let hover_fill = MINT.lerp_to_gamma(CYAN, 0.35);
    let pill_fill = rest_fill.lerp_to_gamma(hover_fill, hover_t).gamma_multiply(alpha);
    let pill_stroke = RIM
        .gamma_multiply(0.75)
        .lerp_to_gamma(MINT.gamma_multiply(0.9), hover_t)
        .gamma_multiply(alpha);
    painter.rect(
        pill,
        3,
        pill_fill,
        Stroke::new(1.0_f32, pill_stroke),
        StrokeKind::Inside,
    );
    if hover_t < 0.8 {
        let dot_w = (4.0 * scale).max(2.0);
        painter.line_segment(
            [
                pos2(center.x - dot_w * 0.5, center.y),
                pos2(center.x + dot_w * 0.5, center.y),
            ],
            Stroke::new(1.0_f32, TEXT.gamma_multiply(0.22 * (1.0 - hover_t) * alpha)),
        );
    }
}

fn paint_separator_insert_indicator(painter: &egui::Painter, center: Pos2) {
    let glow = Rect::from_center_size(center, vec2(46.0, 6.0));
    painter.rect_filled(glow, 3, MINT.gamma_multiply(0.16));
    painter.line_segment(
        [pos2(center.x - 20.0, center.y), pos2(center.x - 7.5, center.y)],
        Stroke::new(1.2_f32, MINT.gamma_multiply(0.85)),
    );
    painter.line_segment(
        [pos2(center.x + 7.5, center.y), pos2(center.x + 20.0, center.y)],
        Stroke::new(1.2_f32, MINT.gamma_multiply(0.85)),
    );
    painter.rect_filled(
        Rect::from_center_size(center, vec2(12.0, 4.0)),
        2,
        MINT.lerp_to_gamma(CYAN, 0.35),
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_dock_tile(
    ui: &Ui,
    hover_id: Id,
    index: usize,
    slide: f32,
    rect: Rect,
    hovered: bool,
    highlighted: bool,
    texture: Option<&TextureHandle>,
    fallback: Icon,
) -> bool {
    let hover_t = ui.ctx().animate_bool_responsive(hover_id, hovered);
    let (_, _, enter_alpha) = item_motion(slide, index);
    if enter_alpha <= 0.01 {
        return hover_t > 0.0 && hover_t < 1.0;
    }
    let (enter_x, enter_scale, _) = item_motion(slide, index);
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
    paint_app_icon(ui, texture, icon_center, icon_size, enter_alpha, fallback);
    hover_t > 0.0 && hover_t < 1.0
}

fn paint_app_icon(
    ui: &Ui,
    texture: Option<&TextureHandle>,
    icon_center: Pos2,
    icon_size: f32,
    alpha: f32,
    fallback: Icon,
) {
    let painter = ui.painter();
    let tint = Color32::from_white_alpha((255.0 * alpha).round() as u8);
    if let Some(texture) = texture {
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
            MUTED.gamma_multiply(alpha),
        );
    }
}

fn row_height(target: &Target) -> f32 {
    match target {
        Target::Separator => SEPARATOR_HEIGHT,
        _ => APP_HEIGHT,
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
    ui.painter().rect(
        rect,
        11,
        fill,
        Stroke::new(1.0_f32, stroke_color),
        StrokeKind::Inside,
    );

    let badge = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(24.0, 24.0));
    ui.painter().rect_filled(
        badge,
        8,
        accent.gamma_multiply(if destructive {
            0.14
        } else {
            0.12 + 0.08 * hover_t
        }),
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
    ui.painter().rect(
        rect,
        10,
        fill,
        Stroke::new(1.0_f32, stroke),
        StrokeKind::Inside,
    );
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
    fn default_apps_use_the_same_click_and_management_as_other_apps() {
        let mut dock = Dock::default();
        let database =
            std::env::temp_dir().join(format!("aurix-default-dock-{}.db", std::process::id()));
        let mut catalog = Catalog::for_test(database.clone());
        let this_pc = catalog.items()[0].id;
        let cmd = catalog.items()[1].id;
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
                    action =
                        dock.draw(ctx, catalog, 1.0, true, true, platform::AppDrops::default());
                },
            );
            action
        };

        run(&mut dock, &mut catalog, vec![]);
        let this_pc_rect = ctx
            .read_response(Id::new(("pinned-app", this_pc)))
            .unwrap()
            .rect;
        let cmd_rect = ctx
            .read_response(Id::new(("pinned-app", cmd)))
            .unwrap()
            .rect;
        assert!(this_pc_rect.bottom() < cmd_rect.top());

        let click_at = |dock: &mut Dock, catalog: &mut Catalog, pos, button| {
            run(
                dock,
                catalog,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button,
                        pressed: true,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            run(
                dock,
                catalog,
                vec![Event::PointerButton {
                    pos,
                    button,
                    pressed: false,
                    modifiers: Modifiers::NONE,
                }],
            )
        };

        assert!(matches!(
            click_at(&mut dock, &mut catalog, this_pc_rect.center(), PointerButton::Primary),
            Some(Action::OpenApp(id)) if id == this_pc
        ));
        assert!(matches!(
            click_at(&mut dock, &mut catalog, cmd_rect.center(), PointerButton::Primary),
            Some(Action::OpenApp(id)) if id == cmd
        ));
        let separator = catalog.items()[2].id;
        let separator_rect = ctx
            .read_response(Id::new(("dock-separator", separator)))
            .unwrap()
            .rect;
        click_at(
            &mut dock,
            &mut catalog,
            cmd_rect.center(),
            PointerButton::Secondary,
        );
        assert!(matches!(dock.panel, Some(Panel::Manage(id)) if id == cmd));
        click_at(
            &mut dock,
            &mut catalog,
            separator_rect.center(),
            PointerButton::Secondary,
        );
        assert!(matches!(
            dock.panel,
            Some(Panel::Separator(SeparatorPanel::Remove(id))) if id == separator
        ));

        // Right-clicking in the gap between This PC and CMD targets boundary 1 (between them).
        let between_apps = pos2(38.0, (this_pc_rect.bottom() + cmd_rect.top()) * 0.5);
        click_at(&mut dock, &mut catalog, between_apps, PointerButton::Secondary);
        assert!(matches!(
            dock.panel,
            Some(Panel::Separator(SeparatorPanel::InsertAt(1)))
        ));

        // Primary-clicking elsewhere closes the separator menu.
        click_at(&mut dock, &mut catalog, pos2(38.0, 380.0), PointerButton::Primary);
        assert!(!dock.has_panel());

        // Right-clicking below all items targets the end of the list.
        click_at(
            &mut dock,
            &mut catalog,
            pos2(38.0, 380.0),
            PointerButton::Secondary,
        );
        assert!(matches!(
            dock.panel,
            Some(Panel::Separator(SeparatorPanel::InsertAt(3)))
        ));

        // Dragging the separator moves it between This PC and CMD.
        let drag_start = separator_rect.center();
        let drag_end = pos2(drag_start.x, this_pc_rect.bottom() + 1.0);
        run(
            &mut dock,
            &mut catalog,
            vec![
                Event::PointerMoved(drag_start),
                Event::PointerButton {
                    pos: drag_start,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        run(
            &mut dock,
            &mut catalog,
            vec![Event::PointerMoved(drag_end)],
        );
        run(
            &mut dock,
            &mut catalog,
            vec![Event::PointerButton {
                pos: drag_end,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert_eq!(
            catalog
                .items()
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>(),
            vec![this_pc, separator, cmd]
        );

        assert!(dock.remove_app(&mut catalog, cmd));
        assert!(Catalog::for_test(database.clone()).get(cmd).is_none());
        std::fs::remove_file(database).unwrap();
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

    #[test]
    fn fixed_app_opens_settings_and_remains_non_removable() {
        let mut dock = Dock::default();
        let database = std::env::temp_dir()
            .join(format!("aurix-fixed-dock-app-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&database);
        let mut catalog = Catalog::for_test(database.clone());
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
                    action =
                        dock.draw(ctx, catalog, 1.0, true, true, platform::AppDrops::default());
                },
            );
            action
        };

        let base_height = dock.height(&catalog);
        assert!(base_height > LIST_PADDING * 2.0 + APP_HEIGHT * 2.0 + SEPARATOR_HEIGHT);

        run(&mut dock, &mut catalog, vec![]);
        let fixed_rect = ctx
            .read_response(Id::new(FIXED_APP_ID))
            .expect("fixed dock app should be rendered")
            .rect;
        let fixed_pos = fixed_rect.center();

        // Primary click requests the shared settings window.
        run(
            &mut dock,
            &mut catalog,
            vec![
                Event::PointerMoved(fixed_pos),
                Event::PointerButton {
                    pos: fixed_pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let click_action = run(
            &mut dock,
            &mut catalog,
            vec![Event::PointerButton {
                pos: fixed_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(matches!(click_action, Some(Action::OpenSettings)));
        assert!(!dock.has_panel());

        // Secondary click must not open a remove/manage menu.
        run(
            &mut dock,
            &mut catalog,
            vec![Event::PointerButton {
                pos: fixed_pos,
                button: PointerButton::Secondary,
                pressed: true,
                modifiers: Modifiers::NONE,
            }],
        );
        run(
            &mut dock,
            &mut catalog,
            vec![Event::PointerButton {
                pos: fixed_pos,
                button: PointerButton::Secondary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(!dock.has_panel());
        assert!(dock.fixed_app_icon.is_some());
        std::fs::remove_file(database).unwrap();
    }
}
