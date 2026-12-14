use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use uuid::Uuid;

use crate::app_data_dir;
use crate::error::{CoreError, Result};

#[derive(Debug, Clone, Copy)]
pub struct OcrLanguage {
    pub code: &'static str,
    pub name: &'static str,
    pub native_name: &'static str,
    pub is_rtl: bool,
}

pub const OCR_LANGUAGES: &[OcrLanguage] = &[
    OcrLanguage { code: "eng", name: "English", native_name: "English", is_rtl: false },
    OcrLanguage { code: "fas", name: "Persian", native_name: "فارسی", is_rtl: true },
    OcrLanguage { code: "ara", name: "Arabic", native_name: "العربية", is_rtl: true },
    OcrLanguage { code: "deu", name: "German", native_name: "Deutsch", is_rtl: false },
    OcrLanguage { code: "rus", name: "Russian", native_name: "Русский", is_rtl: false },
    OcrLanguage { code: "chi_sim", name: "Chinese (Simplified)", native_name: "简体中文", is_rtl: false },
    OcrLanguage { code: "chi_tra", name: "Chinese (Traditional)", native_name: "繁體中文", is_rtl: false },
    OcrLanguage { code: "fra", name: "French", native_name: "Français", is_rtl: false },
    OcrLanguage { code: "spa", name: "Spanish", native_name: "Español", is_rtl: false },
    OcrLanguage { code: "tur", name: "Turkish", native_name: "Türkçe", is_rtl: false },
    OcrLanguage { code: "ita", name: "Italian", native_name: "Italiano", is_rtl: false },
    OcrLanguage { code: "por", name: "Portuguese", native_name: "Português", is_rtl: false },
    OcrLanguage { code: "jpn", name: "Japanese", native_name: "日本語", is_rtl: false },
    OcrLanguage { code: "kor", name: "Korean", native_name: "한국어", is_rtl: false },
    OcrLanguage { code: "hin", name: "Hindi", native_name: "हिन्दी", is_rtl: false },
    OcrLanguage { code: "ukr", name: "Ukrainian", native_name: "Українська", is_rtl: false },
    OcrLanguage { code: "pol", name: "Polish", native_name: "Polski", is_rtl: false },
    OcrLanguage { code: "nld", name: "Dutch", native_name: "Nederlands", is_rtl: false },
];

const SYSTEM_TESSDATA_DIRS: &[&str] = &[
    "/usr/share/tesseract-ocr/5/tessdata",
    "/usr/share/tesseract-ocr/4.00/tessdata",
    "/usr/share/tessdata",
    "/usr/local/share/tessdata",
];

const TESSDATA_FAST_BASE_URL: &str =
    "https://raw.githubusercontent.com/tesseract-ocr/tessdata_fast/main";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangInstallState {
    NotInstalled,
    SystemSymlink,
    LocalDownloaded,
}

pub fn tessdata_dir() -> PathBuf {
    app_data_dir().join("tessdata")
}

/// Checks whether the `tesseract` binary is available on PATH and returns its version line.
pub fn detect_tesseract_version() -> Option<String> {
    let out = Command::new("tesseract").arg("--version").output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().next().map(|s| s.trim().to_string())
}

/// Ensures `~/.local/share/clipcoffer/tessdata/` exists and symlinks any system-installed
/// `.traineddata` files across Linux distros so Tesseract can use both system and user-downloaded
/// language models together in a single `--tessdata-dir`.
pub fn sync_system_tessdata() -> Result<PathBuf> {
    let dir = tessdata_dir();
    fs::create_dir_all(&dir)?;

    let mut linked = 0usize;
    for sys_dir_str in SYSTEM_TESSDATA_DIRS {
        let sys_dir = Path::new(sys_dir_str);
        if !sys_dir.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(sys_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("traineddata") {
                continue;
            }
            let Some(file_name) = path.file_name() else {
                continue;
            };
            let dest = dir.join(file_name);
            if dest.exists() || dest.symlink_metadata().is_ok() {
                continue;
            }
            #[cfg(unix)]
            {
                if std::os::unix::fs::symlink(&path, &dest).is_ok() {
                    linked += 1;
                }
            }
        }
    }

    if linked > 0 {
        tracing::info!(
            "Linked {linked} system Tesseract language file(s) into {}",
            dir.display()
        );
    }
    Ok(dir)
}

pub fn language_state(code: &str) -> LangInstallState {
    let path = tessdata_dir().join(format!("{code}.traineddata"));
    match fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                LangInstallState::SystemSymlink
            } else {
                LangInstallState::LocalDownloaded
            }
        }
        Err(_) => LangInstallState::NotInstalled,
    }
}

/// Returns the file size in bytes of a locally downloaded OCR language pack, if present.
pub fn local_language_size_bytes(code: &str) -> Option<u64> {
    let path = tessdata_dir().join(format!("{code}.traineddata"));
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() {
        None
    } else {
        Some(meta.len())
    }
}

