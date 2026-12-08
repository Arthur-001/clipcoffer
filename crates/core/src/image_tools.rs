use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::ImageFormat;

use crate::error::{CoreError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageOutputFormat {
    Png,
    Jpeg,
    Webp,
}

impl ImageOutputFormat {
    pub fn extension(&self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Png => "PNG (Lossless)",
            Self::Jpeg => "JPEG (Compressed)",
            Self::Webp => "WebP (Modern)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImageProcessOptions {
    pub scale_percent: Option<u32>,
    pub target_width: Option<u32>,
    pub target_height: Option<u32>,
    pub preserve_aspect: bool,
    pub format: ImageOutputFormat,
    /// Quality 1..=100 (used for JPEG)
    pub quality: u8,
}

impl Default for ImageProcessOptions {
    fn default() -> Self {
        Self {
            scale_percent: None,
            target_width: None,
            target_height: None,
            preserve_aspect: true,
            format: ImageOutputFormat::Webp,
            quality: 85,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImageProcessSummary {
    pub output_path: PathBuf,
    pub orig_dims: (u32, u32),
    pub new_dims: (u32, u32),
    pub orig_bytes: u64,
    pub new_bytes: u64,
}

/// Resizes, compresses, and/or converts an image file into `dst`.
pub fn process_image_file(
    src: &Path,
    dst: &Path,
    opts: &ImageProcessOptions,
) -> Result<ImageProcessSummary> {
    let orig_bytes = fs::metadata(src)?.len();
    let img = image::open(src)
        .map_err(|e| CoreError::InvalidInput(format!("Failed to decode image {}: {e}", src.display())))?;
    let orig_dims = (img.width(), img.height());

    let resized = resize_dynamic_image(img, opts);
    let new_dims = (resized.width(), resized.height());

    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }

    let encoded = encode_dynamic_image(&resized, opts.format, opts.quality)?;
    fs::write(dst, &encoded)?;
    let new_bytes = encoded.len() as u64;

    tracing::info!(
        "Processed image {} -> {} ({}x{} -> {}x{}, {} -> {} bytes, {:?})",
        src.display(),
        dst.display(),
        orig_dims.0,
        orig_dims.1,
        new_dims.0,
        new_dims.1,
        orig_bytes,
        new_bytes,
        opts.format
    );

    Ok(ImageProcessSummary {
        output_path: dst.to_path_buf(),
        orig_dims,
        new_dims,
        orig_bytes,
        new_bytes,
    })
}

/// Processes in-memory PNG/image bytes and returns the newly encoded bytes + dimensions.
pub fn process_image_bytes(
    input_bytes: &[u8],
    opts: &ImageProcessOptions,
) -> Result<(Vec<u8>, (u32, u32))> {
    let img = image::load_from_memory(input_bytes)
        .map_err(|e| CoreError::InvalidInput(format!("Failed to decode image bytes: {e}")))?;
    let resized = resize_dynamic_image(img, opts);
    let dims = (resized.width(), resized.height());
    let encoded = encode_dynamic_image(&resized, opts.format, opts.quality)?;
    Ok((encoded, dims))
}

fn resize_dynamic_image(img: image::DynamicImage, opts: &ImageProcessOptions) -> image::DynamicImage {
    let (w, h) = (img.width(), img.height());
    if let Some(pct) = opts.scale_percent {
        if pct > 0 && pct != 100 {
            let nw = ((w as f64) * (pct as f64) / 100.0).round().max(1.0) as u32;
            let nh = ((h as f64) * (pct as f64) / 100.0).round().max(1.0) as u32;
            return img.resize_exact(nw, nh, FilterType::Lanczos3);
        }
    }

    match (opts.target_width, opts.target_height) {
        (Some(tw), Some(th)) if tw > 0 && th > 0 => {
            if opts.preserve_aspect {
                img.resize(tw, th, FilterType::Lanczos3)
            } else {
                img.resize_exact(tw, th, FilterType::Lanczos3)
            }
        }
        (Some(tw), None) if tw > 0 => {
            let nh = ((h as f64) * (tw as f64) / (w.max(1) as f64))
                .round()
                .max(1.0) as u32;
            img.resize_exact(tw, nh, FilterType::Lanczos3)
        }
        (None, Some(th)) if th > 0 => {
            let nw = ((w as f64) * (th as f64) / (h.max(1) as f64))
                .round()
                .max(1.0) as u32;
            img.resize_exact(nw, th, FilterType::Lanczos3)
        }
        _ => img,
    }
}

fn encode_dynamic_image(
    img: &image::DynamicImage,
    format: ImageOutputFormat,
    quality: u8,
) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    match format {
        ImageOutputFormat::Png => {
            img.write_to(&mut out, ImageFormat::Png)
                .map_err(|e| CoreError::InvalidInput(format!("PNG encode error: {e}")))?;
        }
        ImageOutputFormat::Jpeg => {
            let rgb = img.to_rgb8();
            let mut enc = JpegEncoder::new_with_quality(&mut out, quality.clamp(10, 100));
            enc.encode_image(&rgb)
                .map_err(|e| CoreError::InvalidInput(format!("JPEG encode error: {e}")))?;
        }
        ImageOutputFormat::Webp => {
            img.write_to(&mut out, ImageFormat::WebP)
                .map_err(|e| CoreError::InvalidInput(format!("WebP encode error: {e}")))?;
        }
    }
    Ok(out.into_inner())
}

/// Decodes a `data:image/<fmt>;base64,<payload>` URI (such as Google Images drags)
/// into `(file_extension, raw_bytes)`.
pub fn decode_data_image_uri(raw: &str) -> Option<(&'static str, Vec<u8>)> {
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine as _;

    let trimmed = raw.trim();
    let rest = trimmed.strip_prefix("data:image/")?;
    let (meta, payload) = rest.split_once(',')?;
    if !meta.to_ascii_lowercase().contains("base64") {
        return None;
    }
    let subtype = meta.split(';').next().unwrap_or("png").to_ascii_lowercase();
    let ext = match subtype.as_str() {
        "jpeg" | "jpg" => "jpg",
        "webp" => "webp",
        "gif" => "gif",
        "bmp" => "bmp",
        _ => "png",
    };
    let clean_b64: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = B64.decode(clean_b64).ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some((ext, bytes))
}
