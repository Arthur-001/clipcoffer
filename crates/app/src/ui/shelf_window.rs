use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use chrono::{DateTime, Utc};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, ContentFit, DragSource, DropTarget, Entry, EventControllerKey,
    FlowBox, Grid, Image, Label, ListBox, ListBoxRow, Orientation, Overlay, Picture,
    ScrolledWindow, SelectionMode, Stack, ToggleButton, WindowHandle,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::archive::{compress_paths, ArchiveFormat};
use clipcoffer_core::image_tools::{
    decode_data_image_uri, process_image_bytes, process_image_file, ImageOutputFormat,
    ImageProcessOptions,
};
use clipcoffer_core::{app_data_dir, SavedShelf, ShelfItem, ShelfItemKind};
use clipcoffer_platform::hotkeys::{
    drop_target_window_info, ensure_all_windows_above_and_sticky, pin_shelf_cards_on_top,
    position_shelf_near_cursor, prepare_x11_window_before_present,
};
use clipcoffer_platform::shake::is_shift_held;

use crate::state::AppContext;
use crate::ui::ocr_overlay::open_ocr_result_dialog;

const COMPACT_W: i32 = 204;
const COMPACT_H: i32 = 216;
const EXPANDED_W: i32 = 460;
const EXPANDED_H: i32 = 340;
const HUB_W: i32 = 320;
const HUB_H: i32 = 440;
const COLOR_COUNT: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ShelfLayoutMode {
    Grid, // 3-column grid
    List, // 1-column list
}

/// Coordinates internal drag-and-drop across all Drop Shelf windows and the Main Hub so that:
/// - Dropping a shelf's own items back onto itself is rejected.
/// - Dropping onto ANY ClipCoffer window NEVER triggers XDND MOVE disk deletion.
#[derive(Clone, Default)]
struct DragCoordinator {
    active_source_shelf: Rc<Cell<Option<usize>>>,
    dropped_internally: Rc<Cell<bool>>,
}

/// An independent, movable floating Drop Shelf card window with:
/// - Compact pop-up card view (`204 × 216`)
/// - Expanded 3-column Grid / 1-column List view (`460 × 340`)
/// - Inline Shelf Settings view (custom Shelf name + 12-color palette)
#[derive(Clone)]
struct ShelfCardWindow {
    id: usize,
    window: adw::ApplicationWindow,
    mode_stack: Stack,
    compact_stack_box: GtkBox,
    compact_count_btn: Button,
    compact_count_lbl: Label,
    compact_drag_status_lbl: Label,
    compact_missing_lbl: Label,
    expanded_title_lbl: Label,
    expanded_scroll: ScrolledWindow,
    missing_banner: GtkBox,
    missing_banner_lbl: Label,
    drag_status_lbl: Label,
    flow_box: FlowBox,
    name_entry: Entry,
    swatch_buttons: Rc<RefCell<Vec<Button>>>,
    name: Rc<RefCell<String>>,
    color_idx: Rc<Cell<usize>>,
    updated_at: Rc<Cell<i64>>,
    items: Rc<RefCell<Vec<ShelfItem>>>,
    layout: Rc<Cell<ShelfLayoutMode>>,
    is_dragging: Rc<Cell<bool>>,
    last_drag_copy: Rc<Cell<bool>>,
    anim_gen: Rc<Cell<u64>>,
    drag_coord: DragCoordinator,
    ctx: AppContext,
    on_changed: Rc<dyn Fn()>,
}

impl ShelfCardWindow {
    fn new(
        id: usize,
        app: &adw::Application,
        ctx: AppContext,
        drag_coord: DragCoordinator,
        on_changed: Rc<dyn Fn()>,
        on_closed_empty: Rc<dyn Fn(usize)>,
    ) -> Self {
        let init_settings = ctx.settings();
        let initial_layout = if init_settings.shelf_default_layout == "List" {
            ShelfLayoutMode::List
        } else {
            ShelfLayoutMode::Grid
        };
        let initial_color = init_settings.shelf_default_color.min(COLOR_COUNT - 1);
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("ClipCoffer Shelf")
            .default_width(COMPACT_W)
            .default_height(COMPACT_H)
            .hide_on_close(true)
            .build();
        window.add_css_class("clipcoffer-shelf");
        window.add_css_class("cc-shelf-color-0");

        let mode_stack = Stack::new();
        mode_stack.set_vhomogeneous(false);
        mode_stack.set_hhomogeneous(false);
        mode_stack.set_transition_type(gtk4::StackTransitionType::Crossfade);
        mode_stack.set_transition_duration(200);
        mode_stack.set_interpolate_size(true);

        // ============================================================
        // 1) COMPACT POP-UP CARD VIEW (204 × 216)
        // ============================================================
        let compact_root = GtkBox::new(Orientation::Vertical, 4);

        let compact_header = GtkBox::new(Orientation::Horizontal, 4);
        compact_header.add_css_class("cc-compact-header");

        let left_sp = GtkBox::new(Orientation::Horizontal, 0);
        left_sp.set_hexpand(true);
        compact_header.append(&left_sp);

        let drag_pill = GtkBox::new(Orientation::Horizontal, 0);
        drag_pill.add_css_class("cc-drag-pill");
        drag_pill.set_valign(Align::Center);
        compact_header.append(&drag_pill);

        let right_sp = GtkBox::new(Orientation::Horizontal, 0);
        right_sp.set_hexpand(true);
        compact_header.append(&right_sp);

        let compact_close = Button::from_icon_name("window-close-symbolic");
        compact_close.add_css_class("flat");
        compact_header.append(&compact_close);

        let compact_handle = WindowHandle::new();
        compact_handle.set_child(Some(&compact_header));
        compact_root.append(&compact_handle);

        let compact_stack_box = GtkBox::new(Orientation::Vertical, 4);
        compact_stack_box.add_css_class("cc-compact-stack");
        compact_stack_box.set_vexpand(true);
        compact_stack_box.set_hexpand(true);
        compact_root.append(&compact_stack_box);

        let compact_missing_lbl = Label::new(None);
        compact_missing_lbl.add_css_class("cc-warn-text");
        compact_missing_lbl.set_halign(Align::Center);
        compact_missing_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        compact_missing_lbl.set_margin_start(10);
        compact_missing_lbl.set_margin_end(10);
        compact_missing_lbl.set_visible(false);
        compact_root.append(&compact_missing_lbl);

        let compact_footer = GtkBox::new(Orientation::Horizontal, 0);
        compact_footer.set_halign(Align::Center);
        compact_footer.set_margin_bottom(10);

        let compact_count_btn = Button::new();
        compact_count_btn.add_css_class("cc-count-pill");
        compact_count_btn.set_tooltip_text(Some("Expand shelf"));
        let count_btn_box = GtkBox::new(Orientation::Horizontal, 5);
        let compact_count_lbl = Label::new(Some("0 items"));
        let expand_chevron = Image::from_icon_name("pan-down-symbolic");
        expand_chevron.set_pixel_size(14);
        count_btn_box.append(&compact_count_lbl);
        count_btn_box.append(&expand_chevron);
        compact_count_btn.set_child(Some(&count_btn_box));
        compact_footer.append(&compact_count_btn);

        let compact_drag_status_lbl = Label::new(Some("Moving"));
        compact_drag_status_lbl.add_css_class("cc-mode-move");
        compact_drag_status_lbl.set_visible(false);
        compact_footer.append(&compact_drag_status_lbl);

        compact_root.append(&compact_footer);

        mode_stack.add_named(&compact_root, Some("compact"));

        // ============================================================
        // 2) EXPANDED GRID / LIST VIEW (460 × 340)
        // ============================================================
        let expanded_root = GtkBox::new(Orientation::Vertical, 4);

        let expanded_header = GtkBox::new(Orientation::Horizontal, 6);
        expanded_header.add_css_class("cc-expanded-header");

        let settings_btn = Button::from_icon_name("emblem-system-symbolic");
        settings_btn.set_tooltip_text(Some("Shelf settings (name & color)"));
        settings_btn.add_css_class("flat");
        expanded_header.append(&settings_btn);

        let collapse_btn = Button::from_icon_name("go-up-symbolic");
        collapse_btn.set_tooltip_text(Some("Compact card view"));
        collapse_btn.add_css_class("flat");
        expanded_header.append(&collapse_btn);

        let sp1 = GtkBox::new(Orientation::Horizontal, 0);
        sp1.set_hexpand(true);
        expanded_header.append(&sp1);

        let expanded_title_lbl = Label::new(Some("0 items"));
        expanded_title_lbl.add_css_class("cc-title");
        expanded_header.append(&expanded_title_lbl);

        let sp2 = GtkBox::new(Orientation::Horizontal, 0);
        sp2.set_hexpand(true);
        expanded_header.append(&sp2);

        // Segmented View Switcher (1-column List | 3-column Grid)
        let switcher = GtkBox::new(Orientation::Horizontal, 2);
        switcher.add_css_class("cc-view-switcher");

        let list_btn = ToggleButton::new();
        list_btn.set_icon_name("view-list-symbolic");
        list_btn.set_tooltip_text(Some("1-column list view"));
        list_btn.add_css_class("flat");

        let grid_btn = ToggleButton::new();
        grid_btn.set_icon_name("view-grid-symbolic");
        grid_btn.set_tooltip_text(Some("3-column grid view"));
        grid_btn.add_css_class("flat");
        grid_btn.set_group(Some(&list_btn));
        grid_btn.set_active(true);

        switcher.append(&list_btn);
        switcher.append(&grid_btn);
        expanded_header.append(&switcher);

        let expanded_close = Button::from_icon_name("window-close-symbolic");
        expanded_close.add_css_class("flat");
        expanded_header.append(&expanded_close);

        let expanded_handle = WindowHandle::new();
        expanded_handle.set_child(Some(&expanded_header));
        expanded_root.append(&expanded_handle);

        // Warning banner shown when one or more shelf items no longer exist on disk
        let missing_banner = GtkBox::new(Orientation::Horizontal, 6);
        missing_banner.add_css_class("cc-warn-banner");
        missing_banner.set_visible(false);

        let warn_icon = Image::from_icon_name("dialog-warning-symbolic");
        warn_icon.set_pixel_size(14);
        missing_banner.append(&warn_icon);

        let missing_banner_lbl = Label::new(None);
        missing_banner_lbl.add_css_class("cc-warn-text");
        missing_banner_lbl.set_xalign(0.0);
        missing_banner_lbl.set_hexpand(true);
        missing_banner_lbl.set_wrap(true);
        missing_banner.append(&missing_banner_lbl);

        let clear_missing_btn = Button::with_label("Clear");
        clear_missing_btn.add_css_class("flat");
        clear_missing_btn.set_valign(Align::Center);
        clear_missing_btn.set_tooltip_text(Some("Remove missing items from this shelf"));
        missing_banner.append(&clear_missing_btn);

        expanded_root.append(&missing_banner);

        let flow_box = FlowBox::builder()
            .selection_mode(SelectionMode::None)
            .min_children_per_line(3)
            .max_children_per_line(3)
            .homogeneous(true)
            .row_spacing(8)
            .column_spacing(8)
            .margin_start(10)
            .margin_end(10)
            .margin_top(4)
            .margin_bottom(10)
            .valign(Align::Start)
            .build();

        let scroll = ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .child(&flow_box)
            .build();
        expanded_root.append(&scroll);

        // Quick-Action Bar (ZIP, TAR.GZ, Resize/Convert Images, OCR, Copy Paths, Terminal, KDE Connect)
        let action_bar = GtkBox::new(Orientation::Horizontal, 4);
        action_bar.set_margin_start(8);
        action_bar.set_margin_end(8);
        action_bar.set_margin_bottom(4);
        action_bar.set_halign(Align::Center);

        let zip_btn = Button::with_label("ZIP");
        zip_btn.add_css_class("flat");
        zip_btn.add_css_class("cc-chip");
        zip_btn.set_tooltip_text(Some("Compress all shelf files into a .zip archive"));

        let tgz_btn = Button::with_label("TAR.GZ");
        tgz_btn.add_css_class("flat");
        tgz_btn.add_css_class("cc-chip");
        tgz_btn.set_tooltip_text(Some("Compress all shelf files into a .tar.gz archive"));

        let img_btn = Button::with_label("Resize/Convert");
        img_btn.add_css_class("flat");
        img_btn.add_css_class("cc-chip");
        img_btn.set_tooltip_text(Some("Resize, compress, or convert shelf images (WebP/JPEG/PNG)"));

        let ocr_btn = Button::with_label("OCR");
        ocr_btn.add_css_class("flat");
        ocr_btn.add_css_class("cc-chip");
        ocr_btn.set_tooltip_text(Some("Extract text (OCR) from image on this shelf"));

        let copy_paths_btn = Button::from_icon_name("edit-copy-symbolic");
        copy_paths_btn.add_css_class("flat");
        copy_paths_btn.set_tooltip_text(Some("Copy file paths / text to clipboard (Ctrl+C)"));

        let term_btn = Button::from_icon_name("utilities-terminal-symbolic");
        term_btn.add_css_class("flat");
        term_btn.set_tooltip_text(Some("Open folder in terminal"));

        action_bar.append(&zip_btn);
        action_bar.append(&tgz_btn);
        action_bar.append(&img_btn);
        action_bar.append(&ocr_btn);
        action_bar.append(&copy_paths_btn);
        action_bar.append(&term_btn);

        let kde_btn = Button::from_icon_name("send-to-symbolic");
        kde_btn.add_css_class("flat");
        kde_btn.set_tooltip_text(Some("Share files via KDE Connect"));
        if std::process::Command::new("which")
            .arg("kdeconnect-cli")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            action_bar.append(&kde_btn);
        }

