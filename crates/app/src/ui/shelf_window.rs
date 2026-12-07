use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, DragSource, DropTarget, EventControllerKey, FileDialog, Image,
    Label, ListBox, ListBoxRow, Orientation, ScrolledWindow, SelectionMode,
};
use libadwaita as adw;
use libadwaita::prelude::*;

use clipcoffer_core::shelf::transfer_files;
use clipcoffer_core::{ShelfItem, ShelfItemKind, ShelfOpMode};

use crate::state::AppContext;

#[derive(Clone)]
pub struct ShelfWindowController {
    pub window: adw::ApplicationWindow,
    list: ListBox,
    drop_zone: GtkBox,
    mode_btn: Button,
    toast_overlay: adw::ToastOverlay,
    items: Rc<RefCell<Vec<ShelfItem>>>,
    mode: Rc<RefCell<ShelfOpMode>>,
    _ctx: AppContext,
}

impl ShelfWindowController {
    pub fn new(app: &adw::Application, ctx: AppContext) -> Self {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("ClipCoffer Shelf")
            .default_width(380)
            .default_height(520)
            .hide_on_close(true)
            .build();
        window.add_css_class("clipcoffer-shelf");

        let toast_overlay = adw::ToastOverlay::new();
        let root = GtkBox::new(Orientation::Vertical, 0);

        // --- Header ---
        let header = GtkBox::new(Orientation::Horizontal, 6);
        header.add_css_class("cc-header");

        let title = Label::new(Some("Drag-Drop Shelf"));
        title.add_css_class("cc-title");
        header.append(&title);

        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        header.append(&spacer);

        let mode_btn = Button::with_label("COPY");
        mode_btn.add_css_class("cc-mode-copy");
        mode_btn.set_tooltip_text(Some("Click or hold Shift to switch Copy / Move"));
        header.append(&mode_btn);

        let add_btn = Button::from_icon_name("list-add-symbolic");
        add_btn.set_tooltip_text(Some("Add files to shelf"));
        add_btn.add_css_class("flat");
        header.append(&add_btn);

        let clear_btn = Button::from_icon_name("user-trash-symbolic");
        clear_btn.set_tooltip_text(Some("Clear shelf"));
        clear_btn.add_css_class("flat");
        header.append(&clear_btn);

        let close_btn = Button::from_icon_name("window-close-symbolic");
        close_btn.set_tooltip_text(Some("Hide Shelf"));
        close_btn.add_css_class("flat");
        header.append(&close_btn);

        root.append(&header);

        // --- Drop Zone Banner ---
        let drop_zone = GtkBox::new(Orientation::Vertical, 4);
        drop_zone.add_css_class("cc-shelf-dropzone");
        drop_zone.set_halign(Align::Fill);

        let dz_title = Label::new(Some("Drop files, folders, or images here"));
        dz_title.add_css_class("cc-preview");
        let dz_sub = Label::new(Some("Drag items back out to any app or transfer below"));
        dz_sub.add_css_class("cc-meta");
        drop_zone.append(&dz_title);
        drop_zone.append(&dz_sub);
        root.append(&drop_zone);

        // --- Shelf List ---
        let list = ListBox::new();
        list.set_selection_mode(SelectionMode::None);
        let scroll = ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .child(&list)
            .build();
        root.append(&scroll);

        // --- Footer actions ---
        let footer = GtkBox::new(Orientation::Horizontal, 8);
        footer.set_margin_start(12);
        footer.set_margin_end(12);
        footer.set_margin_top(8);
        footer.set_margin_bottom(10);

        let transfer_btn = Button::with_label("Transfer All to Folder…");
        transfer_btn.add_css_class("suggested-action");
        transfer_btn.set_hexpand(true);
        footer.append(&transfer_btn);
        root.append(&footer);

        toast_overlay.set_child(Some(&root));
        window.set_content(Some(&toast_overlay));

        let controller = Self {
            window: window.clone(),
            list,
            drop_zone: drop_zone.clone(),
            mode_btn: mode_btn.clone(),
            toast_overlay,
            items: Rc::new(RefCell::new(Vec::new())),
            mode: Rc::new(RefCell::new(ShelfOpMode::Copy)),
            _ctx: ctx,
        };

        // --- Native GTK4 File DropTarget (accepts gdk::FileList from Nautilus / desktop) ---
        let drop_target = DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        {
            let dz = drop_zone.clone();
            drop_target.connect_enter(move |_, _, _| {
                dz.add_css_class("cc-shelf-dropzone-active");
                gdk::DragAction::COPY
            });
        }
        {
            let dz = drop_zone.clone();
            drop_target.connect_leave(move |_| {
                dz.remove_css_class("cc-shelf-dropzone-active");
            });
        }
        {
            let c = controller.clone();
            drop_target.connect_drop(move |_, value, _, _| {
                c.drop_zone.remove_css_class("cc-shelf-dropzone-active");
                if let Ok(file_list) = value.get::<gdk::FileList>() {
                    let paths: Vec<PathBuf> = file_list
                        .files()
                        .into_iter()
                        .filter_map(|f| f.path())
                        .collect();
                    if !paths.is_empty() {
                        c.add_paths(paths);
                        return true;
                    }
                }
                false
            });
        }
        window.add_controller(drop_target);

        // Toggle Copy/Move on button click
        {
            let c = controller.clone();
            mode_btn.connect_clicked(move |_| {
                let next = match *c.mode.borrow() {
                    ShelfOpMode::Copy => ShelfOpMode::Move,
                    ShelfOpMode::Move => ShelfOpMode::Copy,
                };
                c.set_mode(next);
            });
        }

        // Shift key switches to Move while held; Esc hides shelf
        let key_ctrl = EventControllerKey::new();
        {
            let c = controller.clone();
            key_ctrl.connect_key_pressed(move |_, key, _, _| {
                if key == gdk::Key::Escape {
                    c.window.set_visible(false);
                    return glib::Propagation::Stop;
                }
                if key == gdk::Key::Shift_L || key == gdk::Key::Shift_R {
                    c.set_mode(ShelfOpMode::Move);
                }
                glib::Propagation::Proceed
            });
        }
        {
            let c = controller.clone();
            key_ctrl.connect_key_released(move |_, key, _, _| {
                if key == gdk::Key::Shift_L || key == gdk::Key::Shift_R {
                    c.set_mode(ShelfOpMode::Copy);
                }
            });
        }
        window.add_controller(key_ctrl);

        // Add files via native GTK4 FileDialog
        {
            let c = controller.clone();
            add_btn.connect_clicked(move |_| {
                let dialog = FileDialog::builder().title("Add Files to Shelf").build();
                let c_inner = c.clone();
                dialog.open_multiple(Some(&c.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(list_model) = res {
                        let mut paths = Vec::new();
                        for idx in 0..list_model.n_items() {
                            if let Some(obj) = list_model.item(idx) {
                                if let Ok(file) = obj.downcast::<gio::File>() {
                                    if let Some(p) = file.path() {
                                        paths.push(p);
                                    }
                                }
                            }
                        }
                        if !paths.is_empty() {
                            c_inner.add_paths(paths);
                        }
                    }
                });
            });
        }

        // Clear all
        {
            let c = controller.clone();
            clear_btn.connect_clicked(move |_| {
                c.items.borrow_mut().clear();
                c.rebuild_list();
                c.show_toast("Shelf cleared");
            });
        }

        // Hide
        {
            let win = window.clone();
            close_btn.connect_clicked(move |_| win.set_visible(false));
        }

        // Transfer all to folder
        {
            let c = controller.clone();
            transfer_btn.connect_clicked(move |_| {
                let sources: Vec<PathBuf> =
                    c.items.borrow().iter().map(|i| i.path.clone()).collect();
                if sources.is_empty() {
                    c.show_toast("Shelf is empty");
                    return;
                }
                let dialog = FileDialog::builder()
                    .title("Choose Destination Folder")
                    .build();
                let c_inner = c.clone();
                let mode = *c.mode.borrow();
                dialog.select_folder(Some(&c.window), gio::Cancellable::NONE, move |res| {
                    if let Ok(folder) = res {
                        if let Some(dest) = folder.path() {
                            match transfer_files(&sources, &dest, mode) {
                                Ok(summary) => {
                                    let verb = if mode == ShelfOpMode::Move {
                                        "Moved"
                                    } else {
                                        "Copied"
                                    };
                                    c_inner.show_toast(&format!(
                                        "{verb} {} item(s) to {}",
                                        summary.succeeded,
                                        dest.display()
                                    ));
                                    if mode == ShelfOpMode::Move && summary.failed.is_empty() {
                                        c_inner.items.borrow_mut().clear();
                                        c_inner.rebuild_list();
                                    }
                                }
                                Err(e) => c_inner.show_toast(&format!("Transfer failed: {e}")),
                            }
                        }
                    }
                });
            });
        }

        controller.rebuild_list();
        controller
    }

