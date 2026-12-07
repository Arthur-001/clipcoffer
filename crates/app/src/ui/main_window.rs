use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use chrono::{DateTime, Local, Utc};
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, CheckButton, DragSource, DropTarget, Entry,
    EventControllerKey, Image, Label, ListBox, ListBoxRow, Orientation, Picture, ScrolledWindow,
    SearchEntry, SelectionMode, Stack, ToggleButton,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::{
    ClipboardItem, ClipboardItemType, NewReplacementItem, PinUpdate, ReplacementItem, APP_NAME,
};
use clipcoffer_platform::clipboard::{write_clipboard_png, write_clipboard_text};
use clipcoffer_platform::paste::simulate_paste;

use crate::state::AppContext;

pub const ICON_32_PNG: &[u8] = include_bytes!("../../../../assets/icons/clipcoffer-32.png");

#[derive(Clone)]
pub struct MainWindowController {
    pub window: adw::ApplicationWindow,
    search_entry: SearchEntry,
    history_list: ListBox,
    replacements_list: ListBox,
    stack: Stack,
    toast_overlay: adw::ToastOverlay,
    ctx: AppContext,
    revealed_secrets: Rc<RefCell<HashSet<i64>>>,
    current_items: Rc<RefCell<Vec<ClipboardItem>>>,
    current_replacements: Rc<RefCell<Vec<ReplacementItem>>>,
}

impl MainWindowController {
    pub fn new(
        app: &adw::Application,
        ctx: AppContext,
        on_toggle_shelf: Rc<dyn Fn()>,
        on_open_settings: Rc<dyn Fn()>,
    ) -> Self {
        let settings = ctx.settings();

        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title(APP_NAME)
            .default_width(settings.window_width.max(460))
            .default_height(settings.window_height.max(480))
            .hide_on_close(true)
            .build();
        window.add_css_class("clipcoffer-main");

        let toast_overlay = adw::ToastOverlay::new();
        let root_box = GtkBox::new(Orientation::Vertical, 0);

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
        let title_lbl = Label::new(Some(APP_NAME));
        title_lbl.add_css_class("cc-title");
        brand_box.append(&title_lbl);

        let session_badge = Label::new(Some(ctx.session.as_str()));
        session_badge.add_css_class("cc-badge");
        brand_box.append(&session_badge);
        header.append(&brand_box);

        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);

        // View Switcher (History | Replacements)
        let history_tab = ToggleButton::with_label("History");
        history_tab.set_active(true);
        history_tab.add_css_class("flat");

        let repl_tab = ToggleButton::with_label("Replacements");
        repl_tab.set_group(Some(&history_tab));
        repl_tab.add_css_class("flat");

        header.append(&history_tab);
        header.append(&repl_tab);

        // Shelf button
        let shelf_btn = Button::from_icon_name("folder-drag-accept-symbolic");
        shelf_btn.set_tooltip_text(Some("Toggle Drag-Drop Shelf"));
        shelf_btn.add_css_class("flat");
        header.append(&shelf_btn);

