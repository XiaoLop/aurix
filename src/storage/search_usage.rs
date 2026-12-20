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
    queries: HashMap<String, HashMap<String, Entry>>,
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
                 ) STRICT;
                 CREATE TABLE IF NOT EXISTS app_query_usage (
                   query_key TEXT NOT NULL, target_key TEXT NOT NULL,
                   launch_count INTEGER NOT NULL, last_used INTEGER NOT NULL,
                   PRIMARY KEY(query_key,target_key)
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
            let queries = Self::load_queries(&connection)?;
            Ok(Self {
                database: Some((path.to_owned(), connection)),
                entries,
                queries,
            })
        };
        open().map_err(|error| super::database_error("读取搜索使用记录", path, error))
    }

    fn load_queries(db: &Connection) -> rusqlite::Result<HashMap<String, HashMap<String, Entry>>> {
        let mut stmt =
            db.prepare("SELECT query_key,target_key,launch_count,last_used FROM app_query_usage")?;
        let mut rows = stmt.query([])?;
        let mut result = HashMap::new();
        while let Some(row) = rows.next()? {
            result
                .entry(row.get(0)?)
                .or_insert_with(HashMap::new)
                .insert(
                    row.get(1)?,
                    Entry {
                        launch_count: row.get(2)?,
                        last_used: row.get(3)?,
                    },
                );
        }
        Ok(result)
    }
    pub fn query_key(input: &str) -> String {
        let q = input
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if q.chars().count() <= 32 && q.chars().all(|c| c.is_alphanumeric() || c == ' ') {
            q
        } else {
            String::new()
        }
    }
    pub fn learn(&mut self, key: String, input: &str, now: u64) -> io::Result<()> {
        let q = Self::query_key(input);
        if q.is_empty() {
            return self.record(key, now);
        }
        self.record_with_query(vec![key], now, Some(q))
    }
    #[cfg(test)]
    pub fn preference(&self, q: &str, key: &str, now: u64) -> usize {
        self.preferences(q, now)(key)
    }
    pub fn preferences(&self, q: &str, now: u64) -> impl Fn(&str) -> usize + '_ {
        let map = self.queries.get(q);
        move |key| {
            let Some(e) = map.and_then(|m| m.get(key)) else {
                return 0;
            };
            let age = now.saturating_sub(e.last_used) as f64 / 2592000.;
            ((12. * (1. + e.launch_count as f64).log2()).min(36.) * 0.5f64.powf(age)).round()
                as usize
        }
    }
    pub fn learned(&self, key: &str) -> bool {
        self.entries.contains_key(key)
    }
    pub fn reset_apps(&mut self, key: Option<&str>) -> io::Result<()> {
        if let Some((path, db)) = &mut self.database {
            let err = |e| super::database_error("重置应用学习", path, e);
            let tx = db.transaction().map_err(err)?;
            for table in ["search_usage", "app_query_usage"] {
                tx.execute(&format!("DELETE FROM {table} WHERE target_key GLOB 'app:*' AND (?1 IS NULL OR target_key=?1)"),[key]).map_err(err)?;
            }
            tx.commit().map_err(err)?;
        }
        let keep =
            |k: &String, _: &mut Entry| !k.starts_with("app:") || key.is_some_and(|x| x != k);
        self.entries.retain(keep);
        for map in self.queries.values_mut() {
            map.retain(keep)
        }
        Ok(())
    }
    pub fn record(&mut self, key: String, now: u64) -> io::Result<()> {
        self.record_keys(vec![key], now)
    }
    pub fn record_command(
        &mut self,
        key: String,
        keyword: Option<&str>,
        now: u64,
    ) -> io::Result<()> {
        let mut keys = vec![];
        if let Some(k) = keyword {
            keys.push(format!("keyword:{key}:{}", k.to_lowercase()));
        }
        keys.push(key);
        self.record_keys(keys, now)
    }
    fn record_keys(&mut self, keys: Vec<String>, now: u64) -> io::Result<()> {
        self.record_with_query(keys, now, None)
    }
    fn record_with_query(
        &mut self,
        keys: Vec<String>,
        now: u64,
        q: Option<String>,
    ) -> io::Result<()> {
        let mut entries = Vec::new();
        if let Some((path, connection)) = &mut self.database {
            let err = |e| super::database_error("保存搜索使用记录", path, e);
            let tx = connection.transaction().map_err(err)?;
            let updated = if let Some(q) = q {
                tx.execute("INSERT INTO app_query_usage VALUES (?1,?2,1,?3) ON CONFLICT(query_key,target_key) DO UPDATE SET launch_count=launch_count+1,last_used=max(last_used,excluded.last_used)",params![q,keys[0],now]).map_err(err)?;
                tx.execute("DELETE FROM app_query_usage WHERE rowid IN (SELECT rowid FROM app_query_usage ORDER BY last_used DESC,rowid DESC LIMIT -1 OFFSET 1000)",[]).map_err(err)?;
                Some(Self::load_queries(&tx).map_err(err)?)
            } else {
                None
            };
            for key in keys {
                let entry=tx.query_row(
 "INSERT INTO search_usage (target_key, launch_count, last_used) VALUES (?1, 1, ?2)
 ON CONFLICT (target_key) DO UPDATE SET
 launch_count = MIN(search_usage.launch_count, 9223372036854775806) + 1,
 last_used = MAX(search_usage.last_used, excluded.last_used)
 RETURNING launch_count, last_used",
 params![key,now],|row|Ok(Entry{launch_count:row.get(0)?,last_used:row.get(1)?})
 ).map_err(err)?;
                entries.push((key, entry));
            }
            tx.commit().map_err(err)?;
            if let Some(m) = updated {
                self.queries = m
            }
        } else {
            if let Some(q) = q {
                let e = self
                    .queries
                    .entry(q)
                    .or_default()
                    .entry(keys[0].clone())
                    .or_insert(Entry {
                        launch_count: 0,
                        last_used: now,
                    });
                e.launch_count += 1;
                e.last_used = now;
            }
            for key in keys {
                let old = self.entries.get(&key);
                let entry = Entry {
                    launch_count: old.map_or(1, |e| e.launch_count.saturating_add(1)),
                    last_used: old.map_or(now, |e| e.last_used.max(now)),
                };
                entries.push((key, entry));
            }
        }
        self.entries.extend(entries);
        Ok(())
    }
    pub fn pinned(&self, key: &str) -> bool {
        self.entries.contains_key(&format!("pin:{key}"))
    }
    pub fn toggle_pin(&mut self, key: &str) -> io::Result<()> {
        let pin = format!("pin:{key}");
        if !self.entries.contains_key(&pin) {
            return self.record(pin, 0);
        }
        if let Some((path, conn)) = &self.database {
            conn.execute("DELETE FROM search_usage WHERE target_key=?1", [&pin])
                .map_err(|e| super::database_error("取消置顶", path, e))?;
        }
        self.entries.remove(&pin);
        Ok(())
    }
    pub fn clear_commands(&mut self) -> io::Result<()> {
        if let Some((path, conn)) = &self.database {
            conn.execute("DELETE FROM search_usage WHERE target_key GLOB 'command:*' OR target_key GLOB 'keyword:command:*'",[]).map_err(|e|super::database_error("清空命令历史",path,e))?;
        }
        self.entries
            .retain(|k, _| !k.starts_with("command:") && !k.starts_with("keyword:command:"));
        Ok(())
    }
    pub fn command_score(&self, key: &str, keyword: Option<&str>) -> (u64, u64, u64) {
        let total = self.entries.get(key);
        let count = keyword
            .and_then(|k| {
                self.entries
                    .get(&format!("keyword:{key}:{}", k.to_lowercase()))
            })
            .map_or(0, |e| e.launch_count);
        (
            count,
            total.map_or(0, |e| e.launch_count),
            total.map_or(0, |e| e.last_used),
        )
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
        first.learn(app.into(), " VS ", now).unwrap();
        second.record(app.into(), now - 1).unwrap();
        second
            .record(command.into(), now - 40 * 24 * 60 * 60)
            .unwrap();
        drop((first, second));

        let mut reopened = SearchUsage::open(&path).unwrap();
        assert_eq!(reopened.entries[app].last_used, now);
        assert_eq!(reopened.entries[app].launch_count, 2);
        assert_eq!(reopened.entries[command].launch_count, 1);
        assert!(reopened.boost(app, now) > reopened.boost(command, now));
        assert_eq!(reopened.boost("missing", now), 0);
        assert_eq!(reopened.preference("vs", app, now), 12);
        reopened.reset_apps(None).unwrap();
        assert_eq!(reopened.preference("vs", app, now), 0);
        assert_eq!(reopened.entries[command].launch_count, 1);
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

#[test]
fn preference_is_local_decays_and_resets() {
    let mut u = SearchUsage::default();
    for _ in 0..3 {
        u.learn("app:a".into(), " V ", 1).unwrap();
    }
    assert_eq!(u.preference("v", "app:a", 1), 24);
    assert_eq!(u.preference("v", "app:a", 2592001), 12);
    assert_eq!(u.preference("vs", "app:a", 1), 0);
    assert!(SearchUsage::query_key("https://example.com").is_empty());
    u.reset_apps(Some("app:a")).unwrap();
    assert_eq!(u.preference("v", "app:a", 1), 0);
}
