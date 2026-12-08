use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, RwLock,
};

use tokio::sync::mpsc;
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, ConnectionExt as _, EventMask, XIEventMask};
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::Event;

use crate::session::SessionType;

#[derive(Debug, Clone)]
pub struct ExpansionTrigger {
    pub backspaces: usize,
    pub content: String,
}

/// Spawns a global text-expander listener on X11 (via XInput2 `XI_RawKeyPress`) or Wayland
/// (opt-in via `evdev` when the user has read access to `/dev/input/event*`).
/// Trigger mode (`"space"`, `"tab"`, `"enter"`, `"immediate"`) can be changed live via `trigger_mode`.
pub fn spawn_shortcut_expander<F>(
    session: SessionType,
    trigger_mode: Arc<RwLock<String>>,
    lookup: F,
) -> (mpsc::UnboundedReceiver<ExpansionTrigger>, Arc<AtomicBool>)
where
    F: Fn(&str) -> Option<String> + Send + Sync + 'static,
{
    let (tx, rx) = mpsc::unbounded_channel();
    let self_expanding = Arc::new(AtomicBool::new(false));

    let flag = self_expanding.clone();
    match session {
        SessionType::X11 => {
            std::thread::Builder::new()
                .name("clipcoffer-expander".into())
                .spawn(move || {
                    if let Err(err) = run_x11_expander(tx, flag, trigger_mode, lookup) {
                        tracing::warn!("X11 shortcut expander stopped: {err}");
                    }
                })
                .ok();
        }
        SessionType::Wayland => {
            std::thread::Builder::new()
                .name("clipcoffer-wayland-expander".into())
                .spawn(move || {
                    if let Err(err) = run_wayland_evdev_expander(tx, flag, trigger_mode, lookup) {
                        tracing::info!(
                            "Wayland evdev shortcut expander inactive ({err}); \
                             add user to `input` group for global Wayland expansion, or insert snippets from ClipCoffer"
                        );
                    }
                })
                .ok();
        }
        SessionType::Unknown => {}
    }

    (rx, self_expanding)
}

fn current_trigger(trigger_mode: &Arc<RwLock<String>>) -> String {
    trigger_mode
        .read()
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|_| "space".to_string())
}

