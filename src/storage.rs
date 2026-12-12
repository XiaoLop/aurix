use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use rusqlite::{
    Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior, params,
};

pub mod search_usage;

pub const DATABASE_FILE: &str = "aurix.db";
pub const LEGACY_DATABASE_FILE: &str = "xl-tools.db";

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS collection_state (
        name TEXT PRIMARY KEY,
        last_id INTEGER NOT NULL CHECK (last_id >= 0),
        revision INTEGER NOT NULL CHECK (revision >= 0)
    ) STRICT;
    CREATE TABLE IF NOT EXISTS shelf_items (
        id INTEGER PRIMARY KEY CHECK (id > 0),
        path TEXT NOT NULL,
        name TEXT NOT NULL,
        kind TEXT NOT NULL CHECK (kind IN ('folder', 'file')),
        position INTEGER NOT NULL UNIQUE CHECK (position >= 0)
    ) STRICT;
    INSERT OR IGNORE INTO collection_state VALUES ('apps', 0, 0), ('shelf', 0, 0);
";

#[derive(Clone, Default)]
pub struct CollectionState {
    pub last_id: u64,
    revision: i64,
}

pub fn database_path() -> Option<PathBuf> {
    crate::platform::data_dir().map(|directory| {
        let current = directory.join(DATABASE_FILE);
        let legacy = directory.join(LEGACY_DATABASE_FILE);
        if !current.exists() && legacy.is_file() {
            legacy
        } else {
            current
        }
    })
}

fn open_database(path: &Path) -> io::Result<Connection> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("创建配置目录失败\n{}\n{error}", parent.display()),
            )
        })?;
    }
    let map_error = |error| database_error("打开数据库", path, error);
    let connection = Connection::open(path).map_err(map_error)?;
    connection
        .busy_timeout(Duration::from_millis(500))
        .map_err(map_error)?;
    Ok(connection)
}

pub struct Settings {
    path: PathBuf,
    connection: Connection,
}

impl Settings {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let connection = open_database(&path)?;
        connection
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS settings (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 ) STRICT;
                 DELETE FROM settings WHERE key = 'appearance.system_usage';",
            )
            .map_err(|error| database_error("初始化设置", &path, error))?;
        Ok(Self { path, connection })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self, key: &str) -> io::Result<Option<String>> {
        self.connection
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|error| database_error("读取设置", &self.path, error))
    }

    pub fn save(&mut self, values: &[(&str, &str)]) -> io::Result<()> {
        let result = (|| {
            let transaction = self
                .connection
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            for &(key, value) in values {
                transaction.execute(
                    "INSERT INTO settings VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )?;
            }
            transaction.commit()
        })();
        result.map_err(|error| database_error("保存设置", &self.path, error))
    }
}

pub fn read<T>(
    path: &Path,
    collection: &str,
    read_items: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<T>,
) -> io::Result<(CollectionState, T)> {
    let mut connection = open_database(path)?;
    let result = (|| {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(SCHEMA)?;
        let version: i64 =
            transaction.pragma_query_value(None, "user_version", |row| row.get(0))?;
        if version == 0 {
            transaction.execute_batch(
                "CREATE TABLE IF NOT EXISTS pinned_apps (
                     id INTEGER PRIMARY KEY CHECK (id > 0),
                     path TEXT NOT NULL,
                     name TEXT NOT NULL,
                     position INTEGER NOT NULL UNIQUE CHECK (position >= 0)
                 ) STRICT;
                 ALTER TABLE pinned_apps RENAME TO legacy_pinned_apps;
                 CREATE TABLE pinned_apps (
                     id INTEGER PRIMARY KEY CHECK (id > 0),
                     path TEXT NOT NULL,
                     name TEXT NOT NULL,
                     position INTEGER NOT NULL UNIQUE CHECK (position >= 0),
                     kind TEXT NOT NULL CHECK (kind IN ('path', 'this-pc', 'cmd', 'separator'))
                 ) STRICT;
                 INSERT INTO pinned_apps (id, path, name, position, kind)
                     SELECT id, path, name, ROW_NUMBER() OVER (ORDER BY position) + 2, 'path'
                     FROM legacy_pinned_apps;
                 INSERT INTO pinned_apps (id, path, name, position, kind)
                     SELECT last_id + 1, '', '我的电脑', 0, 'this-pc'
                     FROM collection_state WHERE name = 'apps'
                     UNION ALL
                     SELECT last_id + 2, '', 'CMD 终端', 1, 'cmd'
                     FROM collection_state WHERE name = 'apps'
                     UNION ALL
                     SELECT last_id + 3, '', '', 2, 'separator'
                     FROM collection_state WHERE name = 'apps';
                 UPDATE collection_state SET last_id = last_id + 3, revision = revision + 1
                     WHERE name = 'apps';
                 DROP TABLE legacy_pinned_apps;
                 PRAGMA user_version = 1;",
            )?;
        }
        let state = transaction.query_row(
            "SELECT last_id, revision FROM collection_state WHERE name = ?1",
            [collection],
            |row| {
                Ok(CollectionState {
                    last_id: row.get(0)?,
                    revision: row.get(1)?,
                })
            },
        )?;
        let items = read_items(&transaction)?;
        transaction.commit()?;
        Ok((state, items))
    })();
    result.map_err(|error: rusqlite::Error| database_error("读取数据库", path, error))
}

