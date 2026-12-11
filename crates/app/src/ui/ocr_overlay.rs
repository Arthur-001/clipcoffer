use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DrawingArea, EventControllerKey,
    EventControllerMotion, GestureClick, Label, MenuButton, Orientation, Popover, ScrolledWindow,
    TextView, ToggleButton, WrapMode,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::ocr::{list_installed_languages, run_ocr_on_image_bytes, OCR_LANGUAGES};
use clipcoffer_platform::hotkeys::{
    activate_and_raise_window_by_title, ensure_all_windows_above_and_sticky,
    prepare_x11_window_before_present,
};
use clipcoffer_platform::paste::simulate_paste;
use clipcoffer_platform::screenshot::{capture_full_screen, CapturedScreen};

use crate::state::AppContext;

const LIVE_OCR_TITLE: &str = "ClipCoffer Live OCR";
const OCR_RESULT_TITLE: &str = "ClipCoffer — OCR Text Extractor";
const OCR_ERROR_TITLE: &str = "OCR Error";
const COLOR_PICKER_OVERLAY_TITLE: &str = "ClipCoffer Color Picker";
const COLOR_RESULT_TITLE: &str = "Color Picked";
const SETTINGS_TITLE: &str = "ClipCoffer Settings";
const PREVIEW_TEXT_TITLE: &str = "ClipCoffer — Preview & Edit";
const PREVIEW_IMG_TITLE: &str = "ClipCoffer — Image Preview";

thread_local! {
    static OCR_LAUNCH_GEN: Cell<u64> = const { Cell::new(0) };
}

fn close_windows_by_titles(app: &adw::Application, titles: &[&str]) -> bool {
    let mut closed_visible = false;
    let mut closed_any = false;
    for win in app.windows() {
        if let Some(t) = win.title() {
            if titles.contains(&t.as_str()) {
                if win.is_visible() {
                    closed_visible = true;
                }
                win.set_opacity(0.0);
                win.set_visible(false);
                win.close();
                closed_any = true;
            }
        }
    }
    if closed_any {
        if let Some(display) = gdk::Display::default() {
            display.flush();
        }
    }
    closed_visible
}

fn short_ocr_code(code: &str) -> &str {
    match code {
        "eng" => "en",
        other => other,
    }
}

fn format_lang_button_label(selected: &[String], installed: &[String]) -> String {
    if installed.len() > 1 && selected.len() == installed.len() {
        return "Installed Languages".to_string();
    }
    if selected.is_empty() {
        return "Select…".to_string();
    }
    selected
        .iter()
        .map(|c| short_ocr_code(c))
        .collect::<Vec<_>>()
        .join("+")
}

fn resolve_ocr_langs_from_settings(
    settings: &clipcoffer_core::AppSettings,
    installed: &[String],
) -> Vec<String> {
    let initial_langs = if settings.ocr_active_langs.is_empty() {
        vec![settings.ocr_default_lang.clone()]
    } else {
        settings.ocr_active_langs.clone()
    };
    let mut initial_selected: Vec<String> = initial_langs
        .iter()
        .filter(|c| installed.contains(c))
        .cloned()
        .collect();
    if initial_selected.is_empty() {
        if installed.iter().any(|c| c == "eng") {
            initial_selected.push("eng".to_string());
        } else if let Some(first) = installed.first() {
            initial_selected.push(first.clone());
        } else {
            initial_selected = initial_langs;
        }
    }
    initial_selected
}

fn resolve_initial_ocr_langs(ctx: &AppContext, installed: &[String]) -> Vec<String> {
    let settings = ctx.settings();
    resolve_ocr_langs_from_settings(&settings, installed)
}

fn persist_ocr_active_langs_to_db(db: &clipcoffer_core::Database, langs: &[String]) {
    if langs.is_empty() {
        return;
    }
    if let Ok(mut settings) = db.get_settings() {
        if settings.ocr_active_langs != langs {
            settings.ocr_active_langs = langs.to_vec();
            let _ = db.update_settings(&settings);
        }
    }
}

fn save_ocr_active_langs(ctx: &AppContext, langs: &[String]) {
    if langs.is_empty() {
        return;
    }
    if let Ok(db) = ctx.db.lock() {
        persist_ocr_active_langs_to_db(&db, langs);
    }
}

