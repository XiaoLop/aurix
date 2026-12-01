use std::{
    fs, io,
    path::{Path, PathBuf},
};

use rusqlite::params;

use crate::{
    platform::{self, BuiltinApp},
    storage::{self, CollectionState},
};

pub type AppId = u64;

#[derive(Clone)]
pub struct Item {
    pub id: AppId,
    pub name: String,
    pub target: Target,
}

#[derive(Clone)]
pub enum Target {
    Path(PathBuf),
    Builtin(BuiltinApp),
    Separator,
}

impl Target {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Path(path) => Some(path),
            _ => None,
        }
    }
}

#[derive(Clone, Default)]
struct SavedApps {
    state: CollectionState,
    items: Vec<Item>,
}

impl SavedApps {
    fn next_id(&mut self) -> io::Result<AppId> {
        self.state.last_id = self
            .state
            .last_id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("应用 ID 已用尽"))?;
        Ok(self.state.last_id)
    }
}

pub struct Catalog {
    path: Option<PathBuf>,
    saved: SavedApps,
}

#[derive(Default)]
pub struct ImportReport {
    pub added: usize,
    pub last_added: Option<AppId>,
    pub duplicates: usize,
    pub last_existing: Option<AppId>,
    pub rejected: Vec<String>,
}

impl Catalog {
    #[cfg(test)]
    pub fn for_test(path: PathBuf) -> Self {
        Self {
            saved: Self::read(&path).unwrap(),
            path: Some(path),
        }
    }

    pub fn load() -> (Self, Option<String>) {
        let path = storage::database_path();
        let loaded = path
            .as_deref()
            .map_or_else(|| Err(io::Error::other("找不到 LOCALAPPDATA")), Self::read);
        match loaded {
            Ok(saved) => (Self { path, saved }, None),
            Err(error) => (
                Self {
                    path: None,
                    saved: SavedApps::default(),
                },
                Some(format!("无法读取应用列表：{error}")),
            ),
        }
    }