pub fn write(
    path: &Path,
    collection: &str,
    state: &mut CollectionState,
    write_items: impl FnOnce(&Transaction<'_>) -> rusqlite::Result<()>,
) -> io::Result<()> {
    let map_error = |error| database_error("保存数据库", path, error);
    let mut connection =
        Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE).map_err(map_error)?;
    connection
        .busy_timeout(Duration::from_millis(500))
        .map_err(map_error)?;
    let transaction = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(map_error)?;
    let revision = state
        .revision
        .checked_add(1)
        .ok_or_else(|| io::Error::other("数据版本已用尽"))?;
    let updated = transaction
        .execute(
            "UPDATE collection_state SET last_id = ?1, revision = ?2
             WHERE name = ?3 AND revision = ?4",
            params![state.last_id, revision, collection, state.revision],
        )
        .map_err(map_error)?;
    if updated == 0 {
        return Err(io::Error::other("数据已被其他实例更新，请重启后重试"));
    }
    write_items(&transaction).map_err(map_error)?;
    transaction.commit().map_err(map_error)?;
    state.revision = revision;
    Ok(())
}

pub fn path_text(path: &Path) -> rusqlite::Result<&str> {
    path.to_str().ok_or_else(|| {
        rusqlite::Error::ToSqlConversionFailure(Box::new(io::Error::new(
            io::ErrorKind::InvalidData,
            "路径包含无效 Unicode",
        )))
    })
}

fn database_error(operation: &str, path: &Path, error: rusqlite::Error) -> io::Error {
    io::Error::other(format!("{operation}失败\n{}\n{error}", path.display()))
}

#[cfg(test)]
#[test]
fn settings_persist_in_fresh_and_existing_databases() {
    let directory = std::env::temp_dir().join(format!("aurix-settings-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let fresh = directory.join(DATABASE_FILE);
    let existing = directory.join(LEGACY_DATABASE_FILE);
    let fixture = Connection::open(&existing).unwrap();
    fixture
        .execute_batch(
            "CREATE TABLE synthetic_existing (data TEXT);
        INSERT INTO synthetic_existing VALUES ('keep me');
        PRAGMA user_version = 1;",
        )
        .unwrap();
    for path in [&fresh, &existing] {
        let mut settings = Settings::open(path.to_path_buf()).unwrap();
        assert_eq!(settings.get("missing").unwrap(), None);
        settings
            .save(&[("example", "first"), ("other", "keep")])
            .unwrap();
        settings.save(&[("example", "updated")]).unwrap();
        drop(settings);
        let reopened = Settings::open(path.to_path_buf()).unwrap();
        assert_eq!(reopened.get("example").unwrap().as_deref(), Some("updated"));
        assert_eq!(reopened.get("other").unwrap().as_deref(), Some("keep"));
    }
    let existing_value: String = fixture
        .query_row("SELECT data FROM synthetic_existing", [], |row| row.get(0))
        .unwrap();
    assert_eq!(existing_value, "keep me");
    drop(fixture);
    fs::remove_file(fresh).unwrap();
    fs::remove_file(existing).unwrap();
    fs::remove_dir(directory).unwrap();
}