pub fn list_installed_languages() -> Vec<String> {
    let _ = sync_system_tessdata();
    let dir = tessdata_dir();
    let mut langs = BTreeSet::new();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("traineddata") {
                if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                    if stem != "osd" {
                        langs.insert(stem.to_string());
                    }
                }
            }
        }
    }
    langs.into_iter().collect()
}

/// Downloads a language `.traineddata` pack from the official open-source `tesseract-ocr/tessdata_fast`
/// repository into `~/.local/share/clipcoffer/tessdata/` atomically (no root/sudo needed).
pub fn download_language(code: &str) -> Result<PathBuf> {
    let code = code.trim();
    if code.is_empty() || !code.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return Err(CoreError::InvalidInput(format!("Invalid OCR language code: {code}")));
    }

    let dir = sync_system_tessdata()?;
    let dest = dir.join(format!("{code}.traineddata"));
    let tmp = dir.join(format!(".{code}.traineddata.tmp.{}", Uuid::new_v4()));
    let url = format!("{TESSDATA_FAST_BASE_URL}/{code}.traineddata");

    tracing::info!("Downloading Tesseract language pack '{code}' from {url}");

    let resp = ureq::get(&url)
        .timeout(std::time::Duration::from_secs(60))
        .call()
        .map_err(|e| {
            tracing::error!("Failed to download OCR language '{code}': {e}");
            CoreError::InvalidInput(format!("Download failed for '{code}': {e}"))
        })?;

    let mut reader = resp.into_reader();
    let mut file = File::create(&tmp)?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut total: u64 = 0;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        total += n as u64;
    }
    file.flush()?;
    drop(file);

    if total < 1024 {
        let _ = fs::remove_file(&tmp);
        return Err(CoreError::InvalidInput(format!(
            "Downloaded file for '{code}' was unexpectedly small ({total} bytes)"
        )));
    }

    // If a symlink existed before, replace it cleanly
    if dest.symlink_metadata().is_ok() {
        let _ = fs::remove_file(&dest);
    }
    fs::rename(&tmp, &dest)?;
    tracing::info!(
        "Installed OCR language '{code}' ({} bytes) at {}",
        total,
        dest.display()
    );
    Ok(dest)
}

/// Removes a user-downloaded language pack. Never modifies system `/usr/share` files.
pub fn remove_local_language(code: &str) -> Result<()> {
    let path = tessdata_dir().join(format!("{code}.traineddata"));
    if let Ok(meta) = fs::symlink_metadata(&path) {
        if meta.file_type().is_symlink() {
            return Err(CoreError::InvalidInput(
                "System-installed language packs cannot be deleted from ClipCoffer".into(),
            ));
        }
        fs::remove_file(&path)?;
        tracing::info!("Removed local OCR language pack '{code}'");
    }
    Ok(())
}

/// Runs local Tesseract OCR on PNG/image bytes using the specified languages (e.g., `["eng", "fas"]`).
pub fn run_ocr_on_image_bytes(image_bytes: &[u8], langs: &[String]) -> Result<String> {
    if detect_tesseract_version().is_none() {
        return Err(CoreError::InvalidInput(
            "Tesseract OCR is not installed. Install it via your distro package manager (e.g., `sudo apt install tesseract-ocr`, `sudo dnf install tesseract`, or `sudo pacman -S tesseract`).".into(),
        ));
    }

    let dir = sync_system_tessdata()?;
    let installed = list_installed_languages();

    let mut active: Vec<String> = langs
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty() && installed.contains(s))
        .collect();

    if active.is_empty() {
        if installed.contains(&"eng".to_string()) {
            active.push("eng".to_string());
        } else if let Some(first) = installed.first() {
            active.push(first.clone());
        } else {
            return Err(CoreError::InvalidInput(
                "No Tesseract language packs installed. Open Settings → OCR & Languages to download English or another language.".into(),
            ));
        }
    }

    let lang_arg = active.join("+");
    tracing::info!(
        "Running local Tesseract OCR (langs={}, input_bytes={})",
        lang_arg,
        image_bytes.len()
    );

    let mut child = Command::new("tesseract")
        .arg("stdin")
        .arg("stdout")
        .arg("--tessdata-dir")
        .arg(&dir)
        .arg("-l")
        .arg(&lang_arg)
        .arg("--psm")
        .arg("3")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| CoreError::Io(io::Error::other(format!("Failed to launch tesseract: {e}"))))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(image_bytes)?;
    }

    let output = child.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        tracing::error!("Tesseract OCR failed: {}", stderr.trim());
        return Err(CoreError::InvalidInput(format!(
            "OCR failed: {}",
            stderr.trim()
        )));
    }

    let extracted = String::from_utf8_lossy(&output.stdout).trim().to_string();
    tracing::info!(
        "Tesseract OCR succeeded (langs={}, extracted_chars={})",
        lang_arg,
        extracted.chars().count()
    );
    Ok(extracted)
}
