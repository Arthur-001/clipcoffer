use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, DropDown, EventControllerKey, EventControllerMotion,
    GestureClick, Label, Orientation, ScrolledWindow, StringList, TextView, ToggleButton, WrapMode,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::ocr::{list_installed_languages, run_ocr_on_image_bytes, OCR_LANGUAGES};
use clipcoffer_platform::paste::simulate_paste;
use clipcoffer_platform::screenshot::{capture_full_screen, CapturedScreen};

use crate::state::AppContext;

/// Launches the fullscreen Live Screen Region OCR overlay.
/// Captures the screen, lets the user drag a selection box, crops to PNG, runs local Tesseract OCR,
/// and opens the OCR Result dialog with language switcher + Copy/Paste actions.
pub fn start_live_screen_ocr(app: &adw::Application, ctx: AppContext, on_copied: Rc<dyn Fn(String)>) {
    tracing::info!("Starting Live Screen Region OCR (session={})", ctx.session.as_str());

    let screen = match capture_full_screen(ctx.session) {
        Ok(s) => Rc::new(s),
        Err(err) => {
            tracing::error!("Screen capture failed for Live OCR: {err}");
            show_ocr_error_dialog(app, &format!("Screen capture failed: {err}"));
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
        .title("ClipCoffer Live OCR")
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

            // Instruction pill at top-center
            let hint = "Drag to select region for OCR  •  Esc to cancel";
            cr.set_font_size(14.0);
            if let Ok(ext) = cr.text_extents(hint) {
                let px = (w - ext.width()) / 2.0 - 16.0;
                let py = 24.0;
                let pw = ext.width() + 32.0;
                let ph = 34.0;
                cr.set_source_rgba(0.06, 0.09, 0.16, 0.88);
                cr.rectangle(px, py, pw, ph);
                let _ = cr.fill();
                cr.set_source_rgba(0.22, 0.74, 0.97, 0.85);
                cr.set_line_width(1.5);
                cr.rectangle(px, py, pw, ph);
                let _ = cr.stroke();
                cr.set_source_rgba(0.95, 0.97, 1.0, 1.0);
                cr.move_to(px + 16.0, py + 22.0);
                let _ = cr.show_text(hint);
            }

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
                    show_ocr_error_dialog(&app_c, &format!("Crop failed: {err}"));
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

    overlay.present();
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
    let settings = ctx.settings();
    let initial_langs = if settings.ocr_active_langs.is_empty() {
        vec![settings.ocr_default_lang.clone()]
    } else {
        settings.ocr_active_langs.clone()
    };

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title("ClipCoffer — OCR Text Extractor")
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
    let mut lang_options: Vec<(String, Vec<String>)> = Vec::new();
    let active_label = format!("Active ({})", initial_langs.join("+"));
    lang_options.push((active_label, initial_langs.clone()));
    for code in &installed {
        let pretty = OCR_LANGUAGES
            .iter()
            .find(|l| l.code == code)
            .map(|l| format!("{} ({})", l.name, l.code))
            .unwrap_or_else(|| code.clone());
        lang_options.push((pretty, vec![code.clone()]));
    }
    if installed.len() > 1 {
        lang_options.push((
            format!("All Installed ({})", installed.join("+")),
            installed.clone(),
        ));
    }

    let option_labels: Vec<&str> = lang_options.iter().map(|(l, _)| l.as_str()).collect();
    let lang_dropdown = DropDown::new(Some(StringList::new(&option_labels)), gtk4::Expression::NONE);
    lang_dropdown.set_selected(0);
    top_bar.append(&lang_dropdown);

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
    let lang_opts_rc = Rc::new(lang_options);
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
    run_extraction(initial_langs, true);

    // Re-run button
    {
        let dd = lang_dropdown.clone();
        let opts = lang_opts_rc.clone();
        let run_fn = run_extraction.clone();
        rerun_btn.connect_clicked(move |_| {
            let idx = dd.selected() as usize;
            if let Some((_, langs)) = opts.get(idx) {
                run_fn(langs.clone(), true);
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

    win.present();
}

fn show_ocr_error_dialog(app: &adw::Application, message: &str) {
    let dialog = adw::AlertDialog::new(Some("OCR Unavailable"), Some(message));
    dialog.add_response("ok", "OK");
    if let Some(win) = app.active_window() {
        dialog.present(Some(&win));
    } else {
        let tmp = adw::ApplicationWindow::builder()
            .application(app)
            .title("OCR Error")
            .default_width(360)
            .default_height(140)
            .build();
        tmp.present();
        dialog.present(Some(&tmp));
    }
}

// Keep RefCell import used cleanly if extended later
#[allow(dead_code)]
type _UnusedRef = RefCell<()>;
