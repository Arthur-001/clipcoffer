# ClipCoffer

**A fast, native, low-RAM Linux clipboard manager, encrypted password/secret vault, text expander, live screen OCR, and color picker — built in Rust + GTK4 + libadwaita.**

🌐 **Website:** [https://arthur-001.github.io/clipcoffer/](https://arthur-001.github.io/clipcoffer/)  
📦 **Releases:** [Download v1.0.11 for Linux (x86_64 & ARM64)](https://github.com/Arthur-001/clipcoffer/releases/latest)

---

## Features

- **Clipboard Manager (Zero-Polling, Event-Driven):**
  - Uses `XFixes` selection notifications on X11 and `wl-paste --watch` on Wayland for instant capture of text, HTML, links, colors, files, and PNG images.
  - Fuzzy search, content-type filtering, pin & native GTK4 drag-to-reorder, direct drag-and-drop out into other applications, syntax-highlighted preview dialog, and one-click text transforms (Uppercase, Title Case, Trim Whitespace, Pretty JSON, Strip HTML).
- **Encrypted Password & Secret Manager:**
  - Mark sensitive clipboard entries or snippets as **Secret** — masked in the UI and encrypted at rest with **AES-256-GCM** using a master key stored in your **GNOME Keyring / Freedesktop Secret Service**.
  - PBKDF2-HMAC-SHA256 + AES-256-GCM encrypted backup export/import, plus one-click legacy migration from `~/.local/share/com.myclipboard.app`.
- **Text Replacements & Expander:**
  - Create global text shortcuts (e.g. `shgmail` → email) with dynamic template placeholders (`{clipboard}`, `{date:%Y-%m-%d}`, `{cursor}`) and automatic X11/Wayland pasting.
- **Live On-Screen OCR:**
  - Select any region of your screen to extract text using `tesseract`, with support for 18+ languages (including RTL scripts like Persian & Arabic), automatic system `tessdata` detection, and one-click `tessdata_fast` model downloads.
- **Live On-Screen Color Picker:**
  - Fullscreen eyedropper with a magnified pixel loupe supporting `HEX`, `RGB`, and `HSL` formats, copying directly to your clipboard and history.
- **Floating Drag-and-Drop Shelf (`Ctrl+Alt+M`):**
  - Native GTK4 file dropzone — drag files, folders, or images in and back out to any Linux app, batch Copy/Move (`Shift`), compress to `.zip` or `.tar.gz`, or resize/convert images.
- **Symbols & Emoji Picker:**
  - Searchable math symbols, special characters, and emojis with recent-usage tracking.
- **Single-Instance & Desktop Integration:**
  - Single resident GTK4/libadwaita process (~20–30 MB RAM, <5ms popup) with D-Bus single-instance enforcement (`io.github.clipcoffer.ClipCoffer`) — launching ClipCoffer again toggles the existing window without duplicating processes or corrupting the database.
  - Native system tray indicator, X11 global hotkeys + `XTest` auto-paste, and Wayland XDG `GlobalShortcuts` portal + CLI flags (`clipcoffer --toggle`, `clipcoffer --toggle-shelf`, `clipcoffer --ocr-screen`, `clipcoffer --pick-color`, `clipcoffer --symbols`).

---

## Installation

Download the package for your Linux distribution and architecture from the [Releases page](https://github.com/Arthur-001/clipcoffer/releases/latest):

### Ubuntu / Debian / Linux Mint / Pop!_OS (`.deb`)
Installs `/usr/bin/clipcoffer`, desktop entry (appears in your application menu), and hicolor icons:

```bash
# For x86_64 (64-bit Intel/AMD)
sudo apt install ./clipcoffer_1.0.11-1_amd64.deb

# For ARM64 (aarch64)
sudo apt install ./clipcoffer_1.0.11-1_arm64.deb
```

### Fedora / RHEL / openSUSE (`.rpm`)
```bash
# For x86_64
sudo dnf install ./clipcoffer-1.0.11-1.x86_64.rpm

# For ARM64 (aarch64)
sudo dnf install ./clipcoffer-1.0.11-1.aarch64.rpm
```

### Generic Linux / Arch Linux (`.AppImage` or `.tar.gz`)
- **AppImage (`x86_64` / `aarch64`):** `chmod +x ClipCoffer-1.0.11-*.AppImage && ./ClipCoffer-1.0.11-*.AppImage`
- **Tarball (`x86_64` / `aarch64`):** Extract and run `./install.sh` or copy `clipcoffer` to `/usr/local/bin/`.

### Optional Runtime Tools
- **OCR:** `sudo apt install tesseract-ocr tesseract-ocr-eng` (or your distro's `tesseract` package)
- **Wayland Clipboard & Auto-Paste:** `wl-clipboard`, `wtype` (or `ydotool`)
- **X11 Clipboard:** `xclip`

---

## Building from Source

### Prerequisites (Ubuntu / Debian)
```bash
sudo apt update && sudo apt install -y libgtk-4-dev libadwaita-1-dev libdbus-1-dev pkg-config xclip wl-clipboard
```

### Test & Run
```bash
cargo test --workspace
cargo run --release
```

### Build `.deb` Package
```bash
cargo install cargo-deb
cargo deb -p clipcoffer
```

---

## License

MIT License — see [LICENSE](LICENSE) for details.
