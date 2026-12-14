pub mod archive;
pub mod backup;
pub mod content;
pub mod crypto;
pub mod database;
pub mod error;
pub mod image_tools;
pub mod keyring;
pub mod models;
pub mod ocr;
pub mod shelf;
pub mod symbols;
pub mod template;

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
                source_app: None,
            })
            .unwrap();
        let b = db
            .add_item(NewClipboardItem {
                content: "beta text".into(),
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content: None,
                image_bytes: None,
                source_app: None,
            })
            .unwrap();
        let c = db
            .add_item(NewClipboardItem {
                content: "gamma text".into(),
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content: None,
                image_bytes: None,
                source_app: None,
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
                source_app: None,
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

    #[test]
    fn content_classification_transforms_and_fuzzy_search() {
        use crate::content::{
            apply_text_transform, classify_text, extract_url_domain, format_hex, format_hsl,
            format_rgb, fuzzy_filter_items, parse_color_rgb, TextTransform,
        };

        assert_eq!(classify_text("https://github.com/rust-lang"), ClipboardItemType::Link);
        assert_eq!(extract_url_domain("https://www.github.com/foo").as_deref(), Some("github.com"));
        assert_eq!(classify_text("#38bdf8"), ClipboardItemType::Color);
        assert_eq!(parse_color_rgb("#38bdf8"), Some((56, 189, 248)));
        assert_eq!(format_hex(56, 189, 248), "#38BDF8");
        assert_eq!(format_rgb(56, 189, 248), "rgb(56, 189, 248)");
        assert!(format_hsl(56, 189, 248).starts_with("hsl("));
        assert_eq!(classify_text("hello world"), ClipboardItemType::Text);

        assert_eq!(apply_text_transform("hello world", TextTransform::Uppercase).unwrap(), "HELLO WORLD");
        assert_eq!(apply_text_transform("hello world", TextTransform::TitleCase).unwrap(), "Hello World");
        assert_eq!(apply_text_transform("  a \n b  ", TextTransform::TrimWhitespace).unwrap(), "a\nb");
        assert_eq!(
            apply_text_transform(r#"{"a":1}"#, TextTransform::PrettyJson).unwrap(),
            "{\n  \"a\": 1\n}"
        );
        assert_eq!(apply_text_transform("<b>hi</b>", TextTransform::StripHtml).unwrap(), "hi");

        let key = SecretCipher::generate_key_bytes();
        let db = Database::open_in_memory(&key).unwrap();
        let item = db
            .add_item(NewClipboardItem {
                content: "ClipCoffer Native Linux".into(),
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content: None,
                image_bytes: None,
                source_app: Some("firefox".into()),
            })
            .unwrap();
        let hits = fuzzy_filter_items(vec![item], "clpnv");
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn template_placeholders_and_cursor_offset() {
        use crate::template::expand_template;

        let res = expand_template("Hello {clipboard}! [{cursor}]", Some("World"));
        assert_eq!(res.text, "Hello World! []");
        assert_eq!(res.cursor_back_steps, 1);

        let date_res = expand_template("Date: {date:%Y}", None);
        assert!(date_res.text.starts_with("Date: 20"));
        assert_eq!(date_res.cursor_back_steps, 0);
    }

    #[test]
    fn symbols_and_collections_and_recent_persistence() {
        use crate::symbols::{
            lookup_symbol_entry, search_all_symbols, search_emojis, search_general_symbols,
            search_math_symbols,
        };

        let math = search_math_symbols("integral", "All");
        assert!(math.iter().any(|s| s.glyph == "∫"));
        assert!(search_math_symbols("", "All").len() > 800);

        let all_general = search_general_symbols("", "All");
        assert!(all_general.len() > 800);
        let dashes = search_general_symbols("long hyphen", "All");
        assert!(dashes.iter().any(|s| s.glyph == "—"));
        let underlines = search_general_symbols("long underline", "All");
        assert!(underlines.iter().any(|s| s.glyph == "＿"));
        let stars = search_general_symbols("star", "Stars & Marks");
        assert!(stars.iter().any(|s| s.glyph == "★"));
        let rects = search_general_symbols("rectangle", "Shapes & Blocks");
        assert!(rects.iter().any(|s| s.glyph == "▬"));

        let em = lookup_symbol_entry("—", "math");
        assert_eq!(em.codepoint, "U+2014");
        assert!(em.name.contains("Em Dash"));

        let cross = search_all_symbols("em dash", 20);
        assert!(cross.iter().any(|s| s.glyph == "—"));

        let emojis = search_emojis("fire", "All", 20);
        assert!(emojis.iter().any(|s| s.glyph == "🔥"));

        // CLDR synonym & flag alias search
        let usa = search_emojis("USA", "All", 10);
        assert_eq!(usa.first().map(|s| s.glyph.as_str()), Some("🇺🇸"));
        let america = search_emojis("America", "All", 10);
        assert!(america.iter().take(5).any(|s| s.glyph == "🇺🇸"));
        let uk = search_emojis("Britain", "All", 10);
        assert_eq!(uk.first().map(|s| s.glyph.as_str()), Some("🇬🇧"));
        let happy = search_emojis("happy", "All", 20);
        assert!(happy.iter().any(|s| s.glyph == "😀"));

        // Fuzzy typo tolerance via nucleo-matcher
        let fuzzy_math = search_math_symbols("intgral", "All");
        assert!(fuzzy_math.iter().any(|s| s.glyph == "∫"));
        let fuzzy_rect = search_general_symbols("rectngle", "All");
        assert!(fuzzy_rect.iter().any(|s| s.glyph == "▬"));

        // Tab & category grouping hygiene
        let math_letterlike = search_math_symbols("", "Calculus & Letterlike");
        assert!(!math_letterlike.iter().any(|s| s.glyph == "™"));
        let dashes_only = search_general_symbols("", "Dashes & Lines");
        assert!(!dashes_only.iter().any(|s| s.glyph == "“"));
        let circled = search_general_symbols("", "Enclosed & Circled");
        assert!(circled.iter().any(|s| s.glyph == "❶"));

        let key = SecretCipher::generate_key_bytes();
        let db = Database::open_in_memory(&key).unwrap();
        let col = db.create_collection("Work", "#38bdf8").unwrap();
        assert_eq!(db.get_collections().unwrap().len(), 1);
        db.rename_collection(col.id, "Projects").unwrap();
        assert_eq!(db.get_collections().unwrap()[0].name, "Projects");

        db.record_recent_symbol("∫", "math").unwrap();
        db.record_recent_symbol("🔥", "emoji").unwrap();
        let recents = db.get_recent_symbols(10).unwrap();
        assert_eq!(recents.len(), 2);
        assert_eq!(recents[0].symbol, "🔥");
    }

    #[test]
    fn archive_and_image_tools_roundtrip() {
        use crate::archive::{compress_paths, ArchiveFormat};
        use crate::image_tools::{process_image_file, ImageOutputFormat, ImageProcessOptions};

        let dir = tempdir().unwrap();
        let f1 = dir.path().join("hello.txt");
        std::fs::write(&f1, b"clipcoffer archive test").unwrap();

        let zip_out = dir.path().join("bundle.zip");
        compress_paths(&[f1.clone()], &zip_out, ArchiveFormat::Zip).unwrap();
        assert!(zip_out.exists());
        assert!(std::fs::metadata(&zip_out).unwrap().len() > 20);

        let tgz_out = dir.path().join("bundle.tar.gz");
        compress_paths(&[f1], &tgz_out, ArchiveFormat::TarGz).unwrap();
        assert!(tgz_out.exists());

        // Generate a 20x10 PNG and resize to 50% JPEG
        let img = image::RgbaImage::from_pixel(20, 10, image::Rgba([56, 189, 248, 255]));
        let src_png = dir.path().join("sample.png");
        img.save(&src_png).unwrap();
        let dst_jpg = dir.path().join("sample_small.jpg");
        let summary = process_image_file(
            &src_png,
            &dst_jpg,
            &ImageProcessOptions {
                scale_percent: Some(50),
                format: ImageOutputFormat::Jpeg,
                quality: 80,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(summary.orig_dims, (20, 10));
        assert_eq!(summary.new_dims, (10, 5));
        assert!(dst_jpg.exists());
    }
}
