use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use crate::crypto::SecretCipher;
use crate::error::{CoreError, Result};
use crate::models::APP_ID;

const KEYRING_LABEL: &str = "ClipCoffer Master Encryption Key";
const ATTR_APP: &str = "application";
const ATTR_KIND: &str = "kind";
const ATTR_KIND_VAL: &str = "aes256-master-key";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeySource {
    SystemKeyring,
    LocalFallbackFile,
}

/// Loads or creates the 32-byte AES-256 master key using Freedesktop Secret Service
/// (GNOME Keyring on Ubuntu). Falls back to a `0600` local key file if Secret Service
/// is unavailable (e.g., headless CI or minimal window managers).
pub async fn load_or_create_master_key(fallback_path: &Path) -> Result<(Vec<u8>, KeySource)> {
    match load_or_create_via_secret_service().await {
        Ok(key) => {
            tracing::info!("Loaded ClipCoffer master key from system keyring");
            Ok((key, KeySource::SystemKeyring))
        }
        Err(err) => {
            tracing::warn!(
                "System keyring unavailable ({err}); falling back to 0600 key file at {}",
                fallback_path.display()
            );
            let key = load_or_create_local_file(fallback_path)?;
            Ok((key, KeySource::LocalFallbackFile))
        }
    }
}

async fn load_or_create_via_secret_service() -> std::result::Result<Vec<u8>, String> {
    let keyring = oo7::Keyring::new()
        .await
        .map_err(|e| format!("Failed to open Secret Service keyring: {e}"))?;

    let mut attrs = HashMap::new();
    attrs.insert(ATTR_APP, APP_ID);
    attrs.insert(ATTR_KIND, ATTR_KIND_VAL);

    let items = keyring
        .search_items(&attrs)
        .await
        .map_err(|e| format!("Failed to search keyring: {e}"))?;

    if let Some(item) = items.into_iter().next() {
        let secret = item
            .secret()
            .await
            .map_err(|e| format!("Failed to read secret from keyring: {e}"))?;
        let bytes = secret.as_bytes().to_vec();
        if bytes.len() == 32 {
            return Ok(bytes);
        }
    }

    let key = SecretCipher::generate_key_bytes();
    keyring
        .create_item(KEYRING_LABEL, &attrs, &key[..], true)
        .await
        .map_err(|e| format!("Failed to store key in keyring: {e}"))?;

    Ok(key.to_vec())
}

pub fn load_or_create_local_file(path: &Path) -> Result<Vec<u8>> {
    if path.exists() {
        let bytes = fs::read(path)?;
        if bytes.len() != 32 {
            return Err(CoreError::Keyring(format!(
                "Invalid key file length: expected 32, got {}",
                bytes.len()
            )));
        }
        return Ok(bytes);
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let key = SecretCipher::generate_key_bytes();
    fs::write(path, key)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    Ok(key.to_vec())
}
