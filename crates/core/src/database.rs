use std::path::Path;

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension};
use uuid::Uuid;

use crate::content::classify_text;
use crate::crypto::SecretCipher;
use crate::error::Result;
use crate::models::{
    default_ignored_apps, AppSettings, ClipboardItem, ClipboardItemType, Collection,
    NewClipboardItem, NewReplacementItem, PinUpdate, RecentSymbol, ReplacementItem, SavedShelf,
    ShelfItem,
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
                shelf_theme TEXT NOT NULL DEFAULT 'Default',
                shelf_opacity REAL NOT NULL DEFAULT 0.92,
                paste_as_plain_text INTEGER NOT NULL DEFAULT 0,
                shortcut_expander_enabled INTEGER NOT NULL DEFAULT 1,
                shelf_shake_enabled INTEGER NOT NULL DEFAULT 1,
                auto_paste INTEGER NOT NULL DEFAULT 1,
                capture_images INTEGER NOT NULL DEFAULT 1,
                clipboard_auto_hide INTEGER NOT NULL DEFAULT 1,
                clipboard_font_size INTEGER NOT NULL DEFAULT 13,
                clipboard_image_size INTEGER NOT NULL DEFAULT 86,
                tray_primary_action TEXT NOT NULL DEFAULT 'clipboard',
                shake_sensitivity TEXT NOT NULL DEFAULT 'Medium',
                shelf_default_copy INTEGER NOT NULL DEFAULT 0,
                shelf_auto_hide INTEGER NOT NULL DEFAULT 1,
                shelf_auto_prune_missing INTEGER NOT NULL DEFAULT 0,
                shelf_default_layout TEXT NOT NULL DEFAULT 'Grid',
                shelf_default_color INTEGER NOT NULL DEFAULT 0,
                logging_enabled INTEGER NOT NULL DEFAULT 1
            );

            INSERT OR IGNORE INTO settings (id) VALUES (1);

            CREATE TABLE IF NOT EXISTS saved_shelves (
                position INTEGER PRIMARY KEY,
                name TEXT NOT NULL DEFAULT '',
                color_idx INTEGER NOT NULL DEFAULT 0,
                updated_at INTEGER NOT NULL,
                items_json TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS collections (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL UNIQUE,
                color TEXT NOT NULL DEFAULT '#38bdf8'
            );

            CREATE TABLE IF NOT EXISTS recent_symbols (
                symbol TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                used_at INTEGER NOT NULL
            );
            "#,
        )?;
        // Backwards-compatible migration for existing databases
        let _ = self.conn.execute(
            "ALTER TABLE settings ADD COLUMN paste_as_plain_text INTEGER NOT NULL DEFAULT 0",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE settings ADD COLUMN shortcut_expander_enabled INTEGER NOT NULL DEFAULT 1",
            [],
        );
        let _ = self.conn.execute(
            "ALTER TABLE settings ADD COLUMN shelf_shake_enabled INTEGER NOT NULL DEFAULT 1",
            [],
        );
        for sql in [
            "ALTER TABLE settings ADD COLUMN auto_paste INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE settings ADD COLUMN capture_images INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE settings ADD COLUMN clipboard_auto_hide INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE settings ADD COLUMN clipboard_font_size INTEGER NOT NULL DEFAULT 13",
            "ALTER TABLE settings ADD COLUMN clipboard_image_size INTEGER NOT NULL DEFAULT 86",
            "ALTER TABLE settings ADD COLUMN tray_primary_action TEXT NOT NULL DEFAULT 'clipboard'",
            "ALTER TABLE settings ADD COLUMN shake_sensitivity TEXT NOT NULL DEFAULT 'Medium'",
            "ALTER TABLE settings ADD COLUMN shelf_default_copy INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE settings ADD COLUMN shelf_auto_hide INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE settings ADD COLUMN shelf_auto_prune_missing INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE settings ADD COLUMN shelf_default_layout TEXT NOT NULL DEFAULT 'Grid'",
            "ALTER TABLE settings ADD COLUMN shelf_default_color INTEGER NOT NULL DEFAULT 0",
            "ALTER TABLE settings ADD COLUMN logging_enabled INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE settings ADD COLUMN ignored_apps_json TEXT NOT NULL DEFAULT '[\"keepassxc\",\"bitwarden\",\"1password\",\"enpass\",\"gnome-keyring\"]'",
            "ALTER TABLE settings ADD COLUMN ignore_incognito_windows INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE settings ADD COLUMN ocr_default_lang TEXT NOT NULL DEFAULT 'eng'",
            "ALTER TABLE settings ADD COLUMN ocr_active_langs_json TEXT NOT NULL DEFAULT '[\"eng\"]'",
            "ALTER TABLE settings ADD COLUMN ocr_hotkey TEXT NOT NULL DEFAULT 'Ctrl+Alt+O'",
            "ALTER TABLE settings ADD COLUMN color_picker_hotkey TEXT NOT NULL DEFAULT 'Ctrl+Alt+C'",
            "ALTER TABLE settings ADD COLUMN color_picker_format TEXT NOT NULL DEFAULT 'hex'",
            "ALTER TABLE settings ADD COLUMN symbols_hotkey TEXT NOT NULL DEFAULT 'Ctrl+Alt+E'",
            "ALTER TABLE settings ADD COLUMN expander_trigger TEXT NOT NULL DEFAULT 'space'",
            "ALTER TABLE settings ADD COLUMN persist_shelf INTEGER NOT NULL DEFAULT 1",
            "ALTER TABLE clipboard_items ADD COLUMN source_app TEXT",
            "ALTER TABLE clipboard_items ADD COLUMN collection_id INTEGER",
            "ALTER TABLE clipboard_items ADD COLUMN ocr_text TEXT",
        ] {
            let _ = self.conn.execute(sql, []);
        }
        Ok(())
    }

    pub fn add_item(&self, item: NewClipboardItem) -> Result<ClipboardItem> {
        let now = Utc::now().timestamp_millis();

        // Smart classification for text payloads (Link, Color, File, Text)
        let effective_type = if item.item_type == ClipboardItemType::Text {
            classify_text(&item.content)
        } else {
            item.item_type
        };

        // Deduplicate by content + type (or image hash in content)
        let existing_id: Option<String> = self
            .conn
            .query_row(
                "SELECT id FROM clipboard_items WHERE content = ?1 AND item_type = ?2 LIMIT 1",
                params![item.content, effective_type.as_str()],
                |row| row.get(0),
            )
            .optional()?;

        if let Some(id) = existing_id {
            self.conn.execute(
                "UPDATE clipboard_items SET timestamp = ?1, html_content = COALESCE(?2, html_content), image_bytes = COALESCE(?3, image_bytes), source_app = COALESCE(?4, source_app) WHERE id = ?5",
                params![now, item.html_content, item.image_bytes, item.source_app, id],
            )?;
            return self.get_item(&id)?.ok_or_else(|| {
                crate::error::CoreError::InvalidInput("Updated item missing".into())
            });
        }

        let id = Uuid::new_v4().to_string();
        let preview = item.preview.or_else(|| {
            if effective_type == ClipboardItemType::Image {
                Some("Image".to_string())
            } else {
                Some(make_preview(&item.content))
            }
        });

        self.conn.execute(
            r#"
            INSERT INTO clipboard_items
                (id, content, item_type, timestamp, is_pinned, pin_order, preview, html_content, image_bytes, source_app, collection_id, ocr_text)
            VALUES (?1, ?2, ?3, ?4, 0, 0, ?5, ?6, ?7, ?8, NULL, NULL)
            "#,
            params![
                id,
                item.content,
                effective_type.as_str(),
                now,
                preview,
                item.html_content,
                item.image_bytes,
                item.source_app
            ],
        )?;

        Ok(ClipboardItem {
            id,
            content: item.content,
            item_type: effective_type,
            timestamp: now,
            is_pinned: false,
            pin_order: 0,
            preview,
            html_content: item.html_content,
            image_bytes: item.image_bytes,
            source_app: item.source_app,
            collection_id: None,
            ocr_text: None,
        })
    }

    pub fn get_item(&self, id: &str) -> Result<Option<ClipboardItem>> {
        let item = self
            .conn
            .query_row(
                r#"
                SELECT id, content, item_type, timestamp, is_pinned, pin_order, preview, html_content, image_bytes, source_app, collection_id, ocr_text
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
            SELECT id, content, item_type, timestamp, is_pinned, pin_order, preview, html_content, image_bytes, source_app, collection_id, ocr_text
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
            SELECT id, content, item_type, timestamp, is_pinned, pin_order, preview, html_content, image_bytes, source_app, collection_id, ocr_text
            FROM clipboard_items
            WHERE LOWER(content) LIKE ?1
               OR LOWER(COALESCE(preview, '')) LIKE ?1
               OR LOWER(COALESCE(ocr_text, '')) LIKE ?1
               OR LOWER(COALESCE(source_app, '')) LIKE ?1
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

    pub fn update_item_content(&self, id: &str, new_content: &str) -> Result<()> {
        let new_type = classify_text(new_content);
        let preview = make_preview(new_content);
        self.conn.execute(
            "UPDATE clipboard_items SET content = ?1, item_type = ?2, preview = ?3, html_content = NULL WHERE id = ?4",
            params![new_content, new_type.as_str(), preview, id],
        )?;
        Ok(())
    }

    pub fn update_item_ocr_text(&self, id: &str, ocr_text: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE clipboard_items SET ocr_text = ?1 WHERE id = ?2",
            params![ocr_text, id],
        )?;
        Ok(())
    }

    pub fn set_item_collection(&self, id: &str, collection_id: Option<i64>) -> Result<()> {
        self.conn.execute(
            "UPDATE clipboard_items SET collection_id = ?1 WHERE id = ?2",
            params![collection_id, id],
        )?;
        Ok(())
    }

    // --- Collections ---

    pub fn get_collections(&self) -> Result<Vec<Collection>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, color FROM collections ORDER BY name COLLATE NOCASE ASC")?;
        let rows = stmt
            .query_map([], |row| {
                Ok(Collection {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    color: row.get(2)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn create_collection(&self, name: &str, color: &str) -> Result<Collection> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(crate::error::CoreError::InvalidInput(
                "Collection name cannot be empty".into(),
            ));
        }
        let c = if color.trim().is_empty() {
            "#38bdf8"
        } else {
            color.trim()
        };
        self.conn.execute(
            "INSERT INTO collections (name, color) VALUES (?1, ?2)",
            params![trimmed, c],
        )?;
        let id = self.conn.last_insert_rowid();
        Ok(Collection {
            id,
            name: trimmed.to_string(),
            color: c.to_string(),
        })
    }

    pub fn rename_collection(&self, id: i64, name: &str) -> Result<()> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(crate::error::CoreError::InvalidInput(
                "Collection name cannot be empty".into(),
            ));
        }
        self.conn.execute(
            "UPDATE collections SET name = ?1 WHERE id = ?2",
            params![trimmed, id],
        )?;
        Ok(())
    }

    pub fn delete_collection(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE clipboard_items SET collection_id = NULL WHERE collection_id = ?1",
            params![id],
        )?;
        self.conn
            .execute("DELETE FROM collections WHERE id = ?1", params![id])?;
        Ok(())
    }

    // --- Recent Symbols (Emoji & Math) ---

    pub fn record_recent_symbol(&self, symbol: &str, kind: &str) -> Result<()> {
        let now = Utc::now().timestamp_micros();
        self.conn.execute(
            r#"
            INSERT INTO recent_symbols (symbol, kind, used_at)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(symbol) DO UPDATE SET used_at = excluded.used_at, kind = excluded.kind
            "#,
            params![symbol, kind, now],
        )?;
        self.conn.execute(
            "DELETE FROM recent_symbols WHERE symbol NOT IN (SELECT symbol FROM recent_symbols ORDER BY used_at DESC LIMIT 60)",
            [],
        )?;
        Ok(())
    }

    pub fn get_recent_symbols(&self, limit: usize) -> Result<Vec<RecentSymbol>> {
        let mut stmt = self.conn.prepare(
            "SELECT symbol, kind, used_at FROM recent_symbols ORDER BY used_at DESC LIMIT ?1",
        )?;
        let rows = stmt
            .query_map(params![limit as i64], |row| {
                Ok(RecentSymbol {
                    symbol: row.get(0)?,
                    kind: row.get(1)?,
                    used_at: row.get(2)?,
                })
            })?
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
        let shortcut = validate_shortcut(&item.shortcut)?;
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
        let shortcut = validate_shortcut(shortcut)?;
        let stored_content = if is_secret {
            self.cipher.encrypt(content)?
        } else {
            content.to_string()
        };
        self.conn.execute(
            "UPDATE text_replacements SET shortcut = ?1, content = ?2, is_secret = ?3 WHERE id = ?4",
            params![shortcut, stored_content, is_secret as i64, id],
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
                   shelf_enabled, shelf_hotkey, shelf_theme, shelf_opacity,
                   paste_as_plain_text, shortcut_expander_enabled, shelf_shake_enabled,
                   auto_paste, capture_images, clipboard_auto_hide,
                   clipboard_font_size, clipboard_image_size, tray_primary_action,
                   shake_sensitivity, shelf_default_copy, shelf_auto_hide,
                   shelf_auto_prune_missing, shelf_default_layout, shelf_default_color,
                   logging_enabled,
                   ignored_apps_json, ignore_incognito_windows,
                   ocr_default_lang, ocr_active_langs_json, ocr_hotkey,
                   color_picker_hotkey, color_picker_format, symbols_hotkey,
                   expander_trigger, persist_shelf
            FROM settings WHERE id = 1
            "#,
            [],
            |row| {
                let ignored_json: String = row.get(28)?;
                let ignored_apps: Vec<String> =
                    serde_json::from_str(&ignored_json).unwrap_or_else(|_| default_ignored_apps());
                let ocr_langs_json: String = row.get(31)?;
                let ocr_active_langs: Vec<String> =
                    serde_json::from_str(&ocr_langs_json).unwrap_or_else(|_| vec!["eng".into()]);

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
                    paste_as_plain_text: row.get::<_, i64>(12)? != 0,
                    shortcut_expander_enabled: row.get::<_, i64>(13)? != 0,
                    shelf_shake_enabled: row.get::<_, i64>(14)? != 0,
                    auto_paste: row.get::<_, i64>(15)? != 0,
                    capture_images: row.get::<_, i64>(16)? != 0,
                    clipboard_auto_hide: row.get::<_, i64>(17)? != 0,
                    clipboard_font_size: row.get(18)?,
                    clipboard_image_size: row.get(19)?,
                    tray_primary_action: row.get(20)?,
                    shake_sensitivity: row.get(21)?,
                    shelf_default_copy: row.get::<_, i64>(22)? != 0,
                    shelf_auto_hide: row.get::<_, i64>(23)? != 0,
                    shelf_auto_prune_missing: row.get::<_, i64>(24)? != 0,
                    shelf_default_layout: row.get(25)?,
                    shelf_default_color: row.get::<_, i64>(26)?.max(0) as usize,
                    logging_enabled: row.get::<_, i64>(27)? != 0,
                    ignored_apps,
                    ignore_incognito_windows: row.get::<_, i64>(29)? != 0,
                    ocr_default_lang: row.get(30)?,
                    ocr_active_langs,
                    ocr_hotkey: row.get(32)?,
                    color_picker_hotkey: row.get(33)?,
                    color_picker_format: row.get(34)?,
                    symbols_hotkey: row.get(35)?,
                    expander_trigger: row.get(36)?,
                    persist_shelf: row.get::<_, i64>(37)? != 0,
                })
            },
        )?;
        Ok(settings)
    }

    pub fn update_settings(&self, s: &AppSettings) -> Result<()> {
        let ignored_json =
            serde_json::to_string(&s.ignored_apps).unwrap_or_else(|_| "[]".into());
        let ocr_langs_json =
            serde_json::to_string(&s.ocr_active_langs).unwrap_or_else(|_| "[\"eng\"]".into());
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
                shelf_opacity = ?12,
                paste_as_plain_text = ?13,
                shortcut_expander_enabled = ?14,
                shelf_shake_enabled = ?15,
                auto_paste = ?16,
                capture_images = ?17,
                clipboard_auto_hide = ?18,
                clipboard_font_size = ?19,
                clipboard_image_size = ?20,
                tray_primary_action = ?21,
                shake_sensitivity = ?22,
                shelf_default_copy = ?23,
                shelf_auto_hide = ?24,
                shelf_auto_prune_missing = ?25,
                shelf_default_layout = ?26,
                shelf_default_color = ?27,
                logging_enabled = ?28,
                ignored_apps_json = ?29,
                ignore_incognito_windows = ?30,
                ocr_default_lang = ?31,
                ocr_active_langs_json = ?32,
                ocr_hotkey = ?33,
                color_picker_hotkey = ?34,
                color_picker_format = ?35,
                symbols_hotkey = ?36,
                expander_trigger = ?37,
                persist_shelf = ?38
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
                s.paste_as_plain_text as i64,
                s.shortcut_expander_enabled as i64,
                s.shelf_shake_enabled as i64,
                s.auto_paste as i64,
                s.capture_images as i64,
                s.clipboard_auto_hide as i64,
                s.clipboard_font_size,
                s.clipboard_image_size,
                s.tray_primary_action,
                s.shake_sensitivity,
                s.shelf_default_copy as i64,
                s.shelf_auto_hide as i64,
                s.shelf_auto_prune_missing as i64,
                s.shelf_default_layout,
                s.shelf_default_color as i64,
                s.logging_enabled as i64,
                ignored_json,
                s.ignore_incognito_windows as i64,
                s.ocr_default_lang,
                ocr_langs_json,
                s.ocr_hotkey,
                s.color_picker_hotkey,
                s.color_picker_format,
                s.symbols_hotkey,
                s.expander_trigger,
                s.persist_shelf as i64,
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
    // --- Saved Shelves ---

    pub fn get_shelves(&self) -> Result<Vec<SavedShelf>> {
        let mut stmt = self.conn.prepare(
            "SELECT name, color_idx, updated_at, items_json FROM saved_shelves ORDER BY position ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            let name: String = row.get(0)?;
            let color_idx: i64 = row.get(1)?;
            let updated_at: i64 = row.get(2)?;
            let items_json: String = row.get(3)?;
            let items: Vec<ShelfItem> = serde_json::from_str(&items_json).unwrap_or_default();
            Ok(SavedShelf {
                name,
                color_idx: color_idx.max(0) as usize,
                updated_at,
                items,
            })
        })?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r?);
        }
        Ok(out)
    }

    pub fn replace_shelves(&mut self, shelves: &[SavedShelf]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM saved_shelves", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO saved_shelves (position, name, color_idx, updated_at, items_json) VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for (pos, shelf) in shelves.iter().enumerate() {
                let items_json = serde_json::to_string(&shelf.items).unwrap_or_else(|_| "[]".into());
                stmt.execute(params![
                    pos as i64,
                    shelf.name,
                    shelf.color_idx as i64,
                    shelf.updated_at,
                    items_json,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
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
        source_app: row.get(9)?,
        collection_id: row.get(10)?,
        ocr_text: row.get(11)?,
    })
}

fn validate_shortcut(raw: &str) -> Result<String> {
    let shortcut = raw.trim().to_string();
    if shortcut.is_empty() {
        return Err(crate::error::CoreError::InvalidInput(
            "Shortcut cannot be empty".into(),
        ));
    }
    if shortcut.chars().any(char::is_whitespace) {
        return Err(crate::error::CoreError::InvalidInput(
            "Shortcut must be a single word with no spaces".into(),
        ));
    }
    Ok(shortcut)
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
