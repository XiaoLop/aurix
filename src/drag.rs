use super::*;
use aurix_plugin_sdk::theme::{MINT, MUTED};
use std::path::PathBuf;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE, VK_LBUTTON};

const PREVIEW_SIZE: Vec2 = vec2(188., 54.);

fn preview_position(area: Rect, pointer: Pos2) -> Pos2 {
    // Flip each axis independently so the cursor and the drop target stay visible.
    let place = |at: f32, min: f32, max: f32, size: f32| {
        let after = at + 14.;
        let start = if after + size <= max {
            after
        } else {
            at - size - 14.
        };
        start.clamp(min, (max - size).max(min))
    };
    pos2(
        place(pointer.x, area.left(), area.right(), PREVIEW_SIZE.x),
        place(pointer.y, area.top(), area.bottom(), PREVIEW_SIZE.y),
    )
}

pub enum Payload {
    App(platform::SearchTarget, String),
    File(PathBuf, bool),
    Plugin(String, String),
    Shelf(PathBuf),
}
enum Target {
    AddApp(usize),
    AddFile(usize),
    Tool(usize),
    OpenWith(PathBuf),
    Send,
}
struct Targets<'a> {
    apps: &'a mut ui::Dock,
    resources: &'a mut ui::Shelf,
    commands: &'a mut ui::Palette,
    items: &'a [catalog::Item],
}
impl Targets<'_> {
    fn hit(
        &mut self,
        source: &Payload,
        p: Pos2,
        dock: Rect,
        palette: Rect,
        shelf: Option<Rect>,
    ) -> (Option<Target>, String) {
        let mut hint = match source {
            Payload::App(..) => "拖到左侧 Dock 固定",
            Payload::File(..) | Payload::Plugin(..) if shelf.is_none() => "右侧功能面板已隐藏",
            Payload::File(_, true) => "拖到右侧固定文件夹",
            Payload::File(_, false) => "拖到右侧固定文件",
            Payload::Plugin(..) => "拖到右侧快捷工具格",
            Payload::Shelf(_) => "拖到应用或命令面板",
        }
        .to_owned();
        let target = match source {
            Payload::App(_, _) if dock.contains(p) => {
                let y = p.y - dock.top();
                let i = self.apps.boundary(y);
                self.apps.insert = Some((i, y));
                hint = "固定到 Dock 栏".into();
                Some(Target::AddApp(i))
            }
            Payload::File(_, folder) if shelf.is_some_and(|s| s.contains(p)) => {
                let local = p - shelf.unwrap().min;
                let i = if *folder {
                    self.resources
                        .folder_rows
                        .partition_point(|r| r.center().x < local.x)
                } else {
                    self.resources
                        .file_rows
                        .partition_point(|r| r.center().y < local.y)
                };
                self.resources.insert = Some((*folder, i));
                hint = "固定到功能面板".into();
                Some(Target::AddFile(i))
            }
            Payload::Plugin(key, _) if shelf.is_some_and(|s| s.contains(p)) => {
                let local = (p - shelf.unwrap().min).to_pos2();
                self.resources
                    .tools
                    .cells
                    .iter()
                    .position(|r| r.contains(local))
                    .and_then(|i| self.resources.tools.destination(i, key))
                    .map(|i| {
                        self.resources.tools.hover = Some(i);
                        hint = "固定快捷工具".into();
                        Target::Tool(i)
                    })
            }
            Payload::Shelf(_) if palette.shrink(10.).contains(p) => {
                self.commands.drop_hover = true;
                hint = "释放以选择文件操作".into();
                Some(Target::Send)
            }
            Payload::Shelf(_) if dock.contains(p) => self
                .apps
                .hit(p.y - dock.top())
                .and_then(|i| self.items.get(i))
                .and_then(|app| {
                    let path = app.target.path()?;
                    if !path.extension().is_some_and(|s| {
                        s.eq_ignore_ascii_case("exe") || s.eq_ignore_ascii_case("lnk")
                    }) {
                        return None;
                    }
                    self.apps.target = Some(app.id);
                    hint = format!("使用 {} 打开", app.name);
                    Some(Target::OpenWith(path.to_owned()))
                }),
            _ => None,
        };
        (target, hint)
    }
}
impl Launcher {
    pub fn cancel_drag(&mut self) {
        self.drag = None;
        self.palette.drag = None;
        self.shelf.cancel_drag();
        self.clear_targets();
    }
    fn clear_targets(&mut self) {
        self.dock.insert = None;
        self.dock.target = None;
        self.shelf.insert = None;
        self.shelf.tools.hover = None;
        self.palette.drop_hover = false;
    }
    pub fn update_drag(
        &mut self,
        ctx: &Context,
        dock: Rect,
        palette: Rect,
        shelf: Option<Rect>,
    ) -> Option<ui::Action> {
        self.clear_targets();
        if !self.motion.open {
            return None;
        }
        if let Some(source) = self
            .palette
            .drag
            .take()
            .or_else(|| self.shelf.drag.take().map(Payload::Shelf))
        {
            self.drag = Some(source);
        }
        let source = self.drag.as_ref()?;
        let Some(p) = self.work_area.cursor() else {
            self.cancel_drag();
            return None;
        };
        if unsafe { GetAsyncKeyState(VK_ESCAPE as i32) } < 0 {
            self.cancel_drag();
            return None;
        }
        let (target, hint) = Targets {
            apps: &mut self.dock,
            commands: &mut self.palette,
            resources: &mut self.shelf,
            items: self.catalog.items(),
        }
        .hit(source, p, dock, palette, shelf);
        ctx.request_repaint();
        if unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } < 0 {
            if !matches!(source, Payload::Shelf(_)) || !shelf.is_some_and(|s| s.contains(p)) {
                let name = match source {
                    Payload::App(_, n) | Payload::Plugin(_, n) => n.clone(),
                    Payload::File(f, _) | Payload::Shelf(f) => f
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                };
                let valid = target.is_some();
                let title = "AURIX Drag";
                let area = self.work_area;
                let position = preview_position(area.logical(), p);
                ctx.set_cursor_icon(if valid {
                    egui::CursorIcon::Copy
                } else {
                    egui::CursorIcon::NotAllowed
                });
                ctx.show_viewport_immediate(
                    ViewportId::from_hash_of("drag-preview"),
                    window(title, PREVIEW_SIZE)
                        .with_mouse_passthrough(true)
                        .with_active(false),
                    |ctx, _| {
                        area.place_named(
                            &title.encode_utf16().chain([0]).collect::<Vec<_>>(),
                            position,
                        );
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.add(egui::Label::new(format!("◇  {name}")).truncate());
                            let hint =
                                egui::RichText::new(&hint).color(if valid { MINT } else { MUTED });
                            ui.add(egui::Label::new(hint).truncate());
                        });
                    },
                );
            }
            return None;
        }
        let source = self.drag.take()?;
        self.clear_targets();
        match (source, target?) {
            (Payload::App(app, name), Target::AddApp(i)) => match platform::pin_path(&app) {
                Ok(path) => {
                    let before = self.catalog.items().len();
                    self.dock.import(&mut self.catalog, vec![path], 0, Some(i));
                    if self.catalog.items().len() > before {
                        let item = &self.catalog.items()[i];
                        if item.name != name
                            && let Err(e) = self.catalog.edit(
                                item.id,
                                &name,
                                item.target.path().map(PathBuf::from),
                            )
                        {
                            self.dock.set_notice("无法更新名称", e.to_string());
                        }
                    }
                }
                Err(e) => self.dock.set_notice("无法固定应用", e.to_string()),
            },
            (Payload::File(path, _), Target::AddFile(i)) => {
                let before = self.shelf_catalog.items().len();
                self.shelf
                    .import(&mut self.shelf_catalog, vec![path.clone()], 0);
                if self.shelf_catalog.items().len() > before
                    && let Some(id) = self
                        .shelf_catalog
                        .items()
                        .iter()
                        .find(|item| platform::same_path(&item.path, &path))
                        .map(|item| item.id)
                    && let Err(e) = self.shelf_catalog.reorder_kind(id, i)
                {
                    self.shelf.set_notice("无法调整位置", e.to_string());
                }
            }
            (Payload::Plugin(key, _), Target::Tool(i)) => self.shelf.tools.pin(i, key),
            (Payload::Shelf(path), Target::Send) => {
                return Some(ui::Action::File(path, files::Op::Send));
            }
            (Payload::Shelf(path), Target::OpenWith(app)) => match platform::open_with(&app, &path)
            {
                Ok(()) => return Some(ui::Action::Hide),
                Err(e) => self
                    .dock
                    .set_notice("无法使用此应用打开文件", e.to_string()),
            },
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_flips_at_work_area_edges_and_keeps_the_pointer_clear() {
        let area = Rect::from_min_size(Pos2::ZERO, vec2(1280., 720.));
        for p in [
            area.left_top(),
            area.left_bottom(),
            area.right_top(),
            area.right_bottom(),
            area.center(),
        ] {
            let preview = Rect::from_min_size(preview_position(area, p), PREVIEW_SIZE);
            assert!(area.contains_rect(preview));
            assert!(!preview.contains(p));
        }
        let tiny = Rect::from_min_size(Pos2::ZERO, vec2(160., 40.));
        assert_eq!(preview_position(tiny, tiny.center()), Pos2::ZERO);
    }

    #[test]
    fn five_routes_and_invalid_drop_zones() {
        let dock = Rect::from_min_size(pos2(0., 120.), vec2(76., 300.));
        let palette = Rect::from_min_size(pos2(300., 8.), vec2(580., 180.));
        let shelf = Rect::from_min_size(pos2(960., 100.), SHELF);
        let mut apps = ui::Dock::default();
        apps.test_centers(vec![36.]);
        let mut commands = ui::Palette::default();
        let mut resources = ui::Shelf::default();
        resources
            .tools
            .cells
            .push(Rect::from_min_size(pos2(12., 32.), vec2(68., 48.)));
        let path = PathBuf::from("editor.exe");
        let items = [catalog::Item {
            id: 1,
            name: "editor".into(),
            target: catalog::Target::Path(path.clone()),
        }];
        let mut zones = Targets {
            apps: &mut apps,
            resources: &mut resources,
            commands: &mut commands,
            items: &items,
        };
        let mut hit = |src: &Payload, p| zones.hit(src, p, dock, palette, Some(shelf)).0;
        let app = Payload::App(platform::SearchTarget::Shortcut(path), "editor".into());
        let pinned = Payload::Shelf("notes.md".into());
        let plugin = Payload::Plugin("translation/translate".into(), "翻译".into());
        assert!(matches!(
            hit(&app, pos2(40., 180.)),
            Some(Target::AddApp(1))
        ));
        assert!(matches!(
            hit(&Payload::File("a".into(), false), shelf.center()),
            Some(Target::AddFile(0))
        ));
        assert!(matches!(
            hit(&pinned, pos2(40., 156.)),
            Some(Target::OpenWith(_))
        ));
        assert!(matches!(hit(&pinned, palette.center()), Some(Target::Send)));
        assert!(matches!(
            hit(&plugin, pos2(995., 156.)),
            Some(Target::Tool(4))
        ));
        assert!(hit(&plugin, shelf.center()).is_none());
        assert!(hit(&pinned, pos2(200., 160.)).is_none());
        assert!(hit(&app, shelf.center()).is_none());
    }
}
