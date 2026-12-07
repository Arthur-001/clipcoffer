use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::{self, ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, WindowClass};
use x11rb::protocol::Event;
use x11rb::COPY_DEPTH_FROM_PARENT;

use clipcoffer_core::{ClipboardItemType, NewClipboardItem};

use crate::session::SessionType;

/// Tracks hashes of clipboard payloads written by ClipCoffer itself so the monitor
/// does not re-capture our own programmatic writes as duplicates.
#[derive(Clone, Default)]
pub struct SelfWriteGuard {
    last_hash: Arc<Mutex<Option<String>>>,
}

impl SelfWriteGuard {
    pub fn mark_written(&self, payload: &[u8]) {
        if let Ok(mut guard) = self.last_hash.lock() {
            *guard = Some(sha256_hex(payload));
        }
    }

    pub fn should_ignore(&self, payload: &[u8]) -> bool {
        let hash = sha256_hex(payload);
        if let Ok(mut guard) = self.last_hash.lock() {
            if guard.as_deref() == Some(hash.as_str()) {
                *guard = None;
                return true;
            }
        }
        false
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Spawns an event-driven clipboard monitor for the active display server.
/// - On X11: uses XFixes `SelectSelectionInput` (zero polling, instant wakeup).
/// - On Wayland: uses `wl-paste --watch` (event-driven via Wayland data-control).
pub fn spawn_clipboard_monitor(
    session: SessionType,
    guard: SelfWriteGuard,
) -> mpsc::UnboundedReceiver<NewClipboardItem> {
    let (tx, rx) = mpsc::unbounded_channel();

    match session {
        SessionType::X11 => {
            std::thread::Builder::new()
                .name("clipcoffer-x11-clipmon".into())
                .spawn(move || {
                    if let Err(err) = run_x11_monitor(tx, guard) {
                        tracing::error!("X11 clipboard monitor exited: {err}");
                    }
                })
                .expect("failed to spawn X11 clipboard monitor");
        }
        SessionType::Wayland => {
            std::thread::Builder::new()
                .name("clipcoffer-wayland-clipmon".into())
                .spawn(move || {
                    if let Err(err) = run_wayland_monitor(tx, guard) {
                        tracing::error!("Wayland clipboard monitor exited: {err}");
                    }
                })
                .expect("failed to spawn Wayland clipboard monitor");
        }
        SessionType::Unknown => {
            tracing::warn!("Unknown display session; clipboard monitor disabled");
        }
    }

    rx
}

fn run_x11_monitor(
    tx: mpsc::UnboundedSender<NewClipboardItem>,
    guard: SelfWriteGuard,
) -> anyhow::Result<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];

    // Query XFixes extension (required before calling SelectSelectionInput)
    xfixes::query_version(&conn, 5, 0)?.reply()?;

    let window = conn.generate_id()?;
    conn.create_window(
        COPY_DEPTH_FROM_PARENT,
        window,
        screen.root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new(),
    )?;

    let clipboard_atom = conn.intern_atom(false, b"CLIPBOARD")?.reply()?.atom;
    conn.xfixes_select_selection_input(
        window,
        clipboard_atom,
        SelectionEventMask::SET_SELECTION_OWNER,
    )?;
    conn.flush()?;

    tracing::info!("X11 XFixes event-driven clipboard monitor started");

    let mut last_hash = String::new();

    // Capture initial clipboard content once on startup
    if let Some((item, hash)) = read_x11_clipboard(&guard) {
        last_hash = hash;
        let _ = tx.send(item);
    }

    loop {
        let event = conn.wait_for_event()?;
        if let Event::XfixesSelectionNotify(_) = event {
            // Brief settle delay for apps that claim ownership right before serving targets
            std::thread::sleep(std::time::Duration::from_millis(35));
            if let Some((item, hash)) = read_x11_clipboard(&guard) {
                if hash != last_hash {
                    last_hash = hash;
                    if tx.send(item).is_err() {
                        break;
                    }
                }
            }
        }
    }

    Ok(())
}

fn read_x11_clipboard(guard: &SelfWriteGuard) -> Option<(NewClipboardItem, String)> {
    let targets_out = Command::new("xclip")
        .args(["-selection", "clipboard", "-t", "TARGETS", "-o"])
        .output()
        .ok()?;
    if !targets_out.status.success() {
        return None;
    }
    let targets = String::from_utf8_lossy(&targets_out.stdout);

    // Prefer image/png if no UTF8_STRING/text/plain is advertised, or if explicitly an image copy
    let has_text = targets.contains("UTF8_STRING")
        || targets.contains("text/plain")
        || targets.contains("STRING");
    let has_png = targets.contains("image/png");
    let has_html = targets.contains("text/html");

    if has_png && !has_text {
        let img_out = Command::new("xclip")
            .args(["-selection", "clipboard", "-t", "image/png", "-o"])
            .output()
            .ok()?;
        if img_out.status.success() && !img_out.stdout.is_empty() {
            if guard.should_ignore(&img_out.stdout) {
                return None;
            }
            let hash = sha256_hex(&img_out.stdout);
            let item = NewClipboardItem {
                content: format!("image:sha256:{hash}"),
                item_type: ClipboardItemType::Image,
                preview: Some(format!("Image ({} KB)", (img_out.stdout.len() + 1023) / 1024)),
                html_content: None,
                image_bytes: Some(img_out.stdout),
            };
            return Some((item, hash));
        }
    }

    if has_text {
        let text_out = Command::new("xclip")
            .args(["-selection", "clipboard", "-o"])
            .output()
            .ok()?;
        if text_out.status.success() && !text_out.stdout.is_empty() {
            if guard.should_ignore(&text_out.stdout) {
                return None;
            }
            let text = String::from_utf8_lossy(&text_out.stdout).into_owned();
            if text.is_empty() {
                return None;
            }
            let html_content = if has_html {
                Command::new("xclip")
                    .args(["-selection", "clipboard", "-t", "text/html", "-o"])
                    .output()
                    .ok()
                    .filter(|o| o.status.success() && !o.stdout.is_empty())
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            } else {
                None
            };
            let hash = sha256_hex(text.as_bytes());
            let item = NewClipboardItem {
                content: text,
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content,
                image_bytes: None,
            };
            return Some((item, hash));
        }
    }

    None
}

