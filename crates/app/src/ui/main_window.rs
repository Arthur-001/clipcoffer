use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use chrono::{DateTime, Local, Utc};
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DragSource, DropTarget, Entry, EventControllerKey,
    FileDialog, FileFilter, Image, Label, ListBox, ListBoxRow, Orientation, Picture,
    ScrolledWindow, SearchEntry, SelectionMode, Stack, TextView, ToggleButton, WrapMode,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::content::{extract_url_domain, fuzzy_filter_items, parse_color_rgb};
use clipcoffer_core::{
    ClipboardItem, ClipboardItemType, NewReplacementItem, PinUpdate, ReplacementItem, APP_NAME,
};
use clipcoffer_platform::hotkeys::{
    activate_x11_window_by_title, center_window_on_x11_if_origin,
    ensure_all_windows_above_and_sticky, prepare_x11_window_before_present,
};
use clipcoffer_platform::paste::simulate_paste;

use crate::state::AppContext;
use crate::ui::ocr_overlay::open_ocr_result_dialog;
use crate::ui::preview_dialog::open_preview_dialog;
use crate::ui::symbols_picker::build_symbols_picker_widget;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HistoryTypeFilter {
    All,
    Text,
    Images,
    Links,
    Colors,
    Files,
}

const INITIAL_HISTORY_BATCH: usize = 40;
const HISTORY_PAGE_BATCH: usize = 30;

pub const ICON_32_PNG: &[u8] = include_bytes!("../../../../assets/icons/clipcoffer-32.png");

#[derive(Clone)]
pub struct MainWindowController {
    pub window: adw::ApplicationWindow,
    app: adw::Application,
    search_entry: SearchEntry,
    history_list: ListBox,
    history_scroll: ScrolledWindow,
    replacements_list: ListBox,
    stack: Stack,
    symbols_tab: ToggleButton,
    collection_menu_btn: gtk4::MenuButton,
    collection_popover: gtk4::Popover,
    collection_popover_box: GtkBox,
    move_to_popover: gtk4::Popover,
    move_to_popover_box: GtkBox,
    collection_edit_bar: GtkBox,
    col_entry: Entry,
    col_save_btn: Button,
    editing_collection_id: Rc<Cell<Option<i64>>>,
    multi_bar: GtkBox,
    multi_preview_box: GtkBox,
    merge_nl_btn: Button,
    merge_comma_btn: Button,
    stack_hud: GtkBox,
    stack_hud_lbl: Label,
    toast_overlay: adw::ToastOverlay,
    ctx: AppContext,
    revealed_secrets: Rc<RefCell<HashSet<i64>>>,
    current_items: Rc<RefCell<Vec<ClipboardItem>>>,
    quick_replacements: Rc<RefCell<Vec<ReplacementItem>>>,
    rendered_history_count: Rc<Cell<usize>>,
    current_replacements: Rc<RefCell<Vec<ReplacementItem>>>,
    image_cache: Rc<RefCell<HashMap<(String, i32), (gdk::Texture, i32, i32)>>>,
    thumb_tx: tokio::sync::mpsc::UnboundedSender<(String, i32, Vec<u8>, i32, i32)>,
    history_dirty: Rc<Cell<bool>>,
    replacements_dirty: Rc<Cell<bool>>,
    suppress_search_reload: Rc<Cell<bool>>,
    suppress_auto_hide: Rc<Cell<bool>>,
    last_configured_size: Rc<Cell<(i32, i32)>>,
    type_filter: Rc<Cell<HistoryTypeFilter>>,
    collection_filter: Rc<Cell<Option<i64>>>,
    collection_ids: Rc<RefCell<Vec<Option<i64>>>>,
    multi_select_mode: Rc<Cell<bool>>,
    selected_ids: Rc<RefCell<Vec<String>>>,
    selection_cards: Rc<RefCell<Vec<(String, GtkBox, Label)>>>,
    paste_stack: Rc<RefCell<Vec<ClipboardItem>>>,
}

impl MainWindowController {
    pub fn new(
        app: &adw::Application,
        ctx: AppContext,
        on_toggle_shelf: Rc<dyn Fn()>,
        on_open_settings: Rc<dyn Fn()>,
        on_live_ocr: Rc<dyn Fn()>,
        on_pick_color: Rc<dyn Fn()>,
    ) -> Self {
        let settings = ctx.settings();

        let initial_w = settings.window_width.max(460);
        let initial_h = settings.window_height.max(480);
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(APP_NAME)
            .default_width(initial_w)
            .default_height(initial_h)
            .hide_on_close(true)
            .build();
        window.add_css_class("clipcoffer-main");

        let toast_overlay = adw::ToastOverlay::new();
        let root_box = GtkBox::new(Orientation::Vertical, 0);
        root_box.add_css_class("cc-main-surface");

        // --- Header Bar ---
        let header = GtkBox::new(Orientation::Horizontal, 8);
        header.add_css_class("cc-header");

        // Embedded icon + Title
        let brand_box = GtkBox::new(Orientation::Horizontal, 8);
        if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from_static(ICON_32_PNG)) {
            let icon = Image::from_paintable(Some(&tex));
            icon.set_pixel_size(22);
            brand_box.append(&icon);
        }
        let title_row = GtkBox::new(Orientation::Horizontal, 5);
        let title_lbl = Label::new(Some(APP_NAME));
        title_lbl.add_css_class("cc-title");
        title_row.append(&title_lbl);