    pub fn toggle_visibility(&self) {
        if self.window.is_visible() {
            self.window.set_visible(false);
        } else {
            self.window.present();
        }
    }

    fn set_mode(&self, mode: ShelfOpMode) {
        *self.mode.borrow_mut() = mode;
        match mode {
            ShelfOpMode::Copy => {
                self.mode_btn.set_label("COPY");
                self.mode_btn.remove_css_class("cc-mode-move");
                self.mode_btn.add_css_class("cc-mode-copy");
            }
            ShelfOpMode::Move => {
                self.mode_btn.set_label("MOVE");
                self.mode_btn.remove_css_class("cc-mode-copy");
                self.mode_btn.add_css_class("cc-mode-move");
            }
        }
    }

    fn add_paths(&self, paths: Vec<PathBuf>) {
        let mut added = 0usize;
        {
            let mut items = self.items.borrow_mut();
            for path in paths {
                if !items.iter().any(|existing| existing.path == path) {
                    items.push(ShelfItem::from_path(path));
                    added += 1;
                }
            }
        }
        self.rebuild_list();
        if added > 0 {
            self.show_toast(&format!("Added {added} item(s) to shelf"));
        }
    }

    fn rebuild_list(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }

        let items = self.items.borrow().clone();
        if items.is_empty() {
            let empty = Label::new(Some("Shelf is empty"));
            empty.add_css_class("cc-meta");
            empty.set_margin_top(24);
            let row = ListBoxRow::builder()
                .selectable(false)
                .activatable(false)
                .child(&empty)
                .build();
            self.list.append(&row);
            return;
        }

