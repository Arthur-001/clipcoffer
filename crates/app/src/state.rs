use std::sync::{Arc, Mutex};

use gtk4::CssProvider;

use clipcoffer_core::keyring::KeySource;
use clipcoffer_core::{AppSettings, Database};
use clipcoffer_platform::{HotkeyHandle, SelfWriteGuard, SessionType};

#[derive(Clone)]
pub struct AppContext {
    pub db: Arc<Mutex<Database>>,
    pub session: SessionType,
    pub key_source: KeySource,
    pub write_guard: SelfWriteGuard,
    pub css_provider: CssProvider,
    pub hotkey_handle: Arc<Mutex<Option<HotkeyHandle>>>,
}

impl AppContext {
    pub fn settings(&self) -> AppSettings {
        self.db
            .lock()
            .ok()
            .and_then(|db| db.get_settings().ok())
            .unwrap_or_default()
    }

    pub fn apply_current_theme(&self) {
        let s = self.settings();
        crate::theme::apply_css(
            &self.css_provider,
            &s.theme,
            s.window_opacity,
            &s.shelf_theme,
            s.shelf_opacity,
        );
    }
}