        let version_lbl = Label::new(Some(&format!("(v{})", env!("CARGO_PKG_VERSION"))));
        version_lbl.add_css_class("cc-version");
        version_lbl.set_valign(Align::Center);
        title_row.append(&version_lbl);
        brand_box.append(&title_row);
        header.append(&brand_box);

        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);

        // View Switcher (History | Replacements | Symbols)
        let history_tab = ToggleButton::with_label("History");
        history_tab.set_active(true);
        history_tab.add_css_class("flat");

        let repl_tab = ToggleButton::with_label("Replacements");
        repl_tab.set_group(Some(&history_tab));
        repl_tab.add_css_class("flat");

        let symbols_tab = ToggleButton::with_label("Symbols");
        symbols_tab.set_group(Some(&history_tab));
        symbols_tab.add_css_class("flat");
        symbols_tab.set_tooltip_text(Some("Emoji & Math Symbols"));

        header.append(&history_tab);
        header.append(&repl_tab);
        header.append(&symbols_tab);

        // Live Screen OCR button ("OCR" text label, no icon)
        let ocr_btn = Button::with_label("OCR");
        ocr_btn.set_tooltip_text(Some("Live Screen OCR (Extract Text)"));
        ocr_btn.add_css_class("flat");
        header.append(&ocr_btn);

        // On-Screen Color Picker button
        let color_btn = Button::from_icon_name("color-select-symbolic");
        color_btn.set_tooltip_text(Some("On-Screen Color Picker (HEX / RGB)"));
        color_btn.add_css_class("flat");
        header.append(&color_btn);

        // Shelf button
        let shelf_btn = Button::from_icon_name("folder-drag-accept-symbolic");
        shelf_btn.set_tooltip_text(Some("Toggle Drag-Drop Shelf"));
        shelf_btn.add_css_class("flat");
        header.append(&shelf_btn);

        // Settings button
        let settings_btn = Button::from_icon_name("emblem-system-symbolic");
        settings_btn.set_tooltip_text(Some("Settings"));
        settings_btn.add_css_class("flat");
        header.append(&settings_btn);

        // Close / Hide button
        let close_btn = Button::from_icon_name("window-close-symbolic");
        close_btn.set_tooltip_text(Some("Hide (Esc)"));
        close_btn.add_css_class("flat");
        header.append(&close_btn);

        root_box.append(&header);

        // --- Search Bar ---
        let search_wrap = GtkBox::new(Orientation::Horizontal, 8);
        search_wrap.set_margin_top(10);
        search_wrap.set_margin_bottom(6);
        search_wrap.set_margin_start(12);
        search_wrap.set_margin_end(12);

        let search_entry = SearchEntry::new();
        search_entry.set_hexpand(true);
        search_entry.set_placeholder_text(Some(
            "Fuzzy search history, OCR text & shortcuts (Alt+1..9 quick paste)",
        ));
        search_entry.add_css_class("cc-search");
        search_wrap.append(&search_entry);
        root_box.append(&search_wrap);

        // --- Type Filter Pills + Collection Dropdown ---
        let filter_row = GtkBox::new(Orientation::Horizontal, 4);
        filter_row.set_margin_start(12);
        filter_row.set_margin_end(12);
        filter_row.set_margin_bottom(6);

        let filter_pills_box = GtkBox::new(Orientation::Horizontal, 3);
        let filter_defs: &[(&str, HistoryTypeFilter)] = &[
            ("All", HistoryTypeFilter::All),
            ("Text", HistoryTypeFilter::Text),
            ("Images", HistoryTypeFilter::Images),
            ("Links", HistoryTypeFilter::Links),
            ("Colors", HistoryTypeFilter::Colors),
            ("Files", HistoryTypeFilter::Files),
        ];
        let mut filter_buttons: Vec<(ToggleButton, HistoryTypeFilter)> = Vec::new();
        for (idx, &(label, kind)) in filter_defs.iter().enumerate() {
            let tb = ToggleButton::with_label(label);
            tb.add_css_class("flat");
            tb.add_css_class("cc-chip");
            if idx == 0 {
                tb.set_active(true);
            } else if let Some((first, _)) = filter_buttons.first() {
                tb.set_group(Some(first));
            }
            filter_pills_box.append(&tb);
            filter_buttons.push((tb, kind));
        }

        let filter_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .hexpand(true)
            .child(&filter_pills_box)
            .build();
        filter_row.append(&filter_scroll);

        let collection_popover_box = GtkBox::new(Orientation::Vertical, 4);
        collection_popover_box.set_margin_top(6);
        collection_popover_box.set_margin_bottom(6);
        collection_popover_box.set_margin_start(6);
        collection_popover_box.set_margin_end(6);
        let collection_popover = gtk4::Popover::builder()
            .child(&collection_popover_box)
            .build();
        let collection_menu_btn = gtk4::MenuButton::builder()
            .label("All Collections")
            .popover(&collection_popover)
            .build();
        collection_menu_btn.add_css_class("flat");
        collection_menu_btn.add_css_class("cc-chip");
        collection_menu_btn.set_tooltip_text(Some("Collections (Filter, Create, Rename, Delete)"));
        filter_row.append(&collection_menu_btn);

        // Multi-Select toggle button (under search bar, History tab only)
        let select_btn = ToggleButton::with_label("Select");
        select_btn.set_tooltip_text(Some("Multi-Select (Merge / Move / Paste Stack)"));
        select_btn.add_css_class("flat");
        select_btn.add_css_class("cc-chip");
        filter_row.append(&select_btn);

        // Clear unpinned history button (History tab only, right of Select)
        let clear_btn = Button::from_icon_name("user-trash-symbolic");
        clear_btn.set_tooltip_text(Some("Clear unpinned history"));
        clear_btn.add_css_class("flat");
        filter_row.append(&clear_btn);

        root_box.append(&filter_row);

        // --- Inline Collection Create / Rename Bar (stays inside main window, never steals focus) ---
        let collection_edit_bar = GtkBox::new(Orientation::Horizontal, 6);
        collection_edit_bar.set_margin_start(12);
        collection_edit_bar.set_margin_end(12);
        collection_edit_bar.set_margin_bottom(6);
        collection_edit_bar.set_visible(false);

        let col_entry = Entry::builder()
            .placeholder_text("Collection name (e.g. Work, Code, Links)…")
            .hexpand(true)
            .build();
        let col_save_btn = Button::with_label("Create");
        col_save_btn.add_css_class("suggested-action");
        let col_cancel_btn = Button::with_label("Cancel");
        col_cancel_btn.add_css_class("flat");
        collection_edit_bar.append(&col_entry);
        collection_edit_bar.append(&col_save_btn);
        collection_edit_bar.append(&col_cancel_btn);
        root_box.append(&collection_edit_bar);

        // --- Sequential Paste Stack HUD Banner ---
        let stack_hud = GtkBox::new(Orientation::Horizontal, 8);
        stack_hud.set_margin_start(12);
        stack_hud.set_margin_end(12);
        stack_hud.set_margin_bottom(4);
        stack_hud.add_css_class("cc-card");
        stack_hud.set_visible(false);

        let stack_hud_lbl = Label::new(None);
        stack_hud_lbl.set_hexpand(true);
        stack_hud_lbl.set_halign(Align::Start);
        let stack_next_btn = Button::with_label("Paste Next");
        stack_next_btn.add_css_class("suggested-action");
        let stack_stop_btn = Button::with_label("Stop");
        stack_stop_btn.add_css_class("flat");
        stack_hud.append(&stack_hud_lbl);
        stack_hud.append(&stack_next_btn);
        stack_hud.append(&stack_stop_btn);
        root_box.append(&stack_hud);

        // --- Stack: History, Replacements & Symbols ---
        let stack = Stack::new();
        stack.set_vexpand(true);
        stack.set_hhomogeneous(false);
        stack.set_vhomogeneous(false);

        // 1) Batched History List (initial 40 rows pre-built while hidden so Frame 1 is
        //    single-pass synchronous with zero ListView multi-frame layout flash; additional
        //    items stream smoothly on scroll)
        let history_list = ListBox::new();
        history_list.set_selection_mode(SelectionMode::Single);
        history_list.set_activate_on_single_click(true);

        let history_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .child(&history_list)
            .build();
        stack.add_named(&history_scroll, Some("history"));

        // 2) Replacements Panel (Multi-line Add form + List)
        let repl_container = GtkBox::new(Orientation::Vertical, 6);

        let add_form = GtkBox::new(Orientation::Vertical, 6);
        add_form.set_margin_start(12);
        add_form.set_margin_end(12);
        add_form.set_margin_top(4);
        add_form.set_margin_bottom(4);

        let add_top_bar = GtkBox::new(Orientation::Horizontal, 6);
        let shortcut_entry = Entry::builder()
            .placeholder_text("Shortcut")
            .hexpand(true)
            .build();
        let secret_check = CheckButton::with_label("Secret");
        let add_repl_btn = Button::with_label("Add");
        add_repl_btn.add_css_class("suggested-action");

        add_top_bar.append(&shortcut_entry);
        add_top_bar.append(&secret_check);
        add_top_bar.append(&add_repl_btn);
        add_form.append(&add_top_bar);

        let value_view = TextView::builder()
            .wrap_mode(WrapMode::WordChar)
            .accepts_tab(false)
            .left_margin(6)
            .right_margin(6)
            .top_margin(4)
            .bottom_margin(4)
            .build();
        value_view.add_css_class("cc-textarea");
        value_view.set_tooltip_text(Some("Enter or paste multi-line replacement text or secret…"));

        let value_scroll = ScrolledWindow::builder()
            .min_content_height(96)
            .max_content_height(160)
            .hexpand(true)
            .child(&value_view)
            .build();
        value_scroll.add_css_class("cc-textarea-wrap");
        add_form.append(&value_scroll);
        repl_container.append(&add_form);

        let replacements_list = ListBox::new();
        replacements_list.set_selection_mode(SelectionMode::Single);
        replacements_list.set_activate_on_single_click(true);
        let repl_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .vscrollbar_policy(gtk4::PolicyType::Automatic)
            .vexpand(true)
            .hexpand(true)
            .child(&replacements_list)
            .build();
        repl_container.append(&repl_scroll);
        stack.add_named(&repl_container, Some("replacements"));

        root_box.append(&stack);

        // Footer hint bar
        let footer = GtkBox::new(Orientation::Horizontal, 12);
        footer.set_margin_start(14);
        footer.set_margin_end(14);
        footer.set_margin_top(6);
        footer.set_margin_bottom(8);
        let hint = Label::new(Some(
            "Enter: Copy & Paste  •  Drag pinned items to reorder  •  Esc: Hide",
        ));
        hint.add_css_class("cc-meta");
        footer.append(&hint);
        // --- Multi-Select Bottom Action Panel (Merge Flow Preview + Actions) ---
        let multi_bar = GtkBox::new(Orientation::Vertical, 6);
        multi_bar.add_css_class("cc-multi-panel");
        multi_bar.set_visible(false);

        let multi_preview_scroll = ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Automatic)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .min_content_height(28)
            .build();
        let multi_preview_box = GtkBox::new(Orientation::Horizontal, 4);
        multi_preview_box.set_valign(Align::Center);
        multi_preview_scroll.set_child(Some(&multi_preview_box));
        multi_bar.append(&multi_preview_scroll);

        let multi_actions = GtkBox::new(Orientation::Horizontal, 6);

        let merge_nl_btn = Button::with_label("Merge (↵)");
        merge_nl_btn.add_css_class("suggested-action");
        merge_nl_btn.set_tooltip_text(Some("Merge selected text items in order (1 → 2 → 3) separated by newlines"));
        let merge_comma_btn = Button::with_label("Merge (, )");
        merge_comma_btn.add_css_class("flat");
        merge_comma_btn.set_tooltip_text(Some("Merge selected text items in order (1 → 2 → 3) separated by commas"));
        let start_stack_btn = Button::with_label("Paste Stack");
        start_stack_btn.add_css_class("flat");
        start_stack_btn.set_tooltip_text(Some(
            "Queue selected items in order (1 → 2 → 3) so you can paste them one by one with Paste Next",
        ));

        let move_to_popover_box = GtkBox::new(Orientation::Vertical, 4);
        move_to_popover_box.set_margin_top(6);
        move_to_popover_box.set_margin_bottom(6);
        move_to_popover_box.set_margin_start(6);
        move_to_popover_box.set_margin_end(6);
        let move_to_popover = gtk4::Popover::builder()
            .child(&move_to_popover_box)
            .build();
        let move_to_btn = gtk4::MenuButton::builder()
            .label("Move to…")
            .popover(&move_to_popover)
            .build();
        move_to_btn.add_css_class("flat");

        let del_selected_btn = Button::with_label("Delete");
        del_selected_btn.add_css_class("destructive-action");

        let clear_sel_btn = Button::with_label("Clear");
        clear_sel_btn.add_css_class("flat");
        clear_sel_btn.set_tooltip_text(Some("Clear selection"));

        let multi_spacer = GtkBox::new(Orientation::Horizontal, 0);
        multi_spacer.set_hexpand(true);

        let multi_close_btn = Button::from_icon_name("window-close-symbolic");
        multi_close_btn.add_css_class("flat");
        multi_close_btn.set_tooltip_text(Some("Close Multi-Select"));
        {
            let sb = select_btn.clone();
            multi_close_btn.connect_clicked(move |_| sb.set_active(false));
        }

        multi_actions.append(&merge_nl_btn);
        multi_actions.append(&merge_comma_btn);
        multi_actions.append(&start_stack_btn);
        multi_actions.append(&move_to_btn);
        multi_actions.append(&del_selected_btn);
        multi_actions.append(&clear_sel_btn);
        multi_actions.append(&multi_spacer);
        multi_actions.append(&multi_close_btn);
        multi_bar.append(&multi_actions);
        root_box.append(&multi_bar);

        root_box.append(&footer);

        toast_overlay.set_child(Some(&root_box));
        window.set_content(Some(&toast_overlay));

        let (thumb_tx, mut thumb_rx) =
            tokio::sync::mpsc::unbounded_channel::<(String, i32, Vec<u8>, i32, i32)>();

        let controller = Self {
            window: window.clone(),
            app: app.clone(),
            search_entry: search_entry.clone(),
            history_list: history_list.clone(),
            history_scroll: history_scroll.clone(),
            replacements_list: replacements_list.clone(),
            stack: stack.clone(),
            symbols_tab: symbols_tab.clone(),
            collection_menu_btn: collection_menu_btn.clone(),
            collection_popover: collection_popover.clone(),
            collection_popover_box: collection_popover_box.clone(),
            move_to_popover: move_to_popover.clone(),
            move_to_popover_box: move_to_popover_box.clone(),
            collection_edit_bar: collection_edit_bar.clone(),
            col_entry: col_entry.clone(),
            col_save_btn: col_save_btn.clone(),
            editing_collection_id: Rc::new(Cell::new(None)),
            multi_bar: multi_bar.clone(),
            multi_preview_box: multi_preview_box.clone(),
            merge_nl_btn: merge_nl_btn.clone(),
            merge_comma_btn: merge_comma_btn.clone(),
            stack_hud: stack_hud.clone(),
            stack_hud_lbl: stack_hud_lbl.clone(),
            toast_overlay,
            ctx: ctx.clone(),
            revealed_secrets: Rc::new(RefCell::new(HashSet::new())),
            current_items: Rc::new(RefCell::new(Vec::new())),
            quick_replacements: Rc::new(RefCell::new(Vec::new())),
            rendered_history_count: Rc::new(Cell::new(0)),
            current_replacements: Rc::new(RefCell::new(Vec::new())),
            image_cache: Rc::new(RefCell::new(HashMap::new())),
            thumb_tx,
            history_dirty: Rc::new(Cell::new(true)),
            replacements_dirty: Rc::new(Cell::new(true)),
            suppress_search_reload: Rc::new(Cell::new(false)),
            suppress_auto_hide: Rc::new(Cell::new(false)),
            last_configured_size: Rc::new(Cell::new((initial_w, initial_h))),
            type_filter: Rc::new(Cell::new(HistoryTypeFilter::All)),
            collection_filter: Rc::new(Cell::new(None)),
            collection_ids: Rc::new(RefCell::new(vec![None])),
            multi_select_mode: Rc::new(Cell::new(false)),
            selected_ids: Rc::new(RefCell::new(Vec::new())),
            selection_cards: Rc::new(RefCell::new(Vec::new())),
            paste_stack: Rc::new(RefCell::new(Vec::new())),
        };

        // Receive pre-decoded image thumbnails produced on background threads without blocking UI
        {
            let cache_c = controller.image_cache.clone();
            glib::MainContext::default().spawn_local(async move {
                while let Some((id, target_h, rgba, w, h)) = thumb_rx.recv().await {
                    let stride = (w as usize) * 4;
                    let gbytes = glib::Bytes::from_owned(rgba);
                    let mem = gdk::MemoryTexture::new(
                        w,
                        h,
                        gdk::MemoryFormat::R8g8b8a8,
                        &gbytes,
                        stride,
                    );
                    cache_c
                        .borrow_mut()
                        .insert((id, target_h), (mem.upcast::<gdk::Texture>(), w, h));
                }
            });
        }

        // Load additional history rows smoothly as the user scrolls toward the bottom
        {
            let c_scroll = controller.clone();
            history_scroll.vadjustment().connect_value_changed(move |adj| {
                let upper = adj.upper();
                if upper > 0.0 && adj.value() + adj.page_size() >= upper - 240.0 {
                    c_scroll.load_more_history_rows();
                }
            });
        }

        // 3) Persistent (Non-Closing) Emoji & Math Symbols Panel (built lazily on first visit
        //    so startup and Clipboard History opens don't lay out 1,800+ hidden emoji buttons)
        let symbols_placeholder = GtkBox::new(Orientation::Vertical, 0);
        symbols_placeholder.set_vexpand(true);
        symbols_placeholder.set_hexpand(true);
        stack.add_named(&symbols_placeholder, Some("symbols"));
        let symbols_initialized = Rc::new(Cell::new(false));
        let ensure_symbols_built: Rc<dyn Fn()> = {
            let init = symbols_initialized.clone();
            let holder = symbols_placeholder.clone();
            let ctx_sym = ctx.clone();
            let c_reload = controller.clone();
            Rc::new(move || {
                if init.replace(true) {
                    return;
                }
                let c_inner = c_reload.clone();
                let symbols_widget = build_symbols_picker_widget(
                    ctx_sym.clone(),
                    Rc::new(move || c_inner.reload_history()),
                );
                holder.append(&symbols_widget);
            })
        };

        // --- Wire Signals ---
        {
            let c = controller.clone();
            let sw = search_wrap.clone();
            let fr = filter_row.clone();
            history_tab.connect_toggled(move |btn| {
                if btn.is_active() {
                    c.stack.set_visible_child_name("history");
                    sw.set_visible(true);
                    fr.set_visible(true);
                    c.multi_bar.set_visible(c.multi_select_mode.get());
                    if c.history_dirty.get() {
                        c.reload_history();
                    }
                }
            });
        }
        {
            let c = controller.clone();
            let sw = search_wrap.clone();
            let fr = filter_row.clone();
            repl_tab.connect_toggled(move |btn| {
                if btn.is_active() {
                    c.stack.set_visible_child_name("replacements");
                    sw.set_visible(true);
                    fr.set_visible(false);
                    c.multi_bar.set_visible(false);
                    if c.replacements_dirty.get() {
                        c.reload_replacements();
                    }
                }
            });
        }
        {
            let c = controller.clone();
            let sw = search_wrap.clone();
            let fr = filter_row.clone();
            let ensure_sym = ensure_symbols_built.clone();
            symbols_tab.connect_toggled(move |btn| {
                if btn.is_active() {
                    ensure_sym();
                    c.stack.set_visible_child_name("symbols");
                    sw.set_visible(false);
                    fr.set_visible(false);
                    c.multi_bar.set_visible(false);
                }
            });
        }

        ocr_btn.connect_clicked(move |_| on_live_ocr());
        color_btn.connect_clicked(move |_| on_pick_color());

        {
            let c = controller.clone();
            select_btn.connect_toggled(move |btn| {
                let on = btn.is_active();
                c.multi_select_mode.set(on);
                c.multi_bar.set_visible(on);
                if !on {
                    c.selected_ids.borrow_mut().clear();
                }
                c.reload_history();
                c.sync_selection_ui();
            });
        }

        for (tb, kind) in filter_buttons {
            let c = controller.clone();
            tb.connect_toggled(move |btn| {
                if btn.is_active() {
                    c.type_filter.set(kind);
                    c.reload_history();
                }
            });
        }

        {
            let c = controller.clone();
            col_save_btn.connect_clicked(move |_| c.submit_inline_collection_editor());
        }
        {
            let c = controller.clone();
            col_entry.connect_activate(move |_| c.submit_inline_collection_editor());
        }
        {
            let c = controller.clone();
            col_cancel_btn.connect_clicked(move |_| c.close_inline_collection_editor());
        }
        // Clicking outside the inline collection bar (e.g. search entry or list) exits collection editing
        {
            let c = controller.clone();
            let focus_ctrl = gtk4::EventControllerFocus::new();
            let focus_ctrl_c = focus_ctrl.clone();
            focus_ctrl.connect_leave(move |_| {
                let c2 = c.clone();
                let fc = focus_ctrl_c.clone();
                glib::idle_add_local_once(move || {
                    if c2.collection_edit_bar.is_visible() && !fc.contains_focus() {
                        c2.collection_edit_bar.set_visible(false);
                        c2.editing_collection_id.set(None);
                    }
                });
            });
            collection_edit_bar.add_controller(focus_ctrl);
        }

        {
            let c = controller.clone();
            merge_nl_btn.connect_clicked(move |_| c.merge_selected_and_paste("\n"));
        }
        {
            let c = controller.clone();
            merge_comma_btn.connect_clicked(move |_| c.merge_selected_and_paste(", "));
        }
        {
            let c = controller.clone();
            start_stack_btn.connect_clicked(move |_| c.start_paste_stack());
        }
        {
            let c = controller.clone();
            del_selected_btn.connect_clicked(move |_| {
                let ids: Vec<String> = std::mem::take(&mut *c.selected_ids.borrow_mut());
                if let Ok(db) = c.ctx.db.lock() {
                    for id in &ids {
                        let _ = db.delete_item(id);
                    }
                }
                c.reload_history();
                c.sync_selection_ui();
                c.show_toast(&format!("Deleted {} item(s)", ids.len()));
            });
        }
        {
            let c = controller.clone();
            clear_sel_btn.connect_clicked(move |_| {
                c.selected_ids.borrow_mut().clear();
                c.sync_selection_ui();
            });
        }

        {
            let c = controller.clone();
            stack_next_btn.connect_clicked(move |_| c.paste_next_from_stack());
        }
        {
            let c = controller.clone();
            stack_stop_btn.connect_clicked(move |_| {
                c.paste_stack.borrow_mut().clear();
                c.stack_hud.set_visible(false);
            });
        }

        shelf_btn.connect_clicked(move |_| on_toggle_shelf());
        settings_btn.connect_clicked(move |_| on_open_settings());

        {
            let c = controller.clone();
            close_btn.connect_clicked(move |_| c.hide_window());
        }

        {
            let c = controller.clone();
            clear_btn.connect_clicked(move |_| {
                if let Ok(db) = c.ctx.db.lock() {
                    let _ = db.clear_unpinned_history();
                }
                c.reload_history();
                c.show_toast("Cleared unpinned history");
            });
        }

        // Live search filtering
        {
            let c = controller.clone();
            search_entry.connect_search_changed(move |_| {
                if c.suppress_search_reload.replace(false) {
                    return;
                }
                if c.stack.visible_child_name().as_deref() == Some("replacements") {
                    c.history_dirty.set(true);
                    c.reload_replacements();
                } else {
                    c.replacements_dirty.set(true);
                    c.reload_history();
                }
            });
        }

        // Enter in search pastes first matching replacement or clipboard item
        {
            let c = controller.clone();
            search_entry.connect_activate(move |_| {
                c.activate_first_match();
            });
        }

        // Clicking/activating a history row:
        // - In Multi-Select mode: clicking anywhere on the card toggles selection (never pastes)
        // - Otherwise: copies & pastes the item (dropping RefCell borrows BEFORE calling methods
        //   that may reload history, preventing BorrowMutError panics across the GTK FFI boundary)
        {
            let c = controller.clone();
            history_list.connect_row_activated(move |_, row| {
                let idx = row.index();
                if idx < 0 {
                    return;
                }
                let idx = idx as usize;
                let quick_len = c.quick_replacements.borrow().len();

                if c.multi_select_mode.get() {
                    if idx >= quick_len {
                        let item_id = c
                            .current_items
                            .borrow()
                            .get(idx - quick_len)
                            .map(|i| i.id.clone());
                        if let Some(id) = item_id {
                            c.toggle_item_selection(&id);
                        }
                    }
                    c.history_list.unselect_all();
                    return;
                }

                if idx < quick_len {
                    let repl = c.quick_replacements.borrow().get(idx).cloned();
                    if let Some(repl) = repl {
                        c.paste_text_and_hide(&repl.content);
                    }
                } else {
                    let item = c.current_items.borrow().get(idx - quick_len).cloned();
                    if let Some(item) = item {
                        c.select_and_paste_clipboard_item(&item);
                    }
                }
            });
        }

        // Clicking a replacement row copies & pastes it
        {
            let c = controller.clone();
            replacements_list.connect_row_activated(move |_, row| {
                let idx = row.index();
                if idx >= 0 {
                    let query = c.search_entry.text().to_string().trim().to_ascii_lowercase();
                    let items = c
                        .ctx
                        .db
                        .lock()
                        .ok()
                        .and_then(|db| db.get_replacements().ok())
                        .unwrap_or_default();
                    let filtered: Vec<_> = items
                        .into_iter()
                        .filter(|item| {
                            query.is_empty()
                                || item.shortcut.to_ascii_lowercase().contains(&query)
                                || (!item.is_secret
                                    && item.content.to_ascii_lowercase().contains(&query))
                        })
                        .collect();
                    if let Some(item) = filtered.get(idx as usize) {
                        c.paste_text_and_hide(&item.content);
                    }
                }
            });
        }

        // Add replacement button
        {
            let c = controller.clone();
            let sc = shortcut_entry.clone();
            let val = value_view.clone();
            let sec = secret_check.clone();
            add_repl_btn.connect_clicked(move |_| {
                let shortcut = sc.text().trim().to_string();
                let buf = val.buffer();
                let content = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                let is_secret = sec.is_active();
                if shortcut.is_empty() || content.is_empty() {
                    c.show_toast("Shortcut and text are required");
                    return;
                }
                if shortcut.chars().any(char::is_whitespace) {
                    c.show_toast("Shortcut must be a single word with no spaces");
                    return;
                }
                let res = c.ctx.db.lock().ok().map(|db| {
                    db.upsert_replacement(NewReplacementItem {
                        shortcut,
                        content,
                        is_secret,
                    })
                });
                match res {
                    Some(Ok(())) => {
                        sc.set_text("");
                        buf.set_text("");
                        sec.set_active(false);
                        c.reload_replacements();
                        c.show_toast("Saved replacement");
                    }
                    Some(Err(e)) => c.show_toast(&format!("Error: {e}")),
                    None => {}
                }
            });
        }

        // Keyboard controller (Escape hides, Down enters list, Alt+1..9 or bare 1..9 quick-pastes)
        let key_ctrl = EventControllerKey::new();
        key_ctrl.set_propagation_phase(gtk4::PropagationPhase::Capture);
        {
            let c = controller.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, mods| {
                if key == gdk::Key::Escape {
                    if c.collection_edit_bar.is_visible() {
                        c.close_inline_collection_editor();
                        return glib::Propagation::Stop;
                    }
                    c.hide_window();
                    return glib::Propagation::Stop;
                }
                if c.stack.visible_child_name().as_deref() == Some("history") {
                    if key == gdk::Key::Down && c.search_entry.has_focus() {
                        if let Some(first_row) = c.history_list.row_at_index(0) {
                            c.history_list.select_row(Some(&first_row));
                            first_row.grab_focus();
                            return glib::Propagation::Stop;
                        }
                    }
                    let alt_held = mods.contains(gdk::ModifierType::ALT_MASK);
                    if alt_held || !c.search_entry.has_focus() {
                        let digit = match key {
                            gdk::Key::_1 => Some(0usize),
                            gdk::Key::_2 => Some(1),
                            gdk::Key::_3 => Some(2),
                            gdk::Key::_4 => Some(3),
                            gdk::Key::_5 => Some(4),
                            gdk::Key::_6 => Some(5),
                            gdk::Key::_7 => Some(6),
                            gdk::Key::_8 => Some(7),
                            gdk::Key::_9 => Some(8),
                            _ => None,
                        };
                        if let Some(idx) = digit {
                            let maybe_item = c.current_items.borrow().get(idx).cloned();
                            if let Some(item) = maybe_item {
                                if c.multi_select_mode.get() {
                                    c.toggle_item_selection(&item.id);
                                } else {
                                    c.select_and_paste_clipboard_item(&item);
                                }
                                return glib::Propagation::Stop;
                            }
                        }
                    }
                }
                glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        // Auto-hide when the clipboard window loses focus across ALL tabs (History, Replacements, Symbols).
        {
            let c = controller.clone();
            let win_c = window.clone();
            window.connect_is_active_notify(move |win| {
                if !win.is_active()
                    && win.is_visible()
                    && !c.suppress_auto_hide.get()
                    && c.ctx.settings().clipboard_auto_hide
                {
                    let c2 = c.clone();
                    let w2 = win_c.clone();
                    glib::timeout_add_local_once(Duration::from_millis(140), move || {
                        if !w2.is_active()
                            && w2.is_visible()
                            && !c2.suppress_auto_hide.get()
                            && c2.ctx.settings().clipboard_auto_hide
                        {
                            c2.hide_window();
                        }
                    });
                }
            });
        }

        controller.reload_collections();
        controller.refresh_history_in_background();
        // Replacements and Symbols tabs load lazily on first visit to minimize startup CPU/RAM
        controller
    }

    pub fn open_symbols_tab(&self) {
        self.symbols_tab.set_active(true);
        self.show_and_focus();
    }

    pub fn reload_collections(&self) {
        let cols = self
            .ctx
            .db
            .lock()
            .ok()
            .and_then(|db| db.get_collections().ok())
            .unwrap_or_default();

        while let Some(child) = self.collection_popover_box.first_child() {
            self.collection_popover_box.remove(&child);
        }
        while let Some(child) = self.move_to_popover_box.first_child() {
            self.move_to_popover_box.remove(&child);
        }

        let current_col = self.collection_filter.get();
        let mut active_label = "All Collections".to_string();
        let mut ids = vec![None];

        // "All Collections" button
        {
            let all_btn = Button::with_label("All Collections");
            all_btn.add_css_class("flat");
            all_btn.set_halign(Align::Fill);
            let c = self.clone();
            all_btn.connect_clicked(move |_| {
                c.select_collection(None, "All Collections");
                c.collection_popover.popdown();
            });
            self.collection_popover_box.append(&all_btn);
        }

        // "Unassign (No Collection)" in Move To popover
        {
            let none_btn = Button::with_label("No Collection (Unassign)");
            none_btn.add_css_class("flat");
            let c = self.clone();
            none_btn.connect_clicked(move |_| {
                c.move_selected_to_collection(None, "No Collection");
                c.move_to_popover.popdown();
            });
            self.move_to_popover_box.append(&none_btn);
        }

        let mut still_exists = current_col.is_none();
        for col in cols {
            ids.push(Some(col.id));
            if current_col == Some(col.id) {
                active_label = col.name.clone();
                still_exists = true;
            }

            // Row in collection popover: [Name] [Edit] [Delete]
            let row = GtkBox::new(Orientation::Horizontal, 4);
            let pick_btn = Button::with_label(&col.name);
            pick_btn.add_css_class("flat");
            pick_btn.set_hexpand(true);
            {
                let c = self.clone();
                let cid = col.id;
                let cname = col.name.clone();
                pick_btn.connect_clicked(move |_| {
                    c.select_collection(Some(cid), &cname);
                    c.collection_popover.popdown();
                });
            }

            let edit_btn = Button::from_icon_name("document-edit-symbolic");
            edit_btn.add_css_class("flat");
            edit_btn.set_tooltip_text(Some("Rename Collection"));
            {
                let c = self.clone();
                let cid = col.id;
                edit_btn.connect_clicked(move |_| {
                    c.collection_popover.popdown();
                    let c2 = c.clone();
                    glib::idle_add_local_once(move || {
                        c2.open_inline_collection_editor(Some(cid));
                    });
                });
            }

            let del_btn = Button::from_icon_name("user-trash-symbolic");
            del_btn.add_css_class("flat");
            del_btn.set_tooltip_text(Some("Delete Collection"));
            {
                let c = self.clone();
                let cid = col.id;
                del_btn.connect_clicked(move |_| {
                    c.collection_popover.popdown();
                    c.delete_collection_by_id(cid);
                });
            }

            row.append(&pick_btn);
            row.append(&edit_btn);
            row.append(&del_btn);
            self.collection_popover_box.append(&row);

            // Row in Move To popover
            let mv_btn = Button::with_label(&col.name);
            mv_btn.add_css_class("flat");
            {
                let c = self.clone();
                let cid = col.id;
                let cname = col.name.clone();
                mv_btn.connect_clicked(move |_| {
                    c.move_selected_to_collection(Some(cid), &cname);
                    c.move_to_popover.popdown();
                });
            }
            self.move_to_popover_box.append(&mv_btn);
        }

        // "+ New Collection" button at bottom of collection popover
        {
            let new_btn = Button::with_label("+ New Collection");
            new_btn.add_css_class("suggested-action");
            new_btn.set_margin_top(4);
            let c = self.clone();
            new_btn.connect_clicked(move |_| {
                c.collection_popover.popdown();
                let c2 = c.clone();
                glib::idle_add_local_once(move || {
                    c2.open_inline_collection_editor(None);
                });
            });
            self.collection_popover_box.append(&new_btn);
        }

        *self.collection_ids.borrow_mut() = ids;
        if !still_exists {
            self.collection_filter.set(None);
            self.ctx.set_active_collection(None);
            self.collection_menu_btn.set_label("All Collections");
        } else {
            self.collection_menu_btn.set_label(&active_label);
        }
    }

    fn select_collection(&self, col_id: Option<i64>, label: &str) {
        self.collection_filter.set(col_id);
        self.ctx.set_active_collection(col_id);
        self.collection_menu_btn.set_label(label);
        self.reload_history();
    }

    fn move_selected_to_collection(&self, col_id: Option<i64>, label: &str) {
        let sel_ids = self.selected_ids.borrow().clone();
        if sel_ids.is_empty() {
            self.show_toast("Select items first");
            return;
        }
        let count = sel_ids.len();
        if let Ok(db) = self.ctx.db.lock() {
            for id in &sel_ids {
                let _ = db.set_item_collection(id, col_id);
            }
        }
        self.selected_ids.borrow_mut().clear();
        self.reload_history();
        self.sync_selection_ui();
        self.show_toast(&format!("Moved {count} item(s) to {label}"));
    }

    pub fn set_suppress_auto_hide(&self, suppress: bool) {
        self.suppress_auto_hide.set(suppress);
    }

    pub fn hide_window(&self) {
        if self.window.is_visible() {
            self.window.set_visible(false);
            if let Some(display) = gdk::Display::default() {
                display.sync();
            }
        }
        // Reset search & scroll while hidden so the next open requires zero layout mutation on map
        if !self.search_entry.text().is_empty() {
            self.suppress_search_reload.set(true);
            self.search_entry.set_text("");
            self.replacements_dirty.set(true);
            self.refresh_history_in_background();
        }
        self.history_list.unselect_all();
        self.history_scroll.vadjustment().set_value(0.0);
    }

    pub fn toggle_visibility(&self) {
        if self.window.is_visible() {
            self.hide_window();
        } else {
            self.show_and_focus();
        }
    }

    pub fn show_and_focus(&self) {
        let settings = self.ctx.settings();
        let target_size = (settings.window_width.max(460), settings.window_height.max(480));
        if self.last_configured_size.get() != target_size {
            self.window.set_default_size(target_size.0, target_size.1);
            self.last_configured_size.set(target_size);
        }

        if !self.search_entry.text().is_empty() {
            self.suppress_search_reload.set(true);
            self.search_entry.set_text("");
            self.history_dirty.set(true);
            self.replacements_dirty.set(true);
        }

        if self.stack.visible_child_name().as_deref() == Some("replacements") {
            if self.replacements_dirty.get() {
                self.reload_replacements();
            }
        } else if self.history_dirty.get() {
            self.reload_history();
        }

        if !self.window.is_realized() {
            gtk4::prelude::WidgetExt::realize(&self.window);
        }

        if self.stack.visible_child_name().as_deref() != Some("symbols") {
            self.search_entry.grab_focus();
        }

        let mut monitors: Vec<(i32, i32, i32, i32)> = Vec::new();
        if let Some(display) = gdk::Display::default() {
            display.sync();
            let list = display.monitors();
            for i in 0..list.n_items() {
                if let Some(m) = list.item(i).and_then(|o| o.downcast::<gdk::Monitor>().ok()) {
                    let g = m.geometry();
                    monitors.push((g.x(), g.y(), g.width(), g.height()));
                }
            }
        }

        let x11_ts = prepare_x11_window_before_present(
            self.ctx.session,
            APP_NAME,
            settings.center_window,
            target_size,
            &monitors,
        );
        if let Some(ts) = x11_ts {
            self.window.present_with_time(ts);
        } else {
            self.window.present();
        }
        ensure_all_windows_above_and_sticky(self.ctx.session);
    }

    /// Presents and focuses the main window when launched from the desktop App Menu / Dock.
    /// Guards against GNOME Shell's Overview closing animation stealing focus or pushing
    /// the window behind other apps, matching the exact centered on-top behavior of Ctrl+Alt+V.
    pub fn show_and_focus_from_launcher(&self) {
        self.suppress_auto_hide.set(true);
        if self.window.is_visible() {
            // Re-hide cleanly first so prepare_x11_window_before_present centers on the active monitor
            self.window.set_visible(false);
            if let Some(display) = gdk::Display::default() {
                display.sync();
            }
        }
        self.show_and_focus();
        activate_x11_window_by_title(self.ctx.session, APP_NAME);
        if self.ctx.settings().center_window {
            center_window_on_x11_if_origin(self.ctx.session, APP_NAME);
        }

        let c = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(180), move || {
            if c.window.is_visible() {
                activate_x11_window_by_title(c.ctx.session, APP_NAME);
                c.window.present();
                if c.stack.visible_child_name().as_deref() != Some("symbols") {
                    c.search_entry.grab_focus();
                }
            }
        });

        let c2 = self.clone();
        glib::timeout_add_local_once(Duration::from_millis(450), move || {
            c2.suppress_auto_hide.set(false);
        });
    }

    pub fn show_toast(&self, msg: &str) {
        let toast = adw::Toast::builder().title(msg).timeout(2).build();
        self.toast_overlay.add_toast(toast);
    }

    pub fn reload_history(&self) {
        self.refresh_history_in_background();
    }

    /// Rebuilds the initial visible batch (`INITIAL_HISTORY_BATCH` rows) into `history_list`
    /// while hidden (or live when visible) so opening the window performs a single synchronous
    /// GTK4 layout/paint pass with zero multi-frame ListView relayout flash. Remaining items
    /// beyond the initial batch are appended automatically on scroll and have their thumbnails
    /// pre-decoded on a background thread.
    pub fn refresh_history_in_background(&self) {
        self.history_dirty.set(false);
        while let Some(child) = self.history_list.first_child() {
            self.history_list.remove(&child);
        }
        self.quick_replacements.borrow_mut().clear();
        self.selection_cards.borrow_mut().clear();
        self.rendered_history_count.set(0);

        let query = self.search_entry.text().to_string();
        let all_items = self
            .ctx
            .db
            .lock()
            .ok()
            .and_then(|db| db.get_all_items().ok())
            .unwrap_or_default();

        let type_f = self.type_filter.get();
        let col_f = self.collection_filter.get();

        let filtered: Vec<ClipboardItem> = all_items
            .into_iter()
            .filter(|item| {
                if let Some(cid) = col_f {
                    if item.collection_id != Some(cid) {
                        return false;
                    }
                }
                match type_f {
                    HistoryTypeFilter::All => true,
                    HistoryTypeFilter::Text => item.item_type == ClipboardItemType::Text,
                    HistoryTypeFilter::Images => item.item_type == ClipboardItemType::Image,
                    HistoryTypeFilter::Links => item.item_type == ClipboardItemType::Link,
                    HistoryTypeFilter::Colors => item.item_type == ClipboardItemType::Color,
                    HistoryTypeFilter::Files => item.item_type == ClipboardItemType::File,
                }
            })
            .collect();

        let items = fuzzy_filter_items(filtered, &query);
        *self.current_items.borrow_mut() = items.clone();

        // Also show matching replacement shortcuts at the top when searching
        let mut quick_count = 0usize;
        if !query.trim().is_empty() {
            let q = query.trim().to_ascii_lowercase();
            let matching_repls: Vec<ReplacementItem> = self
                .ctx
                .db
                .lock()
                .ok()
                .and_then(|db| db.get_replacements().ok())
                .unwrap_or_default()
                .into_iter()
                .filter(|r| r.shortcut.to_ascii_lowercase().contains(&q))
                .collect();

            for repl in &matching_repls {
                let row = ListBoxRow::builder()
                    .child(&self.build_replacement_quick_card(repl))
                    .build();
                self.history_list.append(&row);
            }
            quick_count = matching_repls.len();
            *self.quick_replacements.borrow_mut() = matching_repls;
        }

        if items.is_empty() {
            if quick_count == 0 {
                let msg = if query.trim().is_empty() {
                    "Clipboard history is empty — copy anything to start!"
                } else {
                    "No matching clipboard items"
                };
                let empty = Label::new(Some(msg));
                empty.add_css_class("cc-meta");
                empty.set_margin_top(48);
                empty.set_margin_bottom(48);
                let row = ListBoxRow::builder()
                    .selectable(false)
                    .activatable(false)
                    .child(&empty)
                    .build();
                self.history_list.append(&row);
            }
        } else {
            let initial_count = items.len().min(INITIAL_HISTORY_BATCH);
            for (idx, item) in items.iter().take(initial_count).enumerate() {
                let row = ListBoxRow::builder()
                    .child(&self.build_history_card(item, idx))
                    .build();
                self.history_list.append(&row);
            }
            self.rendered_history_count.set(initial_count);

            if items.len() > initial_count {
                self.prewarm_thumbnails_in_background(&items[initial_count..]);
            }
        }

        self.history_list.unselect_all();
        self.history_scroll.vadjustment().set_value(0.0);

        // Prune cached image textures for deleted/expired items when showing unfiltered history
        if query.trim().is_empty() {
            let live_ids: HashSet<&str> = items.iter().map(|i| i.id.as_str()).collect();
            self.image_cache
                .borrow_mut()
                .retain(|(id, _), _| live_ids.contains(id.as_str()));
        }

        if self.multi_select_mode.get() {
            self.sync_selection_ui();
        }
    }

    fn load_more_history_rows(&self) {
        let already = self.rendered_history_count.get();
        let batch: Vec<(usize, ClipboardItem)> = {
            let items = self.current_items.borrow();
            if already >= items.len() {
                return;
            }
            let end = (already + HISTORY_PAGE_BATCH).min(items.len());
            items[already..end]
                .iter()
                .cloned()
                .enumerate()
                .map(|(offset, item)| (already + offset, item))
                .collect()
        };
        let added = batch.len();
        for (idx, item) in &batch {
            let row = ListBoxRow::builder()
                .child(&self.build_history_card(item, *idx))
                .build();
            self.history_list.append(&row);
        }
        self.rendered_history_count.set(already + added);
    }

    fn prewarm_thumbnails_in_background(&self, items: &[ClipboardItem]) {
        let target_h = self.ctx.settings().clipboard_image_size.clamp(40, 200);
        let cache = self.image_cache.borrow();
        let pending: Vec<(String, Vec<u8>)> = items
            .iter()
            .filter(|i| i.item_type == ClipboardItemType::Image)
            .take(24)
            .filter(|i| !cache.contains_key(&(i.id.clone(), target_h)))
            .filter_map(|i| {
                i.image_bytes
                    .as_ref()
                    .map(|b| (i.id.clone(), b.clone()))
            })
            .collect();
        drop(cache);

        if pending.is_empty() {
            return;
        }
        let tx = self.thumb_tx.clone();
        std::thread::spawn(move || {
            for (id, bytes) in pending {
                if let Some((rgba, w, h)) = decode_thumbnail_rgba(&bytes, target_h) {
                    if tx.send((id, target_h, rgba, w, h)).is_err() {
                        break;
                    }
                }
            }
        });
    }

    fn build_replacement_quick_card(&self, repl: &ReplacementItem) -> GtkBox {
        let card = GtkBox::new(Orientation::Horizontal, 8);
        card.add_css_class("cc-card");

        let pill = Label::new(Some(&repl.shortcut));
        pill.add_css_class("cc-shortcut-pill");
        card.append(&pill);

        let text = if repl.is_secret {
            "•••••••••••• (Secret replacement)".to_string()
        } else {
            repl.content.clone()
        };
        let preview = Label::new(Some(&text));
        preview.set_ellipsize(gtk4::pango::EllipsizeMode::End);
        preview.set_hexpand(true);
        preview.set_xalign(0.0);
        preview.add_css_class("cc-preview");
        card.append(&preview);

        let copy_btn = Button::with_label("Paste");
        copy_btn.add_css_class("flat");
        let c = self.clone();
        let content = repl.content.clone();
        copy_btn.connect_clicked(move |_| {
            c.paste_text_and_hide(&content);
        });
        card.append(&copy_btn);

        card
    }

    fn build_history_card(&self, item: &ClipboardItem, row_idx: usize) -> GtkBox {
        let card = GtkBox::new(Orientation::Horizontal, 10);
        card.add_css_class("cc-card");
        if item.is_pinned {
            card.add_css_class("cc-card-pinned");
        }

        if self.multi_select_mode.get() {
            let order_pos = self
                .selected_ids
                .borrow()
                .iter()
                .position(|id| id == &item.id)
                .map(|p| p + 1);
            let badge_text = order_pos.map(|n| n.to_string()).unwrap_or_default();
            let badge = Label::new(Some(&badge_text));
            badge.add_css_class("cc-sel-badge");
            badge.set_valign(Align::Center);
            badge.set_halign(Align::Center);
            badge.set_xalign(0.5);
            if order_pos.is_some() {
                badge.add_css_class("cc-sel-badge-active");
                card.add_css_class("cc-card-selected");
            }
            self.selection_cards
                .borrow_mut()
                .push((item.id.clone(), card.clone(), badge.clone()));
            card.append(&badge);
        }

        if row_idx < 9 {
            let num_lbl = Label::new(Some(&format!("{}", row_idx + 1)));
            num_lbl.add_css_class("cc-meta");
            num_lbl.set_valign(Align::Center);
            num_lbl.set_width_chars(2);
            card.append(&num_lbl);
        }

        if item.item_type == ClipboardItemType::Color {
            if let Some((r, g, b)) = parse_color_rgb(&item.content) {
                let swatch = gtk4::DrawingArea::new();
                swatch.set_content_width(24);
                swatch.set_content_height(24);
                swatch.set_valign(Align::Center);
                swatch.set_draw_func(move |_, cr, w, h| {
                    cr.set_source_rgb(r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
                    cr.rectangle(0.0, 0.0, w as f64, h as f64);
                    let _ = cr.fill();
                });
                card.append(&swatch);
            }
        }

        // Left content column
        let content_box = GtkBox::new(Orientation::Vertical, 4);
        content_box.set_hexpand(true);
        content_box.set_halign(Align::Fill);

        match item.item_type {
            ClipboardItemType::Image => {
                let img_sz = self.ctx.settings().clipboard_image_size.clamp(40, 200);
                let cache_key = (item.id.clone(), img_sz);
                let cached = self.image_cache.borrow().get(&cache_key).cloned();
                let thumb = cached.or_else(|| {
                    item.image_bytes.as_ref().and_then(|bytes| {
                        build_cached_thumbnail(bytes, img_sz).map(|entry| {
                            self.image_cache
                                .borrow_mut()
                                .insert(cache_key, entry.clone());
                            entry
                        })
                    })
                });
                if let Some((tex, tw, th)) = thumb {
                    let pic = Picture::for_paintable(&tex);
                    pic.set_can_shrink(false);
                    pic.set_size_request(tw, th);
                    pic.set_halign(Align::Start);
                    pic.set_valign(Align::Center);
                    content_box.append(&pic);
                }
                let lbl = Label::new(Some(item.preview.as_deref().unwrap_or("Image")));
                lbl.set_xalign(0.0);
                lbl.add_css_class("cc-meta");
                content_box.append(&lbl);
            }
            ClipboardItemType::Text
            | ClipboardItemType::Link
            | ClipboardItemType::Color
            | ClipboardItemType::File => {
                let text = item.preview.as_deref().unwrap_or(&item.content);
                let lbl = Label::new(Some(text));
                lbl.set_xalign(0.0);
                lbl.set_hexpand(true);
                lbl.set_wrap(true);
                lbl.set_wrap_mode(gtk4::pango::WrapMode::WordChar);
                lbl.set_lines(3);
                lbl.set_max_width_chars(46);
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                lbl.add_css_class("cc-preview");
                content_box.append(&lbl);
            }
        }

        // Meta row (timestamp + smart badges + source app + OCR)
        let meta_row = GtkBox::new(Orientation::Horizontal, 6);
        let ts = Label::new(Some(&format_timestamp(item.timestamp)));
        ts.add_css_class("cc-meta");
        meta_row.append(&ts);

        if item.is_pinned {
            let b = Label::new(Some("PINNED"));
            b.add_css_class("cc-badge");
            meta_row.append(&b);
        }
        match item.item_type {
            ClipboardItemType::Image => {
                let b = Label::new(Some("IMAGE"));
                b.add_css_class("cc-badge");
                meta_row.append(&b);
            }
            ClipboardItemType::Link => {
                let dom = extract_url_domain(&item.content).unwrap_or_else(|| "LINK".into());
                let b = Label::new(Some(&dom));
                b.add_css_class("cc-badge");
                meta_row.append(&b);
            }
            ClipboardItemType::Color => {
                let b = Label::new(Some("COLOR"));
                b.add_css_class("cc-badge");
                meta_row.append(&b);
            }
            ClipboardItemType::File => {
                let b = Label::new(Some("FILE"));
                b.add_css_class("cc-badge");
                meta_row.append(&b);
            }
            ClipboardItemType::Text => {
                let b = Label::new(Some("TEXT"));
                b.add_css_class("cc-badge");
                meta_row.append(&b);
            }
        }
        if let Some(ref app_name) = item.source_app {
            let b = Label::new(Some(app_name));
            b.add_css_class("cc-meta");
            meta_row.append(&b);
        }
        if item.ocr_text.as_deref().is_some_and(|t| !t.trim().is_empty()) {
            let b = Label::new(Some("OCR"));
            b.add_css_class("cc-badge");
            meta_row.append(&b);
        }
        content_box.append(&meta_row);
        card.append(&content_box);

        // Action buttons
        let actions = GtkBox::new(Orientation::Horizontal, 4);
        actions.set_valign(Align::Center);

        {
            let prev_btn = Button::from_icon_name("document-edit-symbolic");
            prev_btn.set_tooltip_text(Some("Preview / Edit / Transform"));
            prev_btn.add_css_class("flat");
            let c = self.clone();
            let item_c = item.clone();
            prev_btn.connect_clicked(move |_| {
                c.set_suppress_auto_hide(true);
                let c_upd = c.clone();
                let c_cls = c.clone();
                open_preview_dialog(
                    &c.app,
                    &c.window,
                    c.ctx.clone(),
                    item_c.clone(),
                    Rc::new(move || c_upd.reload_history()),
                    Rc::new(move || c_cls.set_suppress_auto_hide(false)),
                );
            });
            actions.append(&prev_btn);
        }

        if item.item_type == ClipboardItemType::Link {
            let open_btn = Button::from_icon_name("web-browser-symbolic");
            open_btn.set_tooltip_text(Some("Open URL in browser"));
            open_btn.add_css_class("flat");
            let url_s = item.content.clone();
            open_btn.connect_clicked(move |_| {
                let _ = std::process::Command::new("xdg-open").arg(&url_s).spawn();
            });
            actions.append(&open_btn);
        }

        if item.item_type == ClipboardItemType::Image {
            if let Some(ref png) = item.image_bytes {
                let ocr_row_btn = Button::with_label("OCR");
                ocr_row_btn.set_tooltip_text(Some("Extract Text (OCR)"));
                ocr_row_btn.add_css_class("flat");
                let c = self.clone();
                let png_ocr = png.clone();
                let item_id = item.id.clone();
                ocr_row_btn.connect_clicked(move |_| {
                    let c_done = c.clone();
                    open_ocr_result_dialog(
                        &c.app,
                        c.ctx.clone(),
                        png_ocr.clone(),
                        Some(item_id.clone()),
                        Rc::new(move |_| c_done.reload_history()),
                    );
                });
                actions.append(&ocr_row_btn);

                let save_btn = Button::from_icon_name("document-save-symbolic");
                save_btn.set_tooltip_text(Some("Save Image As…"));
                save_btn.add_css_class("flat");
                let c = self.clone();
                let png_bytes = png.clone();
                let ts = item.timestamp;
                save_btn.connect_clicked(move |_| {
                    c.save_image_dialog(&png_bytes, ts);
                });
                actions.append(&save_btn);
            }
        } else if item.item_type == ClipboardItemType::Text || item.html_content.is_some() {
            let plain_btn = Button::from_icon_name("edit-paste-symbolic");
            plain_btn.set_tooltip_text(Some("Paste as unformatted plain text"));
            plain_btn.add_css_class("flat");
            let c = self.clone();
            let plain_text = item.content.clone();
            plain_btn.connect_clicked(move |_| {
                c.paste_text_and_hide(&plain_text);
            });
            actions.append(&plain_btn);
        }

        let pin_btn = Button::from_icon_name(if item.is_pinned {
            "view-pin-symbolic"
        } else {
            "bookmark-new-symbolic"
        });
        pin_btn.set_tooltip_text(Some(if item.is_pinned { "Unpin" } else { "Pin" }));
        pin_btn.add_css_class("flat");
        {
            let c = self.clone();
            let id = item.id.clone();
            pin_btn.connect_clicked(move |_| {
                if let Ok(db) = c.ctx.db.lock() {
                    let _ = db.toggle_pin(&id);
                }
                c.reload_history();
            });
        }
        actions.append(&pin_btn);

        let del_btn = Button::from_icon_name("edit-delete-symbolic");
        del_btn.set_tooltip_text(Some("Delete"));
        del_btn.add_css_class("flat");
        {
            let c = self.clone();
            let id = item.id.clone();
            del_btn.connect_clicked(move |_| {
                if let Ok(db) = c.ctx.db.lock() {
                    let _ = db.delete_item(&id);
                }
                c.reload_history();
            });
        }
        actions.append(&del_btn);
        card.append(&actions);

        // Native GTK4 DragSource:
        // - If pinned: supports dragging to reorder pinned items (internal string payload `pin:<id>`)
        // - Otherwise: supports dragging text directly out to external Linux applications
        let drag_source = DragSource::new();
        if item.is_pinned {
            drag_source.set_actions(gdk::DragAction::MOVE | gdk::DragAction::COPY);
            let payload = format!("pin:{}", item.id);
            drag_source.connect_prepare(move |_, _, _| {
                Some(gdk::ContentProvider::for_value(&payload.to_value()))
            });
        } else if item.item_type != ClipboardItemType::Image {
            drag_source.set_actions(gdk::DragAction::COPY);
            let text_val = item.content.clone();
            drag_source.connect_prepare(move |_, _, _| {
                Some(gdk::ContentProvider::for_value(&text_val.to_value()))
            });
        }
        card.add_controller(drag_source);

        // DropTarget on pinned cards to persist new pin_order
        if item.is_pinned {
            let drop_target = DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
            let c = self.clone();
            let target_id = item.id.clone();
            drop_target.connect_drop(move |_, value, _, _| {
                if let Ok(raw) = value.get::<String>() {
                    if let Some(dragged_id) = raw.strip_prefix("pin:") {
                        if dragged_id != target_id {
                            c.reorder_pinned(dragged_id, &target_id);
                            return true;
                        }
                    }
                }
                false
            });
            card.add_controller(drop_target);
        }

        card
    }

    fn reorder_pinned(&self, dragged_id: &str, target_id: &str) {
        let mut pinned_ids: Vec<String> = self
            .current_items
            .borrow()
            .iter()
            .filter(|i| i.is_pinned)
            .map(|i| i.id.clone())
            .collect();

        let Some(from_idx) = pinned_ids.iter().position(|id| id == dragged_id) else {
            return;
        };
        let Some(to_idx) = pinned_ids.iter().position(|id| id == target_id) else {
            return;
        };

        let moved = pinned_ids.remove(from_idx);
        pinned_ids.insert(to_idx, moved);

        let updates: Vec<PinUpdate> = pinned_ids
            .into_iter()
            .enumerate()
            .map(|(idx, id)| PinUpdate {
                id,
                order: idx as i64,
            })
            .collect();

        if let Ok(mut db) = self.ctx.db.lock() {
            let _ = db.update_pin_orders(&updates);
        }
        self.reload_history();
    }

    pub fn reload_replacements(&self) {
        self.replacements_dirty.set(false);
        while let Some(child) = self.replacements_list.first_child() {
            self.replacements_list.remove(&child);
        }

        let query = self.search_entry.text().to_string().trim().to_ascii_lowercase();
        let all = self
            .ctx
            .db
            .lock()
            .ok()
            .and_then(|db| db.get_replacements().ok())
            .unwrap_or_default();

        let filtered: Vec<ReplacementItem> = all
            .into_iter()
            .filter(|r| {
                query.is_empty()
                    || r.shortcut.to_ascii_lowercase().contains(&query)
                    || (!r.is_secret && r.content.to_ascii_lowercase().contains(&query))
            })
            .collect();

        *self.current_replacements.borrow_mut() = filtered.clone();

        if filtered.is_empty() {
            let empty = Label::new(Some("No text replacements yet — add a shortcut above!"));
            empty.add_css_class("cc-meta");
            empty.set_margin_top(40);
            let row = ListBoxRow::builder()
                .selectable(false)
                .activatable(false)
                .child(&empty)
                .build();
            self.replacements_list.append(&row);
            return;
        }

        for item in &filtered {
            let card = GtkBox::new(Orientation::Horizontal, 10);
            card.add_css_class("cc-card");

            let left = GtkBox::new(Orientation::Vertical, 4);
            left.set_hexpand(true);

            let top = GtkBox::new(Orientation::Horizontal, 6);
            let sc_lbl = Label::new(Some(&item.shortcut));
            sc_lbl.add_css_class("cc-shortcut-pill");
            top.append(&sc_lbl);

            if item.is_secret {
                let sec_badge = Label::new(Some("ENCRYPTED"));
                sec_badge.add_css_class("cc-badge-secret");
                top.append(&sec_badge);
            }
            left.append(&top);

            let is_revealed = self.revealed_secrets.borrow().contains(&item.id);
            let val_lbl = if item.is_secret && !is_revealed {
                let l = Label::new(Some("••••••••••••••••"));
                l.add_css_class("cc-secret-masked");
                l
            } else {
                let l = Label::new(Some(&item.content));
                l.add_css_class("cc-preview");
                l
            };
            val_lbl.set_xalign(0.0);
            val_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
            left.append(&val_lbl);
            card.append(&left);

            let actions = GtkBox::new(Orientation::Horizontal, 4);
            actions.set_valign(Align::Center);

            if item.is_secret {
                let reveal_btn = Button::from_icon_name(if is_revealed {
                    "view-conceal-symbolic"
                } else {
                    "view-reveal-symbolic"
                });
                reveal_btn.set_tooltip_text(Some(if is_revealed { "Hide" } else { "Reveal" }));
                reveal_btn.add_css_class("flat");
                let c = self.clone();
                let id = item.id;
                reveal_btn.connect_clicked(move |_| {
                    {
                        let mut set = c.revealed_secrets.borrow_mut();
                        if !set.remove(&id) {
                            set.insert(id);
                        }
                    }
                    c.reload_replacements();
                });
                actions.append(&reveal_btn);
            }

            let copy_btn = Button::from_icon_name("edit-copy-symbolic");
            copy_btn.set_tooltip_text(Some("Copy & Paste"));
            copy_btn.add_css_class("flat");
            {
                let c = self.clone();
                let content = item.content.clone();
                copy_btn.connect_clicked(move |_| c.paste_text_and_hide(&content));
            }
            actions.append(&copy_btn);

            let edit_btn = Button::from_icon_name("document-edit-symbolic");
            edit_btn.set_tooltip_text(Some("Edit"));
            edit_btn.add_css_class("flat");
            {
                let c = self.clone();
                let item_clone = item.clone();
                edit_btn.connect_clicked(move |_| c.open_edit_replacement_dialog(&item_clone));
            }
            actions.append(&edit_btn);

            let del_btn = Button::from_icon_name("edit-delete-symbolic");
            del_btn.set_tooltip_text(Some("Delete"));
            del_btn.add_css_class("flat");
            {
                let c = self.clone();
                let id = item.id;
                del_btn.connect_clicked(move |_| {
                    if let Ok(db) = c.ctx.db.lock() {
                        let _ = db.delete_replacement(id);
                    }
                    c.reload_replacements();
                });
            }
            actions.append(&del_btn);

            card.append(&actions);
            let row = ListBoxRow::builder().child(&card).build();
            self.replacements_list.append(&row);
        }
    }

    fn open_edit_replacement_dialog(&self, item: &ReplacementItem) {
        self.set_suppress_auto_hide(true);

        let dlg = adw::Window::builder()
            .title("Edit Shortcut Replacement")
            .transient_for(&self.window)
            .modal(true)
            .default_width(420)
            .default_height(300)
            .build();

        let root = GtkBox::new(Orientation::Vertical, 0);
        let header = adw::HeaderBar::new();
        header.set_show_start_title_buttons(false);
        header.set_show_end_title_buttons(false);

        let cancel_btn = Button::with_label("Cancel");
        let save_btn = Button::with_label("Save");
        save_btn.add_css_class("suggested-action");
        header.pack_start(&cancel_btn);
        header.pack_end(&save_btn);
        root.append(&header);

        let body = GtkBox::new(Orientation::Vertical, 10);
        body.set_margin_start(14);
        body.set_margin_end(14);
        body.set_margin_top(12);
        body.set_margin_bottom(14);

        let top_bar = GtkBox::new(Orientation::Horizontal, 8);
        let sc_entry = Entry::builder()
            .placeholder_text("Shortcut")
            .text(&item.shortcut)
            .hexpand(true)
            .build();
        let sec_check = CheckButton::with_label("Secret");
        sec_check.set_active(item.is_secret);
        top_bar.append(&sc_entry);
        top_bar.append(&sec_check);
        body.append(&top_bar);

        let val_view = TextView::builder()
            .wrap_mode(WrapMode::WordChar)
            .accepts_tab(false)
            .left_margin(6)
            .right_margin(6)
            .top_margin(4)
            .bottom_margin(4)
            .build();
        val_view.add_css_class("cc-textarea");
        val_view.buffer().set_text(&item.content);

        let val_scroll = ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .min_content_height(140)
            .child(&val_view)
            .build();
        val_scroll.add_css_class("cc-textarea-wrap");
        body.append(&val_scroll);

        root.append(&body);
        dlg.set_content(Some(&root));

        {
            let c = self.clone();
            dlg.connect_close_request(move |_| {
                c.set_suppress_auto_hide(false);
                glib::Propagation::Proceed
            });
        }
        {
            let d = dlg.clone();
            let c = self.clone();
            cancel_btn.connect_clicked(move |_| {
                c.set_suppress_auto_hide(false);
                d.close();
            });
        }
        {
            let d = dlg.clone();
            let c = self.clone();
            let id = item.id;
            save_btn.connect_clicked(move |_| {
                let shortcut = sc_entry.text().trim().to_string();
                let buf = val_view.buffer();
                let content = buf
                    .text(&buf.start_iter(), &buf.end_iter(), false)
                    .to_string();
                let is_secret = sec_check.is_active();
                if shortcut.is_empty() || content.is_empty() {
                    c.show_toast("Shortcut and text are required");
                    return;
                }
                if shortcut.chars().any(char::is_whitespace) {
                    c.show_toast("Shortcut must be a single word with no spaces");
                    return;
                }
                let res = c
                    .ctx
                    .db
                    .lock()
                    .ok()
                    .map(|db| db.update_replacement(id, &shortcut, &content, is_secret));
                match res {
                    Some(Ok(())) => {
                        c.set_suppress_auto_hide(false);
                        d.close();
                        c.reload_replacements();
                        c.show_toast("Updated replacement");
                    }
                    Some(Err(e)) => c.show_toast(&format!("Error: {e}")),
                    None => {}
                }
            });
        }

        gtk4::prelude::WidgetExt::realize(&dlg);
        if let Some(display) = gdk::Display::default() {
            display.sync();
        }
        let x11_ts = prepare_x11_window_before_present(
            self.ctx.session,
            "Edit Shortcut Replacement",
            false,
            (420, 300),
            &[],
        );
        if let Some(ts) = x11_ts {
            dlg.present_with_time(ts);
        } else {
            dlg.present();
        }
        ensure_all_windows_above_and_sticky(self.ctx.session);
    }

    fn activate_first_match(&self) {
        let query = self.search_entry.text().to_string().trim().to_ascii_lowercase();

        // Check exact or first replacement match first when searching
        if !query.is_empty() {
            if let Ok(db) = self.ctx.db.lock() {
                if let Ok(repls) = db.get_replacements() {
                    if let Some(hit) = repls
                        .into_iter()
                        .find(|r| r.shortcut.to_ascii_lowercase().contains(&query))
                    {
                        drop(db);
                        self.paste_text_and_hide(&hit.content);
                        return;
                    }
                }
            }
        }

        let first = self.current_items.borrow().first().cloned();
        if let Some(item) = first {
            self.select_and_paste_clipboard_item(&item);
        }
    }

    fn save_image_dialog(&self, png_bytes: &[u8], timestamp: i64) {
        let filter = FileFilter::new();
        filter.set_name(Some("PNG Images (*.png)"));
        filter.add_mime_type("image/png");
        filter.add_pattern("*.png");
        let filters = gio::ListStore::new::<FileFilter>();
        filters.append(&filter);

        let fd = FileDialog::builder()
            .title("Save Clipboard Image")
            .initial_name(format!("clipcoffer-image-{timestamp}.png"))
            .filters(&filters)
            .build();

        self.suppress_auto_hide.set(true);
        let bytes = png_bytes.to_vec();
        let c = self.clone();
        fd.save(Some(&self.window), gio::Cancellable::NONE, move |res| {
            c.suppress_auto_hide.set(false);
            if let Ok(file) = res {
                if let Some(path) = file.path() {
                    match std::fs::write(&path, &bytes) {
                        Ok(()) => {
                            let name = path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("image.png");
                            c.show_toast(&format!("Saved {name}"));
                        }
                        Err(e) => c.show_toast(&format!("Save failed: {e}")),
                    }
                }
            }
        });
    }

    fn select_and_paste_clipboard_item(&self, item: &ClipboardItem) {
        match item.item_type {
            ClipboardItemType::Image => {
                if let Some(ref png) = item.image_bytes {
                    self.ctx.write_guard.mark_written(png);
                    if let (Some(display), Ok(tex)) = (
                        gdk::Display::default(),
                        gdk::Texture::from_bytes(&glib::Bytes::from(png)),
                    ) {
                        display.clipboard().set_texture(&tex);
                    }
                }
            }
            ClipboardItemType::Text
            | ClipboardItemType::Link
            | ClipboardItemType::Color
            | ClipboardItemType::File => {
                self.ctx.write_guard.mark_written(item.content.as_bytes());
                let plain_only = self.ctx.settings().paste_as_plain_text;
                if let Some(display) = gdk::Display::default() {
                    if !plain_only {
                        if let Some(ref html) = item.html_content {
                            let html_provider = gdk::ContentProvider::for_bytes(
                                "text/html",
                                &glib::Bytes::from(html.as_bytes()),
                            );
                            let plain_provider = gdk::ContentProvider::for_bytes(
                                "text/plain;charset=utf-8",
                                &glib::Bytes::from(item.content.as_bytes()),
                            );
                            let union =
                                gdk::ContentProvider::new_union(&[html_provider, plain_provider]);
                            let _ = display.clipboard().set_content(Some(&union));
                        } else {
                            display.clipboard().set_text(&item.content);
                        }
                    } else {
                        display.clipboard().set_text(&item.content);
                    }
                }
            }
        }
        self.hide_window();
        if self.ctx.settings().auto_paste {
            let session = self.ctx.session;
            glib::timeout_add_local_once(Duration::from_millis(60), move || {
                std::thread::spawn(move || {
                    if let Err(err) = simulate_paste(session) {
                        tracing::warn!("Auto-paste failed: {err}");
                    }
                });
            });
        }
    }

    fn paste_text_and_hide(&self, text: &str) {
        self.ctx.write_guard.mark_written(text.as_bytes());
        if let Some(display) = gdk::Display::default() {
            display.clipboard().set_text(text);
        }
        self.hide_window();
        if self.ctx.settings().auto_paste {
            let session = self.ctx.session;
            glib::timeout_add_local_once(Duration::from_millis(60), move || {
                std::thread::spawn(move || {
                    if let Err(err) = simulate_paste(session) {
                        tracing::warn!("Auto-paste failed: {err}");
                    }
                });
            });
        }
    }

    fn open_inline_collection_editor(&self, rename_id: Option<i64>) {
        self.editing_collection_id.set(rename_id);
        if let Some(cid) = rename_id {
            let current_name = self
                .ctx
                .db
                .lock()
                .ok()
                .and_then(|db| db.get_collections().ok())
                .and_then(|cols| cols.into_iter().find(|c| c.id == cid).map(|c| c.name))
                .unwrap_or_default();
            self.col_entry.set_text(&current_name);
            self.col_save_btn.set_label("Rename");
        } else {
            self.col_entry.set_text("");
            self.col_save_btn.set_label("Create");
        }
        self.collection_edit_bar.set_visible(true);
        self.col_entry.grab_focus();
        self.col_entry.set_position(-1);
    }

    fn close_inline_collection_editor(&self) {
        self.collection_edit_bar.set_visible(false);
        self.editing_collection_id.set(None);
        self.search_entry.grab_focus();
    }

    fn submit_inline_collection_editor(&self) {
        let name = self.col_entry.text().trim().to_string();
        if name.is_empty() {
            return;
        }
        let edit_id = self.editing_collection_id.get();
        let res = self
            .ctx
            .db
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|db| match edit_id {
                Some(cid) => db.rename_collection(cid, &name).map(|_| None).map_err(|e| e.to_string()),
                None => db
                    .create_collection(&name, "#38bdf8")
                    .map(|col| Some(col.id))
                    .map_err(|e| e.to_string()),
            });
        self.close_inline_collection_editor();
        match res {
            Err(err) => self.show_toast(&format!("Error: {err}")),
            Ok(created_id) => {
                tracing::info!("Saved collection '{}'", name);
                let target_id = edit_id.or(created_id);
                if let Some(tid) = target_id {
                    self.collection_filter.set(Some(tid));
                    self.ctx.set_active_collection(Some(tid));
                }
                self.reload_collections();
                self.reload_history();
                self.show_toast(&if edit_id.is_some() {
                    format!("Renamed collection to '{}'", name)
                } else {
                    format!("Created collection '{}'", name)
                });
            }
        }
    }

    fn delete_collection_by_id(&self, cid: i64) {
        let res = self
            .ctx
            .db
            .lock()
            .map_err(|e| e.to_string())
            .and_then(|db| db.delete_collection(cid).map_err(|e| e.to_string()));
        match res {
            Err(err) => self.show_toast(&format!("Error: {err}")),
            Ok(()) => {
                tracing::info!("Deleted collection id={cid}");
                if self.collection_filter.get() == Some(cid) {
                    self.collection_filter.set(None);
                    self.ctx.set_active_collection(None);
                }
                self.reload_collections();
                self.reload_history();
                self.show_toast("Collection deleted");
            }
        }
    }

    fn toggle_item_selection(&self, id: &str) {
        {
            let mut list = self.selected_ids.borrow_mut();
            if let Some(pos) = list.iter().position(|x| x == id) {
                list.remove(pos);
            } else {
                list.push(id.to_string());
            }
        }
        self.sync_selection_ui();
    }

    /// Resolves selected item IDs in their exact user-clicked selection order (`1, 2, 3, ...`),
    /// checking currently loaded items first and falling back to the database if filtered out.
    fn resolve_selected_items_in_order(&self, sel_ids: &[String]) -> Vec<ClipboardItem> {
        let current = self.current_items.borrow().clone();
        let mut missing_any = false;
        for id in sel_ids {
            if !current.iter().any(|i| &i.id == id) {
                missing_any = true;
                break;
            }
        }
        let db_fallback = if missing_any {
            self.ctx
                .db
                .lock()
                .ok()
                .and_then(|db| db.get_all_items().ok())
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        sel_ids
            .iter()
            .filter_map(|id| {
                current
                    .iter()
                    .find(|i| &i.id == id)
                    .or_else(|| db_fallback.iter().find(|i| &i.id == id))
                    .cloned()
            })
            .collect()
    }

    /// Updates card order badges (`1`, `2`, `3`, ...), card selection highlights, and the live
    /// merge-order preview flow in-place without reloading the list or jumping scroll position.
    fn sync_selection_ui(&self) {
        let sel_ids = self.selected_ids.borrow().clone();

        for (id, card, badge) in self.selection_cards.borrow().iter() {
            if let Some(pos) = sel_ids.iter().position(|x| x == id) {
                badge.set_text(&format!("{}", pos + 1));
                badge.add_css_class("cc-sel-badge-active");
                card.add_css_class("cc-card-selected");
            } else {
                badge.set_text("");
                badge.remove_css_class("cc-sel-badge-active");
                card.remove_css_class("cc-card-selected");
            }
        }

        while let Some(child) = self.multi_preview_box.first_child() {
            self.multi_preview_box.remove(&child);
        }

        if sel_ids.is_empty() {
            let hint = Label::new(Some(
                "Click any cards in order — they will merge as  1 ➜ 2 ➜ 3",
            ));
            hint.add_css_class("cc-meta");
            self.multi_preview_box.append(&hint);
            self.merge_nl_btn.set_label("Merge (↵)");
            self.merge_comma_btn.set_label("Merge (, )");
            self.merge_nl_btn.set_tooltip_text(Some(
                "Merge selected text items in order (1 → 2 → 3) separated by newlines",
            ));
            self.merge_comma_btn.set_tooltip_text(Some(
                "Merge selected text items in order (1 → 2 → 3) separated by commas",
            ));
            return;
        }

        let ordered_items = self.resolve_selected_items_in_order(&sel_ids);

        let prefix = Label::new(Some("Merge order:"));
        prefix.add_css_class("cc-meta");
        prefix.set_margin_end(4);
        self.multi_preview_box.append(&prefix);

        for (idx, item) in ordered_items.iter().enumerate() {
            if idx > 0 {
                let arrow = Label::new(Some("➜"));
                arrow.add_css_class("cc-merge-arrow");
                self.multi_preview_box.append(&arrow);
            }

            let snippet = match item.item_type {
                ClipboardItemType::Image => "[Image]".to_string(),
                _ => {
                    let single: String = item
                        .content
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    let mut chars = single.chars();
                    let short: String = chars.by_ref().take(18).collect();
                    if chars.next().is_some() {
                        format!("{short}…")
                    } else if short.is_empty() {
                        "(empty)".to_string()
                    } else {
                        short
                    }
                }
            };

            let chip_box = GtkBox::new(Orientation::Horizontal, 5);
            let num_lbl = Label::new(Some(&format!("{}", idx + 1)));
            num_lbl.add_css_class("cc-merge-chip-num");
            num_lbl.set_valign(Align::Center);
            num_lbl.set_halign(Align::Center);
            num_lbl.set_xalign(0.5);

            let txt_lbl = Label::new(Some(&snippet));
            txt_lbl.add_css_class("cc-merge-chip-text");
            txt_lbl.set_valign(Align::Center);

            chip_box.append(&num_lbl);
            chip_box.append(&txt_lbl);

            let chip_btn = Button::builder().child(&chip_box).build();
            chip_btn.add_css_class("flat");
            chip_btn.add_css_class("cc-merge-chip");
            chip_btn.set_tooltip_text(Some(&format!(
                "#{} — Click to remove from selection",
                idx + 1
            )));
            {
                let c = self.clone();
                let id_remove = item.id.clone();
                chip_btn.connect_clicked(move |_| c.toggle_item_selection(&id_remove));
            }
            self.multi_preview_box.append(&chip_btn);
        }

        let text_parts: Vec<String> = ordered_items
            .iter()
            .filter(|i| i.item_type != ClipboardItemType::Image)
            .map(|i| i.content.clone())
            .collect();
        let count = text_parts.len();
        self.merge_nl_btn
            .set_label(&format!("Merge ↵ ({count})"));
        self.merge_comma_btn
            .set_label(&format!("Merge , ({count})"));

        if !text_parts.is_empty() {
            let preview_nl = truncate_preview(&text_parts.join("\n"), 240);
            let preview_comma = truncate_preview(&text_parts.join(", "), 240);
            self.merge_nl_btn.set_tooltip_text(Some(&format!(
                "Merge {count} item(s) in order (1 → {count}) with newlines:\n\n{preview_nl}"
            )));
            self.merge_comma_btn.set_tooltip_text(Some(&format!(
                "Merge {count} item(s) in order (1 → {count}) with commas:\n\n{preview_comma}"
            )));
        }
    }

    fn merge_selected_and_paste(&self, sep: &str) {
        let sel_ids = self.selected_ids.borrow().clone();
        if sel_ids.is_empty() {
            self.show_toast("Select items first");
            return;
        }
        let ordered = self.resolve_selected_items_in_order(&sel_ids);
        let parts: Vec<String> = ordered
            .into_iter()
            .filter(|i| i.item_type != ClipboardItemType::Image)
            .map(|i| i.content)
            .collect();
        if parts.is_empty() {
            self.show_toast("No text items selected to merge");
            return;
        }
        let merged = parts.join(sep);
        tracing::info!("Merged {} selected clipboard items in selection order", parts.len());
        self.selected_ids.borrow_mut().clear();
        self.sync_selection_ui();
        self.paste_text_and_hide(&merged);
    }

    fn start_paste_stack(&self) {
        let sel_ids = self.selected_ids.borrow().clone();
        if sel_ids.is_empty() {
            self.show_toast("Select items first for Paste Stack");
            return;
        }
        let queued = self.resolve_selected_items_in_order(&sel_ids);
        if queued.is_empty() {
            return;
        }
        let total = queued.len();
        *self.paste_stack.borrow_mut() = queued;
        self.stack_hud_lbl
            .set_text(&format!("Sequential Paste Stack: {total} item(s) remaining"));
        self.stack_hud.set_visible(true);
        self.selected_ids.borrow_mut().clear();
        self.sync_selection_ui();
        tracing::info!("Started Sequential Paste Stack with {total} item(s)");
    }

    fn paste_next_from_stack(&self) {
        let next = {
            let mut stack = self.paste_stack.borrow_mut();
            if stack.is_empty() {
                None
            } else {
                Some((stack.remove(0), stack.len()))
            }
        };
        if let Some((item, remaining)) = next {
            if remaining == 0 {
                self.stack_hud.set_visible(false);
            } else {
                self.stack_hud_lbl
                    .set_text(&format!("Sequential Paste Stack: {remaining} item(s) remaining"));
            }
            self.select_and_paste_clipboard_item(&item);
        } else {
            self.stack_hud.set_visible(false);
        }
    }
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn decode_thumbnail_rgba(bytes: &[u8], target_h: i32) -> Option<(Vec<u8>, i32, i32)> {
    let max_h = target_h.clamp(40, 200) as u32;
    let max_w = (max_h * 3).max(240);
    let img = image::load_from_memory(bytes).ok()?;
    let thumb = if img.height() > max_h || img.width() > max_w {
        img.resize(max_w, max_h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = thumb.to_rgba8();
    let w = rgba.width().max(1) as i32;
    let h = rgba.height().max(1) as i32;
    Some((rgba.into_raw(), w, h))
}

fn build_cached_thumbnail(bytes: &[u8], target_h: i32) -> Option<(gdk::Texture, i32, i32)> {
    if let Some((rgba, w, h)) = decode_thumbnail_rgba(bytes, target_h) {
        let stride = (w as usize) * 4;
        let gbytes = glib::Bytes::from_owned(rgba);
        let mem = gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &gbytes, stride);
        return Some((mem.upcast::<gdk::Texture>(), w, h));
    }
    let max_h = target_h.clamp(40, 200);
    let max_w = (max_h * 3).max(240);
    let tex = gdk::Texture::from_bytes(&glib::Bytes::from(bytes)).ok()?;
    let tw = tex.width().clamp(40, max_w);
    let th = tex.height().clamp(40, max_h);
    Some((tex, tw, th))
}

fn format_timestamp(ts_millis: i64) -> String {
    let Some(dt_utc) = DateTime::<Utc>::from_timestamp_millis(ts_millis) else {
        return String::new();
    };
    let delta = Utc::now().signed_duration_since(dt_utc);
    if delta.num_seconds() < 60 {
        "Just now".to_string()
    } else if delta.num_minutes() < 60 {
        format!("{}m ago", delta.num_minutes())
    } else if delta.num_hours() < 24 {
        format!("{}h ago", delta.num_hours())
    } else {
        let local: DateTime<Local> = dt_utc.into();
        local.format("%b %d, %H:%M").to_string()
    }
}