fn build_ocr_lang_selector(
    ctx: AppContext,
    installed: Vec<String>,
    initial_selected: Vec<String>,
) -> (MenuButton, Popover, Rc<RefCell<Vec<String>>>) {
    let selected_langs: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(initial_selected.clone()));
    let lang_menu_btn = MenuButton::builder()
        .label(&format_lang_button_label(&initial_selected, &installed))
        .build();
    let lang_popover = Popover::new();
    let lang_list_box = GtkBox::new(Orientation::Vertical, 4);
    lang_list_box.set_margin_top(6);
    lang_list_box.set_margin_bottom(6);
    lang_list_box.set_margin_start(8);
    lang_list_box.set_margin_end(8);

    let suppressing_toggles = Rc::new(Cell::new(false));
    let lang_checks: Rc<RefCell<Vec<(String, CheckButton)>>> = Rc::new(RefCell::new(Vec::new()));
    let all_check_opt: Rc<RefCell<Option<CheckButton>>> = Rc::new(RefCell::new(None));

    if installed.len() > 1 {
        let all_cb = CheckButton::with_label("Installed Languages");
        all_cb.set_active(initial_selected.len() == installed.len());
        *all_check_opt.borrow_mut() = Some(all_cb.clone());
        lang_list_box.append(&all_cb);
    }

    for code in &installed {
        let pretty = OCR_LANGUAGES
            .iter()
            .find(|l| l.code == code)
            .map(|l| l.name.to_string())
            .unwrap_or_else(|| code.clone());
        let cb = CheckButton::with_label(&pretty);
        cb.set_active(initial_selected.contains(code));
        lang_list_box.append(&cb);
        lang_checks.borrow_mut().push((code.clone(), cb));
    }

    let sync_selection: Rc<dyn Fn()> = {
        let checks = lang_checks.clone();
        let sel = selected_langs.clone();
        let inst = installed.clone();
        let btn = lang_menu_btn.clone();
        let all_cb_ref = all_check_opt.clone();
        let sup = suppressing_toggles.clone();
        let ctx_c = ctx.clone();
        Rc::new(move || {
            let next: Vec<String> = checks
                .borrow()
                .iter()
                .filter(|(_, cb)| cb.is_active())
                .map(|(code, _)| code.clone())
                .collect();
            btn.set_label(&format_lang_button_label(&next, &inst));
            if let Some(ref all_cb) = *all_cb_ref.borrow() {
                sup.set(true);
                all_cb.set_active(inst.len() > 1 && next.len() == inst.len());
                sup.set(false);
            }
            if !next.is_empty() {
                save_ocr_active_langs(&ctx_c, &next);
            }
            *sel.borrow_mut() = next;
        })
    };

    if let Some(ref all_cb) = *all_check_opt.borrow() {
        let sup = suppressing_toggles.clone();
        let checks = lang_checks.clone();
        let sync = sync_selection.clone();
        all_cb.connect_toggled(move |b| {
            if sup.get() {
                return;
            }
            let active = b.is_active();
            sup.set(true);
            for (_, cb) in checks.borrow().iter() {
                cb.set_active(active);
            }
            sup.set(false);
            sync();
        });
    }

    for (_, cb) in lang_checks.borrow().iter() {
        let sup = suppressing_toggles.clone();
        let sync = sync_selection.clone();
        cb.connect_toggled(move |_| {
            if sup.get() {
                return;
            }
            sync();
        });
    }

    let lang_scroll = ScrolledWindow::builder()
        .max_content_height(260)
        .propagate_natural_height(true)
        .propagate_natural_width(true)
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .child(&lang_list_box)
        .build();
    lang_popover.set_child(Some(&lang_scroll));
    lang_menu_btn.set_popover(Some(&lang_popover));
    (lang_menu_btn, lang_popover, selected_langs)
}

