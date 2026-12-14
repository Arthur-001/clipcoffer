use gtk4::gdk::Display;
use gtk4::CssProvider;

struct ThemePalette {
    bg_from: &'static str,
    bg_to: &'static str,
    card_bg: &'static str,
    card_hover: &'static str,
    border: &'static str,
    accent: &'static str,
    accent_soft: &'static str,
}

fn palette_for(theme_name: &str) -> ThemePalette {
    match theme_name {
        "Purple Dream" => ThemePalette {
            bg_from: "15, 16, 36",
            bg_to: "30, 27, 75",
            card_bg: "38, 36, 88",
            card_hover: "52, 48, 112",
            border: "129, 140, 248",
            accent: "#818cf8",
            accent_soft: "rgba(129, 140, 248, 0.22)",
        },
        "Forest" => ThemePalette {
            bg_from: "12, 24, 22",
            bg_to: "6, 78, 59",
            card_bg: "17, 56, 46",
            card_hover: "22, 74, 60",
            border: "52, 211, 153",
            accent: "#34d399",
            accent_soft: "rgba(52, 211, 153, 0.22)",
        },
        "Sunset" => ThemePalette {
            bg_from: "28, 17, 15",
            bg_to: "124, 45, 18",
            card_bg: "68, 32, 22",
            card_hover: "88, 42, 28",
            border: "251, 146, 60",
            accent: "#fb923c",
            accent_soft: "rgba(251, 146, 60, 0.22)",
        },
        "Ocean" => ThemePalette {
            bg_from: "11, 21, 35",
            bg_to: "12, 74, 110",
            card_bg: "18, 48, 74",
            card_hover: "24, 64, 96",
            border: "56, 189, 248",
            accent: "#38bdf8",
            accent_soft: "rgba(56, 189, 248, 0.22)",
        },
        "Clean Light" => ThemePalette {
            bg_from: "241, 245, 249",
            bg_to: "226, 232, 240",
            card_bg: "255, 255, 255",
            card_hover: "241, 245, 249",
            border: "148, 163, 184",
            accent: "#0284c7",
            accent_soft: "rgba(2, 132, 199, 0.18)",
        },
        "Default" | "Default Shelf" => ThemePalette {
            bg_from: "30, 44, 52",
            bg_to: "30, 44, 52",
            card_bg: "38, 54, 64",
            card_hover: "48, 68, 80",
            border: "100, 116, 139",
            accent: "#38bdf8",
            accent_soft: "rgba(56, 189, 248, 0.20)",
        },
        _ => ThemePalette {
            bg_from: "15, 23, 42",
            bg_to: "30, 41, 59",
            card_bg: "30, 41, 59",
            card_hover: "43, 56, 78",
            border: "100, 116, 139",
            accent: "#38bdf8",
            accent_soft: "rgba(56, 189, 248, 0.20)",
        },
    }
}