        // Clear unpinned button
        let clear_btn = Button::from_icon_name("user-trash-symbolic");
        clear_btn.set_tooltip_text(Some("Clear unpinned history"));
        clear_btn.add_css_class("flat");
        header.append(&clear_btn);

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
            "Search clipboard history & shortcuts… (Enter to paste, Esc to hide)",
        ));
        search_entry.add_css_class("cc-search");
        search_wrap.append(&search_entry);
        root_box.append(&search_wrap);

        // --- Stack: History & Replacements ---
        let stack = Stack::new();
        stack.set_vexpand(true);

        // 1) History List
        let history_list = ListBox::new();
        history_list.set_selection_mode(SelectionMode::Single);
        history_list.set_activate_on_single_click(true);

        let history_scroll = ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .child(&history_list)
            .build();
        stack.add_named(&history_scroll, Some("history"));

        // 2) Replacements Panel (Add form + List)
        let repl_container = GtkBox::new(Orientation::Vertical, 6);

        let add_bar = GtkBox::new(Orientation::Horizontal, 6);
        add_bar.set_margin_start(12);
        add_bar.set_margin_end(12);
        add_bar.set_margin_top(4);
        add_bar.set_margin_bottom(4);

        let shortcut_entry = Entry::builder()
            .placeholder_text("Shortcut (e.g. shgmail)")
            .width_chars(14)
            .build();
        let value_entry = Entry::builder()
            .placeholder_text("Expanded text or secret…")
            .hexpand(true)
            .build();
        let secret_check = CheckButton::with_label("Secret");
        let add_repl_btn = Button::with_label("Add");
        add_repl_btn.add_css_class("suggested-action");

        add_bar.append(&shortcut_entry);
        add_bar.append(&value_entry);
        add_bar.append(&secret_check);
        add_bar.append(&add_repl_btn);
        repl_container.append(&add_bar);

        let replacements_list = ListBox::new();
        replacements_list.set_selection_mode(SelectionMode::Single);
        let repl_scroll = ScrolledWindow::builder()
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
        root_box.append(&footer);

        toast_overlay.set_child(Some(&root_box));
        window.set_content(Some(&toast_overlay));

        let controller = Self {
            window: window.clone(),
            search_entry: search_entry.clone(),
            history_list: history_list.clone(),
            replacements_list: replacements_list.clone(),
            stack: stack.clone(),
            toast_overlay,
            ctx,
            revealed_secrets: Rc::new(RefCell::new(HashSet::new())),
            current_items: Rc::new(RefCell::new(Vec::new())),
            current_replacements: Rc::new(RefCell::new(Vec::new())),
        };

        // --- Wire Signals ---
        {
            let c = controller.clone();
            history_tab.connect_toggled(move |btn| {
                if btn.is_active() {
                    c.stack.set_visible_child_name("history");
                    c.reload_history();
                }
            });
        }
        {
            let c = controller.clone();
            repl_tab.connect_toggled(move |btn| {
                if btn.is_active() {
                    c.stack.set_visible_child_name("replacements");
                    c.reload_replacements();
                }
            });
        }

        shelf_btn.connect_clicked(move |_| on_toggle_shelf());
        settings_btn.connect_clicked(move |_| on_open_settings());

        {
            let win = window.clone();
            close_btn.connect_clicked(move |_| win.set_visible(false));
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
                if c.stack.visible_child_name().as_deref() == Some("replacements") {
                    c.reload_replacements();
                } else {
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

        // Clicking a history row copies & pastes it
        {
            let c = controller.clone();
            history_list.connect_row_activated(move |_, row| {
                let idx = row.index();
                if idx >= 0 {
                    let item = c.current_items.borrow().get(idx as usize).cloned();
                    if let Some(item) = item {
                        c.select_and_paste_clipboard_item(&item);
                    }
                }
            });
        }

        // Add replacement button
        {
            let c = controller.clone();
            let sc = shortcut_entry.clone();
            let val = value_entry.clone();
            let sec = secret_check.clone();
            add_repl_btn.connect_clicked(move |_| {
                let shortcut = sc.text().to_string();
                let content = val.text().to_string();
                let is_secret = sec.is_active();
                if shortcut.trim().is_empty() || content.is_empty() {
                    c.show_toast("Shortcut and text are required");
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
                        val.set_text("");
                        sec.set_active(false);
                        c.reload_replacements();
                        c.show_toast("Saved replacement");
                    }
                    Some(Err(e)) => c.show_toast(&format!("Error: {e}")),
                    None => {}
                }
            });
        }

        // Keyboard controller: Escape hides window, Down focuses list
        let key_ctrl = EventControllerKey::new();
        {
            let c = controller.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    c.window.set_visible(false);
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Down && c.search_entry.has_focus() {
                    if let Some(row) = c.history_list.row_at_index(0) {
                        c.history_list.select_row(Some(&row));
                        row.grab_focus();
                        return glib::Propagation::Stop;
                    }
                }
                glib::Propagation::Proceed
            });
        }
        window.add_controller(key_ctrl);

        controller.reload_history();
        controller.reload_replacements();
        controller
    }

    pub fn toggle_visibility(&self) {
        if self.window.is_visible() {
            self.window.set_visible(false);
        } else {
            self.show_and_focus();
        }
    }

    pub fn show_and_focus(&self) {
        let settings = self.ctx.settings();
        self.window
            .set_default_size(settings.window_width.max(460), settings.window_height.max(480));
        self.reload_history();
        self.reload_replacements();
        self.window.present();
        self.search_entry.set_text("");
        self.search_entry.grab_focus();
    }

    pub fn show_toast(&self, msg: &str) {
        let toast = adw::Toast::builder().title(msg).timeout(2).build();
        self.toast_overlay.add_toast(toast);
    }

    pub fn reload_history(&self) {
        while let Some(child) = self.history_list.first_child() {
            self.history_list.remove(&child);
        }

        let query = self.search_entry.text().to_string();
        let items = self
            .ctx
            .db
            .lock()
            .ok()
            .and_then(|db| db.search_items(&query).ok())
            .unwrap_or_default();

        *self.current_items.borrow_mut() = items.clone();

        // Also show matching replacement shortcuts at the top when searching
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

            for repl in matching_repls {
                let row = self.build_replacement_quick_row(&repl);
                self.history_list.append(&row);
            }
        }

        if items.is_empty() {
            let empty = Label::new(Some(if query.trim().is_empty() {
                "Clipboard history is empty — copy anything to start!"
            } else {
                "No matching clipboard items"
            }));
            empty.add_css_class("cc-meta");
            empty.set_margin_top(48);
            empty.set_margin_bottom(48);
            let row = ListBoxRow::builder()
                .selectable(false)
                .activatable(false)
                .child(&empty)
                .build();
            self.history_list.append(&row);
            return;
        }

        for item in &items {
            let row = self.build_history_row(item);
            self.history_list.append(&row);
        }
    }

    fn build_replacement_quick_row(&self, repl: &ReplacementItem) -> ListBoxRow {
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

        ListBoxRow::builder().child(&card).build()
    }

    fn build_history_row(&self, item: &ClipboardItem) -> ListBoxRow {
        let card = GtkBox::new(Orientation::Horizontal, 10);
        card.add_css_class("cc-card");
        if item.is_pinned {
            card.add_css_class("cc-card-pinned");
        }

        // Left content column
        let content_box = GtkBox::new(Orientation::Vertical, 4);
        content_box.set_hexpand(true);

        match item.item_type {
            ClipboardItemType::Image => {
                if let Some(ref bytes) = item.image_bytes {
                    if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from(bytes)) {
                        let pic = Picture::for_paintable(&tex);
                        pic.set_can_shrink(true);
                        pic.set_size_request(-1, 86);
                        pic.set_halign(Align::Start);
                        content_box.append(&pic);
                    }
                }
                let lbl = Label::new(Some(item.preview.as_deref().unwrap_or("Image")));
                lbl.set_xalign(0.0);
                lbl.add_css_class("cc-meta");
                content_box.append(&lbl);
            }
            ClipboardItemType::Text => {
                let text = item.preview.as_deref().unwrap_or(&item.content);
                let lbl = Label::new(Some(text));
                lbl.set_xalign(0.0);
                lbl.set_wrap(true);
                lbl.set_lines(3);
                lbl.set_ellipsize(gtk4::pango::EllipsizeMode::End);
                lbl.add_css_class("cc-preview");
                content_box.append(&lbl);
            }
        }

        // Meta row (timestamp + badges)
        let meta_row = GtkBox::new(Orientation::Horizontal, 6);
        let ts = Label::new(Some(&format_timestamp(item.timestamp)));
        ts.add_css_class("cc-meta");
        meta_row.append(&ts);

        if item.is_pinned {
            let b = Label::new(Some("PINNED"));
            b.add_css_class("cc-badge");
            meta_row.append(&b);
        }
        if item.html_content.is_some() {
            let b = Label::new(Some("HTML"));
            b.add_css_class("cc-badge");
            meta_row.append(&b);
        }
        if item.item_type == ClipboardItemType::Image {
            let b = Label::new(Some("IMAGE"));
            b.add_css_class("cc-badge");
            meta_row.append(&b);
        }
        content_box.append(&meta_row);
        card.append(&content_box);

        // Action buttons (Pin + Delete)
        let actions = GtkBox::new(Orientation::Horizontal, 4);
        actions.set_valign(Align::Center);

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
        } else if item.item_type == ClipboardItemType::Text {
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

        ListBoxRow::builder().child(&card).build()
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

    fn select_and_paste_clipboard_item(&self, item: &ClipboardItem) {
        match item.item_type {
            ClipboardItemType::Image => {
                if let Some(ref png) = item.image_bytes {
                    let _ = write_clipboard_png(self.ctx.session, &self.ctx.write_guard, png);
                }
            }
            ClipboardItemType::Text => {
                let _ = write_clipboard_text(self.ctx.session, &self.ctx.write_guard, &item.content);
            }
        }
        self.window.set_visible(false);
        let session = self.ctx.session;
        std::thread::spawn(move || {
            let _ = simulate_paste(session);
        });
    }

    fn paste_text_and_hide(&self, text: &str) {
        let _ = write_clipboard_text(self.ctx.session, &self.ctx.write_guard, text);
        self.window.set_visible(false);
        let session = self.ctx.session;
        std::thread::spawn(move || {
            let _ = simulate_paste(session);
        });
    }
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
