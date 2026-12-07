use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const APP_ID: &str = "io.github.clipcoffer.ClipCoffer";
pub const APP_NAME: &str = "ClipCoffer";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClipboardItemType {
    Text,
    Image,
}

impl ClipboardItemType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Image => "image",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "image" => Self::Image,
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
            shelf_theme: "Default Dark".to_string(),
            shelf_opacity: 0.92,
        }
    }
}

pub const AVAILABLE_THEMES: &[&str] = &[
    "Default Dark",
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfItem {
    pub id: String,
    pub kind: ShelfItemKind,
    pub name: String,
    pub path: PathBuf,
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
        }
    }
}

fn is_image_extension(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".bmp", ".webp", ".svg"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}
