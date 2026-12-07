# ClipCoffer

A fast, native, low-RAM Linux clipboard manager and floating **Drag-and-Drop Shelf** built in **Rust + GTK4 + libadwaita**.

## Features
- **Instant, Low-RAM Native Architecture:** Single resident GTK4/libadwaita process (~20–30 MB RAM, <5ms popup) with built-in D-Bus single-instance enforcement.
- **Event-Driven Clipboard Monitoring (Zero Polling):** Uses `XFixes` selection notifications on X11 and `wl-paste --watch` on Wayland for instant capture of text, HTML, and PNG images.
- **Pin & Drag-to-Reorder:** Pin favorite clips to the top and reorder them with native GTK4 drag-and-drop, or drag clips directly out into other applications.
- **Text Replacements & Encrypted Secrets:** Create text shortcuts (`shgmail` → email) and mark sensitive entries as **Secret** (masked in UI, encrypted at rest with AES-256-GCM using a master key stored in the **Ubuntu/GNOME Keyring** via Freedesktop Secret Service).
- **Encrypted Backups & Legacy Migration:** PBKDF2-HMAC-SHA256 + AES-256-GCM backup export/import (100% compatible with legacy backups) plus one-click migration from `~/.local/share/com.myclipboard.app`.
- **Floating Drag-Drop Shelf (`Ctrl+Alt+M`):** Native GTK4 file dropzone — drag files, folders, or images in and back out to any Linux app, or batch Copy/Move (`Shift`) to a target folder.
- **X11 + Wayland Ready:** Native X11 global hotkeys & `XTest` auto-paste, Wayland XDG `GlobalShortcuts` portal + D-Bus CLI flags (`clipcoffer --toggle`, `clipcoffer --toggle-shelf`) and `wtype`/`ydotool` fallback.

## Building on Ubuntu / Debian

### Prerequisites
```bash
sudo apt update && sudo apt install -y libgtk-4-dev libadwaita-1-dev pkg-config xclip wl-clipboard
```

### Run & Test
```bash
cargo test --workspace
cargo run --release
```

### Build `.deb` Package
```bash
cargo install cargo-deb
cargo deb -p clipcoffer
```
