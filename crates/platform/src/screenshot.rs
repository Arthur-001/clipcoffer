use std::io::Cursor;
use std::process::Command;

use anyhow::{anyhow, Context};
use image::{ImageFormat, RgbaImage};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat as X11ImageFormat};

use crate::session::SessionType;

#[derive(Debug, Clone)]
pub struct CapturedScreen {
    pub width: u32,
    pub height: u32,
    /// Tightly packed RGBA8 pixel buffer (`width * height * 4` bytes)
    pub rgba: Vec<u8>,
}

impl CapturedScreen {
    pub fn pixel_at(&self, x: u32, y: u32) -> Option<(u8, u8, u8)> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y * self.width + x) * 4) as usize;
        if idx + 3 < self.rgba.len() {
            Some((self.rgba[idx], self.rgba[idx + 1], self.rgba[idx + 2]))
        } else {
            None
        }
    }

    pub fn to_png_bytes(&self) -> anyhow::Result<Vec<u8>> {
        let img = RgbaImage::from_raw(self.width, self.height, self.rgba.clone())
            .ok_or_else(|| anyhow!("Invalid RGBA buffer dimensions"))?;
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png)?;
        Ok(out.into_inner())
    }

    pub fn crop_to_png(&self, x: u32, y: u32, w: u32, h: u32) -> anyhow::Result<Vec<u8>> {
        if w == 0 || h == 0 {
            return Err(anyhow!("Selected region is empty"));
        }
        let x0 = x.min(self.width.saturating_sub(1));
        let y0 = y.min(self.height.saturating_sub(1));
        let cw = w.min(self.width.saturating_sub(x0)).max(1);
        let ch = h.min(self.height.saturating_sub(y0)).max(1);

        let mut cropped = Vec::with_capacity((cw * ch * 4) as usize);
        let row_stride = (self.width * 4) as usize;
        for row in y0..(y0 + ch) {
            let start = (row as usize) * row_stride + (x0 as usize) * 4;
            let end = start + (cw as usize) * 4;
            cropped.extend_from_slice(&self.rgba[start..end]);
        }

        let img = RgbaImage::from_raw(cw, ch, cropped)
            .ok_or_else(|| anyhow!("Failed to construct cropped image"))?;
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png)?;
        tracing::info!("Cropped screen region ({x0},{y0} {cw}x{ch}) to {} PNG bytes", out.get_ref().len());
        Ok(out.into_inner())
    }
}

/// Captures the full desktop screen in memory.
/// - X11: native `x11rb` `GetImage` on the root window (zero external tools).
/// - Wayland: tries `grim -t png -` (wlroots) or XDG Desktop Screenshot Portal (`ashpd`).
pub fn capture_full_screen(session: SessionType) -> anyhow::Result<CapturedScreen> {
    tracing::info!("Capturing full screen (session={})", session.as_str());
    match session {
        SessionType::X11 => capture_x11_root(),
        SessionType::Wayland => capture_wayland(),
        SessionType::Unknown => capture_x11_root().or_else(|_| capture_wayland()),
    }
}

fn capture_x11_root() -> anyhow::Result<CapturedScreen> {
    let (conn, screen_num) = x11rb::connect(None).context("Failed to connect to X11 display")?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let width = screen.width_in_pixels;
    let height = screen.height_in_pixels;

    let reply = conn
        .get_image(X11ImageFormat::Z_PIXMAP, root, 0, 0, width, height, !0)?
        .reply()
        .context("X11 GetImage failed on root window")?;

    let w = width as u32;
    let h = height as u32;
    let expected_px = (w * h) as usize;
    let data = &reply.data;
    let bpp = if expected_px > 0 {
        data.len() / expected_px
    } else {
        4
    };

    let mut rgba = Vec::with_capacity(expected_px * 4);
    if bpp >= 4 {
        for chunk in data.chunks_exact(4).take(expected_px) {
            // X11 ZPixmap on little-endian Linux is BGRX
            rgba.push(chunk[2]);
            rgba.push(chunk[1]);
            rgba.push(chunk[0]);
            rgba.push(255);
        }
    } else if bpp == 3 {
        for chunk in data.chunks_exact(3).take(expected_px) {
            rgba.push(chunk[2]);
            rgba.push(chunk[1]);
            rgba.push(chunk[0]);
            rgba.push(255);
        }
    } else {
        return Err(anyhow!("Unsupported X11 root pixel depth (bpp={bpp})"));
    }

    tracing::info!("Captured X11 screen {}x{} ({} bytes)", w, h, rgba.len());
    Ok(CapturedScreen {
        width: w,
        height: h,
        rgba,
    })
}

fn capture_wayland() -> anyhow::Result<CapturedScreen> {
    // 1. Try `grim -t png -` (fast, zero-prompt on Sway / Hyprland / wlroots)
    if let Ok(out) = Command::new("grim").args(["-t", "png", "-"]).output() {
        if out.status.success() && !out.stdout.is_empty() {
            let img = image::load_from_memory(&out.stdout)?.to_rgba8();
            let (width, height) = img.dimensions();
            tracing::info!("Captured Wayland screen via grim ({width}x{height})");
            return Ok(CapturedScreen {
                width,
                height,
                rgba: img.into_raw(),
            });
        }
    }

    // 2. Fallback to XDG Desktop Portal Screenshot (GNOME, KDE Plasma, COSMIC)
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let uri_str: String = rt.block_on(async {
        let response = ashpd::desktop::screenshot::Screenshot::request()
            .interactive(false)
            .modal(false)
            .send()
            .await?
            .response()?;
        Ok::<String, anyhow::Error>(response.uri().to_string())
    })?;

    let path_str = uri_str
        .strip_prefix("file://")
        .unwrap_or(&uri_str);
    let img = image::open(path_str)
        .with_context(|| format!("Failed to open portal screenshot at {path_str}"))?
        .to_rgba8();
    let (width, height) = img.dimensions();
    tracing::info!("Captured Wayland screen via XDG Screenshot Portal ({width}x{height})");
    Ok(CapturedScreen {
        width,
        height,
        rgba: img.into_raw(),
    })
}
