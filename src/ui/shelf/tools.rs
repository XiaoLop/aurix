use super::*;
use crate::{plugins::Registry, storage::Settings, ui::CaptureMode};
type Slots = [Option<String>; 8];
const BUILTINS: [(&str, &str, &str); 5] = [
    ("capture", "截图", "区域截图"),
    ("ocr", "OCR", "截图识别文字"),
    ("pin", "贴图", "框选并悬浮贴图"),
    ("color", "取色", "屏幕取色"),
    ("ink", "屏幕画笔", "在当前屏幕上绘制标注"),
];
fn defaults() -> Slots {
    let plugins = crate::plugins::BUNDLED
        .iter()
        .filter_map(|item| Some(format!("{}/{}", item.id, item.default_tool.as_ref()?)));
    // Preserve the established six slots, including translation and QR.
    let mut entries = BUILTINS.iter()
        .filter(|(key, _, _)| *key != "ink")
        .map(|(key, _, _)| key.to_string())
        .chain(plugins)
        .chain(std::iter::once("ink".to_owned()));
    std::array::from_fn(|_| entries.next())
}
pub struct Tools {
    slots: Slots,
    saved: Slots,
    icons: std::collections::HashMap<String, Icon>,
    choices: Vec<(String, String, String)>,
    revision: Option<u64>,
    filter: String,
    reset: bool,
    error: Option<String>,
    drag: Option<usize>,
    preview_drag: Option<usize>,
    pub cells: Vec<Rect>,
    pub hover: Option<usize>,
    flash: Option<(usize, std::time::Instant)>,
}
impl Default for Tools {
    fn default() -> Self {
        Self {
            slots: defaults(),
            saved: defaults(),
            icons: Default::default(),
            choices: vec![],
            revision: None,
            filter: String::new(),
            reset: false,
            error: None,
            drag: None,
            preview_drag: None,
            cells: vec![],
            hover: None,
            flash: None,
        }
    }
}
impl Tools {
    pub fn load(&mut self, s: Option<&Settings>) {
        if let Some(json) = s.and_then(|s| s.get("quick.tools").ok().flatten()) {
            if let Ok(slots) = serde_json::from_str::<Slots>(&json) {
                self.slots = slots;
                self.saved = self.slots.clone();
            } else if let Some(dir) = platform::data_dir() {
                let _ = std::fs::write(dir.join("quick-tools.invalid.json"), json);
            }
        }
    }
    pub fn save(&mut self, s: Option<&mut Settings>) -> Result<(), String> {
        if self.slots == self.saved {
            return Ok(());
        }
        let json = serde_json::to_string(&self.slots).unwrap();
        if let Err(e) = s
            .ok_or_else(|| "无法读取设置".to_owned())
            .and_then(|s| s.save(&[("quick.tools", &json)]).map_err(|e| e.to_string()))
        {
            self.slots = self.saved.clone();
            return Err(e);
        }
        self.saved = self.slots.clone();
        Ok(())
    }
    pub fn sync(&mut self, r: &Registry) {
        if self.revision == Some(r.revision()) {
            return;
        }
        self.revision = Some(r.revision());
        self.choices = BUILTINS.into_iter()
            .map(|(key, title, description)| (key.into(), title.into(), description.into()))
            .collect();
        self.icons.clear();
        for (key, name, description) in r.tools() {
            if let Some((plugin, command)) = key.split_once('/') {
                let icon = Icon::plugin(r.command_icon(&r.command_id(plugin, command)));
                self.icons.insert(key.clone(), icon);
            }
            self.choices.push((key, name, description));
        }
    }
    pub fn pin(&mut self, i: usize, key: String) {
        if !self.choices.iter().any(|c| c.0 == key) {
            return;
        }
        if let Some(old) = self.slots.iter().position(|k| k.as_ref() == Some(&key)) {
            self.flash = Some((old, std::time::Instant::now()));
            return;
        }
        if let Some(slot) = self.destination(i, &key) {
            self.slots[slot] = Some(key);
            self.flash = Some((slot, std::time::Instant::now()));
        }
    }
    pub fn destination(&self, i: usize, key: &str) -> Option<usize> {
        if let Some(slot) = self.slots.iter().position(|c| c.as_deref() == Some(key)) {
            return Some(slot);
        }
        if self.slots[i].is_none() {
            Some(i)
        } else {
            self.slots.iter().position(Option::is_none)
        }
    }
    pub fn cancel(&mut self) {
        self.drag = None;
    }
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        b: Rect,
        enabled: bool,
        action: &mut Option<Action>,
    ) -> f32 {
        let rect = Rect::from_min_size(b.min + vec2(14., 10.), vec2(b.width() - 28., 106.));
        *action = self.grid(ui, rect, enabled, false);
        rect.bottom()
    }
    fn grid(&mut self, ui: &mut Ui, b: Rect, enabled: bool, preview: bool) -> Option<Action> {
        let mut action = None;
        let mut drag = if preview {
            self.preview_drag
        } else {
            self.drag
        };
        let mut cells = Vec::with_capacity(8);
        let add = self.slots.iter().position(Option::is_none);
        // Preview cells share the edges of the search field. Keep the shelf hit boxes unchanged.
        let grid_bounds = if preview { b.expand2(vec2(2., 0.)) } else { b };
        let width = grid_bounds.width() / 4.;
        if let Some((_, started)) = &self.flash {
            let remaining = std::time::Duration::from_millis(600).saturating_sub(started.elapsed());
            if remaining.is_zero() {
                self.flash = None;
            } else {
                ui.ctx().request_repaint_after(remaining);
            }
        }
        for i in 0..8 {
            let rect = Rect::from_min_size(
                grid_bounds.min + vec2((i % 4) as f32 * width, (i / 4) as f32 * 53.),
                vec2(width, 53.),
            )
            .shrink(2.);
            cells.push(rect);
            let key = self.slots[i].as_deref().unwrap_or("");
            let info = self.choices.iter().find(|c| c.0 == key);
            let cell_id = ui.id().with(("quick", preview, i));
            let response = ui.interact(rect, cell_id, Sense::click_and_drag());
            if enabled && !preview && response.secondary_clicked() {
                action = Some(Action::ManageTools);
            }
            let target = (!preview && self.hover == Some(i))
                || (drag.is_some()
                    && rect.contains(ui.ctx().pointer_hover_pos().unwrap_or_default()));
            let press_t = tactile::press_t(
                ui.ctx(),
                cell_id,
                enabled && !preview && response.is_pointer_button_down_on(),
            );
            let visual_rect = tactile::scaled_rect(
                rect,
                eframe::egui::Vec2::splat(tactile::tile_press_scale(press_t)),
            );
            let p = ui.painter().with_clip_rect(rect);
            if preview {
                p.rect(
                    visual_rect,
                    6,
                    ISLAND_FIELD,
                    Stroke::new(1.0_f32, RIM_SOFT),
                    StrokeKind::Inside,
                );
            }
            if target || self.flash.is_some_and(|(slot, _)| slot == i) {
                p.rect_stroke(visual_rect, 9, Stroke::new(1.3_f32, MINT), StrokeKind::Inside);
            }
            if key.is_empty() && (preview || add != Some(i)) {
                continue;
            }
            if response.hovered() || drag == Some(i) {
                p.rect_filled(
                    visual_rect.shrink(1.),
                    8,
                    if response.is_pointer_button_down_on() {
                        ISLAND_FIELD
                    } else {
                        ISLAND_HOVER
                    },
                );
            }
            if !preview {
                tactile::paint_bloom(ui, cell_id, visual_rect, 8.0);
            }
            let (symbol, color) = match key {
                "capture" => (Icon::Crop, MINT),
                "ocr" => (Icon::Scan, CYAN),
                "pin" => (Icon::Pin, VIOLET),
                "ink" => (Icon::Pen, CYAN),
                "color" => (Icon::Dropper, AMBER),
                "" => (Icon::Plus, MUTED),
                _ => match self.icons.get(key).copied().unwrap_or(Icon::Grid) {
                    Icon::Languages => (Icon::Languages, CYAN),
                    Icon::Qr => (Icon::Qr, MINT),
                    symbol => (symbol, VIOLET),
                },
            };
            let color = if info.is_none() { MUTED } else { color };
            let title = info.map_or(
                if key.is_empty() {
                    "添加"
                } else {
                    "不可用"
                },
                |c| c.1.as_str(),
            );
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, title)
            });
            icon(
                &p,
                symbol,
                visual_rect.center() - vec2(0., 8.),
                19. * tactile::tile_press_scale(press_t),
                color,
            );
            let text_color = if info.is_some() { TEXT } else { MUTED };
            let mut job = egui::text::LayoutJob::simple_singleline(
                title.to_owned(),
                FontId::proportional(if preview { 12. } else { 11. }),
                text_color,
            );
            job.wrap = egui::text::TextWrapping::truncate_at_width((visual_rect.width() - 4.).max(1.));
            let galley = p.layout_job(job);
            let origin = visual_rect.center() + vec2(0., 12.) - galley.size() * 0.5;
            p.galley(origin, galley, text_color);
            if !enabled {
                continue;
            }
            if !key.is_empty() && response.drag_started_by(PointerButton::Primary) {
                drag = Some(i);
            }
            if response.clicked() && !preview {
                let origin = response.interact_pointer_pos().unwrap_or(rect.center());
                tactile::trigger_bloom(ui.ctx(), cell_id, origin, color);
                action = Some(if info.is_none() {
                    Action::ManageTools
                } else {
                    match key {
                        "capture" => Action::ToolCapture(CaptureMode::Copy),
                        "ocr" => Action::ToolCapture(CaptureMode::Ocr),
                        "pin" => Action::ToolCapture(CaptureMode::Pin),
                        "ink" => Action::ToolInk,
                        "color" => Action::ToolCapture(CaptureMode::Color),
                        _ => Action::Tool(key.into()),
                    }
                });
            }
            if preview {
                if let Some((_, name, desc)) = info {
                    response.on_hover_text(format!("{name}\n{desc}"));
                } else if !key.is_empty() {
                    response.on_hover_text(key);
                }
            } else {
                response.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        }
        if !enabled || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            drag = None;
        }
        if let Some(from) = drag
            && !ui.input(|i| i.pointer.primary_down())
        {
            if let Some(to) = ui
                .input(|i| i.pointer.latest_pos())
                .and_then(|p| cells.iter().position(|r| r.contains(p)))
            {
                self.slots.swap(from, to);
            }
            drag = None;
        }
        if preview {
            self.preview_drag = drag;
        } else {
            self.drag = drag;
            self.cells = cells;
        }
        action
    }

    pub fn settings(&mut self, ui: &mut Ui, settings: Option<&mut Settings>) {
        use crate::ui::settings::{
            hairline, primary_button, secondary_button, section, setting_row, status_banner,
            style::search_field,
        };
        let count = self.slots.iter().flatten().count();
        let mut request_reset = false;
        let confirming = self.reset;

        section(
            ui,
            &format!("已添加   {count} / 8"),
            None,
            Some(&mut |ui| {
                if !confirming && secondary_button(ui, "恢复默认", true).clicked() {
                    request_reset = true;
                }
            }),
            |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 106.), Sense::hover());
                self.grid(ui, rect, true, true);
                if self.reset {
                    ui.horizontal(|ui| {
                        ui.label("恢复默认布局？");
                        if primary_button(ui, "恢复", true).clicked() {
                            self.slots = defaults();
                            self.reset = false;
                        }
                        if secondary_button(ui, "取消", true).clicked() {
                            self.reset = false;
                        }
                    });
                }
            },
        );
        if request_reset {
            self.reset = true;
        }
        ui.add_space(6.);
        section(ui, "可用工具", None, None, |ui| {
            search_field(ui, &mut self.filter, "搜索工具");
            let filter = self.filter.trim().to_lowercase();
            let mut choices = self.choices.clone();
            for key in self.slots.iter().flatten() {
                if !choices.iter().any(|c| &c.0 == key) {
                    choices.push((key.clone(), "不可用".into(), key.clone()));
                }
            }
            let mut found = false;
            for (key, name, desc) in choices {
                if !format!("{name} {key} {desc}")
                    .to_lowercase()
                    .contains(&filter)
                {
                    continue;
                }
                if found {
                    hairline(ui);
                } else {
                    ui.add_space(4.);
                }
                found = true;
                let current = self.slots.iter().position(|c| c.as_ref() == Some(&key));
                ui.push_id(&key, |ui| {
                    setting_row(ui, &name, Some(&desc), 88., |ui| {
                        if let Some(i) = current {
                            if secondary_button(ui, "移除", true).clicked() {
                                self.slots[i] = None;
                            }
                        } else if let Some(i) = self.slots.iter().position(Option::is_none) {
                            if primary_button(ui, "添加", true).clicked() {
                                self.pin(i, key.clone());
                            }
                        } else {
                            secondary_button(ui, "已满", false)
                                .on_disabled_hover_text("请先移除一个工具");
                        }
                    })
                });
            }
            if !found {
                if filter.is_empty() {
                    crate::ui::widgets::empty_state(ui, Icon::Grid, "暂无可用工具", "工具加载后会显示在这里。");
                } else {
                    crate::ui::widgets::empty_state(ui, Icon::Search, "没有匹配的工具", "试试工具名称或命令关键词。");
                    ui.vertical_centered(|ui| {
                        if secondary_button(ui, "清除搜索", true).clicked() {
                            self.filter.clear();
                        }
                    });
                }
            }
        });
        if self.slots != self.saved {
            self.error = self.save(settings).err();
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
        if let Some(err) = &self.error {
            status_banner(ui, Err(err));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_tool_title_is_elided_inside_its_cell() {
        let ctx = Context::default();
        crate::ui::configure(&ctx);
        let mut tools = Tools::default();
        let name = "非常长的快捷工具名称".repeat(30);
        tools.choices.push(("capture".into(), name.clone(), String::new()));
        for preview in [false, true] {
            let frame = ctx.run(Default::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let grid = Rect::from_min_size(pos2(10., 10.), vec2(240., 106.));
                    tools.grid(ui, grid, true, preview);
                });
            });
            let label = frame.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == name => Some(t),
                _ => None,
            }).expect("tool title");
            assert!(label.galley.elided);
            assert!(label.galley.size().x <= 56.);
        }
    }

    #[test]
    fn persist_slots_reject_duplicates_and_rollback() {
        let mut settings = Settings::open(":memory:".into()).unwrap();
        let mut t = Tools::default();
        t.sync(&Registry::default());
        assert_eq!(t.slots[6].as_deref(), Some("ink"));
        t.pin(7, "capture".into());
        assert!(t.slots[7].is_none());
        t.slots.swap(0, 7);
        t.save(Some(&mut settings)).unwrap();
        let mut other = Tools::default();
        other.load(Some(&settings));
        assert_eq!(other.slots, t.slots);
        other.slots.swap(0, 1);
        assert!(other.save(None).is_err());
        assert_eq!(other.slots, t.slots);
        other.pin(1, "capture".into());
        assert_eq!(other.slots, t.slots);
    }
}
