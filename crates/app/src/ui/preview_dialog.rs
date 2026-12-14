use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DropDown, EventControllerKey, Label, Orientation, Picture,
    ScrolledWindow, StringList, TextTag, TextView, ToggleButton, WrapMode,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::content::{apply_text_transform, TextTransform};
use clipcoffer_core::image_tools::{
    process_image_bytes, ImageOutputFormat, ImageProcessOptions,
};
use clipcoffer_core::{ClipboardItem, ClipboardItemType};
use clipcoffer_platform::hotkeys::{
    ensure_all_windows_above_and_sticky, prepare_x11_window_before_present,
};

use crate::state::AppContext;
use crate::ui::ocr_overlay::open_ocr_result_dialog;

/// Opens a full Preview & Edit modal for text/code/links (with syntax highlighting, inline editing,
/// and 11 quick transforms) or a zoomable Lightbox for images (with one-click OCR & Resize/Compress).
pub fn open_preview_dialog(
    app: &adw::Application,
    parent: &adw::ApplicationWindow,
    ctx: AppContext,
    item: ClipboardItem,
    on_updated: Rc<dyn Fn()>,
    on_closed: Rc<dyn Fn()>,
) {
    if item.item_type == ClipboardItemType::Image {
        open_image_lightbox(app, parent, ctx, item, on_updated, on_closed);
    } else {
        open_text_preview(app, parent, ctx, item, on_updated, on_closed);
    }
}

fn attach_preview_window_behavior(
    win: &adw::ApplicationWindow,
    suppress_focus_close: Rc<Cell<bool>>,
    on_closed: Rc<dyn Fn()>,
) {
    let key_ctrl = EventControllerKey::new();
    key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
    {
        let w = win.clone();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                w.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
    }
    win.add_controller(key_ctrl);

    {
        let w = win.clone();
        let sup = suppress_focus_close.clone();
        win.connect_is_active_notify(move |win_ref| {
            if !win_ref.is_active() && win_ref.is_visible() && !sup.get() {
                let w2 = w.clone();
                let sup2 = sup.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(90), move || {
                    if !w2.is_active() && w2.is_visible() && !sup2.get() {
                        w2.close();
                    }
                });
            }
        });
    }

    win.connect_close_request(move |_| {
        on_closed();
        glib::Propagation::Proceed
    });
}

