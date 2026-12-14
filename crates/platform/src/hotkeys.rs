use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

use tokio::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux,
    EventMask, GrabMode, ModMask, PropMode, StackMode, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::wrapper::ConnectionExt as _;

use crate::session::SessionType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleMain,
    ToggleShelf,
    LiveOcr,
    PickColor,
    ToggleSymbols,
}

#[derive(Debug, Clone, Default)]
pub struct HotkeyBindings {
    pub main: String,
    pub shelf: Option<String>,
    pub live_ocr: Option<String>,
    pub pick_color: Option<String>,
    pub symbols: Option<String>,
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
    join_handle: Option<std::thread::JoinHandle<()>>,
}

impl HotkeyHandle {
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.join_handle.take() {
            let _ = handle.join();
        }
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
    bindings: HotkeyBindings,
) -> (mpsc::UnboundedReceiver<HotkeyAction>, HotkeyHandle) {
    let (tx, rx) = mpsc::unbounded_channel();
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_clone = stop_flag.clone();

    let join_handle = match session {
        SessionType::X11 => Some(
            std::thread::Builder::new()
                .name("clipcoffer-x11-hotkeys".into())
                .spawn(move || {
                    if let Err(err) = run_x11_hotkeys(bindings, tx, stop_clone) {
                        tracing::error!("X11 hotkey listener stopped: {err}");
                    }
                })
                .expect("failed to spawn X11 hotkey thread"),
        ),
        SessionType::Wayland => Some(
            std::thread::Builder::new()
                .name("clipcoffer-wayland-hotkeys".into())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build();
                    if let Ok(rt) = rt {
                        rt.block_on(async move {
                            if let Err(err) =
                                run_wayland_portal_hotkeys(bindings, tx, stop_clone)
                                    .await
                            {
                                tracing::warn!(
                                    "Wayland XDG GlobalShortcuts portal unavailable ({err}); \
                                     bind desktop shortcuts to `clipcoffer --toggle`, `--toggle-shelf`, `--ocr-screen`, `--pick-color`, or `--symbols`"
                                );
                            }
                        });
                    }
                })
                .expect("failed to spawn Wayland portal hotkey thread"),
        ),
        SessionType::Unknown => None,
    };

    (
        rx,
        HotkeyHandle {
            stop_flag,
            join_handle,
        },
    )
}

fn bind_x11_shortcuts(
    conn: &impl Connection,
    root: u32,
    min_kc: u8,
    max_kc: u8,
    spec: &HotkeyBindings,
) -> anyhow::Result<Vec<(u8, u16, bool, HotkeyAction)>> {
    let mapping = conn
        .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)?
        .reply()?;

    let mut bindings: Vec<(u8, u16, bool, HotkeyAction)> = Vec::new();
    let entries: [(&str, Option<&str>, HotkeyAction); 5] = [
        ("main", Some(spec.main.as_str()), HotkeyAction::ToggleMain),
        ("shelf", spec.shelf.as_deref(), HotkeyAction::ToggleShelf),
        ("live_ocr", spec.live_ocr.as_deref(), HotkeyAction::LiveOcr),
        ("pick_color", spec.pick_color.as_deref(), HotkeyAction::PickColor),
        ("symbols", spec.symbols.as_deref(), HotkeyAction::ToggleSymbols),
    ];

    for (label, maybe_spec, action) in entries {
        let Some(raw) = maybe_spec.map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        match ParsedShortcut::parse(raw) {
            Ok(parsed) => {
                if let Some(kc) = find_keycode(&mapping, min_kc, &parsed.key) {
                    let mask = parsed.x11_mod_mask();
                    grab_shortcut_variants(conn, root, kc, mask, parsed.alt)?;
                    bindings.push((kc, mask, parsed.alt, action));
                    tracing::info!("X11 {label} hotkey registered: {raw} (keycode {kc})");
                } else {
                    tracing::warn!(
                        "X11 {label} hotkey '{raw}' could not be mapped to a keycode; skipping"
                    );
                }
            }
            Err(err) => {
                tracing::warn!("X11 {label} hotkey '{raw}' is invalid ({err}); skipping");
            }
        }
    }

    conn.flush()?;
    Ok(bindings)
}

fn ungrab_x11_shortcuts(
    conn: &impl Connection,
    root: u32,
    bindings: &[(u8, u16, bool, HotkeyAction)],
) {
    for (kc, mask, has_alt, _) in bindings {
        for mod_variant in alt_and_lock_variants(*mask, *has_alt) {
            let _ = conn.ungrab_key(*kc, root, mod_variant.into());
        }
    }
    let _ = conn.flush();
}

