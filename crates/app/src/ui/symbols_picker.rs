use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::{
    Align, Box as GtkBox, Button, Entry, FlowBox, Label, Orientation, ScrolledWindow, SearchEntry,
    SelectionMode, ToggleButton,
};

use clipcoffer_core::models::{ClipboardItemType, NewClipboardItem};
use clipcoffer_core::symbols::{
    lookup_symbol_entry, search_all_symbols, search_emojis, search_general_symbols,
    search_math_symbols, SymbolEntry, EMOJI_CATEGORIES, MATH_CATEGORIES, SYMBOL_CATEGORIES,
};

use crate::state::AppContext;

#[derive(Clone, Copy, PartialEq, Eq)]
enum SymbolsMode {
    Emoji,
    Symbols,
    Math,
    Recent,
}

fn format_symbol_tooltip(entry: &SymbolEntry) -> String {
    if entry.codepoint.is_empty() {
        format!("{} ({})", entry.name, entry.category)
    } else {
        format!("{} · {} ({})", entry.name, entry.codepoint, entry.category)
    }
}

/// Builds a persistent, non-closing Emoji & Math Symbols picker widget.
/// Clicking any emoji or math symbol appends it to the Compose Bar without closing
/// the window or showing pop-up toasts; clicking Copy copies it to the clipboard and
/// records it in Clipboard History.
pub fn build_symbols_picker_widget(
    ctx: AppContext,
    on_copied: Rc<dyn Fn()>,
) -> GtkBox {
    let root = GtkBox::new(Orientation::Vertical, 6);
    root.set_vexpand(true);
    root.set_hexpand(true);
    root.set_margin_top(6);
    root.set_margin_bottom(8);
    root.set_margin_start(8);
    root.set_margin_end(8);

    // Top row: Sub-tabs (Emoji | Symbols | Math | Recent) + Search
    let top_row = GtkBox::new(Orientation::Horizontal, 6);
    let emoji_tab = ToggleButton::with_label("Emoji");
    emoji_tab.set_active(true);
    emoji_tab.add_css_class("flat");

    let symbols_tab = ToggleButton::with_label("Symbols");
    symbols_tab.set_group(Some(&emoji_tab));
    symbols_tab.add_css_class("flat");

    let math_tab = ToggleButton::with_label("Math");
    math_tab.set_group(Some(&emoji_tab));
    math_tab.add_css_class("flat");

    let recent_tab = ToggleButton::with_label("Recent");
    recent_tab.set_group(Some(&emoji_tab));
    recent_tab.add_css_class("flat");

    let search = SearchEntry::new();
    search.set_placeholder_text(Some(
        "Search emoji, symbols, math (e.g. em dash, star, rectangle, integral)…",
    ));
    search.set_hexpand(true);

    top_row.append(&emoji_tab);
    top_row.append(&symbols_tab);
    top_row.append(&math_tab);
    top_row.append(&recent_tab);
    top_row.append(&search);
    root.append(&top_row);

    // Wrapping category chips (no awkward horizontal scrollbar)
    let cat_flow = FlowBox::new();
    cat_flow.set_valign(Align::Start);
    cat_flow.set_selection_mode(SelectionMode::None);
    cat_flow.set_homogeneous(false);
    cat_flow.set_min_children_per_line(3);
    cat_flow.set_max_children_per_line(10);
    cat_flow.set_row_spacing(4);
    cat_flow.set_column_spacing(4);
    root.append(&cat_flow);

    // Symbol grid
    let grid_scroll = ScrolledWindow::builder()
        .vexpand(true)
        .hexpand(true)
        .build();
    let flow = FlowBox::new();
    flow.set_valign(Align::Start);
    flow.set_selection_mode(SelectionMode::None);
    flow.set_homogeneous(true);
    flow.set_min_children_per_line(6);
    flow.set_max_children_per_line(12);
    flow.set_row_spacing(4);
    flow.set_column_spacing(4);
    grid_scroll.set_child(Some(&flow));
    root.append(&grid_scroll);

    // Persistent Multi-Symbol Compose Bar at bottom (stays open as user clicks multiple symbols)
    let compose_row = GtkBox::new(Orientation::Horizontal, 6);
    let compose_entry = Entry::new();
    compose_entry.set_placeholder_text(Some(
        "Click emojis/symbols to collect here, then click Copy…",
    ));
    compose_entry.set_hexpand(true);

    let copy_all_btn = Button::with_label("Copy");
    copy_all_btn.add_css_class("suggested-action");
    let clear_btn = Button::with_label("Clear");
    clear_btn.add_css_class("flat");

    compose_row.append(&compose_entry);
    compose_row.append(&copy_all_btn);
    compose_row.append(&clear_btn);
    root.append(&compose_row);

    let mode = Rc::new(RefCell::new(SymbolsMode::Emoji));
    let active_cat = Rc::new(RefCell::new("All".to_string()));
    let render_gen = Rc::new(Cell::new(0u64));

    let populate_grid: Rc<dyn Fn()> = {
        let mode_c = mode.clone();
        let cat_c = active_cat.clone();
        let search_c = search.clone();
        let flow_c = flow.clone();
        let ctx_c = ctx.clone();
        let compose_c = compose_entry.clone();
        let gen_c = render_gen.clone();

        Rc::new(move || {
            let my_gen = gen_c.get().wrapping_add(1);
            gen_c.set(my_gen);

            while let Some(child) = flow_c.first_child() {
                flow_c.remove(&child);
            }

            let q = search_c.text().to_string();
            let cat = cat_c.borrow().clone();
            let m = *mode_c.borrow();

            let mut entries: Vec<SymbolEntry> = match m {
                SymbolsMode::Emoji => search_emojis(&q, &cat, usize::MAX),
                SymbolsMode::Symbols => search_general_symbols(&q, &cat),
                SymbolsMode::Math => search_math_symbols(&q, &cat),
                SymbolsMode::Recent => {
                    let recents = ctx_c
                        .db
                        .lock()
                        .ok()
                        .and_then(|db| db.get_recent_symbols(60).ok())
                        .unwrap_or_default();
                    let q_lc = q.trim().to_ascii_lowercase();
                    recents
                        .into_iter()
                        .map(|r| lookup_symbol_entry(&r.symbol, &r.kind))
                        .filter(|e| {
                            q_lc.is_empty()
                                || e.name.to_ascii_lowercase().contains(&q_lc)
                                || e.keywords.to_ascii_lowercase().contains(&q_lc)
                                || e.codepoint.to_ascii_lowercase().contains(&q_lc)
                                || e.glyph == q.trim()
                        })
                        .collect()
                }
            };

            // Cross-tab fallback: if a non-empty search finds nothing in the current tab,
            // automatically search across Symbols, Math, and Emoji so users never hit a dead end.
            if entries.is_empty() && !q.trim().is_empty() {
                entries = search_all_symbols(&q, 120);
            }

            if entries.is_empty() {
                let empty = Label::new(Some("No matching symbols found."));
                empty.add_css_class("cc-meta");
                flow_c.insert(&empty, -1);
                return;
            }

            let make_btn = |entry: &SymbolEntry| -> Button {
                let btn = Button::with_label(&entry.glyph);
                btn.add_css_class("flat");
                btn.add_css_class("cc-symbol-btn");
                btn.set_tooltip_text(Some(&format_symbol_tooltip(entry)));

                let glyph = entry.glyph.clone();
                let name = entry.name.clone();
                let kind = if entry.is_emoji { "emoji" } else { "math" };
                let ctx_click = ctx_c.clone();
                let compose_click = compose_c.clone();

                btn.connect_clicked(move |_| {
                    let mut current = compose_click.text().to_string();
                    current.push_str(&glyph);
                    compose_click.set_text(&current);
                    compose_click.set_position(-1);

                    if let Ok(db) = ctx_click.db.lock() {
                        let _ = db.record_recent_symbol(&glyph, kind);
                    }
                    tracing::debug!("Selected symbol '{glyph}' ({name})");
                });
                btn
            };

            // Insert the first 96 immediately (<5ms) so switching tabs/categories is instant,
            // then stream the rest in small idle batches so the UI never freezes.
            let immediate_count = entries.len().min(96);
            for entry in &entries[..immediate_count] {
                flow_c.insert(&make_btn(entry), -1);
            }

            if entries.len() > immediate_count {
                let remaining = Rc::new(RefCell::new(entries.into_iter().skip(immediate_count)));
                let flow_bg = flow_c.clone();
                let gen_bg = gen_c.clone();
                let ctx_bg = ctx_c.clone();
                let compose_bg = compose_c.clone();
                glib::idle_add_local(move || {
                    if gen_bg.get() != my_gen {
                        return glib::ControlFlow::Break;
                    }
                    let mut iter = remaining.borrow_mut();
                    for _ in 0..72 {
                        let Some(entry) = iter.next() else {
                            return glib::ControlFlow::Break;
                        };
                        let btn = Button::with_label(&entry.glyph);
                        btn.add_css_class("flat");
                        btn.add_css_class("cc-symbol-btn");
                        btn.set_tooltip_text(Some(&format_symbol_tooltip(&entry)));

                        let glyph = entry.glyph;
                        let name = entry.name;
                        let kind = if entry.is_emoji { "emoji" } else { "math" };
                        let ctx_click = ctx_bg.clone();
                        let compose_click = compose_bg.clone();
                        btn.connect_clicked(move |_| {
                            let mut current = compose_click.text().to_string();
                            current.push_str(&glyph);
                            compose_click.set_text(&current);
                            compose_click.set_position(-1);

                            if let Ok(db) = ctx_click.db.lock() {
                                let _ = db.record_recent_symbol(&glyph, kind);
                            }
                            tracing::debug!("Selected symbol '{glyph}' ({name})");
                        });
                        flow_bg.insert(&btn, -1);
                    }
                    glib::ControlFlow::Continue
                });
            }
        })
    };

    let rebuild_categories: Rc<dyn Fn()> = {
        let mode_c = mode.clone();
        let cat_c = active_cat.clone();
        let cat_flow_c = cat_flow.clone();
        let populate_c = populate_grid.clone();

        Rc::new(move || {
            while let Some(child) = cat_flow_c.first_child() {
                cat_flow_c.remove(&child);
            }
            let cats: &[&str] = match *mode_c.borrow() {
                SymbolsMode::Emoji => EMOJI_CATEGORIES,
                SymbolsMode::Symbols => SYMBOL_CATEGORIES,
                SymbolsMode::Math => MATH_CATEGORIES,
                SymbolsMode::Recent => &[],
            };
            *cat_c.borrow_mut() = "All".to_string();
            cat_flow_c.set_visible(!cats.is_empty());

            let mut first_btn: Option<ToggleButton> = None;
            for &cat_name in cats {
                let chip = ToggleButton::with_label(cat_name);
                chip.add_css_class("flat");
                chip.add_css_class("cc-chip");
                if let Some(ref group) = first_btn {
                    chip.set_group(Some(group));
                } else {
                    chip.set_active(true);
                    first_btn = Some(chip.clone());
                }
                let cat_inner = cat_c.clone();
                let pop_inner = populate_c.clone();
                let name_owned = cat_name.to_string();
                chip.connect_toggled(move |b| {
                    if b.is_active() {
                        *cat_inner.borrow_mut() = name_owned.clone();
                        pop_inner();
                    }
                });
                cat_flow_c.insert(&chip, -1);
            }
        })
    };

    // Initial render
    rebuild_categories();
    populate_grid();

    // Tab switches
    {
        let m = mode.clone();
        let rc = rebuild_categories.clone();
        let pg = populate_grid.clone();
        emoji_tab.connect_toggled(move |b| {
            if b.is_active() {
                *m.borrow_mut() = SymbolsMode::Emoji;
                rc();
                pg();
            }
        });
    }
    {
        let m = mode.clone();
        let rc = rebuild_categories.clone();
        let pg = populate_grid.clone();
        symbols_tab.connect_toggled(move |b| {
            if b.is_active() {
                *m.borrow_mut() = SymbolsMode::Symbols;
                rc();
                pg();
            }
        });
    }
    {
        let m = mode.clone();
        let rc = rebuild_categories.clone();
        let pg = populate_grid.clone();
        math_tab.connect_toggled(move |b| {
            if b.is_active() {
                *m.borrow_mut() = SymbolsMode::Math;
                rc();
                pg();
            }
        });
    }
    {
        let m = mode.clone();
        let rc = rebuild_categories.clone();
        let pg = populate_grid.clone();
        recent_tab.connect_toggled(move |b| {
            if b.is_active() {
                *m.borrow_mut() = SymbolsMode::Recent;
                rc();
                pg();
            }
        });
    }

    // Search filter
    {
        let pg = populate_grid.clone();
        search.connect_search_changed(move |_| pg());
    }

    // Compose bar actions
    {
        let ce = compose_entry.clone();
        let ctx_c = ctx.clone();
        let on_copied_c = on_copied.clone();
        copy_all_btn.connect_clicked(move |_| {
            let txt = ce.text().to_string();
            if !txt.is_empty() {
                ctx_c.write_guard.mark_written(txt.as_bytes());
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(&txt);
                }
                let preview: String = txt.chars().take(140).collect();
                ctx_c.record_clipboard_item(NewClipboardItem {
                    content: txt.clone(),
                    item_type: ClipboardItemType::Text,
                    preview: Some(preview),
                    html_content: None,
                    image_bytes: None,
                    source_app: Some("ClipCoffer Symbols".into()),
                });
                on_copied_c();
                tracing::debug!("Copied symbols '{}' to clipboard and recorded in history", txt);
            }
        });
    }
    {
        let ce = compose_entry.clone();
        clear_btn.connect_clicked(move |_| ce.set_text(""));
    }

    root
}