/// Launches the fullscreen Live Screen Region OCR overlay.
/// Captures the screen, lets the user drag a selection box, crops to PNG, runs local Tesseract OCR,
/// and opens the OCR Result dialog with language switcher + Copy/Paste actions.
pub fn start_live_screen_ocr(app: &adw::Application, ctx: AppContext, on_copied: Rc<dyn Fn(String)>) {
    let gen = OCR_LAUNCH_GEN.with(|g| {
        let next = g.get().wrapping_add(1);
        g.set(next);
        next
    });
    let closed_existing = close_windows_by_titles(
        app,
        &[
            LIVE_OCR_TITLE,
            OCR_RESULT_TITLE,
            OCR_ERROR_TITLE,
            COLOR_PICKER_OVERLAY_TITLE,
            COLOR_RESULT_TITLE,
            SETTINGS_TITLE,
            PREVIEW_TEXT_TITLE,
            PREVIEW_IMG_TITLE,
        ],
    );
    if closed_existing {
        let app_c = app.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
            if OCR_LAUNCH_GEN.with(|g| g.get()) == gen {
                start_live_screen_ocr_inner(&app_c, ctx, on_copied);
            }
        });
    } else {
        start_live_screen_ocr_inner(app, ctx, on_copied);
    }
}

fn start_live_screen_ocr_inner(
    app: &adw::Application,
    ctx: AppContext,
    on_copied: Rc<dyn Fn(String)>,
) {
    tracing::info!("Starting Live Screen Region OCR (session={})", ctx.session.as_str());

    let screen = match capture_full_screen(ctx.session) {
        Ok(s) => Rc::new(s),
        Err(err) => {
            tracing::error!("Screen capture failed for Live OCR: {err}");
            show_ocr_error_dialog(app, ctx.session, &format!("Screen capture failed: {err}"));
            return;
        }
    };

    let texture = gdk::MemoryTexture::new(
        screen.width as i32,
        screen.height as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &glib::Bytes::from(&screen.rgba),
        (screen.width * 4) as usize,
    );

    let overlay = adw::ApplicationWindow::builder()
        .application(app)
        .title(LIVE_OCR_TITLE)
        .decorated(false)
        .resizable(false)
        .build();
    overlay.fullscreen();

    let drawing = DrawingArea::new();
    drawing.set_hexpand(true);
    drawing.set_vexpand(true);
    drawing.set_cursor_from_name(Some("crosshair"));

    let drag_start: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));
    let drag_curr: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));

    // Render dark scrim + bright cutout rectangle
    {
        let ds = drag_start.clone();
        let dc = drag_curr.clone();

        drawing.set_draw_func(move |_area, cr, width, height| {
            let w = width as f64;
            let h = height as f64;

            cr.set_source_rgba(0.05, 0.07, 0.12, 0.52);
            cr.rectangle(0.0, 0.0, w, h);
            let _ = cr.fill();

            if let (Some((x0, y0)), Some((x1, y1))) = (ds.get(), dc.get()) {
                let rx = x0.min(x1);
                let ry = y0.min(y1);
                let rw = (x1 - x0).abs();
                let rh = (y1 - y0).abs();
                if rw > 2.0 && rh > 2.0 {
                    // Clear highlight inside selection
                    cr.set_source_rgba(0.22, 0.74, 0.97, 0.14);
                    cr.rectangle(rx, ry, rw, rh);
                    let _ = cr.fill();

                    cr.set_source_rgba(0.22, 0.74, 0.97, 0.95);
                    cr.set_line_width(2.0);
                    cr.rectangle(rx, ry, rw, rh);
                    let _ = cr.stroke();

                    let dim_text = format!("{} × {} px", rw.round() as i32, rh.round() as i32);
                    cr.set_font_size(12.0);
                    let badge_y = if ry > 26.0 { ry - 8.0 } else { ry + rh + 18.0 };
                    cr.set_source_rgba(0.06, 0.09, 0.16, 0.90);
                    cr.rectangle(rx, badge_y - 14.0, 92.0, 20.0);
                    let _ = cr.fill();
                    cr.set_source_rgba(0.95, 0.98, 1.0, 1.0);
                    cr.move_to(rx + 6.0, badge_y);
                    let _ = cr.show_text(&dim_text);
                }
            }
        });
    }

    // Backdrop image layer behind the DrawingArea so the frozen screen is crystal-clear
    let picture = gtk4::Picture::for_paintable(&texture);
    picture.set_content_fit(gtk4::ContentFit::Fill);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    let root_overlay = gtk4::Overlay::new();
    root_overlay.set_child(Some(&picture));
    root_overlay.add_overlay(&drawing);

    // Compact top-middle bar for selecting OCR language(s) before dragging a region
    let installed_langs = list_installed_languages();
    let initial_ocr_langs = resolve_initial_ocr_langs(&ctx, &installed_langs);
    let (overlay_lang_btn, overlay_lang_popover, _) =
        build_ocr_lang_selector(ctx.clone(), installed_langs, initial_ocr_langs);
    overlay_lang_btn.add_css_class("cc-ocr-lang-btn");
    overlay_lang_btn.set_tooltip_text(Some("Select OCR detection language(s)"));

    let top_bar = GtkBox::new(Orientation::Horizontal, 6);
    top_bar.add_css_class("cc-ocr-topbar");
    top_bar.set_halign(Align::Center);
    top_bar.set_valign(Align::Start);
    top_bar.set_margin_top(6);

    let hint_lbl = Label::new(Some("Drag to select • Esc"));
    hint_lbl.add_css_class("cc-ocr-topbar-label");
    top_bar.append(&hint_lbl);
    top_bar.append(&overlay_lang_btn);

    root_overlay.add_overlay(&top_bar);
    overlay.set_content(Some(&root_overlay));

    // Motion tracking
    {
        let dc = drag_curr.clone();
        let ds = drag_start.clone();
        let da = drawing.clone();
        let motion = EventControllerMotion::new();
        motion.connect_motion(move |_, x, y| {
            if ds.get().is_some() {
                dc.set(Some((x, y)));
                da.queue_draw();
            }
        });
        drawing.add_controller(motion);
    }

    // Left-click drag press & release
    {
        let ds = drag_start.clone();
        let dc = drag_curr.clone();
        let da = drawing.clone();
        let ov = overlay.clone();
        let app_c = app.clone();
        let ctx_c = ctx.clone();
        let screen_c: Rc<CapturedScreen> = screen.clone();
        let on_copied_c = on_copied.clone();

        let click = GestureClick::new();
        click.set_button(0); // Handle left & right click
        click.connect_pressed(move |gesture, _, x, y| {
            if gesture.current_button() == 3 {
                tracing::info!("Live Screen OCR cancelled via right-click");
                ov.close();
                return;
            }
            if gesture.current_button() == 1 {
                ds.set(Some((x, y)));
                dc.set(Some((x, y)));
                da.queue_draw();
            }
        });

        let ds_r = drag_start.clone();
        let dc_r = drag_curr.clone();
        let ov_r = overlay.clone();
        let da_r = drawing.clone();
        click.connect_released(move |gesture, _, x, y| {
            if gesture.current_button() != 1 {
                return;
            }
            let Some((x0, y0)) = ds_r.take() else {
                return;
            };
            dc_r.set(None);

            let alloc_w = da_r.width().max(1) as f64;
            let alloc_h = da_r.height().max(1) as f64;
            let scale_x = (screen_c.width as f64) / alloc_w;
            let scale_y = (screen_c.height as f64) / alloc_h;

            let rx = (x0.min(x) * scale_x).round().max(0.0) as u32;
            let ry = (y0.min(y) * scale_y).round().max(0.0) as u32;
            let rw = ((x - x0).abs() * scale_x).round() as u32;
            let rh = ((y - y0).abs() * scale_y).round() as u32;

            ov_r.close();

            if rw < 6 || rh < 6 {
                tracing::info!("Live Screen OCR ignored tiny selection ({rw}x{rh})");
                return;
            }

            match screen_c.crop_to_png(rx, ry, rw, rh) {
                Ok(cropped_png) => {
                    open_ocr_result_dialog(&app_c, ctx_c.clone(), cropped_png, None, on_copied_c.clone());
                }
                Err(err) => {
                    tracing::error!("Failed to crop OCR screen region: {err}");
                    show_ocr_error_dialog(&app_c, ctx_c.session, &format!("Crop failed: {err}"));
                }
            }
        });
        drawing.add_controller(click);
    }

    // Escape cancels
    {
        let ov = overlay.clone();
        let key_ctrl = EventControllerKey::new();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                tracing::info!("Live Screen OCR cancelled via Escape");
                ov.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        overlay.add_controller(key_ctrl);
    }

    // Auto-close Live OCR overlay when it loses focus (unless user is picking a language in its popover)
    {
        let ov = overlay.clone();
        let pop = overlay_lang_popover.clone();
        overlay.connect_is_active_notify(move |win| {
            if !win.is_active() && win.is_visible() {
                let ov2 = ov.clone();
                let pop2 = pop.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
                    if !ov2.is_active() && ov2.is_visible() && !pop2.is_visible() {
                        tracing::info!("Live Screen OCR closed on focus loss");
                        ov2.close();
                    }
                });
            }
        });
    }

    gtk4::prelude::WidgetExt::realize(&overlay);
    if let Some(display) = gdk::Display::default() {
        display.sync();
    }
    let x11_ts = prepare_x11_window_before_present(
        ctx.session,
        LIVE_OCR_TITLE,
        false,
        (screen.width as i32, screen.height as i32),
        &[],
    );
    if let Some(ts) = x11_ts {
        overlay.present_with_time(ts);
    } else {
        overlay.present();
    }
    activate_and_raise_window_by_title(ctx.session, LIVE_OCR_TITLE);
}

