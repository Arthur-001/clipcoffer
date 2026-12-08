use std::process::Command;
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::protocol::xproto::{ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::ConnectionExt as _;

use crate::session::SessionType;

/// Simulates `Ctrl+V` after a brief focus-return delay.
/// - On X11: waits for focus to return to the target window and uses XTest directly via `x11rb`.
/// - On Wayland: uses `wtype` or `ydotool` if installed; otherwise returns `Ok(false)` (copied only).
pub fn simulate_paste(session: SessionType) -> anyhow::Result<bool> {
    match session {
        SessionType::X11 => {
            simulate_x11_ctrl_v()?;
            Ok(true)
        }
        SessionType::Wayland => {
            std::thread::sleep(Duration::from_millis(140));
            if let Ok(status) = Command::new("wtype")
                .args(["-M", "ctrl", "-k", "v", "-m", "ctrl"])
                .status()
            {
                if status.success() {
                    return Ok(true);
                }
            }
            if let Ok(status) = Command::new("ydotool")
                .args(["key", "29:1", "47:1", "47:0", "29:0"])
                .status()
            {
                if status.success() {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        SessionType::Unknown => Ok(false),
    }
}

fn simulate_x11_ctrl_v() -> anyhow::Result<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;
    let initial_focus = conn
        .get_input_focus()
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .map(|reply| reply.focus)
        .unwrap_or(0);

    // Give GTK/Mutter time to unmap ClipCoffer and restore focus to the previous app
    std::thread::sleep(Duration::from_millis(120));
    for _ in 0..16 {
        let current_focus = conn
            .get_input_focus()
            .ok()
            .and_then(|cookie| cookie.reply().ok())
            .map(|reply| reply.focus)
            .unwrap_or(0);
        if current_focus != 0 && current_focus != initial_focus {
            break;
        }
        std::thread::sleep(Duration::from_millis(15));
    }

    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let mapping = conn
        .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)?
        .reply()?;
    let per_key = mapping.keysyms_per_keycode as usize;

    let mut ctrl_kc = None;
    let mut v_kc = None;
    for (idx, chunk) in mapping.keysyms.chunks(per_key).enumerate() {
        let kc = min_kc.saturating_add(idx as u8);
        if ctrl_kc.is_none() && chunk.iter().take(2).any(|&s| s == 0xffe3) {
            ctrl_kc = Some(kc); // Control_L
        }
        if v_kc.is_none() && chunk.iter().take(2).any(|&s| s == ('v' as u32)) {
            v_kc = Some(kc);
        }
    }

    let (Some(ctrl_kc), Some(v_kc)) = (ctrl_kc, v_kc) else {
        anyhow::bail!("Could not resolve X11 keycodes for Ctrl+V");
    };

    conn.xtest_fake_input(KEY_PRESS_EVENT, ctrl_kc, 0, root, 0, 0, 0)?;
    conn.sync()?;
    std::thread::sleep(Duration::from_millis(25));

    conn.xtest_fake_input(KEY_PRESS_EVENT, v_kc, 0, root, 0, 0, 0)?;
    conn.sync()?;
    std::thread::sleep(Duration::from_millis(25));

    conn.xtest_fake_input(KEY_RELEASE_EVENT, v_kc, 0, root, 0, 0, 0)?;
    conn.sync()?;
    std::thread::sleep(Duration::from_millis(12));

    conn.xtest_fake_input(KEY_RELEASE_EVENT, ctrl_kc, 0, root, 0, 0, 0)?;
    conn.sync()?;
    Ok(())
}

/// Sends `backspaces` BackSpace keystrokes followed by `Ctrl+V` on X11 (used by the global
/// text-expander when a typed shortcut + Space triggers an inline replacement).
pub fn replace_typed_shortcut_x11(backspaces: usize) -> anyhow::Result<()> {
    std::thread::sleep(Duration::from_millis(25));
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let mapping = conn
        .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)?
        .reply()?;
    let per_key = mapping.keysyms_per_keycode as usize;

    let mut bs_kc = None;
    let mut ctrl_kc = None;
    let mut v_kc = None;
    for (idx, chunk) in mapping.keysyms.chunks(per_key).enumerate() {
        let kc = min_kc.saturating_add(idx as u8);
        if bs_kc.is_none() && chunk.iter().take(2).any(|&s| s == 0xff08) {
            bs_kc = Some(kc); // BackSpace
        }
        if ctrl_kc.is_none() && chunk.iter().take(2).any(|&s| s == 0xffe3) {
            ctrl_kc = Some(kc); // Control_L
        }
        if v_kc.is_none() && chunk.iter().take(2).any(|&s| s == ('v' as u32)) {
            v_kc = Some(kc);
        }
    }

    let (Some(bs_kc), Some(ctrl_kc), Some(v_kc)) = (bs_kc, ctrl_kc, v_kc) else {
        anyhow::bail!("Could not resolve X11 keycodes for BackSpace/Ctrl+V");
    };

    for _ in 0..backspaces {
        conn.xtest_fake_input(KEY_PRESS_EVENT, bs_kc, 0, root, 0, 0, 0)?;
        conn.xtest_fake_input(KEY_RELEASE_EVENT, bs_kc, 0, root, 0, 0, 0)?;
        conn.sync()?;
        std::thread::sleep(Duration::from_millis(4));
    }

    std::thread::sleep(Duration::from_millis(20));
    conn.xtest_fake_input(KEY_PRESS_EVENT, ctrl_kc, 0, root, 0, 0, 0)?;
    conn.sync()?;
    std::thread::sleep(Duration::from_millis(20));

    conn.xtest_fake_input(KEY_PRESS_EVENT, v_kc, 0, root, 0, 0, 0)?;
    conn.sync()?;
    std::thread::sleep(Duration::from_millis(20));

    conn.xtest_fake_input(KEY_RELEASE_EVENT, v_kc, 0, root, 0, 0, 0)?;
    conn.xtest_fake_input(KEY_RELEASE_EVENT, ctrl_kc, 0, root, 0, 0, 0)?;
    conn.sync()?;
    Ok(())
}

/// Sends `backspaces` BackSpace keystrokes, pastes (`Ctrl+V`), and optionally steps the cursor
/// left by `cursor_back_steps` (for `{cursor}` template placeholders) on X11 or Wayland.
pub fn replace_typed_shortcut(
    session: SessionType,
    backspaces: usize,
    cursor_back_steps: usize,
) -> anyhow::Result<()> {
    match session {
        SessionType::X11 => {
            replace_typed_shortcut_x11(backspaces)?;
            if cursor_back_steps > 0 {
                move_cursor_left_x11(cursor_back_steps)?;
            }
            Ok(())
        }
        SessionType::Wayland => {
            // Wayland fallback via wtype / ydotool
            if tool_available("wtype") {
                let mut args: Vec<String> = Vec::new();
                for _ in 0..backspaces {
                    args.push("-k".into());
                    args.push("BackSpace".into());
                }
                args.extend(["-M", "ctrl", "-k", "v", "-m", "ctrl"].map(String::from));
                for _ in 0..cursor_back_steps {
                    args.push("-k".into());
                    args.push("Left".into());
                }
                let _ = Command::new("wtype").args(&args).status();
                return Ok(());
            }
            if tool_available("ydotool") {
                for _ in 0..backspaces {
                    let _ = Command::new("ydotool").args(["key", "14:1", "14:0"]).status();
                }
                let _ = Command::new("ydotool")
                    .args(["key", "29:1", "47:1", "47:0", "29:0"])
                    .status();
                for _ in 0..cursor_back_steps {
                    let _ = Command::new("ydotool").args(["key", "105:1", "105:0"]).status();
                }
                return Ok(());
            }
            tracing::warn!("Wayland shortcut expansion requires `wtype` or `ydotool`");
            Ok(())
        }
        SessionType::Unknown => Ok(()),
    }
}

fn tool_available(bin: &str) -> bool {
    Command::new("which")
        .arg(bin)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn move_cursor_left_x11(steps: usize) -> anyhow::Result<()> {
    if steps == 0 {
        return Ok(());
    }
    std::thread::sleep(Duration::from_millis(25));
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;
    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let mapping = conn
        .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)?
        .reply()?;
    let per_key = mapping.keysyms_per_keycode as usize;

    let left_kc = mapping
        .keysyms
        .chunks(per_key)
        .enumerate()
        .find_map(|(idx, chunk)| {
            if chunk.iter().take(2).any(|&s| s == 0xff51) {
                Some(min_kc.saturating_add(idx as u8))
            } else {
                None
            }
        });

    let Some(left_kc) = left_kc else {
        anyhow::bail!("Could not resolve X11 Left arrow keycode");
    };

    for _ in 0..steps {
        conn.xtest_fake_input(KEY_PRESS_EVENT, left_kc, 0, root, 0, 0, 0)?;
        conn.xtest_fake_input(KEY_RELEASE_EVENT, left_kc, 0, root, 0, 0, 0)?;
        conn.sync()?;
        std::thread::sleep(Duration::from_millis(3));
    }
    Ok(())
}