fn run_x11_hotkeys(
    spec: HotkeyBindings,
    tx: mpsc::UnboundedSender<HotkeyAction>,
    stop: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;
    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;

    let mut bindings = bind_x11_shortcuts(&conn, root, min_kc, max_kc, &spec)?;

    let relevant_mods = u16::from(ModMask::CONTROL)
        | u16::from(ModMask::M1)
        | u16::from(ModMask::M5)
        | u16::from(ModMask::SHIFT)
        | u16::from(ModMask::M4);

    let mut last_sent: Option<(HotkeyAction, std::time::Instant)> = None;

    while !stop.load(Ordering::SeqCst) {
        let mut saw_event = false;
        while let Some(event) = conn.poll_for_event()? {
            saw_event = true;
            match event {
                Event::KeyPress(ev) => {
                    let mut state_clean = u16::from(ev.state) & relevant_mods;
                    // Normalize Right-Alt / AltGr (Mod5) to Mod1 so Ctrl+RightAlt+V/M also works
                    if (state_clean & u16::from(ModMask::M5)) != 0 {
                        state_clean =
                            (state_clean & !u16::from(ModMask::M5)) | u16::from(ModMask::M1);
                    }
                    for (kc, mask, _, action) in &bindings {
                        if ev.detail == *kc && state_clean == *mask {
                            let now = std::time::Instant::now();
                            let is_repeat = last_sent.is_some_and(|(prev_action, prev_at)| {
                                prev_action == *action
                                    && now.duration_since(prev_at)
                                        < std::time::Duration::from_millis(180)
                            });
                            if !is_repeat {
                                last_sent = Some((*action, now));
                                if tx.send(*action).is_err() {
                                    ungrab_x11_shortcuts(&conn, root, &bindings);
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                Event::MappingNotify(_) => {
                    tracing::info!("X11 keyboard mapping changed; refreshing global hotkeys");
                    ungrab_x11_shortcuts(&conn, root, &bindings);
                    if let Ok(rebound) = bind_x11_shortcuts(&conn, root, min_kc, max_kc, &spec) {
                        bindings = rebound;
                    }
                }
                _ => {}
            }
        }
        if !saw_event {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }

    // Cleanly ungrab on stop/rebind
    ungrab_x11_shortcuts(&conn, root, &bindings);
    Ok(())
}

fn lock_variants() -> [u16; 4] {
    let caps = u16::from(ModMask::LOCK);
    let num = u16::from(ModMask::M2);
    [0, caps, num, caps | num]
}

fn alt_and_lock_variants(base_mask: u16, has_alt: bool) -> Vec<u16> {
    let mut out = Vec::with_capacity(8);
    for lock_mask in lock_variants() {
        out.push(base_mask | lock_mask);
        if has_alt {
            let altgr_mask = (base_mask & !u16::from(ModMask::M1)) | u16::from(ModMask::M5);
            out.push(altgr_mask | lock_mask);
        }
    }
    out
}

fn grab_shortcut_variants(
    conn: &impl Connection,
    root: u32,
    keycode: u8,
    mod_mask: u16,
    has_alt: bool,
) -> anyhow::Result<()> {
    for mask in alt_and_lock_variants(mod_mask, has_alt) {
        // owner_events = false so the shortcut is always consumed and never leaks as paste
        if let Err(err) = conn
            .grab_key(
                false,
                root,
                mask.into(),
                keycode,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )?
            .check()
        {
            tracing::warn!("X11 grab_key conflict for keycode {keycode} mask {mask:#x}: {err}");
        }
    }
    Ok(())
}

fn get_x11_server_time(conn: &impl Connection, root: u32) -> Option<u32> {
    let win = conn.generate_id().ok()?;
    let prop_atom = conn
        .intern_atom(false, b"_CLIPCOFFER_TIMESTAMP_PROP")
        .ok()?
        .reply()
        .ok()?
        .atom;
    conn.create_window(
        0,
        win,
        root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )
    .ok()?;
    conn.change_property8(PropMode::APPEND, win, prop_atom, AtomEnum::STRING, &[])
        .ok()?;
    conn.sync().ok()?;

    let mut ts = None;
    while let Ok(Some(event)) = conn.poll_for_event() {
        if let Event::PropertyNotify(ev) = event {
            if ev.window == win && ev.time != 0 {
                ts = Some(ev.time);
                break;
            }
        }
    }
    let _ = conn.destroy_window(win);
    let _ = conn.flush();
    ts
}

/// Prepares an already-realized (withdrawn/unmapped) X11 top-level window BEFORE GTK calls
/// `present()` / `XMapWindow`:
/// - Sets `_NET_WM_DESKTOP = 0xFFFFFFFF` directly as an X11 property so the window maps sticky
///   across all workspaces on Frame 1 without any post-map WM message.
/// - Sets `_NET_WM_STATE_ABOVE` directly in `_NET_WM_STATE` (preserving existing atoms such as
///   `_NET_WM_STATE_FULLSCREEN`) so the window maps always-on-top on Frame 1.
/// - When `center_window` is true, positions the window at the center of the active monitor
///   (containing the mouse pointer) and sets `USPosition | PPosition` in `WM_NORMAL_HINTS`
///   BEFORE mapping, eliminating post-map jumps and double-flash re-compositing on GNOME/Mutter.
/// - Returns the current X11 server timestamp so callers can invoke `window.present_with_time(ts)`
///   and map the window immediately active/focused without a `:backdrop` flash.
pub fn prepare_x11_window_before_present(
    session: SessionType,
    title: &str,
    center_window: bool,
    fallback_size: (i32, i32),
    monitors: &[(i32, i32, i32, i32)],
) -> Option<u32> {
    if session != SessionType::X11 {
        return None;
    }
    prepare_x11_window_before_present_inner(title, center_window, fallback_size, monitors)
        .ok()
        .flatten()
}

fn prepare_x11_window_before_present_inner(
    target_title: &str,
    center_window: bool,
    fallback_size: (i32, i32),
    monitors: &[(i32, i32, i32, i32)],
) -> anyhow::Result<Option<u32>> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let sw = screen.width_in_pixels as i32;
    let sh = screen.height_in_pixels as i32;

    let client_list_atom = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let wm_name_atom = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
    let utf8_atom = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;
    let desktop_atom = conn.intern_atom(false, b"_NET_WM_DESKTOP")?.reply()?.atom;
    let state_atom = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above_atom = conn.intern_atom(false, b"_NET_WM_STATE_ABOVE")?.reply()?.atom;

    let my_pid = std::process::id();
    let tree = conn.query_tree(root)?.reply()?;

    let matches_target = |win: u32| -> bool {
        let Some(pid_reply) = conn
            .get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)
            .ok()
            .and_then(|c| c.reply().ok())
        else {
            return false;
        };
        if pid_reply.value32().and_then(|mut v| v.next()) != Some(my_pid) {
            return false;
        }
        let title = conn
            .get_property(false, win, wm_name_atom, utf8_atom, 0, 128)
            .ok()
            .and_then(|c| c.reply().ok())
            .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 128)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .map(|r| String::from_utf8_lossy(&r.value).into_owned())
            })
            .unwrap_or_default();
        title == target_title
    };

    let mut target_win = tree
        .children
        .iter()
        .rev()
        .copied()
        .find(|&win| matches_target(win));

    if target_win.is_none() {
        if let Ok(prop) = conn
            .get_property(false, root, client_list_atom, AtomEnum::WINDOW, 0, 1024)?
            .reply()
        {
            if let Some(windows) = prop.value32() {
                target_win = windows.into_iter().find(|&win| matches_target(win));
            }
        }
    }

    let server_time = get_x11_server_time(&conn, root);

    let Some(win) = target_win else {
        return Ok(server_time);
    };

    // Pin to all workspaces BEFORE map so Mutter maps sticky on Frame 1
    let _ = conn.change_property32(
        PropMode::REPLACE,
        win,
        desktop_atom,
        AtomEnum::CARDINAL,
        &[0xFFFF_FFFF],
    );

    // Ensure _NET_WM_STATE_ABOVE is present BEFORE map (preserving any existing atoms like FULLSCREEN)
    let mut states: Vec<u32> = conn
        .get_property(false, win, state_atom, AtomEnum::ATOM, 0, 32)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32().map(|it| it.collect()))
        .unwrap_or_default();
    if !states.contains(&above_atom) {
        states.push(above_atom);
        let _ = conn.change_property32(
            PropMode::REPLACE,
            win,
            state_atom,
            AtomEnum::ATOM,
            &states,
        );
    }

    if center_window {
        // Choose the monitor currently containing the mouse pointer (multi-monitor friendly)
        let (area_x, area_y, area_w, area_h) = conn
            .query_pointer(root)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|ptr| {
                let px = ptr.root_x as i32;
                let py = ptr.root_y as i32;
                monitors
                    .iter()
                    .copied()
                    .find(|&(mx, my, mw, mh)| px >= mx && px < mx + mw && py >= my && py < my + mh)
            })
            .or_else(|| monitors.first().copied())
            .unwrap_or((0, 0, sw, sh));

        let geom = conn.get_geometry(win).ok().and_then(|c| c.reply().ok());
        let (win_w, win_h) = geom
            .as_ref()
            .filter(|g| g.width >= 200 && g.height >= 200)
            .map(|g| (g.width as i32, g.height as i32))
            .unwrap_or(fallback_size);

        let cx = area_x + ((area_w - win_w) / 2).max(0);
        let cy = area_y + ((area_h - win_h) / 2).max(0);

        // Set USPosition | PPosition in WM_NORMAL_HINTS so Mutter honors initial (cx, cy) on MapRequest
        let mut hints: Vec<u32> = conn
            .get_property(false, win, AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS, 0, 18)
            .ok()
            .and_then(|c| c.reply().ok())
            .and_then(|r| r.value32().map(|it| it.collect()))
            .unwrap_or_default();
        if hints.len() < 18 {
            hints.resize(18, 0);
        }
        hints[0] |= 1 | 4; // USPosition (1) | PPosition (4)
        hints[1] = cx as u32;
        hints[2] = cy as u32;
        let _ = conn.change_property32(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NORMAL_HINTS,
            AtomEnum::WM_SIZE_HINTS,
            &hints,
        );

        let _ = conn.configure_window(win, &ConfigureWindowAux::new().x(cx).y(cy));
    }

    conn.sync()?;
    Ok(server_time)
}

