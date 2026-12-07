use std::rc::Rc;

use gtk4::gio;
use gtk4::prelude::*;
use gtk4::{Adjustment, Button, FileDialog, PasswordEntry, StringList};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::backup::{
    export_replacements, import_from_legacy_tauri_dir, import_replacements,
};
use clipcoffer_core::keyring::KeySource;
use clipcoffer_core::{legacy_tauri_data_dir, AVAILABLE_THEMES};
use clipcoffer_platform::autostart::set_autostart;

use crate::state::AppContext;

pub fn open_settings_dialog(
    parent: &adw::ApplicationWindow,
    ctx: AppContext,
    on_settings_saved: Rc<dyn Fn()>,
) {
    let settings = ctx.settings();

    let dialog = adw::PreferencesDialog::builder()
        .title("ClipCoffer Settings")
        .build();

    // --- Page 1: General & Appearance ---
    let general_page = adw::PreferencesPage::builder()
        .title("General")
        .icon_name("preferences-system-symbolic")
        .build();

    let behavior_group = adw::PreferencesGroup::builder()
        .title("Clipboard Behavior")
        .build();

    let max_history_row = adw::SpinRow::builder()
        .title("Max History Size")
        .subtitle("Unpinned items kept before automatic cleanup")
        .adjustment(&Adjustment::new(
            settings.max_history_size as f64,
            10.0,
            2000.0,
            10.0,
            50.0,
            0.0,
        ))
        .build();

    let autostart_row = adw::SwitchRow::builder()
        .title("Start on Login")
        .subtitle("Launch ClipCoffer automatically in the system tray")
        .active(settings.auto_start)
        .build();

    let hotkey_row = adw::EntryRow::builder()
        .title("Main Global Hotkey")
        .text(&settings.hotkey)
        .build();

    let width_row = adw::SpinRow::builder()
        .title("Window Width")
        .adjustment(&Adjustment::new(
            settings.window_width as f64,
            460.0,
            1200.0,
            20.0,
            50.0,
            0.0,
        ))
        .build();

    let height_row = adw::SpinRow::builder()
        .title("Window Height")
        .adjustment(&Adjustment::new(
            settings.window_height as f64,
            480.0,
            1200.0,
            20.0,
            50.0,
            0.0,
        ))
        .build();

    behavior_group.add(&max_history_row);
    behavior_group.add(&autostart_row);
    behavior_group.add(&hotkey_row);
    behavior_group.add(&width_row);
    behavior_group.add(&height_row);
    general_page.add(&behavior_group);

    let appearance_group = adw::PreferencesGroup::builder()
        .title("Appearance")
        .build();

    let theme_model = StringList::new(AVAILABLE_THEMES);
    let current_theme_idx = AVAILABLE_THEMES
        .iter()
        .position(|&t| t == settings.theme)
        .unwrap_or(0) as u32;
    let theme_row = adw::ComboRow::builder()
        .title("Color Theme")
        .model(&theme_model)
        .selected(current_theme_idx)
        .build();

    let opacity_row = adw::SpinRow::builder()
        .title("Window Opacity")
        .subtitle("0.50 to 1.00")
        .digits(2)
        .adjustment(&Adjustment::new(
            settings.window_opacity as f64,
            0.50,
            1.00,
            0.05,
            0.10,
            0.0,
        ))
        .build();

    appearance_group.add(&theme_row);
    appearance_group.add(&opacity_row);
    general_page.add(&appearance_group);
    dialog.add(&general_page);

    // --- Page 2: Drag-Drop Shelf ---
    let shelf_page = adw::PreferencesPage::builder()
        .title("Shelf")
        .icon_name("folder-drag-accept-symbolic")
        .build();

    let shelf_group = adw::PreferencesGroup::builder()
        .title("Floating Drag-Drop Shelf")
        .build();

    let shelf_enabled_row = adw::SwitchRow::builder()
        .title("Enable Drag-Drop Shelf")
        .active(settings.shelf_enabled)
        .build();

    let shelf_hotkey_row = adw::EntryRow::builder()
        .title("Shelf Hotkey")
        .text(&settings.shelf_hotkey)
        .build();

    let shelf_theme_model = StringList::new(AVAILABLE_THEMES);
    let current_shelf_theme_idx = AVAILABLE_THEMES
        .iter()
        .position(|&t| t == settings.shelf_theme)
        .unwrap_or(0) as u32;
    let shelf_theme_row = adw::ComboRow::builder()
        .title("Shelf Theme")
        .model(&shelf_theme_model)
        .selected(current_shelf_theme_idx)
        .build();

    let shelf_opacity_row = adw::SpinRow::builder()
        .title("Shelf Opacity")
        .digits(2)
        .adjustment(&Adjustment::new(
            settings.shelf_opacity as f64,
            0.50,
            1.00,
            0.05,
            0.10,
            0.0,
        ))
        .build();

    shelf_group.add(&shelf_enabled_row);
    shelf_group.add(&shelf_hotkey_row);
    shelf_group.add(&shelf_theme_row);
    shelf_group.add(&shelf_opacity_row);
    shelf_page.add(&shelf_group);
    dialog.add(&shelf_page);

    // --- Page 3: Security & Backups ---
    let security_page = adw::PreferencesPage::builder()
        .title("Security")
        .icon_name("security-high-symbolic")
        .build();

    let vault_group = adw::PreferencesGroup::builder()
        .title("Encryption & Vault")
        .build();

    let key_status = match ctx.key_source {
        KeySource::SystemKeyring => "Ubuntu / GNOME Keyring (Freedesktop Secret Service)",
        KeySource::LocalFallbackFile => "Local 0600 key file (Secret Service unavailable)",
    };
    let key_row = adw::ActionRow::builder()
        .title("Master Key Storage")
        .subtitle(key_status)
        .build();
    vault_group.add(&key_row);

    let backup_pw = PasswordEntry::builder()
        .placeholder_text("Backup encryption password")
        .show_peek_icon(true)
        .valign(gtk4::Align::Center)
        .build();
    let pw_row = adw::ActionRow::builder()
        .title("Backup Password")
        .subtitle("Used for PBKDF2 + AES-256-GCM encrypted backup files")
        .build();
    pw_row.add_suffix(&backup_pw);
    vault_group.add(&pw_row);

    // Export button
    let export_btn = Button::with_label("Export…");
    export_btn.set_valign(gtk4::Align::Center);
    let export_row = adw::ActionRow::builder()
        .title("Export Encrypted Replacements")
        .subtitle("Save all shortcuts & secrets to an encrypted JSON file")
        .build();
    export_row.add_suffix(&export_btn);
    vault_group.add(&export_row);

    // Import button
    let import_btn = Button::with_label("Import…");
    import_btn.set_valign(gtk4::Align::Center);
    let import_row = adw::ActionRow::builder()
        .title("Import Encrypted Replacements")
        .subtitle("Restore from ClipCoffer or legacy Tauri encrypted backups")
        .build();
    import_row.add_suffix(&import_btn);
    vault_group.add(&import_row);

    // Legacy Tauri DB migration button
    let legacy_btn = Button::with_label("Import Legacy DB");
    legacy_btn.set_valign(gtk4::Align::Center);
    let legacy_row = adw::ActionRow::builder()
        .title("Migrate from Legacy Tauri App")
        .subtitle("Imports ~/.local/share/com.myclipboard.app/clipboard.db")
        .build();
    legacy_row.add_suffix(&legacy_btn);
    vault_group.add(&legacy_row);

    security_page.add(&vault_group);
    dialog.add(&security_page);

    // --- Wire Backup & Migration Actions ---
    {
        let ctx_c = ctx.clone();
        let parent_c = parent.clone();
        let dialog_c = dialog.clone();
        let pw_c = backup_pw.clone();
        export_btn.connect_clicked(move |_| {
            let password = pw_c.text().to_string();
            if password.is_empty() {
                dialog_c.add_toast(adw::Toast::new("Enter a backup password first"));
                return;
            }
            let fd = FileDialog::builder()
                .title("Export Encrypted Replacements")
                .initial_name("clipcoffer_replacements_backup.json")
                .build();
            let ctx_i = ctx_c.clone();
            let dialog_i = dialog_c.clone();
            fd.save(Some(&parent_c), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let out = ctx_i
                            .db
                            .lock()
                            .ok()
                            .map(|db| export_replacements(&db, &password, &path));
                        match out {
                            Some(Ok(n)) => dialog_i.add_toast(adw::Toast::new(&format!(
                                "Exported {n} replacement(s)"
                            ))),
                            Some(Err(e)) => {
                                dialog_i.add_toast(adw::Toast::new(&format!("Export failed: {e}")))
                            }
                            None => {}
                        }
                    }
                }
            });
        });
    }

    {
        let ctx_c = ctx.clone();
        let parent_c = parent.clone();
        let dialog_c = dialog.clone();
        let pw_c = backup_pw.clone();
        let on_saved = on_settings_saved.clone();
        import_btn.connect_clicked(move |_| {
            let password = pw_c.text().to_string();
            if password.is_empty() {
                dialog_c.add_toast(adw::Toast::new("Enter the backup password first"));
                return;
            }
            let fd = FileDialog::builder()
                .title("Import Encrypted Replacements")
                .build();
            let ctx_i = ctx_c.clone();
            let dialog_i = dialog_c.clone();
            let on_saved_i = on_saved.clone();
            fd.open(Some(&parent_c), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        let out = ctx_i
                            .db
                            .lock()
                            .ok()
                            .map(|db| import_replacements(&db, &password, &path));
                        match out {
                            Some(Ok(n)) => {
                                dialog_i.add_toast(adw::Toast::new(&format!(
                                    "Imported {n} replacement(s)"
                                )));
                                on_saved_i();
                            }
                            Some(Err(e)) => {
                                dialog_i.add_toast(adw::Toast::new(&format!("Import failed: {e}")))
                            }
                            None => {}
                        }
                    }
                }
            });
        });
    }

    {
        let ctx_c = ctx.clone();
        let dialog_c = dialog.clone();
        let on_saved = on_settings_saved.clone();
        legacy_btn.connect_clicked(move |_| {
            let legacy_dir = legacy_tauri_data_dir();
            let out = ctx_c
                .db
                .lock()
                .ok()
                .map(|db| import_from_legacy_tauri_dir(&db, &legacy_dir));
            match out {
                Some(Ok(report)) => {
                    dialog_c.add_toast(adw::Toast::new(&format!(
                        "Migrated {} clipboard item(s) & {} replacement(s)",
                        report.clipboard_items, report.replacements
                    )));
                    on_saved();
                }
                Some(Err(e)) => {
                    dialog_c.add_toast(adw::Toast::new(&format!("Migration failed: {e}")));
                }
                None => {}
            }
        });
    }

    // --- Persist settings automatically when dialog closes ---
    let save_and_apply = {
        let ctx_c = ctx.clone();
        let max_history_row = max_history_row.clone();
        let autostart_row = autostart_row.clone();
        let hotkey_row = hotkey_row.clone();
        let width_row = width_row.clone();
        let height_row = height_row.clone();
        let theme_row = theme_row.clone();
        let opacity_row = opacity_row.clone();
        let shelf_enabled_row = shelf_enabled_row.clone();
        let shelf_hotkey_row = shelf_hotkey_row.clone();
        let shelf_theme_row = shelf_theme_row.clone();
        let shelf_opacity_row = shelf_opacity_row.clone();

        move || {
            let mut next = ctx_c.settings();
            next.max_history_size = max_history_row.value() as i32;
            next.auto_start = autostart_row.is_active();
            next.hotkey = hotkey_row.text().to_string();
            next.window_width = width_row.value() as i32;
            next.window_height = height_row.value() as i32;
            next.theme = AVAILABLE_THEMES
                .get(theme_row.selected() as usize)
                .copied()
                .unwrap_or("Default Dark")
                .to_string();
            next.window_opacity = opacity_row.value() as f32;
            next.shelf_enabled = shelf_enabled_row.is_active();
            next.shelf_hotkey = shelf_hotkey_row.text().to_string();
            next.shelf_theme = AVAILABLE_THEMES
                .get(shelf_theme_row.selected() as usize)
                .copied()
                .unwrap_or("Default Dark")
                .to_string();
            next.shelf_opacity = shelf_opacity_row.value() as f32;

            if let Ok(db) = ctx_c.db.lock() {
                let _ = db.update_settings(&next);
                let _ = db.cleanup_old_items(next.max_history_size);
            }
            let _ = set_autostart(next.auto_start);
            ctx_c.apply_current_theme();
            on_settings_saved();
        }
    };

    dialog.connect_closed(move |_| {
        save_and_apply();
    });

    dialog.present(Some(parent));
}