fn open_text_preview(
    app: &adw::Application,
    parent: &adw::ApplicationWindow,
    ctx: AppContext,
    item: ClipboardItem,
    on_updated: Rc<dyn Fn()>,
    on_closed: Rc<dyn Fn()>,
) {
    let win = adw::ApplicationWindow::builder()
        .application(app)
        .transient_for(parent)
        .modal(true)
        .title("ClipCoffer — Preview & Edit")
        .default_width(640)
        .default_height(480)
        .build();
    win.add_css_class("clipcoffer-main");
    let suppress_focus_close = Rc::new(Cell::new(false));

    let surface = GtkBox::new(Orientation::Vertical, 0);
    surface.add_css_class("cc-dialog-surface");

    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_vexpand(true);
    root.set_hexpand(true);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(12);
    root.set_margin_end(12);

    // Header row: meta + transform dropdown
    let header = GtkBox::new(Orientation::Horizontal, 8);
    let stats_lbl = Label::new(Some(&text_stats(&item.content)));
    stats_lbl.add_css_class("cc-meta");
    stats_lbl.set_hexpand(true);
    stats_lbl.set_halign(Align::Start);
    header.append(&stats_lbl);

    let single_line_btn = ToggleButton::with_label("Single Line");
    single_line_btn.add_css_class("cc-tab-pill");
    single_line_btn.set_tooltip_text(Some(
        "Combine all lines into a single line (click again to restore multi-line)",
    ));
    header.append(&single_line_btn);

    let transform_labels: Vec<&str> = std::iter::once("Transform…")
        .chain(TextTransform::ALL.iter().map(|t| t.label()))
        .collect();
    let transform_dd = DropDown::new(
        Some(StringList::new(&transform_labels)),
        gtk4::Expression::NONE,
    );
    transform_dd.set_selected(0);
    header.append(&transform_dd);

    let top_close_btn = Button::from_icon_name("window-close-symbolic");
    top_close_btn.add_css_class("flat");
    top_close_btn.set_tooltip_text(Some("Close (Esc)"));
    {
        let w = win.clone();
        top_close_btn.connect_clicked(move |_| w.close());
    }
    header.append(&top_close_btn);
    root.append(&header);

    let status_lbl = Label::new(None);
    status_lbl.add_css_class("cc-meta");
    status_lbl.set_halign(Align::Start);
    status_lbl.set_visible(false);
    root.append(&status_lbl);

    // Syntax-highlighted editable TextView
    let scroll = ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .build();
    let text_view = TextView::new();
    text_view.set_wrap_mode(WrapMode::WordChar);
    text_view.set_monospace(true);
    text_view.set_top_margin(10);
    text_view.set_bottom_margin(10);
    text_view.set_left_margin(12);
    text_view.set_right_margin(12);
    text_view.add_css_class("cc-preview-text");

    text_view.buffer().set_text(&item.content);
    apply_syntax_highlight(&text_view.buffer(), &item.content);

    scroll.set_child(Some(&text_view));
    root.append(&scroll);

    // Update stats on edit
    {
        let st = stats_lbl.clone();
        text_view.buffer().connect_changed(move |buf| {
            let txt = buf.text(&buf.start_iter(), &buf.end_iter(), false);
            st.set_text(&text_stats(&txt));
        });
    }

    // Toggle combining all lines into a single line (reversible back to original multi-line form)
    {
        let tv = text_view.clone();
        let st = status_lbl.clone();
        let saved_multiline: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        single_line_btn.connect_toggled(move |btn| {
            let buf = tv.buffer();
            if btn.is_active() {
                let current = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                let collapsed = combine_to_single_line(&current);
                *saved_multiline.borrow_mut() = Some(current);
                buf.set_text(&collapsed);
                apply_syntax_highlight(&buf, &collapsed);
                st.set_text("Combined into a single line (click Single Line again to restore)");
                st.set_visible(true);
            } else if let Some(original) = saved_multiline.borrow_mut().take() {
                buf.set_text(&original);
                apply_syntax_highlight(&buf, &original);
                st.set_text("Restored multi-line format");
                st.set_visible(true);
            }
        });
    }

    // Apply transform when selected
    {
        let tv = text_view.clone();
        let st = status_lbl.clone();
        transform_dd.connect_selected_notify(move |dd| {
            let idx = dd.selected() as usize;
            if idx == 0 {
                return;
            }
            if let Some(&tr) = TextTransform::ALL.get(idx - 1) {
                let buf = tv.buffer();
                let current = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                match apply_text_transform(&current, tr) {
                    Ok(next) => {
                        buf.set_text(&next);
                        apply_syntax_highlight(&buf, &next);
                        st.set_text(&format!("Applied transform: {}", tr.label()));
                        st.set_visible(true);
                        tracing::info!("Applied text transform '{}'", tr.label());
                    }
                    Err(err) => {
                        st.set_text(&format!("Transform failed: {err}"));
                        st.set_visible(true);
                        tracing::warn!("Text transform '{}' failed: {err}", tr.label());
                    }
                }
            }
            dd.set_selected(0);
        });
    }

    // Footer buttons
    let footer = GtkBox::new(Orientation::Horizontal, 8);
    footer.set_halign(Align::End);

    let close_btn = Button::with_label("Close");
    let copy_btn = Button::with_label("Copy");
    let save_btn = Button::with_label("Save Changes");
    save_btn.add_css_class("suggested-action");

    footer.append(&close_btn);
    footer.append(&copy_btn);
    footer.append(&save_btn);
    root.append(&footer);

    surface.append(&root);
    win.set_content(Some(&surface));

    {
        let tv = text_view.clone();
        let st = status_lbl.clone();
        let guard = ctx.write_guard.clone();
        copy_btn.connect_clicked(move |_| {
            let buf = tv.buffer();
            let text = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            guard.mark_written(text.as_bytes());
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&text);
            }
            st.set_text("Copied to clipboard.");
            st.set_visible(true);
        });
    }

    {
        let tv = text_view.clone();
        let ctx_c = ctx.clone();
        let item_id = item.id.clone();
        let on_upd = on_updated.clone();
        let w = win.clone();
        save_btn.connect_clicked(move |_| {
            let buf = tv.buffer();
            let text = buf
                .text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string();
            if let Ok(db) = ctx_c.db.lock() {
                if let Err(err) = db.update_item_content(&item_id, &text) {
                    tracing::error!("Failed to save edited clipboard item {item_id}: {err}");
                } else {
                    tracing::info!("Updated clipboard item {item_id} ({} chars)", text.chars().count());
                }
            }
            on_upd();
            w.close();
        });
    }

    {
        let w = win.clone();
        close_btn.connect_clicked(move |_| w.close());
    }
    attach_preview_window_behavior(&win, suppress_focus_close, on_closed);

    gtk4::prelude::WidgetExt::realize(&win);
    if let Some(display) = gdk::Display::default() {
        display.sync();
    }
    let x11_ts = prepare_x11_window_before_present(
        ctx.session,
        "ClipCoffer — Preview & Edit",
        false,
        (640, 480),
        &[],
    );
    if let Some(ts) = x11_ts {
        win.present_with_time(ts);
    } else {
        win.present();
    }
    ensure_all_windows_above_and_sticky(ctx.session);
}