/// Ensures all mapped X11 windows belonging to ClipCoffer are sticky across all workspaces
/// (`_NET_WM_DESKTOP = 0xFFFFFFFF`) and always on top (`_NET_WM_STATE_ABOVE`).
/// Only sends WM ClientMessages when a state is actually missing, preventing unnecessary
/// post-map re-compositing or flicker when pre-map properties were already honored.
pub fn ensure_all_windows_above_and_sticky(session: SessionType) {
    if session != SessionType::X11 {
        return;
    }
    std::thread::spawn(|| {
        // Wait until the compositor's window-open animation settles before verifying states
        // so Mutter never re-evaluates window geometry mid-animation.
        std::thread::sleep(std::time::Duration::from_millis(240));
        let _ = stick_and_raise_pid_windows_x11();
    });
}

/// Actively raises, pins sticky/above, and focuses a ClipCoffer window on X11 via
/// `_NET_ACTIVE_WINDOW` (`source_indication = 2`). Used when activated from the desktop
/// App Menu / Dock while GNOME Shell's Overview animation is closing so the window never
/// lands behind other applications.
pub fn activate_x11_window_by_title(session: SessionType, title: &str) {
    if session != SessionType::X11 {
        return;
    }
    let title = title.to_string();
    std::thread::spawn(move || {
        let _ = activate_x11_window_by_title_inner(&title);
    });
}

fn activate_x11_window_by_title_inner(target_title: &str) -> anyhow::Result<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    let client_list_atom = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let wm_name_atom = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
    let utf8_atom = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;
    let desktop_atom = conn.intern_atom(false, b"_NET_WM_DESKTOP")?.reply()?.atom;
    let state_atom = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above_atom = conn.intern_atom(false, b"_NET_WM_STATE_ABOVE")?.reply()?.atom;
    let active_atom = conn.intern_atom(false, b"_NET_ACTIVE_WINDOW")?.reply()?.atom;

    let prop = conn
        .get_property(false, root, client_list_atom, AtomEnum::WINDOW, 0, 1024)?
        .reply()?;
    let my_pid = std::process::id();
    let server_time = get_x11_server_time(&conn, root).unwrap_or(0);

    if let Some(windows) = prop.value32() {
        for win in windows {
            let Ok(pid_reply) = conn
                .get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)?
                .reply()
            else {
                continue;
            };
            if pid_reply.value32().and_then(|mut v| v.next()) != Some(my_pid) {
                continue;
            }
            let name = conn
                .get_property(false, win, wm_name_atom, utf8_atom, 0, 128)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 128)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                })
                .unwrap_or_default();
            if name != target_title {
                continue;
            }

            let sticky_ev =
                ClientMessageEvent::new(32, win, desktop_atom, [0xFFFF_FFFF, 2, 0, 0, 0]);
            let _ = conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                sticky_ev,
            );
            let above_ev =
                ClientMessageEvent::new(32, win, state_atom, [1, above_atom, 0, 2, 0]);
            let _ = conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                above_ev,
            );
            let active_ev =
                ClientMessageEvent::new(32, win, active_atom, [2, server_time, 0, 0, 0]);
            let _ = conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                active_ev,
            );
            let _ = conn.configure_window(
                win,
                &ConfigureWindowAux::new().stack_mode(x11rb::protocol::xproto::StackMode::ABOVE),
            );
            conn.flush()?;
            break;
        }
    }
    Ok(())
}

