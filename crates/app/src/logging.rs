use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use clipcoffer_core::app_data_dir;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

pub const MAX_LOG_FILE_BYTES: u64 = 5 * 1024 * 1024; // 5 MB
const CURRENT_LOG_NAME: &str = "clipcoffer.log";
const PREV_LOG_NAME: &str = "clipcoffer.log.1";
const VERSION_FILE_NAME: &str = ".version";

pub fn log_dir() -> PathBuf {
    app_data_dir().join("logs")
}

/// Cleans existing log files whenever the running application version differs from
/// the version recorded in `logs/.version` (covers upgrades, downgrades, and first run).
pub fn clean_logs_if_version_changed(dir: &Path, current_version: &str) -> bool {
    let version_path = dir.join(VERSION_FILE_NAME);
    let recorded = fs::read_to_string(&version_path)
        .ok()
        .map(|s| s.trim().to_string());
    if recorded.as_deref() == Some(current_version) {
        return false;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && entry.file_name().to_string_lossy() != VERSION_FILE_NAME {
                let _ = fs::remove_file(&path);
            }
        }
    }
    let _ = fs::write(&version_path, current_version);
    true
}

fn prune_extra_log_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str != CURRENT_LOG_NAME
            && name_str != PREV_LOG_NAME
            && name_str != VERSION_FILE_NAME
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

struct RotatingState {
    dir: PathBuf,
    file: Option<File>,
    current_size: u64,
}

impl RotatingState {
    fn new(dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&dir);
        clean_logs_if_version_changed(&dir, env!("CARGO_PKG_VERSION"));
        prune_extra_log_files(&dir);
        let current_path = dir.join(CURRENT_LOG_NAME);
        let current_size = fs::metadata(&current_path).map(|m| m.len()).unwrap_or(0);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&current_path)
            .ok();
        Self {
            dir,
            file,
            current_size,
        }
    }

    fn rotate(&mut self) {
        self.file.take();
        let current_path = self.dir.join(CURRENT_LOG_NAME);
        let prev_path = self.dir.join(PREV_LOG_NAME);
        if prev_path.exists() {
            let _ = fs::remove_file(&prev_path);
        }
        if current_path.exists() {
            let _ = fs::rename(&current_path, &prev_path);
        }
        prune_extra_log_files(&self.dir);
        self.current_size = 0;
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&current_path)
            .ok();
    }

    fn write_bytes(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.current_size + (buf.len() as u64) > MAX_LOG_FILE_BYTES {
            self.rotate();
        }
        if let Some(ref mut f) = self.file {
            f.write_all(buf)?;
            self.current_size += buf.len() as u64;
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(ref mut f) = self.file {
            f.flush()?;
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct RotatingLogMakeWriter {
    state: Arc<Mutex<RotatingState>>,
    enabled: Arc<AtomicBool>,
}

pub struct RotatingLogWriter {
    state: Arc<Mutex<RotatingState>>,
    enabled: Arc<AtomicBool>,
}

impl Write for RotatingLogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if !self.enabled.load(Ordering::Relaxed) {
            return Ok(buf.len());
        }
        if let Ok(mut guard) = self.state.lock() {
            guard.write_bytes(buf)
        } else {
            Ok(buf.len())
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.enabled.load(Ordering::Relaxed) {
            return Ok(());
        }
        if let Ok(mut guard) = self.state.lock() {
            guard.flush()
        } else {
            Ok(())
        }
    }
}

impl<'a> MakeWriter<'a> for RotatingLogMakeWriter {
    type Writer = RotatingLogWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RotatingLogWriter {
            state: self.state.clone(),
            enabled: self.enabled.clone(),
        }
    }
}

pub fn init_logging(enabled: Arc<AtomicBool>) {
    let dir = log_dir();
    let state = Arc::new(Mutex::new(RotatingState::new(dir)));
    let make_writer = RotatingLogMakeWriter { state, enabled };

    let stdout_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "clipcoffer=info,clipcoffer_core=info,clipcoffer_platform=info".into());
    let file_filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "clipcoffer=info,clipcoffer_core=info,clipcoffer_platform=info".into());

    let stdout_layer = tracing_subscriber::fmt::layer().with_target(true);
    let file_layer = tracing_subscriber::fmt::layer()
        .with_writer(make_writer)
        .with_ansi(false)
        .with_target(true);

    use tracing_subscriber::Layer;
    let _ = tracing_subscriber::registry()
        .with(stdout_layer.with_filter(stdout_filter))
        .with(file_layer.with_filter(file_filter))
        .try_init();

    // Ensure panics (including those inside GTK signal handlers) are recorded in clipcoffer.log
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info
            .payload()
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| info.payload().downcast_ref::<String>().map(String::as_str))
            .unwrap_or("<non-string panic payload>");
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown location>".to_string());
        let bt = std::backtrace::Backtrace::force_capture();
        tracing::error!(
            location = %location,
            payload = %payload,
            backtrace = %bt,
            "FATAL PANIC in ClipCoffer"
        );
        prev_hook(info);
    }));
}

/// Reads current resident set size (RSS) in megabytes from `/proc/self/status`.
pub fn process_rss_mb() -> Option<f64> {
    let status = fs::read_to_string("/proc/self/status").ok()?;
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            let kb_str = rest.trim().split_whitespace().next()?;
            let kb: f64 = kb_str.parse().ok()?;
            return Some((kb / 1024.0 * 10.0).round() / 10.0);
        }
    }
    None
}

