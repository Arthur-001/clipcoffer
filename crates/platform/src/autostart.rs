use std::fs;
use std::path::PathBuf;

use clipcoffer_core::{APP_ID, APP_NAME};

fn autostart_file_path() -> PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
            PathBuf::from(home).join(".config")
        });
    base.join("autostart").join(format!("{APP_ID}.desktop"))
}

pub fn set_autostart(enabled: bool) -> anyhow::Result<()> {
    let path = autostart_file_path();
    if !enabled {
        if path.exists() {
            fs::remove_file(&path)?;
        }
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.to_str().map(str::to_string))
        .unwrap_or_else(|| "clipcoffer".to_string());

    let content = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={APP_NAME}\n\
         Comment=Fast Native Linux Clipboard Manager & Drag-Drop Shelf\n\
         Exec=\"{exe}\" --background\n\
         Icon={APP_ID}\n\
         Terminal=false\n\
         Categories=Utility;\n\
         X-GNOME-Autostart-enabled=true\n"
    );
    fs::write(&path, content)?;
    Ok(())
}
