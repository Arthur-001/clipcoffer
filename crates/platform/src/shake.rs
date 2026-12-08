use std::collections::VecDeque;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, ConnectionExt as _, EventMask, XIEventMask};
use x11rb::protocol::xproto::{ConnectionExt as _, KeyButMask};
use x11rb::protocol::Event;

use crate::session::SessionType;

#[derive(Debug, Clone, Copy)]
pub struct ShakeTrigger {
    pub x: i16,
    pub y: i16,
}

/// Checks the live hardware Shift modifier state on X11 (or Wayland via evdev if readable).
pub fn is_shift_held(session: SessionType) -> bool {
    if session == SessionType::Wayland {
        for (_, dev) in evdev::enumerate() {
            if let Ok(state) = dev.get_key_state() {
                if state.contains(evdev::Key::KEY_LEFTSHIFT)
                    || state.contains(evdev::Key::KEY_RIGHTSHIFT)
                {
                    return true;
                }
            }
        }
        return false;
    }
    if session != SessionType::X11 {
        return false;
    }
    let Ok((conn, screen_num)) = x11rb::connect(None) else {
        return false;
    };
    let root = conn.setup().roots[screen_num].root;
    conn.query_pointer(root)
        .ok()
        .and_then(|c| c.reply().ok())
        .map(|ptr| ptr.mask.contains(KeyButMask::SHIFT))
        .unwrap_or(false)
}

/// Spawns a drag-shake detector (native XI 2.2 on X11; opt-in `evdev` on Wayland when `/dev/input` is readable).
pub fn spawn_drag_shake_detector(
    session: SessionType,
    sensitivity: Arc<AtomicU8>,
) -> mpsc::UnboundedReceiver<ShakeTrigger> {
    let (tx, rx) = mpsc::unbounded_channel();
    match session {
        SessionType::X11 => {
            std::thread::Builder::new()
                .name("clipcoffer-drag-shake".into())
                .spawn(move || {
                    if let Err(err) = run_x11_shake_detector(tx, sensitivity) {
                        tracing::warn!("X11 drag-shake detector stopped: {err}");
                    }
                })
                .ok();
        }
        SessionType::Wayland => {
            std::thread::Builder::new()
                .name("clipcoffer-wayland-drag-shake".into())
                .spawn(move || {
                    if let Err(err) = run_wayland_evdev_shake(tx, sensitivity) {
                        tracing::info!(
                            "Wayland evdev drag-shake inactive ({err}); use Shelf hotkey or `--toggle-shelf`"
                        );
                    }
                })
                .ok();
        }
        SessionType::Unknown => {}
    }

    rx
}

