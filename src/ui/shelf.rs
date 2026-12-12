use std::path::PathBuf;

use eframe::egui::{
    self, Align, Align2, Color32, Context, CornerRadius, FontId, Id, Key, Modifiers,
    PointerButton, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind, Ui, ViewportBuilder,
    ViewportId, pos2, vec2,
};

use crate::{
    Edge,
    platform::{self, AppDrops},
    shelf::{Shelf as ShelfCatalog, ShelfItem, ShelfItemId, ShelfItemKind},
};

use super::{
    Action, AMBER, CORAL, CYAN, ISLAND_BG, ISLAND_FIELD, ISLAND_HOVER, ISLAND_SURFACE, MINT,
    MUTED, RIM, RIM_SOFT, TEXT, VIOLET, child_window_keys,
    dock::reorder_shift_slots,
    widgets::{Icon, edge_surface, icon, kind_badge, label},
};

mod path_status;
mod tools;
use path_status::PathStatus;

const PANEL_TITLE: &str = "AURIX · 功能面板";
const PANEL_RADIUS: u8 = 18;
const FILE_ROW_HEIGHT: f32 = 40.0;
const FOLDER_CARD_WIDTH: f32 = 86.0;
const FOLDER_CARD_HEIGHT: f32 = 68.0;

pub struct Shelf {
    pub tools: tools::Tools,
    pub drag: Option<PathBuf>,
    pub file_rows: Vec<Rect>,
    pub folder_rows: Vec<Rect>,
    pub insert: Option<(bool, usize)>,
    path_status: PathStatus,
    locate: Option<ShelfItemId>,
    highlighted: Option<ShelfItemId>,
    dragging: Option<ShelfItemId>,
    folder_scroll_offset: f32,
    panel: Option<Panel>,
    panel_offset_y: f32,
    panel_window: platform::SideWindow,
}

impl Default for Shelf {
    fn default() -> Self {
        Self {
            tools: Default::default(),
            drag: None,
            file_rows: vec![],
            folder_rows: vec![],
            insert: None,
            path_status: PathStatus::default(),
            locate: None,
            highlighted: None,
            dragging: None,
            folder_scroll_offset: 0.0,
            panel: None,
            panel_offset_y: 0.0,
            panel_window: platform::SideWindow::floating(PANEL_TITLE, PANEL_RADIUS),
        }
    }
}

pub enum Panel {
    Manage(ShelfItemId),
    Edit(ShelfEdit),
    Notice {
        title: String,
        detail: String,
        failed_item: Option<ShelfItemId>,
    },
}

pub struct ShelfEdit {
    pub id: ShelfItemId,
    pub name: String,
    pub path: String,
    pub error: String,
}

fn file_kind_info(file: &ShelfItem, missing: bool) -> (Icon, Color32, &'static str) {
    if missing {
        (Icon::Document, CORAL, "失效")
    } else {
        let ext = file
            .path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "md" => (Icon::Document, AMBER, "MD"),
            "rs" | "py" | "js" | "ts" | "c" | "cpp" | "go" | "json" | "toml" => {
                (Icon::Code, VIOLET, "CODE")
            }
            "pdf" => (Icon::Document, CYAN, "PDF"),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" => {
                (Icon::Computer, MINT, "IMG")
            }
            "txt" | "doc" | "docx" => (Icon::Document, AMBER, "DOC"),
            _ => (Icon::Document, CYAN, "FILE"),
        }
    }
}

impl Shelf {
    #[cfg(test)]
    pub fn has_panel(&self) -> bool {
        self.panel.is_some()
    }

    pub fn set_notice(&mut self, title: impl Into<String>, detail: impl Into<String>) {
        self.panel_offset_y = 0.0;
        self.panel = Some(Panel::Notice {
            title: title.into(),
            detail: detail.into(),
            failed_item: None,
        });
    }

    pub fn set_failure(
        &mut self,
        id: ShelfItemId,
        title: impl Into<String>,
        detail: impl Into<String>,
    ) {
        self.panel_offset_y = 0.0;
        self.panel = Some(Panel::Notice {
            title: title.into(),
            detail: detail.into(),
            failed_item: Some(id),
        });
    }

    pub fn launch(&mut self, catalog: &ShelfCatalog, id: ShelfItemId) -> bool {
        if let Some(item) = catalog.get(id) {
            if !item.exists() {
                let detail = format!("目标文件或文件夹不存在：\n{}", item.path.display());
                self.set_failure(id, format!("无法打开 {}", item.name), detail);
                self.locate = Some(id);
                return false;
            }
            match platform::launch_app(&item.path) {
                Ok(_) => {
                    self.panel = None;
                    true
                }
                Err(error) => {
                    let mut detail = format!(
                        "目标：{}\n阶段：{}\n错误：{}",
                        item.path.display(),
                        error.stage,
                        error.source,
                    );
                    if let Some(explorer_error) = error.explorer_error {
                        detail.push_str(&format!("\nExplorer 委托错误：{explorer_error}"));
                    }
                    self.set_failure(id, format!("无法打开 {}", item.name), detail);
                    self.locate = Some(id);
                    false
                }
            }
        } else {
            false
        }
    }

    pub fn import(
        &mut self,
        catalog: &mut ShelfCatalog,
        paths: Vec<PathBuf>,
        unsupported: usize,
    ) {
        match catalog.import(paths) {
            Ok(mut report) => {
                self.locate = report.last_existing;
                self.highlighted = report.last_existing;
                let failures = report.rejected.len() + unsupported;
                if unsupported != 0 {
                    report
                        .rejected
                        .push(format!("{unsupported} 项没有可固定的文件或文件夹路径"));
                }
                if failures != 0 || report.duplicates != 0 {
                    self.set_notice(
                        format!(
                            "已添加 {} 项，已有 {} 项，{} 项无法添加",
                            report.added, report.duplicates, failures
                        ),
                        report.rejected.join("\n"),
                    );
                }
            }
            Err(error) => self.set_notice("无法保存拖入的资料", error.to_string()),
        }
    }