/// Runs OCR on any PNG/image bytes (from Live Screen OCR, Clipboard History, or Drop Shelf)
/// and opens the editable OCR Result Dialog with quick language switcher & Copy/Paste actions.
pub fn open_ocr_result_dialog(
    app: &adw::Application,
    ctx: AppContext,
    image_bytes: Vec<u8>,
    clipboard_item_id: Option<String>,
    on_copied: Rc<dyn Fn(String)>,
) {
    close_windows_by_titles(app, &[OCR_RESULT_TITLE, OCR_ERROR_TITLE]);

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title(OCR_RESULT_TITLE)
        .default_width(520)
        .default_height(380)
        .build();
    win.add_css_class("clipcoffer-main");

    let surface = GtkBox::new(Orientation::Vertical, 0);
    surface.add_css_class("cc-dialog-surface");

    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_vexpand(true);
    root.set_hexpand(true);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(12);
    root.set_margin_end(12);

    // Top bar: Language selector + Re-run OCR
    let top_bar = GtkBox::new(Orientation::Horizontal, 8);
    let title_lbl = Label::new(Some("Extracted Text (OCR)"));
    title_lbl.add_css_class("cc-title");
    title_lbl.set_hexpand(true);
    title_lbl.set_halign(Align::Start);
    top_bar.append(&title_lbl);

    let installed = list_installed_languages();
    let initial_selected = resolve_initial_ocr_langs(&ctx, &installed);
    let initial_langs = initial_selected.clone();

    let (lang_menu_btn, lang_popover, selected_langs) =
        build_ocr_lang_selector(ctx.clone(), installed, initial_selected.clone());
    top_bar.append(&lang_menu_btn);

    let rerun_btn = Button::with_label("Re-run");
    rerun_btn.add_css_class("flat");
    top_bar.append(&rerun_btn);
    root.append(&top_bar);

    let status_lbl = Label::new(Some("Extracting text…"));
    status_lbl.add_css_class("cc-meta");
    status_lbl.set_halign(Align::Start);
    root.append(&status_lbl);

    let scroll = ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .min_content_height(200)
        .build();
    let text_view = TextView::new();
    text_view.set_wrap_mode(WrapMode::WordChar);
    text_view.set_top_margin(8);
    text_view.set_bottom_margin(8);
    text_view.set_left_margin(10);
    text_view.set_right_margin(10);
    text_view.add_css_class("cc-preview-text");
    scroll.set_child(Some(&text_view));
    root.append(&scroll);

    // Bottom buttons
    let btn_row = GtkBox::new(Orientation::Horizontal, 8);

    let single_line_btn = ToggleButton::with_label("Combine Lines");
    single_line_btn.set_tooltip_text(Some("Combine multiple extracted lines into a single line"));
    single_line_btn.add_css_class("flat");
    btn_row.append(&single_line_btn);

    let btn_spacer = GtkBox::new(Orientation::Horizontal, 0);
    btn_spacer.set_hexpand(true);
    btn_row.append(&btn_spacer);

    let close_btn = Button::with_label("Close");
    let copy_btn = Button::with_label("Copy Text");
    copy_btn.add_css_class("suggested-action");
    let paste_btn = Button::with_label("Copy & Paste");

    btn_row.append(&close_btn);
    btn_row.append(&copy_btn);
    btn_row.append(&paste_btn);
    root.append(&btn_row);

    surface.append(&root);
    win.set_content(Some(&surface));

    let img_rc = Rc::new(image_bytes);
    let item_id_rc = Rc::new(clipboard_item_id);
    let raw_extracted = Rc::new(RefCell::new(String::new()));

    let combine_lines = |s: &str| -> String {
        s.lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };

    {
        let tv = text_view.clone();
        let st = status_lbl.clone();
        let raw_c = raw_extracted.clone();
        single_line_btn.connect_toggled(move |b| {
            let raw = raw_c.borrow().clone();
            if raw.is_empty() {
                return;
            }
            if b.is_active() {
                let single = combine_lines(&raw);
                tv.buffer().set_text(&single);
                st.set_text("Combined multiple lines into a single line.");
            } else {
                tv.buffer().set_text(&raw);
                st.set_text("Restored multi-line OCR text.");
            }
        });
    }

    let run_extraction: Rc<dyn Fn(Vec<String>, bool)> = {
        let img_c = img_rc.clone();
        let tv = text_view.clone();
        let st = status_lbl.clone();
        let ctx_c = ctx.clone();
        let item_id_c = item_id_rc.clone();
        let on_copied_c = on_copied.clone();
        let raw_c = raw_extracted.clone();
        let sl_btn = single_line_btn.clone();

        Rc::new(move |langs: Vec<String>, auto_copy: bool| {
            st.set_text(&format!("Running OCR ({})…", langs.join("+")));
            let bytes = (*img_c).clone();
            let langs_bg = langs.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let res = run_ocr_on_image_bytes(&bytes, &langs_bg);
                let _ = tx.send(res);
            });

            let tv_u = tv.clone();
            let st_u = st.clone();
            let ctx_u = ctx_c.clone();
            let item_id_u = item_id_c.clone();
            let on_copied_u = on_copied_c.clone();
            let raw_u = raw_c.clone();
            let sl_u = sl_btn.clone();
            let langs_label = langs.join("+");

            glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
                match rx.try_recv() {
                    Ok(Ok(extracted)) => {
                        *raw_u.borrow_mut() = extracted.clone();
                        let display_text = if sl_u.is_active() {
                            combine_lines(&extracted)
                        } else {
                            extracted.clone()
                        };
                        tv_u.buffer().set_text(&display_text);
                        let char_count = display_text.chars().count();
                        if display_text.is_empty() {
                            st_u.set_text(&format!(
                                "No text detected ({langs_label}). Try another language."
                            ));
                        } else {
                            st_u.set_text(&format!(
                                "Extracted {char_count} characters ({langs_label}) — copied to clipboard."
                            ));
                            if let Some(ref id) = *item_id_u {
                                if let Ok(db) = ctx_u.db.lock() {
                                    let _ = db.update_item_ocr_text(id, &extracted);
                                }
                            }
                            if auto_copy {
                                if let Some(display) = gdk::Display::default() {
                                    display.clipboard().set_text(&display_text);
                                }
                                on_copied_u(display_text);
                            }
                        }
                        glib::ControlFlow::Break
                    }
                    Ok(Err(err)) => {
                        st_u.set_text(&format!("OCR Error: {err}"));
                        glib::ControlFlow::Break
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                }
            });
        })
    };

    // Trigger initial extraction
    run_extraction(initial_selected, true);

    // Re-run button
    {
        let sel = selected_langs.clone();
        let fallback = initial_langs.clone();
        let run_fn = run_extraction.clone();
        rerun_btn.connect_clicked(move |_| {
            let langs = sel.borrow().clone();
            if langs.is_empty() {
                run_fn(fallback.clone(), true);
            } else {
                run_fn(langs, true);
            }
        });
    }

    // Copy button
    {
        let tv = text_view.clone();
        let st = status_lbl.clone();
        let on_copied_c = on_copied.clone();
        copy_btn.connect_clicked(move |_| {
            let buf = tv.buffer();
            let text = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
            if !text.is_empty() {
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(&text);
                }
                st.set_text("Copied edited OCR text to clipboard.");
                on_copied_c(text);
            }
        });
    }

    // Copy & Paste button
    {
        let tv = text_view.clone();
        let w = win.clone();
        let session = ctx.session;
        let on_copied_c = on_copied.clone();
        paste_btn.connect_clicked(move |_| {
            let buf = tv.buffer();
            let text = buf.text(&buf.start_iter(), &buf.end_iter(), false).to_string();
            if !text.is_empty() {
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(&text);
                }
                on_copied_c(text);
                w.close();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(80));
                    let _ = simulate_paste(session);
                });
            }
        });
    }

    // Close button & Escape
    {
        let w = win.clone();
        close_btn.connect_clicked(move |_| w.close());
    }
    {
        let w = win.clone();
        let key_ctrl = EventControllerKey::new();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                w.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        win.add_controller(key_ctrl);
    }

    // Auto-close OCR Result window when it loses focus (unless language popover is open)
    {
        let w = win.clone();
        let pop = lang_popover.clone();
        win.connect_is_active_notify(move |win_ref| {
            if !win_ref.is_active() && win_ref.is_visible() {
                let w2 = w.clone();
                let pop2 = pop.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
                    if !w2.is_active() && w2.is_visible() && !pop2.is_visible() {
                        w2.close();
                    }
                });
            }
        });
    }

    gtk4::prelude::WidgetExt::realize(&win);
    if let Some(display) = gdk::Display::default() {
        display.sync();
    }
    let x11_ts = prepare_x11_window_before_present(
        ctx.session,
        OCR_RESULT_TITLE,
        false,
        (520, 380),
        &[],
    );
    if let Some(ts) = x11_ts {
        win.present_with_time(ts);
    } else {
        win.present();
    }
    activate_and_raise_window_by_title(ctx.session, OCR_RESULT_TITLE);
}

