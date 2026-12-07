use std::fs;
use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::models::ShelfOpMode;

#[derive(Debug, Default)]
pub struct FileOpSummary {
    pub succeeded: usize,
    pub failed: Vec<(PathBuf, String)>,
}

/// Copies or moves a list of files/folders into `dest_dir`, avoiding accidental overwrites
/// by appending a numeric suffix when a target name already exists.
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
            ShelfOpMode::Copy => copy_path(src, &target),
            ShelfOpMode::Move => move_path(src, &target),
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

fn copy_path(src: &Path, dst: &Path) -> std::io::Result<()> {
    if src.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            copy_path(&entry.path(), &dst.join(entry.file_name()))?;
        }
        Ok(())
    } else {
        fs::copy(src, dst)?;
        Ok(())
    }
}

fn move_path(src: &Path, dst: &Path) -> std::io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) => {
            // Cross-device move fallback: copy then remove
            copy_path(src, dst)?;
            if src.is_dir() {
                fs::remove_dir_all(src)?;
            } else {
                fs::remove_file(src)?;
            }
            Ok(())
        }
    }
}