/// Backwards-compatible alias that ensures all mapped ClipCoffer X11 windows stay sticky
/// across all workspaces and always on top.
pub fn stick_windows_to_all_workspaces(session: SessionType) {
    ensure_all_windows_above_and_sticky(session);
}

/// Centers the main ClipCoffer window on X11 if the window manager placed it near `(0, 0)`
/// after a hide/re-show cycle.
pub fn center_window_on_x11_if_origin(session: SessionType, title: &str) {
    if session != SessionType::X11 {
        return;
    }
    let title = title.to_string();
    std::thread::spawn(move || {
        for delay in [25u64, 90] {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            if center_named_window_x11(&title).unwrap_or(false) {
                break;
            }
        }
    });
}

fn center_named_window_x11(target_title: &str) -> anyhow::Result<bool> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let sw = screen.width_in_pixels as i32;
    let sh = screen.height_in_pixels as i32;

    let client_list_atom = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let net_name_atom = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
    let utf8_atom = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;

    let prop = conn
        .get_property(false, root, client_list_atom, AtomEnum::WINDOW, 0, 1024)?
        .reply()?;
    let my_pid = std::process::id();

    if let Some(windows) = prop.value32() {
        for win in windows {
            let Ok(pid_cookie) = conn.get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)
            else {
                continue;
            };
            let Ok(pid_reply) = pid_cookie.reply() else {
                continue;
            };
            if pid_reply.value32().and_then(|mut v| v.next()) != Some(my_pid) {
                continue;
            }
            let Ok(name_cookie) = conn.get_property(false, win, net_name_atom, utf8_atom, 0, 256)
            else {
                continue;
            };
            let Ok(name_reply) = name_cookie.reply() else {
                continue;
            };
            let name = String::from_utf8_lossy(&name_reply.value);
            if name == target_title {
                let geom = conn.get_geometry(win)?.reply()?;
                let trans = conn.translate_coordinates(win, root, 0, 0)?.reply()?;
                if trans.dst_x < 120 && trans.dst_y < 120 {
                    let cx = ((sw - geom.width as i32) / 2).max(0);
                    let cy = ((sh - geom.height as i32) / 2).max(0);
                    let aux = x11rb::protocol::xproto::ConfigureWindowAux::new()
                        .x(cx)
                        .y(cy);
                    conn.configure_window(win, &aux)?;
                    conn.flush()?;
                    return Ok(true);
                }
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn stick_and_raise_pid_windows_x11() -> anyhow::Result<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;
    let client_list_atom = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let desktop_atom = conn.intern_atom(false, b"_NET_WM_DESKTOP")?.reply()?.atom;
    let state_atom = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above_atom = conn.intern_atom(false, b"_NET_WM_STATE_ABOVE")?.reply()?.atom;

    let prop = conn
        .get_property(false, root, client_list_atom, AtomEnum::WINDOW, 0, 1024)?
        .reply()?;
    let my_pid = std::process::id();
    let mut sent_any = false;

    if let Some(windows) = prop.value32() {
        for win in windows {
            let Ok(pid_cookie) = conn.get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)
            else {
                continue;
            };
            let Ok(pid_reply) = pid_cookie.reply() else {
                continue;
            };
            let Some(mut pids) = pid_reply.value32() else {
                continue;
            };
            if pids.next() != Some(my_pid) {
                continue;
            }

            let is_sticky = conn
                .get_property(false, win, desktop_atom, AtomEnum::CARDINAL, 0, 1)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().and_then(|mut v| v.next()))
                == Some(0xFFFF_FFFF);
            if !is_sticky {
                let event =
                    ClientMessageEvent::new(32, win, desktop_atom, [0xFFFF_FFFF, 2, 0, 0, 0]);
                let _ = conn.send_event(
                    false,
                    root,
                    EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                    event,
                );
                sent_any = true;
            }

            let has_above = conn
                .get_property(false, win, state_atom, AtomEnum::ATOM, 0, 32)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().map(|mut atoms| atoms.any(|a| a == above_atom)))
                .unwrap_or(false);
            if !has_above {
                let above_ev =
                    ClientMessageEvent::new(32, win, state_atom, [1, above_atom, 0, 2, 0]);
                let _ = conn.send_event(
                    false,
                    root,
                    EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                    above_ev,
                );
                sent_any = true;
            }
        }
    }
    if sent_any {
        conn.flush()?;
    }
    Ok(())
}

/// Pins all mapped floating Drop Shelf card windows (`"ClipCoffer Shelf"`) to all workspaces
/// and keeps them always on top (`_NET_WM_STATE_ABOVE`). Does NOT pin the parent hub window
/// (`"ClipCoffer Shelves"`) or main clipboard window (`"ClipCoffer"`).
pub fn pin_shelf_cards_on_top(session: SessionType) {
    pin_window_on_top_by_title(session, "ClipCoffer Shelf");
}

