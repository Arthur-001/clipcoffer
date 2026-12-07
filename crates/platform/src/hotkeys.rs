use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use tokio::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, ModMask};
use x11rb::protocol::Event;

use crate::session::SessionType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleMain,
    ToggleShelf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedShortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub super_key: bool,
    pub key: String,
}

impl ParsedShortcut {
    pub fn parse(spec: &str) -> anyhow::Result<Self> {
        let mut ctrl = false;
        let mut alt = false;
        let mut shift = false;
        let mut super_key = false;
        let mut key: Option<String> = None;

        for raw_part in spec.split('+') {
            let part = raw_part.trim();
            if part.is_empty() {
                continue;
            }
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => ctrl = true,
                "alt" | "mod1" => alt = true,
                "shift" => shift = true,
                "super" | "meta" | "win" | "mod4" => super_key = true,
                other => key = Some(other.to_string()),
            }
        }

        let Some(key) = key else {
            anyhow::bail!("Shortcut '{spec}' is missing a main key");
        };

        Ok(Self {
            ctrl,
            alt,
            shift,
            super_key,
            key,
        })
    }

    pub fn x11_mod_mask(&self) -> u16 {
        let mut mask = 0u16;
        if self.ctrl {
            mask |= u16::from(ModMask::CONTROL);
        }
        if self.alt {
            mask |= u16::from(ModMask::M1);
        }
        if self.shift {
            mask |= u16::from(ModMask::SHIFT);
        }
        if self.super_key {
            mask |= u16::from(ModMask::M4);
        }
        mask
    }

    pub fn to_xdg_trigger(&self) -> String {
        let mut parts = Vec::new();
        if self.ctrl {
            parts.push("CTRL");
        }
        if self.alt {
            parts.push("ALT");
        }
        if self.shift {
            parts.push("SHIFT");
        }
        if self.super_key {
            parts.push("LOGO");
        }
        let upper = self.key.to_ascii_lowercase();
        if parts.is_empty() {
            upper
        } else {
            format!("{}+{}", parts.join("+"), upper)
        }
    }
}

pub struct HotkeyHandle {
    stop_flag: Arc<AtomicBool>,
}

impl HotkeyHandle {
    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::SeqCst);
    }
}

impl Drop for HotkeyHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Registers global shortcuts for the current display session and returns a channel
/// emitting `HotkeyAction` events along with a handle to cleanly stop/rebind them.
pub fn register_hotkeys(
    session: SessionType,
    main_hotkey: String,
    shelf_hotkey: Option<String>,
) -> (mpsc::UnboundedReceiver<HotkeyAction>, HotkeyHandle) {
    let (tx, rx) = mpsc::unbounded_channel();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = stop_flag.clone();

    match session {
        SessionType::X11 => {
            std::thread::Builder::new()
                .name("clipcoffer-x11-hotkeys".into())
                .spawn(move || {
                    if let Err(err) = run_x11_hotkeys(main_hotkey, shelf_hotkey, tx, stop_clone) {
                        tracing::error!("X11 hotkey listener stopped: {err}");
                    }
                })
                .expect("failed to spawn X11 hotkey thread");
        }
        SessionType::Wayland => {
            std::thread::Builder::new()
                .name("clipcoffer-wayland-hotkeys".into())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build();
                    if let Ok(rt) = rt {
                        rt.block_on(async move {
                            if let Err(err) =
                                run_wayland_portal_hotkeys(main_hotkey, shelf_hotkey, tx, stop_clone)
                                    .await
                            {
                                tracing::warn!(
                                    "Wayland XDG GlobalShortcuts portal unavailable ({err}); \
                                     bind desktop shortcuts to `clipcoffer --toggle` and `clipcoffer --toggle-shelf`"
                                );
                            }
                        });
                    }
                })
                .expect("failed to spawn Wayland portal hotkey thread");
        }
        SessionType::Unknown => {}
    }

    (rx, HotkeyHandle { stop_flag })
}