fn show_ocr_error_dialog(
    app: &adw::Application,
    session: clipcoffer_platform::SessionType,
    message: &str,
) {
    let dialog = adw::AlertDialog::new(Some("OCR Unavailable"), Some(message));
    dialog.add_response("ok", "OK");
    if let Some(win) = app.active_window() {
        dialog.present(Some(&win));
    } else {
        let tmp = adw::ApplicationWindow::builder()
            .application(app)
            .title(OCR_ERROR_TITLE)
            .default_width(360)
            .default_height(140)
            .build();
        gtk4::prelude::WidgetExt::realize(&tmp);
        if let Some(display) = gdk::Display::default() {
            display.sync();
        }
        let x11_ts =
            prepare_x11_window_before_present(session, OCR_ERROR_TITLE, false, (360, 140), &[]);
        if let Some(ts) = x11_ts {
            tmp.present_with_time(ts);
        } else {
            tmp.present();
        }
        ensure_all_windows_above_and_sticky(session);
        dialog.present(Some(&tmp));
    }
}

// Keep RefCell import used cleanly if extended later
#[allow(dead_code)]
type _UnusedRef = RefCell<()>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_ocr_language_button_labels() {
        let installed = vec![
            "eng".to_string(),
            "chi_sim".to_string(),
            "chi_tra".to_string(),
        ];
        assert_eq!(
            format_lang_button_label(&["eng".to_string()], &installed),
            "en"
        );
        assert_eq!(
            format_lang_button_label(&["eng".to_string(), "chi_sim".to_string()], &installed),
            "en+chi_sim"
        );
        assert_eq!(
            format_lang_button_label(&installed, &installed),
            "Installed Languages"
        );
        assert_eq!(format_lang_button_label(&[], &installed), "Select…");
    }

    #[test]
    fn persists_and_resolves_ocr_active_langs() {
        let dir = std::env::temp_dir().join(format!(
            "clipcoffer_ocr_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("test.db");
        let db = clipcoffer_core::Database::open(&db_path, &[7u8; 32]).unwrap();
        let installed = vec![
            "eng".to_string(),
            "chi_sim".to_string(),
            "chi_tra".to_string(),
        ];

        // Default resolves to eng
        let initial = resolve_ocr_langs_from_settings(&db.get_settings().unwrap(), &installed);
        assert_eq!(initial, vec!["eng".to_string()]);

        // Persist multi-language selection and verify it survives reload
        let chosen = vec!["chi_sim".to_string(), "eng".to_string()];
        persist_ocr_active_langs_to_db(&db, &chosen);
        let reloaded = resolve_ocr_langs_from_settings(&db.get_settings().unwrap(), &installed);
        assert_eq!(reloaded, chosen);

        // Empty slice must not overwrite saved selection
        persist_ocr_active_langs_to_db(&db, &[]);
        let still_saved =
            resolve_ocr_langs_from_settings(&db.get_settings().unwrap(), &installed);
        assert_eq!(still_saved, chosen);

        // Uninstalled language falls back to eng
        let uninstalled_only = vec!["jpn".to_string()];
        persist_ocr_active_langs_to_db(&db, &uninstalled_only);
        let fallback = resolve_ocr_langs_from_settings(&db.get_settings().unwrap(), &installed);
        assert_eq!(fallback, vec!["eng".to_string()]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
