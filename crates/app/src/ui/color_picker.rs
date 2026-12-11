use std::cell::Cell;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DrawingArea, EventControllerKey, EventControllerMotion,
    GestureClick, Label, Orientation,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::content::{format_hex, format_hsl, format_rgb};
use clipcoffer_core::{ClipboardItemType, NewClipboardItem};
use clipcoffer_platform::hotkeys::{
    activate_and_raise_window_by_title, prepare_x11_window_before_present,
};
use clipcoffer_platform::screenshot::capture_full_screen;

use crate::state::AppContext;

const COLOR_PICKER_TITLE: &str = "ClipCoffer Color Picker";
const COLOR_RESULT_TITLE: &str = "Color Picked";
const LIVE_OCR_OVERLAY_TITLE: &str = "ClipCoffer Live OCR";
const OCR_RESULT_TITLE: &str = "ClipCoffer — OCR Text Extractor";
const OCR_ERROR_TITLE: &str = "OCR Error";
const SETTINGS_TITLE: &str = "ClipCoffer Settings";
const PREVIEW_TEXT_TITLE: &str = "ClipCoffer — Preview & Edit";
const PREVIEW_IMG_TITLE: &str = "ClipCoffer — Image Preview";

thread_local! {
    static COLOR_PICKER_LAUNCH_GEN: Cell<u64> = const { Cell::new(0) };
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

/// Launches the fullscreen Live On-Screen RGB/HEX/HSL Color Picker (eyedropper with magnified loupe).
pub fn start_screen_color_picker(
    app: &adw::Application,
    ctx: AppContext,
    on_picked: Rc<dyn Fn(String)>,
) {
    let gen = COLOR_PICKER_LAUNCH_GEN.with(|g| {
        let next = g.get().wrapping_add(1);
        g.set(next);
        next
    });
    let closed_existing = close_windows_by_titles(
        app,
        &[
            COLOR_PICKER_TITLE,
            COLOR_RESULT_TITLE,
            LIVE_OCR_OVERLAY_TITLE,
            OCR_RESULT_TITLE,
            OCR_ERROR_TITLE,
            SETTINGS_TITLE,
            PREVIEW_TEXT_TITLE,
            PREVIEW_IMG_TITLE,
        ],
    );
    if closed_existing {
        let app_c = app.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(350), move || {
            if COLOR_PICKER_LAUNCH_GEN.with(|g| g.get()) == gen {
                start_screen_color_picker_inner(&app_c, ctx, on_picked);
            }
        });
    } else {
        start_screen_color_picker_inner(app, ctx, on_picked);
    }
}