fn run_x11_hotkeys(
    main_hotkey: String,
    shelf_hotkey: Option<String>,
    tx: mpsc::UnboundedSender<HotkeyAction>,
    stop: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let mapping = conn
        .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)?
        .reply()?;

    let mut bindings: Vec<(u8, u16, HotkeyAction)> = Vec::new();

    if let Ok(parsed) = ParsedShortcut::parse(&main_hotkey) {
        if let Some(kc) = find_keycode(&mapping, min_kc, &parsed.key) {
            let mask = parsed.x11_mod_mask();
            grab_with_lock_variants(&conn, root, kc, mask)?;
            bindings.push((kc, mask, HotkeyAction::ToggleMain));
            tracing::info!("X11 global hotkey registered: {main_hotkey} (keycode {kc})");
        }
    }

    if let Some(ref shelf_spec) = shelf_hotkey {
        if let Ok(parsed) = ParsedShortcut::parse(shelf_spec) {
            if let Some(kc) = find_keycode(&mapping, min_kc, &parsed.key) {
                let mask = parsed.x11_mod_mask();
                grab_with_lock_variants(&conn, root, kc, mask)?;
                bindings.push((kc, mask, HotkeyAction::ToggleShelf));
                tracing::info!("X11 shelf hotkey registered: {shelf_spec} (keycode {kc})");
            }
        }
    }

    conn.flush()?;

    let relevant_mods = u16::from(ModMask::CONTROL)
        | u16::from(ModMask::M1)
        | u16::from(ModMask::SHIFT)
        | u16::from(ModMask::M4);

    while !stop.load(Ordering::Relaxed) {
        if let Some(event) = conn.poll_for_event()? {
            if let Event::KeyPress(ev) = event {
                let state_clean = u16::from(ev.state) & relevant_mods;
                for (kc, mask, action) in &bindings {
                    if ev.detail == *kc && state_clean == *mask {
                        if tx.send(*action).is_err() {
                            return Ok(());
                        }
                    }
                }
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    // Cleanly ungrab on stop/rebind
    for (kc, mask, _) in &bindings {
        for lock_mask in lock_variants() {
            let _ = conn.ungrab_key(*kc, root, (*mask | lock_mask).into());
        }
    }
    let _ = conn.flush();

    Ok(())
}

fn lock_variants() -> [u16; 4] {
    let caps = u16::from(ModMask::LOCK);
    let num = u16::from(ModMask::M2);
    [0, caps, num, caps | num]
}

fn grab_with_lock_variants(
    conn: &impl Connection,
    root: u32,
    keycode: u8,
    mod_mask: u16,
) -> anyhow::Result<()> {
    for lock_mask in lock_variants() {
        conn.grab_key(
            true,
            root,
            (mod_mask | lock_mask).into(),
            keycode,
            GrabMode::ASYNC,
            GrabMode::ASYNC,
        )?;
    }
    Ok(())
}

fn key_name_to_keysym(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    if lower.len() == 1 {
        let ch = lower.chars().next()?;
        if ch.is_ascii_alphanumeric() {
            return Some(ch as u32);
        }
    }
    match lower.as_str() {
        "space" => Some(0x0020),
        "return" | "enter" => Some(0xff0d),
        "escape" | "esc" => Some(0xff1b),
        "tab" => Some(0xff09),
        "backspace" => Some(0xff08),
        "f1" => Some(0xffbe),
        "f2" => Some(0xffbf),
        "f3" => Some(0xffc0),
        "f4" => Some(0xffc1),
        "f5" => Some(0xffc2),
        "f6" => Some(0xffc3),
        "f7" => Some(0xffc4),
        "f8" => Some(0xffc5),
        "f9" => Some(0xffc6),
        "f10" => Some(0xffc7),
        "f11" => Some(0xffc8),
        "f12" => Some(0xffc9),
        _ => None,
    }
}

fn find_keycode(
    mapping: &x11rb::protocol::xproto::GetKeyboardMappingReply,
    min_keycode: u8,
    key_name: &str,
) -> Option<u8> {
    let target_sym = key_name_to_keysym(key_name)?;
    let per_key = mapping.keysyms_per_keycode as usize;
    if per_key == 0 {
        return None;
    }
    for (idx, chunk) in mapping.keysyms.chunks(per_key).enumerate() {
        if chunk.iter().take(2).any(|&sym| sym == target_sym) {
            return Some(min_keycode.saturating_add(idx as u8));
        }
    }
    None
}

async fn run_wayland_portal_hotkeys(
    main_hotkey: String,
    shelf_hotkey: Option<String>,
    tx: mpsc::UnboundedSender<HotkeyAction>,
    stop: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};

    let portal = GlobalShortcuts::new().await?;
    let session = portal.create_session().await?;

    let mut shortcuts = Vec::new();
    if let Ok(parsed) = ParsedShortcut::parse(&main_hotkey) {
        shortcuts.push(
            NewShortcut::new("toggle-main", "Toggle ClipCoffer Clipboard Manager")
                .preferred_trigger(Some(parsed.to_xdg_trigger().as_str())),
        );
    }
    if let Some(ref shelf_spec) = shelf_hotkey {
        if let Ok(parsed) = ParsedShortcut::parse(shelf_spec) {
            shortcuts.push(
                NewShortcut::new("toggle-shelf", "Toggle ClipCoffer Drag-Drop Shelf")
                    .preferred_trigger(Some(parsed.to_xdg_trigger().as_str())),
            );
        }
    }

    let _ = portal.bind_shortcuts(&session, &shortcuts, None).await?;
    tracing::info!("Wayland XDG GlobalShortcuts portal session bound");

    let activated = portal.receive_activated().await?;
    use std::pin::pin;
    let mut stream = pin!(activated);

    // Poll stream with tokio::select! so we also honor `stop`
    while !stop.load(Ordering::Relaxed) {
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
            maybe_evt = next_stream_item(&mut stream) => {
                let Some(evt) = maybe_evt else { break };
                match evt.shortcut_id() {
                    "toggle-main" => { let _ = tx.send(HotkeyAction::ToggleMain); }
                    "toggle-shelf" => { let _ = tx.send(HotkeyAction::ToggleShelf); }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

async fn next_stream_item<S>(stream: &mut std::pin::Pin<&mut S>) -> Option<S::Item>
where
    S: futures_lite::Stream + ?Sized,
{
    futures_lite::StreamExt::next(stream).await
}