    pub fn remove(&mut self, catalog: &mut ShelfCatalog, id: ShelfItemId) {
        match catalog.remove(id) {
            Ok(()) => {
                self.panel = None;
            }
            Err(error) => self.set_notice("无法取消固定", error.to_string()),
        }
    }

    fn edit(catalog: &ShelfCatalog, id: ShelfItemId) -> Option<Panel> {
        catalog.get(id).map(|item| {
            Panel::Edit(ShelfEdit {
                id,
                name: item.name.clone(),
                path: item.path.display().to_string(),
                error: String::new(),
            })
        })
    }

    pub fn cancel_drag(&mut self) {
        self.dragging = None;
        self.drag = None;
        self.tools.cancel();
    }
    pub fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    pub fn draw(
        &mut self,
        ctx: &Context,
        catalog: &mut ShelfCatalog,
        enabled: bool,
        _reduce_motion: bool,
        alpha: bool,
        mut drops: AppDrops,
    ) -> Option<Action> {
        edge_surface(ctx, Edge::Right, alpha, |ui, bounds| {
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
                        bounds.shrink(4.0),
                        20,
                        Stroke::new(2.0_f32, MINT),
                        StrokeKind::Inside,
                    );
                }
            }

            self.path_status.refresh(ctx, catalog.items(), enabled);
            let tools_bottom = self.tools.draw(ui, bounds, enabled, &mut action);
            self.draw_contents(ui, catalog, enabled, bounds, tools_bottom, &mut action);
            action
        })
    }

    fn draw_contents(
        &mut self,
        ui: &mut Ui,
        catalog: &mut ShelfCatalog,
        enabled: bool,
        bounds: Rect,
        tools_bottom: f32,
        action: &mut Option<Action>,
    ) {
        let painter = ui.painter().clone();

        let is_dragging = self.dragging.is_some();
        let bottom_reserve = if is_dragging { 48.0 } else { 12.0 };
        let drag_pointer = if enabled {
            self.dragging.and(ui.ctx().pointer_hover_pos())
        } else {
            None
        };
        let mut released_at = None;
        let mut drop_on_folders = None;
        let mut drop_on_files = None;

        self.file_rows.clear();
        self.folder_rows.clear();
        let folders = catalog.folders();
        let files = catalog.files();

        let folder_header_y = tools_bottom + 14.0;
        label(
            &painter,
            pos2(bounds.left() + 18.0, folder_header_y),
            Align2::LEFT_CENTER,
            "常用文件夹 · FOLDERS",
            11.5,
            MUTED,
        );
        let folder_count_str = folders.len().to_string();
        let folder_count_pill = Rect::from_min_size(
            pos2(bounds.right() - 42.0, folder_header_y - 9.0),
            vec2(26.0, 18.0),
        );
        painter.rect(
            folder_count_pill,
            9,
            ISLAND_SURFACE,
            Stroke::new(1.0_f32, RIM_SOFT),
            StrokeKind::Inside,
        );
        label(
            &painter,
            folder_count_pill.center(),
            Align2::CENTER_CENTER,
            &folder_count_str,
            10.5,
            MUTED,
        );

        let folders_rect = Rect::from_min_size(
            pos2(bounds.left() + 14.0, folder_header_y + 12.0),
            vec2(bounds.width() - 28.0, FOLDER_CARD_HEIGHT + 4.0),
        );

        // Hover over folder area enables horizontal mouse wheel scrolling
        let pointer = ui.ctx().pointer_hover_pos();
        let hovering_folders = enabled && pointer.is_some_and(|pos| folders_rect.contains(pos));
        if hovering_folders {
            let wheel_delta = ui.input(|i| {
                if i.raw_scroll_delta.y != 0.0 {
                    i.raw_scroll_delta.y
                } else {
                    i.smooth_scroll_delta.y
                }
            });
            if wheel_delta != 0.0 {
                // wheel_delta < 0 (roll down towards user) -> scroll right (+offset)
                // wheel_delta > 0 (roll up away from user) -> scroll left (-offset)
                self.folder_scroll_offset = (self.folder_scroll_offset - wheel_delta).max(0.0);
                ui.ctx().request_repaint();
            }
            ui.input_mut(|i| {
                i.raw_scroll_delta.y = 0.0;
                i.smooth_scroll_delta.y = 0.0;
            });
        }

        let folders_ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(folders_rect));
        let folders_scroll_output = ScrollArea::horizontal()
            .id_salt("shelf-folders-scroll")
            .auto_shrink([false, false])
            .horizontal_scroll_offset(self.folder_scroll_offset)
            .show(folders_ui, |ui| {
                if folders.is_empty() {
                    let hint_rect = Rect::from_min_size(
                        folders_rect.min,
                        vec2(folders_rect.width(), FOLDER_CARD_HEIGHT),
                    );
                    ui.painter().rect(
                        hint_rect,
                        12,
                        ISLAND_FIELD.gamma_multiply(0.5),
                        Stroke::new(1.0_f32, RIM_SOFT),
                        StrokeKind::Inside,
                    );
                    icon(ui.painter(), Icon::Folder, pos2(hint_rect.center().x, hint_rect.top() + 24.0), 18.0, CYAN.gamma_multiply(0.6));
                    label(
                        ui.painter(),
                        pos2(hint_rect.center().x, hint_rect.top() + 46.0),
                        Align2::CENTER_CENTER,
                        "拖入文件夹横排固定",
                        11.0,
                        MUTED,
                    );
                    return;
                }

                let first_left = ui.cursor().left();
                let count = folders.len();
                let dragged_folder_idx = self.dragging.and_then(|drag_id| {
                    folders.iter().position(|item| item.id == drag_id)
                });
                let preview_folder_destination = dragged_folder_idx.zip(drag_pointer).and_then(|(from, pos)| {
                    if !folders_rect.contains(pos) {
                        return None;
                    }
                    let boundary = (0..count)
                        .take_while(|&i| {
                            first_left + i as f32 * (FOLDER_CARD_WIDTH + 8.0) + (FOLDER_CARD_WIDTH + 8.0) * 0.5 < pos.x
                        })
                        .count();
                    Some(boundary - usize::from(boundary > from))
                });

                if let Some(destination) = preview_folder_destination {
                    let gap_center = pos2(
                        first_left + destination as f32 * (FOLDER_CARD_WIDTH + 8.0) + FOLDER_CARD_WIDTH * 0.5,
                        folders_rect.center().y,
                    );
                    let gap_rect = Rect::from_center_size(
                        gap_center,
                        vec2(FOLDER_CARD_WIDTH, FOLDER_CARD_HEIGHT),
                    );
                    ui.painter().rect(
                        gap_rect,
                        13,
                        CYAN.gamma_multiply(0.08),
                        Stroke::new(1.2_f32, CYAN.gamma_multiply(0.55)),
                        StrokeKind::Inside,
                    );
                }

                let mut folder_slots = Vec::new();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
                    for (folder_index, folder) in folders.iter().enumerate() {
                        let (slot, _) = ui.allocate_exact_size(
                            vec2(FOLDER_CARD_WIDTH, FOLDER_CARD_HEIGHT),
                            Sense::hover(),
                        );
                        let card_rect = slot;
                        folder_slots.push(card_rect);
                        self.folder_rows.push(card_rect);

                        let response = ui.interact(
                            card_rect,
                            Id::new(("shelf-folder", folder.id)),
                            if enabled {
                                Sense::click_and_drag()
                            } else {
                                Sense::hover()
                            },
                        );

                        if enabled && response.drag_started_by(PointerButton::Primary) {
                            self.dragging = Some(folder.id);
                            self.highlighted = None;
                        }
                        if enabled
                            && response.drag_stopped_by(PointerButton::Primary)
                            && self.dragging == Some(folder.id)
                        {
                            released_at = response.interact_pointer_pos();
                        }
                        if self.locate == Some(folder.id) {
                            response.scroll_to_me(Some(Align::Center));
                            self.locate = None;
                        }

                        let target_slots = match (dragged_folder_idx, preview_folder_destination) {
                            (Some(from), Some(to)) => reorder_shift_slots(folder_index, from, to),
                            _ => 0.0,
                        };
                        let reorder_x = ui.ctx().animate_value_with_time(
                            Id::new(("shelf-folder-reorder-x", folder.id)),
                            target_slots * (FOLDER_CARD_WIDTH + 8.0),
                            0.14,
                        );
                        let visual_card = card_rect.translate(vec2(reorder_x, 0.0));

                        if self.dragging == Some(folder.id) {
                            if preview_folder_destination.is_none() && ui.is_rect_visible(card_rect) {
                                ui.painter().rect(
                                    card_rect,
                                    13,
                                    ISLAND_HOVER.gamma_multiply(0.35),
                                    Stroke::new(1.0_f32, RIM_SOFT),
                                    StrokeKind::Inside,
                                );
                            }
                        } else if ui.is_rect_visible(visual_card) {
                            let hovered = enabled && self.dragging.is_none() && response.hovered();
                            let highlighted = self.highlighted == Some(folder.id);
                            self.paint_folder_card(ui, folder, visual_card, hovered, highlighted);
                        }

                        if enabled && response.clicked() {
                            self.highlighted = None;
                            *action = Some(Action::OpenShelfItem(folder.id));
                        } else if enabled && response.secondary_clicked() {
                            self.highlighted = None;
                            self.panel_offset_y = (card_rect.top() - bounds.top() - 12.0)
                                .clamp(0.0, (bounds.height() - 260.0).max(0.0));
                            self.panel = Some(Panel::Manage(folder.id));
                        }
                        response.on_hover_cursor(egui::CursorIcon::PointingHand);
                    }
                });

                if let Some(pos) = drag_pointer.or(released_at) {
                    if ui.clip_rect().contains(pos) {
                        let boundary = folder_slots.partition_point(|slot| slot.center().x < pos.x);
                        drop_on_folders = Some(boundary);
                    }
                }
            });

        let current_scroll = egui::scroll_area::State::load(ui.ctx(), folders_scroll_output.id).unwrap_or_default();
        self.folder_scroll_offset = current_scroll.offset.x;

        let file_header_y = folders_rect.bottom() + 10.0;
        label(
            &painter,
            pos2(bounds.left() + 18.0, file_header_y),
            Align2::LEFT_CENTER,
            "常用文件 · FILES",
            11.5,
            MUTED,
        );
        let file_count_str = files.len().to_string();
        let file_count_pill = Rect::from_min_size(
            pos2(bounds.right() - 42.0, file_header_y - 9.0),
            vec2(26.0, 18.0),
        );
        painter.rect(
            file_count_pill,
            9,
            ISLAND_SURFACE,
            Stroke::new(1.0_f32, RIM_SOFT),
            StrokeKind::Inside,
        );
        label(
            &painter,
            file_count_pill.center(),
            Align2::CENTER_CENTER,
            &file_count_str,
            10.5,
            MUTED,
        );

        let files_rect = Rect::from_min_max(
            pos2(bounds.left() + 14.0, file_header_y + 14.0),
            pos2(bounds.right() - 14.0, bounds.bottom() - bottom_reserve),
        );

        let files_ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(files_rect));
        let files_scroll = ScrollArea::vertical()
            .id_salt("shelf-files-scroll")
            .auto_shrink([false, false])
            .show(files_ui, |ui| {
                if files.is_empty() {
                    let hint_rect = Rect::from_min_size(
                        files_rect.min,
                        vec2(files_rect.width(), 64.0),
                    );
                    ui.painter().rect(
                        hint_rect,
                        12,
                        ISLAND_FIELD.gamma_multiply(0.5),
                        Stroke::new(1.0_f32, RIM_SOFT),
                        StrokeKind::Inside,
                    );
                    icon(ui.painter(), Icon::Document, pos2(hint_rect.center().x, hint_rect.top() + 22.0), 18.0, MUTED);
                    label(
                        ui.painter(),
                        pos2(hint_rect.center().x, hint_rect.top() + 44.0),
                        Align2::CENTER_CENTER,
                        "拖入文件竖排固定",
                        11.0,
                        MUTED,
                    );
                    return;
                }

                let first_top = ui.cursor().top();
                let count = files.len();
                let dragged_idx = self.dragging.and_then(|drag_id| {
                    files.iter().position(|item| item.id == drag_id)
                });
                let preview_destination = dragged_idx.zip(drag_pointer).and_then(|(from, pos)| {
                    if !ui.clip_rect().contains(pos) {
                        return None;
                    }
                    let boundary = (0..count)
                        .take_while(|&i| {
                            first_top + i as f32 * FILE_ROW_HEIGHT + FILE_ROW_HEIGHT * 0.5 < pos.y
                        })
                        .count();
                    Some(boundary - usize::from(boundary > from))
                });

                if let Some(destination) = preview_destination {
                    let gap_center = pos2(
                        ui.clip_rect().center().x,
                        first_top + destination as f32 * FILE_ROW_HEIGHT + FILE_ROW_HEIGHT * 0.5,
                    );
                    let gap_rect = Rect::from_center_size(
                        gap_center,
                        vec2(ui.available_width(), FILE_ROW_HEIGHT - 4.0),
                    );
                    ui.painter().rect(
                        gap_rect,
                        11,
                        MINT.gamma_multiply(0.08),
                        Stroke::new(1.2_f32, MINT.gamma_multiply(0.55)),
                        StrokeKind::Inside,
                    );
                }

                let mut file_rows = Vec::new();
                for (file_index, file) in files.iter().enumerate() {
                    let (slot, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), FILE_ROW_HEIGHT),
                        Sense::hover(),
                    );
                    let row = Rect::from_center_size(
                        slot.center(),
                        vec2(slot.width(), FILE_ROW_HEIGHT - 4.0),
                    );
                    file_rows.push(row);
                    self.file_rows.push(row);

                    let response = ui.interact(
                        row,
                        Id::new(("shelf-file", file.id)),
                        if enabled {
                            Sense::click_and_drag()
                        } else {
                            Sense::hover()
                        },
                    );

                    if enabled && response.drag_started_by(PointerButton::Primary) {
                        self.dragging = Some(file.id);
                        self.drag = Some(file.path.clone());
                        self.highlighted = None;
                    }
                    if enabled
                        && response.drag_stopped_by(PointerButton::Primary)
                        && self.dragging == Some(file.id)
                    {
                        released_at = response.interact_pointer_pos();
                    }
                    if self.locate == Some(file.id) {
                        response.scroll_to_me(Some(Align::Center));
                        self.locate = None;
                    }

                    let target_slots = match (dragged_idx, preview_destination) {
                        (Some(from), Some(to)) => reorder_shift_slots(file_index, from, to),
                        _ => 0.0,
                    };
                    let reorder_y = ui.ctx().animate_value_with_time(
                        Id::new(("shelf-file-reorder-y", file.id)),
                        target_slots * FILE_ROW_HEIGHT,
                        0.14,
                    );
                    let visual_row = row.translate(vec2(0.0, reorder_y));

                    if self.dragging == Some(file.id) {
                        if preview_destination.is_none() && ui.is_rect_visible(row) {
                            ui.painter().rect(
                                row,
                                11,
                                ISLAND_HOVER.gamma_multiply(0.35),
                                Stroke::new(1.0_f32, RIM_SOFT),
                                StrokeKind::Inside,
                            );
                        }
                    } else if ui.is_rect_visible(visual_row) {
                        let hovered = enabled && self.dragging.is_none() && response.hovered();
                        let highlighted = self.highlighted == Some(file.id);
                        self.paint_file_row(ui, file, visual_row, hovered, highlighted);
                    }

                    if enabled && response.clicked() {
                        self.highlighted = None;
                        *action = Some(Action::OpenShelfItem(file.id));
                    } else if enabled && response.secondary_clicked() {
                        self.highlighted = None;
                        self.panel_offset_y = (row.top() - bounds.top() - 12.0)
                            .clamp(0.0, (bounds.height() - 260.0).max(0.0));
                        self.panel = Some(Panel::Manage(file.id));
                    }
                    response.on_hover_cursor(egui::CursorIcon::PointingHand);
                }

                if let Some(pos) = drag_pointer.or(released_at) {
                    if ui.clip_rect().contains(pos) {
                        let boundary = file_rows.partition_point(|row| row.center().y < pos.y);
                        drop_on_files = Some(boundary);
                    }
                }
            });

        if let Some((folder, i)) = self.insert {
            let stroke = Stroke::new(2_f32, MINT);
            if folder {
                let x = self
                    .folder_rows
                    .get(i)
                    .map(|r| r.left())
                    .or_else(|| self.folder_rows.last().map(|r| r.right()))
                    .unwrap_or(bounds.left() + 14.);
                painter.vline(x, folders_rect.y_range(), stroke);
            } else {
                let y = self
                    .file_rows
                    .get(i)
                    .map(|r| r.top())
                    .or_else(|| self.file_rows.last().map(|r| r.bottom()))
                    .unwrap_or(files_rect.top());
                painter.hline(files_rect.x_range(), y, stroke);
            }
        }
        // 4. Bottom Remove Area when Dragging
        let remove_rect = Rect::from_min_size(
            pos2(bounds.left() + 16.0, bounds.bottom() - 44.0),
            vec2(bounds.width() - 32.0, 34.0),
        );

        if is_dragging {
            let pointer = ui.ctx().pointer_hover_pos();
            let hovering_remove = pointer.is_some_and(|p| remove_rect.contains(p));
            let remove_bg = if hovering_remove {
                CORAL.gamma_multiply(0.20)
            } else {
                CORAL.gamma_multiply(0.08)
            };
            let remove_stroke = if hovering_remove {
                Stroke::new(1.4_f32, CORAL)
            } else {
                Stroke::new(1.0_f32, CORAL.gamma_multiply(0.40))
            };
            painter.rect(remove_rect, 10, remove_bg, remove_stroke, StrokeKind::Inside);
            label(
                &painter,
                remove_rect.center(),
                Align2::CENTER_CENTER,
                if hovering_remove { "✕ 松开取消固定" } else { "✕ 拖至此处取消固定" },
                11.5,
                CORAL,
            );
        }

        // 5. Handle drag release or preview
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

        if released_at.is_none() {
            // Paint floating dragged item with authentic shape and icon
            if let Some(item) = catalog.get(id) {
                let overlay = ui.ctx().layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    Id::new("shelf-drag-overlay"),
                ));

                match item.kind {
                    ShelfItemKind::Folder => {
                        let drag_center = pos2(
                            pos.x.clamp(bounds.left() + 45.0, bounds.right() - 45.0),
                            pos.y.clamp(bounds.top() + 35.0, bounds.bottom() - 35.0),
                        );
                        let card = Rect::from_center_size(
                            drag_center,
                            vec2(FOLDER_CARD_WIDTH, FOLDER_CARD_HEIGHT),
                        );
                        overlay.rect(
                            card,
                            13,
                            ISLAND_SURFACE.gamma_multiply(0.96),
                            Stroke::new(1.4_f32, CYAN),
                            StrokeKind::Inside,
                        );

                        let icon_box = Rect::from_center_size(
                            pos2(card.center().x, card.top() + 24.0),
                            vec2(28.0, 28.0),
                        );
                        overlay.rect_filled(icon_box, 8, CYAN.gamma_multiply(0.20));
                        icon(&overlay, Icon::Folder, icon_box.center(), 16.0, CYAN);

                        let text_rect = Rect::from_min_max(
                            pos2(card.left() + 4.0, card.top() + 44.0),
                            pos2(card.right() - 4.0, card.bottom() - 4.0),
                        );
                        let galley = overlay.layout_no_wrap(
                            item.name.clone(),
                            FontId::proportional(11.0),
                            TEXT,
                        );
                        let text_pos = Align2::CENTER_CENTER.align_size_within_rect(
                            galley.size(),
                            text_rect,
                        ).min;
                        overlay.with_clip_rect(text_rect).galley(text_pos, galley, TEXT);
                    }
                    ShelfItemKind::File => {
                        let drag_center = pos2(
                            pos.x.clamp(bounds.left() + 60.0, bounds.right() - 60.0),
                            pos.y.clamp(bounds.top() + 20.0, bounds.bottom() - 20.0),
                        );
                        let card = Rect::from_center_size(
                            drag_center,
                            vec2(bounds.width() - 40.0, FILE_ROW_HEIGHT),
                        );
                        overlay.rect(
                            card,
                            10,
                            ISLAND_SURFACE.gamma_multiply(0.96),
                            Stroke::new(1.4_f32, MINT),
                            StrokeKind::Inside,
                        );

                        let missing = self.path_status.is_missing(&item.path);
                        let (item_icon, item_color, badge_text) = file_kind_info(item, missing);
                        let tile_rect = Rect::from_center_size(
                            pos2(card.left() + 18.0, card.center().y),
                            vec2(22.0, 22.0),
                        );
                        overlay.rect_filled(tile_rect, 6, item_color.gamma_multiply(0.20));
                        icon(&overlay, item_icon, tile_rect.center(), 13.0, item_color);

                        kind_badge(
                            &overlay,
                            pos2(card.right() - 8.0, card.center().y),
                            badge_text,
                            item_color,
                        );

                        let text_left = card.left() + 34.0;
                        let text_width = (card.width() - 84.0).max(40.0);
                        let name_pos = pos2(text_left, card.center().y - 6.0);
                        let galley = overlay.layout_no_wrap(
                            item.name.clone(),
                            FontId::proportional(11.5),
                            TEXT,
                        );
                        let clip_rect = Rect::from_min_size(pos2(text_left, card.top()), vec2(text_width, FILE_ROW_HEIGHT));
                        overlay.with_clip_rect(clip_rect).galley(name_pos, galley, TEXT);
                    }
                }
            }
        } else {
            // Drop finished: check if dropped in remove zone, folders area, or files area
            if remove_rect.contains(pos) {
                self.remove(catalog, id);
            } else if let Some(boundary) = drop_on_folders.or_else(|| {
                folders_scroll_output.inner_rect.contains(pos).then_some(0)
            }) {
                if let Err(error) = catalog.reorder_kind(id, boundary) {
                    self.set_notice("无法调整文件夹顺序", error.to_string());
                }
            } else if let Some(boundary) = drop_on_files.or_else(|| {
                files_scroll.inner_rect.contains(pos).then_some(0)
            }) {
                if let Err(error) = catalog.reorder_kind(id, boundary) {
                    self.set_notice("无法调整文件顺序", error.to_string());
                }
            }
            ui.ctx().request_repaint_of(ViewportId::ROOT);
            self.dragging = None;
        }

        if !ui.input(|input| input.pointer.primary_down()) {
            self.dragging = None;
        }
    }

    fn paint_folder_card(
        &self,
        ui: &Ui,
        folder: &ShelfItem,
        rect: Rect,
        hovered: bool,
        highlighted: bool,
    ) {
        let hover_t = ui
            .ctx()
            .animate_bool_responsive(Id::new(("shelf-folder-hover", folder.id)), hovered);
        let painter = ui.painter();
        let exists = !self.path_status.is_missing(&folder.path);
        let accent = if exists { CYAN } else { CORAL };

        let bg = if hovered {
            ISLAND_HOVER
        } else {
            ISLAND_SURFACE
        };
        let stroke_color = if highlighted {
            MINT
        } else if !exists {
            CORAL.gamma_multiply(0.5)
        } else if hover_t > 0.01 {
            accent.gamma_multiply(0.40 * hover_t)
        } else {
            RIM_SOFT
        };

        painter.rect(rect, 13, bg, Stroke::new(1.0_f32, stroke_color), StrokeKind::Inside);

        // Folder Icon Tile on Top
        let icon_box = Rect::from_center_size(
            pos2(rect.center().x, rect.top() + 24.0),
            vec2(28.0, 28.0),
        );
        let icon_fill = if exists {
            accent.gamma_multiply(0.16)
        } else {
            CORAL.gamma_multiply(0.18)
        };
        painter.rect_filled(icon_box, 8, icon_fill);
        icon(
            painter,
            Icon::Folder,
            icon_box.center(),
            16.0,
            accent,
        );

        // Folder Name on Bottom
        let name_color = if exists { TEXT } else { CORAL };
        let text_rect = Rect::from_min_max(
            pos2(rect.left() + 4.0, rect.top() + 44.0),
            pos2(rect.right() - 4.0, rect.bottom() - 4.0),
        );
        let galley = painter.layout_no_wrap(
            folder.name.clone(),
            FontId::proportional(11.0),
            name_color,
        );
        painter.with_clip_rect(text_rect).galley(
            pos2(rect.center().x - galley.size().x * 0.5, rect.top() + 46.0),
            galley,
            name_color,
        );
    }

    fn paint_file_row(
        &self,
        ui: &Ui,
        file: &ShelfItem,
        rect: Rect,
        hovered: bool,
        highlighted: bool,
    ) {
        let hover_t = ui
            .ctx()
            .animate_bool_responsive(Id::new(("shelf-file-hover", file.id)), hovered);
        let painter = ui.painter();
        let exists = !self.path_status.is_missing(&file.path);

        let (item_icon, item_color, badge_text) = file_kind_info(file, !exists);

        // Row background
        let bg = if hovered {
            ISLAND_HOVER
        } else {
            ISLAND_SURFACE
        };
        let stroke_color = if highlighted {
            MINT
        } else if !exists {
            CORAL.gamma_multiply(0.4)
        } else if hover_t > 0.01 {
            item_color.gamma_multiply(0.35 * hover_t)
        } else {
            RIM_SOFT
        };
        painter.rect(rect, 10, bg, Stroke::new(1.0_f32, stroke_color), StrokeKind::Inside);

        // Icon tile on the left
        let tile_rect = Rect::from_center_size(
            pos2(rect.left() + 18.0, rect.center().y),
            vec2(22.0, 22.0),
        );
        let tile_fill = if exists {
            item_color.gamma_multiply(0.16)
        } else {
            CORAL.gamma_multiply(0.18)
        };
        painter.rect_filled(tile_rect, 6, tile_fill);
        icon(painter, item_icon, tile_rect.center(), 13.0, if exists { item_color } else { CORAL });

        // Badge on the right
        kind_badge(
            painter,
            pos2(rect.right() - 8.0, rect.center().y),
            badge_text,
            if exists { item_color } else { CORAL },
        );

        // Text in the middle
        let text_left = rect.left() + 34.0;
        let text_width = (rect.width() - 84.0).max(40.0);
        let title_color = if exists { TEXT } else { CORAL };
        let path_text = if exists {
            file.path.to_string_lossy()
        } else {
            std::borrow::Cow::Borrowed("目标不存在或已移动")
        };

        // Draw file name
        let name_pos = pos2(text_left, rect.center().y - 7.0);
        let galley = painter.layout_no_wrap(
            file.name.clone(),
            FontId::proportional(11.5),
            title_color,
        );
        let clip_rect = Rect::from_min_size(pos2(text_left, rect.top()), vec2(text_width, FILE_ROW_HEIGHT));
        painter.with_clip_rect(clip_rect).galley(name_pos, galley, title_color);

        // Draw path / subtitle
        let sub_pos = pos2(text_left, rect.center().y + 7.0);
        let sub_color = if exists { MUTED } else { CORAL.gamma_multiply(0.8) };
        let sub_galley = painter.layout_no_wrap(
            path_text.into_owned(),
            FontId::proportional(9.0),
            sub_color,
        );
        painter.with_clip_rect(clip_rect).galley(sub_pos, sub_galley, sub_color);
    }

    pub fn draw_panel(
        &mut self,
        ctx: &Context,
        catalog: &mut ShelfCatalog,
        shelf_position: Pos2,
        work_area: crate::platform::WorkArea,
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
            Panel::Manage(_) => vec2(280.0, 360.0),
            Panel::Edit(_) => vec2(320.0, 240.0),
            Panel::Notice { .. } => vec2(320.0, 220.0),
        };

        // Position panel immediately to the left of the shelf window
        let area = work_area.logical();
        let panel_pos = pos2(
            (shelf_position.x - panel_size.x - 8.0)
                .clamp(area.left(), (area.right() - panel_size.x).max(area.left())),
            (shelf_position.y + 12.0 + self.panel_offset_y)
                .clamp(area.top(), (area.bottom() - panel_size.y).max(area.top())),
        );

        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("aurix-shelf-management"),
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
                if ctx.input_mut(|input| {
                    input.viewport().close_requested()
                        || input.consume_key(Modifiers::NONE, Key::Escape)
                }) {
                    keep_open = false;
                    ctx.request_repaint_of(ViewportId::ROOT);
                    return;
                }

                draw_shelf_panel_shell(ctx, alpha, |ui| match &mut panel {
                    Panel::Manage(id) => {
                        let Some(item) = catalog.get(*id).cloned() else {
                            keep_open = false;
                            return;
                        };
                        // Header
                        ui.horizontal(|ui| {
                            let (badge, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                            ui.painter().rect(badge, 8, ISLAND_SURFACE, Stroke::new(1.0_f32, RIM_SOFT), StrokeKind::Inside);
                            let icon_type = match item.kind {
                                ShelfItemKind::Folder => Icon::Folder,
                                ShelfItemKind::File => Icon::Document,
                            };
                            icon(ui.painter(), icon_type, badge.center(), 16.0, CYAN);
                            ui.add_space(4.0);
                            ui.allocate_ui_with_layout(vec2(ui.available_width() - 30.0, 32.0), egui::Layout::top_down(Align::LEFT), |ui| {
                                ui.add(egui::Label::new(egui::RichText::new(&item.name).size(13.5).strong().color(TEXT)).truncate());
                                ui.add(egui::Label::new(egui::RichText::new(item.path.to_string_lossy()).size(10.0).color(MUTED)).truncate());
                            });
                        });
                        ui.add_space(8.0);

                        if item.kind == ShelfItemKind::File {
                            for op in crate::files::Op::BASIC
                                .into_iter()
                                .chain([crate::files::Op::Send])
                            {
                                if panel_btn(
                                    ui,
                                    op.title(),
                                    Icon::Document,
                                    CYAN,
                                    op.title(),
                                    false,
                                )
                                .clicked()
                                {
                                    action = Some(Action::File(item.path.clone(), op));
                                    keep_open = false;
                                }
                            }
                        }
                        // Rename & Edit path
                        if panel_btn(ui, "manage-edit", Icon::Terminal, AMBER, "重命名与修改路径", false).clicked() {
                            self.panel = Self::edit(catalog, item.id);
                        }
                        ui.add_space(4.0);

                        // Unpin
                        if panel_btn(ui, "manage-unpin", Icon::Close, CORAL, "取消固定", true).clicked() {
                            self.remove(catalog, item.id);
                            keep_open = false;
                        }
                    }

                    Panel::Edit(edit) => {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("编辑资料").size(14.0).strong().color(TEXT));
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("✕").clicked() {
                                    keep_open = false;
                                }
                            });
                        });
                        ui.add_space(6.0);

                        ui.label(egui::RichText::new("显示名称").size(11.0).color(MUTED));
                        ui.add(egui::TextEdit::singleline(&mut edit.name).desired_width(ui.available_width()));
                        ui.add_space(4.0);

                        ui.label(egui::RichText::new("目标完整路径").size(11.0).color(MUTED));
                        ui.add(egui::TextEdit::singleline(&mut edit.path).desired_width(ui.available_width()));
                        ui.add_space(4.0);

                        if !edit.error.is_empty() {
                            ui.label(egui::RichText::new(&edit.error).size(10.5).color(CORAL));
                            ui.add_space(4.0);
                        }

                        ui.horizontal(|ui| {
                            if ui.button(egui::RichText::new("保存").color(TEXT)).clicked() {
                                let path = PathBuf::from(edit.path.trim());
                                match catalog.edit(edit.id, &edit.name, path) {
                                    Ok(()) => {
                                        self.locate = Some(edit.id);
                                        keep_open = false;
                                    }
                                    Err(err) => edit.error = err.to_string(),
                                }
                            }
                            if ui.button("取消").clicked() {
                                keep_open = false;
                            }
                        });
                    }

                    Panel::Notice { title, detail, failed_item } => {
                        let is_err = failed_item.is_some();
                        let title_color = if is_err { CORAL } else { TEXT };
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new(&*title).size(13.5).strong().color(title_color));
                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("✕").clicked() {
                                    keep_open = false;
                                }
                            });
                        });
                        ui.add_space(6.0);

                        ScrollArea::vertical()
                            .max_height(90.0)
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(&*detail).size(11.0).color(MUTED));
                            });
                        ui.add_space(8.0);

                        ui.horizontal(|ui| {
                            if let Some(failed_id) = *failed_item {
                                if ui.button(egui::RichText::new("修改路径").color(CYAN)).clicked() {
                                    self.panel = Self::edit(catalog, failed_id);
                                }
                                if ui.button("重试").clicked() {
                                    if self.launch(catalog, failed_id) {
                                        keep_open = false;
                                        action = Some(Action::Hide);
                                    }
                                }
                                if ui.button(egui::RichText::new("取消固定").color(CORAL)).clicked() {
                                    self.remove(catalog, failed_id);
                                    keep_open = false;
                                }
                            } else if ui.button("关闭").clicked() {
                                keep_open = false;
                            }
                        });
                    }
                });
            },
        );

        if keep_open && self.panel.is_none() {
            self.panel = Some(panel);
        }
        action
    }
}

