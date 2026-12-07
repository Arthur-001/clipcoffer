mod state;
mod theme;
mod ui;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gtk4::gio::ApplicationFlags;
use gtk4::glib;
use gtk4::prelude::*;
use libadwaita as adw;

use clipcoffer_core::keyring::load_or_create_master_key;
use clipcoffer_core::{app_data_dir, Database, APP_ID};
use clipcoffer_platform::autostart::set_autostart;
use clipcoffer_platform::clipboard::spawn_clipboard_monitor;
use clipcoffer_platform::hotkeys::register_hotkeys;
use clipcoffer_platform::tray::spawn_tray;
use clipcoffer_platform::{HotkeyAction, SelfWriteGuard, SessionType, TrayAction};

use crate::state::AppContext;
use crate::ui::main_window::MainWindowController;
use crate::ui::settings_dialog::open_settings_dialog;
use crate::ui::shelf_window::ShelfWindowController;

const TRAY_ICON_PNG: &[u8] = include_bytes!("../../../assets/icons/clipcoffer-64.png");

fn main() -> anyhow::Result<()> {
    // Use GTK4's lightweight Cairo 2D renderer by default unless the user overrides GSK_RENDERER.
    // This avoids allocating a ~40-80MB Vulkan/OpenGL GPU driver context and 20+ Mesa threads
    // for a lightweight resident clipboard utility.
    if std::env::var_os("GSK_RENDERER").is_none() {
        std::env::set_var("GSK_RENDERER", "cairo");
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "clipcoffer=info,clipcoffer_core=info,clipcoffer_platform=info".into()),
        )
        .init();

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
    let hold_guard: Rc<RefCell<Option<gtk4::gio::ApplicationHoldGuard>>> =
        Rc::new(RefCell::new(None));

    // Startup runs ONLY in the primary instance (guaranteed single-instance by D-Bus)
    {
        let main_ctrl = main_ctrl.clone();
        let shelf_ctrl = shelf_ctrl.clone();
        let hold_guard = hold_guard.clone();

        app.connect_startup(move |app| {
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
                let _ = set_autostart(initial_settings.auto_start);
            }

            let db = Arc::new(Mutex::new(database));
            let session = SessionType::detect();
            tracing::info!(
                "Starting ClipCoffer (session={}, db={})",
                session.as_str(),
                db_path.display()
            );

            // Keep resident process alive even when all windows are hidden in the tray
            *hold_guard.borrow_mut() = Some(app.hold());

            // Prefer dark styling via AdwStyleManager
            adw::StyleManager::default().set_color_scheme(adw::ColorScheme::PreferDark);

            let css_provider = theme::install_css_provider();
            let write_guard = SelfWriteGuard::default();

            let ctx = AppContext {
                db: db.clone(),
                session,
                key_source,
                write_guard: write_guard.clone(),
                css_provider,
                hotkey_handle: Arc::new(Mutex::new(None)),
            };
            ctx.apply_current_theme();

            let shelf = ShelfWindowController::new(app, ctx.clone());
            *shelf_ctrl.borrow_mut() = Some(shelf.clone());

            let on_toggle_shelf: Rc<dyn Fn()> = {
                let shelf = shelf.clone();
                Rc::new(move || shelf.toggle_visibility())
            };

            let main_ctrl_for_settings = main_ctrl.clone();
            let ctx_for_settings = ctx.clone();
            let shelf_for_settings = shelf.clone();

            let rebind_hotkeys = Rc::new(
                move |ctx: &AppContext,
                      main_c: &MainWindowController,
                      shelf_c: &ShelfWindowController| {
                    if let Ok(mut guard) = ctx.hotkey_handle.lock() {
                        if let Some(old) = guard.take() {
                            old.stop();
                        }
                    }
                    let s = ctx.settings();
                    let shelf_hk = if s.shelf_enabled && !s.shelf_hotkey.trim().is_empty() {
                        Some(s.shelf_hotkey.clone())
                    } else {
                        None
                    };
                    let (mut hk_rx, handle) =
                        register_hotkeys(ctx.session, s.hotkey.clone(), shelf_hk);
                    if let Ok(mut guard) = ctx.hotkey_handle.lock() {
                        *guard = Some(handle);
                    }

                    let main_c = main_c.clone();
                    let shelf_c = shelf_c.clone();
                    glib::MainContext::default().spawn_local(async move {
                        while let Some(action) = hk_rx.recv().await {
                            match action {
                                HotkeyAction::ToggleMain => main_c.toggle_visibility(),
                                HotkeyAction::ToggleShelf => shelf_c.toggle_visibility(),
                            }
                        }
                    });
                },
            );

            let rebind_for_settings = rebind_hotkeys.clone();
            let on_open_settings: Rc<dyn Fn()> = Rc::new(move || {
                if let Some(main_c) = main_ctrl_for_settings.borrow().as_ref() {
                    let main_c_inner = main_c.clone();
                    let ctx_inner = ctx_for_settings.clone();
                    let shelf_inner = shelf_for_settings.clone();
                    let rebind_inner = rebind_for_settings.clone();
                    open_settings_dialog(
                        &main_c.window,
                        ctx_for_settings.clone(),
                        Rc::new(move || {
                            main_c_inner.reload_history();
                            main_c_inner.reload_replacements();
                            rebind_inner(&ctx_inner, &main_c_inner, &shelf_inner);
                        }),
                    );
                }
            });

            let main = MainWindowController::new(
                app,
                ctx.clone(),
                on_toggle_shelf,
                on_open_settings.clone(),
            );
            *main_ctrl.borrow_mut() = Some(main.clone());

            // Register global hotkeys
            rebind_hotkeys(&ctx, &main, &shelf);

            // Spawn event-driven clipboard monitor
            let mut clip_rx = spawn_clipboard_monitor(session, write_guard);
            {
                let db_c = db.clone();
                let main_c = main.clone();
                glib::MainContext::default().spawn_local(async move {
                    while let Some(new_item) = clip_rx.recv().await {
                        if let Ok(db) = db_c.lock() {
                            if db.add_item(new_item).is_ok() {
                                if let Ok(s) = db.get_settings() {
                                    let _ = db.cleanup_old_items(s.max_history_size);
                                }
                            }
                        }
                        if main_c.window.is_visible() {
                            main_c.reload_history();
                        }
                    }
                });
            }

            // Spawn System Tray (StatusNotifierItem)
            let mut tray_rx = spawn_tray(Some(TRAY_ICON_PNG));
            {
                let main_c = main.clone();
                let shelf_c = shelf.clone();
                let app_c = app.clone();
                let open_settings = on_open_settings.clone();
                let hold_c = hold_guard.clone();
                glib::MainContext::default().spawn_local(async move {
                    while let Some(action) = tray_rx.recv().await {
                        match action {
                            TrayAction::ToggleMain => main_c.toggle_visibility(),
                            TrayAction::ToggleShelf => shelf_c.toggle_visibility(),
                            TrayAction::OpenSettings => {
                                main_c.show_and_focus();
                                open_settings();
                            }
                            TrayAction::Quit => {
                                *hold_c.borrow_mut() = None;
                                app_c.quit();
                            }
                        }
                    }
                });
            }
        });
    }

    // Handle CLI arguments on both primary launch and secondary single-instance invocations
    {
        let main_ctrl = main_ctrl.clone();
        let shelf_ctrl = shelf_ctrl.clone();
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

            if args.iter().any(|a| a == "--toggle-shelf") {
                if let Some(shelf) = shelf_ctrl.borrow().as_ref() {
                    shelf.toggle_visibility();
                }
            } else if args.iter().any(|a| a == "--toggle") {
                if let Some(main) = main_ctrl.borrow().as_ref() {
                    main.toggle_visibility();
                }
            } else if args.iter().any(|a| a == "--background") {
                // Start silently in system tray
            } else if !is_first || args.iter().any(|a| a == "--show") {
                if let Some(main) = main_ctrl.borrow().as_ref() {
                    main.show_and_focus();
                }
            } else if let Some(main) = main_ctrl.borrow().as_ref() {
                main.show_and_focus();
            }

            0
        });
    }

    let exit_code = app.run();
    std::process::exit(exit_code.into());
}
