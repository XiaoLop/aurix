use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, params};

#[derive(Default)]
pub struct SearchUsage {
    database: Option<(PathBuf, Connection)>,
    entries: HashMap<String, Entry>,
}

#[derive(Clone, Copy)]
struct Entry {
    launch_count: u64,
    last_used: u64,
}

impl SearchUsage {
    pub fn open(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let open = || -> rusqlite::Result<_> {
            let connection = Connection::open(path)?;
            connection.busy_timeout(Duration::from_millis(500))?;
            connection.execute_batch(
                "CREATE TABLE IF NOT EXISTS search_usage (
                     target_key TEXT PRIMARY KEY,
                     launch_count INTEGER NOT NULL CHECK (launch_count > 0),
                     last_used INTEGER NOT NULL CHECK (last_used >= 0)
                 ) STRICT;",
            )?;
            let mut statement = connection
                .prepare("SELECT target_key, launch_count, last_used FROM search_usage")?;
            let entries = statement
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        Entry {
                            launch_count: row.get(1)?,
                            last_used: row.get(2)?,
                        },
                    ))
                })?
                .collect::<rusqlite::Result<_>>()?;
            drop(statement);
            Ok(Self {
                database: Some((path.to_owned(), connection)),
                entries,
            })
        };
        open().map_err(|error| super::database_error("读取搜索使用记录", path, error))
    }

    pub fn record(&mut self, key: String, now: u64) -> io::Result<()> {
        let entry = if let Some((path, connection)) = &self.database {
            connection.query_row(
                "INSERT INTO search_usage (target_key, launch_count, last_used) VALUES (?1, 1, ?2)
                 ON CONFLICT (target_key) DO UPDATE SET
                     launch_count = MIN(search_usage.launch_count, 9223372036854775806) + 1,
                     last_used = MAX(search_usage.last_used, excluded.last_used)
                 RETURNING launch_count, last_used",
                params![key, now],
                |row| Ok(Entry { launch_count: row.get(0)?, last_used: row.get(1)? }),
            ).map_err(|error| super::database_error("保存搜索使用记录", path, error))?
        } else if let Some(previous) = self.entries.get(&key) {
            Entry {
                launch_count: previous.launch_count.saturating_add(1),
                last_used: previous.last_used.max(now),
            }
        } else {
            Entry {
                launch_count: 1,
                last_used: now,
            }
        };
        self.entries.insert(key, entry);
        Ok(())
    }

    pub fn boost(&self, key: &str, now: u64) -> usize {
        let Some(entry) = self.entries.get(key) else {
            return 0;
        };
        const DAY: u64 = 24 * 60 * 60;
        let days = now.saturating_sub(entry.last_used) / DAY;
        let recency = match days {
            0 => 8,
            1..=6 => 5,
            7..=29 => 2,
            _ => 0,
        };
        let frequency = (1 + entry.launch_count.ilog2()).min(8) as usize;
        recency + frequency
    }
}

pub fn timestamp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_persists_and_updates_atomically_when_two_connections_record_launches() {
        let directory = std::env::temp_dir().join(format!(
            "aurix-search-usage-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let path = directory.join(crate::storage::DATABASE_FILE);
        fs::create_dir_all(&directory).unwrap();
        Connection::open(&path).unwrap().execute_batch(
            "CREATE TABLE fixture (data TEXT); INSERT INTO fixture VALUES ('existing'); PRAGMA user_version = 1;",
        ).unwrap();

        let mut first = SearchUsage::open(&path).unwrap();
        let mut second = SearchUsage::open(&path).unwrap();
        let app = "app:shortcut:fixture.lnk";
        let command = "command:fixture/command";
        let now = 90 * 24 * 60 * 60;
        first.record(app.into(), now).unwrap();
        second.record(app.into(), now - 1).unwrap();
        second
            .record(command.into(), now - 40 * 24 * 60 * 60)
            .unwrap();
        drop((first, second));

        let reopened = SearchUsage::open(&path).unwrap();
        assert_eq!(reopened.entries[app].last_used, now);
        assert_eq!(reopened.entries[app].launch_count, 2);
        assert_eq!(reopened.entries[command].launch_count, 1);
        assert!(reopened.boost(app, now) > reopened.boost(command, now));
        assert_eq!(reopened.boost("missing", now), 0);
        let (_, connection) = reopened.database.unwrap();
        let existing: String = connection
            .query_row("SELECT data FROM fixture", [], |row| row.get(0))
            .unwrap();
        assert_eq!(existing, "existing");
        let version: i64 = connection
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 1);
        drop(connection);
        fs::remove_file(&path).unwrap();
        fs::remove_dir(&directory).unwrap();
    }
}