pub fn pin_window_on_top_by_title(session: SessionType, title: &'static str) {
    if session != SessionType::X11 {
        return;
    }
    std::thread::spawn(move || {
        for delay in [40u64, 100, 220, 450, 800] {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            if pin_windows_on_top_x11(title).unwrap_or(false) {
                // Re-apply once more shortly after in case the WM resets stacking during map animation
                std::thread::sleep(std::time::Duration::from_millis(120));
                let _ = pin_windows_on_top_x11(title);
                break;
            }
        }
    });
}

fn pin_windows_on_top_x11(target_title: &str) -> anyhow::Result<bool> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    let client_list_atom = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let wm_name_atom = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
    let utf8_atom = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;
    let desktop_atom = conn.intern_atom(false, b"_NET_WM_DESKTOP")?.reply()?.atom;
    let state_atom = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above_atom = conn.intern_atom(false, b"_NET_WM_STATE_ABOVE")?.reply()?.atom;

    let prop = conn
        .get_property(false, root, client_list_atom, AtomEnum::WINDOW, 0, 1024)?
        .reply()?;
    let my_pid = std::process::id();
    let mut found = false;
    let mut all_above = true;

    if let Some(windows) = prop.value32() {
        for win in windows {
            let Ok(pid_reply) = conn
                .get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)?
                .reply()
            else {
                continue;
            };
            if pid_reply.value32().and_then(|mut v| v.next()) != Some(my_pid) {
                continue;
            }
            let title = conn
                .get_property(false, win, wm_name_atom, utf8_atom, 0, 128)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 128)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                })
                .unwrap_or_default();
            if title != target_title {
                continue;
            }
            found = true;

            let desktop_ev =
                ClientMessageEvent::new(32, win, desktop_atom, [0xFFFF_FFFF, 1, 0, 0, 0]);
            let _ = conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                desktop_ev,
            );

            let above_ev = ClientMessageEvent::new(32, win, state_atom, [1, above_atom, 0, 1, 0]);
            let _ = conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                above_ev,
            );

            let _ = conn.configure_window(win, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE));

            let has_above = conn
                .get_property(false, win, state_atom, AtomEnum::ATOM, 0, 32)
                .ok()
                .and_then(|c| c.reply().ok())
                .and_then(|r| r.value32().map(|mut atoms| atoms.any(|a| a == above_atom)))
                .unwrap_or(false);
            if !has_above {
                all_above = false;
            }
        }
    }
    conn.flush()?;
    Ok(found && all_above)
}

static X11_PRESENT_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Cancels any in-flight X11 window presentation/centering thread (e.g. when hiding immediately).
pub fn cancel_x11_presentation() {
    X11_PRESENT_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
}

/// Raises, pins above other windows (`_NET_WM_STATE_ABOVE`), and activates/focuses the X11
/// window with `target_title` using `_NET_ACTIVE_WINDOW` (source=2) so Mutter/GNOME Shell
/// brings it to the front even when invoked from a background global hotkey or D-Bus activation.
pub fn activate_and_raise_window_by_title(session: SessionType, title: &'static str) {
    present_x11_window_in_area(session, title, false, None);
}

/// Unified, stutter-free X11 window presentation helper.
pub fn present_x11_window_by_title(
    session: SessionType,
    title: &'static str,
    center_if_origin: bool,
) {
    present_x11_window_in_area(session, title, center_if_origin, None);
}

/// Unified, stutter-free X11 window presentation helper with optional target monitor geometry
/// `(x, y, width, height)`:
/// 1. Waits until `title` appears in `_NET_CLIENT_LIST`, checking a generation token so rapid
///    show/hide toggles never race.
/// 2. Immediately centers the window within the target monitor (if placed near origin) and sends
///    `_NET_ACTIVE_WINDOW` so Mutter animates it smoothly at the final position.
/// 3. After the compositor's ~240ms open/Overview animation settles, applies `_NET_WM_DESKTOP`
///    (sticky across workspaces) and `_NET_WM_STATE_ABOVE` without causing mid-animation stutter,
///    and performs a single post-Overview centering guard.
pub fn present_x11_window_in_area(
    session: SessionType,
    title: &'static str,
    center_if_origin: bool,
    monitor_rect: Option<(i32, i32, i32, i32)>,
) {
    if session != SessionType::X11 {
        return;
    }
    let gen = X11_PRESENT_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        for delay in [5u64, 10, 15, 25, 40, 60, 80, 100] {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            if X11_PRESENT_GEN.load(std::sync::atomic::Ordering::SeqCst) != gen {
                return;
            }
            if let Ok(Some(_)) = present_and_focus_x11(title, center_if_origin, monitor_rect, false)
            {
                // Let Mutter's window-open / GNOME Overview animation finish before updating
                // _NET_WM_DESKTOP and _NET_WM_STATE_ABOVE so the animation does not stutter.
                std::thread::sleep(std::time::Duration::from_millis(240));
                if X11_PRESENT_GEN.load(std::sync::atomic::Ordering::SeqCst) != gen {
                    return;
                }
                let _ = present_and_focus_x11(title, center_if_origin, monitor_rect, true);
                break;
            }
        }
    });
}

