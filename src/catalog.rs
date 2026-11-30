use std::{
    fs, io,
    path::{Path, PathBuf},
};

use rusqlite::params;

use crate::{
    platform,
    storage::{self, CollectionState},
};

pub type AppId = u64;

#[derive(Clone)]
pub struct App {
    pub id: AppId,
    pub path: PathBuf,
    pub name: String,
}

#[derive(Clone, Default)]
struct SavedApps {
    state: CollectionState,
    apps: Vec<App>,
}

pub struct Catalog {
    path: Option<PathBuf>,
    saved: SavedApps,
}

#[derive(Default)]
pub struct ImportReport {
    pub added: usize,
    pub duplicates: usize,
    pub last_existing: Option<AppId>,
    pub rejected: Vec<String>,
}

impl Catalog {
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
        let (state, apps) = storage::read(path, "apps", |transaction| {
            let mut statement =
                transaction.prepare("SELECT id, path, name FROM pinned_apps ORDER BY position")?;
            statement
                .query_map([], |row| {
                    Ok(App {
                        id: row.get(0)?,
                        path: PathBuf::from(row.get::<_, String>(1)?),
                        name: row.get(2)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        if apps.iter().any(|app| {
            app.id > state.last_id || app.name.trim().is_empty() || !is_app_path(&app.path)
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "应用列表包含无效条目",
            ));
        }
        Ok(SavedApps { state, apps })
    }

    pub fn apps(&self) -> &[App] {
        &self.saved.apps
    }

    pub fn get(&self, id: AppId) -> Option<&App> {
        self.apps().iter().find(|app| app.id == id)
    }

    pub fn import(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> io::Result<ImportReport> {
        let mut draft = self.saved.clone();
        let mut report = ImportReport::default();
        for path in paths {
            if let Some(app) = draft
                .apps
                .iter()
                .find(|app| platform::same_path(&app.path, &path))
            {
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
            draft.state.last_id = draft
                .state
                .last_id
                .checked_add(1)
                .ok_or_else(|| io::Error::other("应用 ID 已用尽"))?;
            draft.apps.push(App {
                id: draft.state.last_id,
                path,
                name,
            });
            report.added += 1;
        }
        if report.added != 0 {
            self.save(draft)?;
        }
        Ok(report)
    }

    pub fn edit(&mut self, id: AppId, name: &str, path: PathBuf) -> io::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(io::Error::other("名称不能为空"));
        }
        let mut draft = self.saved.clone();
        let index = self.index(id)?;
        if draft.apps[index].path != path {
            validate_path(&path)?;
            if draft
                .apps
                .iter()
                .any(|app| app.id != id && platform::same_path(&app.path, &path))
            {
                return Err(io::Error::other("这个路径已固定"));
            }
        }
        draft.apps[index].name = name.into();
        draft.apps[index].path = path;
        self.save(draft)
    }

    pub fn remove(&mut self, id: AppId) -> io::Result<()> {
        let mut draft = self.saved.clone();
        draft.apps.remove(self.index(id)?);
        self.save(draft)
    }

    pub fn reorder(&mut self, id: AppId, boundary: usize) -> io::Result<()> {
        let index = self.index(id)?;
        let boundary = boundary.min(self.apps().len());
        let destination = boundary - usize::from(boundary > index);
        if destination != index {
            let mut draft = self.saved.clone();
            let app = draft.apps.remove(index);
            draft.apps.insert(destination, app);
            self.save(draft)?;
        }
        Ok(())
    }

    fn index(&self, id: AppId) -> io::Result<usize> {
        self.apps()
            .iter()
            .position(|app| app.id == id)
            .ok_or_else(|| io::Error::other("这个应用已取消固定"))
    }

    fn save(&mut self, mut draft: SavedApps) -> io::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("应用列表不可写，请检查本地配置后重启"))?;
        storage::write(path, "apps", &mut draft.state, |transaction| {
            transaction.execute("DELETE FROM pinned_apps", [])?;
            let mut insert = transaction.prepare(
                "INSERT INTO pinned_apps (id, path, name, position) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (position, app) in draft.apps.iter().enumerate() {
                insert.execute(params![
                    app.id,
                    storage::path_text(&app.path)?,
                    app.name,
                    position
                ])?;
            }
            Ok(())
        })?;
        self.saved = draft;
        Ok(())
    }
}

fn is_app_path(path: &Path) -> bool {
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
            let path = self.0.join(storage::DATABASE_FILE);
            Catalog {
                saved: Catalog::read(&path).unwrap(),
                path: Some(path),
            }
        }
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
            .import([
                exe.clone(),
                link.clone(),
                fixture.0.join("编辑器.EXE"),
                document,
            ])
            .unwrap();
        assert_eq!(
            (report.added, report.duplicates, report.rejected.len()),
            (2, 1, 1)
        );
        let exe_id = catalog.apps()[0].id;
        let link_id = catalog.apps()[1].id;
        assert_eq!(report.last_existing, Some(exe_id));

        catalog.reorder(exe_id, 2).unwrap();
        let moved_link = fixture.0.join("Terminal.lnk");
        fs::rename(&link, &moved_link).unwrap();
        catalog.edit(link_id, "终端", moved_link.clone()).unwrap();
        let path = catalog.path.as_ref().unwrap();
        let saved = Catalog::read(path).unwrap();
        assert_eq!(
            saved.apps.iter().map(|app| app.id).collect::<Vec<_>>(),
            [link_id, exe_id]
        );
        assert_eq!(saved.apps[0].name, "终端");
        assert_eq!(saved.apps[0].path, moved_link);

        catalog.remove(exe_id).unwrap();
        assert!(catalog.get(exe_id).is_none());
        assert!(exe.is_file());
        let mut reopened = Catalog {
            saved: Catalog::read(catalog.path.as_ref().unwrap()).unwrap(),
            path: catalog.path.clone(),
        };
        assert!(reopened.get(exe_id).is_none());
        reopened.import([exe]).unwrap();
        assert!(reopened.apps()[1].id > link_id);
    }

