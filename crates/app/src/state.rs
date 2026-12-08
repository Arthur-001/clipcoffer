use std::sync::{Arc, Mutex, RwLock};

use gtk4::CssProvider;

use clipcoffer_core::keyring::KeySource;
use clipcoffer_core::{AppSettings, Database};
use clipcoffer_platform::{ClipboardFilterConfig, HotkeyHandle, SelfWriteGuard, SessionType};

#[derive(Clone)]
pub struct AppContext {
    pub db: Arc<Mutex<Database>>,
    pub session: SessionType,
    pub key_source: KeySource,
    pub write_guard: SelfWriteGuard,
    pub css_provider: CssProvider,
    pub hotkey_handle: Arc<Mutex<Option<HotkeyHandle>>>,
    pub filter_config: ClipboardFilterConfig,
    pub expander_trigger: Arc<RwLock<String>>,
    pub active_collection_id: Arc<Mutex<Option<i64>>>,
}

impl AppContext {
    pub fn settings(&self) -> AppSettings {
        self.db
            .lock()
            .ok()
            .and_then(|db| db.get_settings().ok())
            .unwrap_or_default()
    }

    pub fn set_active_collection(&self, col_id: Option<i64>) {
        if let Ok(mut guard) = self.active_collection_id.lock() {
            *guard = col_id;
        }
    }

    pub fn record_clipboard_item(&self, item: clipcoffer_core::NewClipboardItem) {
        let active_col = self.active_collection_id.lock().ok().and_then(|g| *g);
        if let Ok(db) = self.db.lock() {
            if let Ok(inserted) = db.add_item(item) {
                if let Some(cid) = active_col {
                    let _ = db.set_item_collection(&inserted.id, Some(cid));
                }
                if let Ok(s) = db.get_settings() {
                    let _ = db.cleanup_old_items(s.max_history_size);
                }
            }
        }
    }

    pub fn apply_current_theme(&self) {
        let s = self.settings();
        crate::theme::apply_css(
            &self.css_provider,
            &s.theme,
            s.window_opacity,
            &s.shelf_theme,
            s.shelf_opacity,
            s.clipboard_font_size,
        );
    }
}