        expanded_root.append(&action_bar);

        // Live drag status pill ("Moving" / "Copying" while dragging items out)
        let drag_status_lbl = Label::new(Some("Moving"));
        drag_status_lbl.add_css_class("cc-mode-move");
        drag_status_lbl.set_halign(Align::Center);
        drag_status_lbl.set_margin_bottom(8);
        drag_status_lbl.set_visible(false);
        expanded_root.append(&drag_status_lbl);

        mode_stack.add_named(&expanded_root, Some("expanded"));

        // ============================================================
        // 3) SHELF SETTINGS VIEW (Name + 12 Color Swatches)
        // ============================================================
        let settings_root = GtkBox::new(Orientation::Vertical, 8);

        let settings_header = GtkBox::new(Orientation::Horizontal, 6);
        settings_header.add_css_class("cc-expanded-header");

        let back_btn = Button::from_icon_name("go-previous-symbolic");
        back_btn.set_tooltip_text(Some("Back to shelf"));
        back_btn.add_css_class("flat");
        settings_header.append(&back_btn);

        let sp_s1 = GtkBox::new(Orientation::Horizontal, 0);
        sp_s1.set_hexpand(true);
        settings_header.append(&sp_s1);

        let settings_title = Label::new(Some("Shelf settings"));
        settings_title.add_css_class("cc-title");
        settings_header.append(&settings_title);

        let sp_s2 = GtkBox::new(Orientation::Horizontal, 0);
        sp_s2.set_hexpand(true);
        settings_header.append(&sp_s2);

        let settings_handle = WindowHandle::new();
        settings_handle.set_child(Some(&settings_header));
        settings_root.append(&settings_handle);

        // Shelf name row
        let name_box = GtkBox::new(Orientation::Horizontal, 12);
        name_box.add_css_class("cc-shelf-settings-box");
        let name_lbl = Label::new(Some("Shelf name"));
        name_lbl.add_css_class("cc-preview");
        name_lbl.set_width_chars(11);
        name_lbl.set_xalign(0.0);
        let name_entry = Entry::builder()
            .placeholder_text("Optional shelf name…")
            .hexpand(true)
            .build();
        name_box.append(&name_lbl);
        name_box.append(&name_entry);
        settings_root.append(&name_box);

        // Shelf color row (2 rows × 6 columns = 12 swatches)
        let color_box = GtkBox::new(Orientation::Horizontal, 12);
        color_box.add_css_class("cc-shelf-settings-box");
        let color_lbl = Label::new(Some("Shelf color"));
        color_lbl.add_css_class("cc-preview");
        color_lbl.set_width_chars(11);
        color_lbl.set_xalign(0.0);
        color_lbl.set_valign(Align::Start);
        color_lbl.set_margin_top(6);

        let swatch_grid = Grid::builder()
            .row_spacing(8)
            .column_spacing(8)
            .build();
        let swatch_buttons = Rc::new(RefCell::new(Vec::with_capacity(COLOR_COUNT)));

        color_box.append(&color_lbl);
        color_box.append(&swatch_grid);
        settings_root.append(&color_box);

        mode_stack.add_named(&settings_root, Some("settings"));
        mode_stack.set_visible_child_name("compact");
        window.set_content(Some(&mode_stack));

        let card = Self {
            id,
            window: window.clone(),
            mode_stack,
            compact_stack_box: compact_stack_box.clone(),
            compact_count_btn: compact_count_btn.clone(),
            compact_count_lbl,
            compact_drag_status_lbl,
            compact_missing_lbl,
            expanded_title_lbl,
            expanded_scroll: scroll,
            missing_banner,
            missing_banner_lbl,
            drag_status_lbl,
            flow_box,
            name_entry: name_entry.clone(),
            swatch_buttons: swatch_buttons.clone(),
            name: Rc::new(RefCell::new(String::new())),
            color_idx: Rc::new(Cell::new(0)),
            updated_at: Rc::new(Cell::new(Utc::now().timestamp_millis())),
            items: Rc::new(RefCell::new(Vec::new())),
            layout: Rc::new(Cell::new(initial_layout)),
            is_dragging: Rc::new(Cell::new(false)),
            last_drag_copy: Rc::new(Cell::new(false)),
            anim_gen: Rc::new(Cell::new(0)),
            drag_coord,
            ctx,
            on_changed,
        };
        if initial_color != 0 {
            card.set_color(initial_color);
        }
        if initial_layout == ShelfLayoutMode::List {
            list_btn.set_active(true);
        }

        // Populate 12 color swatches (2 rows × 6 cols)
        for idx in 0..COLOR_COUNT {
            let btn = Button::new();
            btn.add_css_class("cc-color-swatch");
            btn.add_css_class(&format!("cc-swatch-{idx}"));
            if idx == 0 {
                btn.add_css_class("cc-color-swatch-active");
            }
            let c = card.clone();
            btn.connect_clicked(move |_| {
                c.set_color(idx);
            });
            let col = (idx % 6) as i32;
            let row = (idx / 6) as i32;
            swatch_grid.attach(&btn, col, row, 1, 1);
            swatch_buttons.borrow_mut().push(btn);
        }

        // Live-update shelf name
        {
            let c = card.clone();
            name_entry.connect_changed(move |entry| {
                *c.name.borrow_mut() = entry.text().trim().to_string();
                c.touch();
                c.rebuild_ui();
                (c.on_changed)();
            });
        }

        {
            let c = card.clone();
            clear_missing_btn.connect_clicked(move |_| {
                c.items.borrow_mut().retain(shelf_item_exists);
                c.touch();
                c.rebuild_ui();
                (c.on_changed)();
            });
        }

