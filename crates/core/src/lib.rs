pub mod backup;
pub mod crypto;
pub mod database;
pub mod error;
pub mod keyring;
pub mod models;
pub mod shelf;

use std::path::PathBuf;

pub use database::Database;
pub use error::{CoreError, Result};
pub use models::*;

pub fn app_data_dir() -> PathBuf {
    if let Some(proj) = directories::ProjectDirs::from("io.github", "clipcoffer", "ClipCoffer") {
        return proj.data_local_dir().to_path_buf();
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".local/share/clipcoffer")
}

pub fn legacy_tauri_data_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".local/share/com.myclipboard.app")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::{export_replacements, import_replacements};
    use crate::crypto::SecretCipher;
    use crate::shelf::transfer_files;
    use tempfile::tempdir;

    #[test]
    fn clipboard_crud_pin_reorder_and_pruning() {
        let key = SecretCipher::generate_key_bytes();
        let mut db = Database::open_in_memory(&key).unwrap();

        let a = db
            .add_item(NewClipboardItem {
                content: "alpha text".into(),
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content: Some("<b>alpha</b>".into()),
                image_bytes: None,
            })
            .unwrap();
        let b = db
            .add_item(NewClipboardItem {
                content: "beta text".into(),
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content: None,
                image_bytes: None,
            })
            .unwrap();
        let c = db
            .add_item(NewClipboardItem {
                content: "gamma text".into(),
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content: None,
                image_bytes: None,
            })
            .unwrap();

        // Pin a and b, reorder b before a
        assert!(db.toggle_pin(&a.id).unwrap());
        assert!(db.toggle_pin(&b.id).unwrap());
        db.update_pin_orders(&[
            PinUpdate {
                id: b.id.clone(),
                order: 0,
            },
            PinUpdate {
                id: a.id.clone(),
                order: 1,
            },
        ])
        .unwrap();

        let all = db.get_all_items().unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].id, b.id);
        assert_eq!(all[1].id, a.id);
        assert_eq!(all[2].id, c.id);

        // Search works
        let hits = db.search_items("GAMMA").unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, c.id);

        // Add another unpinned item and prune unpinned to 1 -> pinned items survive
        let _d = db
            .add_item(NewClipboardItem {
                content: "delta text".into(),
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content: None,
                image_bytes: None,
            })
            .unwrap();
        let deleted = db.cleanup_old_items(1).unwrap();
        assert_eq!(deleted, 1);
        assert_eq!(db.get_all_items().unwrap().len(), 3);
    }

    #[test]
    fn secret_replacements_are_encrypted_at_rest_and_backup_roundtrips() {
        let key = SecretCipher::generate_key_bytes();
        let db = Database::open_in_memory(&key).unwrap();

        db.add_replacement(NewReplacementItem {
            shortcut: "shgmail".into(),
            content: "leo@example.com".into(),
            is_secret: false,
        })
        .unwrap();
        db.add_replacement(NewReplacementItem {
            shortcut: "apikey".into(),
            content: "sk-super-secret-token-123".into(),
            is_secret: true,
        })
        .unwrap();

        // Verify SQLite stores encrypted ciphertext, not plaintext
        let raw = db.raw_replacement_content("apikey").unwrap();
        assert!(SecretCipher::is_encrypted(&raw));
        assert!(!raw.contains("sk-super-secret-token-123"));

        // Verify decrypted retrieval
        let list = db.get_replacements().unwrap();
        assert_eq!(list.len(), 2);
        let secret_item = list.iter().find(|r| r.shortcut == "apikey").unwrap();
        assert_eq!(secret_item.content, "sk-super-secret-token-123");
        assert!(secret_item.is_secret);

        // Verify encrypted backup export + import into a brand new DB with a different master key
        let tmp = tempdir().unwrap();
        let backup_file = tmp.path().join("backup.json");
        let exported = export_replacements(&db, "StrongPass!2026", &backup_file).unwrap();
        assert_eq!(exported, 2);

        let key2 = SecretCipher::generate_key_bytes();
        let db2 = Database::open_in_memory(&key2).unwrap();

        // Wrong password must fail
        assert!(import_replacements(&db2, "WrongPass", &backup_file).is_err());

        // Correct password restores both items
        let imported = import_replacements(&db2, "StrongPass!2026", &backup_file).unwrap();
        assert_eq!(imported, 2);
        let restored = db2.get_replacements().unwrap();
        assert_eq!(restored.len(), 2);
        assert_eq!(
            restored
                .iter()
                .find(|r| r.shortcut == "apikey")
                .unwrap()
                .content,
            "sk-super-secret-token-123"
        );
    }

    #[test]
    fn shelf_copy_and_move_handles_collisions() {
        let tmp = tempdir().unwrap();
        let src_dir = tmp.path().join("src");
        let dst_dir = tmp.path().join("dst");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&dst_dir).unwrap();

        let f1 = src_dir.join("notes.txt");
        std::fs::write(&f1, "hello").unwrap();
        std::fs::write(dst_dir.join("notes.txt"), "existing").unwrap();

        // Copy with collision should create "notes (1).txt"
        let res = transfer_files(&[f1.clone()], &dst_dir, ShelfOpMode::Copy).unwrap();
        assert_eq!(res.succeeded, 1);
        assert!(f1.exists());
        assert!(dst_dir.join("notes (1).txt").exists());

        // Move should relocate and remove original
        let res2 = transfer_files(&[f1.clone()], &dst_dir, ShelfOpMode::Move).unwrap();
        assert_eq!(res2.succeeded, 1);
        assert!(!f1.exists());
        assert!(dst_dir.join("notes (2).txt").exists());
    }

    #[test]
    fn legacy_tauri_db_migration_imports_history_and_encrypted_secrets() {
        use crate::backup::import_from_legacy_tauri_dir;
        let tmp = tempdir().unwrap();
        let legacy_dir = tmp.path();

        // Simulate legacy Tauri app database & secret.key
        let legacy_key = SecretCipher::generate_key_bytes();
        std::fs::write(legacy_dir.join("secret.key"), legacy_key).unwrap();
        let legacy_cipher = SecretCipher::from_key_bytes(&legacy_key).unwrap();
        let enc_secret = legacy_cipher.encrypt("my-legacy-password").unwrap();

        let legacy_conn = rusqlite::Connection::open(legacy_dir.join("clipboard.db")).unwrap();
        legacy_conn
            .execute_batch(
                r#"
                CREATE TABLE clipboard_items (
                    id TEXT PRIMARY KEY,
                    content TEXT NOT NULL,
                    item_type TEXT NOT NULL,
                    timestamp INTEGER NOT NULL,
                    is_pinned INTEGER NOT NULL DEFAULT 0,
                    preview TEXT,
                    pin_order INTEGER NOT NULL DEFAULT 0,
                    html_content TEXT
                );
                CREATE TABLE text_replacements (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    shortcut TEXT NOT NULL UNIQUE,
                    content TEXT NOT NULL,
                    is_secret INTEGER NOT NULL DEFAULT 0
                );
                "#,
            )
            .unwrap();
        legacy_conn
            .execute(
                "INSERT INTO clipboard_items (id, content, item_type, timestamp) VALUES ('1', 'legacy clip', 'text', 1000)",
                [],
            )
            .unwrap();
        legacy_conn
            .execute(
                "INSERT INTO text_replacements (shortcut, content, is_secret) VALUES ('legpw', ?1, 1)",
                [&enc_secret],
            )
            .unwrap();
        drop(legacy_conn);

        // Import into brand-new ClipCoffer DB with a different master key
        let new_key = SecretCipher::generate_key_bytes();
        let db = Database::open_in_memory(&new_key).unwrap();
        let report = import_from_legacy_tauri_dir(&db, legacy_dir).unwrap();
        assert_eq!(report.clipboard_items, 1);
        assert_eq!(report.replacements, 1);

        let repls = db.get_replacements().unwrap();
        assert_eq!(repls[0].shortcut, "legpw");
        assert_eq!(repls[0].content, "my-legacy-password");
        assert!(repls[0].is_secret);
    }
}
