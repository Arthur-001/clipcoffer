use std::fs;
use std::path::Path;

use aes_gcm::{
    aead::{Aead, AeadCore, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use hmac::Hmac;
use pbkdf2::pbkdf2;
use rand::{rngs::OsRng, Rng};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

use crate::crypto::SecretCipher;
use crate::database::Database;
use crate::error::{CoreError, Result};
use crate::models::{ClipboardItemType, NewClipboardItem, NewReplacementItem, ReplacementItem};

const PBKDF2_ITERATIONS: u32 = 600_000;

/// 100%-compatible payload format with the legacy Tauri clipboard manager backups.
#[derive(Debug, Serialize, Deserialize)]
pub struct BackupPayload {
    pub version: u32,
    pub salt: String,
    pub nonce: String,
    pub ciphertext: String,
}

fn derive_key(password: &str, salt: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    pbkdf2::<Hmac<Sha256>>(password.as_bytes(), salt, PBKDF2_ITERATIONS, &mut key)
        .expect("HMAC can be initialized with any key length");
    key
}

pub fn export_replacements(db: &Database, password: &str, file_path: &Path) -> Result<usize> {
    if password.is_empty() {
        return Err(CoreError::InvalidInput("Backup password cannot be empty".into()));
    }
    let items = db.get_replacements()?;
    let count = items.len();
    let json_data = serde_json::to_string(&items)?;

    let mut salt = [0u8; 16];
    OsRng.fill(&mut salt);
    let key = derive_key(password, &salt);

    let cipher = Aes256Gcm::new(&key.into());
    let nonce = Aes256Gcm::generate_nonce(&mut OsRng);
    let ciphertext = cipher
        .encrypt(&nonce, json_data.as_bytes())
        .map_err(|e| CoreError::Crypto(format!("Backup encryption failed: {e}")))?;

    let payload = BackupPayload {
        version: 1,
        salt: BASE64.encode(salt),
        nonce: BASE64.encode(nonce),
        ciphertext: BASE64.encode(ciphertext),
    };

    fs::write(file_path, serde_json::to_string_pretty(&payload)?)?;
    Ok(count)
}

pub fn import_replacements(db: &Database, password: &str, file_path: &Path) -> Result<usize> {
    let file_content = fs::read_to_string(file_path)?;
    let payload: BackupPayload = serde_json::from_str(&file_content)?;
    if payload.version != 1 {
        return Err(CoreError::InvalidInput(format!(
            "Unsupported backup version: {}",
            payload.version
        )));
    }

    let salt = BASE64
        .decode(&payload.salt)
        .map_err(|e| CoreError::Crypto(format!("Invalid salt: {e}")))?;
    let nonce_bytes = BASE64
        .decode(&payload.nonce)
        .map_err(|e| CoreError::Crypto(format!("Invalid nonce: {e}")))?;
    let ciphertext = BASE64
        .decode(&payload.ciphertext)
        .map_err(|e| CoreError::Crypto(format!("Invalid ciphertext: {e}")))?;

    if nonce_bytes.len() != 12 {
        return Err(CoreError::Crypto("Invalid nonce length".into()));
    }

    let key = derive_key(password, &salt);
    let cipher = Aes256Gcm::new(&key.into());
    let nonce = Nonce::from_slice(&nonce_bytes);
    let plaintext = cipher
        .decrypt(nonce, ciphertext.as_ref())
        .map_err(|_| CoreError::Crypto("Decryption failed. Incorrect password?".into()))?;

    let json_str = String::from_utf8(plaintext)
        .map_err(|e| CoreError::Crypto(format!("Invalid UTF-8 in backup: {e}")))?;
    let items: Vec<ReplacementItem> = serde_json::from_str(&json_str)?;

    let mut imported = 0usize;
    for item in items {
        db.upsert_replacement(NewReplacementItem {
            shortcut: item.shortcut,
            content: item.content,
            is_secret: item.is_secret,
        })?;
        imported += 1;
    }
    Ok(imported)
}

#[derive(Debug, Default)]
pub struct LegacyImportReport {
    pub clipboard_items: usize,
    pub replacements: usize,
}

/// Imports history and encrypted replacements from the legacy Tauri app directory
/// (`~/.local/share/com.myclipboard.app/clipboard.db` + `secret.key`).
pub fn import_from_legacy_tauri_dir(db: &Database, legacy_dir: &Path) -> Result<LegacyImportReport> {
    let legacy_db_path = legacy_dir.join("clipboard.db");
    if !legacy_db_path.exists() {
        return Err(CoreError::InvalidInput(format!(
            "Legacy database not found at {}",
            legacy_db_path.display()
        )));
    }

    let legacy_cipher = {
        let key_path = legacy_dir.join("secret.key");
        if key_path.exists() {
            let bytes = fs::read(&key_path)?;
            if bytes.len() == 32 {
                Some(SecretCipher::from_key_bytes(&bytes)?)
            } else {
                None
            }
        } else {
            None
        }
    };

    let legacy_conn = Connection::open(&legacy_db_path)?;
    let mut report = LegacyImportReport::default();

    // 1. Import clipboard items
    if let Ok(mut stmt) = legacy_conn.prepare(
        "SELECT content, item_type, preview, html_content FROM clipboard_items ORDER BY timestamp ASC",
    ) {
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
            ))
        })?;
        for row in rows.flatten() {
            let (content, item_type_str, preview, html_content) = row;
            let item_type = ClipboardItemType::from_db(&item_type_str);
            let image_bytes = if item_type == ClipboardItemType::Image {
                content
                    .strip_prefix("data:image/png;base64,")
                    .and_then(|b64| BASE64.decode(b64).ok())
            } else {
                None
            };
            db.add_item(NewClipboardItem {
                content,
                item_type,
                preview,
                html_content,
                image_bytes,
                source_app: None,
            })?;
            report.clipboard_items += 1;
        }
    }

    // 2. Import replacements (decrypting with legacy key if present)
    if let Ok(mut stmt) = legacy_conn.prepare(
        "SELECT shortcut, content, is_secret FROM text_replacements",
    ) {
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)? != 0,
            ))
        })?;
        for row in rows.flatten() {
            let (shortcut, raw_content, is_secret) = row;
            let decrypted = if is_secret && SecretCipher::is_encrypted(&raw_content) {
                if let Some(ref cipher) = legacy_cipher {
                    cipher.decrypt(&raw_content)?
                } else {
                    continue;
                }
            } else {
                raw_content
            };
            db.upsert_replacement(NewReplacementItem {
                shortcut,
                content: decrypted,
                is_secret,
            })?;
            report.replacements += 1;
        }
    }

    Ok(report)
}
