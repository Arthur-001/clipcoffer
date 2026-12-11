# ClipCoffer Project Memory & Engineering Rules

These rules are mandatory for all work in this repository.

## 1. Always-on-Top for All Windows
- **Every ClipCoffer window** — regardless of active tab or dialog type (Main Clipboard Manager on History, Replacements, and Symbols tabs; Live Screen OCR overlay; OCR Text Extractor result & error windows; On-Screen Color Picker overlay & Color Picked popup; Preview & Edit text/image windows; Edit Shortcut Replacement dialog; Settings window; Drop Shelf Hub; Floating Drop Shelf Cards; Shelf Resize/Convert dialog; and any future windows) — **must always stay on top of other applications** (`_NET_WM_STATE_ABOVE`) and remain sticky across workspaces (`_NET_WM_DESKTOP = 0xFFFFFFFF`).
- On X11, set `_NET_WM_STATE_ABOVE`, `_NET_WM_DESKTOP = 0xFFFFFFFF`, and centered `WM_NORMAL_HINTS` before mapping (`prepare_x11_window_before_present`) and verify post-map via `ensure_all_windows_above_and_sticky` so windows map cleanly on top on Frame 1 without mid-animation stutter or double-flash.

## 2. Focus-Loss Auto-Hide / Auto-Close Behavior
- In the Clipboard Manager main window, **all tabs** (History, Replacements, and Symbols) must hide automatically when the window loses focus (when `clipboard_auto_hide` is enabled and no child modal/file dialog is suppressing auto-hide).
- **OCR windows** (Live Screen OCR overlay and OCR Text Extractor result window) and **Color Picker windows** (Color Picker overlay and Color Picked result popup) must close automatically when they lose focus (guarding against brief popover interactions such as the OCR language dropdown).

## 3. Mandatory Versioning on Code Changes
- Whenever making **any** change to the codebase — including bug fixes, features, additions, deletions, refactors, or packaging/CI changes (anything other than pure Markdown-only edits) — **always bump the application version accordingly** across all versioned files:
  - `Cargo.toml` (`[workspace.package] version`)
  - `Cargo.lock` (regenerated via `cargo check` / `cargo test`)
  - `docs/index.html` (version labels and release download URLs/commands)
  - `README.md` (version labels and release install commands)

## 4. Automatic Log Cleanup on Install / Upgrade
- When users install or upgrade to the latest version of ClipCoffer, existing diagnostic log files (`~/.local/share/clipcoffer/logs/clipcoffer.log*` and `.version`) **must be cleaned automatically**:
  - At package install/upgrade time in `packaging/deb/preinst` and the tarball `install.sh` in `.github/workflows/release.yml` (after stopping any running `clipcoffer` instances).
  - At application startup whenever the running version differs from `logs/.version` (`crates/app/src/logging.rs::clean_logs_if_version_changed`), covering AppImage, `.rpm`, and manual installs.

## 5. Verify GitHub Actions & Release Workflows
- Whenever releasing a new version or triggering any GitHub Action / GitHub workflow (e.g., `CI`, `Release`, `pages-build-deployment`), **always monitor the workflow run(s) until completion** (e.g., via `gh run watch` / `gh run view`) and **verify that all jobs succeed** (and for releases, verify the GitHub Release and expected artifacts are published). Do not treat pushing a commit or tag as complete until the triggered GitHub Actions have been verified as successful.