fn present_and_focus_x11(
    target_title: &str,
    center_if_origin: bool,
    monitor_rect: Option<(i32, i32, i32, i32)>,
    apply_wm_states: bool,
) -> anyhow::Result<Option<bool>> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let sw = screen.width_in_pixels as i32;
    let sh = screen.height_in_pixels as i32;
    let (area_x, area_y, area_w, area_h) = monitor_rect.unwrap_or((0, 0, sw, sh));

    let client_list_atom = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let wm_name_atom = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
    let utf8_atom = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;
    let desktop_atom = conn.intern_atom(false, b"_NET_WM_DESKTOP")?.reply()?.atom;
    let state_atom = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above_atom = conn.intern_atom(false, b"_NET_WM_STATE_ABOVE")?.reply()?.atom;
    let active_atom = conn.intern_atom(false, b"_NET_ACTIVE_WINDOW")?.reply()?.atom;

    let prop = conn
        .get_property(false, root, client_list_atom, AtomEnum::WINDOW, 0, 1024)?
        .reply()?;
    let my_pid = std::process::id();
    let mut found = false;
    let mut was_near_origin = false;

    if let Some(windows) = prop.value32() {
        for win in windows {
            let Ok(pid_reply) = conn
                .get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)?
                .reply()
            else {
                continue;
            };
            if pid_reply.value32().and_then(|mut v| v.next()) != Some(my_pid) {
                continue;
            }
            let title = conn
                .get_property(false, win, wm_name_atom, utf8_atom, 0, 128)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 128)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                })
                .unwrap_or_default();
            if title != target_title {
                continue;
            }
            found = true;

            if center_if_origin {
                if let (Ok(geom_c), Ok(trans_c)) = (
                    conn.get_geometry(win),
                    conn.translate_coordinates(win, root, 0, 0),
                ) {
                    if let (Ok(geom), Ok(trans)) = (geom_c.reply(), trans_c.reply()) {
                        let rel_x = trans.dst_x as i32 - area_x;
                        let rel_y = trans.dst_y as i32 - area_y;
                        if rel_x < 120 && rel_y < 120 {
                            was_near_origin = true;
                            let cx = (area_x + (area_w - geom.width as i32) / 2).max(area_x);
                            let cy = (area_y + (area_h - geom.height as i32) / 2).max(area_y);
                            let _ = conn.configure_window(
                                win,
                                &ConfigureWindowAux::new().x(cx).y(cy),
                            );
                        }
                    }
                }
            }

            if apply_wm_states {
                let is_sticky = conn
                    .get_property(false, win, desktop_atom, AtomEnum::CARDINAL, 0, 1)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .and_then(|r| r.value32().and_then(|mut v| v.next()))
                    == Some(0xFFFF_FFFF);
                if !is_sticky {
                    let desktop_ev =
                        ClientMessageEvent::new(32, win, desktop_atom, [0xFFFF_FFFF, 2, 0, 0, 0]);
                    let _ = conn.send_event(
                        false,
                        root,
                        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                        desktop_ev,
                    );
                }

                let has_above = conn
                    .get_property(false, win, state_atom, AtomEnum::ATOM, 0, 32)
                    .ok()
                    .and_then(|c| c.reply().ok())
                    .and_then(|r| r.value32().map(|mut atoms| atoms.any(|a| a == above_atom)))
                    .unwrap_or(false);
                if !has_above {
                    let above_ev =
                        ClientMessageEvent::new(32, win, state_atom, [1, above_atom, 0, 2, 0]);
                    let _ = conn.send_event(
                        false,
                        root,
                        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                        above_ev,
                    );
                }
            } else {
                let active_ev = ClientMessageEvent::new(32, win, active_atom, [2, 0, 0, 0, 0]);
                let _ = conn.send_event(
                    false,
                    root,
                    EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                    active_ev,
                );
            }
        }
    }
    conn.flush()?;
    Ok(if found { Some(was_near_origin) } else { None })
}

/// Returns `(wm_class_lowercase, wm_title)` of the top-level X11 application window currently
/// under the mouse pointer. Used to verify drop targets safely (e.g. distinguish file managers
/// from browsers, and detect drops onto the same directory).
pub fn drop_target_window_info(session: SessionType) -> Option<(String, String)> {
    if session != SessionType::X11 {
        return None;
    }
    drop_target_window_info_x11().ok().flatten()
}

fn drop_target_window_info_x11() -> anyhow::Result<Option<(String, String)>> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    let ptr = conn.query_pointer(root)?.reply()?;
    let px = ptr.root_x as i32;
    let py = ptr.root_y as i32;

    let stacking_atom = conn
        .intern_atom(false, b"_NET_CLIENT_LIST_STACKING")?
        .reply()?
        .atom;
    let wm_name_atom = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
    let utf8_atom = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;
    let wm_state_atom = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let hidden_atom = conn
        .intern_atom(false, b"_NET_WM_STATE_HIDDEN")?
        .reply()?
        .atom;

    let stack_prop = conn
        .get_property(false, root, stacking_atom, AtomEnum::WINDOW, 0, 1024)?
        .reply()?;
    let Some(windows) = stack_prop.value32() else {
        return Ok(None);
    };

    // Walk top-most to bottom-most stacked client windows
    let wins: Vec<u32> = windows.collect();
    for &win in wins.iter().rev() {
        // Skip minimized/hidden windows
        if let Ok(state_rep) = conn
            .get_property(false, win, wm_state_atom, AtomEnum::ATOM, 0, 32)?
            .reply()
        {
            if let Some(mut states) = state_rep.value32() {
                if states.any(|a| a == hidden_atom) {
                    continue;
                }
            }
        }

        let Ok(geom) = conn.get_geometry(win)?.reply() else {
            continue;
        };
        let Ok(coords) = conn.translate_coordinates(win, root, 0, 0)?.reply() else {
            continue;
        };
        let wx = coords.dst_x as i32;
        let wy = coords.dst_y as i32;
        let ww = geom.width as i32;
        let wh = geom.height as i32;

        if px >= wx && px < wx + ww && py >= wy && py < wy + wh {
            let wm_class = conn
                .get_property(false, win, AtomEnum::WM_CLASS, AtomEnum::STRING, 0, 128)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.value).to_ascii_lowercase())
                .unwrap_or_default();

            let title = conn
                .get_property(false, win, wm_name_atom, utf8_atom, 0, 256)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    conn.get_property(false, win, AtomEnum::WM_NAME, AtomEnum::STRING, 0, 256)
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                })
                .unwrap_or_default();

            return Ok(Some((wm_class, title)));
        }
    }

    // Pointer is over the root desktop surface itself
    Ok(Some(("desktop".to_string(), "Desktop".to_string())))
}