pub fn build_css(
    main_theme: &str,
    main_opacity: f32,
    shelf_theme: &str,
    shelf_opacity: f32,
    clipboard_font_size: i32,
) -> String {
    let sys_dark = libadwaita::StyleManager::default().is_dark();
    let resolved_main = if main_theme == "Follow System" {
        if sys_dark { "Default Dark" } else { "Clean Light" }
    } else {
        main_theme
    };
    let resolved_shelf = if shelf_theme == "Follow System" {
        if sys_dark { "Default" } else { "Clean Light" }
    } else {
        shelf_theme
    };

    let main_is_light = resolved_main == "Clean Light";
    let shelf_is_light = resolved_shelf == "Clean Light";

    let m = palette_for(resolved_main);
    let s = palette_for(resolved_shelf);
    let mo = main_opacity.clamp(0.45, 1.0);
    let so = shelf_opacity.clamp(0.45, 1.0);
    let font_sz = clipboard_font_size.clamp(10, 22);

    let main_fg = if main_is_light { "#0f172a" } else { "#f1f5f9" };
    let main_title_fg = if main_is_light { "#0f172a" } else { "#f8fafc" };
    let main_header_bg = if main_is_light {
        "rgba(255, 255, 255, 0.78)"
    } else {
        "rgba(15, 23, 42, 0.55)"
    };
    let main_search_bg = if main_is_light {
        "rgba(255, 255, 255, 0.88)"
    } else {
        "rgba(15, 23, 42, 0.65)"
    };
    let shelf_fg = if shelf_is_light { "#0f172a" } else { "#f1f5f9" };

    format!(
        r#"
window.clipcoffer-main {{
    background: linear-gradient(155deg, rgba({m_from}, {mo:.2}), rgba({m_to}, {mo:.2}));
    color: {main_fg};
}}

.cc-main-surface {{
    background: transparent;
}}

.cc-dialog-surface {{
    background: linear-gradient(155deg, rgba({m_from}, 0.98), rgba({m_to}, 0.98));
}}

window.clipcoffer-shelf {{
    background: linear-gradient(155deg, rgba({s_from}, {so:.2}), rgba({s_to}, {so:.2}));
    color: {shelf_fg};
}}

.cc-header {{
    background: {main_header_bg};
    border-bottom: 1px solid rgba({m_border}, 0.28);
    padding: 6px 10px;
}}

.cc-title {{
    font-weight: 700;
    font-size: 14px;
    letter-spacing: 0.3px;
    color: {main_title_fg};
}}

.cc-version {{
    font-size: 10px;
    font-weight: 500;
    color: rgba(148, 163, 184, 0.85);
}}

.cc-search {{
    background: {main_search_bg};
    border: 1px solid rgba({m_border}, 0.35);
    border-radius: 10px;
    padding: 4px 10px;
    color: {main_title_fg};
    min-height: 36px;
}}

.cc-chip {{
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 999px;
    min-height: 24px;
}}

.cc-symbol-btn {{
    font-size: 20px;
    min-width: 38px;
    min-height: 38px;
    padding: 4px;
    border-radius: 8px;
}}

.cc-preview-text {{
    background: {main_search_bg};
    color: {main_fg};
    border-radius: 8px;
    font-size: {font_sz}px;
}}

.cc-search:focus-within {{
    border-color: {m_accent};
    box-shadow: 0 0 0 2px {m_accent_soft};
}}

.cc-textarea-wrap {{
    background: rgba(15, 23, 42, 0.65);
    border: 1px solid rgba({m_border}, 0.35);
    border-radius: 10px;
    padding: 4px;
}}

.cc-textarea-wrap:focus-within {{
    border-color: {m_accent};
    box-shadow: 0 0 0 2px {m_accent_soft};
}}

textview.cc-textarea,
textview.cc-textarea text {{
    background: transparent;
    color: #f8fafc;
    font-size: 13px;
}}

.cc-card {{
    background: rgba({m_card}, 0.72);
    border: 1px solid rgba({m_border}, 0.24);
    border-radius: 12px;
    padding: 10px 12px;
    margin: 4px 10px;
}}

.cc-card:hover {{
    background: rgba({m_hover}, 0.88);
    border-color: rgba({m_border}, 0.55);
}}

.cc-card-pinned {{
    border-left: 3px solid {m_accent};
}}

.cc-card-selected {{
    background: {m_accent_soft};
    border: 1.5px solid {m_accent};
}}

.cc-card-selected:hover {{
    background: {m_accent_soft};
    border-color: {m_accent};
}}

.cc-sel-badge {{
    min-width: 24px;
    min-height: 24px;
    border-radius: 999px;
    border: 1.5px solid rgba({m_border}, 0.65);
    background: rgba({m_hover}, 0.45);
    color: #94a3b8;
    font-size: 11px;
    font-weight: 800;
}}

.cc-sel-badge-active {{
    background: {m_accent};
    border-color: {m_accent};
    color: #0b1120;
}}

.cc-multi-panel {{
    background: rgba({m_card}, 0.94);
    border-top: 1px solid rgba({m_border}, 0.38);
    padding: 8px 12px 6px 12px;
}}

.cc-merge-chip {{
    background: {m_accent_soft};
    border: 1px solid rgba({m_border}, 0.48);
    border-radius: 999px;
    padding: 2px 9px 2px 3px;
    min-height: 24px;
}}

.cc-merge-chip:hover {{
    border-color: {m_accent};
}}

.cc-merge-chip-num {{
    min-width: 18px;
    min-height: 18px;
    border-radius: 999px;
    background: {m_accent};
    color: #0b1120;
    font-size: 10px;
    font-weight: 800;
}}

.cc-merge-chip-text {{
    color: #f1f5f9;
    font-size: 11px;
    font-weight: 600;
}}

.cc-merge-arrow {{
    color: {m_accent};
    font-size: 11px;
    font-weight: 700;
}}

.cc-preview {{
    color: #f1f5f9;
    font-size: 13px;
}}

.cc-main-surface .cc-preview {{
    font-size: {font_sz}px;
}}

.cc-meta {{
    color: #94a3b8;
    font-size: 11px;
}}

.cc-badge {{
    background: {m_accent_soft};
    color: {m_accent};
    border-radius: 6px;
    padding: 2px 7px;
    font-size: 10px;
    font-weight: 700;
}}

.cc-badge-secret {{
    background: rgba(244, 63, 94, 0.22);
    color: #fb7185;
    border-radius: 6px;
    padding: 2px 7px;
    font-size: 10px;
    font-weight: 700;
}}

.cc-secret-masked {{
    font-family: monospace;
    letter-spacing: 2px;
    color: #94a3b8;
    background: rgba(15, 23, 42, 0.65);
    border-radius: 6px;
    padding: 3px 8px;
}}

.cc-shortcut-pill {{
    background: {m_accent_soft};
    color: {m_accent};
    font-family: monospace;
    font-weight: 700;
    font-size: 12px;
    border-radius: 6px;
    padding: 2px 8px;
}}

.cc-shelf-dropzone {{
    border: 2px dashed rgba({s_border}, 0.45);
    border-radius: 14px;
    margin: 10px;
    padding: 16px;
    background: rgba(15, 23, 42, 0.35);
    transition: border-color 120ms ease, background 120ms ease;
}}

.cc-shelf-dropzone-active {{
    border-color: {s_accent};
    background: {s_accent_soft};
}}

.cc-shelf-item {{
    background: rgba({s_card}, 0.78);
    border: 1px solid rgba({s_border}, 0.28);
    border-radius: 10px;
    padding: 6px 10px;
    margin: 3px 0;
}}

.cc-shelf-card {{
    background: rgba({s_card}, 0.58);
    border: 1px solid rgba({s_border}, 0.36);
    border-radius: 14px;
    padding: 10px;
    margin: 6px 10px;
    transition: border-color 120ms ease, background 120ms ease;
}}

.cc-shelf-card-drop-active {{
    border-color: {s_accent};
    background: {s_accent_soft};
}}

.cc-drag-pill {{
    background: rgba(203, 213, 225, 0.38);
    border-radius: 999px;
    min-width: 34px;
    min-height: 4px;
}}

.cc-compact-header {{
    padding: 8px 10px 2px 10px;
}}

.cc-expanded-header {{
    padding: 8px 10px 6px 10px;
}}

.cc-count-pill {{
    background: rgba(15, 23, 42, 0.58);
    border: 1px solid rgba({s_border}, 0.30);
    border-radius: 10px;
    padding: 4px 12px;
    font-size: 12px;
    font-weight: 600;
    color: #e2e8f0;
}}

.cc-count-pill:hover {{
    background: rgba({s_card}, 0.85);
    border-color: rgba({s_border}, 0.55);
}}

.cc-compact-stack {{
    background: rgba(15, 23, 42, 0.32);
    border: 1px solid rgba({s_border}, 0.22);
    border-radius: 14px;
    padding: 12px;
    margin: 6px 16px;
    transition: border-color 120ms ease, background 120ms ease;
}}

.cc-compact-stack-active {{
    border: 2px dashed {s_accent};
    background: {s_accent_soft};
}}

.cc-view-switcher {{
    background: rgba(15, 23, 42, 0.55);
    border: 1px solid rgba({s_border}, 0.28);
    border-radius: 8px;
    padding: 2px;
}}

.cc-view-switcher button {{
    min-width: 26px;
    min-height: 24px;
    padding: 2px 6px;
    border-radius: 6px;
}}

.cc-view-switcher button:checked {{
    background: rgba({s_border}, 0.35);
    color: #f8fafc;
}}

.cc-grid-tile {{
    background: rgba(15, 23, 42, 0.42);
    border: 1px solid rgba({s_border}, 0.22);
    border-radius: 10px;
    padding: 6px;
    transition: background 120ms ease, border-color 120ms ease;
}}

.cc-grid-tile:hover {{
    background: rgba({s_card}, 0.78);
    border-color: rgba({s_border}, 0.50);
}}

.cc-list-tile {{
    background: rgba(15, 23, 42, 0.42);
    border: 1px solid rgba({s_border}, 0.22);
    border-radius: 10px;
    padding: 6px 10px;
    transition: background 120ms ease, border-color 120ms ease;
}}

.cc-list-tile:hover {{
    background: rgba({s_card}, 0.78);
    border-color: rgba({s_border}, 0.50);
}}

.cc-tile-label {{
    font-size: 11px;
    font-weight: 500;
    color: #e2e8f0;
}}

/* 12 Per-Shelf Color Templates */
window.cc-shelf-color-0, .cc-swatch-0, .cc-hub-thumb-0 {{ background: rgba(30, 44, 52, {so:.2}); }}
window.cc-shelf-color-1, .cc-swatch-1, .cc-hub-thumb-1 {{ background: rgba(112, 22, 58, {so:.2}); }}
window.cc-shelf-color-2, .cc-swatch-2, .cc-hub-thumb-2 {{ background: rgba(118, 42, 40, {so:.2}); }}
window.cc-shelf-color-3, .cc-swatch-3, .cc-hub-thumb-3 {{ background: rgba(115, 54, 18, {so:.2}); }}
window.cc-shelf-color-4, .cc-swatch-4, .cc-hub-thumb-4 {{ background: rgba(108, 84, 20, {so:.2}); }}
window.cc-shelf-color-5, .cc-swatch-5, .cc-hub-thumb-5 {{ background: rgba(24, 78, 36, {so:.2}); }}
window.cc-shelf-color-6, .cc-swatch-6, .cc-hub-thumb-6 {{ background: rgba(20, 86, 92, {so:.2}); }}
window.cc-shelf-color-7, .cc-swatch-7, .cc-hub-thumb-7 {{ background: rgba(20, 88, 72, {so:.2}); }}
window.cc-shelf-color-8, .cc-swatch-8, .cc-hub-thumb-8 {{ background: rgba(24, 62, 114, {so:.2}); }}
window.cc-shelf-color-9, .cc-swatch-9, .cc-hub-thumb-9 {{ background: rgba(68, 48, 108, {so:.2}); }}
window.cc-shelf-color-10, .cc-swatch-10, .cc-hub-thumb-10 {{ background: rgba(94, 38, 112, {so:.2}); }}
window.cc-shelf-color-11, .cc-swatch-11, .cc-hub-thumb-11 {{ background: rgba(74, 58, 44, {so:.2}); }}

.cc-color-swatch {{
    min-width: 28px;
    min-height: 28px;
    border-radius: 7px;
    border: 2px solid transparent;
    padding: 0;
}}

.cc-swatch-0 {{ background: #2c3e48; }}
.cc-swatch-1 {{ background: #c2185b; }}
.cc-swatch-2 {{ background: #dc4c46; }}
.cc-swatch-3 {{ background: #d85a10; }}
.cc-swatch-4 {{ background: #d4a017; }}
.cc-swatch-5 {{ background: #197a26; }}
.cc-swatch-6 {{ background: #12969c; }}
.cc-swatch-7 {{ background: #139b78; }}
.cc-swatch-8 {{ background: #1565c0; }}
.cc-swatch-9 {{ background: #7251a8; }}
.cc-swatch-10 {{ background: #9c3db5; }}
.cc-swatch-11 {{ background: #6b5b4b; }}

.cc-color-swatch-active {{
    border: 2px solid #38bdf8;
    box-shadow: 0 0 0 1px rgba(56, 189, 248, 0.55);
}}

.cc-shelf-settings-box {{
    background: rgba(15, 23, 42, 0.42);
    border: 1px solid rgba({s_border}, 0.24);
    border-radius: 12px;
    padding: 10px 12px;
    margin: 4px 12px;
}}

.cc-hub-row {{
    padding: 8px 12px;
    border-radius: 10px;
    margin: 2px 8px;
    transition: background 120ms ease;
}}

.cc-hub-row:hover {{
    background: rgba({s_card}, 0.65);
}}

.cc-hub-thumb {{
    border-radius: 8px;
    min-width: 44px;
    min-height: 44px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    padding: 4px;
}}

.cc-hub-footer {{
    border-top: 1px solid rgba({s_border}, 0.22);
    padding: 6px 10px;
}}

.cc-tile-remove {{
    min-width: 20px;
    min-height: 20px;
    padding: 0;
    border-radius: 999px;
    background: rgba(15, 23, 42, 0.78);
    color: #cbd5e1;
}}

.cc-tile-remove:hover {{
    background: rgba(239, 68, 68, 0.85);
    color: #ffffff;
}}

.cc-expanded-drop-active {{
    border: 2px dashed {s_accent};
    border-radius: 12px;
    background: {s_accent_soft};
}}

.cc-mode-copy {{
    background: rgba(56, 189, 248, 0.22);
    color: #38bdf8;
    border-radius: 8px;
    padding: 3px 10px;
    font-weight: 700;
    font-size: 11px;
}}

.cc-mode-move {{
    background: rgba(251, 146, 60, 0.25);
    color: #fb923c;
    border-radius: 8px;
    padding: 3px 10px;
    font-weight: 700;
    font-size: 11px;
}}

.cc-warn-banner {{
    background: rgba(245, 158, 11, 0.16);
    border: 1px solid rgba(245, 158, 11, 0.45);
    border-radius: 10px;
    padding: 5px 8px;
    margin: 2px 10px 4px 10px;
}}

.cc-warn-text {{
    color: #fbbf24;
    font-size: 11px;
    font-weight: 600;
}}

.cc-tile-missing {{
    opacity: 0.62;
    border: 1px dashed rgba(245, 158, 11, 0.65);
}}

.cc-ocr-topbar {{
    background: rgba(15, 23, 42, 0.90);
    border: 1px solid rgba(56, 189, 248, 0.72);
    border-radius: 999px;
    padding: 2px 8px 2px 10px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.45);
}}

.cc-ocr-topbar-label {{
    color: #f8fafc;
    font-size: 11px;
    font-weight: 500;
}}

.cc-ocr-lang-btn > button {{
    min-height: 22px;
    padding: 1px 8px;
    font-size: 11px;
    font-weight: 600;
    color: #38bdf8;
    background: rgba(56, 189, 248, 0.14);
    border: 1px solid rgba(56, 189, 248, 0.40);
    border-radius: 999px;
}}

.cc-ocr-lang-btn > button:hover {{
    background: rgba(56, 189, 248, 0.25);
}}

list, list row {{
    background: transparent;
}}

list row:selected {{
    background: transparent;
}}

list row:selected .cc-card {{
    border-color: {m_accent};
    box-shadow: 0 0 0 1px {m_accent};
}}
"#,
        m_from = m.bg_from,
        m_to = m.bg_to,
        m_card = m.card_bg,
        m_hover = m.card_hover,
        m_border = m.border,
        m_accent = m.accent,
        m_accent_soft = m.accent_soft,
        s_from = s.bg_from,
        s_to = s.bg_to,
        s_card = s.card_bg,
        s_border = s.border,
        s_accent = s.accent,
        s_accent_soft = s.accent_soft,
        font_sz = font_sz,
    )
}

pub fn apply_css(
    provider: &CssProvider,
    main_theme: &str,
    main_opacity: f32,
    shelf_theme: &str,
    shelf_opacity: f32,
    clipboard_font_size: i32,
) {
    let css = build_css(
        main_theme,
        main_opacity,
        shelf_theme,
        shelf_opacity,
        clipboard_font_size,
    );
    provider.load_from_string(&css);
}

pub fn install_css_provider() -> CssProvider {
    let provider = CssProvider::new();
    if let Some(display) = Display::default() {
        gtk4::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    provider
}