        for item in items {
            let card = GtkBox::new(Orientation::Horizontal, 8);
            card.add_css_class("cc-shelf-item");

            let icon_name = match item.kind {
                ShelfItemKind::Folder => "folder-symbolic",
                ShelfItemKind::Image => "image-x-generic-symbolic",
                ShelfItemKind::File => "text-x-generic-symbolic",
            };
            let icon = Image::from_icon_name(icon_name);
            icon.set_pixel_size(20);
            card.append(&icon);

            let text_box = GtkBox::new(Orientation::Vertical, 2);
            text_box.set_hexpand(true);
            let name_lbl = Label::new(Some(&item.name));
            name_lbl.set_xalign(0.0);
            name_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
            name_lbl.add_css_class("cc-preview");

            let path_lbl = Label::new(Some(&item.path.display().to_string()));
            path_lbl.set_xalign(0.0);
            path_lbl.set_ellipsize(gtk4::pango::EllipsizeMode::Start);
            path_lbl.add_css_class("cc-meta");

            text_box.append(&name_lbl);
            text_box.append(&path_lbl);
            card.append(&text_box);

            let rm_btn = Button::from_icon_name("window-close-symbolic");
            rm_btn.add_css_class("flat");
            rm_btn.set_valign(Align::Center);
            {
                let c = self.clone();
                let id = item.id.clone();
                rm_btn.connect_clicked(move |_| {
                    c.items.borrow_mut().retain(|i| i.id != id);
                    c.rebuild_list();
                });
            }
            card.append(&rm_btn);

            // Native GTK4 DragSource so users can drag files OUT of the shelf into any Linux app
            let drag_source = DragSource::new();
            drag_source.set_actions(gdk::DragAction::COPY | gdk::DragAction::MOVE);
            let drag_path = item.path.clone();
            drag_source.connect_prepare(move |_, _, _| {
                let gfile = gio::File::for_path(&drag_path);
                let file_list = gdk::FileList::from_array(&[gfile]);
                Some(gdk::ContentProvider::for_value(&file_list.to_value()))
            });
            card.add_controller(drag_source);

            let row = ListBoxRow::builder().child(&card).build();
            self.list.append(&row);
        }
    }

    fn show_toast(&self, msg: &str) {
        let toast = adw::Toast::builder().title(msg).timeout(2).build();
        self.toast_overlay.add_toast(toast);
    }
}