pub fn log_resource_snapshot(event: &str) {
    let rss_mb = process_rss_mb().unwrap_or(0.0);
    tracing::info!(event = event, rss_mb = rss_mb, "App diagnostics");
}

/// Deletes all diagnostic log files in the log directory.
/// Returns the number of files deleted.
pub fn delete_all_logs() -> anyhow::Result<usize> {
    let dir = log_dir();
    if !dir.exists() {
        return Ok(0);
    }
    let mut removed = 0usize;
    for entry in fs::read_dir(&dir)?.flatten() {
        let path = entry.path();
        if path.is_file() && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

/// Packages the current and previous rotated log files into a standard `.zip` archive.
/// Returns the number of log files included.
pub fn export_logs_zip(dest: &Path) -> anyhow::Result<usize> {
    let dir = log_dir();
    let mut entries: Vec<(&str, Vec<u8>)> = Vec::new();
    for name in [CURRENT_LOG_NAME, PREV_LOG_NAME] {
        let path = dir.join(name);
        if path.exists() {
            if let Ok(bytes) = fs::read(&path) {
                entries.push((name, bytes));
            }
        }
    }

    let mut out = File::create(dest)?;
    let mut central_dir: Vec<u8> = Vec::new();
    let mut offset: u32 = 0;

    for (name, data) in &entries {
        let name_bytes = name.as_bytes();
        let crc = crc32fast::hash(data);
        let size = data.len() as u32;

        // Local file header (30 bytes + filename)
        let mut lfh = Vec::with_capacity(30 + name_bytes.len());
        lfh.extend_from_slice(&0x0403_4b50u32.to_le_bytes()); // signature
        lfh.extend_from_slice(&20u16.to_le_bytes()); // version needed
        lfh.extend_from_slice(&0u16.to_le_bytes()); // flags
        lfh.extend_from_slice(&0u16.to_le_bytes()); // compression: 0 (store)
        lfh.extend_from_slice(&0u16.to_le_bytes()); // mod time
        lfh.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date
        lfh.extend_from_slice(&crc.to_le_bytes());
        lfh.extend_from_slice(&size.to_le_bytes());
        lfh.extend_from_slice(&size.to_le_bytes());
        lfh.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        lfh.extend_from_slice(&0u16.to_le_bytes()); // extra len
        lfh.extend_from_slice(name_bytes);

        out.write_all(&lfh)?;
        out.write_all(data)?;

        // Central directory header (46 bytes + filename)
        central_dir.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central_dir.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // flags
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // compression: store
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // mod time
        central_dir.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date
        central_dir.extend_from_slice(&crc.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&size.to_le_bytes());
        central_dir.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // extra len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // comment len
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central_dir.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central_dir.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central_dir.extend_from_slice(&offset.to_le_bytes());
        central_dir.extend_from_slice(name_bytes);

        offset = offset
            .saturating_add(lfh.len() as u32)
            .saturating_add(size);
    }

    let cd_offset = offset;
    let cd_size = central_dir.len() as u32;
    let count = entries.len() as u16;
    out.write_all(&central_dir)?;

    // End of central directory (22 bytes)
    out.write_all(&0x0605_4b50u32.to_le_bytes())?;
    out.write_all(&0u16.to_le_bytes())?; // disk
    out.write_all(&0u16.to_le_bytes())?; // start disk
    out.write_all(&count.to_le_bytes())?;
    out.write_all(&count.to_le_bytes())?;
    out.write_all(&cd_size.to_le_bytes())?;
    out.write_all(&cd_offset.to_le_bytes())?;
    out.write_all(&0u16.to_le_bytes())?; // comment len
    out.flush()?;

    Ok(entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_logs_when_version_changes_and_preserves_same_version() {
        let dir = std::env::temp_dir().join(format!(
            "clipcoffer_log_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(CURRENT_LOG_NAME), b"old log").unwrap();
        fs::write(dir.join(PREV_LOG_NAME), b"older log").unwrap();

        // First run with no .version file: cleans old logs and records version
        assert!(clean_logs_if_version_changed(&dir, "1.0.3"));
        assert!(!dir.join(CURRENT_LOG_NAME).exists());
        assert!(!dir.join(PREV_LOG_NAME).exists());
        assert_eq!(fs::read_to_string(dir.join(VERSION_FILE_NAME)).unwrap(), "1.0.3");

        // Write new logs for 1.0.3; same version should NOT clean them
        fs::write(dir.join(CURRENT_LOG_NAME), b"v1.0.3 log").unwrap();
        assert!(!clean_logs_if_version_changed(&dir, "1.0.3"));
        assert_eq!(fs::read_to_string(dir.join(CURRENT_LOG_NAME)).unwrap(), "v1.0.3 log");

        // Changing version (e.g. downgrade or next upgrade) cleans logs again
        assert!(clean_logs_if_version_changed(&dir, "1.0.2"));
        assert!(!dir.join(CURRENT_LOG_NAME).exists());
        assert_eq!(fs::read_to_string(dir.join(VERSION_FILE_NAME)).unwrap(), "1.0.2");

        let _ = fs::remove_dir_all(&dir);
    }
}