fn draw_shelf_panel_shell(ctx: &Context, alpha: bool, body: impl FnOnce(&mut Ui)) {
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
                    Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 30)),
                );
            }
            ui.scope_builder(
                egui::UiBuilder::new().max_rect(shell.shrink(12.0)),
                |ui| body(ui),
            );
        });
}

fn panel_btn(
    ui: &mut Ui,
    id_salt: &str,
    accent_icon: Icon,
    accent: Color32,
    text: &str,
    destructive: bool,
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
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
    ui.painter().rect(rect, 10, fill, Stroke::new(1.0_f32, stroke_color), StrokeKind::Inside);

    let icon_pos = pos2(rect.left() + 16.0, rect.center().y);
    icon(ui.painter(), accent_icon, icon_pos, 14.0, if destructive { CORAL } else { accent });

    label(
        ui.painter(),
        pos2(rect.left() + 34.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        12.0,
        if destructive { CORAL } else { TEXT },
    );
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use eframe::egui::Event;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let directory = std::env::temp_dir().join(format!("aurix-shelf-ui-test-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&directory);
            fs::create_dir_all(&directory).unwrap();
            Self(directory)
        }

        fn create_file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, b"test content").unwrap();
            path
        }

        fn create_dir(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(&path).unwrap();
            path
        }

        fn shelf(&self) -> ShelfCatalog {
            ShelfCatalog::for_test(self.0.join(crate::storage::DATABASE_FILE))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn shelf_draw_and_click_emits_open_shelf_item() {
        let fixture = Fixture::new("ui-click");
        let file = fixture.create_file("设计规范.md");
        let dir = fixture.create_dir("代码库");

        let mut catalog = fixture.shelf();
        catalog.import([dir.clone(), file.clone()]).unwrap();
        let folder_id = catalog.folders()[0].id;
        let file_id = catalog.files()[0].id;

        let mut shelf = Shelf::default();
        let ctx = egui::Context::default();

        let run = |shelf: &mut Shelf, catalog: &mut ShelfCatalog, events| {
            let mut action = None;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(316.0, 424.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    action = shelf.draw(
                        ctx,
                        catalog,
                        true,
                        false,
                        true,
                        AppDrops::default(),
                    );
                },
            );
            action
        };

        // First frame layout
        run(&mut shelf, &mut catalog, vec![]);
        let folder_response = ctx.read_response(Id::new(("shelf-folder", folder_id))).unwrap();
        let file_response = ctx.read_response(Id::new(("shelf-file", file_id))).unwrap();

        // 1. Click folder in horizontal row
        let folder_pos = folder_response.rect.center();
        run(
            &mut shelf,
            &mut catalog,
            vec![
                Event::PointerMoved(folder_pos),
                Event::PointerButton {
                    pos: folder_pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let folder_action = run(
            &mut shelf,
            &mut catalog,
            vec![Event::PointerButton {
                pos: folder_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(matches!(folder_action, Some(Action::OpenShelfItem(id)) if id == folder_id));

        // 2. Click file in vertical list
        let file_pos = file_response.rect.center();
        run(
            &mut shelf,
            &mut catalog,
            vec![
                Event::PointerMoved(file_pos),
                Event::PointerButton {
                    pos: file_pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        let file_action = run(
            &mut shelf,
            &mut catalog,
            vec![Event::PointerButton {
                pos: file_pos,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );
        assert!(matches!(file_action, Some(Action::OpenShelfItem(id)) if id == file_id));
    }

    #[test]
    fn shelf_launch_nonexistent_target_shows_notice_and_preserves_item() {
        let fixture = Fixture::new("ui-nonexistent");
        let file = fixture.create_file("即将移动的文件.txt");
        let mut catalog = fixture.shelf();
        catalog.import([file.clone()]).unwrap();
        let item_id = catalog.items()[0].id;

        let mut shelf = Shelf::default();

        // Move the file away so it no longer exists at original path
        let moved_path = fixture.0.join("已移动文件.txt");
        fs::rename(&file, &moved_path).unwrap();

        // Attempt launch on broken target
        let launched = shelf.launch(&catalog, item_id);
        assert!(!launched);
        assert!(shelf.has_panel());

        // Target must remain preserved in shelf
        assert!(catalog.get(item_id).is_some());
        assert_eq!(catalog.items().len(), 1);

        // Edit path to valid moved location
        catalog.edit(item_id, "已移动文件", moved_path.clone()).unwrap();
        assert!(catalog.get(item_id).unwrap().exists());

        // Launch again - path exists now!
        assert!(moved_path.exists());
    }

    #[test]
    fn shelf_unpin_removes_from_shelf_without_deleting_file() {
        let fixture = Fixture::new("ui-unpin");
        let file = fixture.create_file("保留原文件.txt");
        let mut catalog = fixture.shelf();
        catalog.import([file.clone()]).unwrap();
        let item_id = catalog.items()[0].id;

        let mut shelf = Shelf::default();
        shelf.remove(&mut catalog, item_id);

        assert!(catalog.get(item_id).is_none());
        assert!(file.exists(), "取消固定绝不能删除物理文件");
    }

    #[test]
    fn shelf_folders_hover_mouse_wheel_scrolls_horizontally() {
        let fixture = Fixture::new("ui-scroll");
        let dirs: Vec<_> = (0..6).map(|i| fixture.create_dir(&format!("项目目录_{i}"))).collect();

        let mut catalog = fixture.shelf();
        catalog.import(dirs).unwrap();

        let mut shelf = Shelf::default();
        let ctx = egui::Context::default();

        let folder_id = catalog.folders()[0].id;

        // 1. Initial layout
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(316.0, 424.0))),
                ..Default::default()
            },
            |ctx| {
                shelf.draw(ctx, &mut catalog, true, false, true, AppDrops::default());
            },
        );
        assert_eq!(shelf.folder_scroll_offset, 0.0);
        let folder_area_pos = ctx
            .read_response(Id::new(("shelf-folder", folder_id)))
            .unwrap()
            .rect
            .center();

        // 2. Mouse wheel scroll (scroll down towards user -> scrolls horizontally to the right)
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(316.0, 424.0))),
                events: vec![
                    Event::PointerMoved(folder_area_pos),
                    Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0.0, -80.0),
                        modifiers: Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ctx| {
                shelf.draw(ctx, &mut catalog, true, false, true, AppDrops::default());
            },
        );

        assert!(shelf.folder_scroll_offset > 0.0, "Expected horizontal scroll offset > 0, got {}", shelf.folder_scroll_offset);
    }

    #[test]
    fn shelf_drag_folder_reorders_and_preserves_item() {
        let fixture = Fixture::new("ui-drag");
        let dir1 = fixture.create_dir("目录1");
        let dir2 = fixture.create_dir("目录2");
        let mut catalog = fixture.shelf();
        catalog.import([dir1, dir2]).unwrap();
        let folder1_id = catalog.folders()[0].id;
        let folder2_id = catalog.folders()[1].id;

        let mut shelf = Shelf::default();
        let ctx = egui::Context::default();

        let run = |shelf: &mut Shelf, catalog: &mut ShelfCatalog, events| {
            let mut action = None;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(316.0, 424.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    action = shelf.draw(
                        ctx,
                        catalog,
                        true,
                        false,
                        true,
                        AppDrops::default(),
                    );
                },
            );
            action
        };

        // 1. Initial layout
        run(&mut shelf, &mut catalog, vec![]);
        let rect1 = ctx.read_response(Id::new(("shelf-folder", folder1_id))).unwrap().rect;
        let rect2 = ctx.read_response(Id::new(("shelf-folder", folder2_id))).unwrap().rect;

        let start = rect1.center();
        let end = pos2(rect2.right() + 10.0, rect2.center().y);

        // 2. Press primary button at folder 1
        run(
            &mut shelf,
            &mut catalog,
            vec![
                Event::PointerMoved(start),
                Event::PointerButton {
                    pos: start,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
        );

        // 3. Move to folder 2 (drag)
        run(
            &mut shelf,
            &mut catalog,
            vec![Event::PointerMoved(end)],
        );

        // 4. Release button
        run(
            &mut shelf,
            &mut catalog,
            vec![Event::PointerButton {
                pos: end,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
        );

        assert_eq!(catalog.folders()[0].id, folder2_id);
        assert_eq!(catalog.folders()[1].id, folder1_id);
    }
}
