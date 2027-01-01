use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Cursor, ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::Utc;
use image::{ImageFormat, ImageReader, Limits};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use sha2::{Digest, Sha256};

use crate::model::{
    ClipboardContent, ClipboardItem, CoreError, GroupedItems, MAX_IMAGE_BYTES, MAX_TEXT_BYTES,
    RawClipboardPayload,
};
use crate::protocol::SENSITIVE_MIME_HINT;

const ITEM_COLUMNS: &str = "id, kind, text_content, image_relpath, image_width, image_height, image_format, image_byte_len, content_hash, pinned, created_at, updated_at";
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_IMAGE_DECODE_ALLOC: u64 = 128 * 1024 * 1024;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct ClipboardStore {
    data_dir: PathBuf,
    images_dir: PathBuf,
    max_unpinned: usize,
    conn: Mutex<Connection>,
}

impl ClipboardStore {
    pub fn open(data_dir: &Path, max_unpinned: usize) -> Result<Self, CoreError> {
        let images_dir = data_dir.join("images");
        fs::create_dir_all(&images_dir)?;

        let db_path = data_dir.join("history.db");
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS items (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 kind TEXT NOT NULL CHECK(kind IN ('text', 'image')),
                 text_content TEXT,
                 image_relpath TEXT,
                 image_width INTEGER,
                 image_height INTEGER,
                 image_format TEXT,
                 image_byte_len INTEGER,
                 content_hash TEXT NOT NULL UNIQUE,
                 pinned INTEGER NOT NULL DEFAULT 0,
                 created_at INTEGER NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_items_pinned_updated
                 ON items(pinned, updated_at DESC, id DESC);",
        )?;

        Ok(Self {
            data_dir: data_dir.to_path_buf(),
            images_dir,
            max_unpinned,
            conn: Mutex::new(conn),
        })
    }

    pub fn insert_text(&self, text: &str) -> Result<Option<ClipboardItem>, CoreError> {
        if text.trim().is_empty() || text.len() > MAX_TEXT_BYTES {
            return Ok(None);
        }

        let hash = sha256_hex(text.as_bytes());
        let mut conn = self.lock_conn();
        let tx = conn.transaction()?;
        let now = next_timestamp_ms(&tx)?;

        let sql = format!(
            "INSERT INTO items (kind, text_content, content_hash, pinned, created_at, updated_at)
             VALUES ('text', ?1, ?2, 0, ?3, ?3)
             ON CONFLICT(content_hash) DO UPDATE SET
                 updated_at = excluded.updated_at
             RETURNING {ITEM_COLUMNS}"
        );
        let item = tx.query_row(&sql, params![text, hash, now], |row| {
            row_to_item(&self.data_dir, row)
        })?;
        let orphan_paths = prune_unpinned_locked(&tx, self.max_unpinned)?;
        tx.commit()?;

        self.remove_image_files(orphan_paths);
        Ok(Some(item))
    }

    pub fn insert_image(&self, bytes: &[u8]) -> Result<Option<ClipboardItem>, CoreError> {
        if bytes.is_empty() {
            return Err(CoreError::InvalidImage("empty image payload".into()));
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Ok(None);
        }

        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|err| CoreError::InvalidImage(err.to_string()))?;
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
        limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
        limits.max_alloc = Some(MAX_IMAGE_DECODE_ALLOC);
        reader.limits(limits);
        let decoded = reader
            .decode()
            .map_err(|err| CoreError::InvalidImage(err.to_string()))?;
        let width = decoded.width();
        let height = decoded.height();

        let mut png_bytes = Vec::new();
        decoded
            .write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .map_err(|err| CoreError::InvalidImage(err.to_string()))?;
        if png_bytes.len() > MAX_IMAGE_BYTES {
            return Ok(None);
        }

        let hash = sha256_hex(&png_bytes);
        let relpath = format!("images/{hash}.png");
        let final_path = self.data_dir.join(&relpath);
        let byte_len = png_bytes.len() as i64;

