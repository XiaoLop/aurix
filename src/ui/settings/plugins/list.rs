use super::*;
use crate::ui::widgets::{Icon, empty_state};
const FILTERS: [&str; 5] = ["全部", "已启用", "已禁用", "异常", "待配置"];
impl PluginSettings {
    pub(super) fn needs_translation_key(&self, id: &str, prefs: &State) -> bool {
        id == "translation"
            && !prefs.has_secret("volcanoKey")
            && !prefs.has_secret("azureKey")
            && (prefs.migrated() || !self.legacy.configured())
    }
    pub(super) fn management(
        &mut self,
        ui: &mut Ui,
        registry: &Registry,
    ) -> Option<PluginSettingsAction> {
        let mut action = None;
        let wide = ui.available_width() >= 640.;
        self.narrow = !wide;
        let selected = self.selected.as_ref();
        let current = registry
            .discoveries
            .iter()
            .find(|d| Some(&d.directory) == selected);
        if self.dirty() && current.is_some() {
            self.in_detail = true;
        }
        if current.is_none() {
            self.in_detail = false;
        }
        let show_list = wide || !self.in_detail;
        let size = ui.available_size();
        ui.horizontal_top(|ui| {
            if show_list {
                ui.allocate_ui_with_layout(
                    egui::vec2(if wide { 220. } else { size.x }, size.y),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        action = self.plugin_list(ui, registry);
                    },
                );
            }
            let current = registry
                .discoveries
                .iter()
                .find(|d| Some(&d.directory) == self.selected.as_ref());
            if wide {
                ui.add_space(4.);
                ui.separator();
                ui.add_space(4.);
            }
            if wide || !show_list {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    if !wide && ui.button("返回列表").clicked() {
                        self.navigate(Destination::Back);
                    }
                    if let Some(d) = current {
                        egui::ScrollArea::vertical()
                            .id_salt(("detail", &d.directory))
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.push_id(&d.directory, |ui| {
                                    if let Some(next) = self.detail(ui, registry, d) {
                                        action = Some(next);
                                    }
                                });
                            });
                    } else if !registry.discoveries.is_empty() && self.search.is_empty() && self.filter == 0 {
                        empty_state(ui, Icon::Settings, "选择插件以查看配置", "在列表中选择插件，查看命令和权限。");
                    }
                });
            }
        });
        action
    }
}

