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

pub fn build_css(main_theme: &str, main_opacity: f32, shelf_theme: &str, shelf_opacity: f32) -> String {
    let m = palette_for(main_theme);
    let s = palette_for(shelf_theme);
    let mo = main_opacity.clamp(0.45, 1.0);
    let so = shelf_opacity.clamp(0.45, 1.0);

    format!(
        r#"
window.clipcoffer-main {{
    background: linear-gradient(155deg, rgba({m_from}, {mo:.2}), rgba({m_to}, {mo:.2}));
    color: #f1f5f9;
}}

window.clipcoffer-shelf {{
    background: linear-gradient(155deg, rgba({s_from}, {so:.2}), rgba({s_to}, {so:.2}));
    color: #f1f5f9;
}}

.cc-header {{
    background: rgba(15, 23, 42, 0.55);
    border-bottom: 1px solid rgba({m_border}, 0.28);
    padding: 6px 10px;
}}

.cc-title {{
    font-weight: 700;
    font-size: 14px;
    letter-spacing: 0.3px;
    color: #f8fafc;
}}

.cc-search {{
    background: rgba(15, 23, 42, 0.65);
    border: 1px solid rgba({m_border}, 0.35);
    border-radius: 10px;
    padding: 4px 10px;
    color: #f8fafc;
    min-height: 36px;
}}

.cc-search:focus-within {{
    border-color: {m_accent};
    box-shadow: 0 0 0 2px {m_accent_soft};
}}

.cc-card {{
    background: rgba({m_card}, 0.72);
    border: 1px solid rgba({m_border}, 0.24);
    border-radius: 12px;
    padding: 10px 12px;
    margin: 4px 10px;
    transition: background 120ms ease, border-color 120ms ease;
}}

.cc-card:hover {{
    background: rgba({m_hover}, 0.88);
    border-color: rgba({m_border}, 0.55);
}}

.cc-card-pinned {{
    border-left: 3px solid {m_accent};
}}

.cc-preview {{
    color: #f1f5f9;
    font-size: 13px;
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
    padding: 8px 10px;
    margin: 4px 10px;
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
    )
}

pub fn apply_css(provider: &CssProvider, main_theme: &str, main_opacity: f32, shelf_theme: &str, shelf_opacity: f32) {
    let css = build_css(main_theme, main_opacity, shelf_theme, shelf_opacity);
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
