mod logging;
mod state;
mod theme;
mod ui;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use gtk4::gdk;
use gtk4::gio::ApplicationFlags;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;

use clipcoffer_core::keyring::load_or_create_master_key;
use clipcoffer_core::template::expand_template;
use clipcoffer_core::{app_data_dir, ClipboardItemType, Database, APP_ID};
use clipcoffer_platform::autostart::set_autostart;
use clipcoffer_platform::clipboard::spawn_clipboard_monitor;
use clipcoffer_platform::expander::spawn_shortcut_expander;
use clipcoffer_platform::hotkeys::register_hotkeys;
use clipcoffer_platform::paste::replace_typed_shortcut;
use clipcoffer_platform::shake::spawn_drag_shake_detector;
use clipcoffer_platform::tray::spawn_tray;
use clipcoffer_platform::{
    ClipboardFilterConfig, HotkeyAction, HotkeyBindings, SelfWriteGuard, SessionType, TrayAction,
};

use crate::state::AppContext;
use crate::ui::color_picker::start_screen_color_picker;
use crate::ui::main_window::MainWindowController;
use crate::ui::ocr_overlay::start_live_screen_ocr;
use crate::ui::settings_dialog::open_settings_dialog;
use crate::ui::shelf_window::ShelfWindowController;

const TRAY_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/clipcoffer-64.png");