/// Moves the ClipCoffer Shelf window to the current/all workspaces, keeps it above other windows,
/// and positions it near `(cursor_x, cursor_y)` clamped to screen bounds so files can be dropped
/// immediately anywhere on the screen.
pub fn position_shelf_near_cursor(
    session: SessionType,
    cursor_x: i16,
    cursor_y: i16,
    shelf_w: i32,
    shelf_h: i32,
) {
    if session != SessionType::X11 {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(45));
        let _ = position_shelf_x11(cursor_x, cursor_y, shelf_w, shelf_h);
        std::thread::sleep(std::time::Duration::from_millis(120));
        let _ = position_shelf_x11(cursor_x, cursor_y, shelf_w, shelf_h);
    });
}

fn position_shelf_x11(
    cursor_x: i16,
    cursor_y: i16,
    shelf_w: i32,
    shelf_h: i32,
) -> anyhow::Result<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let screen = &conn.setup().roots[screen_num];
    let root = screen.root;
    let sw = screen.width_in_pixels as i32;
    let sh = screen.height_in_pixels as i32;

    let client_list_atom = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
    let pid_atom = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
    let wm_name_atom = conn.intern_atom(false, b"_NET_WM_NAME")?.reply()?.atom;
    let utf8_atom = conn.intern_atom(false, b"UTF8_STRING")?.reply()?.atom;
    let desktop_atom = conn.intern_atom(false, b"_NET_WM_DESKTOP")?.reply()?.atom;
    let state_atom = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let above_atom = conn.intern_atom(false, b"_NET_WM_STATE_ABOVE")?.reply()?.atom;

    let prop = conn
        .get_property(false, root, client_list_atom, AtomEnum::WINDOW, 0, 1024)?
        .reply()?;
    let my_pid = std::process::id();

    if let Some(windows) = prop.value32() {
        for win in windows {
            let Ok(pid_reply) = conn
                .get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1)?
                .reply()
            else {
                continue;
            };
            if pid_reply.value32().and_then(|mut v| v.next()) != Some(my_pid) {
                continue;
            }
            let title = conn
                .get_property(false, win, wm_name_atom, utf8_atom, 0, 128)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| String::from_utf8_lossy(&r.value).into_owned())
                .unwrap_or_default();
            if title != "ClipCoffer Shelf" && title != "ClipCoffer Shelves" {
                continue;
            }

            // Pin to all workspaces so it appears on Workspace 2, 3, etc.
            let desktop_ev =
                ClientMessageEvent::new(32, win, desktop_atom, [0xFFFF_FFFF, 2, 0, 0, 0]);
            let _ = conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                desktop_ev,
            );

            // Keep above other windows so the user can drop dragged files right onto it
            let above_ev = ClientMessageEvent::new(32, win, state_atom, [1, above_atom, 0, 2, 0]);
            let _ = conn.send_event(
                false,
                root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                above_ev,
            );

            // Position near the cursor, clamped inside screen bounds
            let target_x = (cursor_x as i32 - shelf_w / 2).clamp(16, (sw - shelf_w - 16).max(16));
            let target_y = (cursor_y as i32 - shelf_h / 2).clamp(32, (sh - shelf_h - 32).max(32));

            let _ = conn.configure_window(
                win,
                &ConfigureWindowAux::new()
                    .x(target_x)
                    .y(target_y)
                    .stack_mode(StackMode::ABOVE),
            );
        }
    }
    conn.flush()?;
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

/// Returns `true` if `spec` is a valid global hotkey (has a recognized key and at least one
/// modifier key, or is a function key `F1`–`F12`).
pub fn is_valid_global_hotkey(spec: &str) -> bool {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return false;
    }
    let Ok(parsed) = ParsedShortcut::parse(trimmed) else {
        return false;
    };
    if key_name_to_keysym(&parsed.key).is_none() {
        return false;
    }
    let is_fkey = matches!(
        parsed.key.to_ascii_lowercase().as_str(),
        "f1" | "f2" | "f3" | "f4" | "f5" | "f6" | "f7" | "f8" | "f9" | "f10" | "f11" | "f12"
    );
    parsed.ctrl || parsed.alt || parsed.super_key || is_fkey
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
    // Prefer primary keyboard layout (Group 0, columns 0..2)
    for (idx, chunk) in mapping.keysyms.chunks(per_key).enumerate() {
        if chunk.iter().take(2).any(|&sym| sym == target_sym) {
            return Some(min_keycode.saturating_add(idx as u8));
        }
    }
    // Fallback: search secondary keyboard groups (e.g. when a non-Latin layout is in Group 0)
    for (idx, chunk) in mapping.keysyms.chunks(per_key).enumerate() {
        if chunk.iter().any(|&sym| sym == target_sym) {
            return Some(min_keycode.saturating_add(idx as u8));
        }
    }
    None
}