    fn read(path: &Path) -> io::Result<SavedApps> {
        let (state, items) = storage::read(path, "apps", |transaction| {
            let mut statement = transaction
                .prepare("SELECT id, path, name, kind FROM pinned_apps ORDER BY position")?;
            statement
                .query_map([], |row| {
                    Ok(Item {
                        id: row.get(0)?,
                        name: row.get(2)?,
                        target: match row.get::<_, String>(3)?.as_str() {
                            "path" => Target::Path(PathBuf::from(row.get::<_, String>(1)?)),
                            "this-pc" => Target::Builtin(BuiltinApp::ThisPc),
                            "cmd" => Target::Builtin(BuiltinApp::Cmd),
                            "separator" => Target::Separator,
                            _ => return Err(rusqlite::Error::InvalidQuery),
                        },
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        if items.iter().any(|item| {
            item.id > state.last_id
                || match &item.target {
                    Target::Path(path) => item.name.trim().is_empty() || !is_app_path(path),
                    Target::Builtin(_) => item.name.trim().is_empty(),
                    Target::Separator => !item.name.is_empty(),
                }
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "应用列表包含无效条目",
            ));
        }
        Ok(SavedApps { state, items })
    }

    pub fn items(&self) -> &[Item] {
        &self.saved.items
    }

    pub fn get(&self, id: AppId) -> Option<&Item> {
        self.items().iter().find(|item| item.id == id)
    }

    pub fn import(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        boundary: Option<usize>,
    ) -> io::Result<ImportReport> {
        let mut draft = self.saved.clone();
        let position = boundary.unwrap_or(draft.items.len()).min(draft.items.len());
        let mut report = ImportReport::default();
        for path in paths {
            if let Some(app) = draft.items.iter().find(|item| {
                item.target
                    .path()
                    .is_some_and(|p| platform::same_path(p, &path))
            }) {
                report.duplicates += 1;
                report.last_existing = Some(app.id);
                continue;
            }
            if let Err(error) = validate_path(&path) {
                report.rejected.push(format!("{}：{error}", path.display()));
                continue;
            }
            let name = path
                .file_stem()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned();
            let id = draft.next_id()?;
            draft.items.insert(
                position + report.added,
                Item {
                    id,
                    name,
                    target: Target::Path(path),
                },
            );
            report.added += 1;
            report.last_added = Some(id);
        }
        if report.added != 0 {
            self.save(draft)?;
        }
        Ok(report)
    }

    pub fn edit(&mut self, id: AppId, name: &str, path: Option<PathBuf>) -> io::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(io::Error::other("名称不能为空"));
        }
        let mut draft = self.saved.clone();
        let index = self.index(id)?;
        match (&draft.items[index].target, path) {
            (Target::Path(current), Some(path)) => {
                if current != &path {
                    validate_path(&path)?;
                    if draft.items.iter().any(|item| {
                        item.id != id
                            && item
                                .target
                                .path()
                                .is_some_and(|p| platform::same_path(p, &path))
                    }) {
                        return Err(io::Error::other("这个路径已固定"));
                    }
                    draft.items[index].target = Target::Path(path);
                }
            }
            (Target::Builtin(_), None) => {}
            _ => return Err(io::Error::other("这个条目不支持此修改")),
        }
        draft.items[index].name = name.into();
        self.save(draft)
    }

    pub fn insert_separator_after(&mut self, after: Option<AppId>) -> io::Result<()> {
        let position = match after {
            Some(id) => self.index(id)? + 1,
            None => self.items().len(),
        };
        self.insert_separator_at(position)
    }

    pub fn insert_separator_at(&mut self, boundary: usize) -> io::Result<()> {
        let position = boundary.min(self.items().len());
        let mut draft = self.saved.clone();
        let id = draft.next_id()?;
        draft.items.insert(
            position,
            Item {
                id,
                name: String::new(),
                target: Target::Separator,
            },
        );
        self.save(draft)
    }

    pub fn remove(&mut self, id: AppId) -> io::Result<()> {
        let mut draft = self.saved.clone();
        draft.items.remove(self.index(id)?);
        self.save(draft)
    }

    pub fn reorder(&mut self, id: AppId, boundary: usize) -> io::Result<()> {
        let index = self.index(id)?;
        let boundary = boundary.min(self.items().len());
        let destination = boundary - usize::from(boundary > index);
        if destination != index {
            let mut draft = self.saved.clone();
            let item = draft.items.remove(index);
            draft.items.insert(destination, item);
            self.save(draft)?;
        }
        Ok(())
    }

    fn index(&self, id: AppId) -> io::Result<usize> {
        self.items()
            .iter()
            .position(|item| item.id == id)
            .ok_or_else(|| io::Error::other("这个条目已移除"))
    }

    fn save(&mut self, mut draft: SavedApps) -> io::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("应用列表不可写，请检查本地配置后重启"))?;
        storage::write(path, "apps", &mut draft.state, |transaction| {
            transaction.execute("DELETE FROM pinned_apps", [])?;
            let mut insert = transaction.prepare(
                "INSERT INTO pinned_apps (id, path, name, position, kind)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (position, item) in draft.items.iter().enumerate() {
                let (kind, path) = match &item.target {
                    Target::Path(path) => ("path", storage::path_text(path)?),
                    Target::Builtin(BuiltinApp::ThisPc) => ("this-pc", ""),
                    Target::Builtin(BuiltinApp::Cmd) => ("cmd", ""),
                    Target::Separator => ("separator", ""),
                };
                insert.execute(params![item.id, path, item.name, position, kind])?;
            }
            Ok(())
        })?;
        self.saved = draft;
        Ok(())
    }
}

pub(crate) fn is_app_path(path: &Path) -> bool {
    path.is_absolute()
        && path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("lnk")
                || extension.eq_ignore_ascii_case("exe")
                || extension.eq_ignore_ascii_case("url")
        })
}

