use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{Adjustment, Button, FileDialog, PasswordEntry, StringList, Switch};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::backup::{export_replacements, import_replacements};
use clipcoffer_core::keyring::KeySource;
use clipcoffer_core::ocr::{
    detect_tesseract_version, download_language, language_state, list_installed_languages,
    local_language_size_bytes, remove_local_language, sync_system_tessdata, LangInstallState,
    OCR_LANGUAGES,
};
use clipcoffer_core::symbols::{
    download_symbol_language, is_symbol_lang_installed, remove_symbol_language,
    symbol_lang_size_bytes, SYMBOL_LANGUAGES,
};
use clipcoffer_core::{
    default_ignored_apps, AppSettings, AVAILABLE_SHELF_THEMES, AVAILABLE_THEMES,
};
use clipcoffer_platform::autostart::set_autostart;
use clipcoffer_platform::hotkeys::{
    ensure_all_windows_above_and_sticky, pin_window_on_top_by_title,
    prepare_x11_window_before_present,
};
use clipcoffer_platform::{
    detect_shortcut_conflict, is_valid_global_hotkey, list_system_shortcuts,
};

use crate::logging::{delete_all_logs, export_logs_zip};
use crate::state::AppContext;
use crate::theme::apply_css;

#[allow(deprecated)]
pub fn open_settings_dialog(
    parent: &adw::ApplicationWindow,
    ctx: AppContext,
    initial_page: Option<&str>,
    on_clear_shelves: Rc<dyn Fn()>,
    on_settings_saved: Rc<dyn Fn()>,
) {
    let settings = ctx.settings();

    let mut builder = adw::PreferencesWindow::builder()
        .title("ClipCoffer Settings")
        .default_width(600)
        .default_height(640)
        .search_enabled(false);
    if let Some(app) = parent.application() {
        builder = builder.application(&app);
    }
    let dialog = builder.build();

    // --- Page 1: General ---
    let general_page = adw::PreferencesPage::builder()
        .name("general")
        .title("General")
        .icon_name("preferences-system-symbolic")
        .build();

    let app_group = adw::PreferencesGroup::builder()
        .title("Application")
        .build();

    let autostart_row = adw::SwitchRow::builder()
        .title("Start on Login")
        .subtitle("Launch ClipCoffer automatically in the system tray")
        .active(settings.auto_start)
        .build();

    let tray_actions = ["Open Clipboard", "Open Drag-Drop Shelf"];
    let tray_model = StringList::new(&tray_actions);
    let tray_idx = if settings.tray_primary_action == "shelf" {
        1
    } else {
        0
    };
    let tray_action_row = adw::ComboRow::builder()
        .title("Tray Icon Left-Click Action")
        .model(&tray_model)
        .selected(tray_idx)
        .build();

    let logging_row = adw::SwitchRow::builder()
        .title("Enable Diagnostic Logging")
        .subtitle("Record privacy-safe app events, timings, and errors (max 2 × 5 MB files)")
        .active(settings.logging_enabled)
        .build();

    let download_logs_btn = Button::with_label("Download Logs");
    download_logs_btn.set_valign(gtk4::Align::Center);
    let delete_logs_btn = Button::with_label("Delete Logs");
    delete_logs_btn.add_css_class("destructive-action");
    delete_logs_btn.set_valign(gtk4::Align::Center);
    let download_logs_row = adw::ActionRow::builder()
        .title("Diagnostic Log Archive")
        .subtitle("Download or delete current and previous log files")
        .build();
    download_logs_row.add_suffix(&download_logs_btn);
    download_logs_row.add_suffix(&delete_logs_btn);

    app_group.add(&autostart_row);
    app_group.add(&tray_action_row);
    app_group.add(&logging_row);
    app_group.add(&download_logs_row);
    general_page.add(&app_group);

    let data_group = adw::PreferencesGroup::builder()
        .title("Data Management")
        .build();

    let clear_history_btn = Button::with_label("Clear");
    clear_history_btn.add_css_class("destructive-action");
    clear_history_btn.set_valign(gtk4::Align::Center);
    let clear_history_row = adw::ActionRow::builder()
        .title("Clear Unpinned Clipboard History")
        .subtitle("Removes all unpinned clipboard items while keeping pinned items")
        .build();
    clear_history_row.add_suffix(&clear_history_btn);
    data_group.add(&clear_history_row);

    let clear_shelves_btn = Button::with_label("Delete All");
    clear_shelves_btn.add_css_class("destructive-action");
    clear_shelves_btn.set_valign(gtk4::Align::Center);
    let clear_shelves_row = adw::ActionRow::builder()
        .title("Delete All Saved Shelves")
        .subtitle("Removes all saved drag-and-drop shelves from the hub")
        .build();
    clear_shelves_row.add_suffix(&clear_shelves_btn);
    data_group.add(&clear_shelves_row);

    general_page.add(&data_group);

    let vault_group = adw::PreferencesGroup::builder()
        .title("Encryption &amp; Backups")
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
    let export_btn = Button::with_label("Export");
    export_btn.set_valign(gtk4::Align::Center);
    let export_row = adw::ActionRow::builder()
        .title("Export Encrypted Replacements")
        .subtitle("Save all shortcuts &amp; secrets to an encrypted JSON file")
        .build();
    export_row.add_suffix(&export_btn);
    vault_group.add(&export_row);

    // Import button
    let import_btn = Button::with_label("Import");
    import_btn.set_valign(gtk4::Align::Center);
    let import_row = adw::ActionRow::builder()
        .title("Import Encrypted Replacements")
        .subtitle("Restore from an encrypted ClipCoffer backup")
        .build();
    import_row.add_suffix(&import_btn);
    vault_group.add(&import_row);

    general_page.add(&vault_group);
    dialog.add(&general_page);

    // --- Page 2: Clipboard ---
    let clipboard_page = adw::PreferencesPage::builder()
        .name("clipboard")
        .title("Clipboard")
        .icon_name("edit-paste-symbolic")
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

    let auto_paste_row = adw::SwitchRow::builder()
        .title("Auto-Paste on Selection")
        .subtitle("Automatically paste selected items into the previous window")
        .active(settings.auto_paste)
        .build();

    let plain_text_row = adw::SwitchRow::builder()
        .title("Always Paste as Plain Text")
        .subtitle("Strip HTML formatting and paste unformatted plain text")
        .active(settings.paste_as_plain_text)
        .build();

    let shortcut_expander_row = adw::SwitchRow::builder()
        .title("Auto-Expand Shortcuts on Space")
        .subtitle("Automatically replace a typed single-word shortcut with its text when pressing Space")
        .active(settings.shortcut_expander_enabled)
        .build();

    let capture_images_row = adw::SwitchRow::builder()
        .title("Capture Images")
        .subtitle("Save copied images and screenshots to clipboard history")
        .active(settings.capture_images)
        .build();

    let clipboard_auto_hide_row = adw::SwitchRow::builder()
        .title("Auto-Hide When Losing Focus")
        .subtitle("Automatically hide the clipboard manager when clicking outside")
        .active(settings.clipboard_auto_hide)
        .build();

    let hotkey_row = adw::EntryRow::builder()
        .title("Main Global Hotkey")
        .text(&settings.hotkey)
        .build();

    behavior_group.add(&max_history_row);
    behavior_group.add(&auto_paste_row);
    behavior_group.add(&plain_text_row);
    behavior_group.add(&shortcut_expander_row);
    behavior_group.add(&capture_images_row);
    behavior_group.add(&clipboard_auto_hide_row);
    behavior_group.add(&hotkey_row);
    clipboard_page.add(&behavior_group);

    let appearance_group = adw::PreferencesGroup::builder()
        .title("Appearance &amp; Layout")
        .build();

    let center_window_row = adw::SwitchRow::builder()
        .title("Center Window on Open")
        .active(settings.center_window)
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

    let font_size_row = adw::SpinRow::builder()
        .title("Item Font Size")
        .subtitle("Text size in px (10 to 22)")
        .adjustment(&Adjustment::new(
            settings.clipboard_font_size as f64,
            10.0,
            22.0,
            1.0,
            2.0,
            0.0,
        ))
        .build();

    let image_size_row = adw::SpinRow::builder()
        .title("Image Preview Size")
        .subtitle("Thumbnail height in px (40 to 200)")
        .adjustment(&Adjustment::new(
            settings.clipboard_image_size as f64,
            40.0,
            200.0,
            8.0,
            16.0,
            0.0,
        ))
        .build();

    appearance_group.add(&center_window_row);
    appearance_group.add(&width_row);
    appearance_group.add(&height_row);
    appearance_group.add(&theme_row);
    appearance_group.add(&opacity_row);
    appearance_group.add(&font_size_row);
    appearance_group.add(&image_size_row);
    clipboard_page.add(&appearance_group);

    let clipboard_reset_group = adw::PreferencesGroup::new();
    let reset_clipboard_btn = Button::with_label("Reset to Defaults");
    reset_clipboard_btn.add_css_class("destructive-action");
    reset_clipboard_btn.set_valign(gtk4::Align::Center);
    let reset_clipboard_row = adw::ActionRow::builder()
        .title("Reset Clipboard Settings")
        .subtitle("Restore all Clipboard tab options to their default values")
        .build();
    reset_clipboard_row.add_suffix(&reset_clipboard_btn);
    clipboard_reset_group.add(&reset_clipboard_row);
    clipboard_page.add(&clipboard_reset_group);

    dialog.add(&clipboard_page);

    // --- Page 3: Shelf ---
    let shelf_page = adw::PreferencesPage::builder()
        .name("shelf")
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

    let shelf_shake_row = adw::SwitchRow::builder()
        .title("Shake to activate new shelf")
        .subtitle("Open a pop-up shelf when shaking the cursor while dragging files")
        .active(settings.shelf_shake_enabled)
        .build();

    let shake_sens_options = ["Low", "Medium", "High"];
    let shake_sens_model = StringList::new(&shake_sens_options);
    let shake_sens_idx = shake_sens_options
        .iter()
        .position(|&s| s == settings.shake_sensitivity)
        .unwrap_or(1) as u32;
    let shake_sens_row = adw::ComboRow::builder()
        .title("Shake Sensitivity")
        .model(&shake_sens_model)
        .selected(shake_sens_idx)
        .build();

    let drop_mode_options = ["Move", "Copy"];
    let drop_mode_model = StringList::new(&drop_mode_options);
    let drop_mode_row = adw::ComboRow::builder()
        .title("Default Drop Mode")
        .subtitle("Hold Shift while dropping to temporarily switch between Move and Copy")
        .model(&drop_mode_model)
        .selected(if settings.shelf_default_copy { 1 } else { 0 })
        .build();

    let shelf_auto_hide_row = adw::SwitchRow::builder()
        .title("Auto-Hide Parent Shelf on Focus Loss")
        .active(settings.shelf_auto_hide)
        .build();

    let shelf_auto_prune_row = adw::SwitchRow::builder()
        .title("Auto-Prune Missing Files")
        .subtitle("Automatically remove items from saved shelves if deleted on disk")
        .active(settings.shelf_auto_prune_missing)
        .build();

    let shelf_hotkey_row = adw::EntryRow::builder()
        .title("Shelf Hotkey")
        .text(&settings.shelf_hotkey)
        .build();

    shelf_group.add(&shelf_enabled_row);
    shelf_group.add(&shelf_shake_row);
    shelf_group.add(&shake_sens_row);
    shelf_group.add(&drop_mode_row);
    shelf_group.add(&shelf_auto_hide_row);
    shelf_group.add(&shelf_auto_prune_row);
    shelf_group.add(&shelf_hotkey_row);
    shelf_page.add(&shelf_group);

    let shelf_appearance_group = adw::PreferencesGroup::builder()
        .title("Appearance &amp; Defaults")
        .build();

    let shelf_theme_model = StringList::new(AVAILABLE_SHELF_THEMES);
    let current_shelf_theme_idx = AVAILABLE_SHELF_THEMES
        .iter()
        .position(|&t| t == settings.shelf_theme)
        .unwrap_or(0) as u32;
    let shelf_theme_row = adw::ComboRow::builder()
        .title("Shelf Theme")
        .subtitle("Applies to the parent Drag-Drop Shelf window")
        .model(&shelf_theme_model)
        .selected(current_shelf_theme_idx)
        .build();

    let shelf_opacity_row = adw::SpinRow::builder()
        .title("Shelf Opacity")
        .subtitle("0.50 to 1.00")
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

    let shelf_layout_options = ["Grid", "List"];
    let shelf_layout_model = StringList::new(&shelf_layout_options);
    let shelf_layout_row = adw::ComboRow::builder()
        .title("Default Card Layout")
        .model(&shelf_layout_model)
        .selected(if settings.shelf_default_layout == "List" {
            1
        } else {
            0
        })
        .build();

    let shelf_color_options = [
        "Slate (Default)",
        "Rose",
        "Crimson",
        "Rust",
        "Amber",
        "Emerald",
        "Teal",
        "Jade",
        "Cobalt",
        "Indigo",
        "Plum",
        "Bronze",
    ];
    let shelf_color_model = StringList::new(&shelf_color_options);
    let shelf_color_row = adw::ComboRow::builder()
        .title("Default Card Color")
        .model(&shelf_color_model)
        .selected((settings.shelf_default_color.min(11)) as u32)
        .build();

    shelf_appearance_group.add(&shelf_theme_row);
    shelf_appearance_group.add(&shelf_opacity_row);
    shelf_appearance_group.add(&shelf_layout_row);
    shelf_appearance_group.add(&shelf_color_row);
    shelf_page.add(&shelf_appearance_group);

    let shelf_reset_group = adw::PreferencesGroup::new();
    let reset_shelf_btn = Button::with_label("Reset to Defaults");
    reset_shelf_btn.add_css_class("destructive-action");
    reset_shelf_btn.set_valign(gtk4::Align::Center);
    let reset_shelf_row = adw::ActionRow::builder()
        .title("Reset Shelf Settings")
        .subtitle("Restore all Drag-Drop Shelf tab options to their default values")
        .build();
    reset_shelf_row.add_suffix(&reset_shelf_btn);
    shelf_reset_group.add(&reset_shelf_row);
    shelf_page.add(&shelf_reset_group);

    dialog.add(&shelf_page);

    // --- Page 4: Tools & Privacy ---
    let tools_page = adw::PreferencesPage::builder()
        .name("tools")
        .title("Tools & Privacy")
        .icon_name("security-high-symbolic")
        .build();

    let shortcuts_group = adw::PreferencesGroup::builder()
        .title("Global Tool Shortcuts &amp; Behavior")
        .description("Customize global shortcuts for Live OCR, Color Picker, Emoji/Math Symbols, and Text Expander")
        .build();

    let ocr_hotkey_row = adw::EntryRow::builder()
        .title("Live Screen OCR Hotkey")
        .text(&settings.ocr_hotkey)
        .build();

    let color_hotkey_row = adw::EntryRow::builder()
        .title("Screen Color Picker Hotkey")
        .text(&settings.color_picker_hotkey)
        .build();

    let color_fmt_model = StringList::new(&["HEX (#RRGGBB)", "RGB (rgb(r, g, b))", "HSL (hsl(h, s%, l%))"]);
    let color_fmt_idx = match settings.color_picker_format.as_str() {
        "rgb" => 1,
        "hsl" => 2,
        _ => 0,
    };
    let color_fmt_row = adw::ComboRow::builder()
        .title("Color Picker Default Format")
        .model(&color_fmt_model)
        .selected(color_fmt_idx)
        .build();

    let symbols_hotkey_row = adw::EntryRow::builder()
        .title("Emoji &amp; Math Symbols Hotkey")
        .text(&settings.symbols_hotkey)
        .build();

    let trigger_model = StringList::new(&["Space", "Tab", "Enter", "Immediate (No Trigger Key)"]);
    let trigger_idx = match settings.expander_trigger.as_str() {
        "tab" => 1,
        "enter" => 2,
        "immediate" => 3,
        _ => 0,
    };
    let expander_trigger_row = adw::ComboRow::builder()
        .title("Text Expander Trigger Key")
        .subtitle("Supports dynamic placeholders: {date}, {time}, {clipboard}, {uuid}, {cursor}")
        .model(&trigger_model)
        .selected(trigger_idx)
        .build();

    let conflict_status_row = adw::ActionRow::builder()
        .title("Shortcut Status")
        .subtitle("No conflicts detected with ClipCoffer or system shortcuts")
        .build();
    conflict_status_row.set_visible(false);

    shortcuts_group.add(&ocr_hotkey_row);
    shortcuts_group.add(&color_hotkey_row);
    shortcuts_group.add(&color_fmt_row);
    shortcuts_group.add(&symbols_hotkey_row);
    shortcuts_group.add(&expander_trigger_row);
    shortcuts_group.add(&conflict_status_row);
    tools_page.add(&shortcuts_group);

    let privacy_group = adw::PreferencesGroup::builder()
        .title("Privacy &amp; App Exclusion (100% Local)")
        .description("Password managers and private windows are excluded from clipboard history automatically")
        .build();

    let ignore_incognito_row = adw::SwitchRow::builder()
        .title("Ignore Private / Incognito Browser Windows")
        .subtitle("Skip clipboard capture when active window title indicates Incognito or Private Browsing")
        .active(settings.ignore_incognito_windows)
        .build();

    let ignored_apps_row = adw::EntryRow::builder()
        .title("Ignored App Classes (comma-separated)")
        .text(&settings.ignored_apps.join(", "))
        .build();

    let reset_ignored_btn = Button::with_label("Reset Defaults");
    reset_ignored_btn.set_valign(gtk4::Align::Center);
    {
        let row_c = ignored_apps_row.clone();
        reset_ignored_btn.connect_clicked(move |_| {
            row_c.set_text(&default_ignored_apps().join(", "));
        });
    }
    ignored_apps_row.add_suffix(&reset_ignored_btn);

    privacy_group.add(&ignore_incognito_row);
    privacy_group.add(&ignored_apps_row);
    tools_page.add(&privacy_group);

    let integ_group = adw::PreferencesGroup::builder()
        .title("Shelf Persistence &amp; File Manager Integration")
        .build();

    let persist_shelf_row = adw::SwitchRow::builder()
        .title("Persist Shelves Across Restarts")
        .subtitle("Save shelf cards locally in SQLite so staged files reload after reboot")
        .active(settings.persist_shelf)
        .build();

    let install_fm_btn = Button::with_label("Install Action");
    install_fm_btn.set_valign(gtk4::Align::Center);
    let fm_row = adw::ActionRow::builder()
        .title("File Manager 'Send to ClipCoffer Shelf'")
        .subtitle("Adds a right-click script/action for Nautilus, Nemo, and Dolphin (user-local, no root)")
        .build();
    fm_row.add_suffix(&install_fm_btn);
    {
        let dlg_c = dialog.clone();
        install_fm_btn.connect_clicked(move |_| match install_file_manager_actions() {
            Ok(count) => dlg_c.add_toast(adw::Toast::new(&format!(
                "Installed {count} file manager integration action(s)"
            ))),
            Err(err) => dlg_c.add_toast(adw::Toast::new(&format!("Install failed: {err}"))),
        });
    }

    integ_group.add(&persist_shelf_row);
    integ_group.add(&fm_row);
    tools_page.add(&integ_group);
    dialog.add(&tools_page);

    // --- Page 5: OCR & Languages ---
    let _ = sync_system_tessdata();
    let ocr_page = adw::PreferencesPage::builder()
        .name("ocr")
        .title("OCR & Languages")
        .icon_name("accessories-dictionary-symbolic")
        .build();

    let ocr_status_group = adw::PreferencesGroup::builder()
        .title("Local OCR Engine (Tesseract)")
        .description(
            detect_tesseract_version()
                .map(|v| format!("Detected: {v} — 100% local offline recognition"))
                .unwrap_or_else(|| {
                    "Tesseract not found. Install via `sudo apt install tesseract-ocr`, `sudo dnf install tesseract`, or `sudo pacman -S tesseract`.".into()
                }),
        )
        .build();

    let all_lang_labels: Vec<String> = OCR_LANGUAGES
        .iter()
        .map(|l| format!("{} — {} ({})", l.name, l.native_name, l.code))
        .collect();
    let all_lang_refs: Vec<&str> = all_lang_labels.iter().map(|s| s.as_str()).collect();
    let default_lang_model = StringList::new(&all_lang_refs);
    let def_lang_idx = OCR_LANGUAGES
        .iter()
        .position(|l| l.code == settings.ocr_default_lang)
        .unwrap_or(0) as u32;
    let ocr_default_lang_row = adw::ComboRow::builder()
        .title("Default OCR Language")
        .subtitle("Used when no custom multi-language set is enabled (English by default)")
        .model(&default_lang_model)
        .selected(def_lang_idx)
        .build();
    ocr_status_group.add(&ocr_default_lang_row);
    ocr_page.add(&ocr_status_group);

    let active_ocr_langs: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(
        settings.ocr_active_langs.iter().cloned().collect(),
    ));

    let langs_group = adw::PreferencesGroup::builder()
        .title("OCR Language Packs")
        .description("Download languages on demand from tessdata_fast (no root) and toggle which ones are active for OCR")
        .build();

    for lang in OCR_LANGUAGES {
        let state = language_state(lang.code);
        let subtitle_str = match state {
            LangInstallState::SystemSymlink => "Installed (System)".to_string(),
            LangInstallState::LocalDownloaded => {
                if let Some(bytes) = local_language_size_bytes(lang.code) {
                    format!(
                        "Installed (Downloaded · {:.1} MB)",
                        bytes as f64 / (1024.0 * 1024.0)
                    )
                } else {
                    "Installed (Downloaded)".to_string()
                }
            }
            LangInstallState::NotInstalled => "Not downloaded".to_string(),
        };
        let row = adw::ActionRow::builder()
            .title(format!("{} — {} ({})", lang.name, lang.native_name, lang.code))
            .subtitle(&subtitle_str)
            .build();

        let active_sw = Switch::new();
        active_sw.set_valign(gtk4::Align::Center);
        active_sw.set_tooltip_text(Some("Include this language in active OCR recognition"));
        active_sw.set_active(active_ocr_langs.borrow().contains(lang.code));
        active_sw.set_sensitive(state != LangInstallState::NotInstalled);

        {
            let set_c = active_ocr_langs.clone();
            let code = lang.code.to_string();
            active_sw.connect_state_set(move |_, enabled| {
                let mut guard = set_c.borrow_mut();
                if enabled {
                    guard.insert(code.clone());
                } else {
                    guard.remove(&code);
                }
                glib::Propagation::Proceed
            });
        }

        let action_btn = match state {
            LangInstallState::NotInstalled => {
                let b = Button::with_label("Download");
                b.set_tooltip_text(Some("Download this OCR language pack"));
                b
            }
            LangInstallState::LocalDownloaded => {
                let b = Button::with_label("Delete");
                b.add_css_class("destructive-action");
                b.set_tooltip_text(Some("Delete this downloaded OCR language pack from disk"));
                b
            }
            LangInstallState::SystemSymlink => {
                let b = Button::with_label("System");
                b.set_sensitive(false);
                b.set_tooltip_text(Some("Installed via system package manager"));
                b
            }
        };
        action_btn.set_valign(gtk4::Align::Center);

        {
            let code = lang.code.to_string();
            let row_c = row.clone();
            let sw_c = active_sw.clone();
            let btn_c = action_btn.clone();
            let dlg_c = dialog.clone();
            let set_c = active_ocr_langs.clone();
            let ctx_c = ctx.clone();
            action_btn.connect_clicked(move |_| {
                let current_state = language_state(&code);
                if current_state == LangInstallState::LocalDownloaded {
                    if let Err(err) = remove_local_language(&code) {
                        dlg_c.add_toast(adw::Toast::new(&format!("Delete failed: {err}")));
                    } else {
                        set_c.borrow_mut().remove(&code);
                        if let Ok(db) = ctx_c.db.lock() {
                            if let Ok(mut s) = db.get_settings() {
                                s.ocr_active_langs.retain(|l| l != &code);
                                let _ = db.update_settings(&s);
                            }
                        }
                        row_c.set_subtitle("Not downloaded");
                        sw_c.set_active(false);
                        sw_c.set_sensitive(false);
                        btn_c.set_label("Download");
                        btn_c.remove_css_class("destructive-action");
                        btn_c.set_tooltip_text(Some("Download this OCR language pack"));
                        dlg_c.add_toast(adw::Toast::new(&format!(
                            "Deleted '{code}' OCR language pack"
                        )));
                    }
                    return;
                }

                btn_c.set_sensitive(false);
                btn_c.set_label("Downloading…");
                row_c.set_subtitle("Downloading from tessdata_fast…");

                let code_bg = code.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let res = download_language(&code_bg);
                    let _ = tx.send(res);
                });

                let row_u = row_c.clone();
                let sw_u = sw_c.clone();
                let btn_u = btn_c.clone();
                let dlg_u = dlg_c.clone();
                let code_u = code.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
                    match rx.try_recv() {
                        Ok(Ok(_)) => {
                            let sub = if let Some(bytes) = local_language_size_bytes(&code_u) {
                                format!(
                                    "Installed (Downloaded · {:.1} MB)",
                                    bytes as f64 / (1024.0 * 1024.0)
                                )
                            } else {
                                "Installed (Downloaded)".to_string()
                            };
                            row_u.set_subtitle(&sub);
                            sw_u.set_sensitive(true);
                            btn_u.set_label("Delete");
                            btn_u.add_css_class("destructive-action");
                            btn_u.set_tooltip_text(Some(
                                "Delete this downloaded OCR language pack from disk",
                            ));
                            btn_u.set_sensitive(true);
                            dlg_u.add_toast(adw::Toast::new(&format!(
                                "Downloaded OCR language '{code_u}'"
                            )));
                            glib::ControlFlow::Break
                        }
                        Ok(Err(err)) => {
                            row_u.set_subtitle("Download failed");
                            btn_u.set_label("Download");
                            btn_u.set_sensitive(true);
                            dlg_u.add_toast(adw::Toast::new(&format!("{err}")));
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                    }
                });
            });
        }

        row.add_suffix(&active_sw);
        row.add_suffix(&action_btn);
        langs_group.add(&row);
    }

    let _ = list_installed_languages();
    ocr_page.add(&langs_group);

    // --- Symbols & Emoji Multi-Language Search Packs (Unicode CLDR) ---
    let sym_langs_group = adw::PreferencesGroup::builder()
        .title("Symbols & Emoji Search Languages")
        .description("English is built-in. Download additional Unicode CLDR language packs (~50 KB each) to search emojis, flags, and symbols in other languages.")
        .build();

    for lang in SYMBOL_LANGUAGES {
        let installed = is_symbol_lang_installed(lang.code);
        let subtitle_str = if lang.builtin {
            "Built-in (always active)".to_string()
        } else if installed {
            if let Some(bytes) = symbol_lang_size_bytes(lang.code) {
                format!("Installed ({:.0} KB)", (bytes as f64 / 1024.0).max(1.0))
            } else {
                "Installed".to_string()
            }
        } else {
            "Not downloaded".to_string()
        };

        let row = adw::ActionRow::builder()
            .title(format!("{} — {} ({})", lang.name, lang.native_name, lang.code))
            .subtitle(&subtitle_str)
            .build();

        let action_btn = if lang.builtin {
            let b = Button::with_label("Built-in");
            b.set_sensitive(false);
            b
        } else if installed {
            let b = Button::with_label("Delete");
            b.add_css_class("destructive-action");
            b.set_tooltip_text(Some("Delete this downloaded CLDR search language pack"));
            b
        } else {
            let b = Button::with_label("Download");
            b.set_tooltip_text(Some("Download official Unicode CLDR search keywords for this language"));
            b
        };
        action_btn.set_valign(gtk4::Align::Center);

        if !lang.builtin {
            let code = lang.code.to_string();
            let row_c = row.clone();
            let btn_c = action_btn.clone();
            let dlg_c = dialog.clone();
            action_btn.connect_clicked(move |_| {
                if is_symbol_lang_installed(&code) {
                    if let Err(err) = remove_symbol_language(&code) {
                        dlg_c.add_toast(adw::Toast::new(&format!("Delete failed: {err}")));
                    } else {
                        row_c.set_subtitle("Not downloaded");
                        btn_c.set_label("Download");
                        btn_c.remove_css_class("destructive-action");
                        btn_c.set_tooltip_text(Some(
                            "Download official Unicode CLDR search keywords for this language",
                        ));
                        dlg_c.add_toast(adw::Toast::new(&format!(
                            "Deleted '{code}' symbol search language pack"
                        )));
                    }
                    return;
                }

                btn_c.set_sensitive(false);
                btn_c.set_label("Downloading…");
                row_c.set_subtitle("Downloading from Unicode CLDR…");

                let code_bg = code.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let res = download_symbol_language(&code_bg);
                    let _ = tx.send(res);
                });

                let row_u = row_c.clone();
                let btn_u = btn_c.clone();
                let dlg_u = dlg_c.clone();
                let code_u = code.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
                    match rx.try_recv() {
                        Ok(Ok(_)) => {
                            let sub = if let Some(bytes) = symbol_lang_size_bytes(&code_u) {
                                format!("Installed ({:.0} KB)", (bytes as f64 / 1024.0).max(1.0))
                            } else {
                                "Installed".to_string()
                            };
                            row_u.set_subtitle(&sub);
                            btn_u.set_label("Delete");
                            btn_u.add_css_class("destructive-action");
                            btn_u.set_tooltip_text(Some(
                                "Delete this downloaded CLDR search language pack",
                            ));
                            btn_u.set_sensitive(true);
                            dlg_u.add_toast(adw::Toast::new(&format!(
                                "Downloaded '{code_u}' symbol search language pack"
                            )));
                            glib::ControlFlow::Break
                        }
                        Ok(Err(err)) => {
                            row_u.set_subtitle("Download failed");
                            btn_u.set_label("Download");
                            btn_u.set_sensitive(true);
                            dlg_u.add_toast(adw::Toast::new(&format!("{err}")));
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                    }
                });
            });
        }

        row.add_suffix(&action_btn);
        sym_langs_group.add(&row);
    }

    ocr_page.add(&sym_langs_group);
    dialog.add(&ocr_page);

    // --- Wire Backup Actions ---
    {
        let ctx_c = ctx.clone();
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
            fd.save(Some(&dialog_c), gio::Cancellable::NONE, move |res| {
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
            fd.open(Some(&dialog_c), gio::Cancellable::NONE, move |res| {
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

    // --- Live theme, opacity & font size preview ---
    let preview_theme = {
        let ctx_c = ctx.clone();
        let theme_row = theme_row.clone();
        let opacity_row = opacity_row.clone();
        let shelf_theme_row = shelf_theme_row.clone();
        let shelf_opacity_row = shelf_opacity_row.clone();
        let font_size_row = font_size_row.clone();
        move || {
            let main_t = AVAILABLE_THEMES
                .get(theme_row.selected() as usize)
                .copied()
                .unwrap_or("Default Dark");
            let main_o = opacity_row.value() as f32;
            let shelf_t = AVAILABLE_SHELF_THEMES
                .get(shelf_theme_row.selected() as usize)
                .copied()
                .unwrap_or("Default");
            let shelf_o = shelf_opacity_row.value() as f32;
            let font_sz = font_size_row.value() as i32;
            apply_css(&ctx_c.css_provider, main_t, main_o, shelf_t, shelf_o, font_sz);
        }
    };
    {
        let p = preview_theme.clone();
        theme_row.connect_selected_notify(move |_| p());
    }
    {
        let p = preview_theme.clone();
        opacity_row.connect_value_notify(move |_| p());
    }
    {
        let p = preview_theme.clone();
        shelf_theme_row.connect_selected_notify(move |_| p());
    }
    {
        let p = preview_theme.clone();
        shelf_opacity_row.connect_value_notify(move |_| p());
    }
    {
        let p = preview_theme.clone();
        font_size_row.connect_value_notify(move |_| p());
    }

    {
        let dialog_c = dialog.clone();
        download_logs_btn.connect_clicked(move |_| {
            let fd = FileDialog::builder()
                .title("Download Diagnostic Logs")
                .initial_name("clipcoffer_logs.zip")
                .build();
            let dialog_i = dialog_c.clone();
            fd.save(Some(&dialog_c), gio::Cancellable::NONE, move |res| {
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        match export_logs_zip(&path) {
                            Ok(0) => dialog_i.add_toast(adw::Toast::new("No log files to export yet")),
                            Ok(n) => dialog_i.add_toast(adw::Toast::new(&format!(
                                "Saved {n} log file(s) to ZIP"
                            ))),
                            Err(e) => dialog_i.add_toast(adw::Toast::new(&format!(
                                "Failed to export logs: {e}"
                            ))),
                        }
                    }
                }
            });
        });
    }

    {
        let dialog_c = dialog.clone();
        delete_logs_btn.connect_clicked(move |_| {
            let alert = adw::AlertDialog::builder()
                .heading("Delete Diagnostic Logs?")
                .body("This will permanently delete all saved diagnostic log files.")
                .build();
            alert.add_responses(&[("cancel", "Cancel"), ("delete", "Delete Logs")]);
            alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
            alert.set_default_response(Some("cancel"));
            let dialog_i = dialog_c.clone();
            alert.choose(&dialog_c, gio::Cancellable::NONE, move |resp| {
                if resp == "delete" {
                    match delete_all_logs() {
                        Ok(0) => dialog_i.add_toast(adw::Toast::new("No log files to delete")),
                        Ok(n) => dialog_i.add_toast(adw::Toast::new(&format!(
                            "Deleted {n} log file(s)"
                        ))),
                        Err(e) => dialog_i.add_toast(adw::Toast::new(&format!(
                            "Failed to delete logs: {e}"
                        ))),
                    }
                }
            });
        });
    }

    // --- Live Shortcut Conflict Detection (Internal + System/DE) ---
    {
        let sys_shortcuts = Rc::new(list_system_shortcuts());
        let rows: Vec<(&'static str, adw::EntryRow)> = vec![
            ("Main Global Hotkey", hotkey_row.clone()),
            ("Shelf Hotkey", shelf_hotkey_row.clone()),
            ("Live Screen OCR Hotkey", ocr_hotkey_row.clone()),
            ("Screen Color Picker Hotkey", color_hotkey_row.clone()),
            ("Emoji & Math Symbols Hotkey", symbols_hotkey_row.clone()),
        ];

        let check_conflicts: Rc<dyn Fn()> = {
            let rows_c = rows.clone();
            let sys_c = sys_shortcuts.clone();
            let status_r = conflict_status_row.clone();
            let dlg_c = dialog.clone();
            Rc::new(move || {
                let specs: Vec<(&str, String)> = rows_c
                    .iter()
                    .map(|(lbl, r)| (*lbl, r.text().to_string()))
                    .collect();
                let refs: Vec<(&str, &str)> =
                    specs.iter().map(|(l, s)| (*l, s.as_str())).collect();

                let mut warnings = Vec::new();
                for (lbl, row) in &rows_c {
                    let txt = row.text().to_string();
                    if let Some(msg) = detect_shortcut_conflict(&txt, lbl, &refs, &sys_c) {
                        row.add_css_class("error");
                        warnings.push(format!("{lbl}: {msg}"));
                    } else {
                        row.remove_css_class("error");
                    }
                }
                if warnings.is_empty() {
                    status_r.set_visible(false);
                } else {
                    status_r.set_title("⚠ Shortcut Conflict Detected");
                    status_r.set_subtitle(&warnings.join("  •  "));
                    status_r.set_visible(true);
                    if let Some(first) = warnings.first() {
                        dlg_c.add_toast(adw::Toast::builder().title(first).timeout(3).build());
                    }
                }
            })
        };

        // Run initial check without spamming toast on open, then live-check on edit
        {
            let specs: Vec<(&str, String)> = rows
                .iter()
                .map(|(lbl, r)| (*lbl, r.text().to_string()))
                .collect();
            let refs: Vec<(&str, &str)> =
                specs.iter().map(|(l, s)| (*l, s.as_str())).collect();
            let mut warnings = Vec::new();
            for (lbl, row) in &rows {
                let txt = row.text().to_string();
                if let Some(msg) = detect_shortcut_conflict(&txt, lbl, &refs, &sys_shortcuts) {
                    row.add_css_class("error");
                    warnings.push(format!("{lbl}: {msg}"));
                } else {
                    row.remove_css_class("error");
                }
            }
            if !warnings.is_empty() {
                conflict_status_row.set_title("⚠ Shortcut Conflict Detected");
                conflict_status_row.set_subtitle(&warnings.join("  •  "));
                conflict_status_row.set_visible(true);
            }
        }

        for (_, row) in rows {
            let cc = check_conflicts.clone();
            row.connect_changed(move |_| cc());
        }
    }

    // --- Confirmation dialogs for Clear History, Clear Shelves, and Reset to Defaults ---
    {
        let ctx_c = ctx.clone();
        let dialog_c = dialog.clone();
        let on_saved = on_settings_saved.clone();
        clear_history_btn.connect_clicked(move |_| {
            let alert = adw::AlertDialog::builder()
                .heading("Clear Unpinned History?")
                .body("This will permanently remove all unpinned clipboard items. Pinned items will be kept.")
                .build();
            alert.add_responses(&[("cancel", "Cancel"), ("clear", "Clear History")]);
            alert.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
            alert.set_default_response(Some("cancel"));
            let ctx_i = ctx_c.clone();
            let dialog_i = dialog_c.clone();
            let on_saved_i = on_saved.clone();
            alert.choose(&dialog_c, gio::Cancellable::NONE, move |resp| {
                if resp == "clear" {
                    if let Ok(db) = ctx_i.db.lock() {
                        let _ = db.clear_unpinned_history();
                    }
                    dialog_i.add_toast(adw::Toast::new("Cleared unpinned clipboard history"));
                    on_saved_i();
                }
            });
        });
    }

    {
        let dialog_c = dialog.clone();
        let on_clear = on_clear_shelves.clone();
        clear_shelves_btn.connect_clicked(move |_| {
            let alert = adw::AlertDialog::builder()
                .heading("Delete All Saved Shelves?")
                .body("This will remove all saved drag-and-drop shelves from the hub.")
                .build();
            alert.add_responses(&[("cancel", "Cancel"), ("delete", "Delete All")]);
            alert.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
            alert.set_default_response(Some("cancel"));
            let dialog_i = dialog_c.clone();
            let on_clear_i = on_clear.clone();
            alert.choose(&dialog_c, gio::Cancellable::NONE, move |resp| {
                if resp == "delete" {
                    on_clear_i();
                    dialog_i.add_toast(adw::Toast::new("Deleted all saved shelves"));
                }
            });
        });
    }

    {
        let dialog_c = dialog.clone();
        let max_history_row = max_history_row.clone();
        let auto_paste_row = auto_paste_row.clone();
        let plain_text_row = plain_text_row.clone();
        let shortcut_expander_row = shortcut_expander_row.clone();
        let capture_images_row = capture_images_row.clone();
        let clipboard_auto_hide_row = clipboard_auto_hide_row.clone();
        let hotkey_row = hotkey_row.clone();
        let center_window_row = center_window_row.clone();
        let width_row = width_row.clone();
        let height_row = height_row.clone();
        let theme_row = theme_row.clone();
        let opacity_row = opacity_row.clone();
        let font_size_row = font_size_row.clone();
        let image_size_row = image_size_row.clone();
        let preview = preview_theme.clone();

        reset_clipboard_btn.connect_clicked(move |_| {
            let alert = adw::AlertDialog::builder()
                .heading("Reset Clipboard Settings?")
                .body("Are you sure you want to reset all Clipboard settings to their default values?")
                .build();
            alert.add_responses(&[("cancel", "Cancel"), ("reset", "Reset to Defaults")]);
            alert.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
            alert.set_default_response(Some("cancel"));

            let dialog_i = dialog_c.clone();
            let max_history_row = max_history_row.clone();
            let auto_paste_row = auto_paste_row.clone();
            let plain_text_row = plain_text_row.clone();
            let shortcut_expander_row = shortcut_expander_row.clone();
            let capture_images_row = capture_images_row.clone();
            let clipboard_auto_hide_row = clipboard_auto_hide_row.clone();
            let hotkey_row = hotkey_row.clone();
            let center_window_row = center_window_row.clone();
            let width_row = width_row.clone();
            let height_row = height_row.clone();
            let theme_row = theme_row.clone();
            let opacity_row = opacity_row.clone();
            let font_size_row = font_size_row.clone();
            let image_size_row = image_size_row.clone();
            let preview = preview.clone();

            alert.choose(&dialog_c, gio::Cancellable::NONE, move |resp| {
                if resp == "reset" {
                    let def = AppSettings::default();
                    max_history_row.set_value(def.max_history_size as f64);
                    auto_paste_row.set_active(def.auto_paste);
                    plain_text_row.set_active(def.paste_as_plain_text);
                    shortcut_expander_row.set_active(def.shortcut_expander_enabled);
                    capture_images_row.set_active(def.capture_images);
                    clipboard_auto_hide_row.set_active(def.clipboard_auto_hide);
                    hotkey_row.set_text(&def.hotkey);
                    center_window_row.set_active(def.center_window);
                    width_row.set_value(def.window_width as f64);
                    height_row.set_value(def.window_height as f64);
                    theme_row.set_selected(0);
                    opacity_row.set_value(def.window_opacity as f64);
                    font_size_row.set_value(def.clipboard_font_size as f64);
                    image_size_row.set_value(def.clipboard_image_size as f64);
                    preview();
                    dialog_i.add_toast(adw::Toast::new("Clipboard settings reset to defaults"));
                }
            });
        });
    }

    {
        let dialog_c = dialog.clone();
        let shelf_enabled_row = shelf_enabled_row.clone();
        let shelf_shake_row = shelf_shake_row.clone();
        let shake_sens_row = shake_sens_row.clone();
        let drop_mode_row = drop_mode_row.clone();
        let shelf_auto_hide_row = shelf_auto_hide_row.clone();
        let shelf_auto_prune_row = shelf_auto_prune_row.clone();
        let shelf_hotkey_row = shelf_hotkey_row.clone();
        let shelf_theme_row = shelf_theme_row.clone();
        let shelf_opacity_row = shelf_opacity_row.clone();
        let shelf_layout_row = shelf_layout_row.clone();
        let shelf_color_row = shelf_color_row.clone();
        let preview = preview_theme;

        reset_shelf_btn.connect_clicked(move |_| {
            let alert = adw::AlertDialog::builder()
                .heading("Reset Shelf Settings?")
                .body("Are you sure you want to reset all Drag-Drop Shelf settings to their default values?")
                .build();
            alert.add_responses(&[("cancel", "Cancel"), ("reset", "Reset to Defaults")]);
            alert.set_response_appearance("reset", adw::ResponseAppearance::Destructive);
            alert.set_default_response(Some("cancel"));

            let dialog_i = dialog_c.clone();
            let shelf_enabled_row = shelf_enabled_row.clone();
            let shelf_shake_row = shelf_shake_row.clone();
            let shake_sens_row = shake_sens_row.clone();
            let drop_mode_row = drop_mode_row.clone();
            let shelf_auto_hide_row = shelf_auto_hide_row.clone();
            let shelf_auto_prune_row = shelf_auto_prune_row.clone();
            let shelf_hotkey_row = shelf_hotkey_row.clone();
            let shelf_theme_row = shelf_theme_row.clone();
            let shelf_opacity_row = shelf_opacity_row.clone();
            let shelf_layout_row = shelf_layout_row.clone();
            let shelf_color_row = shelf_color_row.clone();
            let preview = preview.clone();

            alert.choose(&dialog_c, gio::Cancellable::NONE, move |resp| {
                if resp == "reset" {
                    let def = AppSettings::default();
                    shelf_enabled_row.set_active(def.shelf_enabled);
                    shelf_shake_row.set_active(def.shelf_shake_enabled);
                    shake_sens_row.set_selected(1); // Medium
                    drop_mode_row.set_selected(if def.shelf_default_copy { 1 } else { 0 });
                    shelf_auto_hide_row.set_active(def.shelf_auto_hide);
                    shelf_auto_prune_row.set_active(def.shelf_auto_prune_missing);
                    shelf_hotkey_row.set_text(&def.shelf_hotkey);
                    shelf_theme_row.set_selected(0); // Default
                    shelf_opacity_row.set_value(def.shelf_opacity as f64);
                    shelf_layout_row.set_selected(0); // Grid
                    shelf_color_row.set_selected(def.shelf_default_color as u32);
                    preview();
                    dialog_i.add_toast(adw::Toast::new("Shelf settings reset to defaults"));
                }
            });
        });
    }

    // --- Persist settings automatically when window closes ---
    let save_and_apply = {
        let ctx_c = ctx.clone();
        let max_history_row = max_history_row.clone();
        let autostart_row = autostart_row.clone();
        let tray_action_row = tray_action_row.clone();
        let logging_row = logging_row.clone();
        let auto_paste_row = auto_paste_row.clone();
        let plain_text_row = plain_text_row.clone();
        let shortcut_expander_row = shortcut_expander_row.clone();
        let capture_images_row = capture_images_row.clone();
        let clipboard_auto_hide_row = clipboard_auto_hide_row.clone();
        let hotkey_row = hotkey_row.clone();
        let center_window_row = center_window_row.clone();
        let width_row = width_row.clone();
        let height_row = height_row.clone();
        let theme_row = theme_row.clone();
        let opacity_row = opacity_row.clone();
        let font_size_row = font_size_row.clone();
        let image_size_row = image_size_row.clone();
        let shelf_enabled_row = shelf_enabled_row.clone();
        let shelf_shake_row = shelf_shake_row.clone();
        let shake_sens_row = shake_sens_row.clone();
        let drop_mode_row = drop_mode_row.clone();
        let shelf_auto_hide_row = shelf_auto_hide_row.clone();
        let shelf_auto_prune_row = shelf_auto_prune_row.clone();
        let shelf_hotkey_row = shelf_hotkey_row.clone();
        let shelf_theme_row = shelf_theme_row.clone();
        let shelf_opacity_row = shelf_opacity_row.clone();
        let shelf_layout_row = shelf_layout_row.clone();
        let shelf_color_row = shelf_color_row.clone();
        let ocr_hotkey_row = ocr_hotkey_row.clone();
        let color_hotkey_row = color_hotkey_row.clone();
        let color_fmt_row = color_fmt_row.clone();
        let symbols_hotkey_row = symbols_hotkey_row.clone();
        let expander_trigger_row = expander_trigger_row.clone();
        let ignore_incognito_row = ignore_incognito_row.clone();
        let ignored_apps_row = ignored_apps_row.clone();
        let persist_shelf_row = persist_shelf_row.clone();
        let ocr_default_lang_row = ocr_default_lang_row.clone();
        let active_ocr_langs = active_ocr_langs.clone();

        move || {
            let mut next = ctx_c.settings();
            next.max_history_size = max_history_row.value() as i32;
            next.auto_start = autostart_row.is_active();
            next.tray_primary_action = if tray_action_row.selected() == 1 {
                "shelf".to_string()
            } else {
                "clipboard".to_string()
            };
            next.logging_enabled = logging_row.is_active();
            next.auto_paste = auto_paste_row.is_active();
            next.paste_as_plain_text = plain_text_row.is_active();
            next.shortcut_expander_enabled = shortcut_expander_row.is_active();
            next.capture_images = capture_images_row.is_active();
            next.clipboard_auto_hide = clipboard_auto_hide_row.is_active();
            let main_hk_raw = hotkey_row.text().trim().to_string();
            if is_valid_global_hotkey(&main_hk_raw) {
                next.hotkey = main_hk_raw;
            } else if !is_valid_global_hotkey(&next.hotkey) {
                tracing::warn!(
                    "Invalid main hotkey '{main_hk_raw}'; restoring default {}",
                    AppSettings::default().hotkey
                );
                next.hotkey = AppSettings::default().hotkey;
            } else {
                tracing::warn!(
                    "Ignoring invalid main hotkey '{main_hk_raw}'; keeping '{}'",
                    next.hotkey
                );
            }
            next.center_window = center_window_row.is_active();
            next.window_width = width_row.value() as i32;
            next.window_height = height_row.value() as i32;
            next.theme = AVAILABLE_THEMES
                .get(theme_row.selected() as usize)
                .copied()
                .unwrap_or("Default Dark")
                .to_string();
            next.window_opacity = opacity_row.value() as f32;
            next.clipboard_font_size = font_size_row.value() as i32;
            next.clipboard_image_size = image_size_row.value() as i32;
            next.shelf_enabled = shelf_enabled_row.is_active();
            next.shelf_shake_enabled = shelf_shake_row.is_active();
            next.shake_sensitivity = match shake_sens_row.selected() {
                0 => "Low".to_string(),
                2 => "High".to_string(),
                _ => "Medium".to_string(),
            };
            next.shelf_default_copy = drop_mode_row.selected() == 1;
            next.shelf_auto_hide = shelf_auto_hide_row.is_active();
            next.shelf_auto_prune_missing = shelf_auto_prune_row.is_active();
            let shelf_hk_raw = shelf_hotkey_row.text().trim().to_string();
            if shelf_hk_raw.is_empty() || is_valid_global_hotkey(&shelf_hk_raw) {
                next.shelf_hotkey = shelf_hk_raw;
            } else {
                tracing::warn!(
                    "Ignoring invalid shelf hotkey '{shelf_hk_raw}'; keeping '{}'",
                    next.shelf_hotkey
                );
            }
            next.shelf_theme = AVAILABLE_SHELF_THEMES
                .get(shelf_theme_row.selected() as usize)
                .copied()
                .unwrap_or("Default")
                .to_string();
            next.shelf_opacity = shelf_opacity_row.value() as f32;
            next.shelf_default_layout = if shelf_layout_row.selected() == 1 {
                "List".to_string()
            } else {
                "Grid".to_string()
            };
            next.shelf_default_color = shelf_color_row.selected() as usize;
            let ocr_hk_raw = ocr_hotkey_row.text().trim().to_string();
            if ocr_hk_raw.is_empty() || is_valid_global_hotkey(&ocr_hk_raw) {
                next.ocr_hotkey = ocr_hk_raw;
            } else {
                tracing::warn!(
                    "Ignoring invalid OCR hotkey '{ocr_hk_raw}'; keeping '{}'",
                    next.ocr_hotkey
                );
            }
            let color_hk_raw = color_hotkey_row.text().trim().to_string();
            if color_hk_raw.is_empty() || is_valid_global_hotkey(&color_hk_raw) {
                next.color_picker_hotkey = color_hk_raw;
            } else {
                tracing::warn!(
                    "Ignoring invalid color picker hotkey '{color_hk_raw}'; keeping '{}'",
                    next.color_picker_hotkey
                );
            }
            next.color_picker_format = match color_fmt_row.selected() {
                1 => "rgb".to_string(),
                2 => "hsl".to_string(),
                _ => "hex".to_string(),
            };
            let symbols_hk_raw = symbols_hotkey_row.text().trim().to_string();
            if symbols_hk_raw.is_empty() || is_valid_global_hotkey(&symbols_hk_raw) {
                next.symbols_hotkey = symbols_hk_raw;
            } else {
                tracing::warn!(
                    "Ignoring invalid symbols hotkey '{symbols_hk_raw}'; keeping '{}'",
                    next.symbols_hotkey
                );
            }
            next.expander_trigger = match expander_trigger_row.selected() {
                1 => "tab".to_string(),
                2 => "enter".to_string(),
                3 => "immediate".to_string(),
                _ => "space".to_string(),
            };
            next.ignore_incognito_windows = ignore_incognito_row.is_active();
            next.ignored_apps = ignored_apps_row
                .text()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            next.persist_shelf = persist_shelf_row.is_active();
            next.ocr_default_lang = OCR_LANGUAGES
                .get(ocr_default_lang_row.selected() as usize)
                .map(|l| l.code.to_string())
                .unwrap_or_else(|| "eng".to_string());
            let mut active_list: Vec<String> =
                active_ocr_langs.borrow().iter().cloned().collect();
            active_list.sort();
            if active_list.is_empty() {
                active_list.push(next.ocr_default_lang.clone());
            }
            next.ocr_active_langs = active_list;

            // Live-update runtime privacy filter and expander trigger
            ctx_c
                .filter_config
                .update(next.ignored_apps.clone(), next.ignore_incognito_windows);
            if let Ok(mut guard) = ctx_c.expander_trigger.write() {
                *guard = next.expander_trigger.clone();
            }

            if let Ok(db) = ctx_c.db.lock() {
                let _ = db.update_settings(&next);
                let _ = db.cleanup_old_items(next.max_history_size);
            }
            let _ = set_autostart(next.auto_start);
            ctx_c.apply_current_theme();
            on_settings_saved();
        }
    };

    if let Some(page) = initial_page {
        dialog.set_visible_page_name(page);
    }

    dialog.connect_close_request(move |_| {
        save_and_apply();
        gtk4::glib::Propagation::Proceed
    });

    gtk4::prelude::WidgetExt::realize(&dialog);
    if let Some(display) = gtk4::gdk::Display::default() {
        display.sync();
    }
    let x11_ts = prepare_x11_window_before_present(
        ctx.session,
        "ClipCoffer Settings",
        false,
        (600, 640),
        &[],
    );
    if let Some(ts) = x11_ts {
        dialog.present_with_time(ts);
    } else {
        dialog.present();
    }
    pin_window_on_top_by_title(ctx.session, "ClipCoffer Settings");
    ensure_all_windows_above_and_sticky(ctx.session);
}

/// Installs user-local file manager integration scripts/actions (Nautilus, Nemo, Dolphin)
/// so users can right-click any file/folder -> "Send to ClipCoffer Shelf" without root.
fn install_file_manager_actions() -> std::io::Result<usize> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    let home_path = std::path::PathBuf::from(&home);
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "clipcoffer".to_string());

    let mut installed = 0usize;

    // 1. Nautilus & Nemo scripts
    for rel in [
        ".local/share/nautilus/scripts",
        ".local/share/nemo/scripts",
    ] {
        let dir = home_path.join(rel);
        if std::fs::create_dir_all(&dir).is_ok() {
            let script = dir.join("Send to ClipCoffer Shelf");
            let body = format!(
                "#!/bin/sh\nexec \"{exe}\" --shelf-add \"$@\"\n"
            );
            if std::fs::write(&script, body).is_ok() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755));
                }
                installed += 1;
            }
        }
    }

    // 2. KDE Dolphin service menu
    let dolphin_dir = home_path.join(".local/share/kio/servicemenus");
    if std::fs::create_dir_all(&dolphin_dir).is_ok() {
        let desktop = dolphin_dir.join("clipcoffer-shelf.desktop");
        let body = format!(
            "[Desktop Entry]\nType=Service\nMimeType=all/all;\nActions=SendToShelf\n\n[Desktop Action SendToShelf]\nName=Send to ClipCoffer Shelf\nIcon=folder-drag-accept-symbolic\nExec=\"{exe}\" --shelf-add %F\n"
        );
        if std::fs::write(&desktop, body).is_ok() {
            installed += 1;
        }
    }

    tracing::info!("Installed {installed} file manager 'Send to ClipCoffer Shelf' action(s)");
    Ok(installed)
}
