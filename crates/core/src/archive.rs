use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use flate2::write::GzEncoder;
use flate2::Compression;
use uuid::Uuid;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::error::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    TarGz,
}

impl ArchiveFormat {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::TarGz => "tar.gz",
        }
    }
}

/// Compresses a list of files and/or directories into a `.zip` or `.tar.gz` archive.
/// Uses atomic `.clipcoffer.tmp.<uuid>` staging so interrupted writes never corrupt the target.
pub fn compress_paths(
    sources: &[PathBuf],
    output_path: &Path,
    format: ArchiveFormat,
) -> Result<PathBuf> {
    if sources.is_empty() {
        return Err(CoreError::InvalidInput("No files selected to compress".into()));
    }

    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp_path = output_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(format!(".clipcoffer.archive.tmp.{}", Uuid::new_v4()));

    tracing::info!(
        "Compressing {} item(s) into {} ({:?})",
        sources.len(),
        output_path.display(),
        format
    );

    let res = match format {
        ArchiveFormat::Zip => build_zip(sources, &tmp_path),
        ArchiveFormat::TarGz => build_tar_gz(sources, &tmp_path),
    };

    if let Err(err) = res {
        let _ = fs::remove_file(&tmp_path);
        tracing::error!("Archive compression failed for {}: {err}", output_path.display());
        return Err(err);
    }

    fs::rename(&tmp_path, output_path)?;
    let size = fs::metadata(output_path).map(|m| m.len()).unwrap_or(0);
    tracing::info!(
        "Archive created successfully: {} ({} bytes)",
        output_path.display(),
        size
    );
    Ok(output_path.to_path_buf())
}

fn unique_entry_name(used: &mut HashSet<String>, base: &str) -> String {
    if used.insert(base.to_string()) {
        return base.to_string();
    }
    let path = Path::new(base);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(base);
    let ext = path.extension().and_then(|e| e.to_str());
    for n in 1..10_000 {
        let candidate = match ext {
            Some(e) => format!("{stem}_{n}.{e}"),
            None => format!("{stem}_{n}"),
        };
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    base.to_string()
}

fn build_zip(sources: &[PathBuf], tmp_path: &Path) -> Result<()> {
    let file = File::create(tmp_path)?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);

    let mut used_top = HashSet::new();
    let mut buf = vec![0u8; 64 * 1024];

    for src in sources {
        if !src.exists() {
            tracing::warn!("Skipping missing archive source: {}", src.display());
            continue;
        }
        let raw_name = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("item");
        let top_name = unique_entry_name(&mut used_top, raw_name);

        if src.is_dir() {
            add_dir_to_zip(&mut zip, src, &top_name, options, &mut buf)?;
        } else {
            add_file_to_zip(&mut zip, src, &top_name, options, &mut buf)?;
        }
    }

    zip.finish()
        .map_err(|e| CoreError::Io(io::Error::other(e.to_string())))?;
    Ok(())
}

fn add_file_to_zip(
    zip: &mut ZipWriter<File>,
    src: &Path,
    entry_name: &str,
    options: SimpleFileOptions,
    buf: &mut [u8],
) -> Result<()> {
    zip.start_file(entry_name, options)
        .map_err(|e| CoreError::Io(io::Error::other(e.to_string())))?;
    let mut f = File::open(src)?;
    loop {
        let n = f.read(buf)?;
        if n == 0 {
            break;
        }
        zip.write_all(&buf[..n])?;
    }
    Ok(())
}

fn add_dir_to_zip(
    zip: &mut ZipWriter<File>,
    dir: &Path,
    prefix: &str,
    options: SimpleFileOptions,
    buf: &mut [u8],
) -> Result<()> {
    let dir_entry = format!("{prefix}/");
    zip.add_directory(dir_entry, options)
        .map_err(|e| CoreError::Io(io::Error::other(e.to_string())))?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let child_name = entry.file_name();
        let child_str = child_name.to_string_lossy();
        let rel = format!("{prefix}/{child_str}");
        if path.is_dir() {
            add_dir_to_zip(zip, &path, &rel, options, buf)?;
        } else if path.is_file() {
            add_file_to_zip(zip, &path, &rel, options, buf)?;
        }
    }
    Ok(())
}

fn build_tar_gz(sources: &[PathBuf], tmp_path: &Path) -> Result<()> {
    let file = File::create(tmp_path)?;
    let enc = GzEncoder::new(file, Compression::default());
    let mut tar_builder = tar::Builder::new(enc);
    let mut used_top = HashSet::new();

    for src in sources {
        if !src.exists() {
            tracing::warn!("Skipping missing tar.gz source: {}", src.display());
            continue;
        }
        let raw_name = src
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("item");
        let top_name = unique_entry_name(&mut used_top, raw_name);

        if src.is_dir() {
            tar_builder.append_dir_all(&top_name, src)?;
        } else {
            tar_builder.append_path_with_name(src, &top_name)?;
        }
    }

    let enc = tar_builder.into_inner()?;
    enc.finish()?;
    Ok(())
}
