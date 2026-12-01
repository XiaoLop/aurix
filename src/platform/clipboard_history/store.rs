use std::{fs, path::Path, time::Duration};

use image::{ImageEncoder, RgbaImage, codecs::png::PngEncoder, imageops::thumbnail};
use rusqlite::{Connection, params};
use serde::Deserialize;

use super::HistoryEntry;

const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_IMAGE_PIXELS: u32 = 16 * 1024 * 1024;
const THUMBNAIL_EDGE: u32 = 48;

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Settings {
    pub limit: usize,
    sensitive_apps: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            limit: 100,
            sensitive_apps: [
                "1password.exe",
                "Bitwarden.exe",
                "KeePass.exe",
                "KeePassXC.exe",
            ]
            .map(String::from)
            .into(),
        }
    }
}

impl Settings {
    fn load(dir: &Path) -> Result<Self, String> {
        let mut settings = match fs::read(dir.join("clipboard-history.json")) {
            Ok(bytes) => {
                serde_json::from_slice::<Self>(&bytes).map_err(|error| error.to_string())?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::default(),
            Err(error) => return Err(error.to_string()),
        };
        settings.limit = settings.limit.min(1000);
        Ok(settings)
    }

    pub(super) fn allows(&self, source: &Path) -> bool {
        let Some(executable) = source.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        let path = source.to_string_lossy().replace('/', "\\").to_lowercase();
        let executable = executable.to_lowercase();
        !self.sensitive_apps.iter().any(|app| {
            let app = app.trim().replace('/', "\\").to_lowercase();
            app == executable || app == path
        })
    }
}

pub(super) enum Payload {
    Text(String),
    Image(RgbaImage),
}

pub(super) struct Store {
    db: Connection,
    pub settings: Settings,
}

impl Store {
    pub(super) fn open(dir: &Path) -> Result<Self, String> {
        let settings = Settings::load(dir)?;
        fs::create_dir_all(dir).map_err(|error| error.to_string())?;
        let db = Connection::open(dir.join("clipboard-history.db"))
            .map_err(|error| error.to_string())?;
        Self::new(db, settings).map_err(|error| error.to_string())
    }

    fn new(mut db: Connection, settings: Settings) -> rusqlite::Result<Self> {
        db.busy_timeout(Duration::from_millis(500))?;
        db.execute_batch(
            "PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS clipboard_history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 source TEXT NOT NULL,
                 text TEXT,
                 png BLOB,
                 thumbnail BLOB,
                 label TEXT NOT NULL,
                 CHECK ((text IS NOT NULL AND png IS NULL AND thumbnail IS NULL)
                     OR (text IS NULL AND png IS NOT NULL AND thumbnail IS NOT NULL))
             ) STRICT;",
        )?;
        let transaction = db.transaction()?;
        Self::trim(&transaction, settings.limit)?;
        transaction.commit()?;
        Ok(Self { db, settings })
    }

    fn trim(db: &Connection, limit: usize) -> rusqlite::Result<()> {
        db.execute(
            "DELETE FROM clipboard_history WHERE id IN (
                 SELECT id FROM clipboard_history ORDER BY id DESC LIMIT -1 OFFSET ?1
             )",
            [limit],
        )?;
        Ok(())
    }

    pub(super) fn record(&mut self, source: &Path, payload: Payload) -> Result<bool, String> {
        if self.settings.limit == 0 || !self.settings.allows(source) {
            return Ok(false);
        }
        let source = source.file_name().unwrap().to_string_lossy();
        let (text, png, preview, label) = match payload {
            Payload::Text(text) if text.len() <= MAX_TEXT_BYTES && !text.trim().is_empty() => {
                let label = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let label = label.chars().take(100).collect::<String>();
                (Some(text), None, None, label)
            }
            Payload::Image(image)
                if image
                    .width()
                    .checked_mul(image.height())
                    .is_some_and(|count| count != 0 && count <= MAX_IMAGE_PIXELS) =>
            {
                let (width, height) = image.dimensions();
                let scale = (THUMBNAIL_EDGE as f32 / width.max(height) as f32).min(1.0);
                let thumb = thumbnail(
                    &image,
                    (width as f32 * scale).round().max(1.0) as u32,
                    (height as f32 * scale).round().max(1.0) as u32,
                );
                (
                    None,
                    Some(encode(&image)?),
                    Some(encode(&thumb)?),
                    format!("图片 {width} × {height}"),
                )
            }
            _ => return Ok(false),
        };
        let result = (|| -> rusqlite::Result<()> {
            let transaction = self.db.transaction()?;
            transaction.execute(
                "INSERT INTO clipboard_history (source, text, png, thumbnail, label)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![source, text, png, preview, label],
            )?;
            Self::trim(&transaction, self.settings.limit)?;
            transaction.commit()
        })();
        result.map_err(|error| error.to_string())?;
        Ok(true)
    }

    pub(super) fn entries(&self) -> rusqlite::Result<Vec<HistoryEntry>> {
        self.db
            .prepare(
                "SELECT id, label, source, thumbnail, text FROM clipboard_history ORDER BY id DESC",
            )?
            .query_map([], |row| {
                let title: String = row.get(1)?;
                let source: String = row.get(2)?;
                let thumbnail = row
                    .get::<_, Option<Vec<u8>>>(3)?
                    .and_then(|data| decode(&data).ok());
                let text: Option<String> = row.get(4)?;
                let search =
                    format!("{} {}", text.as_deref().unwrap_or(&title), source).to_lowercase();
                Ok(HistoryEntry {
                    id: row.get(0)?,
                    title,
                    source,
                    thumbnail,
                    search,
                })
            })?
            .collect()
    }

    pub(super) fn payload(&self, id: i64) -> Result<Payload, String> {
        let (text, png): (Option<String>, Option<Vec<u8>>) = self
            .db
            .query_one(
                "SELECT text, png FROM clipboard_history WHERE id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|error| match error {
                rusqlite::Error::QueryReturnedNoRows => "该剪贴板条目已被清理。".into(),
                _ => format!("无法读取剪贴板条目：{error}"),
            })?;
        match (text, png) {
            (Some(text), _) => Ok(Payload::Text(text)),
            (_, Some(png)) => decode(&png).map(Payload::Image),
            _ => Err("剪贴板条目无效。".into()),
        }
    }
}