async fn run_wayland_portal_hotkeys(
    spec: HotkeyBindings,
    tx: mpsc::UnboundedSender<HotkeyAction>,
    stop: Arc<AtomicBool>,
) -> anyhow::Result<()> {
    use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};

    let portal = GlobalShortcuts::new().await?;
    let session = portal.create_session().await?;

    let mut shortcuts = Vec::new();
    let defs: [(&str, &str, Option<&str>); 5] = [
        ("toggle-main", "Toggle ClipCoffer Clipboard Manager", Some(spec.main.as_str())),
        ("toggle-shelf", "Toggle ClipCoffer Drag-Drop Shelf", spec.shelf.as_deref()),
        ("live-ocr", "ClipCoffer Live Screen OCR", spec.live_ocr.as_deref()),
        ("pick-color", "ClipCoffer Screen Color Picker", spec.pick_color.as_deref()),
        ("toggle-symbols", "ClipCoffer Emoji & Math Symbols", spec.symbols.as_deref()),
    ];
    for (id, desc, maybe_spec) in defs {
        if let Some(raw) = maybe_spec.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(parsed) = ParsedShortcut::parse(raw) {
                shortcuts.push(
                    NewShortcut::new(id, desc)
                        .preferred_trigger(Some(parsed.to_xdg_trigger().as_str())),
                );
            }
        }
    }

    let _ = portal.bind_shortcuts(&session, &shortcuts, None).await?;
    tracing::info!("Wayland XDG GlobalShortcuts portal session bound ({} shortcut(s))", shortcuts.len());

    let activated = portal.receive_activated().await?;
    use std::pin::pin;
    let mut stream = pin!(activated);

    // Poll stream with tokio::select! so we also honor `stop`
    while !stop.load(Ordering::SeqCst) {
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
            maybe_evt = next_stream_item(&mut stream) => {
                let Some(evt) = maybe_evt else { break };
                match evt.shortcut_id() {
                    "toggle-main" => { let _ = tx.send(HotkeyAction::ToggleMain); }
                    "toggle-shelf" => { let _ = tx.send(HotkeyAction::ToggleShelf); }
                    "live-ocr" => { let _ = tx.send(HotkeyAction::LiveOcr); }
                    "pick-color" => { let _ = tx.send(HotkeyAction::PickColor); }
                    "toggle-symbols" => { let _ = tx.send(HotkeyAction::ToggleSymbols); }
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

/// Parses a GTK/GNOME accelerator string such as `<Control><Alt>t` or `<Primary><Shift>v`.
pub fn parse_gsettings_accel(accel: &str) -> Option<ParsedShortcut> {
    let mut s = accel.trim();
    if s.is_empty() || s.eq_ignore_ascii_case("disabled") {
        return None;
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut super_key = false;

    while let Some(rest) = s.strip_prefix('<') {
        let end = rest.find('>')?;
        let mod_name = rest[..end].to_ascii_lowercase();
        match mod_name.as_str() {
            "control" | "ctrl" | "primary" => ctrl = true,
            "alt" | "mod1" => alt = true,
            "shift" => shift = true,
            "super" | "mod4" | "meta" => super_key = true,
            _ => {}
        }
        s = &rest[end + 1..];
    }

    let key = s.trim().to_ascii_lowercase();
    if key.is_empty() || (!ctrl && !alt && !super_key) {
        return None;
    }
    Some(ParsedShortcut {
        ctrl,
        alt,
        shift,
        super_key,
        key,
    })
}

/// Queries active GNOME/Ubuntu desktop shortcuts via `gsettings` plus common reserved
/// clipboard/system combinations so Settings can warn about conflicts.
pub fn list_system_shortcuts() -> Vec<(String, ParsedShortcut)> {
    let mut out = Vec::new();
    for (label, spec) in [
        ("System Copy", "Ctrl+C"),
        ("System Paste", "Ctrl+V"),
        ("System Cut", "Ctrl+X"),
        ("Select All", "Ctrl+A"),
        ("Undo", "Ctrl+Z"),
        ("Open Terminal (Ubuntu)", "Ctrl+Alt+T"),
        ("Lock Screen", "Ctrl+Alt+L"),
    ] {
        if let Ok(p) = ParsedShortcut::parse(spec) {
            out.push((label.to_string(), p));
        }
    }

    for schema in [
        "org.gnome.desktop.wm.keybindings",
        "org.gnome.shell.keybindings",
        "org.gnome.settings-daemon.plugins.media-keys",
        "org.gnome.mutter.keybindings",
    ] {
        let Ok(output) = std::process::Command::new("gsettings")
            .args(["list-recursively", schema])
            .output()
        else {
            continue;
        };
        if !output.status.success() {
            continue;
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            // Format: `<schema> <key> ['<Control><Alt>t', ...]`
            let mut parts = line.splitn(3, ' ');
            let _sch = parts.next();
            let Some(key_name) = parts.next() else {
                continue;
            };
            let Some(val) = parts.next() else {
                continue;
            };
            // Extract quoted strings `'...'`
            let mut rest = val;
            while let Some(start) = rest.find('\'') {
                let after = &rest[start + 1..];
                let Some(end) = after.find('\'') else {
                    break;
                };
                let accel = &after[..end];
                if let Some(parsed) = parse_gsettings_accel(accel) {
                    out.push((format!("{key_name} ({accel})"), parsed));
                }
                rest = &after[end + 1..];
            }
        }
    }
    out
}

/// Checks a user-entered shortcut for syntax errors, internal ClipCoffer duplicates,
/// or conflicts with active system/desktop shortcuts.
pub fn detect_shortcut_conflict(
    spec: &str,
    own_label: &str,
    own_all: &[(&str, &str)],
    system_shortcuts: &[(String, ParsedShortcut)],
) -> Option<String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = match ParsedShortcut::parse(trimmed) {
        Ok(p) => p,
        Err(_) => return Some("Invalid format (example: Ctrl+Alt+V)".to_string()),
    };
    if !is_valid_global_hotkey(trimmed) {
        return Some("Use a modifier + valid key (example: Ctrl+Alt+V)".to_string());
    }

    for &(other_label, other_spec) in own_all {
        if other_label == own_label || other_spec.trim().is_empty() {
            continue;
        }
        if let Ok(other_parsed) = ParsedShortcut::parse(other_spec) {
            if other_parsed == parsed {
                return Some(format!("Conflicts with ClipCoffer '{other_label}'"));
            }
        }
    }

    for (sys_name, sys_parsed) in system_shortcuts {
        if sys_parsed == &parsed {
            return Some(format!("Conflicts with system shortcut: {sys_name}"));
        }
    }

    None
}