        // --- DropTarget on the entire card window (Capture phase so ScrolledWindow/FlowBox
        // in Expanded view never swallows drops, accepting both COPY and MOVE drags from outside,
        // while strictly rejecting self-drops and duplicate items) ---
        let drop_target = DropTarget::builder()
            .actions(gdk::DragAction::COPY | gdk::DragAction::MOVE)
            .build();
        drop_target.set_types(&[
            gdk::FileList::static_type(),
            gdk::Texture::static_type(),
            String::static_type(),
        ]);
        drop_target.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let csb = compact_stack_box.clone();
            let esc = card.expanded_scroll.clone();
            let coord = card.drag_coord.clone();
            let self_id = card.id;
            drop_target.connect_enter(move |_, _, _| {
                if coord.active_source_shelf.get() == Some(self_id) {
                    return gdk::DragAction::empty();
                }
                csb.add_css_class("cc-compact-stack-active");
                esc.add_css_class("cc-expanded-drop-active");
                gdk::DragAction::COPY
            });
        }
        {
            let coord = card.drag_coord.clone();
            let self_id = card.id;
            drop_target.connect_motion(move |_, _, _| {
                if coord.active_source_shelf.get() == Some(self_id) {
                    return gdk::DragAction::empty();
                }
                gdk::DragAction::COPY
            });
        }
        {
            let csb = compact_stack_box.clone();
            let esc = card.expanded_scroll.clone();
            drop_target.connect_leave(move |_| {
                csb.remove_css_class("cc-compact-stack-active");
                esc.remove_css_class("cc-expanded-drop-active");
            });
        }
        {
            let c = card.clone();
            drop_target.connect_drop(move |_, value, _, _| {
                c.compact_stack_box
                    .remove_css_class("cc-compact-stack-active");
                c.expanded_scroll
                    .remove_css_class("cc-expanded-drop-active");

                // Never allow dropping a shelf's own dragged items back onto itself,
                // and mark any internal ClipCoffer drop so drag_end NEVER deletes from disk.
                if let Some(src_id) = c.drag_coord.active_source_shelf.get() {
                    c.drag_coord.dropped_internally.set(true);
                    if src_id == c.id {
                        return false;
                    }
                }

                if let Ok(file_list) = value.get::<gdk::FileList>() {
                    let mut paths = Vec::new();
                    let mut remote_uris = Vec::new();
                    for f in file_list.files() {
                        if let Some(p) = f.path() {
                            paths.push(p);
                        } else {
                            let uri = f.uri().to_string();
                            if uri.starts_with("http://") || uri.starts_with("https://") {
                                remote_uris.push(uri);
                            }
                        }
                    }
                    let mut added = 0;
                    if !paths.is_empty() {
                        added += c.add_paths(paths);
                    }
                    for uri in remote_uris {
                        c.handle_dropped_web_url(uri);
                        added += 1;
                    }
                    if added > 0 {
                        return true;
                    }
                }
                if let Ok(texture) = value.get::<gdk::Texture>() {
                    let staging = shelf_staging_dir();
                    let _ = std::fs::create_dir_all(&staging);
                    let dest = staging.join(format!(
                        "browser_img_{}.png",
                        chrono::Utc::now().timestamp_millis()
                    ));
                    if texture.save_to_png(&dest).is_ok() {
                        tracing::info!("Saved dropped browser texture to {}", dest.display());
                        return c.add_paths(vec![dest]) > 0;
                    }
                }
                if let Ok(raw_text) = value.get::<String>() {
                    let trimmed = raw_text.trim();
                    if !trimmed.is_empty() {
                        // 1. file:// URI list
                        let file_paths: Vec<PathBuf> = trimmed
                            .lines()
                            .filter_map(|line| {
                                url::Url::parse(line.trim())
                                    .ok()
                                    .and_then(|u| u.to_file_path().ok())
                            })
                            .filter(|p| p.exists())
                            .collect();
                        if !file_paths.is_empty() {
                            return c.add_paths(file_paths) > 0;
                        }

                        // 2. Base64 data:image/... URI drop (e.g. Google Images)
                        if let Some((ext, bytes)) = decode_data_image_uri(trimmed) {
                            let staging = shelf_staging_dir();
                            let _ = std::fs::create_dir_all(&staging);
                            let dest = staging.join(format!(
                                "browser_img_{}.{}",
                                chrono::Utc::now().timestamp_millis(),
                                ext
                            ));
                            if std::fs::write(&dest, &bytes).is_ok() {
                                tracing::info!(
                                    "Saved dropped data:image URI ({} bytes) to {}",
                                    bytes.len(),
                                    dest.display()
                                );
                                return c.add_paths(vec![dest]) > 0;
                            }
                        }

                        // 3. Browser image URL or <img src="..."> HTML drop -> download in background
                        if let Some(img_url) = extract_image_url_from_drop(trimmed) {
                            if let Some((ext, bytes)) = decode_data_image_uri(&img_url) {
                                let staging = shelf_staging_dir();
                                let _ = std::fs::create_dir_all(&staging);
                                let dest = staging.join(format!(
                                    "browser_img_{}.{}",
                                    chrono::Utc::now().timestamp_millis(),
                                    ext
                                ));
                                if std::fs::write(&dest, &bytes).is_ok() {
                                    return c.add_paths(vec![dest]) > 0;
                                }
                            }
                            tracing::info!("Downloading dropped browser image: {img_url}");
                            let c_bg = c.clone();
                            let (tx, rx) = std::sync::mpsc::channel();
                            std::thread::spawn(move || {
                                let res = download_browser_image(&img_url);
                                let _ = tx.send(res);
                            });
                            glib::timeout_add_local(
                                std::time::Duration::from_millis(50),
                                move || match rx.try_recv() {
                                    Ok(Ok(path)) => {
                                        c_bg.add_paths(vec![path]);
                                        glib::ControlFlow::Break
                                    }
                                    Ok(Err(err)) => {
                                        tracing::warn!("Browser image download failed: {err}");
                                        glib::ControlFlow::Break
                                    }
                                    Err(std::sync::mpsc::TryRecvError::Empty) => {
                                        glib::ControlFlow::Continue
                                    }
                                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                                        glib::ControlFlow::Break
                                    }
                                },
                            );
                            return true;
                        }

                        // 3. Plain URL or Text snippet drop
                        if (trimmed.starts_with("http://") || trimmed.starts_with("https://"))
                            && !trimmed.contains('\n')
                        {
                            c.handle_dropped_web_url(trimmed.to_string());
                        } else {
                            let item = ShelfItem::from_text(trimmed.to_string());
                            c.items.borrow_mut().push(item);
                            c.touch();
                            c.rebuild_ui();
                            (c.on_changed)();
                        }
                        return true;
                    }
                }
                false
            });
        }
        window.add_controller(drop_target);

        // --- DragSource on Compact Center Stack (drags ALL items out) ---
        {
            let c = card.clone();
            let dragged_paths: Rc<RefCell<Vec<PathBuf>>> = Rc::new(RefCell::new(Vec::new()));
            let dp_prep = dragged_paths.clone();
            let drag_all = DragSource::new();
            drag_all.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE);
            drag_all.connect_prepare(move |_src, _, _| {
                let existing_paths: Vec<PathBuf> = c
                    .items
                    .borrow()
                    .iter()
                    .filter(|i| i.path.exists())
                    .map(|i| i.path.clone())
                    .collect();
                if existing_paths.is_empty() {
                    let text_items: Vec<String> = c
                        .items
                        .borrow()
                        .iter()
                        .filter(|i| matches!(i.kind, ShelfItemKind::Url | ShelfItemKind::Text))
                        .filter_map(|i| i.text_content.clone())
                        .collect();
                    if !text_items.is_empty() {
                        let joined = text_items.join("\n");
                        return Some(gdk::ContentProvider::for_value(&joined.to_value()));
                    }
                    c.rebuild_ui();
                    (c.on_changed)();
                    return None;
                }
                let copy_mode = c.is_copy_mode();
                c.last_drag_copy.set(copy_mode);
                *dp_prep.borrow_mut() = existing_paths.clone();
                let gfiles: Vec<gio::File> = existing_paths.iter().map(gio::File::for_path).collect();
                let file_list = gdk::FileList::from_array(&gfiles);
                Some(gdk::ContentProvider::for_value(&file_list.to_value()))
            });
            let c_begin = card.clone();
            drag_all.connect_drag_begin(move |src, drag| {
                if let Some(display) = gdk::Display::default() {
                    let theme = gtk4::IconTheme::for_display(&display);
                    let icon = theme.lookup_icon(
                        "folder-documents-symbolic",
                        &[],
                        32,
                        1,
                        gtk4::TextDirection::None,
                        gtk4::IconLookupFlags::empty(),
                    );
                    src.set_icon(Some(&icon), 16, 16);
                }
                c_begin.attach_drag_status(drag);
            });
            let c_end = card.clone();
            let dp_end = dragged_paths;
            drag_all.connect_drag_end(move |_, drag, delete_data| {
                c_end.hide_drag_status();
                let paths = std::mem::take(&mut *dp_end.borrow_mut());
                c_end.handle_drag_end(drag, delete_data, paths);
            });
            compact_stack_box.add_controller(drag_all);
        }

        // --- Keyboard controller: Esc hides, Ctrl+C copies paths, Delete removes last item ---
        let key_ctrl = EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let c = card.clone();
            let on_empty = on_closed_empty.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                if key == gdk::Key::Escape {
                    c.dismiss(&on_empty);
                    return glib::Propagation::Stop;
                }
                if mods.contains(gdk::ModifierType::CONTROL_MASK)
                    && (key == gdk::Key::c || key == gdk::Key::C)
                {
                    c.copy_all_paths_to_clipboard();
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Delete || key == gdk::Key::BackSpace {
                    let removed = {
                        let mut list = c.items.borrow_mut();
                        if mods.contains(gdk::ModifierType::CONTROL_MASK) {
                            let had = !list.is_empty();
                            list.clear();
                            had
                        } else {
                            list.pop().is_some()
                        }
                    };
                    if removed {
                        c.touch();
                        c.rebuild_ui();
                        (c.on_changed)();
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        // --- Quick-Action Bar handlers ---
        {
            let c = card.clone();
            zip_btn.connect_clicked(move |_| c.compress_shelf_items(ArchiveFormat::Zip));
        }
        {
            let c = card.clone();
            tgz_btn.connect_clicked(move |_| c.compress_shelf_items(ArchiveFormat::TarGz));
        }
        {
            let c = card.clone();
            let app_c = app.clone();
            img_btn.connect_clicked(move |_| c.open_image_resize_dialog(&app_c));
        }
        {
            let c = card.clone();
            let app_c = app.clone();
            ocr_btn.connect_clicked(move |_| {
                let first_img = c
                    .items
                    .borrow()
                    .iter()
                    .find(|i| i.kind == ShelfItemKind::Image && i.path.exists())
                    .map(|i| i.path.clone());
                if let Some(path) = first_img {
                    if let Ok(bytes) = std::fs::read(&path) {
                        open_ocr_result_dialog(&app_c, c.ctx.clone(), bytes, None, Rc::new(|_| {}));
                    }
                }
            });
        }
        {
            let c = card.clone();
            copy_paths_btn.connect_clicked(move |_| c.copy_all_paths_to_clipboard());
        }
        {
            let c = card.clone();
            term_btn.connect_clicked(move |_| {
                let dir = c
                    .items
                    .borrow()
                    .iter()
                    .find(|i| i.path.exists())
                    .and_then(|i| {
                        if i.path.is_dir() {
                            Some(i.path.clone())
                        } else {
                            i.path.parent().map(|p| p.to_path_buf())
                        }
                    });
                if let Some(d) = dir {
                    open_in_distro_terminal(&d);
                }
            });
        }
        {
            let c = card.clone();
            kde_btn.connect_clicked(move |_| {
                let paths: Vec<PathBuf> = c
                    .items
                    .borrow()
                    .iter()
                    .filter(|i| i.path.exists())
                    .map(|i| i.path.clone())
                    .collect();
                if !paths.is_empty() {
                    std::thread::spawn(move || share_via_kde_connect(&paths));
                }
            });
        }

        // View navigation buttons
        {
            let c = card.clone();
            compact_count_btn.connect_clicked(move |_| c.show_expanded());
        }
        {
            let c = card.clone();
            collapse_btn.connect_clicked(move |_| c.show_compact());
        }
        {
            let c = card.clone();
            settings_btn.connect_clicked(move |_| {
                c.animate_to_view("settings", EXPANDED_W, EXPANDED_H);
            });
        }
        {
            let c = card.clone();
            back_btn.connect_clicked(move |_| c.show_expanded());
        }

        // Layout switcher (1-col List vs 3-col Grid)
        {
            let c = card.clone();
            grid_btn.connect_toggled(move |btn| {
                if btn.is_active() {
                    c.set_layout(ShelfLayoutMode::Grid);
                }
            });
        }
        {
            let c = card.clone();
            list_btn.connect_toggled(move |btn| {
                if btn.is_active() {
                    c.set_layout(ShelfLayoutMode::List);
                }
            });
        }

        // Close buttons: keep saved in hub if non-empty; remove if empty
        {
            let c = card.clone();
            let on_empty = on_closed_empty.clone();
            compact_close.connect_clicked(move |_| c.dismiss(&on_empty));
        }
        {
            let c = card.clone();
            let on_empty = on_closed_empty;
            expanded_close.connect_clicked(move |_| c.dismiss(&on_empty));
        }

        {
            let session = card.ctx.session;
            card.window.connect_map(move |_| {
                pin_shelf_cards_on_top(session);
            });
        }

        card.rebuild_ui();
        card
    }

    fn restore_saved(&self, saved: &SavedShelf) {
        self.set_color(saved.color_idx);
        *self.name.borrow_mut() = saved.name.clone();
        self.name_entry.set_text(&saved.name);
        *self.items.borrow_mut() = saved.items.clone();
        self.updated_at.set(saved.updated_at);
        self.rebuild_ui();
    }

    fn dismiss(&self, on_closed_empty: &Rc<dyn Fn(usize)>) {
        self.window.set_visible(false);
        if self.items.borrow().is_empty() {
            on_closed_empty(self.id);
        } else {
            (self.on_changed)();
        }
    }

    fn touch(&self) {
        self.updated_at.set(Utc::now().timestamp_millis());
    }

    fn display_title(&self) -> String {
        let custom = self.name.borrow();
        if !custom.is_empty() {
            custom.clone()
        } else {
            let n = self.items.borrow().len();
            if n == 1 {
                "1 item".to_string()
            } else {
                format!("{n} items")
            }
        }
    }

    fn set_color(&self, idx: usize) {
        let old = self.color_idx.get();
        self.window.remove_css_class(&format!("cc-shelf-color-{old}"));
        self.color_idx.set(idx);
        self.window.add_css_class(&format!("cc-shelf-color-{idx}"));

        for (i, btn) in self.swatch_buttons.borrow().iter().enumerate() {
            if i == idx {
                btn.add_css_class("cc-color-swatch-active");
            } else {
                btn.remove_css_class("cc-color-swatch-active");
            }
        }
        self.touch();
        (self.on_changed)();
    }

    fn show_compact(&self) {
        self.rebuild_ui();
        self.animate_to_view("compact", COMPACT_W, COMPACT_H);
    }

    fn show_expanded(&self) {
        self.rebuild_ui();
        self.animate_to_view("expanded", EXPANDED_W, EXPANDED_H);
    }

    /// Smoothly crossfades `mode_stack` and eases the window dimensions at ~60fps (cubic ease-out)
    /// between Compact (`204×216`) and Expanded/Settings (`460×340`) with zero snap or jitter.
    fn animate_to_view(&self, view_name: &str, target_w: i32, target_h: i32) {
        let gen = self.anim_gen.get().wrapping_add(1);
        self.anim_gen.set(gen);

        if !self.window.is_visible() {
            let prev_dur = self.mode_stack.transition_duration();
            self.mode_stack.set_transition_duration(0);
            self.mode_stack.set_visible_child_name(view_name);
            self.mode_stack.set_transition_duration(prev_dur);
            self.window.set_default_size(target_w, target_h);
            return;
        }

        let start_w = self.window.width().max(COMPACT_W);
        let start_h = self.window.height().max(COMPACT_H);
        self.mode_stack.set_visible_child_name(view_name);

        if start_w == target_w && start_h == target_h {
            pin_shelf_cards_on_top(self.ctx.session);
            return;
        }

        let started = std::time::Instant::now();
        let duration_ms = 200.0_f64;
        let c = self.clone();

        glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
            if c.anim_gen.get() != gen || !c.window.is_visible() {
                return glib::ControlFlow::Break;
            }
            let elapsed = started.elapsed().as_secs_f64() * 1000.0;
            let t = (elapsed / duration_ms).clamp(0.0, 1.0);
            // Smooth cubic ease-out: fast start, gentle deceleration into target size
            let ease = 1.0 - (1.0 - t).powi(3);

            let w = (start_w as f64 + (target_w - start_w) as f64 * ease).round() as i32;
            let h = (start_h as f64 + (target_h - start_h) as f64 * ease).round() as i32;
            c.window.set_default_size(w, h);

            if t >= 1.0 {
                c.window.set_default_size(target_w, target_h);
                pin_shelf_cards_on_top(c.ctx.session);
                glib::ControlFlow::Break
            } else {
                glib::ControlFlow::Continue
            }
        });
    }

    fn set_layout(&self, layout: ShelfLayoutMode) {
        self.layout.set(layout);
        match layout {
            ShelfLayoutMode::Grid => {
                self.flow_box.set_min_children_per_line(3);
                self.flow_box.set_max_children_per_line(3);
                self.flow_box.set_homogeneous(true);
            }
            ShelfLayoutMode::List => {
                self.flow_box.set_min_children_per_line(1);
                self.flow_box.set_max_children_per_line(1);
                self.flow_box.set_homogeneous(false);
            }
        }
        self.rebuild_ui();
    }

    fn add_paths(&self, paths: Vec<PathBuf>) -> usize {
        let mut added = 0usize;
        {
            let mut items = self.items.borrow_mut();
            for path in paths {
                let canon = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                let already_present = items.iter().any(|existing| {
                    existing.path == path
                        || std::fs::canonicalize(&existing.path)
                            .map(|ec| ec == canon)
                            .unwrap_or(false)
                });
                if !already_present {
                    items.push(ShelfItem::from_path(path));
                    added += 1;
                }
            }
        }
        if added > 0 {
            self.touch();
            self.rebuild_ui();
            (self.on_changed)();
        }
        added
    }

    fn update_drag_status_label(&self, is_copy: bool) {
        if !self.is_dragging.get() {
            return;
        }
        for lbl in [&self.drag_status_lbl, &self.compact_drag_status_lbl] {
            if is_copy {
                lbl.set_label("Copying");
                lbl.remove_css_class("cc-mode-move");
                lbl.add_css_class("cc-mode-copy");
            } else {
                lbl.set_label("Moving");
                lbl.remove_css_class("cc-mode-copy");
                lbl.add_css_class("cc-mode-move");
            }
        }
    }

    fn is_copy_mode(&self) -> bool {
        self.ctx.settings().shelf_default_copy ^ is_shift_held(self.ctx.session)
    }

    fn attach_drag_status(&self, drag: &gdk::Drag) {
        self.drag_coord.active_source_shelf.set(Some(self.id));
        self.drag_coord.dropped_internally.set(false);
        self.is_dragging.set(true);
        let initial_copy =
            self.last_drag_copy.get() || drag.selected_action() == gdk::DragAction::COPY;
        self.compact_count_btn.set_visible(false);
        self.compact_drag_status_lbl.set_visible(true);
        self.drag_status_lbl.set_visible(true);
        self.update_drag_status_label(initial_copy);

        let c = self.clone();
        drag.connect_selected_action_notify(move |d| {
            let is_copy = c.is_copy_mode() || d.selected_action() == gdk::DragAction::COPY;
            c.update_drag_status_label(is_copy);
        });

        // Poll hardware Shift state while actively dragging so the badge updates live
        let c_poll = self.clone();
        let drag_weak = drag.downgrade();
        glib::timeout_add_local(std::time::Duration::from_millis(60), move || {
            if !c_poll.is_dragging.get() {
                return glib::ControlFlow::Break;
            }
            let copy_mode = c_poll.is_copy_mode();
            let sel_copy = drag_weak
                .upgrade()
                .map(|d| d.selected_action() == gdk::DragAction::COPY)
                .unwrap_or(false);
            c_poll.update_drag_status_label(copy_mode || sel_copy);
            glib::ControlFlow::Continue
        });
    }

    fn hide_drag_status(&self) {
        self.is_dragging.set(false);
        self.drag_status_lbl.set_visible(false);
        self.compact_drag_status_lbl.set_visible(false);
        self.compact_count_btn.set_visible(true);
    }

    fn remove_item(&self, item_id: &str) {
        self.items.borrow_mut().retain(|i| i.id != item_id);
        self.touch();
        self.rebuild_ui();
        (self.on_changed)();
    }

    fn handle_drag_end(&self, drag: &gdk::Drag, delete_data: bool, dragged_paths: Vec<PathBuf>) {
        let was_internal = self.drag_coord.dropped_internally.replace(false);
        self.drag_coord.active_source_shelf.set(None);

        let was_copy = self.last_drag_copy.get() || self.is_copy_mode();
        let sel = drag.selected_action();
        let acts = drag.actions();
        let target_win = drop_target_window_info(self.ctx.session);
        tracing::info!(
            "DropShelf drag_end: was_internal={was_internal}, was_copy={was_copy}, actions={acts:?}, selected_action={sel:?}, delete_data={delete_data}, has_target={}, count={}",
            target_win.is_some(),
            dragged_paths.len()
        );

        // CRITICAL: Never delete files on disk if the drop landed on any ClipCoffer window
        // (same shelf, another shelf, or the hub), or if the user held Shift to Copy.
        if was_internal || was_copy {
            return;
        }

        // 1) Always prune items that the target file manager already moved on disk
        let c = self.clone();
        let paths_for_cleanup = dragged_paths.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            let mut changed = false;
            {
                let mut items = c.items.borrow_mut();
                let before = items.len();
                items.retain(shelf_item_exists);
                if items.len() != before {
                    changed = true;
                }
            }
            if changed {
                c.touch();
                c.rebuild_ui();
                (c.on_changed)();
            }

            // 2) If the drop target explicitly confirmed XDND MOVE (delete_data == true)
            //    but left the original file on disk, ONLY remove the source if:
            //    - the drop landed on a recognized file manager / desktop window (NOT a browser,
            //      editor, or ClipCoffer), AND
            //    - the target window is NOT showing the same directory the file already lives in
            //      (dropping onto the same directory must be a safe no-op with zero overwrite/loss!),
            //    - AND no process still has the source file open.
            let still_present: Vec<PathBuf> = paths_for_cleanup
                .into_iter()
                .filter(|p| p.exists())
                .filter(|p| {
                    let Some((ref cls, ref title)) = target_win else {
                        tracing::info!(
                            "DropShelf MOVE: unknown drop target window — keeping source safe"
                        );
                        return false;
                    };
                    if !is_safe_file_manager_move_target(p, cls, title) {
                        tracing::info!(
                            "DropShelf MOVE: same-directory or non-file-manager target — keeping source untouched"
                        );
                        return false;
                    }
                    true
                })
                .collect();

            if delete_data && !still_present.is_empty() {
                let (tx, rx) = std::sync::mpsc::channel::<Vec<PathBuf>>();
                std::thread::spawn(move || {
                    let mut removed = Vec::new();
                    for path in still_present {
                        // Wait up to 30s if Nautilus/another process still has the source open
                        let mut waited_ms = 0u32;
                        while path.exists() && is_path_open_by_any_process(&path) && waited_ms < 30_000 {
                            std::thread::sleep(std::time::Duration::from_millis(250));
                            waited_ms += 250;
                        }
                        if !path.exists() {
                            removed.push(path);
                            continue;
                        }
                        let res = if path.is_dir() {
                            std::fs::remove_dir_all(&path)
                        } else {
                            std::fs::remove_file(&path)
                        };
                        match res {
                            Ok(()) => {
                                tracing::info!("DropShelf MOVE cleanup removed 1 source item");
                                removed.push(path);
                            }
                            Err(err) => {
                                tracing::warn!("DropShelf MOVE cleanup failed: {err}");
                            }
                        }
                    }
                    let _ = tx.send(removed);
                });

                let c2 = c.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(120), move || {
                    match rx.try_recv() {
                        Ok(removed_paths) => {
                            if !removed_paths.is_empty() {
                                c2.items
                                    .borrow_mut()
                                    .retain(|item| !removed_paths.contains(&item.path) && item.path.exists());
                                c2.touch();
                                c2.rebuild_ui();
                                (c2.on_changed)();
                            }
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
                    }
                });
            }
        });
    }

    fn rebuild_ui(&self) {
        let title = self.display_title();
        self.compact_count_lbl.set_label(&title);
        self.expanded_title_lbl.set_label(&title);

        let items = self.items.borrow().clone();

        // Check whether any items in this shelf no longer exist on disk
        let missing_items: Vec<&ShelfItem> =
            items.iter().filter(|i| !shelf_item_exists(i)).collect();
        if missing_items.is_empty() {
            self.missing_banner.set_visible(false);
            self.compact_missing_lbl.set_visible(false);
        } else {
            let expanded_msg = if missing_items.len() == 1 {
                format!(
                    "\"{}\" no longer exists in its original directory.",
                    missing_items[0].name
                )
            } else {
                format!(
                    "{} items no longer exist in their original directory.",
                    missing_items.len()
                )
            };
            let compact_msg = if missing_items.len() == 1 {
                "⚠ 1 item missing".to_string()
            } else {
                format!("⚠ {} items missing", missing_items.len())
            };
            self.missing_banner_lbl.set_label(&expanded_msg);
            self.missing_banner.set_visible(true);
            self.compact_missing_lbl.set_label(&compact_msg);
            self.compact_missing_lbl.set_tooltip_text(Some(&expanded_msg));
            self.compact_missing_lbl.set_visible(true);
        }

        // Compact stack preview
        while let Some(child) = self.compact_stack_box.first_child() {
            self.compact_stack_box.remove(&child);
        }

        if let Some(first) = items
            .iter()
            .find(|i| shelf_item_exists(i))
            .or_else(|| items.first())
        {
            let exists = shelf_item_exists(first);
            let preview_widget: gtk4::Widget = if !exists {
                let icon = Image::from_icon_name("dialog-warning-symbolic");
                icon.set_pixel_size(48);
                icon.set_halign(Align::Center);
                icon.set_valign(Align::Center);
                icon.upcast()
            } else if first.kind == ShelfItemKind::Image {
                let pic = Picture::for_filename(&first.path);
                pic.set_content_fit(ContentFit::Contain);
                pic.set_can_shrink(true);
                pic.set_size_request(110, 96);
                pic.set_halign(Align::Center);
                pic.set_valign(Align::Center);
                pic.upcast()
            } else {
                let icon_name = match first.kind {
                    ShelfItemKind::Folder => "folder-symbolic",
                    ShelfItemKind::Image => "image-x-generic-symbolic",
                    ShelfItemKind::Url => "web-browser-symbolic",
                    ShelfItemKind::Text => "text-x-generic-symbolic",
                    ShelfItemKind::File => "text-x-generic-symbolic",
                };
                let icon = Image::from_icon_name(icon_name);
                icon.set_pixel_size(56);
                icon.set_halign(Align::Center);
                icon.set_valign(Align::Center);
                icon.upcast()
            };
            preview_widget.set_vexpand(true);
            self.compact_stack_box.append(&preview_widget);
        } else {
            let icon = Image::from_icon_name("document-send-symbolic");
            icon.set_pixel_size(40);
            icon.set_opacity(0.55);
            icon.set_vexpand(true);
            icon.set_halign(Align::Center);
            icon.set_valign(Align::Center);
            self.compact_stack_box.append(&icon);
        }

        // Expanded FlowBox (3-col Grid or 1-col List)
        while let Some(child) = self.flow_box.first_child() {
            self.flow_box.remove(&child);
        }

        let layout = self.layout.get();
        for item in items {
            let exists = shelf_item_exists(&item);
            let tile_widget: gtk4::Widget = match layout {
                ShelfLayoutMode::Grid => {
                    let b = GtkBox::new(Orientation::Vertical, 4);
                    b.add_css_class("cc-grid-tile");
                    if !exists {
                        b.add_css_class("cc-tile-missing");
                    }
                    b.set_halign(Align::Fill);

                    if !exists {
                        let icon = Image::from_icon_name("dialog-warning-symbolic");
                        icon.set_pixel_size(38);
                        icon.set_margin_top(14);
                        icon.set_margin_bottom(14);
                        b.append(&icon);
                    } else if item.kind == ShelfItemKind::Image {
                        let pic = Picture::for_filename(&item.path);
                        pic.set_content_fit(ContentFit::Cover);
                        pic.set_can_shrink(true);
                        pic.set_size_request(88, 74);
                        b.append(&pic);
                    } else {
                        let icon_name = match item.kind {
                            ShelfItemKind::Folder => "folder-symbolic",
                            ShelfItemKind::Image => "image-x-generic-symbolic",
                            ShelfItemKind::Url => "web-browser-symbolic",
                            ShelfItemKind::Text => "text-x-generic-symbolic",
                            ShelfItemKind::File => "text-x-generic-symbolic",
                        };
                        let icon = Image::from_icon_name(icon_name);
                        icon.set_pixel_size(42);
                        icon.set_margin_top(12);
                        icon.set_margin_bottom(12);
                        b.append(&icon);
                    }

                    let name_lbl = Label::new(Some(&item.name));
                    name_lbl.add_css_class("cc-tile-label");
                    name_lbl.set_max_width_chars(16);
                    name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                    name_lbl.set_halign(Align::Center);
                    b.append(&name_lbl);

                    if !exists {
                        let miss_lbl = Label::new(Some("Missing"));
                        miss_lbl.add_css_class("cc-warn-text");
                        miss_lbl.set_halign(Align::Center);
                        b.append(&miss_lbl);
                    }

                    // Top-right × button via Overlay
                    let overlay = Overlay::new();
                    overlay.set_child(Some(&b));

                    let rm_btn = Button::from_icon_name("window-close-symbolic");
                    rm_btn.add_css_class("cc-tile-remove");
                    rm_btn.set_halign(Align::End);
                    rm_btn.set_valign(Align::Start);
                    rm_btn.set_margin_top(4);
                    rm_btn.set_margin_end(4);
                    {
                        let c = self.clone();
                        let id = item.id.clone();
                        rm_btn.connect_clicked(move |_| c.remove_item(&id));
                    }
                    overlay.add_overlay(&rm_btn);
                    overlay.upcast()
                }
                ShelfLayoutMode::List => {
                    let b = GtkBox::new(Orientation::Horizontal, 8);
                    b.add_css_class("cc-list-tile");
                    if !exists {
                        b.add_css_class("cc-tile-missing");
                    }
                    b.set_hexpand(true);

                    if !exists {
                        let icon = Image::from_icon_name("dialog-warning-symbolic");
                        icon.set_pixel_size(22);
                        b.append(&icon);
                    } else if item.kind == ShelfItemKind::Image {
                        let pic = Picture::for_filename(&item.path);
                        pic.set_content_fit(ContentFit::Cover);
                        pic.set_can_shrink(true);
                        pic.set_size_request(34, 34);
                        b.append(&pic);
                    } else {
                        let icon_name = match item.kind {
                            ShelfItemKind::Folder => "folder-symbolic",
                            ShelfItemKind::Image => "image-x-generic-symbolic",
                            ShelfItemKind::Url => "web-browser-symbolic",
                            ShelfItemKind::Text => "text-x-generic-symbolic",
                            ShelfItemKind::File => "text-x-generic-symbolic",
                        };
                        let icon = Image::from_icon_name(icon_name);
                        icon.set_pixel_size(24);
                        b.append(&icon);
                    }

                    let name_lbl = Label::new(Some(&item.name));
                    name_lbl.add_css_class("cc-tile-label");
                    name_lbl.set_xalign(0.0);
                    name_lbl.set_hexpand(true);
                    name_lbl.set_max_width_chars(28);
                    name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
                    b.append(&name_lbl);

                    if !exists {
                        let miss_lbl = Label::new(Some("Missing"));
                        miss_lbl.add_css_class("cc-warn-text");
                        miss_lbl.set_valign(Align::Center);
                        b.append(&miss_lbl);
                    }

                    let rm_btn = Button::from_icon_name("window-close-symbolic");
                    rm_btn.add_css_class("flat");
                    rm_btn.set_valign(Align::Center);
                    {
                        let c = self.clone();
                        let id = item.id.clone();
                        rm_btn.connect_clicked(move |_| c.remove_item(&id));
                    }
                    b.append(&rm_btn);
                    b.upcast()
                }
            };

            if exists {
                if matches!(item.kind, ShelfItemKind::Url | ShelfItemKind::Text) {
                    let payload = item
                        .text_content
                        .clone()
                        .unwrap_or_else(|| item.name.clone());
                    tile_widget.set_tooltip_text(Some(&payload));

                    let drag_source = DragSource::new();
                    drag_source.set_actions(gdk::DragAction::COPY);
                    let payload_prep = payload.clone();
                    drag_source.connect_prepare(move |_src, _, _| {
                        Some(gdk::ContentProvider::for_value(&payload_prep.to_value()))
                    });
                    let c_begin = self.clone();
                    let icon_name = if item.kind == ShelfItemKind::Url {
                        "web-browser-symbolic"
                    } else {
                        "text-x-generic-symbolic"
                    };
                    drag_source.connect_drag_begin(move |src, drag| {
                        if let Some(display) = gdk::Display::default() {
                            let theme = gtk4::IconTheme::for_display(&display);
                            let icon = theme.lookup_icon(
                                icon_name,
                                &[],
                                32,
                                1,
                                gtk4::TextDirection::None,
                                gtk4::IconLookupFlags::empty(),
                            );
                            src.set_icon(Some(&icon), 16, 16);
                        }
                        c_begin.attach_drag_status(drag);
                    });
                    let c_end = self.clone();
                    drag_source.connect_drag_end(move |_, _, _| {
                        c_end.hide_drag_status();
                        c_end.drag_coord.active_source_shelf.set(None);
                    });
                    tile_widget.add_controller(drag_source);
                } else {
                    tile_widget.set_tooltip_text(Some(&item.path.display().to_string()));

                    let drag_source = DragSource::new();
                    drag_source.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE);
                    let drag_path = item.path.clone();
                    let drag_path_end = item.path.clone();
                    let c_prep = self.clone();
                    drag_source.connect_prepare(move |_src, _, _| {
                        if !drag_path.exists() {
                            c_prep.rebuild_ui();
                            (c_prep.on_changed)();
                            return None;
                        }
                        let copy_mode = c_prep.is_copy_mode();
                        c_prep.last_drag_copy.set(copy_mode);
                        let gfile = gio::File::for_path(&drag_path);
                        let file_list = gdk::FileList::from_array(&[gfile]);
                        Some(gdk::ContentProvider::for_value(&file_list.to_value()))
                    });
                    let c_begin = self.clone();
                    let file_icon_name = match item.kind {
                        ShelfItemKind::Folder => "folder-symbolic",
                        ShelfItemKind::Image => "image-x-generic-symbolic",
                        _ => "text-x-generic-symbolic",
                    };
                    drag_source.connect_drag_begin(move |src, drag| {
                        if let Some(display) = gdk::Display::default() {
                            let theme = gtk4::IconTheme::for_display(&display);
                            let icon = theme.lookup_icon(
                                file_icon_name,
                                &[],
                                32,
                                1,
                                gtk4::TextDirection::None,
                                gtk4::IconLookupFlags::empty(),
                            );
                            src.set_icon(Some(&icon), 16, 16);
                        }
                        c_begin.attach_drag_status(drag);
                    });
                    let c_end = self.clone();
                    drag_source.connect_drag_end(move |_, drag, delete_data| {
                        c_end.hide_drag_status();
                        c_end.handle_drag_end(drag, delete_data, vec![drag_path_end.clone()]);
                    });
                    tile_widget.add_controller(drag_source);
                }
            } else {
                tile_widget.set_tooltip_text(Some(&format!(
                    "No longer exists at {}",
                    item.path.display()
                )));
            }

            self.flow_box.insert(&tile_widget, -1);
        }
    }
}

