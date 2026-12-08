use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::Result;
use crate::models::ShelfOpMode;

const IO_BUF_SIZE: usize = 256 * 1024; // 256 KiB streaming buffer for fast I/O

#[derive(Debug, Default)]
pub struct FileOpSummary {
    pub succeeded: usize,
    pub failed: Vec<(PathBuf, String)>,
}

/// Copies or moves a list of files/folders into `dest_dir`, avoiding accidental overwrites
/// by appending a numeric suffix when a target name already exists.
///
/// Fault-tolerant guarantees (safe for external/removable drives):
/// - Same-filesystem moves use an instant atomic `rename(2)`.
/// - Cross-device moves and copies stream into a hidden sibling `.clipcoffer.tmp.<uuid>`,
///   `fsync` every written file, verify byte count + SHA-256 integrity of the destination
///   against the source, and atomically rename into place.
/// - On ANY I/O error (e.g., sudden USB drive disconnect), the partial staging file/folder
///   is rolled back and deleted while the original source files remain 100% intact.
pub fn transfer_files(
    sources: &[PathBuf],
    dest_dir: &Path,
    mode: ShelfOpMode,
) -> Result<FileOpSummary> {
    fs::create_dir_all(dest_dir)?;
    let mut summary = FileOpSummary::default();

    for src in sources {
        if !src.exists() {
            summary
                .failed
                .push((src.clone(), "Source path does not exist".into()));
            continue;
        }

        let Some(name) = src.file_name() else {
            summary
                .failed
                .push((src.clone(), "Invalid file name".into()));
            continue;
        };

        let target = unique_dest_path(dest_dir, name);
        let op_result = match mode {
            ShelfOpMode::Copy => safe_copy_atomic(src, &target),
            ShelfOpMode::Move => safe_move_atomic(src, &target),
        };

        match op_result {
            Ok(()) => summary.succeeded += 1,
            Err(e) => summary.failed.push((src.clone(), e.to_string())),
        }
    }

    Ok(summary)
}

fn unique_dest_path(dest_dir: &Path, file_name: &std::ffi::OsStr) -> PathBuf {
    let initial = dest_dir.join(file_name);
    if !initial.exists() {
        return initial;
    }

    let path_ref = Path::new(file_name);
    let stem = path_ref
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let ext = path_ref.extension().and_then(|e| e.to_str());

    for n in 1..10_000 {
        let candidate_name = match ext {
            Some(e) => format!("{stem} ({n}).{e}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = dest_dir.join(candidate_name);
        if !candidate.exists() {
            return candidate;
        }
    }
    initial
}

fn staging_sibling_path(dst: &Path) -> io::Result<PathBuf> {
    let parent = dst
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Destination has no parent"))?;
    Ok(parent.join(format!(".clipcoffer.tmp.{}", Uuid::new_v4())))
}

fn cleanup_path(path: &Path) {
    if path.is_dir() {
        let _ = fs::remove_dir_all(path);
    } else if path.exists() {
        let _ = fs::remove_file(path);
    }
}

fn sync_dir(dir: &Path) {
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
}

/// Copies a single file with 256 KiB streaming, `sync_all()` durability, and full SHA-256
/// read-back verification so truncated or corrupted writes are detected before committing.
fn copy_and_verify_file(src: &Path, dst_staged: &Path) -> io::Result<()> {
    let src_meta = fs::metadata(src)?;
    let expected_len = src_meta.len();

    let mut reader = File::open(src)?;
    let mut writer = File::create(dst_staged)?;
    let mut buf = vec![0u8; IO_BUF_SIZE];
    let mut src_hasher = Sha256::new();
    let mut copied: u64 = 0;

    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n])?;
        src_hasher.update(&buf[..n]);
        copied += n as u64;
    }

    writer.flush()?;
    writer.sync_all()?;
    drop(writer);

    if copied != expected_len {
        return Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            format!("Truncated read from source ({copied} of {expected_len} bytes)"),
        ));
    }

    let expected_hash = src_hasher.finalize();

    // Read-back verification of staged destination file
    let dst_meta = fs::metadata(dst_staged)?;
    if dst_meta.len() != expected_len {
        return Err(io::Error::new(
            io::ErrorKind::WriteZero,
            format!(
                "Destination size mismatch ({} vs {expected_len} bytes)",
                dst_meta.len()
            ),
        ));
    }

    let mut verify_reader = File::open(dst_staged)?;
    let mut dst_hasher = Sha256::new();
    loop {
        let n = verify_reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst_hasher.update(&buf[..n]);
    }
    if dst_hasher.finalize() != expected_hash {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Destination SHA-256 verification mismatch",
        ));
    }

    let _ = fs::set_permissions(dst_staged, src_meta.permissions());
    Ok(())
}

fn copy_tree_verified(src: &Path, dst_staged: &Path) -> io::Result<()> {
    if src.is_dir() {
        fs::create_dir_all(dst_staged)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_tree_verified(&entry.path(), &dst_staged.join(entry.file_name()))?;
        }
        sync_dir(dst_staged);
        Ok(())
    } else {
        copy_and_verify_file(src, dst_staged)
    }
}

/// Fault-tolerant atomic copy: stages into a hidden sibling temp path, verifies SHA-256 + fsync,
/// then atomically renames into `dst`. Cleans up temp staging on any failure.
pub fn safe_copy_atomic(src: &Path, dst: &Path) -> io::Result<()> {
    let tmp = staging_sibling_path(dst)?;
    if let Err(err) = copy_tree_verified(src, &tmp) {
        cleanup_path(&tmp);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp, dst) {
        cleanup_path(&tmp);
        return Err(err);
    }
    if let Some(parent) = dst.parent() {
        sync_dir(parent);
    }
    Ok(())
}

/// Fault-tolerant atomic move:
/// 1. Tries fast `O(1)` atomic `fs::rename(src, dst)` (instant on same filesystem).
/// 2. On cross-device (`EXDEV`, e.g., external USB drive -> local disk), performs a full
///    staged, `fsync`ed, SHA-256-verified copy + atomic rename to `dst`, and ONLY deletes
///    `src` after `dst` is 100% committed and verified. If anything fails (e.g., drive
///    disconnected mid-transfer), `src` is untouched and any partial staging is removed.
pub fn safe_move_atomic(src: &Path, dst: &Path) -> io::Result<()> {
    if fs::rename(src, dst).is_ok() {
        if let Some(parent) = dst.parent() {
            sync_dir(parent);
        }
        return Ok(());
    }

    safe_copy_atomic(src, dst)?;

    // Source removal happens strictly AFTER destination is verified & atomically committed
    if src.is_dir() {
        fs::remove_dir_all(src)?;
    } else {
        fs::remove_file(src)?;
    }
    Ok(())
}
