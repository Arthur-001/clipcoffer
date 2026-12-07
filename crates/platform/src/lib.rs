pub mod autostart;
pub mod clipboard;
pub mod hotkeys;
pub mod paste;
pub mod session;
pub mod tray;

pub use clipboard::SelfWriteGuard;
pub use hotkeys::{HotkeyAction, HotkeyHandle, ParsedShortcut};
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
    }
}