fn validate_path(path: &Path) -> io::Result<()> {
    if !is_app_path(path) {
        return Err(io::Error::other("需要 .lnk、.url 或 .exe 文件的完整路径"));
    }
    if !fs::metadata(path)?.is_file() {
        return Err(io::Error::other("目标必须是文件"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root =
                std::env::temp_dir().join(format!("xl-tools-{name}-{}-{now}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }

        fn file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, []).unwrap();
            path
        }

        fn catalog(&self) -> Catalog {
            Catalog::for_test(self.0.join(storage::DATABASE_FILE))
        }
    }

    #[test]
    fn legacy_apps_keep_their_ids_and_dock_changes_survive_reloading() {
        use crate::ui::Dock;

        let fixture = Fixture::new("dock-migration");
        let db = fixture.0.join(storage::DATABASE_FILE);
        let editor = fixture.file("Editor.exe");
        let connection = rusqlite::Connection::open(&db).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE collection_state (
                 name TEXT PRIMARY KEY, last_id INTEGER NOT NULL, revision INTEGER NOT NULL
             ) STRICT;
             INSERT INTO collection_state VALUES ('apps', 12, 1);
             CREATE TABLE pinned_apps (
                 id INTEGER PRIMARY KEY, path TEXT NOT NULL, name TEXT NOT NULL,
                 position INTEGER NOT NULL UNIQUE
             ) STRICT;",
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO pinned_apps VALUES (7, ?1, 'Editor', 0)",
                [storage::path_text(&editor).unwrap()],
            )
            .unwrap();
        drop(connection);

        let mut catalog = fixture.catalog();
        assert!(matches!(
            catalog.items()[0].target,
            Target::Builtin(BuiltinApp::ThisPc)
        ));
        assert!(matches!(
            catalog.items()[1].target,
            Target::Builtin(BuiltinApp::Cmd)
        ));
        assert!(matches!(catalog.items()[2].target, Target::Separator));
        assert_eq!(catalog.items()[3].id, 7);
        assert_eq!(
            catalog.get(7).unwrap().target.path(),
            Some(editor.as_path())
        );

        let pc = catalog.items()[0].id;
        let cmd = catalog.items()[1].id;
        let separator = catalog.items()[2].id;
        let dock = Dock::default();
        let initial_height = dock.height(&catalog);
        catalog.reorder(pc, catalog.items().len()).unwrap();
        catalog.edit(pc, "此电脑", None).unwrap();
        catalog.remove(cmd).unwrap();
        catalog.remove(separator).unwrap();
        assert!(dock.height(&catalog) < initial_height);
        let height_without_separator = dock.height(&catalog);
        catalog.insert_separator_after(Some(7)).unwrap();
        assert!(dock.height(&catalog) > height_without_separator);

        let mut reopened = fixture.catalog();
        assert_eq!(reopened.items().len(), 3);
        assert_eq!(reopened.items()[0].id, 7);
        assert!(matches!(reopened.items()[1].target, Target::Separator));
        assert_eq!(reopened.items()[2].id, pc);
        assert_eq!(reopened.items()[2].name, "此电脑");
        for id in [7, reopened.items()[1].id, pc] {
            reopened.remove(id).unwrap();
        }
        let mut reopened = fixture.catalog();
        assert!(reopened.items().is_empty());
        let empty_height = dock.height(&reopened);
        reopened.import([editor], None).unwrap();
        assert!(dock.height(&reopened) > empty_height);
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn mixed_import_reorder_edit_and_remove_survive_reload() {
        let fixture = Fixture::new("catalog");
        let exe = fixture.file("编辑器.exe");
        let link = fixture.file("Console Shortcut.lnk");
        let document = fixture.file("notes.txt");
        let mut catalog = fixture.catalog();
        let report = catalog
            .import(
                [
                    exe.clone(),
                    link.clone(),
                    fixture.0.join("编辑器.EXE"),
                    document,
                ],
                None,
            )
            .unwrap();
        assert_eq!(
            (report.added, report.duplicates, report.rejected.len()),
            (2, 1, 1)
        );
        let exe_id = catalog.items()[3..][0].id;
        let link_id = catalog.items()[3..][1].id;
        assert_eq!(report.last_existing, Some(exe_id));

        catalog.reorder(exe_id, catalog.items().len()).unwrap();
        let moved_link = fixture.0.join("Terminal.lnk");
        fs::rename(&link, &moved_link).unwrap();
        catalog
            .edit(link_id, "终端", Some(moved_link.clone()))
            .unwrap();
        let path = catalog.path.as_ref().unwrap();
        let saved = Catalog::read(path).unwrap();
        assert_eq!(
            saved.items[3..]
                .iter()
                .map(|app| app.id)
                .collect::<Vec<_>>(),
            [link_id, exe_id]
        );
        assert_eq!(saved.items[3..][0].name, "终端");
        assert_eq!(saved.items[3].target.path(), Some(moved_link.as_path()));

        catalog.remove(exe_id).unwrap();
        assert!(catalog.get(exe_id).is_none());
        assert!(exe.is_file());
        let mut reopened = Catalog {
            saved: Catalog::read(catalog.path.as_ref().unwrap()).unwrap(),
            path: catalog.path.clone(),
        };
        assert!(reopened.get(exe_id).is_none());
        reopened.import([exe], None).unwrap();
        assert!(reopened.items()[3..][1].id > link_id);
    }

    #[test]
    fn failed_persistence_keeps_in_memory_items_intact() {
        let fixture = Fixture::new("save-error");
        let exe = fixture.file("Editor.exe");
        let mut catalog = fixture.catalog();
        catalog.import([exe], None).unwrap();
        let id = catalog.items()[3..][0].id;
        let saved_path = catalog.path.clone().unwrap();
        let blocker = fixture.file("blocker");
        catalog.path = Some(blocker.join(storage::DATABASE_FILE));
        let error = catalog.remove(id).unwrap_err().to_string();
        assert!(error.contains("保存数据库"));
        assert!(error.contains(&blocker.display().to_string()));
        assert!(catalog.get(id).is_some());
        assert_eq!(Catalog::read(&saved_path).unwrap().items[3].id, id);
    }

    #[test]
    fn sqlite_keeps_collections_separate_and_rejects_stale_or_partial_writes() {
        let fixture = Fixture::new("shared-database");
        let legacy_apps = fixture.0.join("apps.json");
        let legacy_shelf = fixture.0.join("shelf.json");
        fs::write(&legacy_apps, b"legacy apps").unwrap();
        fs::write(&legacy_shelf, b"legacy shelf").unwrap();
        let mut catalog = fixture.catalog();
        let mut stale_catalog = fixture.catalog();
        let db_path = fixture.0.join(storage::DATABASE_FILE);
        let mut shelf = crate::shelf::Shelf::for_test(db_path.clone());
        assert!(catalog.items()[3..].is_empty());
        assert!(shelf.items().is_empty());
        let editor = fixture.file("Editor.exe");
        let terminal = fixture.file("Terminal.exe");

        shelf.import([editor.clone()]).unwrap();
        catalog.import([editor.clone()], None).unwrap();
        assert!(stale_catalog.import([terminal.clone()], None).is_err());
        assert!(stale_catalog.items()[3..].is_empty());

        let connection = rusqlite::Connection::open(&db_path).unwrap();
        connection
            .execute_batch(
                "CREATE TRIGGER reject_terminal BEFORE INSERT ON pinned_apps
                 WHEN NEW.name = 'Terminal'
                 BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
            )
            .unwrap();
        assert!(catalog.import([terminal.clone()], None).is_err());
        let reopened = fixture.catalog();
        assert_eq!(reopened.items()[3..].len(), 1);
        assert_eq!(reopened.items()[3].target.path(), Some(editor.as_path()));
        assert_eq!(catalog.items()[3..].len(), 1);

        connection
            .execute_batch("DROP TRIGGER reject_terminal")
            .unwrap();
        catalog.import([terminal], None).unwrap();
        assert_eq!(fixture.catalog().items()[3..].len(), 2);
        let reopened_shelf = crate::shelf::Shelf::for_test(db_path);
        assert_eq!(reopened_shelf.items().len(), 1);
        assert_eq!(reopened_shelf.items()[0].path, editor);
        assert_eq!(fs::read(legacy_apps).unwrap(), b"legacy apps");
        assert_eq!(fs::read(legacy_shelf).unwrap(), b"legacy shelf");
    }

    #[test]
    fn dragging_apps_over_dock_reserves_height_before_import() {
        use crate::{platform::AppDrops, ui::Dock};
        use eframe::egui::{self, Id, Pos2, Rect, pos2, vec2};

        let fixture = Fixture::new("dock-drag-hover");
        let editor = fixture.file("Editor.exe");
        let shortcut = fixture.file("Console.lnk");
        let notes = fixture.file("notes.txt");
        let mut catalog = fixture.catalog();
        let mut dock = Dock::default();
        let ctx = egui::Context::default();
        let first_id = catalog.items()[0].id;
        let draw = |dock: &mut Dock, catalog: &mut Catalog, drops: AppDrops| {
            let mut drops = drops;
            let mut first_row_top = 0.0;
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(76.0, 424.0))),
                    ..Default::default()
                },
                |ctx| {
                    dock.draw(ctx, catalog, 1.0, true, true, std::mem::take(&mut drops));
                    first_row_top = ctx
                        .read_response(Id::new(("pinned-app", first_id)))
                        .unwrap()
                        .rect
                        .top();
                },
            );
            first_row_top
        };
        let hover = || AppDrops {
            hovering: true,
            hovered_paths: vec![editor.clone(), shortcut.clone(), notes.clone()].into(),
            position: Some(pos2(38.0, 20.0)),
            ..Default::default()
        };
        let initial_top = draw(&mut dock, &mut catalog, AppDrops::default());
        let initial_height = dock.height(&catalog);
        let initial_count = catalog.items().len();
        let preview_top = draw(&mut dock, &mut catalog, hover());
        let preview_height = dock.height(&catalog);
        assert!(preview_height > initial_height);
        assert!(
            preview_top > initial_top,
            "existing first row should move down from {initial_top}, got {preview_top}"
        );
        assert_eq!(catalog.items().len(), initial_count);

        let canceled_top = draw(&mut dock, &mut catalog, AppDrops::default());
        assert_eq!(dock.height(&catalog), initial_height);
        assert_eq!(canceled_top, initial_top);

        draw(&mut dock, &mut catalog, hover());
        draw(
            &mut dock,
            &mut catalog,
            AppDrops {
                position: Some(pos2(38.0, 20.0)),
                paths: vec![editor.clone(), shortcut.clone()],
                ..Default::default()
            },
        );
        assert_eq!(catalog.items().len(), initial_count + 2);
        assert_eq!(dock.height(&catalog), preview_height);
        assert_eq!(catalog.items()[0].target.path(), Some(editor.as_path()));
        assert_eq!(catalog.items()[1].target.path(), Some(shortcut.as_path()));
        assert_eq!(catalog.items()[2].id, first_id);
    }

    #[test]
    fn dock_drop_click_and_drag_use_the_same_app_ids() {
        use crate::ui::{Action, Dock};
        use eframe::egui::{self, Event, Id, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};

        let fixture = Fixture::new("dock");
        let exe = fixture.file("Editor.exe");
        let link = fixture.file("Terminal.lnk");
        let mut catalog = fixture.catalog();
        let mut dock = Dock::default();
        let ctx = egui::Context::default();
        let frame = |dock: &mut Dock, catalog: &mut Catalog, events, paths: Vec<PathBuf>| {
            let mut action = None;
            let mut drops = crate::platform::AppDrops {
                paths,
                ..Default::default()
            };
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(76.0, 424.0))),
                    events,
                    ..Default::default()
                },
                |ctx| action = dock.draw(ctx, catalog, 1.0, true, true, std::mem::take(&mut drops)),
            );
            action
        };
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&mut dock, &mut catalog, vec![], vec![exe, link]);
        let first_id = catalog.items()[3..][0].id;
        let second_id = catalog.items()[3..][1].id;
        let row = |id| ctx.read_response(Id::new(("pinned-app", id))).unwrap().rect;
        let start = row(first_id).center();
        frame(
            &mut dock,
            &mut catalog,
            vec![Event::PointerMoved(start), button(start, true)],
            vec![],
        );
        let clicked = frame(&mut dock, &mut catalog, vec![button(start, false)], vec![]);
        assert!(matches!(clicked, Some(Action::OpenApp(id)) if id == first_id));

        let end = pos2(start.x, row(second_id).bottom() - 2.0);
        frame(&mut dock, &mut catalog, vec![button(start, true)], vec![]);
        frame(
            &mut dock,
            &mut catalog,
            vec![Event::PointerMoved(end)],
            vec![],
        );
        frame(&mut dock, &mut catalog, vec![button(end, false)], vec![]);
        assert_eq!(catalog.items()[3..][0].id, second_id);

        let start = row(second_id).center();
        let outside = pos2(280.0, start.y);
        frame(
            &mut dock,
            &mut catalog,
            vec![Event::PointerMoved(start), button(start, true)],
            vec![],
        );
        frame(
            &mut dock,
            &mut catalog,
            vec![Event::PointerMoved(outside)],
            vec![],
        );
        frame(
            &mut dock,
            &mut catalog,
            vec![button(outside, false)],
            vec![],
        );
        assert_eq!(catalog.items()[3..][0].id, second_id);
        assert_eq!(catalog.items()[3..].len(), 2);

        // Dragging below the list no longer removes the app; only right-click removal unpins.
        let start = row(second_id).center();
        let below_list = pos2(start.x, 424.0 - 4.0);
        frame(
            &mut dock,
            &mut catalog,
            vec![Event::PointerMoved(start), button(start, true)],
            vec![],
        );
        frame(
            &mut dock,
            &mut catalog,
            vec![Event::PointerMoved(below_list)],
            vec![],
        );
        frame(
            &mut dock,
            &mut catalog,
            vec![button(below_list, false)],
            vec![],
        );
        assert!(catalog.get(second_id).is_some());
        assert_eq!(catalog.items()[3..][0].id, second_id);

        // Right-clicking opens the management popup and unpin removes the app.
        let target = row(second_id).center();
        let right_button = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut dock,
            &mut catalog,
            vec![Event::PointerMoved(target), right_button(target, true)],
            vec![],
        );
        frame(
            &mut dock,
            &mut catalog,
            vec![right_button(target, false)],
            vec![],
        );
        assert!(dock.has_panel());
        assert!(dock.remove_app(&mut catalog, second_id));
        assert!(catalog.get(second_id).is_none());
        assert_eq!(catalog.items()[3..][0].id, first_id);
    }
}