fn start_screen_color_picker_inner(
    app: &adw::Application,
    ctx: AppContext,
    on_picked: Rc<dyn Fn(String)>,
) {
    tracing::info!(
        "Starting On-Screen Color Picker (session={})",
        ctx.session.as_str()
    );

    let screen = match capture_full_screen(ctx.session) {
        Ok(s) => Rc::new(s),
        Err(err) => {
            tracing::error!("Screen capture failed for Color Picker: {err}");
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

    let settings = ctx.settings();
    let initial_fmt_idx: usize = match settings.color_picker_format.as_str() {
        "rgb" => 1,
        "hsl" => 2,
        _ => 0,
    };

    let overlay = adw::ApplicationWindow::builder()
        .application(app)
        .title(COLOR_PICKER_TITLE)
        .decorated(false)
        .resizable(false)
        .build();
    overlay.fullscreen();

    let drawing = DrawingArea::new();
    drawing.set_hexpand(true);
    drawing.set_vexpand(true);
    drawing.set_cursor_from_name(Some("crosshair"));

    let cursor_pos: Rc<Cell<(f64, f64)>> = Rc::new(Cell::new((
        (screen.width as f64) / 2.0,
        (screen.height as f64) / 2.0,
    )));
    let fmt_idx: Rc<Cell<usize>> = Rc::new(Cell::new(initial_fmt_idx));

    {
        let sc = screen.clone();
        let cp = cursor_pos.clone();
        let fi = fmt_idx.clone();

        drawing.set_draw_func(move |area, cr, width, height| {
            let w = width as f64;
            let h = height as f64;
            let (mx, my) = cp.get();

            let sx = (sc.width as f64) / (area.width().max(1) as f64);
            let sy = (sc.height as f64) / (area.height().max(1) as f64);
            let px = ((mx * sx).round() as i32).clamp(0, sc.width.saturating_sub(1) as i32);
            let py = ((my * sy).round() as i32).clamp(0, sc.height.saturating_sub(1) as i32);

            let (r, g, b) = sc.pixel_at(px as u32, py as u32).unwrap_or((0, 0, 0));
            let hex = format_hex(r, g, b);
            let rgb = format_rgb(r, g, b);
            let hsl = format_hsl(r, g, b);

            // Top instruction pill
            let hint = "Click to pick color  •  Tab to switch HEX/RGB/HSL  •  Esc to cancel";
            cr.set_font_size(13.0);
            if let Ok(ext) = cr.text_extents(hint) {
                let bx = (w - ext.width()) / 2.0 - 16.0;
                let by = 22.0;
                let bw = ext.width() + 32.0;
                cr.set_source_rgba(0.06, 0.09, 0.16, 0.88);
                cr.rectangle(bx, by, bw, 32.0);
                let _ = cr.fill();
                cr.set_source_rgba(0.95, 0.97, 1.0, 1.0);
                cr.move_to(bx + 16.0, by + 20.0);
                let _ = cr.show_text(hint);
            }

            // Magnified 11x11 pixel loupe positioned cleanly near cursor
            let grid = 11i32;
            let cell = 12.0;
            let loupe_size = (grid as f64) * cell;
            let hud_h = 56.0;
            let panel_w = loupe_size.max(196.0) + 16.0;
            let panel_h = loupe_size + hud_h + 18.0;

            let mut ox = mx + 22.0;
            let mut oy = my + 22.0;
            if ox + panel_w > w - 12.0 {
                ox = (mx - panel_w - 22.0).max(12.0);
            }
            if oy + panel_h > h - 12.0 {
                oy = (my - panel_h - 22.0).max(12.0);
            }

            // Panel background
            cr.set_source_rgba(0.06, 0.09, 0.16, 0.94);
            cr.rectangle(ox, oy, panel_w, panel_h);
            let _ = cr.fill();
            cr.set_source_rgba(0.35, 0.45, 0.60, 0.85);
            cr.set_line_width(1.5);
            cr.rectangle(ox, oy, panel_w, panel_h);
            let _ = cr.stroke();

            // Draw 11x11 pixel grid
            let gx0 = ox + (panel_w - loupe_size) / 2.0;
            let gy0 = oy + 8.0;
            let half = grid / 2;
            for dy in -half..=half {
                for dx in -half..=half {
                    let sx_p = (px + dx).clamp(0, sc.width.saturating_sub(1) as i32) as u32;
                    let sy_p = (py + dy).clamp(0, sc.height.saturating_sub(1) as i32) as u32;
                    let (pr, pg, pb) = sc.pixel_at(sx_p, sy_p).unwrap_or((0, 0, 0));
                    let cx = gx0 + ((dx + half) as f64) * cell;
                    let cy = gy0 + ((dy + half) as f64) * cell;
                    cr.set_source_rgb(pr as f64 / 255.0, pg as f64 / 255.0, pb as f64 / 255.0);
                    cr.rectangle(cx, cy, cell, cell);
                    let _ = cr.fill();
                }
            }

            // Center pixel crosshair box
            let center_x = gx0 + (half as f64) * cell;
            let center_y = gy0 + (half as f64) * cell;
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.set_line_width(2.0);
            cr.rectangle(center_x, center_y, cell, cell);
            let _ = cr.stroke();
            cr.set_source_rgb(0.0, 0.0, 0.0);
            cr.set_line_width(1.0);
            cr.rectangle(center_x - 1.0, center_y - 1.0, cell + 2.0, cell + 2.0);
            let _ = cr.stroke();

            // Color swatch + HEX/RGB/HSL labels
            let info_y = gy0 + loupe_size + 10.0;
            cr.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
            cr.rectangle(ox + 10.0, info_y, 34.0, 34.0);
            let _ = cr.fill();
            cr.set_source_rgba(1.0, 1.0, 1.0, 0.7);
            cr.set_line_width(1.0);
            cr.rectangle(ox + 10.0, info_y, 34.0, 34.0);
            let _ = cr.stroke();

            let primary = match fi.get() {
                1 => &rgb,
                2 => &hsl,
                _ => &hex,
            };
            let secondary = match fi.get() {
                1 => &hex,
                2 => &hex,
                _ => &rgb,
            };

            cr.set_source_rgba(0.97, 0.98, 1.0, 1.0);
            cr.set_font_size(13.0);
            cr.move_to(ox + 52.0, info_y + 14.0);
            let _ = cr.show_text(primary);

            cr.set_source_rgba(0.70, 0.78, 0.88, 1.0);
            cr.set_font_size(11.0);
            cr.move_to(ox + 52.0, info_y + 31.0);
            let _ = cr.show_text(secondary);
        });
    }

    let picture = gtk4::Picture::for_paintable(&texture);
    picture.set_content_fit(gtk4::ContentFit::Fill);
    picture.set_hexpand(true);
    picture.set_vexpand(true);

    let root_overlay = gtk4::Overlay::new();
    root_overlay.set_child(Some(&picture));
    root_overlay.add_overlay(&drawing);
    overlay.set_content(Some(&root_overlay));

    // Motion updates loupe
    {
        let cp = cursor_pos.clone();
        let da = drawing.clone();
        let motion = EventControllerMotion::new();
        motion.connect_motion(move |_, x, y| {
            cp.set((x, y));
            da.queue_draw();
        });
        drawing.add_controller(motion);
    }

    // Click picks pixel
    {
        let sc = screen.clone();
        let fi = fmt_idx.clone();
        let ov = overlay.clone();
        let da = drawing.clone();
        let app_c = app.clone();
        let ctx_c = ctx.clone();
        let on_picked_c = on_picked.clone();

        let click = GestureClick::new();
        click.set_button(0);
        click.connect_pressed(move |gesture, _, x, y| {
            if gesture.current_button() == 3 {
                tracing::info!("Color Picker cancelled via right-click");
                ov.close();
                return;
            }
            if gesture.current_button() != 1 {
                return;
            }

            let sx = (sc.width as f64) / (da.width().max(1) as f64);
            let sy = (sc.height as f64) / (da.height().max(1) as f64);
            let px = ((x * sx).round() as u32).min(sc.width.saturating_sub(1));
            let py = ((y * sy).round() as u32).min(sc.height.saturating_sub(1));
            let (r, g, b) = sc.pixel_at(px, py).unwrap_or((0, 0, 0));

            let hex = format_hex(r, g, b);
            let rgb = format_rgb(r, g, b);
            let hsl = format_hsl(r, g, b);
            let chosen = match fi.get() {
                1 => rgb.clone(),
                2 => hsl.clone(),
                _ => hex.clone(),
            };

            tracing::info!("Color picked at ({px},{py}): {hex} / {rgb} / {hsl}");
            ov.close();

            // Copy chosen format & record in clipboard history
            ctx_c.write_guard.mark_written(chosen.as_bytes());
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&chosen);
            }
            ctx_c.record_clipboard_item(NewClipboardItem {
                content: chosen.clone(),
                item_type: ClipboardItemType::Color,
                preview: Some(format!("{hex} • {rgb}")),
                html_content: None,
                image_bytes: None,
                source_app: Some("ClipCoffer Color Picker".into()),
            });
            on_picked_c(chosen);

            open_color_result_popup(&app_c, ctx_c.clone(), (r, g, b), on_picked_c.clone());
        });
        drawing.add_controller(click);
    }

    // Tab switches format, Escape cancels
    {
        let ov = overlay.clone();
        let fi = fmt_idx.clone();
        let da = drawing.clone();
        let key_ctrl = EventControllerKey::new();
        key_ctrl.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape {
                tracing::info!("Color Picker cancelled via Escape");
                ov.close();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Tab {
                fi.set((fi.get() + 1) % 3);
                da.queue_draw();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        overlay.add_controller(key_ctrl);
    }

    // Auto-close Color Picker overlay when it loses focus
    {
        let ov = overlay.clone();
        overlay.connect_is_active_notify(move |win| {
            if !win.is_active() && win.is_visible() {
                let ov2 = ov.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
                    if !ov2.is_active() && ov2.is_visible() {
                        tracing::info!("Color Picker closed on focus loss");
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
        COLOR_PICKER_TITLE,
        false,
        (screen.width as i32, screen.height as i32),
        &[],
    );
    if let Some(ts) = x11_ts {
        overlay.present_with_time(ts);
    } else {
        overlay.present();
    }
    activate_and_raise_window_by_title(ctx.session, COLOR_PICKER_TITLE);
}

fn open_color_result_popup(
    app: &adw::Application,
    ctx: AppContext,
    (r, g, b): (u8, u8, u8),
    on_picked: Rc<dyn Fn(String)>,
) {
    close_windows_by_titles(app, &[COLOR_RESULT_TITLE]);

    let hex = format_hex(r, g, b);
    let rgb = format_rgb(r, g, b);
    let hsl = format_hsl(r, g, b);

    let win = adw::ApplicationWindow::builder()
        .application(app)
        .title(COLOR_RESULT_TITLE)
        .default_width(340)
        .default_height(210)
        .resizable(false)
        .build();
    win.add_css_class("clipcoffer-main");

    let surface = GtkBox::new(Orientation::Vertical, 0);
    surface.add_css_class("cc-dialog-surface");

    let root = GtkBox::new(Orientation::Vertical, 10);
    root.set_vexpand(true);
    root.set_hexpand(true);
    root.set_margin_top(14);
    root.set_margin_bottom(14);
    root.set_margin_start(14);
    root.set_margin_end(14);

    // Large swatch header
    let swatch = DrawingArea::new();
    swatch.set_content_height(46);
    swatch.set_hexpand(true);
    swatch.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    root.append(&swatch);

    let status = Label::new(Some("Copied to clipboard & saved to History"));
    status.add_css_class("cc-meta");
    status.set_halign(Align::Start);
    root.append(&status);

    for (label, value) in [("HEX", hex), ("RGB", rgb), ("HSL", hsl)] {
        let row = GtkBox::new(Orientation::Horizontal, 8);
        let k = Label::new(Some(label));
        k.set_width_chars(4);
        k.set_halign(Align::Start);
        k.add_css_class("cc-meta");
        let v = Label::new(Some(&value));
        v.set_hexpand(true);
        v.set_halign(Align::Start);
        v.set_selectable(true);

        let copy_btn = Button::with_label("Copy");
        copy_btn.add_css_class("flat");
        let val_c = value.clone();
        let st_c = status.clone();
        copy_btn.connect_clicked(move |_| {
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&val_c);
            }
            st_c.set_text(&format!("Copied {val_c}"));
        });

        row.append(&k);
        row.append(&v);
        row.append(&copy_btn);
        root.append(&row);
    }

    let footer = GtkBox::new(Orientation::Horizontal, 8);
    footer.set_halign(Align::End);
    let pick_again = Button::with_label("Pick Another");
    let close_btn = Button::with_label("Done");
    close_btn.add_css_class("suggested-action");

    {
        let app_c = app.clone();
        let ctx_c = ctx.clone();
        let on_picked_c = on_picked.clone();
        pick_again.connect_clicked(move |_| {
            start_screen_color_picker(&app_c, ctx_c.clone(), on_picked_c.clone());
        });
    }
    {
        let w = win.clone();
        close_btn.connect_clicked(move |_| w.close());
    }
    footer.append(&pick_again);
    footer.append(&close_btn);
    root.append(&footer);

    surface.append(&root);
    win.set_content(Some(&surface));

    // Escape closes color result popup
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

    // Auto-close Color Picked popup when it loses focus
    {
        let w = win.clone();
        win.connect_is_active_notify(move |win_ref| {
            if !win_ref.is_active() && win_ref.is_visible() {
                let w2 = w.clone();
                glib::timeout_add_local_once(std::time::Duration::from_millis(140), move || {
                    if !w2.is_active() && w2.is_visible() {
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
        COLOR_RESULT_TITLE,
        false,
        (340, 210),
        &[],
    );
    if let Some(ts) = x11_ts {
        win.present_with_time(ts);
    } else {
        win.present();
    }
    activate_and_raise_window_by_title(ctx.session, COLOR_RESULT_TITLE);
}