/// Manages the **Drop Shelf Main Hub** (list of saved shelves with color thumbnails & timestamps,
/// opened via `Ctrl+Alt+M` or tray) and all independent floating **Shelf Card** windows.
#[derive(Clone)]
pub struct ShelfWindowController {
    app: adw::Application,
    ctx: AppContext,
    hub_window: adw::ApplicationWindow,
    hub_list: ListBox,
    shift_hint: Label,
    shelves: Rc<RefCell<Vec<ShelfCardWindow>>>,
    next_id: Rc<Cell<usize>>,
    drag_coord: DragCoordinator,
    settings_open: Rc<Cell<bool>>,
    suppress_persist: Rc<Cell<bool>>,
}

impl ShelfWindowController {
    pub fn new(
        app: &adw::Application,
        ctx: AppContext,
        on_open_settings: Rc<dyn Fn(&adw::ApplicationWindow, Rc<dyn Fn()>)>,
    ) -> Self {
        let hub_window = adw::ApplicationWindow::builder()
            .application(app)
            .title("ClipCoffer Shelves")
            .default_width(HUB_W)
            .default_height(HUB_H)
            .hide_on_close(true)
            .build();
        hub_window.add_css_class("clipcoffer-shelf");

        let root = GtkBox::new(Orientation::Vertical, 0);

        // Subtle draggable top handle
        let top_bar = GtkBox::new(Orientation::Horizontal, 4);
        top_bar.add_css_class("cc-compact-header");
        let sp_l = GtkBox::new(Orientation::Horizontal, 0);
        sp_l.set_hexpand(true);
        let pill = GtkBox::new(Orientation::Horizontal, 0);
        pill.add_css_class("cc-drag-pill");
        pill.set_valign(Align::Center);
        let sp_r = GtkBox::new(Orientation::Horizontal, 0);
        sp_r.set_hexpand(true);
        top_bar.append(&sp_l);
        top_bar.append(&pill);
        top_bar.append(&sp_r);

        let handle = WindowHandle::new();
        handle.set_child(Some(&top_bar));
        root.append(&handle);

        // Saved shelves list
        let hub_list = ListBox::new();
        hub_list.set_selection_mode(SelectionMode::None);
        hub_list.set_activate_on_single_click(true);

        let scroll = ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .child(&hub_list)
            .build();
        root.append(&scroll);

        // Bottom footer bar (Shift hint + icon-only buttons)
        let footer = GtkBox::new(Orientation::Horizontal, 6);
        footer.add_css_class("cc-hub-footer");

        let shift_hint = Label::new(Some("hold \"Shift\" while dropping to copy"));
        shift_hint.add_css_class("cc-meta");
        shift_hint.set_valign(Align::Center);
        footer.append(&shift_hint);

        let f_spacer = GtkBox::new(Orientation::Horizontal, 0);
        f_spacer.set_hexpand(true);
        footer.append(&f_spacer);

        let add_shelf_btn = Button::from_icon_name("list-add-symbolic");
        add_shelf_btn.set_tooltip_text(Some("New empty shelf card"));
        add_shelf_btn.add_css_class("flat");
        footer.append(&add_shelf_btn);

        let clear_all_btn = Button::from_icon_name("user-trash-symbolic");
        clear_all_btn.set_tooltip_text(Some("Delete all shelves"));
        clear_all_btn.add_css_class("flat");
        footer.append(&clear_all_btn);

        let settings_btn = Button::from_icon_name("emblem-system-symbolic");
        settings_btn.set_tooltip_text(Some("Settings"));
        settings_btn.add_css_class("flat");
        footer.append(&settings_btn);

        let close_hub_btn = Button::from_icon_name("window-close-symbolic");
        close_hub_btn.set_tooltip_text(Some("Hide"));
        close_hub_btn.add_css_class("flat");
        footer.append(&close_hub_btn);

        root.append(&footer);
        hub_window.set_content(Some(&root));

        let controller = Self {
            app: app.clone(),
            ctx,
            hub_window: hub_window.clone(),
            hub_list: hub_list.clone(),
            shift_hint: shift_hint.clone(),
            shelves: Rc::new(RefCell::new(Vec::new())),
            next_id: Rc::new(Cell::new(1)),
            drag_coord: DragCoordinator::default(),
            settings_open: Rc::new(Cell::new(false)),
            suppress_persist: Rc::new(Cell::new(false)),
        };

        // Clicking a saved shelf row opens its floating card window and closes the main hub
        {
            let c = controller.clone();
            hub_list.connect_row_activated(move |_, row| {
                let idx = row.index();
                if idx >= 0 {
                    let shelf = c.shelves.borrow().get(idx as usize).cloned();
                    if let Some(card) = shelf {
                        c.hub_window.set_visible(false);
                        card.show_compact();
                        card.window.present();
                        pin_shelf_cards_on_top(c.ctx.session);
                    }
                }
            });
        }

        // New empty shelf card button (+) opens a new card and closes the main hub
        {
            let c = controller.clone();
            add_shelf_btn.connect_clicked(move |_| {
                c.hub_window.set_visible(false);
                let card = c.spawn_new_card();
                card.show_compact();
                card.window.present();
                pin_shelf_cards_on_top(c.ctx.session);
            });
        }

        // Delete all shelves button (trash)
        {
            let c = controller.clone();
            clear_all_btn.connect_clicked(move |_| {
                let old: Vec<ShelfCardWindow> = c.shelves.borrow_mut().drain(..).collect();
                for card in old {
                    card.window.set_visible(false);
                    card.window.destroy();
                }
                c.persist_shelves();
                c.rebuild_hub();
            });
        }

        // Settings button opens movable settings window on top of the drop shelf
        {
            let win = hub_window.clone();
            let settings_open = controller.settings_open.clone();
            settings_btn.connect_clicked(move |_| {
                settings_open.set(true);
                let flag = settings_open.clone();
                on_open_settings(
                    &win,
                    Rc::new(move || {
                        flag.set(false);
                    }),
                );
            });
        }

        // Hide hub button
        {
            let win = hub_window.clone();
            close_hub_btn.connect_clicked(move |_| win.set_visible(false));
        }

        // Escape hides hub
        let key_ctrl = EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let win = hub_window.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    win.set_visible(false);
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        hub_window.add_controller(key_ctrl);

        // Auto-hide parent Drop Shelf Hub when it loses focus (80ms NotifyGrab-safe debounce),
        // unless the settings window is currently open on top of it.
        {
            let win_c = hub_window.clone();
            let settings_open = controller.settings_open.clone();
            let ctx_hide = controller.ctx.clone();
            hub_window.connect_is_active_notify(move |win| {
                if !win.is_active()
                    && win.is_visible()
                    && !settings_open.get()
                    && ctx_hide.settings().shelf_auto_hide
                {
                    let w2 = win_c.clone();
                    let so = settings_open.clone();
                    let ctx2 = ctx_hide.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(80), move || {
                        if !w2.is_active()
                            && w2.is_visible()
                            && !so.get()
                            && ctx2.settings().shelf_auto_hide
                        {
                            w2.set_visible(false);
                        }
                    });
                }
            });
        }

