use std::{collections::HashMap, path::PathBuf};

use eframe::egui::{
    self, Align, Color32, Context, Id, PointerButton, Pos2, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, TextureHandle, Ui, ViewportBuilder, ViewportId, pos2, vec2,
};

use crate::{
    Edge,
    catalog::{App, AppId, Catalog},
    platform,
};

use super::widgets::{Icon, edge_surface, icon};
use super::{Action, CORAL, ISLAND_HOVER, MINT, MUTED, RIM_SOFT, child_window_keys};

#[derive(Default)]
pub struct Dock {
    icons: HashMap<AppId, CachedIcon>,
    locate: Option<AppId>,
    highlighted: Option<AppId>,
    dragging: Option<AppId>,
    panel: Option<Panel>,
}

struct CachedIcon {
    pixels: [u32; 2],
    textures: Option<[TextureHandle; 2]>,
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
    pub fn set_notice(&mut self, title: impl Into<String>, detail: impl Into<String>) {
        self.panel = Some(Panel::Notice {
            title: title.into(),
            detail: detail.into(),
            failed_app: None,
        });
    }

    pub fn launch(&mut self, catalog: &Catalog, id: AppId) -> bool {
        if let Some(app) = catalog.get(id) {
            let result = platform::launch_app(&app.path);
            match result {
                Ok(outcome) => {
                    let message = match outcome {
                        platform::LaunchOutcome::ExplorerAccepted => "Explorer 已接受启动请求",
                        platform::LaunchOutcome::ShellAccepted => "Windows Shell 已接受启动请求",
                    };
                    eprintln!("[启动] {}：{message}", app.path.display());
                    self.panel = None;
                    return true;
                }
                Err(error) => {
                    let mut detail = format!(
                        "目标：{}\n阶段：{}\n错误：{}",
                        app.path.display(),
                        error.stage,
                        error.source,
                    );
                    if let Some(explorer_error) = error.explorer_error {
                        detail.push_str(&format!("\nExplorer 委托错误：{explorer_error}"));
                    }
                    eprintln!("[启动失败]\n{detail}");
                    self.panel = Some(Panel::Notice {
                        title: format!("无法打开 {}", app.name),
                        detail,
                        failed_app: Some(id),
                    });
                    self.locate = Some(id);
                }
            }
        }
        false
    }

    pub fn draw(
        &mut self,
        ctx: &Context,
        catalog: &mut Catalog,
        enabled: bool,
        alpha: bool,
        mut drops: platform::AppDrops,
    ) -> Option<Action> {
        edge_surface(ctx, Edge::Left, alpha, |ui, bounds| {
            let mut action = child_window_keys(ctx);
            if !enabled {
                self.dragging = None;
                return action;
            }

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
            let list_bounds =
                Rect::from_min_max(bounds.min + vec2(10.0, 22.0), bounds.max - vec2(10.0, 64.0));
            let remove_area = Rect::from_center_size(
                pos2(bounds.center().x, bounds.bottom() - 32.0),
                vec2(50.0, 44.0),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(list_bounds), |ui| {
                ui.set_clip_rect(list_bounds);
                self.draw_list(ui, catalog, remove_area, &mut action);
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

    fn draw_list(
        &mut self,
        ui: &mut Ui,
        catalog: &mut Catalog,
        remove_area: Rect,
        action: &mut Option<Action>,
    ) {
        let mut rows = Vec::new();
        let mut released_at = None;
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
                for app in catalog.apps() {
                    let (slot, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 49.0), Sense::hover());
                    let row = Rect::from_center_size(
                        slot.center(),
                        vec2(50.0_f32.min(slot.width()), 45.0),
                    );
                    rows.push(row);
                    let response = ui.interact(
                        row,
                        Id::new(("pinned-app", app.id)),
                        Sense::click_and_drag(),
                    );
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &app.name)
                    });
                    if response.drag_started_by(PointerButton::Primary) {
                        self.dragging = Some(app.id);
                        self.highlighted = None;
                    }
                    if response.drag_stopped_by(PointerButton::Primary)
                        && self.dragging == Some(app.id)
                    {
                        released_at = response.interact_pointer_pos();
                    }
                    if self.locate == Some(app.id) {
                        response.scroll_to_me(Some(Align::Center));
                        self.locate = None;
                    }
                    if ui.is_rect_visible(row) {
                        self.paint_app(ui, app, row, response.hovered());
                    }
                    if response.clicked() {
                        self.highlighted = None;
                        *action = Some(Action::OpenApp(app.id));
                    } else if response.secondary_clicked() {
                        self.highlighted = None;
                        self.panel = Some(Panel::Manage(app.id));
                    }
                    response.on_hover_cursor(egui::CursorIcon::PointingHand);
                }
            });

        let Some(id) = self.dragging else { return };
        let pointer = released_at.or_else(|| ui.ctx().pointer_hover_pos());
        let removing = pointer.is_some_and(|pos| remove_area.contains(pos));
        let painter = ui.ctx().layer_painter(ui.layer_id());
        painter.rect(
            remove_area,
            14,
            CORAL.gamma_multiply(if removing { 0.25 } else { 0.09 }),
            Stroke::new(
                1.0_f32,
                CORAL.gamma_multiply(if removing { 1.0 } else { 0.45 }),
            ),
            StrokeKind::Inside,
        );
        icon(&painter, Icon::Close, remove_area.center(), 17.0, CORAL);
        let Some(pos) = pointer else {
            if !ui.input(|input| input.pointer.primary_down()) {
                self.dragging = None;
            }
            return;
        };
        let in_list = list.inner_rect.contains(pos);
        let boundary = rows.partition_point(|row| row.center().y < pos.y);
        if in_list {
            let line = rows
                .get(boundary)
                .map(Rect::top)
                .or_else(|| rows.last().map(Rect::bottom));
            if let Some(y) = line {
                painter.hline(
                    list.inner_rect.x_range(),
                    y.clamp(list.inner_rect.top(), list.inner_rect.bottom()),
                    Stroke::new(2.0_f32, MINT),
                );
            }
        }
        if released_at.is_some() {
            if removing {
                self.remove(catalog, id);
            } else if in_list && let Err(error) = catalog.reorder(id, boundary) {
                self.set_notice("无法调整应用顺序", error.to_string());
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
        }
        if released_at.is_some() || !ui.input(|input| input.pointer.primary_down()) {
            self.dragging = None;
        }
    }

