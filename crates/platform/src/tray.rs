use ksni::menu::{MenuItem, StandardItem};
use ksni::{Icon, ToolTip, Tray, TrayService};
use tokio::sync::mpsc;

use clipcoffer_core::{APP_ID, APP_NAME};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ActivatePrimary,
    ToggleMain,
    ToggleShelf,
    ToggleSymbols,
    LiveOcr,
    PickColor,
    OpenSettings,
    Restart,
    Quit,
}

struct ClipCofferTray {
    tx: mpsc::UnboundedSender<TrayAction>,
    icon_pixmap: Vec<Icon>,
}

impl Tray for ClipCofferTray {
    fn id(&self) -> String {
        APP_ID.to_string()
    }

    fn title(&self) -> String {
        APP_NAME.to_string()
    }

    fn icon_name(&self) -> String {
        if self.icon_pixmap.is_empty() {
            "edit-paste-symbolic".to_string()
        } else {
            String::new()
        }
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icon_pixmap.clone()
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip {
            title: APP_NAME.to_string(),
            description: "Fast Native Clipboard Manager & Drag-Drop Shelf".to_string(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(TrayAction::ActivatePrimary);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            MenuItem::Standard(StandardItem {
                label: "Show / Hide Clipboard".into(),
                icon_name: "edit-paste-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(TrayAction::ToggleMain);
                }),
                ..Default::default()
            }),
            MenuItem::Standard(StandardItem {
                label: "Toggle Drag-Drop Shelf".into(),
                icon_name: "folder-drag-accept-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(TrayAction::ToggleShelf);
                }),
                ..Default::default()
            }),
            MenuItem::Standard(StandardItem {
                label: "Emoji & Math Symbols".into(),
                icon_name: "face-smile-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(TrayAction::ToggleSymbols);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: "Live Screen OCR (Extract Text)".into(),
                icon_name: "edit-find-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(TrayAction::LiveOcr);
                }),
                ..Default::default()
            }),
            MenuItem::Standard(StandardItem {
                label: "Pick Screen Color (HEX / RGB)".into(),
                icon_name: "color-select-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(TrayAction::PickColor);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: "Settings…".into(),
                icon_name: "preferences-system-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(TrayAction::OpenSettings);
                }),
                ..Default::default()
            }),
            MenuItem::Separator,
            MenuItem::Standard(StandardItem {
                label: "Restart ClipCoffer".into(),
                icon_name: "view-refresh-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(TrayAction::Restart);
                }),
                ..Default::default()
            }),
            MenuItem::Standard(StandardItem {
                label: "Quit ClipCoffer".into(),
                icon_name: "application-exit-symbolic".into(),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(TrayAction::Quit);
                }),
                ..Default::default()
            }),
        ]
    }
}

/// Converts a PNG image into a 32x32 ARGB32 `ksni::Icon` for the Linux StatusNotifier tray.
pub fn png_to_tray_icon(png_bytes: &[u8]) -> Option<Icon> {
    let img = image::load_from_memory(png_bytes).ok()?;
    let resized = img
        .resize_exact(32, 32, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let mut argb = Vec::with_capacity(32 * 32 * 4);
    for px in resized.pixels() {
        // StatusNotifierItem expects network byte order ARGB32
        argb.push(px[3]);
        argb.push(px[0]);
        argb.push(px[1]);
        argb.push(px[2]);
    }
    Some(Icon {
        width: 32,
        height: 32,
        data: argb,
    })
}

pub fn spawn_tray(icon_png: Option<&[u8]>) -> mpsc::UnboundedReceiver<TrayAction> {
    let (tx, rx) = mpsc::unbounded_channel();
    let icon_pixmap = icon_png
        .and_then(png_to_tray_icon)
        .into_iter()
        .collect::<Vec<_>>();

    let service = TrayService::new(ClipCofferTray { tx, icon_pixmap });
    service.spawn();
    rx
}