        let mut conn = self.lock_conn();
        let wrote_new_file = if !final_path.exists() {
            write_file_atomic(&self.images_dir, &final_path, &hash, &png_bytes)?;
            true
        } else {
            false
        };

        let tx_result = (|| -> Result<(ClipboardItem, Vec<String>), CoreError> {
            let tx = conn.transaction()?;
            let now = next_timestamp_ms(&tx)?;
            let sql = format!(
                "INSERT INTO items (
                     kind, image_relpath, image_width, image_height, image_format, image_byte_len,
                     content_hash, pinned, created_at, updated_at
                 )
                 VALUES ('image', ?1, ?2, ?3, 'PNG', ?4, ?5, 0, ?6, ?6)
                 ON CONFLICT(content_hash) DO UPDATE SET
                     updated_at = excluded.updated_at
                 RETURNING {ITEM_COLUMNS}"
            );
            let item = tx.query_row(
                &sql,
                params![relpath, width, height, byte_len, hash, now],
                |row| row_to_item(&self.data_dir, row),
            )?;
            let orphan_paths = prune_unpinned_locked(&tx, self.max_unpinned)?;
            tx.commit()?;
            Ok((item, orphan_paths))
        })();

        match tx_result {
            Ok((item, orphan_paths)) => {
                self.remove_image_files(orphan_paths);
                Ok(Some(item))
            }
            Err(err) => {
                if wrote_new_file {
                    self.remove_file_if_exists(&final_path);
                }
                Err(err)
            }
        }
    }

    pub fn list_grouped(&self) -> Result<GroupedItems, CoreError> {
        let conn = self.lock_conn();
        let sql = format!(
            "SELECT {ITEM_COLUMNS}
             FROM items
             ORDER BY updated_at DESC, id DESC"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| row_to_item(&self.data_dir, row))?;

        let mut grouped = GroupedItems::default();
        for row in rows {
            let item = row?;
            if item.pinned {
                grouped.pinned.push(item);
            } else {
                grouped.recent.push(item);
            }
        }
        Ok(grouped)
    }

    pub fn toggle_pin(&self, id: i64) -> Result<Option<ClipboardItem>, CoreError> {
        let conn = self.lock_conn();
        let sql = format!(
            "UPDATE items
             SET pinned = CASE WHEN pinned = 0 THEN 1 ELSE 0 END
             WHERE id = ?1
             RETURNING {ITEM_COLUMNS}"
        );
        let item = conn
            .query_row(&sql, params![id], |row| row_to_item(&self.data_dir, row))
            .optional()?;
        Ok(item)
    }

    pub fn delete(&self, id: i64) -> Result<bool, CoreError> {
        let mut conn = self.lock_conn();
        let tx = conn.transaction()?;
        let removed_rel: Option<Option<String>> = tx
            .query_row(
                "DELETE FROM items WHERE id = ?1 RETURNING image_relpath",
                params![id],
                |row| row.get(0),
            )
            .optional()?;

        let Some(maybe_rel) = removed_rel else {
            return Ok(false);
        };

        let orphan_paths = collect_unreferenced_paths(&tx, maybe_rel.into_iter().collect())?;
        tx.commit()?;
        self.remove_image_files(orphan_paths);
        Ok(true)
    }

    pub fn clear_unpinned(&self) -> Result<usize, CoreError> {
        let mut conn = self.lock_conn();
        let tx = conn.transaction()?;
        let (deleted_count, candidates) = {
            let mut stmt = tx.prepare("DELETE FROM items WHERE pinned = 0 RETURNING image_relpath")?;
            let mut rows = stmt.query([])?;
            let mut count = 0usize;
            let mut relpaths = Vec::new();
            while let Some(row) = rows.next()? {
                count += 1;
                if let Some(rel) = row.get::<_, Option<String>>(0)? {
                    relpaths.push(rel);
                }
            }
            (count, relpaths)
        };

        let orphan_paths = collect_unreferenced_paths(&tx, candidates)?;
        tx.commit()?;
        self.remove_image_files(orphan_paths);
        Ok(deleted_count)
    }

    pub fn get_raw_payload(&self, id: i64) -> Result<Option<RawClipboardPayload>, CoreError> {
        let conn = self.lock_conn();
        let row: Option<(String, Option<String>, Option<String>)> = conn
            .query_row(
                "SELECT kind, text_content, image_relpath FROM items WHERE id = ?1",
                params![id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;

        let Some((kind, text_content, image_relpath)) = row else {
            return Ok(None);
        };

        match kind.as_str() {
            "text" => {
                let text = text_content.unwrap_or_default();
                Ok(Some(RawClipboardPayload {
                    mime_type: "text/plain;charset=utf-8".to_string(),
                    bytes: text.into_bytes(),
                }))
            }
            "image" => {
                let rel = image_relpath.ok_or_else(|| {
                    CoreError::InvalidImage("missing image path in store".into())
                })?;
                let bytes = fs::read(self.data_dir.join(rel))?;
                Ok(Some(RawClipboardPayload {
                    mime_type: "image/png".to_string(),
                    bytes,
                }))
            }
            other => Err(CoreError::InvalidImage(format!(
                "unknown clipboard item kind: {other}"
            ))),
        }
    }

    pub fn should_ignore_mimes<K, V>(entries: &[(K, V)]) -> bool
    where
        K: AsRef<str>,
        V: AsRef<[u8]>,
    {
        for (key, value) in entries {
            if !key.as_ref().eq_ignore_ascii_case(SENSITIVE_MIME_HINT) {
                continue;
            }
            let mut raw = value.as_ref();
            while let Some(&last) = raw.last() {
                if last == 0 || last.is_ascii_whitespace() {
                    raw = &raw[..raw.len() - 1];
                } else {
                    break;
                }
            }
            if raw.trim_ascii_start().eq_ignore_ascii_case(b"secret") {
                return true;
            }
        }
        false
    }

    fn lock_conn(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn remove_image_files(&self, relpaths: Vec<String>) {
        for rel in relpaths {
            self.remove_file_if_exists(&self.data_dir.join(rel));
        }
    }

    fn remove_file_if_exists(&self, path: &Path) {
        if let Err(err) = fs::remove_file(path)
            && err.kind() != ErrorKind::NotFound
        {
            tracing::warn!(path = %path.display(), error = %err, "failed to remove orphaned clipboard image");
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn next_timestamp_ms(tx: &Transaction<'_>) -> Result<i64, rusqlite::Error> {
    let max_existing: i64 =
        tx.query_row("SELECT COALESCE(MAX(updated_at), 0) FROM items", [], |row| {
            row.get(0)
        })?;
    Ok(Utc::now()
        .timestamp_millis()
        .max(max_existing.saturating_add(1)))
}

fn prune_unpinned_locked(
    tx: &Transaction<'_>,
    max_unpinned: usize,
) -> Result<Vec<String>, rusqlite::Error> {
    let candidates = {
        let mut stmt = tx.prepare(
            "DELETE FROM items
             WHERE id IN (
                 SELECT id FROM items
                 WHERE pinned = 0
                 ORDER BY updated_at DESC, id DESC
                 LIMIT -1 OFFSET ?1
             )
             RETURNING image_relpath",
        )?;
        let mut rows = stmt.query(params![max_unpinned as i64])?;
        let mut relpaths = Vec::new();
        while let Some(row) = rows.next()? {
            if let Some(rel) = row.get::<_, Option<String>>(0)? {
                relpaths.push(rel);
            }
        }
        relpaths
    };

    collect_unreferenced_paths(tx, candidates)
}

fn collect_unreferenced_paths(
    tx: &Transaction<'_>,
    candidates: Vec<String>,
) -> Result<Vec<String>, rusqlite::Error> {
    let unique: HashSet<String> = candidates.into_iter().collect();
    let mut unreferenced = Vec::new();
    for rel in unique {
        let refs: i64 = tx.query_row(
            "SELECT COUNT(*) FROM items WHERE image_relpath = ?1",
            params![&rel],
            |row| row.get(0),
        )?;
        if refs == 0 {
            unreferenced.push(rel);
        }
    }
    Ok(unreferenced)
}

fn write_file_atomic(
    images_dir: &Path,
    final_path: &Path,
    hash: &str,
    bytes: &[u8],
) -> Result<(), CoreError> {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = images_dir.join(format!(".{hash}.{}.{seq}.tmp", std::process::id()));

    let write_res = (|| -> Result<(), std::io::Error> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, final_path)?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(CoreError::Io(err));
    }
    Ok(())
}

fn row_to_item(data_dir: &Path, row: &Row<'_>) -> Result<ClipboardItem, rusqlite::Error> {
    let id: i64 = row.get(0)?;
    let kind: String = row.get(1)?;
    let text_content: Option<String> = row.get(2)?;
    let image_relpath: Option<String> = row.get(3)?;
    let image_width: Option<u32> = row.get(4)?;
    let image_height: Option<u32> = row.get(5)?;
    let image_format: Option<String> = row.get(6)?;
    let image_byte_len: Option<i64> = row.get(7)?;
    let content_hash: String = row.get(8)?;
    let pinned: bool = row.get(9)?;
    let created_at: i64 = row.get(10)?;
    let updated_at: i64 = row.get(11)?;

    let content = match kind.as_str() {
        "text" => ClipboardContent::Text {
            text: text_content.ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(2, "text_content".into(), rusqlite::types::Type::Null)
            })?,
        },
        "image" => {
            let rel = image_relpath.ok_or_else(|| {
                rusqlite::Error::InvalidColumnType(3, "image_relpath".into(), rusqlite::types::Type::Null)
            })?;
            ClipboardContent::Image {
                path: data_dir.join(rel),
                width: image_width.unwrap_or(0),
                height: image_height.unwrap_or(0),
                format: image_format.unwrap_or_else(|| "PNG".to_string()),
                byte_len: image_byte_len.unwrap_or(0).max(0) as usize,
            }
        }
        other => {
            return Err(rusqlite::Error::FromSqlConversionFailure(
                1,
                rusqlite::types::Type::Text,
                format!("unexpected item kind: {other}").into(),
            ));
        }
    };

    Ok(ClipboardItem {
        id,
        content,
        content_hash,
        pinned,
        created_at,
        updated_at,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::fs;
    use std::io::Cursor;

    use image::{ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
    use tempfile::TempDir;

    use super::*;
    use crate::model::{
        ClipboardContent, DEFAULT_MAX_UNPINNED, MAX_IMAGE_BYTES, MAX_TEXT_BYTES, text_preview,
    };

    fn make_image_bytes(width: u32, height: u32, color: [u8; 4], fmt: ImageFormat) -> Vec<u8> {
        let mut buf = Vec::new();
        if fmt == ImageFormat::Jpeg {
            let img = RgbImage::from_fn(width, height, |_, _| Rgb([color[0], color[1], color[2]]));
            img.write_to(&mut Cursor::new(&mut buf), fmt)
                .expect("encode test jpeg");
        } else {
            let img = RgbaImage::from_fn(width, height, |_, _| Rgba(color));
            img.write_to(&mut Cursor::new(&mut buf), fmt)
                .expect("encode test image");
        }
        buf
    }

    fn image_files(dir: &Path) -> HashSet<String> {
        let images_dir = dir.join("images");
        if !images_dir.exists() {
            return HashSet::new();
        }
        fs::read_dir(images_dir)
            .expect("read images dir")
            .map(|entry| {
                entry
                    .expect("dir entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn store_is_send_and_sync() {
        assert_send_sync::<ClipboardStore>();
    }

    #[test]
    fn insert_text_preserves_raw_utf8_and_preview_collapses_whitespace() {
        let tmp = TempDir::new().expect("tempdir");
        let store = ClipboardStore::open(tmp.path(), DEFAULT_MAX_UNPINNED).expect("open");
        let raw = "  你好，\n\t  世界   \n  Rust 2024  ";

        let item = store
            .insert_text(raw)
            .expect("insert")
            .expect("should store");
        assert_eq!(item.content_hash, sha256_hex(raw.as_bytes()));
        assert!(!item.pinned);
        assert_eq!(item.content, ClipboardContent::Text { text: raw.into() });
        assert_eq!(text_preview(raw), "你好， 世界 Rust 2024");

        let payload = store
            .get_raw_payload(item.id)
            .expect("get payload")
            .expect("exists");
        assert_eq!(payload.mime_type, "text/plain;charset=utf-8");
        assert_eq!(payload.bytes, raw.as_bytes());
    }

    #[test]
    fn insert_text_ignores_empty_whitespace_and_oversized() {
        let tmp = TempDir::new().expect("tempdir");
        let store = ClipboardStore::open(tmp.path(), DEFAULT_MAX_UNPINNED).expect("open");

        assert!(store.insert_text("").expect("empty").is_none());
        assert!(store.insert_text("  \n\t\r  ").expect("ws").is_none());

        let exact = "a".repeat(MAX_TEXT_BYTES);
        assert!(store.insert_text(&exact).expect("exact limit").is_some());

        let too_large = "a".repeat(MAX_TEXT_BYTES + 1);
        assert!(store.insert_text(&too_large).expect("too large").is_none());

        let grouped = store.list_grouped().expect("list");
        assert!(grouped.pinned.is_empty());
        assert_eq!(grouped.recent.len(), 1);
    }

    #[test]
    fn insert_text_deduplicates_bumps_updated_at_and_preserves_pinned() {
        let tmp = TempDir::new().expect("tempdir");
        let store = ClipboardStore::open(tmp.path(), DEFAULT_MAX_UNPINNED).expect("open");

        let first = store.insert_text("alpha").expect("ins1").expect("stored");
        let pinned = store
            .toggle_pin(first.id)
            .expect("pin")
            .expect("still exists");
        assert!(pinned.pinned);

        let second = store.insert_text("beta").expect("ins2").expect("stored");
        let dedup = store.insert_text("alpha").expect("ins3").expect("stored");

        assert_eq!(dedup.id, first.id);
        assert!(dedup.pinned);
        assert_eq!(dedup.created_at, first.created_at);
        assert!(dedup.updated_at > first.updated_at);
        assert!(dedup.updated_at > second.updated_at);

        let grouped = store.list_grouped().expect("list");
        assert_eq!(grouped.pinned.len(), 1);
        assert_eq!(grouped.pinned[0].id, first.id);
        assert_eq!(grouped.recent.len(), 1);
        assert_eq!(grouped.recent[0].id, second.id);
    }

    #[test]
    fn insert_text_prunes_oldest_unpinned_without_touching_pinned() {
        let tmp = TempDir::new().expect("tempdir");
        let store = ClipboardStore::open(tmp.path(), DEFAULT_MAX_UNPINNED).expect("open");

        let mut pinned_ids = Vec::new();
        for i in 0..3 {
            let item = store
                .insert_text(&format!("pinned-{i}"))
                .expect("insert pinned")
                .expect("stored");
            store.toggle_pin(item.id).expect("pin");
            pinned_ids.push(item.id);
        }

        for i in 0..55 {
            store
                .insert_text(&format!("recent-{i}"))
                .expect("insert recent")
                .expect("stored");
        }

        let grouped = store.list_grouped().expect("list");
        assert_eq!(grouped.pinned.len(), 3);
        let got_pinned: HashSet<i64> = grouped.pinned.iter().map(|i| i.id).collect();
        for id in pinned_ids {
            assert!(got_pinned.contains(&id));
        }

        assert_eq!(grouped.recent.len(), DEFAULT_MAX_UNPINNED);
        assert_eq!(
            grouped.recent.first().map(|i| &i.content),
            Some(&ClipboardContent::Text {
                text: "recent-54".into()
            })
        );
        assert_eq!(
            grouped.recent.last().map(|i| &i.content),
            Some(&ClipboardContent::Text {
                text: "recent-5".into()
            })
        );
    }

    #[test]
    fn insert_image_normalizes_png_and_jpeg_and_deduplicates() {
        let tmp = TempDir::new().expect("tempdir");
        let store = ClipboardStore::open(tmp.path(), DEFAULT_MAX_UNPINNED).expect("open");

        let png_bytes = make_image_bytes(16, 10, [255, 0, 0, 255], ImageFormat::Png);
        let item_png = store
            .insert_image(&png_bytes)
            .expect("insert png")
            .expect("stored");

        let (png_path, png_len) = match &item_png.content {
            ClipboardContent::Image {
                path,
                width,
                height,
                format,
                byte_len,
            } => {
                assert_eq!((*width, *height), (16, 10));
                assert_eq!(format, "PNG");
                assert_eq!(
                    *path,
                    tmp.path()
                        .join("images")
                        .join(format!("{}.png", item_png.content_hash))
                );
                assert!(path.exists());
                (path.clone(), *byte_len)
            }
            other => panic!("expected image, got {other:?}"),
        };

        let saved_bytes = fs::read(&png_path).expect("read saved png");
        assert_eq!(saved_bytes.len(), png_len);
        assert_eq!(sha256_hex(&saved_bytes), item_png.content_hash);

        let payload = store
            .get_raw_payload(item_png.id)
            .expect("payload")
            .expect("exists");
        assert_eq!(payload.mime_type, "image/png");
        assert_eq!(payload.bytes, saved_bytes);

        let jpeg_bytes = make_image_bytes(20, 12, [0, 128, 255, 255], ImageFormat::Jpeg);
        let item_jpeg = store
            .insert_image(&jpeg_bytes)
            .expect("insert jpeg")
            .expect("stored");
        match &item_jpeg.content {
            ClipboardContent::Image {
                path,
                width,
                height,
                format,
                ..
            } => {
                assert_eq!((*width, *height), (20, 12));
                assert_eq!(format, "PNG");
                assert!(path.extension().and_then(|s| s.to_str()) == Some("png"));
                assert!(path.exists());
            }
            other => panic!("expected normalized PNG image, got {other:?}"),
        }

        // Duplicate PNG bumps updated_at without creating another file.
        let dup = store
            .insert_image(&png_bytes)
            .expect("dup png")
            .expect("stored");
        assert_eq!(dup.id, item_png.id);
        assert!(dup.updated_at > item_jpeg.updated_at);

        let files = image_files(tmp.path());
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|name| name.ends_with(".png")));
    }

    #[test]
    fn insert_image_rejects_corrupt_empty_and_oversized() {
        let tmp = TempDir::new().expect("tempdir");
        let store = ClipboardStore::open(tmp.path(), DEFAULT_MAX_UNPINNED).expect("open");

        let err_empty = store.insert_image(&[]).expect_err("empty must fail");
        assert!(matches!(err_empty, CoreError::InvalidImage(_)));

        let err_corrupt = store
            .insert_image(b"not a real image payload")
            .expect_err("corrupt must fail");
        assert!(matches!(err_corrupt, CoreError::InvalidImage(_)));

        let oversized = vec![0u8; MAX_IMAGE_BYTES + 1];
        assert!(store.insert_image(&oversized).expect("oversized").is_none());

        // 54-byte BMP header claiming 20000x20000 pixels must be rejected by decode limits.
        let mut bomb_bmp = vec![0u8; 54];
        bomb_bmp[0..2].copy_from_slice(b"BM");
        bomb_bmp[2..6].copy_from_slice(&54u32.to_le_bytes());
        bomb_bmp[10..14].copy_from_slice(&54u32.to_le_bytes());
        bomb_bmp[14..18].copy_from_slice(&40u32.to_le_bytes());
        bomb_bmp[18..22].copy_from_slice(&20_000i32.to_le_bytes());
        bomb_bmp[22..26].copy_from_slice(&20_000i32.to_le_bytes());
        bomb_bmp[26..28].copy_from_slice(&1u16.to_le_bytes());
        bomb_bmp[28..30].copy_from_slice(&24u16.to_le_bytes());
        let err_bomb = store
            .insert_image(&bomb_bmp)
            .expect_err("extreme dimension image must be rejected");
        assert!(matches!(err_bomb, CoreError::InvalidImage(_)));

        assert!(image_files(tmp.path()).is_empty());
        let grouped = store.list_grouped().expect("list");
        assert!(grouped.pinned.is_empty() && grouped.recent.is_empty());
    }

    #[test]
    fn delete_clear_unpinned_and_prune_remove_orphan_png_files() {
        let tmp = TempDir::new().expect("tempdir");
        let store = ClipboardStore::open(tmp.path(), 2).expect("open");

        let img1 = store
            .insert_image(&make_image_bytes(8, 8, [10, 20, 30, 255], ImageFormat::Png))
            .expect("img1")
            .expect("stored");
        store.toggle_pin(img1.id).expect("pin img1");

        let img2 = store
            .insert_image(&make_image_bytes(8, 8, [40, 50, 60, 255], ImageFormat::Png))
            .expect("img2")
            .expect("stored");
        let img3 = store
            .insert_image(&make_image_bytes(8, 8, [70, 80, 90, 255], ImageFormat::Png))
            .expect("img3")
            .expect("stored");
        // Inserting img4 prunes oldest unpinned (img2).
        let img4 = store
            .insert_image(&make_image_bytes(8, 8, [100, 110, 120, 255], ImageFormat::Png))
            .expect("img4")
            .expect("stored");

        let files_after_prune = image_files(tmp.path());
        assert_eq!(files_after_prune.len(), 3);
        assert!(!files_after_prune.contains(&format!("{}.png", img2.content_hash)));
        assert!(files_after_prune.contains(&format!("{}.png", img1.content_hash)));
        assert!(files_after_prune.contains(&format!("{}.png", img3.content_hash)));
        assert!(files_after_prune.contains(&format!("{}.png", img4.content_hash)));

        assert!(store.delete(img3.id).expect("delete img3"));
        assert!(!store.delete(img3.id).expect("delete missing"));
        let files_after_delete = image_files(tmp.path());
        assert_eq!(files_after_delete.len(), 2);
        assert!(!files_after_delete.contains(&format!("{}.png", img3.content_hash)));

        let cleared = store.clear_unpinned().expect("clear unpinned");
        assert_eq!(cleared, 1);
        let files_after_clear = image_files(tmp.path());
        assert_eq!(files_after_clear.len(), 1);
        assert!(files_after_clear.contains(&format!("{}.png", img1.content_hash)));
    }

    #[test]
    fn get_raw_payload_returns_none_for_missing_id() {
        let tmp = TempDir::new().expect("tempdir");
        let store = ClipboardStore::open(tmp.path(), DEFAULT_MAX_UNPINNED).expect("open");
        assert!(store.get_raw_payload(9999).expect("lookup").is_none());
    }

    #[test]
    fn should_ignore_mimes_detects_password_manager_secret_hint() {
        assert!(ClipboardStore::should_ignore_mimes(&[(
            "x-kde-passwordManagerHint",
            b"secret".as_slice()
        )]));
        assert!(ClipboardStore::should_ignore_mimes(&[(
            "X-KDE-PasswordManagerHint",
            "secret\n"
        )]));
        assert!(ClipboardStore::should_ignore_mimes(&[(
            String::from("x-kde-passwordManagerHint"),
            b"secret\0".to_vec()
        )]));
        assert!(!ClipboardStore::should_ignore_mimes(&[(
            "x-kde-passwordManagerHint",
            "public"
        )]));
        assert!(!ClipboardStore::should_ignore_mimes(&[(
            "text/plain;charset=utf-8",
            "secret"
        )]));
    }
}