        controller.load_saved_shelves();
        controller.rebuild_hub();
        controller
    }

    /// Toggles the Drop Shelf Main Hub (`Ctrl+Alt+M` or tray).
    pub fn toggle_visibility(&self) {
        if !self.ctx.settings().shelf_enabled {
            self.hub_window.set_visible(false);
            return;
        }
        if self.hub_window.is_visible() {
            self.hub_window.set_visible(false);
        } else {
            self.rebuild_hub();
            if !self.hub_window.is_realized() {
                gtk4::prelude::WidgetExt::realize(&self.hub_window);
            }
            if let Some(display) = gdk::Display::default() {
                display.sync();
            }
            let x11_ts = prepare_x11_window_before_present(
                self.ctx.session,
                "ClipCoffer Shelves",
                false,
                (380, 440),
                &[],
            );
            if let Some(ts) = x11_ts {
                self.hub_window.present_with_time(ts);
            } else {
                self.hub_window.present();
            }
            ensure_all_windows_above_and_sticky(self.ctx.session);
        }
    }

    pub fn clear_all_shelves(&self) {
        let old: Vec<ShelfCardWindow> = self.shelves.borrow_mut().drain(..).collect();
        for card in old {
            card.window.set_visible(false);
            card.window.destroy();
        }
        self.persist_shelves();
        self.rebuild_hub();
    }

    /// Hides the hub and any open shelf cards if the shelf utility is disabled in settings,
    /// and updates the hub footer hint / prunes missing files if enabled.
    pub fn sync_enabled_state(&self) {
        let s = self.ctx.settings();
        if !s.shelf_enabled {
            self.hub_window.set_visible(false);
            for card in self.shelves.borrow().iter() {
                card.window.set_visible(false);
            }
            return;
        }
        if s.shelf_auto_prune_missing {
            for card in self.shelves.borrow().iter() {
                let before = card.items.borrow().len();
                card.items.borrow_mut().retain(shelf_item_exists);
                if card.items.borrow().len() != before {
                    card.rebuild_ui();
                }
            }
            self.persist_shelves();
        }
        self.rebuild_hub();
    }

    pub fn hide_all(&self) {
        self.hub_window.set_visible(false);
        for card in self.shelves.borrow().iter() {
            card.window.set_visible(false);
        }
    }

    pub fn is_any_visible(&self) -> bool {
        self.any_shelf_window_visible()
    }

    /// Returns true if the Main Hub or ANY floating Shelf Card window is currently visible.
    fn any_shelf_window_visible(&self) -> bool {
        self.hub_window.is_visible()
            || self
                .shelves
                .borrow()
                .iter()
                .any(|card| card.window.is_visible())
    }

    /// Triggered on drag-shake:
    /// - Disabled whenever any Drop Shelf window (hub or card) is already visible/active,
    ///   preventing accidental spawning of extra empty cards.
    /// - Otherwise spawns a fresh empty Compact Card right near `(x, y)`.
    pub fn show_at_cursor(&self, x: i16, y: i16) {
        if self.any_shelf_window_visible() {
            return;
        }
        let card = self.spawn_new_card();
        card.show_compact();
        card.window.present();
        position_shelf_near_cursor(self.ctx.session, x, y, COMPACT_W, COMPACT_H);
    }

    fn delete_shelf(&self, shelf_id: usize) {
        let mut removed = None;
        {
            let mut list = self.shelves.borrow_mut();
            if let Some(pos) = list.iter().position(|s| s.id == shelf_id) {
                removed = Some(list.remove(pos));
            }
        }
        if let Some(card) = removed {
            card.window.set_visible(false);
            card.window.destroy();
        }
        self.persist_shelves();
        self.rebuild_hub();
    }

    fn load_saved_shelves(&self) {
        let saved = self
            .ctx
            .db
            .lock()
            .ok()
            .and_then(|db| db.get_shelves().ok())
            .unwrap_or_default();
        if saved.is_empty() {
            return;
        }
        self.suppress_persist.set(true);
        let auto_prune = self.ctx.settings().shelf_auto_prune_missing;
        for mut item in saved.into_iter().rev() {
            if auto_prune {
                item.items.retain(shelf_item_exists);
            }
            let card = self.spawn_new_card();
            card.restore_saved(&item);
        }
        self.suppress_persist.set(false);
    }

    pub fn add_external_paths(&self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let existing = self.shelves.borrow().first().cloned();
        let card = match existing {
            Some(first) => first,
            None => self.spawn_new_card(),
        };
        card.add_paths(paths);
        card.show_expanded();
        card.window.present();
        pin_shelf_cards_on_top(self.ctx.session);
    }

    fn persist_shelves(&self) {
        if self.suppress_persist.get() || !self.ctx.settings().persist_shelf {
            return;
        }
        let snapshot: Vec<SavedShelf> = self
            .shelves
            .borrow()
            .iter()
            .filter_map(|card| {
                let items = card.items.borrow().clone();
                let name = card.name.borrow().clone();
                if items.is_empty() && name.is_empty() {
                    return None;
                }
                Some(SavedShelf {
                    name,
                    color_idx: card.color_idx.get(),
                    updated_at: card.updated_at.get(),
                    items,
                })
            })
            .collect();
        if let Ok(mut db) = self.ctx.db.lock() {
            let _ = db.replace_shelves(&snapshot);
        }
    }

    fn spawn_new_card(&self) -> ShelfCardWindow {
        let id = self.next_id.get();
        self.next_id.set(id + 1);

        let c_changed = self.clone();
        let on_changed: Rc<dyn Fn()> = Rc::new(move || {
            c_changed.persist_shelves();
            c_changed.rebuild_hub();
        });

        let c_empty = self.clone();
        let on_closed_empty: Rc<dyn Fn(usize)> = Rc::new(move |dead_id| {
            c_empty.delete_shelf(dead_id);
        });

        let card = ShelfCardWindow::new(
            id,
            &self.app,
            self.ctx.clone(),
            self.drag_coord.clone(),
            on_changed,
            on_closed_empty,
        );
        self.shelves.borrow_mut().insert(0, card.clone());
        self.rebuild_hub();
        card
    }

    fn rebuild_hub(&self) {
        let hint_txt = if self.ctx.settings().shelf_default_copy {
            "hold \"Shift\" while dropping to move"
        } else {
            "hold \"Shift\" while dropping to copy"
        };
        self.shift_hint.set_text(hint_txt);

        while let Some(child) = self.hub_list.first_child() {
            self.hub_list.remove(&child);
        }

        let shelves = self.shelves.borrow().clone();
        if shelves.is_empty() {
            let empty = Label::new(Some("No saved shelves yet"));
            empty.add_css_class("cc-meta");
            empty.set_margin_top(48);
            let row = ListBoxRow::builder()
                .selectable(false)
                .activatable(false)
                .child(&empty)
                .build();
            self.hub_list.append(&row);
            return;
        }

        for card in shelves {
            let row_box = GtkBox::new(Orientation::Horizontal, 12);
            row_box.add_css_class("cc-hub-row");

            // Colored thumbnail badge
            let thumb_box = GtkBox::new(Orientation::Vertical, 0);
            thumb_box.add_css_class("cc-hub-thumb");
            thumb_box.add_css_class(&format!("cc-hub-thumb-{}", card.color_idx.get()));
            thumb_box.set_valign(Align::Center);
            thumb_box.set_halign(Align::Center);

            let items = card.items.borrow();
            let missing_count = items.iter().filter(|i| !shelf_item_exists(i)).count();
            if let Some(first) = items.iter().find(|i| shelf_item_exists(i)).or_else(|| items.first()) {
                if !shelf_item_exists(first) {
                    let icon = Image::from_icon_name("dialog-warning-symbolic");
                    icon.set_pixel_size(22);
                    icon.set_vexpand(true);
                    thumb_box.append(&icon);
                } else if first.kind == ShelfItemKind::Image {
                    let pic = Picture::for_filename(&first.path);
                    pic.set_content_fit(ContentFit::Cover);
                    pic.set_can_shrink(true);
                    pic.set_size_request(36, 36);
                    thumb_box.append(&pic);
                } else {
                    let icon_name = match first.kind {
                        ShelfItemKind::Folder => "folder-symbolic",
                        ShelfItemKind::Image => "image-x-generic-symbolic",
                        ShelfItemKind::Url => "web-browser-symbolic",
                        ShelfItemKind::Text => "text-x-generic-symbolic",
                        ShelfItemKind::File => "text-x-generic-symbolic",
                    };
                    let icon = Image::from_icon_name(icon_name);
                    icon.set_pixel_size(24);
                    icon.set_vexpand(true);
                    thumb_box.append(&icon);
                }
            } else {
                let icon = Image::from_icon_name("document-send-symbolic");
                icon.set_pixel_size(22);
                icon.set_opacity(0.65);
                icon.set_vexpand(true);
                thumb_box.append(&icon);
            }
            drop(items);
            row_box.append(&thumb_box);

            // Title + relative timestamp (+ missing-file warning if any items were deleted on disk)
            let text_col = GtkBox::new(Orientation::Vertical, 2);
            text_col.set_valign(Align::Center);
            text_col.set_hexpand(true);

            let title_lbl = Label::new(Some(&card.display_title()));
            title_lbl.add_css_class("cc-preview");
            title_lbl.set_xalign(0.0);
            title_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);

            let time_lbl = Label::new(Some(&format_relative_time(card.updated_at.get())));
            time_lbl.add_css_class("cc-meta");
            time_lbl.set_xalign(0.0);

            text_col.append(&title_lbl);
            text_col.append(&time_lbl);
            if missing_count > 0 {
                let warn_text = if missing_count == 1 {
                    "⚠ 1 item no longer exists".to_string()
                } else {
                    format!("⚠ {missing_count} items no longer exist")
                };
                let warn_lbl = Label::new(Some(&warn_text));
                warn_lbl.add_css_class("cc-warn-text");
                warn_lbl.set_xalign(0.0);
                text_col.append(&warn_lbl);
            }
            row_box.append(&text_col);

            let del_btn = Button::from_icon_name("window-close-symbolic");
            del_btn.set_tooltip_text(Some("Delete shelf"));
            del_btn.add_css_class("flat");
            del_btn.set_valign(Align::Center);
            {
                let c = self.clone();
                let shelf_id = card.id;
                del_btn.connect_clicked(move |_| c.delete_shelf(shelf_id));
            }
            row_box.append(&del_btn);

            // Allow dropping files directly onto a saved shelf row in the hub
            // (never allow self-drops or duplicates, and never trigger MOVE deletion)
            let row_drop = DropTarget::new(
                gdk::FileList::static_type(),
                gdk::DragAction::COPY | gdk::DragAction::MOVE,
            );
            let card_c = card.clone();
            let coord_enter = self.drag_coord.clone();
            let target_id = card.id;
            row_drop.connect_enter(move |_, _, _| {
                if coord_enter.active_source_shelf.get() == Some(target_id) {
                    return gdk::DragAction::empty();
                }
                gdk::DragAction::COPY
            });
            let coord_drop = self.drag_coord.clone();
            row_drop.connect_drop(move |_, value, _, _| {
                if let Some(src_id) = coord_drop.active_source_shelf.get() {
                    coord_drop.dropped_internally.set(true);
                    if src_id == card_c.id {
                        return false;
                    }
                }
                if let Ok(file_list) = value.get::<gdk::FileList>() {
                    let paths: Vec<PathBuf> = file_list
                        .files()
                        .into_iter()
                        .filter_map(|f| f.path())
                        .collect();
                    if !paths.is_empty() {
                        return card_c.add_paths(paths) > 0;
                    }
                }
                false
            });
            row_box.add_controller(row_drop);

            let row = ListBoxRow::builder().child(&row_box).build();
            self.hub_list.append(&row);
        }
    }
}