fn run_wayland_monitor(
    tx: mpsc::UnboundedSender<NewClipboardItem>,
    guard: SelfWriteGuard,
) -> anyhow::Result<()> {
    tracing::info!("Wayland wl-paste --watch event-driven clipboard monitor started");

    // `wl-paste --watch` invokes a lightweight command every time the Wayland selection changes
    let mut child = Command::new("wl-paste")
        .args(["--watch", "echo", "CHANGED"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow::anyhow!("Failed to capture wl-paste stdout"))?;

    use std::io::{BufRead, BufReader};
    let reader = BufReader::new(stdout);
    let mut last_hash = String::new();

    for line in reader.lines() {
        if line.is_err() {
            break;
        }
        if let Some((item, hash)) = read_wayland_clipboard(&guard) {
            if hash != last_hash {
                last_hash = hash;
                if tx.send(item).is_err() {
                    break;
                }
            }
        }
    }

    let _ = child.kill();
    Ok(())
}

fn read_wayland_clipboard(guard: &SelfWriteGuard) -> Option<(NewClipboardItem, String)> {
    let types_out = Command::new("wl-paste")
        .args(["--list-types"])
        .output()
        .ok()?;
    if !types_out.status.success() {
        return None;
    }
    let types = String::from_utf8_lossy(&types_out.stdout);
    let has_text = types.contains("text/plain") || types.contains("UTF8_STRING");
    let has_png = types.contains("image/png");
    let has_html = types.contains("text/html");

    if has_png && !has_text {
        let img_out = Command::new("wl-paste")
            .args(["--type", "image/png"])
            .output()
            .ok()?;
        if img_out.status.success() && !img_out.stdout.is_empty() {
            if guard.should_ignore(&img_out.stdout) {
                return None;
            }
            let hash = sha256_hex(&img_out.stdout);
            let item = NewClipboardItem {
                content: format!("image:sha256:{hash}"),
                item_type: ClipboardItemType::Image,
                preview: Some(format!("Image ({} KB)", (img_out.stdout.len() + 1023) / 1024)),
                html_content: None,
                image_bytes: Some(img_out.stdout),
            };
            return Some((item, hash));
        }
    }

    if has_text {
        let text_out = Command::new("wl-paste")
            .args(["--no-newline", "--type", "text/plain;charset=utf-8"])
            .output()
            .ok()?;
        if text_out.status.success() && !text_out.stdout.is_empty() {
            if guard.should_ignore(&text_out.stdout) {
                return None;
            }
            let text = String::from_utf8_lossy(&text_out.stdout).into_owned();
            let html_content = if has_html {
                Command::new("wl-paste")
                    .args(["--no-newline", "--type", "text/html"])
                    .output()
                    .ok()
                    .filter(|o| o.status.success() && !o.stdout.is_empty())
                    .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            } else {
                None
            };
            let hash = sha256_hex(text.as_bytes());
            let item = NewClipboardItem {
                content: text,
                item_type: ClipboardItemType::Text,
                preview: None,
                html_content,
                image_bytes: None,
            };
            return Some((item, hash));
        }
    }

    None
}

/// Writes text or PNG image bytes to the system clipboard across X11 and Wayland.
pub fn write_clipboard_text(
    session: SessionType,
    guard: &SelfWriteGuard,
    text: &str,
) -> anyhow::Result<()> {
    guard.mark_written(text.as_bytes());
    match session {
        SessionType::Wayland => {
            let mut child = Command::new("wl-copy")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())?;
            }
            let _ = child.wait();
        }
        _ => {
            let mut child = Command::new("xclip")
                .args(["-selection", "clipboard", "-i"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(text.as_bytes())?;
            }
            // Note: xclip forks to serve selection ownership, so wait returns immediately
            let _ = child.wait();
        }
    }
    Ok(())
}

pub fn write_clipboard_png(
    session: SessionType,
    guard: &SelfWriteGuard,
    png_bytes: &[u8],
) -> anyhow::Result<()> {
    guard.mark_written(png_bytes);
    match session {
        SessionType::Wayland => {
            let mut child = Command::new("wl-copy")
                .args(["--type", "image/png"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(png_bytes)?;
            }
            let _ = child.wait();
        }
        _ => {
            let mut child = Command::new("xclip")
                .args(["-selection", "clipboard", "-t", "image/png", "-i"])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin.write_all(png_bytes)?;
            }
            let _ = child.wait();
        }
    }
    Ok(())
}