    #[test]
    fn failed_persistence_keeps_in_memory_items_intact() {
        let fixture = Fixture::new("save-error");
        let exe = fixture.file("Editor.exe");
        let mut catalog = fixture.catalog();
        catalog.import([exe]).unwrap();
        let id = catalog.apps()[0].id;
        let saved_path = catalog.path.clone().unwrap();
        let blocker = fixture.file("blocker");
        catalog.path = Some(blocker.join(storage::DATABASE_FILE));
        let error = catalog.remove(id).unwrap_err().to_string();
        assert!(error.contains("保存数据库"));
        assert!(error.contains(&blocker.display().to_string()));
        assert!(catalog.get(id).is_some());
        assert_eq!(Catalog::read(&saved_path).unwrap().apps[0].id, id);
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
        assert!(catalog.apps().is_empty());
        assert!(shelf.items().is_empty());
        let editor = fixture.file("Editor.exe");
        let terminal = fixture.file("Terminal.exe");

        shelf.import([editor.clone()]).unwrap();
        catalog.import([editor.clone()]).unwrap();
        assert!(stale_catalog.import([terminal.clone()]).is_err());
        assert!(stale_catalog.apps().is_empty());

        let connection = rusqlite::Connection::open(&db_path).unwrap();
        connection
            .execute_batch(
                "CREATE TRIGGER reject_terminal BEFORE INSERT ON pinned_apps
                 WHEN NEW.name = 'Terminal'
                 BEGIN SELECT RAISE(ABORT, 'test failure'); END;",
            )
            .unwrap();
        assert!(catalog.import([terminal.clone()]).is_err());
        let reopened = fixture.catalog();
        assert_eq!(reopened.apps().len(), 1);
        assert_eq!(reopened.apps()[0].path, editor);
        assert_eq!(catalog.apps().len(), 1);

        connection
            .execute_batch("DROP TRIGGER reject_terminal")
            .unwrap();
        catalog.import([terminal]).unwrap();
        assert_eq!(fixture.catalog().apps().len(), 2);
        let reopened_shelf = crate::shelf::Shelf::for_test(db_path);
        assert_eq!(reopened_shelf.items().len(), 1);
        assert_eq!(reopened_shelf.items()[0].path, editor);
        assert_eq!(fs::read(legacy_apps).unwrap(), b"legacy apps");
        assert_eq!(fs::read(legacy_shelf).unwrap(), b"legacy shelf");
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
        let first_id = catalog.apps()[0].id;
        let second_id = catalog.apps()[1].id;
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
        assert_eq!(catalog.apps()[0].id, second_id);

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
        assert_eq!(catalog.apps()[0].id, second_id);
        assert_eq!(catalog.apps().len(), 2);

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
        assert_eq!(catalog.apps()[0].id, second_id);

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
        assert_eq!(catalog.apps()[0].id, first_id);
    }
}
