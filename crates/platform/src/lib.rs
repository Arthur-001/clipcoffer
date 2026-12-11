pub mod autostart;
pub mod clipboard;
pub mod expander;
pub mod hotkeys;
pub mod paste;
pub mod screenshot;
pub mod session;
pub mod shake;
pub mod tray;

pub use clipboard::{ClipboardFilterConfig, SelfWriteGuard};
pub use hotkeys::{
    detect_shortcut_conflict, ensure_all_windows_above_and_sticky, is_valid_global_hotkey,
    list_system_shortcuts, prepare_x11_window_before_present, HotkeyAction, HotkeyBindings,
    HotkeyHandle, ParsedShortcut,
};
pub use session::SessionType;
pub use tray::TrayAction;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_shortcuts_for_x11_and_wayland() {
        let s = ParsedShortcut::parse("Ctrl+Alt+V").unwrap();
        assert!(s.ctrl && s.alt && !s.shift && !s.super_key);
        assert_eq!(s.key, "v");
        assert_eq!(s.to_xdg_trigger(), "CTRL+ALT+v");

        let s2 = ParsedShortcut::parse("Super + Shift + M").unwrap();
        assert!(s2.super_key && s2.shift && !s2.ctrl);
        assert_eq!(s2.key, "m");
        assert_eq!(s2.to_xdg_trigger(), "SHIFT+LOGO+m");

        assert!(ParsedShortcut::parse("Ctrl+Alt").is_err());

        assert!(is_valid_global_hotkey("Ctrl+Alt+V"));
        assert!(is_valid_global_hotkey("Ctrl+Shift+p"));
        assert!(is_valid_global_hotkey("F12"));
        assert!(!is_valid_global_hotkey(""));
        assert!(!is_valid_global_hotkey("v"));
        assert!(!is_valid_global_hotkey("Ctrl+Alt+NotAKey"));

        let gs = hotkeys::parse_gsettings_accel("<Control><Alt>t").unwrap();
        let ps = ParsedShortcut::parse("Ctrl+Alt+T").unwrap();
        assert_eq!(gs, ps);
    }
}