fn run_wayland_evdev_shake(
    tx: mpsc::UnboundedSender<ShakeTrigger>,
    sensitivity: Arc<AtomicU8>,
) -> anyhow::Result<()> {
    use evdev::{Device, InputEventKind, Key, RelativeAxisType};

    let mut mice: Vec<Device> = evdev::enumerate()
        .map(|(_, d)| d)
        .filter(|d| {
            d.supported_keys()
                .map(|k| k.contains(Key::BTN_LEFT))
                .unwrap_or(false)
                && d.supported_relative_axes().is_some()
        })
        .collect();

    if mice.is_empty() {
        anyhow::bail!("No readable /dev/input pointer devices");
    }
    tracing::info!("Wayland evdev drag-shake detector started ({} pointer device(s))", mice.len());

    let mut btn_down = false;
    let mut last_dx_sign: i32 = 0;
    let mut reversals: VecDeque<Instant> = VecDeque::with_capacity(16);
    let mut cooldown_until = Instant::now() - Duration::from_secs(1);

    loop {
        for dev in &mut mice {
            if let Ok(events) = dev.fetch_events() {
                for ev in events {
                    match ev.kind() {
                        InputEventKind::Key(Key::BTN_LEFT) => {
                            btn_down = ev.value() != 0;
                            if !btn_down {
                                reversals.clear();
                                last_dx_sign = 0;
                            }
                        }
                        InputEventKind::RelAxis(RelativeAxisType::REL_X) if btn_down => {
                            let dx = ev.value();
                            if dx.abs() >= 6 {
                                let sign = dx.signum();
                                if last_dx_sign != 0 && sign != last_dx_sign {
                                    let now = Instant::now();
                                    reversals.push_back(now);
                                    while reversals
                                        .front()
                                        .is_some_and(|t| now.duration_since(*t) > Duration::from_millis(650))
                                    {
                                        reversals.pop_front();
                                    }
                                    let req = match sensitivity.load(Ordering::Relaxed) {
                                        0 => 4,
                                        2 => 2,
                                        _ => 3,
                                    };
                                    if reversals.len() >= req && now >= cooldown_until {
                                        cooldown_until = now + Duration::from_millis(1200);
                                        reversals.clear();
                                        let _ = tx.send(ShakeTrigger { x: 0, y: 0 });
                                    }
                                }
                                last_dx_sign = sign;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn run_x11_shake_detector(
    tx: mpsc::UnboundedSender<ShakeTrigger>,
    sensitivity: Arc<AtomicU8>,
) -> anyhow::Result<()> {
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    // Request XI 2.2 so raw events are also delivered during active pointer grabs
    xinput::xi_query_version(&conn, 2, 2)?.reply()?;
    let xdnd_selection_atom = conn.intern_atom(false, b"XdndSelection")?.reply()?.atom;

    // Device ID 1 = XIAllMasterDevices
    let mask = XIEventMask::RAW_BUTTON_PRESS | XIEventMask::RAW_BUTTON_RELEASE;
    conn.xinput_xi_select_events(
        root,
        &[EventMask {
            deviceid: 1,
            mask: vec![mask.into()],
        }],
    )?;
    conn.flush()?;

    let mut samples: VecDeque<(Instant, i16, i16)> = VecDeque::with_capacity(128);
    let mut cooldown_until = Instant::now() - Duration::from_secs(1);

    tracing::info!("X11 drag-shake shelf detector started (XI 2.2 + grab-proof button1 tracking)");

    loop {
        // Block at 0% CPU until a left-button press arrives
        let event = conn.wait_for_event()?;
        let Event::XinputRawButtonPress(ev) = event else {
            continue;
        };
        if ev.detail != 1 {
            continue;
        }

        samples.clear();

        // While left mouse button is physically held, sample pointer at 40 Hz (25ms).
        // Using query_pointer works even while Nautilus/GTK/Desktop holds an active X11 drag grab.
        loop {
            // Drain any queued X11 events so the socket buffer never grows
            while conn.poll_for_event()?.is_some() {}

            let Ok(ptr) = conn.query_pointer(root)?.reply() else {
                break;
            };

            if !ptr.mask.contains(KeyButMask::BUTTON1) {
                samples.clear();
                break;
            }

            // Only trigger during an active XDND drag-and-drop (e.g. dragging files/folders),
            // never when dragging application windows, scrollbars, or selecting text.
            let xdnd_owner = conn
                .get_selection_owner(xdnd_selection_atom)
                .ok()
                .and_then(|c| c.reply().ok())
                .map(|r| r.owner)
                .unwrap_or(x11rb::NONE);
            if xdnd_owner == x11rb::NONE {
                samples.clear();
                std::thread::sleep(Duration::from_millis(25));
                continue;
            }

            let now = Instant::now();
            if now >= cooldown_until {
                samples.push_back((now, ptr.root_x, ptr.root_y));
                while let Some(&(t, _, _)) = samples.front() {
                    if now.duration_since(t) > Duration::from_millis(2200) {
                        samples.pop_front();
                    } else {
                        break;
                    }
                }

                if is_shake_or_circle(&samples, now, sensitivity.load(Ordering::Relaxed)) {
                    tracing::info!("Drag-shake triggered at ({}, {})", ptr.root_x, ptr.root_y);
                    let trigger = ShakeTrigger {
                        x: ptr.root_x,
                        y: ptr.root_y,
                    };
                    samples.clear();
                    cooldown_until = now + Duration::from_secs(3);
                    if tx.send(trigger).is_err() {
                        return Ok(());
                    }
                }
            }

            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

fn is_shake_or_circle(
    samples: &VecDeque<(Instant, i16, i16)>,
    now: Instant,
    sensitivity: u8,
) -> bool {
    if samples.len() < 12 {
        return false;
    }

    let mut total_dist: f64 = 0.0;
    let mut reversals: u32 = 0;
    let mut first_reversal_time: Option<Instant> = None;

    let mut dir_x: i8 = 0;
    let mut dir_y: i8 = 0;
    let mut accum_x: i32 = 0;
    let mut accum_y: i32 = 0;

    let mut iter = samples.iter();
    let Some(&(_, first_x, first_y)) = iter.next() else {
        return false;
    };
    let mut prev_x = first_x;
    let mut prev_y = first_y;

    for &(t, x, y) in iter {
        let dx = (x - prev_x) as i32;
        let dy = (y - prev_y) as i32;
        prev_x = x;
        prev_y = y;

        total_dist += ((dx * dx + dy * dy) as f64).sqrt();

        // 8px threshold allows even slight left-right shakes or small circles
        accum_x += dx;
        if accum_x.abs() >= 8 {
            let new_dir = if accum_x > 0 { 1 } else { -1 };
            if dir_x != 0 && new_dir != dir_x {
                reversals += 1;
                if first_reversal_time.is_none() {
                    first_reversal_time = Some(t);
                }
            }
            dir_x = new_dir;
            accum_x = 0;
        }

        accum_y += dy;
        if accum_y.abs() >= 8 {
            let new_dir = if accum_y > 0 { 1 } else { -1 };
            if dir_y != 0 && new_dir != dir_y {
                reversals += 1;
                if first_reversal_time.is_none() {
                    first_reversal_time = Some(t);
                }
            }
            dir_y = new_dir;
            accum_y = 0;
        }
    }

    let Some(first_rev) = first_reversal_time else {
        return false;
    };
    let (min_dur_ms, min_revs, min_dist) = match sensitivity {
        0 => (1400_u64, 6_u32, 240.0_f64), // Low
        2 => (600_u64, 3_u32, 110.0_f64),  // High
        _ => (1000_u64, 4_u32, 160.0_f64), // Medium
    };
    if now.duration_since(first_rev) < Duration::from_millis(min_dur_ms) {
        return false;
    }

    // Net displacement from start to end of window: normal drags have ratio ~1.0,
    // while shaking/rotating in place has a high path-to-displacement ratio.
    let net_dx = (prev_x - first_x) as f64;
    let net_dy = (prev_y - first_y) as f64;
    let net_disp = (net_dx * net_dx + net_dy * net_dy).sqrt().max(1.0);

    total_dist >= min_dist && reversals >= min_revs && (total_dist / net_disp) >= 2.2
}