fn main() -> anyhow::Result<()> {
    // On X11, GTK 4.14's default NGL/GL renderer can hit Mesa DRI3 BadAlloc / GskGL width assertions
    // on transparent/drag surfaces. Use the stable Cairo renderer on X11 and hardware-accelerated
    // OpenGL (`gl`) on Wayland unless the user overrides `GSK_RENDERER`.
    if std::env::var_os("GSK_RENDERER").is_none() {
        if std::env::var_os("WAYLAND_DISPLAY").is_none() {
            std::env::set_var("GSK_RENDERER", "cairo");
        } else {
            std::env::set_var("GSK_RENDERER", "gl");
        }
    }

    let logging_enabled = Arc::new(AtomicBool::new(true));
    logging::init_logging(logging_enabled.clone());

    // adw::Application with HANDLES_COMMAND_LINE provides native D-Bus single-instance.
    // All heavy initialization (keyring, SQLite, hotkeys, clipboard monitor, tray) happens
    // strictly inside `connect_startup`, so secondary invocations (`--toggle`, `--toggle-shelf`)
    // forward their command over D-Bus and exit immediately without touching the DB or keyring.
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    let main_ctrl: Rc<RefCell<Option<MainWindowController>>> = Rc::new(RefCell::new(None));
    let shelf_ctrl: Rc<RefCell<Option<ShelfWindowController>>> = Rc::new(RefCell::new(None));
    let live_ocr_cb: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let pick_color_cb: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
    let hold_guard: Rc<RefCell<Option<gtk4::gio::ApplicationHoldGuard>>> =
        Rc::new(RefCell::new(None));

    // Startup runs ONLY in the primary instance (guaranteed single-instance by D-Bus)
    {
        let main_ctrl = main_ctrl.clone();
        let shelf_ctrl = shelf_ctrl.clone();
        let live_ocr_cb = live_ocr_cb.clone();
        let pick_color_cb = pick_color_cb.clone();
        let hold_guard = hold_guard.clone();
        let logging_enabled = logging_enabled.clone();

        app.connect_startup(move |app| {
            let startup_t0 = Instant::now();
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("failed to create init tokio runtime");

            let data_dir = app_data_dir();
            if let Err(e) = std::fs::create_dir_all(&data_dir) {
                tracing::error!("Failed to create app data directory: {e}");
                return;
            }
            let db_path = data_dir.join("clipboard.db");
            let fallback_key_path = data_dir.join("secret.key");

            let (master_key, key_source) = match rt.block_on(load_or_create_master_key(&fallback_key_path)) {
                Ok(pair) => pair,
                Err(e) => {
                    tracing::error!("Failed to initialize master key: {e}");
                    return;
                }
            };
            drop(rt);

            let database = match Database::open(&db_path, &master_key) {
                Ok(db) => db,
                Err(e) => {
                    tracing::error!("Failed to open database: {e}");
                    return;
                }
            };
            if let Ok(initial_settings) = database.get_settings() {
                logging_enabled.store(initial_settings.logging_enabled, Ordering::Relaxed);
                let _ = set_autostart(initial_settings.auto_start);
            }

            let db = Arc::new(Mutex::new(database));
            let session = SessionType::detect();
            tracing::info!(
                version = env!("CARGO_PKG_VERSION"),
                session = session.as_str(),
                "Starting ClipCoffer"
            );

            // Keep resident process alive even when all windows are hidden in the tray
            *hold_guard.borrow_mut() = Some(app.hold());

            // Follow system color scheme when "Follow System" is chosen, otherwise prefer dark
            let initial_settings_snapshot = db
                .lock()
                .ok()
                .and_then(|d| d.get_settings().ok())
                .unwrap_or_default();
            if initial_settings_snapshot.theme == "Clean Light" {
                adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceLight);
            } else if initial_settings_snapshot.theme == "Follow System" {
                adw::StyleManager::default().set_color_scheme(adw::ColorScheme::Default);
            } else {
                adw::StyleManager::default().set_color_scheme(adw::ColorScheme::PreferDark);
            }

            let css_provider = theme::install_css_provider();
            let write_guard = SelfWriteGuard::default();
            let filter_config = ClipboardFilterConfig::new(
                initial_settings_snapshot.ignored_apps.clone(),
                initial_settings_snapshot.ignore_incognito_windows,
            );
            let expander_trigger =
                Arc::new(RwLock::new(initial_settings_snapshot.expander_trigger.clone()));

            let ctx = AppContext {
                db: db.clone(),
                session,
                key_source,
                write_guard: write_guard.clone(),
                css_provider,
                hotkey_handle: Arc::new(Mutex::new(None)),
                filter_config: filter_config.clone(),
                expander_trigger: expander_trigger.clone(),
                active_collection_id: Arc::new(Mutex::new(None)),
            };
            ctx.apply_current_theme();

            // Re-apply CSS automatically when desktop light/dark mode changes
            {
                let ctx_theme = ctx.clone();
                adw::StyleManager::default().connect_dark_notify(move |_| {
                    ctx_theme.apply_current_theme();
                });
            }

            let on_live_ocr: Rc<dyn Fn()> = {
                let app_c = app.clone();
                let ctx_c = ctx.clone();
                let main_ref = main_ctrl.clone();
                let shelf_ref = shelf_ctrl.clone();
                Rc::new(move || {
                    let mut was_visible = false;
                    if let Some(m) = main_ref.borrow().as_ref() {
                        if m.window.is_visible() {
                            was_visible = true;
                            m.hide_window();
                        }
                    }
                    if let Some(s) = shelf_ref.borrow().as_ref() {
                        if s.is_any_visible() {
                            was_visible = true;
                            s.hide_all();
                        }
                    }
                    let app_d = app_c.clone();
                    let ctx_d = ctx_c.clone();
                    let main_after = main_ref.clone();
                    let delay_ms = if was_visible { 350 } else { 0 };
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(delay_ms),
                        move || {
                            start_live_screen_ocr(
                                &app_d,
                                ctx_d,
                                Rc::new(move |_| {
                                    if let Some(m) = main_after.borrow().as_ref() {
                                        m.refresh_history_in_background();
                                    }
                                }),
                            );
                        },
                    );
                })
            };
            *live_ocr_cb.borrow_mut() = Some(on_live_ocr.clone());

            let on_pick_color: Rc<dyn Fn()> = {
                let app_c = app.clone();
                let ctx_c = ctx.clone();
                let main_ref = main_ctrl.clone();
                let shelf_ref = shelf_ctrl.clone();
                Rc::new(move || {
                    let mut was_visible = false;
                    if let Some(m) = main_ref.borrow().as_ref() {
                        if m.window.is_visible() {
                            was_visible = true;
                            m.hide_window();
                        }
                    }
                    if let Some(s) = shelf_ref.borrow().as_ref() {
                        if s.is_any_visible() {
                            was_visible = true;
                            s.hide_all();
                        }
                    }
                    let app_d = app_c.clone();
                    let ctx_d = ctx_c.clone();
                    let main_after = main_ref.clone();
                    let delay_ms = if was_visible { 350 } else { 0 };
                    glib::timeout_add_local_once(
                        std::time::Duration::from_millis(delay_ms),
                        move || {
                            start_screen_color_picker(
                                &app_d,
                                ctx_d,
                                Rc::new(move |_| {
                                    if let Some(m) = main_after.borrow().as_ref() {
                                        m.refresh_history_in_background();
                                    }
                                }),
                            );
                        },
                    );
                })
            };
            *pick_color_cb.borrow_mut() = Some(on_pick_color.clone());

            let main_ctrl_for_settings = main_ctrl.clone();
            let ctx_for_settings = ctx.clone();
            let shelf_ctrl_for_settings = shelf_ctrl.clone();
            let ocr_for_hk = on_live_ocr.clone();
            let color_for_hk = on_pick_color.clone();

            let rebind_hotkeys = Rc::new(
                move |ctx: &AppContext,
                      main_c: &MainWindowController,
                      shelf_c: &ShelfWindowController| {
                    if let Ok(mut guard) = ctx.hotkey_handle.lock() {
                        if let Some(mut old) = guard.take() {
                            old.stop();
                        }
                    }
                    let s = ctx.settings();
                    let bindings = HotkeyBindings {
                        main: s.hotkey.clone(),
                        shelf: if s.shelf_enabled && !s.shelf_hotkey.trim().is_empty() {
                            Some(s.shelf_hotkey.clone())
                        } else {
                            None
                        },
                        live_ocr: (!s.ocr_hotkey.trim().is_empty()).then(|| s.ocr_hotkey.clone()),
                        pick_color: (!s.color_picker_hotkey.trim().is_empty())
                            .then(|| s.color_picker_hotkey.clone()),
                        symbols: (!s.symbols_hotkey.trim().is_empty())
                            .then(|| s.symbols_hotkey.clone()),
                    };
                    let (mut hk_rx, handle) = register_hotkeys(ctx.session, bindings);
                    if let Ok(mut guard) = ctx.hotkey_handle.lock() {
                        *guard = Some(handle);
                    }

                    let main_c = main_c.clone();
                    let shelf_c = shelf_c.clone();
                    let ocr_cb = ocr_for_hk.clone();
                    let color_cb = color_for_hk.clone();
                    glib::MainContext::default().spawn_local(async move {
                        while let Some(action) = hk_rx.recv().await {
                            match action {
                                HotkeyAction::ToggleMain => {
                                    logging::log_resource_snapshot("hotkey_toggle_main");
                                    if !main_c.window.is_visible() {
                                        shelf_c.hide_all();
                                    }
                                    main_c.toggle_visibility();
                                }
                                HotkeyAction::ToggleShelf => {
                                    logging::log_resource_snapshot("hotkey_toggle_shelf");
                                    if !shelf_c.is_any_visible() {
                                        main_c.hide_window();
                                    }
                                    shelf_c.toggle_visibility();
                                }
                                HotkeyAction::LiveOcr => {
                                    logging::log_resource_snapshot("hotkey_live_ocr");
                                    ocr_cb();
                                }
                                HotkeyAction::PickColor => {
                                    logging::log_resource_snapshot("hotkey_pick_color");
                                    color_cb();
                                }
                                HotkeyAction::ToggleSymbols => {
                                    logging::log_resource_snapshot("hotkey_toggle_symbols");
                                    shelf_c.hide_all();
                                    main_c.open_symbols_tab();
                                }
                            }
                        }
                    });
                },
            );

            let shake_sensitivity = Arc::new(AtomicU8::new(
                match ctx.settings().shake_sensitivity.as_str() {
                    "Low" => 0,
                    "High" => 2,
                    _ => 1,
                },
            ));

            let rebind_for_shelf_settings = rebind_hotkeys.clone();
            let main_ctrl_for_shelf_settings = main_ctrl.clone();
            let ctx_for_shelf_settings = ctx.clone();
            let shelf_ctrl_for_shelf_settings = shelf_ctrl.clone();
            let sens_for_shelf = shake_sensitivity.clone();
            let log_for_shelf = logging_enabled.clone();
            let on_open_settings_from_shelf: Rc<dyn Fn(&adw::ApplicationWindow, Rc<dyn Fn()>)> =
                Rc::new(move |parent, on_closed| {
                    let main_ctrl_inner = main_ctrl_for_shelf_settings.clone();
                    let ctx_inner = ctx_for_shelf_settings.clone();
                    let shelf_ctrl_inner = shelf_ctrl_for_shelf_settings.clone();
                    let rebind_inner = rebind_for_shelf_settings.clone();
                    let sens_inner = sens_for_shelf.clone();
                    let log_inner = log_for_shelf.clone();
                    let shelf_for_clear = shelf_ctrl_for_shelf_settings.clone();
                    open_settings_dialog(
                        parent,
                        ctx_for_shelf_settings.clone(),
                        Some("shelf"),
                        Rc::new(move || {
                            if let Some(s) = shelf_for_clear.borrow().as_ref() {
                                s.clear_all_shelves();
                            }
                        }),
                        Rc::new(move || {
                            let s = ctx_inner.settings();
                            log_inner.store(s.logging_enabled, Ordering::Relaxed);
                            sens_inner.store(
                                match s.shake_sensitivity.as_str() {
                                    "Low" => 0,
                                    "High" => 2,
                                    _ => 1,
                                },
                                Ordering::Relaxed,
                            );
                            logging::log_resource_snapshot("settings_saved");
                            if let Some(main_c) = main_ctrl_inner.borrow().as_ref() {
                                main_c.reload_history();
                                main_c.reload_replacements();
                                if let Some(shelf_inner) = shelf_ctrl_inner.borrow().as_ref() {
                                    shelf_inner.sync_enabled_state();
                                    rebind_inner(&ctx_inner, main_c, shelf_inner);
                                }
                            }
                            on_closed();
                        }),
                    );
                });

            let rebind_for_settings = rebind_hotkeys.clone();
            let sens_for_main = shake_sensitivity.clone();
            let log_for_main = logging_enabled.clone();
            let on_open_settings: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(main_c) = main_ctrl_for_settings.borrow().as_ref() {
                    main_c.set_suppress_auto_hide(true);
                    let main_c_inner = main_c.clone();
                    let ctx_inner = ctx_for_settings.clone();
                    let shelf_ctrl_inner = shelf_ctrl_for_settings.clone();
                    let rebind_inner = rebind_for_settings.clone();
                    let sens_inner = sens_for_main.clone();
                    let log_inner = log_for_main.clone();
                    let shelf_for_clear = shelf_ctrl_for_settings.clone();
                    open_settings_dialog(
                        &main_c.window,
                        ctx_for_settings.clone(),
                        None,
                        Rc::new(move || {
                            if let Some(s) = shelf_for_clear.borrow().as_ref() {
                                s.clear_all_shelves();
                            }
                        }),
                        Rc::new(move || {
                            let s = ctx_inner.settings();
                            log_inner.store(s.logging_enabled, Ordering::Relaxed);
                            sens_inner.store(
                                match s.shake_sensitivity.as_str() {
                                    "Low" => 0,
                                    "High" => 2,
                                    _ => 1,
                                },
                                Ordering::Relaxed,
                            );
                            logging::log_resource_snapshot("settings_saved");
                            main_c_inner.set_suppress_auto_hide(false);
                            main_c_inner.reload_history();
                            main_c_inner.reload_replacements();
                            if let Some(shelf_inner) = shelf_ctrl_inner.borrow().as_ref() {
                                shelf_inner.sync_enabled_state();
                                rebind_inner(&ctx_inner, &main_c_inner, shelf_inner);
                            }
                        }),
                    );
                }
            });

            let shelf =
                ShelfWindowController::new(app, ctx.clone(), on_open_settings_from_shelf);
            *shelf_ctrl.borrow_mut() = Some(shelf.clone());

            let on_toggle_shelf: Rc<dyn Fn()> = {
                let shelf = shelf.clone();
                let main_ref = main_ctrl.clone();
                Rc::new(move || {
                    if !shelf.is_any_visible() {
                        if let Some(m) = main_ref.borrow().as_ref() {
                            m.hide_window();
                        }
                    }
                    shelf.toggle_visibility();
                })
            };

            let main = MainWindowController::new(
                app,
                ctx.clone(),
                on_toggle_shelf,
                on_open_settings.clone(),
                on_live_ocr.clone(),
                on_pick_color.clone(),
            );
            *main_ctrl.borrow_mut() = Some(main.clone());

            // Register global hotkeys
            rebind_hotkeys(&ctx, &main, &shelf);

            // Spawn event-driven clipboard monitor (with live app/incognito/MIME privacy filter)
            let mut clip_rx = spawn_clipboard_monitor(session, write_guard.clone(), filter_config);
            {
                let ctx_clip = ctx.clone();
                let main_c = main.clone();
                glib::MainContext::default().spawn_local(async move {
                    while let Some(new_item) = clip_rx.recv().await {
                        let cap_img = ctx_clip.settings().capture_images;
                        if new_item.item_type == ClipboardItemType::Image && !cap_img {
                            continue;
                        }
                        ctx_clip.record_clipboard_item(new_item);
                        main_c.refresh_history_in_background();
                    }
                });
            }

            // Spawn global shortcut expander (supports dynamic placeholders + configurable trigger)
            {
                let db_lookup = db.clone();
                let (mut exp_rx, self_expanding) =
                    spawn_shortcut_expander(session, expander_trigger, move |word| {
                        let db = db_lookup.lock().ok()?;
                        if !db
                            .get_settings()
                            .map(|s| s.shortcut_expander_enabled)
                            .unwrap_or(true)
                        {
                            return None;
                        }
                        let items = db.get_replacements().ok()?;
                        items
                            .into_iter()
                            .find(|r| r.shortcut == word)
                            .map(|r| r.content)
                    });
                let guard_exp = write_guard;
                let db_clip = db.clone();
                glib::MainContext::default().spawn_local(async move {
                    while let Some(trigger) = exp_rx.recv().await {
                        let latest_clip = db_clip
                            .lock()
                            .ok()
                            .and_then(|d| d.get_all_items().ok())
                            .and_then(|items| {
                                items
                                    .into_iter()
                                    .find(|i| i.item_type != ClipboardItemType::Image)
                                    .map(|i| i.content)
                            });
                        let expanded = expand_template(&trigger.content, latest_clip.as_deref());
                        guard_exp.mark_written(expanded.text.as_bytes());
                        if let Some(display) = gdk::Display::default() {
                            display.clipboard().set_text(&expanded.text);
                            display.flush();
                        }
                        let flag = self_expanding.clone();
                        let backspaces = trigger.backspaces;
                        let cursor_steps = expanded.cursor_back_steps;
                        tracing::info!("Expanding shortcut ({backspaces} backspaces)");
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(35),
                            move || {
                                std::thread::spawn(move || {
                                    if let Err(err) =
                                        replace_typed_shortcut(session, backspaces, cursor_steps)
                                    {
                                        tracing::warn!("Shortcut expansion failed: {err}");
                                    }
                                    std::thread::sleep(std::time::Duration::from_millis(80));
                                    flag.store(false, Ordering::SeqCst);
                                });
                            },
                        );
                    }
                });
            }

            // Spawn drag-shake detector (holding left click + shaking/rotating opens Shelf near cursor)
            {
                let mut shake_rx = spawn_drag_shake_detector(session, shake_sensitivity);
                let shelf_c = shelf.clone();
                let ctx_c = ctx.clone();
                glib::MainContext::default().spawn_local(async move {
                    while let Some(trigger) = shake_rx.recv().await {
                        let s = ctx_c.settings();
                        if s.shelf_enabled && s.shelf_shake_enabled {
                            shelf_c.show_at_cursor(trigger.x, trigger.y);
                        }
                    }
                });
            }

            // Spawn System Tray (StatusNotifierItem)
            let mut tray_rx = spawn_tray(Some(TRAY_ICON_PNG));
            {
                let main_c = main.clone();
                let shelf_c = shelf.clone();
                let ctx_tray = ctx.clone();
                let app_c = app.clone();
                let open_settings = on_open_settings.clone();
                let ocr_tray = on_live_ocr.clone();
                let color_tray = on_pick_color.clone();
                let hold_c = hold_guard.clone();
                glib::MainContext::default().spawn_local(async move {
                    while let Some(action) = tray_rx.recv().await {
                        match action {
                            TrayAction::ActivatePrimary => {
                                if ctx_tray.settings().tray_primary_action == "shelf" {
                                    if !shelf_c.is_any_visible() {
                                        main_c.hide_window();
                                    }
                                    shelf_c.toggle_visibility();
                                } else {
                                    if !main_c.window.is_visible() {
                                        shelf_c.hide_all();
                                    }
                                    main_c.toggle_visibility();
                                }
                            }
                            TrayAction::ToggleMain => {
                                if !main_c.window.is_visible() {
                                    shelf_c.hide_all();
                                }
                                main_c.toggle_visibility();
                            }
                            TrayAction::ToggleShelf => {
                                if !shelf_c.is_any_visible() {
                                    main_c.hide_window();
                                }
                                shelf_c.toggle_visibility();
                            }
                            TrayAction::ToggleSymbols => {
                                shelf_c.hide_all();
                                main_c.open_symbols_tab();
                            }
                            TrayAction::LiveOcr => ocr_tray(),
                            TrayAction::PickColor => color_tray(),
                            TrayAction::OpenSettings => {
                                main_c.show_and_focus();
                                open_settings();
                            }
                            TrayAction::Restart => {
                                tracing::info!("Restarting ClipCoffer from tray menu");
                                if let Ok(exe) = std::env::current_exe() {
                                    // Delay relaunch slightly so this primary instance releases
                                    // its D-Bus single-instance name before the new process starts.
                                    let _ = std::process::Command::new("sh")
                                        .args(["-c", "sleep 0.5 && exec \"$1\" --background", "_"])
                                        .arg(exe)
                                        .spawn();
                                }
                                *hold_c.borrow_mut() = None;
                                app_c.quit();
                            }
                            TrayAction::Quit => {
                                *hold_c.borrow_mut() = None;
                                app_c.quit();
                            }
                        }
                    }
                });
            }
            tracing::info!(
                startup_ms = startup_t0.elapsed().as_millis() as u64,
                rss_mb = logging::process_rss_mb().unwrap_or(0.0),
                "ClipCoffer startup complete"
            );
        });
    }

    // Handle CLI arguments on both primary launch and secondary single-instance invocations
    {
        let main_ctrl = main_ctrl.clone();
        let shelf_ctrl = shelf_ctrl.clone();
        let live_ocr_cb = live_ocr_cb.clone();
        let pick_color_cb = pick_color_cb.clone();
        let first_launch = Rc::new(RefCell::new(true));

        app.connect_command_line(move |_app, cmdline| {
            let args: Vec<String> = cmdline
                .arguments()
                .into_iter()
                .filter_map(|a| a.into_string().ok())
                .collect();

            let is_first = {
                let mut f = first_launch.borrow_mut();
                let was = *f;
                *f = false;
                was
            };

            if let Some(pos) = args.iter().position(|a| a == "--shelf-add") {
                let paths: Vec<PathBuf> = args[pos + 1..]
                    .iter()
                    .filter(|a| !a.starts_with("--"))
                    .map(PathBuf::from)
                    .filter(|p| p.exists())
                    .collect();
                if let Some(shelf) = shelf_ctrl.borrow().as_ref() {
                    shelf.add_external_paths(paths);
                }
            } else if args.iter().any(|a| a == "--ocr-screen") {
                if let Some(cb) = live_ocr_cb.borrow().as_ref() {
                    cb();
                }
            } else if args.iter().any(|a| a == "--pick-color") {
                if let Some(cb) = pick_color_cb.borrow().as_ref() {
                    cb();
                }
            } else if args.iter().any(|a| a == "--symbols") {
                if let Some(shelf) = shelf_ctrl.borrow().as_ref() {
                    shelf.hide_all();
                }
                if let Some(main) = main_ctrl.borrow().as_ref() {
                    main.open_symbols_tab();
                }
            } else if args.iter().any(|a| a == "--toggle-shelf") {
                if let Some(shelf) = shelf_ctrl.borrow().as_ref() {
                    if !shelf.is_any_visible() {
                        if let Some(main) = main_ctrl.borrow().as_ref() {
                            main.hide_window();
                        }
                    }
                    shelf.toggle_visibility();
                }
            } else if args.iter().any(|a| a == "--toggle") {
                if let Some(main) = main_ctrl.borrow().as_ref() {
                    if !main.window.is_visible() {
                        if let Some(shelf) = shelf_ctrl.borrow().as_ref() {
                            shelf.hide_all();
                        }
                    }
                    main.toggle_visibility();
                }
            } else if args.iter().any(|a| a == "--background") {
                // Start silently in system tray
            } else if !is_first || args.iter().any(|a| a == "--show") {
                if let Some(shelf) = shelf_ctrl.borrow().as_ref() {
                    shelf.hide_all();
                }
                if let Some(main) = main_ctrl.borrow().as_ref() {
                    main.show_and_focus_from_launcher();
                }
            } else {
                if let Some(shelf) = shelf_ctrl.borrow().as_ref() {
                    shelf.hide_all();
                }
                if let Some(main) = main_ctrl.borrow().as_ref() {
                    main.show_and_focus_from_launcher();
                }
            }

            0
        });
    }

    // Handle direct D-Bus `org.freedesktop.Application.Activate` (e.g. clicking ClipCoffer in Ubuntu App Menu / Dock)
    {
        let main_ctrl = main_ctrl.clone();
        let shelf_ctrl = shelf_ctrl.clone();
        app.connect_activate(move |_| {
            if let Some(shelf) = shelf_ctrl.borrow().as_ref() {
                shelf.hide_all();
            }
            if let Some(main) = main_ctrl.borrow().as_ref() {
                main.show_and_focus_from_launcher();
            }
        });
    }

    let exit_code = app.run();
    std::process::exit(exit_code.into());
}