    fn paint_app(&mut self, ui: &Ui, app: &App, rect: Rect, hovered: bool) {
        let painter = ui.painter();
        let center = rect.center();
        if hovered || self.highlighted == Some(app.id) {
            painter.rect(
                rect,
                14,
                ISLAND_HOVER,
                Stroke::new(
                    1.0_f32,
                    if self.highlighted == Some(app.id) {
                        MINT
                    } else {
                        RIM_SOFT
                    },
                ),
                StrokeKind::Inside,
            );
        }
        const ICON_SIZE: f32 = 30.0;
        const HOVER_SIZE: f32 = 34.0;
        let scale = ui.ctx().pixels_per_point();
        let pixels =
            [ICON_SIZE, HOVER_SIZE].map(|size| (size * scale).round().clamp(1.0, 256.0) as u32);
        if self
            .icons
            .get(&app.id)
            .is_none_or(|icon| icon.pixels != pixels)
        {
            let textures = platform::app_icon(&app.path).map(|source| {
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
                pixels.map(|size| {
                    let resized = image::imageops::resize(
                        &bitmap,
                        size,
                        size,
                        image::imageops::FilterType::Lanczos3,
                    );
                    let side = size as usize;
                    ui.ctx().load_texture(
                        format!("pinned-app-icon-{}-{size}", app.id),
                        egui::ColorImage::from_rgba_premultiplied([side, side], resized.as_raw()),
                        egui::TextureOptions::LINEAR,
                    )
                })
            });
            self.icons.insert(app.id, CachedIcon { pixels, textures });
        }
        if let Some(textures) = self
            .icons
            .get(&app.id)
            .and_then(|icon| icon.textures.as_ref())
        {
            let index = usize::from(hovered);
            let texture = &textures[index];
            let size = pixels[index] as f32 / scale;
            let corner = (center - vec2(size, size) / 2.0).to_vec2();
            let corner = (corner * scale).round() / scale;
            let image = Rect::from_min_size(corner.to_pos2(), vec2(size, size));
            painter.image(
                texture.id(),
                image,
                Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            icon(painter, Icon::Terminal, center, 25.0, MUTED);
        }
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
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("xl-tools-dock-management"),
            ViewportBuilder::default()
                .with_title("XL Tools · 应用")
                .with_inner_size(vec2(330.0, 220.0))
                .with_position(position)
                .with_always_on_top()
                .with_taskbar(false),
            |ctx, _| {
                if ctx.input_mut(|input| {
                    input.viewport().close_requested()
                        || input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                }) {
                    keep_open = false;
                    ctx.request_repaint_of(ViewportId::ROOT);
                    return;
                }
                egui::CentralPanel::default().show(ctx, |ui| match &mut panel {
                    Panel::Manage(id) => {
                        if let Some(app) = catalog.get(*id) {
                            ui.heading(&app.name);
                            ui.label(app.path.display().to_string());
                            ui.separator();
                            if ui.button("重命名或修改路径").clicked() {
                                self.panel = Self::edit(catalog, *id);
                                keep_open = false;
                            }
                            if ui.button("打开所在位置").clicked() {
                                if let Some(parent) = app.path.parent()
                                    && let Err(error) = platform::open_path(parent)
                                {
                                    self.set_notice("无法打开所在位置", error.to_string());
                                }
                                keep_open = false;
                            }
                            if ui.button("取消固定").clicked() {
                                self.remove(catalog, *id);
                                keep_open = false;
                            }
                        }
                    }
                    Panel::Edit(edit) => {
                        ui.label("显示名称");
                        ui.add(
                            egui::TextEdit::singleline(&mut edit.name).desired_width(f32::INFINITY),
                        );
                        ui.label("应用路径");
                        ui.add(
                            egui::TextEdit::singleline(&mut edit.path).desired_width(f32::INFINITY),
                        );
                        ui.horizontal(|ui| {
                            if ui.button("保存").clicked() {
                                let path = PathBuf::from(edit.path.trim().trim_matches('"'));
                                match catalog.edit(edit.id, &edit.name, path) {
                                    Ok(()) => {
                                        self.icons.remove(&edit.id);
                                        self.locate = Some(edit.id);
                                        keep_open = false;
                                    }
                                    Err(error) => edit.error = error.to_string(),
                                }
                            }
                            if ui.button("取消").clicked() {
                                keep_open = false;
                            }
                        });
                        if !edit.error.is_empty() {
                            ui.colored_label(CORAL, &edit.error);
                        }
                    }
                    Panel::Notice {
                        title,
                        detail,
                        failed_app,
                    } => {
                        ui.heading(title.as_str());
                        if let Some(id) = *failed_app {
                            ui.horizontal(|ui| {
                                if ui.button("重试").clicked() {
                                    action = Some(Action::OpenApp(id));
                                    keep_open = false;
                                }
                                if ui.button("修改路径").clicked() {
                                    self.panel = Self::edit(catalog, id);
                                    keep_open = false;
                                }
                            });
                        }
                        ScrollArea::vertical().show(ui, |ui| {
                            ui.label(detail.as_str());
                        });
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
