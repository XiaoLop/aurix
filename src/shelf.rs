use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::platform;

pub type ShelfItemId = u64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShelfItemKind {
    Folder,
    File,
}

impl ShelfItemKind {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "文件夹",
            Self::File => "文件",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShelfItem {
    pub id: ShelfItemId,
    pub path: PathBuf,
    pub kind: ShelfItemKind,
    pub name: String,
}

impl ShelfItem {
    pub fn exists(&self) -> bool {
        self.path.exists()
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct SavedShelf {
    last_id: ShelfItemId,
    items: Vec<ShelfItem>,
}

pub struct Shelf {
    path: Option<PathBuf>,
    saved: SavedShelf,
}

#[derive(Default, Debug)]
pub struct ShelfImportReport {
    pub added: usize,
    pub duplicates: usize,
    pub last_existing: Option<ShelfItemId>,
    pub rejected: Vec<String>,
}

impl Shelf {
    pub fn load() -> (Self, Option<String>) {
        let path = crate::platform::data_dir().map(|dir| dir.join("shelf.json"));
        let loaded = path
            .as_deref()
            .map_or_else(|| Err(io::Error::other("找不到 LOCALAPPDATA")), Self::read);
        match loaded {
            Ok(saved) => (Self { path, saved }, None),
            Err(error) => (
                Self {
                    path: None,
                    saved: SavedShelf::default(),
                },
                Some(format!("无法读取资源架数据：{error}")),
            ),
        }
    }

    #[cfg(test)]
    pub fn for_test(path: PathBuf) -> Self {
        Self {
            path: Some(path),
            saved: SavedShelf::default(),
        }
    }

    fn read(path: &Path) -> io::Result<SavedShelf> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(SavedShelf::default());
            }
            Err(error) => return Err(error),
        };
        let saved: SavedShelf = serde_json::from_reader(BufReader::new(file))?;
        let mut ids = HashSet::new();
        if saved.items.iter().any(|item| {
            item.id == 0
                || item.id > saved.last_id
                || !ids.insert(item.id)
                || item.name.trim().is_empty()
                || !item.path.is_absolute()
        }) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "资源架数据包含无效条目",
            ));
        }
        Ok(saved)
    }

    pub fn items(&self) -> &[ShelfItem] {
        &self.saved.items
    }

    pub fn folders(&self) -> Vec<&ShelfItem> {
        self.items()
            .iter()
            .filter(|item| item.kind == ShelfItemKind::Folder)
            .collect()
    }

    pub fn files(&self) -> Vec<&ShelfItem> {
        self.items()
            .iter()
            .filter(|item| item.kind == ShelfItemKind::File)
            .collect()
    }

    pub fn get(&self, id: ShelfItemId) -> Option<&ShelfItem> {
        self.items().iter().find(|item| item.id == id)
    }

    pub fn import(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
    ) -> io::Result<ShelfImportReport> {
        let mut draft = self.saved.clone();
        let mut report = ShelfImportReport::default();

        for path in paths {
            // Canonical absolute representation
            let path = if path.is_absolute() {
                path
            } else {
                match std::path::absolute(&path) {
                    Ok(abs) => abs,
                    Err(error) => {
                        report.rejected.push(format!("{}：{error}", path.display()));
                        continue;
                    }
                }
            };

            // Deduplication by path
            if let Some(existing) = draft
                .items
                .iter()
                .find(|item| platform::same_path(&item.path, &path))
            {
                report.duplicates += 1;
                report.last_existing = Some(existing.id);
                continue;
            }

            // Must exist at the time of import
            let metadata = match fs::metadata(&path) {
                Ok(meta) => meta,
                Err(error) => {
                    report.rejected.push(format!("{}：{error}", path.display()));
                    continue;
                }
            };

            let is_dir = if metadata.is_dir() {
                true
            } else if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")) {
                crate::platform::resolve_shortcut(&path)
                    .as_deref()
                    .is_some_and(|target| target.is_dir())
            } else {
                false
            };

            let kind = if is_dir {
                ShelfItemKind::Folder
            } else {
                ShelfItemKind::File
            };

            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| path.display().to_string());

            draft.last_id = draft
                .last_id
                .checked_add(1)
                .ok_or_else(|| io::Error::other("条目 ID 已用尽"))?;

            draft.items.push(ShelfItem {
                id: draft.last_id,
                path,
                kind,
                name,
            });
            report.added += 1;
        }

        if report.added != 0 {
            self.save(draft)?;
        }
        Ok(report)
    }

    pub fn edit(&mut self, id: ShelfItemId, name: &str, path: PathBuf) -> io::Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Err(io::Error::other("名称不能为空"));
        }
        if !path.is_absolute() {
            return Err(io::Error::other("路径必须是绝对路径"));
        }
        let mut draft = self.saved.clone();
        let index = self.index(id)?;
        if draft.items[index].path != path {
            if draft
                .items
                .iter()
                .any(|item| item.id != id && platform::same_path(&item.path, &path))
            {
                return Err(io::Error::other("这个路径已被固定"));
            }
        }

        let kind = if path.is_dir() {
            ShelfItemKind::Folder
        } else if path.is_file() {
            ShelfItemKind::File
        } else {
            // Target might not currently exist on disk if moved; keep current kind or infer
            if path.extension().is_some() {
                ShelfItemKind::File
            } else {
                draft.items[index].kind
            }
        };

        draft.items[index].name = name.into();
        draft.items[index].path = path;
        draft.items[index].kind = kind;
        self.save(draft)
    }

    pub fn remove(&mut self, id: ShelfItemId) -> io::Result<()> {
        let mut draft = self.saved.clone();
        draft.items.remove(self.index(id)?);
        self.save(draft)
    }

    #[allow(dead_code)]
    pub fn reorder(&mut self, id: ShelfItemId, boundary: usize) -> io::Result<()> {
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

    pub fn reorder_kind(&mut self, id: ShelfItemId, boundary: usize) -> io::Result<()> {
        let index = self.index(id)?;
        let kind = self.saved.items[index].kind;
        let kind_items: Vec<(usize, ShelfItemId)> = self
            .saved
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.kind == kind)
            .map(|(i, item)| (i, item.id))
            .collect();
        let Some(current_kind_pos) = kind_items.iter().position(|(_, item_id)| *item_id == id) else {
            return Ok(());
        };
        let boundary = boundary.min(kind_items.len());
        let dest_kind_pos = boundary - usize::from(boundary > current_kind_pos);
        if dest_kind_pos != current_kind_pos {
            let mut draft = self.saved.clone();
            let item = draft.items.remove(index);
            let target_ref_idx = kind_items[dest_kind_pos].0;
            let insert_idx = if index < target_ref_idx {
                target_ref_idx
            } else {
                target_ref_idx
            };
            draft.items.insert(insert_idx, item);
            self.save(draft)?;
        }
        Ok(())
    }

    fn index(&self, id: ShelfItemId) -> io::Result<usize> {
        self.items()
            .iter()
            .position(|item| item.id == id)
            .ok_or_else(|| io::Error::other("该条目不存在或已取消固定"))
    }

    fn save(&mut self, draft: SavedShelf) -> io::Result<()> {
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("资源架配置路径不可写，请检查本地配置后重启"))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| save_error("创建配置目录", parent, error))?;
        }
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let temporary = path.with_extension(format!("{}-{timestamp}.tmp", std::process::id()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| save_error("创建临时配置", &temporary, error))?;
        let written = (|| -> io::Result<()> {
            serde_json::to_writer_pretty(&mut file, &draft)
                .map_err(|error| save_error("写入临时配置", &temporary, error.into()))?;
            file.write_all(b"\n")
                .map_err(|error| save_error("写入临时配置", &temporary, error))?;
            file.sync_all()
                .map_err(|error| save_error("同步临时配置", &temporary, error))
        })();
        drop(file);
        if let Err(error) = written.and_then(|()| {
            fs::rename(&temporary, path).map_err(|error| save_error("替换资源架配置", path, error))
        }) {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
        self.saved = draft;
        Ok(())
    }
}