fn run_x11_expander<F>(
    tx: mpsc::UnboundedSender<ExpansionTrigger>,
    self_expanding: Arc<AtomicBool>,
    trigger_mode: Arc<RwLock<String>>,
    lookup: F,
) -> anyhow::Result<()>
where
    F: Fn(&str) -> Option<String>,
{
    let (conn, screen_num) = x11rb::connect(None)?;
    let root = conn.setup().roots[screen_num].root;

    xinput::xi_query_version(&conn, 2, 0)?.reply()?;

    // Device ID 1 = XIAllMasterDevices (0 = XIAllDevices, 2 = Virtual core pointer)
    let mask = XIEventMask::RAW_KEY_PRESS
        | XIEventMask::RAW_KEY_RELEASE
        | XIEventMask::RAW_BUTTON_PRESS;
    conn.xinput_xi_select_events(
        root,
        &[EventMask {
            deviceid: 1,
            mask: vec![mask.into()],
        }],
    )?;
    conn.flush()?;

    let mut keymap = load_keymap(&conn)?;
    let mut typed_buf = String::with_capacity(64);
    let mut shift_down = false;
    let mut ctrl_down = false;
    let mut alt_down = false;
    let mut super_down = false;

    tracing::info!("X11 global shortcut expander started (trigger: Space)");

    loop {
        let event = conn.wait_for_event()?;
        match event {
            Event::MappingNotify(_) => {
                if let Ok(new_map) = load_keymap(&conn) {
                    keymap = new_map;
                }
            }
            Event::XinputRawButtonPress(_) => {
                typed_buf.clear();
            }
            Event::XinputRawKeyRelease(ev) => {
                let kc = ev.detail as u8;
                match keymap.base_sym(kc) {
                    0xffe1 | 0xffe2 => shift_down = false,
                    0xffe3 | 0xffe4 => ctrl_down = false,
                    0xffe9 | 0xffea => alt_down = false,
                    0xffeb | 0xffec => super_down = false,
                    _ => {}
                }
            }
            Event::XinputRawKeyPress(ev) => {
                let kc = ev.detail as u8;
                let base = keymap.base_sym(kc);
                match base {
                    0xffe1 | 0xffe2 => {
                        shift_down = true;
                        continue;
                    }
                    0xffe3 | 0xffe4 => {
                        ctrl_down = true;
                        typed_buf.clear();
                        continue;
                    }
                    0xffe9 | 0xffea => {
                        alt_down = true;
                        typed_buf.clear();
                        continue;
                    }
                    0xffeb | 0xffec => {
                        super_down = true;
                        typed_buf.clear();
                        continue;
                    }
                    _ => {}
                }

                if self_expanding.load(Ordering::SeqCst) {
                    continue;
                }
                if shift_down || ctrl_down || alt_down || super_down {
                    if let Ok(Ok(ptr)) = conn.query_pointer(root).map(|c| c.reply()) {
                        use x11rb::protocol::xproto::KeyButMask;
                        let m = ptr.mask;
                        shift_down = m.contains(KeyButMask::SHIFT);
                        ctrl_down = m.contains(KeyButMask::CONTROL);
                        alt_down = m.contains(KeyButMask::MOD1);
                        super_down = m.contains(KeyButMask::MOD4);
                    }
                }
                if ctrl_down || alt_down || super_down {
                    typed_buf.clear();
                    continue;
                }

                let sym = keymap.sym_for(kc, shift_down);
                let mode = current_trigger(&trigger_mode);
                match sym {
                    0xff08 => {
                        // BackSpace
                        typed_buf.pop();
                    }
                    0xff1b => {
                        // Escape
                        typed_buf.clear();
                    }
                    0x0020 | 0xff09 | 0xff0d | 0xff8d => {
                        let is_trigger = match mode.as_str() {
                            "tab" => sym == 0xff09,
                            "enter" => sym == 0xff0d || sym == 0xff8d,
                            "immediate" => false,
                            _ => sym == 0x0020,
                        };
                        if is_trigger && !typed_buf.is_empty() {
                            if let Some(content) = lookup(&typed_buf) {
                                let backspaces = typed_buf.chars().count() + 1;
                                self_expanding.store(true, Ordering::SeqCst);
                                if tx
                                    .send(ExpansionTrigger {
                                        backspaces,
                                        content,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                        typed_buf.clear();
                    }
                    0x0021..=0x007e => {
                        if typed_buf.len() >= 64 {
                            typed_buf.clear();
                        }
                        typed_buf.push((sym as u8) as char);
                        if mode == "immediate" {
                            if let Some(content) = lookup(&typed_buf) {
                                let backspaces = typed_buf.chars().count();
                                self_expanding.store(true, Ordering::SeqCst);
                                typed_buf.clear();
                                if tx
                                    .send(ExpansionTrigger {
                                        backspaces,
                                        content,
                                    })
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                    }
                    _ => {
                        // Non-word navigation keys (arrows, home, etc.) reset buffer
                        if (0xff50..=0xff58).contains(&sym) {
                            typed_buf.clear();
                        }
                    }
                }
            }
            _ => {}
        }
    }

    Ok(())
}

struct KeyMap {
    min_kc: u8,
    per_key: usize,
    keysyms: Vec<u32>,
}

impl KeyMap {
    fn base_sym(&self, kc: u8) -> u32 {
        self.sym_for(kc, false)
    }

    fn sym_for(&self, kc: u8, shifted: bool) -> u32 {
        if kc < self.min_kc || self.per_key == 0 {
            return 0;
        }
        let idx = (kc - self.min_kc) as usize * self.per_key;
        if idx >= self.keysyms.len() {
            return 0;
        }
        if shifted && self.per_key >= 2 {
            let s = self.keysyms[idx + 1];
            if s != 0 {
                return s;
            }
        }
        self.keysyms[idx]
    }
}

fn load_keymap<C: Connection>(conn: &C) -> anyhow::Result<KeyMap> {
    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let reply = conn
        .get_keyboard_mapping(min_kc, max_kc - min_kc + 1)?
        .reply()?;
    Ok(KeyMap {
        min_kc,
        per_key: reply.keysyms_per_keycode as usize,
        keysyms: reply.keysyms,
    })
}

fn run_wayland_evdev_expander<F>(
    tx: mpsc::UnboundedSender<ExpansionTrigger>,
    self_expanding: Arc<AtomicBool>,
    trigger_mode: Arc<RwLock<String>>,
    lookup: F,
) -> anyhow::Result<()>
where
    F: Fn(&str) -> Option<String>,
{
    use evdev::{Device, InputEventKind, Key};

    let mut devices: Vec<Device> = evdev::enumerate()
        .map(|(_, d)| d)
        .filter(|d| {
            d.supported_keys()
                .map(|k| k.contains(Key::KEY_A) && k.contains(Key::KEY_SPACE))
                .unwrap_or(false)
        })
        .collect();

    if devices.is_empty() {
        anyhow::bail!("No readable /dev/input keyboard devices");
    }

    tracing::info!(
        "Wayland evdev shortcut expander started ({} keyboard device(s))",
        devices.len()
    );

    let mut typed_buf = String::with_capacity(64);
    let mut shift_down = false;
    let mut ctrl_down = false;
    let mut alt_down = false;

    loop {
        for dev in &mut devices {
            if let Ok(events) = dev.fetch_events() {
                for ev in events {
                    if let InputEventKind::Key(key) = ev.kind() {
                        let val = ev.value(); // 1 = press, 0 = release
                        match key {
                            Key::KEY_LEFTSHIFT | Key::KEY_RIGHTSHIFT => {
                                shift_down = val != 0;
                                continue;
                            }
                            Key::KEY_LEFTCTRL | Key::KEY_RIGHTCTRL => {
                                ctrl_down = val != 0;
                                if val != 0 {
                                    typed_buf.clear();
                                }
                                continue;
                            }
                            Key::KEY_LEFTALT | Key::KEY_RIGHTALT => {
                                alt_down = val != 0;
                                if val != 0 {
                                    typed_buf.clear();
                                }
                                continue;
                            }
                            _ => {}
                        }
                        if val != 1 || self_expanding.load(Ordering::SeqCst) {
                            continue;
                        }
                        if ctrl_down || alt_down {
                            typed_buf.clear();
                            continue;
                        }
                        let mode = current_trigger(&trigger_mode);
                        match key {
                            Key::KEY_BACKSPACE => {
                                typed_buf.pop();
                            }
                            Key::KEY_ESC => {
                                typed_buf.clear();
                            }
                            Key::KEY_SPACE | Key::KEY_TAB | Key::KEY_ENTER => {
                                let is_trigger = match mode.as_str() {
                                    "tab" => key == Key::KEY_TAB,
                                    "enter" => key == Key::KEY_ENTER,
                                    "immediate" => false,
                                    _ => key == Key::KEY_SPACE,
                                };
                                if is_trigger && !typed_buf.is_empty() {
                                    if let Some(content) = lookup(&typed_buf) {
                                        let backspaces = typed_buf.chars().count() + 1;
                                        self_expanding.store(true, Ordering::SeqCst);
                                        if tx.send(ExpansionTrigger { backspaces, content }).is_err()
                                        {
                                            return Ok(());
                                        }
                                    }
                                }
                                typed_buf.clear();
                            }
                            _ => {
                                if let Some(ch) = evdev_key_to_char(key, shift_down) {
                                    if typed_buf.len() >= 64 {
                                        typed_buf.clear();
                                    }
                                    typed_buf.push(ch);
                                    if mode == "immediate" {
                                        if let Some(content) = lookup(&typed_buf) {
                                            let backspaces = typed_buf.chars().count();
                                            self_expanding.store(true, Ordering::SeqCst);
                                            typed_buf.clear();
                                            if tx
                                                .send(ExpansionTrigger {
                                                    backspaces,
                                                    content,
                                                })
                                                .is_err()
                                            {
                                                return Ok(());
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
}

fn evdev_key_to_char(key: evdev::Key, shift: bool) -> Option<char> {
    use evdev::Key;
    let c = match key {
        Key::KEY_A => 'a', Key::KEY_B => 'b', Key::KEY_C => 'c', Key::KEY_D => 'd',
        Key::KEY_E => 'e', Key::KEY_F => 'f', Key::KEY_G => 'g', Key::KEY_H => 'h',
        Key::KEY_I => 'i', Key::KEY_J => 'j', Key::KEY_K => 'k', Key::KEY_L => 'l',
        Key::KEY_M => 'm', Key::KEY_N => 'n', Key::KEY_O => 'o', Key::KEY_P => 'p',
        Key::KEY_Q => 'q', Key::KEY_R => 'r', Key::KEY_S => 's', Key::KEY_T => 't',
        Key::KEY_U => 'u', Key::KEY_V => 'v', Key::KEY_W => 'w', Key::KEY_X => 'x',
        Key::KEY_Y => 'y', Key::KEY_Z => 'z',
        Key::KEY_0 => if shift { ')' } else { '0' },
        Key::KEY_1 => if shift { '!' } else { '1' },
        Key::KEY_2 => if shift { '@' } else { '2' },
        Key::KEY_3 => if shift { '#' } else { '3' },
        Key::KEY_4 => if shift { '$' } else { '4' },
        Key::KEY_5 => if shift { '%' } else { '5' },
        Key::KEY_6 => if shift { '^' } else { '6' },
        Key::KEY_7 => if shift { '&' } else { '7' },
        Key::KEY_8 => if shift { '*' } else { '8' },
        Key::KEY_9 => if shift { '(' } else { '9' },
        Key::KEY_MINUS => if shift { '_' } else { '-' },
        Key::KEY_EQUAL => if shift { '+' } else { '=' },
        Key::KEY_SEMICOLON => if shift { ':' } else { ';' },
        Key::KEY_DOT => if shift { '>' } else { '.' },
        Key::KEY_COMMA => if shift { '<' } else { ',' },
        Key::KEY_SLASH => if shift { '?' } else { '/' },
        _ => return None,
    };
    if shift && c.is_ascii_lowercase() {
        Some(c.to_ascii_uppercase())
    } else {
        Some(c)
    }
}