fn open_image_lightbox(
    app: &adw::Application,
    parent: &adw::ApplicationWindow,
    ctx: AppContext,
    item: ClipboardItem,
    on_updated: Rc<dyn Fn()>,
    on_closed: Rc<dyn Fn()>,
) {
    let Some(bytes) = item.image_bytes.clone() else {
        on_closed();
        return;
    };
    let Ok(texture) = gdk::Texture::from_bytes(&glib::Bytes::from(&bytes)) else {
        on_closed();
        return;
    };
    let img_w = texture.width();
    let img_h = texture.height();

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .transient_for(parent)
        .modal(true)
        .title("ClipCoffer — Image Preview")
        .default_width(740)
        .default_height(580)
        .build();
    win.add_css_class("clipcoffer-main");
    let suppress_focus_close = Rc::new(Cell::new(false));

    let surface2 = GtkBox::new(Orientation::Vertical, 0);
    surface2.add_css_class("cc-dialog-surface");

    let root = GtkBox::new(Orientation::Vertical, 8);
    root.set_vexpand(true);
    root.set_hexpand(true);
    root.set_margin_top(10);
    root.set_margin_bottom(10);
    root.set_margin_start(10);
    root.set_margin_end(10);

    let toolbar = GtkBox::new(Orientation::Horizontal, 6);
    let meta = Label::new(Some(&format!(
        "{img_w} × {img_h} px  •  {} KB",
        (bytes.len() + 1023) / 1024
    )));
    meta.add_css_class("cc-meta");
    meta.set_hexpand(true);
    meta.set_halign(Align::Start);
    toolbar.append(&meta);

    let zoom_out_btn = Button::with_label("−");
    zoom_out_btn.add_css_class("flat");
    let zoom_fit_btn = Button::with_label("Fit");
    zoom_fit_btn.add_css_class("flat");
    let zoom_in_btn = Button::with_label("+");
    zoom_in_btn.add_css_class("flat");
    let ocr_btn = Button::with_label("OCR");
    ocr_btn.set_tooltip_text(Some("Extract Text (OCR)"));
    ocr_btn.add_css_class("suggested-action");

    let top_close_btn = Button::from_icon_name("window-close-symbolic");
    top_close_btn.add_css_class("flat");
    top_close_btn.set_tooltip_text(Some("Close (Esc)"));
    {
        let w = win.clone();
        top_close_btn.connect_clicked(move |_| w.close());
    }

    toolbar.append(&zoom_out_btn);
    toolbar.append(&zoom_fit_btn);
    toolbar.append(&zoom_in_btn);
    toolbar.append(&ocr_btn);
    toolbar.append(&top_close_btn);
    root.append(&toolbar);

    let scroll = ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .build();
    let picture = Picture::for_paintable(&texture);
    picture.set_content_fit(gtk4::ContentFit::Contain);
    picture.set_can_shrink(true);
    scroll.set_child(Some(&picture));
    root.append(&scroll);

    // Compression & Format bar with live / final size readout
    let comp_bar = GtkBox::new(Orientation::Horizontal, 6);
    let scale_dd = DropDown::new(
        Some(StringList::new(&["100%", "75%", "50%", "25%"])),
        gtk4::Expression::NONE,
    );
    scale_dd.set_selected(2);

    let fmt_dd = DropDown::new(
        Some(StringList::new(&["WebP", "JPEG", "PNG"])),
        gtk4::Expression::NONE,
    );
    fmt_dd.set_selected(0);

    let quality_adj = gtk4::Adjustment::new(82.0, 20.0, 100.0, 5.0, 10.0, 0.0);
    let quality_scale = gtk4::Scale::new(Orientation::Horizontal, Some(&quality_adj));
    quality_scale.set_draw_value(true);
    quality_scale.set_digits(0);
    quality_scale.set_size_request(110, -1);

    let calc_btn = Button::with_label("Calculate Size");
    calc_btn.add_css_class("flat");
    let copy_comp_btn = Button::with_label("Copy Compressed");
    copy_comp_btn.add_css_class("flat");
    let save_comp_btn = Button::with_label("Save As…");
    save_comp_btn.add_css_class("suggested-action");

    comp_bar.append(&Label::new(Some("Scale:")));
    comp_bar.append(&scale_dd);
    comp_bar.append(&Label::new(Some("Format:")));
    comp_bar.append(&fmt_dd);
    comp_bar.append(&Label::new(Some("Quality:")));
    comp_bar.append(&quality_scale);
    comp_bar.append(&calc_btn);
    comp_bar.append(&copy_comp_btn);
    comp_bar.append(&save_comp_btn);
    root.append(&comp_bar);

    let size_status_lbl = Label::new(Some(&format!(
        "Original: {} KB  •  Choose format/scale and click Calculate Size or Save As…",
        (bytes.len() + 1023) / 1024
    )));
    size_status_lbl.add_css_class("cc-meta");
    size_status_lbl.set_halign(Align::Start);
    root.append(&size_status_lbl);

    {
        let qs = quality_scale.clone();
        fmt_dd.connect_selected_notify(move |dd| {
            qs.set_sensitive(dd.selected() != 2);
        });
    }

    if let Some(ref cached_ocr) = item.ocr_text {
        if !cached_ocr.trim().is_empty() {
            let ocr_lbl = Label::new(Some(&format!("Cached OCR: {}", cached_ocr.trim())));
            ocr_lbl.add_css_class("cc-meta");
            ocr_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            ocr_lbl.set_halign(Align::Start);
            root.append(&ocr_lbl);
        }
    }

    surface2.append(&root);
    win.set_content(Some(&surface2));

    let zoom = Rc::new(Cell::new(1.0f64));
    {
        let z = zoom.clone();
        let pic = picture.clone();
        zoom_in_btn.connect_clicked(move |_| {
            let next = (z.get() * 1.25).min(4.0);
            z.set(next);
            pic.set_size_request((img_w as f64 * next) as i32, (img_h as f64 * next) as i32);
        });
    }
    {
        let z = zoom.clone();
        let pic = picture.clone();
        zoom_out_btn.connect_clicked(move |_| {
            let next = (z.get() / 1.25).max(0.25);
            z.set(next);
            pic.set_size_request((img_w as f64 * next) as i32, (img_h as f64 * next) as i32);
        });
    }
    {
        let z = zoom.clone();
        let pic = picture.clone();
        zoom_fit_btn.connect_clicked(move |_| {
            z.set(1.0);
            pic.set_size_request(-1, -1);
        });
    }

    // One-click OCR
    {
        let app_c = app.clone();
        let ctx_c = ctx.clone();
        let bytes_c = bytes.clone();
        let item_id = item.id.clone();
        let on_upd = on_updated.clone();
        let sup = suppress_focus_close.clone();
        ocr_btn.connect_clicked(move |_| {
            sup.set(true);
            let upd = on_upd.clone();
            open_ocr_result_dialog(
                &app_c,
                ctx_c.clone(),
                bytes_c.clone(),
                Some(item_id.clone()),
                Rc::new(move |_| upd()),
            );
        });
    }

    let build_opts = {
        let sdd = scale_dd.clone();
        let fdd = fmt_dd.clone();
        let qadj = quality_adj.clone();
        move || -> ImageProcessOptions {
            let scale_percent = match sdd.selected() {
                1 => Some(75),
                2 => Some(50),
                3 => Some(25),
                _ => None,
            };
            let format = match fdd.selected() {
                1 => ImageOutputFormat::Jpeg,
                2 => ImageOutputFormat::Png,
                _ => ImageOutputFormat::Webp,
            };
            ImageProcessOptions {
                scale_percent,
                format,
                quality: qadj.value().round() as u8,
                ..Default::default()
            }
        }
    };

    // Calculate Final Size preview
    {
        let bytes_c = bytes.clone();
        let st_lbl = size_status_lbl.clone();
        let opts_fn = build_opts.clone();
        calc_btn.connect_clicked(move |_| {
            let opts = opts_fn();
            match process_image_bytes(&bytes_c, &opts) {
                Ok((out_bytes, (nw, nh))) => {
                    let orig_kb = (bytes_c.len() + 1023) / 1024;
                    let new_kb = (out_bytes.len() + 1023) / 1024;
                    let pct = if !bytes_c.is_empty() {
                        100i64 - ((out_bytes.len() as i64 * 100) / bytes_c.len() as i64)
                    } else {
                        0
                    };
                    st_lbl.set_text(&format!(
                        "Original: {orig_kb} KB → Final: {new_kb} KB ({nw}×{nh}, {pct:+}%)"
                    ));
                }
                Err(err) => st_lbl.set_text(&format!("Error: {err}")),
            }
        });
    }

    // Copy Compressed to Clipboard
    {
        let bytes_c = bytes.clone();
        let st_lbl = size_status_lbl.clone();
        let opts_fn = build_opts.clone();
        copy_comp_btn.connect_clicked(move |_| {
            let opts = opts_fn();
            match process_image_bytes(&bytes_c, &opts) {
                Ok((out_bytes, (nw, nh))) => {
                    let orig_kb = (bytes_c.len() + 1023) / 1024;
                    let new_kb = (out_bytes.len() + 1023) / 1024;
                    if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(&out_bytes)) {
                        if let Some(display) = gdk::Display::default() {
                            display.clipboard().set_texture(&tex);
                        }
                    }
                    st_lbl.set_text(&format!(
                        "Copied compressed image! {orig_kb} KB → {new_kb} KB ({nw}×{nh})"
                    ));
                }
                Err(err) => st_lbl.set_text(&format!("Error: {err}")),
            }
        });
    }

    // Save As… compressed file with final size readout
    {
        let w = win.clone();
        let bytes_c = bytes.clone();
        let st_lbl = size_status_lbl.clone();
        let opts_fn = build_opts.clone();
        let sup = suppress_focus_close.clone();
        save_comp_btn.connect_clicked(move |_| {
            sup.set(true);
            let opts = opts_fn();
            let dialog = gtk4::FileDialog::builder()
                .title("Save Compressed Image")
                .initial_name(&format!("clipcoffer_compressed.{}", opts.format.extension()))
                .build();
            let bytes_inner = bytes_c.clone();
            let st_inner = st_lbl.clone();
            let sup_inner = sup.clone();
            dialog.save(Some(&w), gtk4::gio::Cancellable::NONE, move |res| {
                sup_inner.set(false);
                if let Ok(file) = res {
                    if let Some(path) = file.path() {
                        match process_image_bytes(&bytes_inner, &opts) {
                            Ok((out_bytes, (nw, nh))) => {
                                let orig_kb = (bytes_inner.len() + 1023) / 1024;
                                let new_kb = (out_bytes.len() + 1023) / 1024;
                                match std::fs::write(&path, out_bytes) {
                                    Ok(()) => {
                                        st_inner.set_text(&format!(
                                            "Saved {}! {orig_kb} KB → {new_kb} KB ({nw}×{nh})",
                                            path.file_name()
                                                .and_then(|n| n.to_str())
                                                .unwrap_or("image")
                                        ));
                                    }
                                    Err(err) => {
                                        st_inner.set_text(&format!("Save failed: {err}"));
                                    }
                                }
                            }
                            Err(err) => st_inner.set_text(&format!("Error: {err}")),
                        }
                    }
                }
            });
        });
    }

    attach_preview_window_behavior(&win, suppress_focus_close, on_closed);

    gtk4::prelude::WidgetExt::realize(&win);
    if let Some(display) = gdk::Display::default() {
        display.sync();
    }
    let x11_ts = prepare_x11_window_before_present(
        ctx.session,
        "ClipCoffer — Image Preview",
        false,
        (740, 580),
        &[],
    );
    if let Some(ts) = x11_ts {
        win.present_with_time(ts);
    } else {
        win.present();
    }
    ensure_all_windows_above_and_sticky(ctx.session);
}