fn format_relative_time(ts_millis: i64) -> String {
    let Some(dt) = DateTime::<Utc>::from_timestamp_millis(ts_millis) else {
        return String::new();
    };
    let delta = Utc::now().signed_duration_since(dt);
    let secs = delta.num_seconds().max(0);
    if secs < 60 {
        "Just now".to_string()
    } else if secs < 3600 {
        let mins = secs / 60;
        if mins == 1 {
            "1 minute ago".to_string()
        } else {
            format!("{mins} minutes ago")
        }
    } else if secs < 86_400 {
        let hrs = secs / 3600;
        if hrs == 1 {
            "1 hour ago".to_string()
        } else {
            format!("{hrs} hours ago")
        }
    } else {
        let days = secs / 86_400;
        if days == 1 {
            "1 day ago".to_string()
        } else {
            format!("{days} days ago")
        }
    }
}

/// Checks `/proc/*/fd` to see if any process currently has `target` (or a file inside it,
/// if `target` is a directory) open. Prevents deleting a source file while a file manager
/// is still asynchronously copying it across filesystems.
fn is_path_open_by_any_process(target: &std::path::Path) -> bool {
    let canonical = std::fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    let Ok(proc_entries) = std::fs::read_dir("/proc") else {
        return false;
    };
    let my_pid = std::process::id().to_string();
    for entry in proc_entries.flatten() {
        let fname = entry.file_name();
        let Some(pid_str) = fname.to_str() else {
            continue;
        };
        if pid_str == my_pid || !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let fd_dir = entry.path().join("fd");
        let Ok(fds) = std::fs::read_dir(fd_dir) else {
            continue;
        };
        for fd in fds.flatten() {
            if let Ok(link) = std::fs::read_link(fd.path()) {
                if link == canonical || link == target || link.starts_with(&canonical) {
                    return true;
                }
            }
        }
    }
    false
}