fn save_error(operation: &str, path: &Path, error: io::Error) -> io::Error {
    io::Error::new(
        error.kind(),
        format!("{operation}失败\n{}\n{error}", path.display()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);

    impl Fixture {
        fn new(name: &str) -> Self {
            let directory = std::env::temp_dir().join(format!("xl-tools-shelf-test-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&directory);
            fs::create_dir_all(&directory).unwrap();
            Self(directory)
        }

        fn shelf(&self) -> Shelf {
            Shelf {
                path: Some(self.0.join("shelf.json")),
                saved: SavedShelf::default(),
            }
        }

        fn create_file(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(&path, b"content").unwrap();
            path
        }

        fn create_dir(&self, relative: &str) -> PathBuf {
            let path = self.0.join(relative);
            fs::create_dir_all(&path).unwrap();
            path
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn import_files_and_folders_with_dedup_and_reorder() {
        let fixture = Fixture::new("import-test");
        let file_a = fixture.create_file("测试 文档 1.txt");
        let dir_b = fixture.create_dir("项目 目录");
        let file_c = fixture.create_file("readme.md");

        let mut shelf = fixture.shelf();

        // Batch import
        let report = shelf
            .import(vec![file_a.clone(), dir_b.clone(), file_c.clone()])
            .unwrap();
        assert_eq!(report.added, 3);
        assert_eq!(report.duplicates, 0);
        assert_eq!(shelf.items().len(), 3);
        assert_eq!(shelf.items()[0].kind, ShelfItemKind::File);
        assert_eq!(shelf.items()[1].kind, ShelfItemKind::Folder);
        assert_eq!(shelf.items()[2].kind, ShelfItemKind::File);

        // Deduplication test
        let report_dup = shelf.import(vec![file_a.clone(), dir_b.clone()]).unwrap();
        assert_eq!(report_dup.added, 0);
        assert_eq!(report_dup.duplicates, 2);

        // Edit
        let id_a = shelf.items()[0].id;
        shelf.edit(id_a, "重命名文档", file_a.clone()).unwrap();
        assert_eq!(shelf.get(id_a).unwrap().name, "重命名文档");

        // Reorder: move third item to top
        let id_c = shelf.items()[2].id;
        shelf.reorder(id_c, 0).unwrap();
        assert_eq!(shelf.items()[0].id, id_c);

        // Reload from disk
        let saved_shelf = Shelf::read(&fixture.0.join("shelf.json")).unwrap();
        assert_eq!(saved_shelf.items.len(), 3);
        assert_eq!(saved_shelf.items[0].id, id_c);
        assert_eq!(saved_shelf.items[1].name, "重命名文档");

        // Remove
        shelf.remove(id_a).unwrap();
        assert_eq!(shelf.items().len(), 2);
        assert!(shelf.get(id_a).is_none());
        // Physical file must still exist!
        assert!(file_a.exists());
    }

    #[test]
    fn edit_allows_updating_moved_or_non_existing_target() {
        let fixture = Fixture::new("edit-moved");
        let file = fixture.create_file("original.txt");
        let mut shelf = fixture.shelf();
        shelf.import([file.clone()]).unwrap();
        let id = shelf.items()[0].id;

        // Move the file on disk
        let target = fixture.0.join("moved.txt");
        fs::rename(&file, &target).unwrap();
        assert!(!file.exists());

        // Update path in shelf
        shelf.edit(id, "更新后的文件", target.clone()).unwrap();
        assert_eq!(shelf.get(id).unwrap().path, target);
        assert!(shelf.get(id).unwrap().exists());
    }
}
