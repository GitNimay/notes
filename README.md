# Notes

A tiny, always-on-top note window for Windows 11. Jot something down, keep it in the corner of your screen, get on with your day.

## Features

- Small frameless window that stays on top of other windows (can be turned off)
- Double-click the titlebar to collapse it to a thin strip, and again to expand
- Several notes, shown as dots in the titlebar
- Bold text (Ctrl+B) and auto-continuing lists (`- ` and `1. `)
- To-do checkboxes: select your list and press Ctrl+T; tick items off with a click or Ctrl+Enter
- Eleven note colors (including a true-black OLED theme), including light and sticky-note colors, and a choice of text colors
- Twelve fonts (Inter and JetBrains Mono are built in) and adjustable font size
- Notes are saved automatically and restored with the window position and size
- Updates itself: a small "Update ready" card appears when a new version is available

## Download

Get the latest installer from the [Releases page](https://github.com/GitNimay/notes/releases/latest):

- `Notes-Setup-X.Y.Z.exe`: the installer (recommended)
- `Notes-X.Y.Z-portable.zip`: just the program, no install (portable copies do not update themselves cleanly; use the installer for that)

## Install

1. Download and run `Notes-Setup-X.Y.Z.exe`. No administrator rights are needed; you can pick the install folder.
2. Windows may show **"Windows protected your PC"** because the installer is not code-signed yet. Click **More info**, then **Run anyway**.
3. Optionally choose a desktop shortcut and "Launch Notes when Windows starts".

To uninstall, use Windows Settings > Apps. Your notes are kept unless you choose to delete them.

## Shortcuts

| Shortcut | Action |
|---|---|
| Ctrl+N | New note |
| Ctrl+W | Delete note (with Undo) |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous note |
| Ctrl+, | Settings |
| Esc | Close settings or font list |
| Enter / Shift+Enter | New line (continues `-`, `1.` and `[ ]` lists) |
| Ctrl+T | Turn the selected lines (or the current line) into to-do checkboxes; again to turn them back into a `-` list |
| Ctrl+Enter | Tick / untick the checkbox lines in the selection; clicking a box does the same |
| Ctrl+B | Bold |
| Ctrl+Z / Ctrl+Y | Undo / redo |
| Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V | Select all, copy, cut, paste |
| Ctrl+Left / Right | Move by word |

## Where your notes are stored

`%APPDATA%\Notes\notes.json` (a backup of the previous save is `notes.json.bak`). Copy that folder to move your notes to another PC.

## Building from source

Needs Rust (stable), the MSVC build tools and the Windows SDK.

```powershell
cargo run                      # debug build
cargo build --release          # target\release\notes.exe
scripts\build-installer.ps1    # dist\Notes-Setup-X.Y.Z.exe (needs Inno Setup 6)
```

## Releasing (for the owner)

```powershell
scripts\release.ps1 0.3.0
```

This bumps `Cargo.toml` and `Cargo.lock`, commits "Release v0.3.0", tags `v0.3.0` and pushes both. The tag starts the `release` workflow, which builds the installer and portable zip, writes `SHA256SUMS.txt` and publishes the GitHub Release. Installed copies pick it up within about six hours (or via Settings > Check for updates).
