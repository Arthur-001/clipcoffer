use std::process::Command;
use std::time::Duration;

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::ConnectionExt as _;

use crate::session::SessionType;

/// Simulates `Ctrl+V` after a brief focus-return delay.
/// - On X11: uses XTest directly via `x11rb` (fast, zero external process).
/// - On Wayland: uses `wtype` or `ydotool` if installed; otherwise returns `Ok(false)` (copied only).
pub fn simulate_paste(session: SessionType) -> anyhow::Result<bool> {
    std::thread::sleep(Duration::from_millis(85));
    match session {
        SessionType::X11 => {
            simulate_x11_ctrl_v()?;
            Ok(true)
        }
        SessionType::Wayland => {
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
    conn.xtest_fake_input(KEY_PRESS_EVENT, v_kc, 0, root, 0, 0, 0)?;
    conn.xtest_fake_input(KEY_RELEASE_EVENT, v_kc, 0, root, 0, 0, 0)?;
    conn.xtest_fake_input(KEY_RELEASE_EVENT, ctrl_kc, 0, root, 0, 0, 0)?;
    conn.flush()?;
    Ok(())
}