/// Returns `true` ONLY if the drop target X11 window is a recognized file manager or desktop
/// surface AND is NOT displaying the same directory that `source_path` already resides in.
/// Prevents data loss when dropping onto the same directory, browsers, editors, or ClipCoffer.
fn is_safe_file_manager_move_target(
    source_path: &std::path::Path,
    wm_class: &str,
    wm_title: &str,
) -> bool {
    let cls = wm_class.to_ascii_lowercase();
    if cls.contains("clipcoffer") {
        return false;
    }

    let is_desktop = cls == "desktop"
        || cls.contains("ding")
        || cls.contains("gjs")
        || wm_title.starts_with("@!");
    let is_file_manager = is_desktop
        || cls.contains("nautilus")
        || cls.contains("nemo")
        || cls.contains("thunar")
        || cls.contains("dolphin")
        || cls.contains("pcmanfm")
        || cls.contains("caja");
    if !is_file_manager {
        return false;
    }

    let Some(parent) = source_path.parent() else {
        return false;
    };
    let parent_canon = std::fs::canonicalize(parent).unwrap_or_else(|_| parent.to_path_buf());

    let home_dir = std::env::var_os("HOME").map(PathBuf::from);
    let desktop_dir = home_dir.as_ref().map(|h| h.join("Desktop"));

    // 1) Dropping onto the Desktop when the item is already on the Desktop -> SAME DIRECTORY!
    if is_desktop {
        if let Some(ref desk) = desktop_dir {
            let desk_canon = std::fs::canonicalize(desk).unwrap_or_else(|_| desk.clone());
            if parent_canon == desk_canon {
                return false;
            }
        }
        return true;
    }

    // 2) Dropping onto a File Manager window whose title matches the item's parent folder -> SAME DIRECTORY!
    let clean_title = wm_title
        .trim()
        .trim_end_matches(" — Files")
        .trim_end_matches(" - Files")
        .trim_end_matches(" — Dolphin")
        .trim_end_matches(" - Thunar")
        .trim();

    if let Some(parent_name) = parent_canon.file_name().and_then(|n| n.to_str()) {
        if clean_title.eq_ignore_ascii_case(parent_name) {
            return false;
        }
    }
    if let Some(ref home) = home_dir {
        let home_canon = std::fs::canonicalize(home).unwrap_or_else(|_| home.clone());
        if parent_canon == home_canon && clean_title.eq_ignore_ascii_case("Home") {
            return false;
        }
    }

    true
}