fn encode(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<RgbaImage, String> {
    image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map(|image| image.into_rgba8())
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_limits_history_filters_sensitive_apps_and_restores_exact_payloads() {
        let db = Connection::open_in_memory().unwrap();
        let settings = Settings {
            limit: 2,
            sensitive_apps: vec!["Secret.EXE".into(), "c:/hidden/helper.exe".into()],
        };
        let mut store = Store::new(db, settings).unwrap();
        let normal = Path::new(r"C:\public\synthetic-editor.exe");
        assert!(
            store
                .record(normal, Payload::Text("old synthetic item".into()))
                .unwrap()
        );
        let oldest = store.entries().unwrap()[0].id;
        for app in [r"C:\private\secret.exe", r"C:\Hidden\Helper.EXE"] {
            assert!(
                !store
                    .record(
                        Path::new(app),
                        Payload::Text("private synthetic marker".into())
                    )
                    .unwrap()
            );
        }
        assert_eq!(store.entries().unwrap().len(), 1);
        let original = format!("{}\n合成文本", "x".repeat(120));
        assert!(
            store
                .record(normal, Payload::Text(original.clone()))
                .unwrap()
        );
        let pixels = RgbaImage::from_fn(64, 32, |x, y| image::Rgba([x as u8, y as u8, 33, 170]));
        assert!(
            store
                .record(normal, Payload::Image(pixels.clone()))
                .unwrap()
        );

        let entries = store.entries().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[1].matches("合成文本"));
        assert!(entries[0].matches("synthetic-editor"));
        assert_eq!(
            entries[0].thumbnail.as_ref().unwrap().dimensions(),
            (48, 24)
        );
        assert!(store.payload(oldest).is_err());
        assert!(
            matches!(store.payload(entries[1].id).unwrap(), Payload::Text(text) if text == original)
        );
        assert!(
            matches!(store.payload(entries[0].id).unwrap(), Payload::Image(image) if image == pixels)
        );

        let store = Store::new(
            store.db,
            Settings {
                limit: 1,
                ..store.settings
            },
        )
        .unwrap();
        assert_eq!(store.entries().unwrap()[0].id, entries[0].id);
        assert_eq!(store.entries().unwrap().len(), 1);
    }

    #[test]
    fn clipboard_uses_local_settings_and_persists_entries_across_connections() {
        let dir = std::env::temp_dir().join(format!("aurix-clipboard-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let config = dir.join("clipboard-history.json");
        fs::write(&config, r#"{"limit":2,"sensitiveApps":["hidden.exe"]}"#).unwrap();
        let mut store = Store::open(&dir).unwrap();
        let app = Path::new(r"C:\public\editor.exe");
        store
            .record(app, Payload::Text("synthetic local history".into()))
            .unwrap();
        let id = store.entries().unwrap()[0].id;
        drop(store);

        let store = Store::open(&dir).unwrap();
        assert_eq!(store.settings.limit, 2);
        assert!(!store.settings.allows(Path::new(r"C:\secret\HIDDEN.exe")));
        assert!(
            matches!(store.payload(id).unwrap(), Payload::Text(text) if text == "synthetic local history")
        );
        drop(store);

        fs::write(config, r#"{"limit":0}"#).unwrap();
        let store = Store::open(&dir).unwrap();
        assert!(store.entries().unwrap().is_empty());
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }
}