impl PluginSettings {
    fn plugin_list(&mut self, ui: &mut Ui, registry: &Registry) -> Option<PluginSettingsAction> {
        let mut action = None;
        style::search_field(ui, &mut self.search, "搜索插件或命令");
        ui.horizontal(|ui| {
            const SCAN_WIDTH: f32 = 82.;
            let width = ui.available_width() - SCAN_WIDTH - ui.spacing().item_spacing.x;
            // Keep the compact picker when the detail pane is visible.
            if width >= 328. {
                ui.allocate_ui(egui::vec2(width, CONTROL_HEIGHT), |ui| {
                    ui.set_min_width(width);
                    ui.spacing_mut().item_spacing.x = 4.;
                    ui.spacing_mut().button_padding.x = 8.;
                    for (n, label) in FILTERS.iter().enumerate() {
                        let active = self.filter == n;
                        let text = RichText::new(*label)
                            .size(12.)
                            .color(if active { MINT } else { MUTED });
                        let tab = egui::Button::selectable(active, text)
                            .frame_when_inactive(false)
                            .min_size(egui::vec2(0., CONTROL_HEIGHT));
                        if ui.add(tab).clicked() {
                            self.filter = n;
                        }
                    }
                });
            } else {
                style::combo("filter", width)
                    .selected_text(FILTERS[self.filter])
                    .show_ui(ui, |ui| {
                        for (n, label) in FILTERS.iter().enumerate() {
                            ui.selectable_value(&mut self.filter, n, *label);
                        }
                    });
            }
            if ui
                .add_enabled(
                    !self.dirty(),
                    egui::Button::new("重新扫描").min_size(egui::vec2(SCAN_WIDTH, CONTROL_HEIGHT)),
                )
                .on_disabled_hover_text("请先保存或放弃更改")
                .clicked()
            {
                action = Some(PluginSettingsAction::Reload);
            }
        });
        ui.add_space(4.);
        egui::ScrollArea::vertical()
            .id_salt("plugins-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.;
                let needle = self.search.trim().to_lowercase();
                let found = |s: &str| s.to_lowercase().contains(&needle);
                let mut first = None;
                let mut matched = false;
                for d in &registry.discoveries {
                    let info = registry.details(d);
                    let id = d.id.as_deref().unwrap_or("未知 ID");
                    let state = match &info {
                        None => 3,
                        Some(i) if i.paused => 3,
                        Some(i) if i.disabled => 2,
                        Some(i)
                            if i.pending.is_some() || self.needs_translation_key(id, i.prefs) =>
                        {
                            4
                        }
                        _ => 1,
                    };
                    if self.filter != 0 && self.filter != state {
                        continue;
                    }
                    let path = d.directory.to_string_lossy();
                    if !needle.is_empty()
                        && !found(id)
                        && !found(&path)
                        && !info.as_ref().is_some_and(|i| {
                            found(i.name)
                                || i.commands.iter().any(|(key, title, words, _)| {
                                    found(key) || found(title) || words.iter().any(|w| found(w))
                                })
                        })
                    {
                        continue;
                    }

                    first.get_or_insert(&d.directory);
                    let active = Some(&d.directory) == self.selected.as_ref();
                    matched |= active;
                    let title = info.as_ref().map_or(id, |i| i.name);
                    let subtitle = match state {
                        3 => RichText::new("异常").color(super::super::CORAL),
                        4 => RichText::new("待配置").color(AMBER),
                        _ => RichText::new(
                            info.as_ref()
                                .and_then(|i| i.commands.first())
                                .map_or(id, |c| c.0),
                        )
                        .color(MUTED),
                    };
                    ui.push_id(&d.directory, |ui| {
                        let width = ui.available_width();
                        ui.horizontal(|ui| {
                            let inset = 10.;
                            let reserved = if info.is_some() {
                                style::SWITCH_SIZE.x + inset + ui.spacing().item_spacing.x
                            } else {
                                0.
                            };
                            let (rect, response) = ui.allocate_exact_size(
                                egui::vec2(width - reserved, 56.),
                                egui::Sense::click(),
                            );
                            let row = egui::Rect::from_min_size(
                                rect.min,
                                egui::vec2(width, rect.height()),
                            );
                            response.widget_info(|| {
                                egui::WidgetInfo::selected(
                                    egui::WidgetType::SelectableLabel,
                                    true,
                                    active,
                                    title,
                                )
                            });
                            let response = response.on_hover_text(format!("{title} · {id}"));
                            let hover = ui.ctx().animate_bool_responsive(
                                response.id.with("hover"), response.hovered() || response.has_focus(),
                            );
                            if active || hover > 0.01 {
                                ui.painter().rect_filled(
                                    row,
                                    8.,
                                    if active {
                                        super::super::ISLAND_ACTIVE
                                    } else {
                                        super::super::ISLAND_HOVER.gamma_multiply(hover)
                                    },
                                );
                            }
                            if response.has_focus() {
                                ui.painter().rect_stroke(
                                    row,
                                    8.,
                                    Stroke::new(1.0_f32, MINT),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let tint = match state {
                                2 => MUTED,
                                3 => super::super::CORAL,
                                4 => AMBER,
                                _ => MINT,
                            };
                            let center = rect.left_center() + egui::vec2(24., 0.);
                            ui.painter().rect_filled(
                                egui::Rect::from_center_size(center, egui::Vec2::splat(30.)),
                                8., tint.gamma_multiply(0.12),
                            );
                            if let Some(initial) = title.chars().next() {
                                ui.painter().text(center, egui::Align2::CENTER_CENTER, initial,
                                    egui::FontId::proportional(15.), tint);
                            }
                            for (offset, text) in [
                                (
                                    -9.,
                                    RichText::new(title).size(13.5).color(if state == 2 {
                                        MUTED
                                    } else {
                                        TEXT
                                    }),
                                ),
                                (10., subtitle.size(12.)),
                            ] {
                                let galley = egui::WidgetText::from(text).into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Truncate),
                                    rect.width() - 52.,
                                    egui::TextStyle::Body,
                                );
                                ui.painter().galley(
                                    rect.left_center()
                                        + egui::vec2(48., offset - galley.size().y * 0.5),
                                    galley,
                                    TEXT,
                                );
                            }
                            if active {
                                let mut r = row.shrink2(egui::vec2(0., 14.));
                                r.set_width(2.);
                                ui.painter().rect_filled(r, 1., MINT);
                            }
                            if response.clicked() && (!active || !self.in_detail || self.narrow) {
                                self.navigate(Destination::Select(d.directory.clone()));
                            }
                            if let Some(i) = info {
                                let mut enabled = !i.disabled;
                                if super::super::toggle_switch(ui, &mut enabled, !self.dirty())
                                    .on_hover_text(format!(
                                        "{}{}",
                                        if enabled { "禁用" } else { "启用" },
                                        title
                                    ))
                                    .on_disabled_hover_text("请先保存或放弃更改")
                                    .changed()
                                {
                                    action = Some(PluginSettingsAction::Toggle(id.into(), enabled));
                                }
                            }
                        });
                    });
                }
                if !self.narrow && !matched && !self.dirty() && self.selected.as_ref() != first {
                    self.selected = first.cloned();
                    self.editor = None;
                    self.selected_log = None;
                    self.in_detail = false;
                    ui.ctx().request_repaint();
                }
                if first.is_none() {
                    if registry.discoveries.is_empty() {
                        empty_state(ui, Icon::Grid, "暂无插件", "点击上方「导入插件」选择本地插件包。");
                    } else {
                        empty_state(ui, Icon::Search, "没有匹配的插件", "换个关键词，或清除筛选条件。");
                        ui.vertical_centered(|ui| {
                            if secondary_button(ui, "清除筛选", true).clicked() {
                                self.search.clear();
                                self.filter = 0;
                            }
                        });
                    }
                }
            });

        action
    }
}