impl ShelfCardWindow {
    fn copy_all_paths_to_clipboard(&self) {
        let lines: Vec<String> = self
            .items
            .borrow()
            .iter()
            .map(|i| {
                if let Some(ref txt) = i.text_content {
                    txt.clone()
                } else {
                    i.path.display().to_string()
                }
            })
            .collect();
        if lines.is_empty() {
            return;
        }
        let joined = lines.join("\n");
        self.ctx.write_guard.mark_written(joined.as_bytes());
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(&joined);
        }
        tracing::info!("Copied {} shelf item path(s)/text to clipboard", lines.len());
    }

    fn compress_shelf_items(&self, format: ArchiveFormat) {
        let paths: Vec<PathBuf> = self
            .items
            .borrow()
            .iter()
            .filter(|i| i.path.exists())
            .map(|i| i.path.clone())
            .collect();
        if paths.is_empty() {
            tracing::warn!("Shelf compression skipped: no local files on card");
            return;
        }

        let staging = shelf_staging_dir();
        let _ = std::fs::create_dir_all(&staging);
        let stamp = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let out_path = staging.join(format!("clipcoffer_shelf_{stamp}.{}", format.extension()));

        let c_bg = self.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let res = compress_paths(&paths, &out_path, format);
            let _ = tx.send(res);
        });

        glib::timeout_add_local(std::time::Duration::from_millis(40), move || match rx.try_recv() {
            Ok(Ok(archive_path)) => {
                c_bg.add_paths(vec![archive_path]);
                glib::ControlFlow::Break
            }
            Ok(Err(err)) => {
                tracing::error!("Shelf archive creation failed: {err}");
                glib::ControlFlow::Break
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
        });
    }

    fn open_image_resize_dialog(&self, app: &adw::Application) {
        let images: Vec<PathBuf> = self
            .items
            .borrow()
            .iter()
            .filter(|i| i.kind == ShelfItemKind::Image && i.path.exists())
            .map(|i| i.path.clone())
            .collect();
        if images.is_empty() {
            tracing::info!("Shelf Resize/Convert skipped: no images on card");
            return;
        }

        let dlg = adw::ApplicationWindow::builder()
            .application(app)
            .transient_for(&self.window)
            .modal(true)
            .title("Resize & Convert Shelf Images")
            .default_width(380)
            .default_height(260)
            .resizable(false)
            .build();
        dlg.add_css_class("clipcoffer-main");

        let key_ctrl = EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let d_esc = dlg.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    d_esc.close();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        dlg.add_controller(key_ctrl);

        let surface = GtkBox::new(Orientation::Vertical, 0);
        surface.add_css_class("cc-dialog-surface");

        let root = GtkBox::new(Orientation::Vertical, 10);
        root.set_vexpand(true);
        root.set_hexpand(true);
        root.set_margin_top(14);
        root.set_margin_bottom(14);
        root.set_margin_start(14);
        root.set_margin_end(14);

        let info = Label::new(Some(&format!("Processing {} image(s) from shelf", images.len())));
        info.add_css_class("cc-title");
        info.set_halign(Align::Start);
        root.append(&info);

        let scale_dd = gtk4::DropDown::new(
            Some(gtk4::StringList::new(&["100% (Original)", "75%", "50%", "25%"])),
            gtk4::Expression::NONE,
        );
        scale_dd.set_selected(2); // 50% default

        let fmt_dd = gtk4::DropDown::new(
            Some(gtk4::StringList::new(&["WebP (Modern)", "JPEG (Compressed)", "PNG (Lossless)"])),
            gtk4::Expression::NONE,
        );
        fmt_dd.set_selected(0);

        let quality_adj = gtk4::Adjustment::new(82.0, 20.0, 100.0, 5.0, 10.0, 0.0);
        let quality_scale = gtk4::Scale::new(Orientation::Horizontal, Some(&quality_adj));
        quality_scale.set_draw_value(true);
        quality_scale.set_digits(0);

        let r1 = GtkBox::new(Orientation::Horizontal, 8);
        r1.append(&Label::new(Some("Scale:")));
        scale_dd.set_hexpand(true);
        r1.append(&scale_dd);
        root.append(&r1);

        let r2 = GtkBox::new(Orientation::Horizontal, 8);
        r2.append(&Label::new(Some("Format:")));
        fmt_dd.set_hexpand(true);
        r2.append(&fmt_dd);
        root.append(&r2);

        let r3 = GtkBox::new(Orientation::Horizontal, 8);
        let quality_lbl = Label::new(Some("Quality (WebP):"));
        r3.append(&quality_lbl);
        quality_scale.set_hexpand(true);
        r3.append(&quality_scale);
        root.append(&r3);

        {
            let ql = quality_lbl.clone();
            let qs = quality_scale.clone();
            fmt_dd.connect_selected_notify(move |dd| match dd.selected() {
                1 => {
                    ql.set_label("Quality (JPEG):");
                    qs.set_sensitive(true);
                }
                2 => {
                    ql.set_label("Lossless (PNG):");
                    qs.set_sensitive(false);
                }
                _ => {
                    ql.set_label("Quality (WebP):");
                    qs.set_sensitive(true);
                }
            });
        }

        let orig_total_bytes: u64 = images
            .iter()
            .filter_map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
            .sum();
        let size_lbl = Label::new(Some(&format!(
            "Original total: {} KB  •  Click Calculate Size or Process",
            (orig_total_bytes + 1023) / 1024
        )));
        size_lbl.add_css_class("cc-meta");
        size_lbl.set_halign(Align::Start);
        root.append(&size_lbl);

        let footer = GtkBox::new(Orientation::Horizontal, 8);
        footer.set_halign(Align::End);
        let calc_btn = Button::with_label("Calculate Size");
        calc_btn.add_css_class("flat");
        let cancel_btn = Button::with_label("Close");
        let run_btn = Button::with_label("Process & Add to Shelf");
        run_btn.add_css_class("suggested-action");
        footer.append(&calc_btn);
        footer.append(&cancel_btn);
        footer.append(&run_btn);
        root.append(&footer);

        surface.append(&root);
        dlg.set_content(Some(&surface));

        {
            let d = dlg.clone();
            cancel_btn.connect_clicked(move |_| d.close());
        }
        {
            let sdd = scale_dd.clone();
            let fdd = fmt_dd.clone();
            let qadj = quality_adj.clone();
            let imgs = images.clone();
            let sl = size_lbl.clone();
            calc_btn.connect_clicked(move |_| {
                let scale_pct = match sdd.selected() {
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
                let opts = ImageProcessOptions {
                    scale_percent: scale_pct,
                    format,
                    quality: qadj.value().round() as u8,
                    ..Default::default()
                };
                sl.set_text("Calculating final size…");
                let imgs_bg = imgs.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let mut final_total: u64 = 0;
                    for src in imgs_bg {
                        if let Ok(raw) = std::fs::read(&src) {
                            if let Ok((out, _)) = process_image_bytes(&raw, &opts) {
                                final_total += out.len() as u64;
                            }
                        }
                    }
                    let _ = tx.send(final_total);
                });
                let sl_done = sl.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
                    match rx.try_recv() {
                        Ok(final_total) => {
                            let orig_kb = (orig_total_bytes + 1023) / 1024;
                            let new_kb = (final_total + 1023) / 1024;
                            let pct = if orig_total_bytes > 0 {
                                100i64 - ((final_total as i64 * 100) / orig_total_bytes as i64)
                            } else {
                                0
                            };
                            sl_done.set_text(&format!(
                                "Estimated final size: {orig_kb} KB → {new_kb} KB ({pct:+}%)"
                            ));
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            glib::ControlFlow::Break
                        }
                    }
                });
            });
        }
        {
            let c_bg = self.clone();
            let sl = size_lbl.clone();
            let cb = cancel_btn.clone();
            run_btn.connect_clicked(move |_| {
                let scale_pct = match scale_dd.selected() {
                    1 => Some(75),
                    2 => Some(50),
                    3 => Some(25),
                    _ => None,
                };
                let format = match fmt_dd.selected() {
                    1 => ImageOutputFormat::Jpeg,
                    2 => ImageOutputFormat::Png,
                    _ => ImageOutputFormat::Webp,
                };
                let quality = quality_adj.value().round() as u8;
                let opts = ImageProcessOptions {
                    scale_percent: scale_pct,
                    format,
                    quality,
                    ..Default::default()
                };
                sl.set_text("Compressing & saving…");
                let imgs = images.clone();
                let staging = shelf_staging_dir();
                let _ = std::fs::create_dir_all(&staging);
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let mut outputs = Vec::new();
                    let mut final_total: u64 = 0;
                    for src in imgs {
                        let stem = src
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("image");
                        let dst = staging.join(format!(
                            "{stem}_converted_{}.{}",
                            chrono::Utc::now().timestamp_millis(),
                            format.extension()
                        ));
                        match process_image_file(&src, &dst, &opts) {
                            Ok(summary) => {
                                final_total += summary.new_bytes;
                                outputs.push(summary.output_path);
                            }
                            Err(err) => {
                                tracing::error!("Image convert failed for {}: {err}", src.display())
                            }
                        }
                    }
                    let _ = tx.send((outputs, final_total));
                });

                let c_done = c_bg.clone();
                let sl_done = sl.clone();
                let cb_done = cb.clone();
                glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
                    match rx.try_recv() {
                        Ok((outputs, final_total)) => {
                            let count = outputs.len();
                            if !outputs.is_empty() {
                                c_done.add_paths(outputs);
                            }
                            let orig_kb = (orig_total_bytes + 1023) / 1024;
                            let new_kb = (final_total + 1023) / 1024;
                            let pct = if orig_total_bytes > 0 {
                                100i64 - ((final_total as i64 * 100) / orig_total_bytes as i64)
                            } else {
                                0
                            };
                            sl_done.set_text(&format!(
                                "Saved {count} file(s)! Final size: {orig_kb} KB → {new_kb} KB ({pct:+}%)"
                            ));
                            cb_done.set_label("Done");
                            glib::ControlFlow::Break
                        }
                        Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                            glib::ControlFlow::Break
                        }
                    }
                });
            });
        }

        gtk4::prelude::WidgetExt::realize(&dlg);
        if let Some(display) = gdk::Display::default() {
            display.sync();
        }
        let x11_ts = prepare_x11_window_before_present(
            self.ctx.session,
            "Resize & Convert Shelf Images",
            false,
            (380, 260),
            &[],
        );
        if let Some(ts) = x11_ts {
            dlg.present_with_time(ts);
        } else {
            dlg.present();
        }
        ensure_all_windows_above_and_sticky(self.ctx.session);
    }

    fn handle_dropped_web_url(&self, url_str: String) {
        let c_bg = self.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let is_image = extract_image_url_from_drop(&url_str).is_some()
                || ureq::head(&url_str)
                    .timeout(std::time::Duration::from_secs(3))
                    .call()
                    .ok()
                    .is_some_and(|r| r.content_type().to_ascii_lowercase().starts_with("image/"));
            if is_image {
                match download_browser_image(&url_str) {
                    Ok(path) => {
                        let _ = tx.send(Ok(path));
                        return;
                    }
                    Err(err) => {
                        tracing::warn!("Browser image download failed for {url_str}: {err}");
                    }
                }
            }
            let _ = tx.send(Err(url_str));
        });
        glib::timeout_add_local(std::time::Duration::from_millis(40), move || {
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    c_bg.add_paths(vec![path]);
                    glib::ControlFlow::Break
                }
                Ok(Err(url_only)) => {
                    let item = ShelfItem::from_url(url_only);
                    c_bg.items.borrow_mut().push(item);
                    c_bg.touch();
                    c_bg.rebuild_ui();
                    (c_bg.on_changed)();
                    glib::ControlFlow::Break
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => glib::ControlFlow::Continue,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => glib::ControlFlow::Break,
            }
        });
    }
}

fn shelf_item_exists(item: &ShelfItem) -> bool {
    matches!(item.kind, ShelfItemKind::Url | ShelfItemKind::Text) || item.path.exists()
}

fn shelf_staging_dir() -> PathBuf {
    app_data_dir().join("shelf_staging")
}

fn extract_image_url_from_drop(raw: &str) -> Option<String> {
    // Direct image URL
    if (raw.starts_with("http://") || raw.starts_with("https://")) && !raw.contains('\n') {
        let lower = raw.to_ascii_lowercase();
        let path_part = lower.split('?').next().unwrap_or(&lower);
        if [".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"]
            .iter()
            .any(|ext| path_part.ends_with(ext))
        {
            return Some(raw.to_string());
        }
    }
    // HTML <img ... src="https://..."> or src="data:image/..."
    if let Some(idx) = raw.find("src=\"") {
        let rest = &raw[idx + 5..];
        if let Some(end) = rest.find('"') {
            let candidate = &rest[..end];
            if candidate.starts_with("http://")
                || candidate.starts_with("https://")
                || candidate.starts_with("data:image/")
            {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

fn download_browser_image(url_str: &str) -> Result<PathBuf, String> {
    let resp = ureq::get(url_str)
        .timeout(std::time::Duration::from_secs(20))
        .call()
        .map_err(|e| e.to_string())?;
    let content_type = resp.content_type().to_ascii_lowercase();
    let ext = if content_type.contains("jpeg") || content_type.contains("jpg") {
        "jpg"
    } else if content_type.contains("webp") {
        "webp"
    } else if content_type.contains("gif") {
        "gif"
    } else {
        "png"
    };
    let mut bytes = Vec::new();
    use std::io::Read as _;
    resp.into_reader()
        .take(25 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    let staging = shelf_staging_dir();
    std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let dest = staging.join(format!(
        "web_img_{}.{ext}",
        chrono::Utc::now().timestamp_millis()
    ));
    std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
    tracing::info!("Downloaded browser image ({} bytes) -> {}", bytes.len(), dest.display());
    Ok(dest)
}

fn open_in_distro_terminal(dir: &std::path::Path) {
    let candidates: &[(&str, &[&str])] = &[
        ("xdg-terminal-exec", &[]),
        ("gnome-terminal", &["--working-directory"]),
        ("konsole", &["--workdir"]),
        ("xfce4-terminal", &["--working-directory"]),
        ("kitty", &["--directory"]),
        ("alacritty", &["--working-directory"]),
        ("wezterm", &["start", "--cwd"]),
        ("x-terminal-emulator", &[]),
    ];
    for (bin, args) in candidates {
        if std::process::Command::new("which")
            .arg(bin)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
        {
            let mut cmd = std::process::Command::new(bin);
            if args.is_empty() {
                cmd.current_dir(dir);
            } else {
                cmd.args(*args).arg(dir);
            }
            if cmd.spawn().is_ok() {
                tracing::info!("Opened terminal '{bin}' at {}", dir.display());
                return;
            }
        }
    }
    tracing::warn!("No supported Linux terminal emulator found on PATH");
}

fn share_via_kde_connect(paths: &[PathBuf]) {
    let Ok(out) = std::process::Command::new("kdeconnect-cli")
        .args(["--list-available", "--id-only"])
        .output()
    else {
        return;
    };
    let device_id = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if device_id.is_empty() {
        tracing::warn!("KDE Connect: no reachable paired device found");
        return;
    }
    for p in paths {
        let _ = std::process::Command::new("kdeconnect-cli")
            .args(["-d", &device_id, "--share"])
            .arg(p)
            .status();
    }
    tracing::info!("Shared {} file(s) via KDE Connect to device {device_id}", paths.len());
}