fn text_stats(text: &str) -> String {
    let chars = text.chars().count();
    let words = text.split_whitespace().count();
    let lines = text.lines().count().max(1);
    format!("{chars} chars  •  {words} words  •  {lines} lines")
}

/// Applies `syntect` syntax highlighting to a GTK `TextBuffer` for common formats (JSON, HTML,
/// Rust, Python, JS, SQL, YAML, Bash). Falls back cleanly if text is very large or plain prose.
fn apply_syntax_highlight(buffer: &gtk4::TextBuffer, text: &str) {
    if text.len() > 64 * 1024 || text.trim().is_empty() {
        return;
    }

    use syntect::easy::HighlightLines;
    use syntect::highlighting::ThemeSet;
    use syntect::parsing::SyntaxSet;

    let ss = SyntaxSet::load_defaults_newlines();
    let ts = ThemeSet::load_defaults();
    let theme = &ts.themes["base16-ocean.dark"];

    let trimmed = text.trim();
    let syntax = if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        ss.find_syntax_by_extension("json")
    } else if trimmed.starts_with('<') && trimmed.contains('>') {
        ss.find_syntax_by_extension("html")
    } else if trimmed.contains("fn ") && trimmed.contains("let ") {
        ss.find_syntax_by_extension("rs")
    } else if trimmed.contains("def ") && trimmed.contains(':') {
        ss.find_syntax_by_extension("py")
    } else if trimmed.contains("SELECT ") || trimmed.contains("CREATE TABLE") {
        ss.find_syntax_by_extension("sql")
    } else if trimmed.starts_with("#!/") {
        ss.find_syntax_by_extension("sh")
    } else {
        None
    };

    let Some(syntax) = syntax else {
        return;
    };

    let mut highlighter = HighlightLines::new(syntax, theme);
    let tag_table = buffer.tag_table();
    let mut char_offset: i32 = 0;

    for line in syntect::util::LinesWithEndings::from(text) {
        let Ok(ranges) = highlighter.highlight_line(line, &ss) else {
            break;
        };
        for (style, piece) in ranges {
            let piece_chars = piece.chars().count() as i32;
            if piece_chars == 0 {
                continue;
            }
            let hex = format!(
                "#{:02x}{:02x}{:02x}",
                style.foreground.r, style.foreground.g, style.foreground.b
            );
            let tag_name = format!("syn_{hex}");
            let tag = tag_table.lookup(&tag_name).unwrap_or_else(|| {
                let t = TextTag::builder()
                    .name(&tag_name)
                    .foreground(&hex)
                    .build();
                tag_table.add(&t);
                t
            });
            let start = buffer.iter_at_offset(char_offset);
            let end = buffer.iter_at_offset(char_offset + piece_chars);
            buffer.apply_tag(&tag, &start, &end);
            char_offset += piece_chars;
        }
    }
}

/// Combines multi-line text into a single line by trimming each non-empty line and joining with spaces.
fn combine_to_single_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::combine_to_single_line;

    #[test]
    fn combine_to_single_line_joins_multiline_cleanly() {
        let input = "Hello world,\n  this is line two\n\n\tand line three.\r\n";
        assert_eq!(
            combine_to_single_line(input),
            "Hello world, this is line two and line three."
        );
    }

    #[test]
    fn combine_to_single_line_handles_already_single_line() {
        assert_eq!(combine_to_single_line("just one line"), "just one line");
    }
}
