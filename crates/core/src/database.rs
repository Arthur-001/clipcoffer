use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::crypto::SecretCipher;
use crate::error::Result;
use crate::models::{
    AppSettings, ClipboardItem, ClipboardItemType, NewClipboardItem, NewReplacementItem, PinUpdate,
    ReplacementItem,
};

pub struct Database {
    conn: Connection,
    cipher: SecretCipher,
}

impl Database {
    pub fn open(db_path: &Path, key_bytes: &[u8]) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(db_path)?;
        let cipher = SecretCipher::from_key_bytes(key_bytes)?;
        let db = Self { conn, cipher };
        db.init()?;
        Ok(db)
    }

    pub fn open_in_memory(key_bytes: &[u8]) -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let cipher = SecretCipher::from_key_bytes(key_bytes)?;
        let db = Self { conn, cipher };
        db.init()?;
        Ok(db)
    }

    fn init(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = NORMAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS clipboard_items (
                id TEXT PRIMARY KEY,
                content TEXT NOT NULL,
                item_type TEXT NOT NULL,
                timestamp INTEGER NOT NULL,
                is_pinned INTEGER NOT NULL DEFAULT 0,
                pin_order INTEGER NOT NULL DEFAULT 0,
                preview TEXT,
                html_content TEXT,
                image_bytes BLOB
            );

            CREATE INDEX IF NOT EXISTS idx_clipboard_pin_time
                ON clipboard_items (is_pinned DESC, pin_order ASC, timestamp DESC);

            CREATE TABLE IF NOT EXISTS text_replacements (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                shortcut TEXT NOT NULL UNIQUE,
                content TEXT NOT NULL,
                is_secret INTEGER NOT NULL DEFAULT 0
            );

            CREATE TABLE IF NOT EXISTS settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                max_history_size INTEGER NOT NULL DEFAULT 100,
                auto_start INTEGER NOT NULL DEFAULT 1,
                hotkey TEXT NOT NULL DEFAULT 'Ctrl+Alt+V',
                theme TEXT NOT NULL DEFAULT 'Default Dark',
                window_opacity REAL NOT NULL DEFAULT 0.94,
                window_width INTEGER NOT NULL DEFAULT 600,
                window_height INTEGER NOT NULL DEFAULT 680,
                center_window INTEGER NOT NULL DEFAULT 1,
                shelf_enabled INTEGER NOT NULL DEFAULT 1,
                shelf_hotkey TEXT NOT NULL DEFAULT 'Ctrl+Alt+M',
                shelf_theme TEXT NOT NULL DEFAULT 'Default Dark',
                shelf_opacity REAL NOT NULL DEFAULT 0.92
            );

            INSERT OR IGNORE INTO settings (id) VALUES (1);
            "#,
        )?;
        Ok(())
    }

    pub fn add_item(&self, item: NewClipboardItem) -> Result<ClipboardItem> {
        let now = Utc::now().timestamp_millis();

        // Deduplicate by content + type (or image hash in content)
        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM clipboard_items WHERE content = ?1 AND item_type = ?2 LIMIT 1",
                params![item.content, item.item_type.as_str()],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(id) = existing_id {
            self.conn.execute(
                "UPDATE clipboard_items SET timestamp = ?1, html_content = COALESCE(?2, html_content), image_bytes = COALESCE(?3, image_bytes) WHERE id = ?4",
                params![now, item.html_content, item.image_bytes, id],
            )?;
            return self.get_item(&id)?.ok_or_else(|| {
                crate::error::CoreError::InvalidInput("Updated item missing".into())
            });
        }

        let id = Uuid::new_v4().to_string();
        let preview = item.preview.or_else(|| {
            if item.item_type == ClipboardItemType::Text {
                Some(make_preview(&item.content))
            } else {
                Some("Image".to_string())
            }
        });

        self.conn.execute(
            r#"
            INSERT INTO clipboard_items
                (id, content, item_type, timestamp, is_pinned, pin_order, preview, html_content, image_bytes)
            VALUES (?1, ?2, ?3, ?4, 0, 0, ?5, ?6, ?7)
            "#,
            params![
                id,
                item.content,
                item.item_type.as_str(),
                now,
                preview,
                item.html_content,
                item.image_bytes
            ],
        )?;

        Ok(ClipboardItem {
            id,
            content: item.content,
            item_type: item.item_type,
            timestamp: now,
            is_pinned: false,
            pin_order: 0,
            preview,
            html_content: item.html_content,
            image_bytes: item.image_bytes,
        })
    }

    pub fn get_item(&self, id: &str) -> Result<Option<ClipboardItem>> {
        let item = self
            .conn
            .query_row(
                r#"
                SELECT id, content, item_type, timestamp, is_pinned, pin_order, preview, html_content, image_bytes
                FROM clipboard_items WHERE id = ?1
                "#,
                params![id],
                row_to_clipboard_item,
            )
            .optional()?;
        Ok(item)
    }

    pub fn get_all_items(&self) -> Result<Vec<ClipboardItem>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, content, item_type, timestamp, is_pinned, pin_order, preview, html_content, image_bytes
            FROM clipboard_items
            ORDER BY is_pinned DESC,
                     CASE WHEN is_pinned = 1 THEN pin_order ELSE 0 END ASC,
                     timestamp DESC
            "#,
        )?;
        let rows = stmt
            .query_map([], row_to_clipboard_item)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn search_items(&self, query: &str) -> Result<Vec<ClipboardItem>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return self.get_all_items();
        }
        let pattern = format!("%{}%", trimmed.to_lowercase());
        let mut stmt = self.conn.prepare(
            r#"
            SELECT id, content, item_type, timestamp, is_pinned, pin_order, preview, html_content, image_bytes
            FROM clipboard_items
            WHERE LOWER(content) LIKE ?1 OR LOWER(COALESCE(preview, '')) LIKE ?1
            ORDER BY is_pinned DESC,
                     CASE WHEN is_pinned = 1 THEN pin_order ELSE 0 END ASC,
                     timestamp DESC
            "#,
        )?;
        let rows = stmt
            .query_map(params![pattern], row_to_clipboard_item)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn delete_item(&self, id: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM clipboard_items WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn toggle_pin(&self, id: &str) -> Result<bool> {
        let current: i64 = self.conn.query_row(
            "SELECT is_pinned FROM clipboard_items WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )?;
        let next = if current == 0 { 1 } else { 0 };
        let pin_order: i64 = if next == 1 {
            self.conn.query_row(
                "SELECT COALESCE(MAX(pin_order), -1) + 1 FROM clipboard_items WHERE is_pinned = 1",
                [],
                |row| row.get(0),
            )?
        } else {
            0
        };
        self.conn.execute(
            "UPDATE clipboard_items SET is_pinned = ?1, pin_order = ?2 WHERE id = ?3",
            params![next, pin_order, id],
        )?;
        Ok(next == 1)
    }

    pub fn update_pin_orders(&mut self, updates: &[PinUpdate]) -> Result<()> {
        let tx = self.conn.transaction()?;
        for upd in updates {
            tx.execute(
                "UPDATE clipboard_items SET pin_order = ?1 WHERE id = ?2",
                params![upd.order, upd.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn clear_unpinned_history(&self) -> Result<()> {
        self.conn
            .execute("DELETE FROM clipboard_items WHERE is_pinned = 0", [])?;
        Ok(())
    }

    pub fn cleanup_old_items(&self, max_size: i32) -> Result<usize> {
        if max_size <= 0 {
            return Ok(0);
        }
        let deleted = self.conn.execute(
            r#"
            DELETE FROM clipboard_items
            WHERE is_pinned = 0
              AND id NOT IN (
                  SELECT id FROM clipboard_items
                  WHERE is_pinned = 0
                  ORDER BY timestamp DESC
                  LIMIT ?1
              )
            "#,
            params![max_size],
        )?;
        Ok(deleted)
    }

    // --- Replacements (with AES-256-GCM encryption for secret items) ---

    pub fn get_replacements(&self) -> Result<Vec<ReplacementItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, shortcut, content, is_secret FROM text_replacements ORDER BY shortcut ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)? != 0,
            ))
        })?;

        let mut items = Vec::new();
        for row in rows {
            let (id, shortcut, raw_content, is_secret) = row?;
            let content = if is_secret || SecretCipher::is_encrypted(&raw_content) {
                self.cipher.decrypt(&raw_content)?
            } else {
                raw_content
            };
            items.push(ReplacementItem {
                id,
                shortcut,
                content,
                is_secret,
            });
        }
        Ok(items)
    }

    pub fn add_replacement(&self, item: NewReplacementItem) -> Result<ReplacementItem> {
        let shortcut = item.shortcut.trim().to_string();
        if shortcut.is_empty() {
            return Err(crate::error::CoreError::InvalidInput(
                "Shortcut cannot be empty".into(),
            ));
        }
        let stored_content = if item.is_secret {
            self.cipher.encrypt(&item.content)?
        } else {
            item.content.clone()
        };

        self.conn.execute(
            "INSERT INTO text_replacements (shortcut, content, is_secret) VALUES (?1, ?2, ?3)",
            params![shortcut, stored_content, item.is_secret as i64],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(ReplacementItem {
            id,
            shortcut,
            content: item.content,
            is_secret: item.is_secret,
        })
    }

    pub fn update_replacement(
        &self,
        id: i64,
        shortcut: &str,
        content: &str,
        is_secret: bool,
    ) -> Result<()> {
        let stored_content = if is_secret {
            self.cipher.encrypt(content)?
        } else {
            content.to_string()
        };
        self.conn.execute(
            "UPDATE text_replacements SET shortcut = ?1, content = ?2, is_secret = ?3 WHERE id = ?4",
            params![shortcut.trim(), stored_content, is_secret as i64, id],
        )?;
        Ok(())
    }

    pub fn upsert_replacement(&self, item: NewReplacementItem) -> Result<()> {
        let existing_id: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM text_replacements WHERE shortcut = ?1",
                params![item.shortcut.trim()],
                |row| row.get(0),
            )
            .optional()?;
        match existing_id {
            Some(id) => self.update_replacement(id, &item.shortcut, &item.content, item.is_secret),
            None => {
                self.add_replacement(item)?;
                Ok(())
            }
        }
    }

    pub fn delete_replacement(&self, id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM text_replacements WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- Settings ---

    pub fn get_settings(&self) -> Result<AppSettings> {
        let settings = self.conn.query_row(
            r#"
            SELECT max_history_size, auto_start, hotkey, theme, window_opacity,
                   window_width, window_height, center_window,
                   shelf_enabled, shelf_hotkey, shelf_theme, shelf_opacity
            FROM settings WHERE id = 1
            "#,
            [],
            |row| {
                Ok(AppSettings {
                    max_history_size: row.get(0)?,
                    auto_start: row.get::<_, i64>(1)? != 0,
                    hotkey: row.get(2)?,
                    theme: row.get(3)?,
                    window_opacity: row.get(4)?,
                    window_width: row.get(5)?,
                    window_height: row.get(6)?,
                    center_window: row.get::<_, i64>(7)? != 0,
                    shelf_enabled: row.get::<_, i64>(8)? != 0,
                    shelf_hotkey: row.get(9)?,
                    shelf_theme: row.get(10)?,
                    shelf_opacity: row.get(11)?,
                })
            },
        )?;
        Ok(settings)
    }

    pub fn update_settings(&self, s: &AppSettings) -> Result<()> {
        self.conn.execute(
            r#"
            UPDATE settings SET
                max_history_size = ?1,
                auto_start = ?2,
                hotkey = ?3,
                theme = ?4,
                window_opacity = ?5,
                window_width = ?6,
                window_height = ?7,
                center_window = ?8,
                shelf_enabled = ?9,
                shelf_hotkey = ?10,
                shelf_theme = ?11,
                shelf_opacity = ?12
            WHERE id = 1
            "#,
            params![
                s.max_history_size,
                s.auto_start as i64,
                s.hotkey,
                s.theme,
                s.window_opacity,
                s.window_width,
                s.window_height,
                s.center_window as i64,
                s.shelf_enabled as i64,
                s.shelf_hotkey,
                s.shelf_theme,
                s.shelf_opacity,
            ],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn raw_replacement_content(&self, shortcut: &str) -> Result<String> {
        let raw = self.conn.query_row(
            "SELECT content FROM text_replacements WHERE shortcut = ?1",
            params![shortcut],
            |row| row.get(0),
        )?;
        Ok(raw)
    }
}

fn row_to_clipboard_item(row: &rusqlite::Row<'_>) -> rusqlite::Result<ClipboardItem> {
    Ok(ClipboardItem {
        id: row.get(0)?,
        content: row.get(1)?,
        item_type: ClipboardItemType::from_db(&row.get::<_, String>(2)?),
        timestamp: row.get(3)?,
        is_pinned: row.get::<_, i64>(4)? != 0,
        pin_order: row.get(5)?,
        preview: row.get(6)?,
        html_content: row.get(7)?,
        image_bytes: row.get(8)?,
    })
}

fn make_preview(content: &str) -> String {
    let single_line: String = content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = single_line.chars();
    let preview: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() {
        format!("{preview}…")
    } else {
        preview
    }
}
