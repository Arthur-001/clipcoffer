use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APP_ID: &str = "io.github.clipcoffer.ClipCoffer";
pub const APP_NAME: &str = "ClipCoffer";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardItemType {
    Text,
    Image,
    Link,
    Color,
    File,
}

impl ClipboardItemType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
            Self::Link => "link",
            Self::Color => "color",
            Self::File => "file",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "image" => Self::Image,
            "link" => Self::Link,
            "color" => Self::Color,
            "file" => Self::File,
            _ => Self::Text,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardItem {
    pub id: String,
    pub content: String,
    #[serde(rename = "type")]
    pub item_type: ClipboardItemType,
    pub timestamp: i64,
    pub is_pinned: bool,
    pub pin_order: i64,
    pub preview: Option<String>,
    pub html_content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub source_app: Option<String>,
    #[serde(default)]
    pub collection_id: Option<i64>,
    #[serde(default)]
    pub ocr_text: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewClipboardItem {
    pub content: String,
    #[serde(rename = "type")]
    pub item_type: ClipboardItemType,
    pub preview: Option<String>,
    pub html_content: Option<String>,
    pub image_bytes: Option<Vec<u8>>,
    #[serde(default)]
    pub source_app: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: i64,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentSymbol {
    pub symbol: String,
    pub kind: String,
    pub used_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PinUpdate {
    pub id: String,
    pub order: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplacementItem {
    pub id: i64,
    pub shortcut: String,
    pub content: String,
    pub is_secret: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewReplacementItem {
    pub shortcut: String,
    pub content: String,
    pub is_secret: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub max_history_size: i32,
    pub auto_start: bool,
    pub hotkey: String,
    pub theme: String,
    pub window_opacity: f32,
    pub window_width: i32,
    pub window_height: i32,
    pub center_window: bool,
    pub shelf_enabled: bool,
    pub shelf_hotkey: String,
    pub shelf_theme: String,
    pub shelf_opacity: f32,
    #[serde(default)]
    pub paste_as_plain_text: bool,
    #[serde(default = "default_true")]
    pub shortcut_expander_enabled: bool,
    #[serde(default = "default_true")]
    pub shelf_shake_enabled: bool,
    #[serde(default = "default_true")]
    pub auto_paste: bool,
    #[serde(default = "default_true")]
    pub capture_images: bool,
    #[serde(default = "default_true")]
    pub clipboard_auto_hide: bool,
    #[serde(default = "default_font_size")]
    pub clipboard_font_size: i32,
    #[serde(default = "default_image_size")]
    pub clipboard_image_size: i32,
    #[serde(default = "default_tray_action")]
    pub tray_primary_action: String,
    #[serde(default = "default_shake_sensitivity")]
    pub shake_sensitivity: String,
    #[serde(default)]
    pub shelf_default_copy: bool,
    #[serde(default = "default_true")]
    pub shelf_auto_hide: bool,
    #[serde(default)]
    pub shelf_auto_prune_missing: bool,
    #[serde(default = "default_shelf_layout")]
    pub shelf_default_layout: String,
    #[serde(default)]
    pub shelf_default_color: usize,
    #[serde(default = "default_true")]
    pub logging_enabled: bool,
    #[serde(default = "default_ignored_apps")]
    pub ignored_apps: Vec<String>,
    #[serde(default = "default_true")]
    pub ignore_incognito_windows: bool,
    #[serde(default = "default_ocr_lang")]
    pub ocr_default_lang: String,
    #[serde(default = "default_ocr_active_langs")]
    pub ocr_active_langs: Vec<String>,
    #[serde(default = "default_ocr_hotkey")]
    pub ocr_hotkey: String,
    #[serde(default = "default_color_picker_hotkey")]
    pub color_picker_hotkey: String,
    #[serde(default = "default_color_picker_format")]
    pub color_picker_format: String,
    #[serde(default = "default_symbols_hotkey")]
    pub symbols_hotkey: String,
    #[serde(default = "default_expander_trigger")]
    pub expander_trigger: String,
    #[serde(default = "default_true")]
    pub persist_shelf: bool,
}

pub fn default_ignored_apps() -> Vec<String> {
    vec![
        "keepassxc".to_string(),
        "bitwarden".to_string(),
        "1password".to_string(),
        "enpass".to_string(),
        "gnome-keyring".to_string(),
    ]
}

fn default_ocr_lang() -> String {
    "eng".to_string()
}

fn default_ocr_active_langs() -> Vec<String> {
    vec!["eng".to_string()]
}

fn default_ocr_hotkey() -> String {
    "Ctrl+Alt+O".to_string()
}

fn default_color_picker_hotkey() -> String {
    "Ctrl+Alt+C".to_string()
}

fn default_color_picker_format() -> String {
    "hex".to_string()
}

fn default_symbols_hotkey() -> String {
    "Ctrl+Alt+E".to_string()
}

fn default_expander_trigger() -> String {
    "space".to_string()
}

fn default_true() -> bool {
    true
}

fn default_font_size() -> i32 {
    13
}

fn default_image_size() -> i32 {
    86
}

fn default_tray_action() -> String {
    "clipboard".to_string()
}

fn default_shake_sensitivity() -> String {
    "Medium".to_string()
}

fn default_shelf_layout() -> String {
    "Grid".to_string()
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            max_history_size: 100,
            auto_start: true,
            hotkey: "Ctrl+Alt+V".to_string(),
            theme: "Default Dark".to_string(),
            window_opacity: 0.94,
            window_width: 600,
            window_height: 680,
            center_window: true,
            shelf_enabled: true,
            shelf_hotkey: "Ctrl+Alt+M".to_string(),
            shelf_theme: "Default".to_string(),
            shelf_opacity: 0.92,
            paste_as_plain_text: false,
            shortcut_expander_enabled: true,
            shelf_shake_enabled: true,
            auto_paste: true,
            capture_images: true,
            clipboard_auto_hide: true,
            clipboard_font_size: 13,
            clipboard_image_size: 86,
            tray_primary_action: "clipboard".to_string(),
            shake_sensitivity: "Medium".to_string(),
            shelf_default_copy: false,
            shelf_auto_hide: true,
            shelf_auto_prune_missing: false,
            shelf_default_layout: "Grid".to_string(),
            shelf_default_color: 0,
            logging_enabled: true,
            ignored_apps: default_ignored_apps(),
            ignore_incognito_windows: true,
            ocr_default_lang: default_ocr_lang(),
            ocr_active_langs: default_ocr_active_langs(),
            ocr_hotkey: default_ocr_hotkey(),
            color_picker_hotkey: default_color_picker_hotkey(),
            color_picker_format: default_color_picker_format(),
            symbols_hotkey: default_symbols_hotkey(),
            expander_trigger: default_expander_trigger(),
            persist_shelf: true,
        }
    }
}

pub const AVAILABLE_THEMES: &[&str] = &[
    "Default Dark",
    "Clean Light",
    "Follow System",
    "Purple Dream",
    "Forest",
    "Sunset",
    "Ocean",
];

pub const AVAILABLE_SHELF_THEMES: &[&str] = &[
    "Default",
    "Clean Light",
    "Follow System",
    "Purple Dream",
    "Forest",
    "Sunset",
    "Ocean",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShelfItemKind {
    File,
    Folder,
    Image,
    Url,
    Text,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfItem {
    pub id: String,
    pub kind: ShelfItemKind,
    pub name: String,
    pub path: PathBuf,
    #[serde(default)]
    pub text_content: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedShelf {
    pub name: String,
    pub color_idx: usize,
    pub updated_at: i64,
    pub items: Vec<ShelfItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfOpMode {
    Copy,
    Move,
}

impl ShelfItem {
    pub fn from_path(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("Unknown")
            .to_string();

        let kind = if path.is_dir() {
            ShelfItemKind::Folder
        } else if is_image_extension(&name) {
            ShelfItemKind::Image
        } else {
            ShelfItemKind::File
        };

        Self {
            id: uuid::Uuid::new_v4().to_string(),
            kind,
            name,
            path,
            text_content: None,
        }
    }

    pub fn from_url(url: String) -> Self {
        let name = url::Url::parse(&url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_string()))
            .unwrap_or_else(|| {
                let mut s: String = url.chars().take(32).collect();
                if url.chars().count() > 32 {
                    s.push('…');
                }
                s
            });
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            kind: ShelfItemKind::Url,
            name,
            path: PathBuf::new(),
            text_content: Some(url),
        }
    }

    pub fn from_text(text: String) -> Self {
        let single_line: String = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let name = if single_line.chars().count() > 36 {
            let mut s: String = single_line.chars().take(36).collect();
            s.push('…');
            s
        } else if single_line.is_empty() {
            "Text Snippet".to_string()
        } else {
            single_line
        };
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            kind: ShelfItemKind::Text,
            name,
            path: PathBuf::new(),
            text_content: Some(text),
        }
    }
}

fn is_image_extension(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".bmp", ".webp", ".svg"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}
