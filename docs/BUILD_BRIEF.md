# Notes — build brief

A tiny, always-on-top short-note app for Windows 11. Native Rust + GPUI 0.2.2. **Minimal, clean, professional, snappy.**
This is NOT a full notes app. When in doubt, leave it out.

Read first: `docs/research-gpui.md` (verified GPUI API with file:line — trust it over memory), `assets/wireframe.png`.
`docs/research-features.md` is background only; **this brief overrides it** (the owner cut scope).

## Scope (exactly this)

1. **Window**: small frameless window (default 320×300, min 220×140). Custom titlebar strip (~30 px).
   - Drag anywhere on the titlebar (`window_control_area(WindowControlArea::Drag)` — `start_window_move` is a no-op on Windows).
   - **Double-click titlebar → collapse** to just the titlebar strip; double-click again → expand back to previous height. Animate window height (≈160 ms ease-out cubic, manual Instant tween calling `window.resize` each frame). If resizing per frame jitters, fall back to a content fade + snap.
   - **Always on top** via `SetWindowPos(hwnd, HWND_TOPMOST, …, SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE)` (WindowKind can't do it). HWND via fully-qualified `raw_window_handle::HasWindowHandle::window_handle(window)`. Toggleable in settings (HWND_NOTOPMOST when off).
   - App icon: `assets/icon.ico` embedded as resource ID 1 from our own `build.rs` (check it does not collide with gpui's default `windows-manifest` resource; if it does, disable that feature and embed manifest+icon ourselves).
2. **Multiple notes, minimal**: the "•••" in the wireframe titlebar = note dots. One small dot per note on the right of the titlebar, active one brighter; click to switch (100 ms crossfade). A tiny `+` appears on titlebar hover to add a note. Ctrl+N new, Ctrl+Tab / Ctrl+Shift+Tab cycle. Delete with Ctrl+W (or a small trash icon shown on hover) → note removed immediately + toast "Note deleted · Undo" for 5 s. Deleting the last note leaves one empty note. Cap visible dots at 7 (then show `n/m`).
3. **Editor** (custom multi-line element, pattern from `examples/input.rs` extended per research §4b):
   - Typing, IME, selection by mouse (click, drag, double-click word, triple-click line) and keyboard (shift+arrows, home/end, ctrl+arrows word jump, ctrl+A), copy/cut/paste (plain text), undo/redo (Ctrl+Z / Ctrl+Y, Ctrl+Shift+Z; coalesce consecutive typing), word wrap, vertical scroll keeping caret visible, blinking caret (500 ms, solid while typing), placeholder "Write something…" in dim color.
   - **Only formatting: bold.** Ctrl+B toggles bold on the selection (all bold → unbold, otherwise bold). With no selection, Ctrl+B toggles bold for the next typed text. Bold is stored as byte ranges; edits shift/merge ranges correctly. Copy/paste is plain text.
   - **Auto-continue lists** (toggle in settings, default on): Enter on a line starting with `- ` inserts a new line starting with `- `; on a line starting with `N. ` inserts `N+1. ` (keep leading indentation). Enter on an item that is only the marker removes the marker (ends the list) instead of adding a line. No other markdown, no checkboxes, no highlight, no colors per span.
4. **Settings page** — circle button at the titlebar's top-right (per wireframe) or Ctrl+, ; replaces the note area in-window with a 160 ms fade + 8 px slide; Esc or the button again closes. Contents, nothing more:
   - Font: Segoe UI (default), Candara, Georgia, Cascadia Mono, Consolas (whole note; fall back to "Segoe UI" if a family isn't found)
   - Font size: stepper 11–22, default 14
   - Text color: 6 swatches — Warm white `#F2E8D8` (default), Amber `#E3B865`, Sage `#A8C79A`, Sky `#8FB8DE`, Rose `#E09A9A`, Lavender `#B9A6E0`
   - Auto-continue lists: toggle
   - Always on top: toggle (default on)
   - Quit button (closing the window also quits) + small version text
5. **Persistence**: `%APPDATA%\Notes\notes.json` (use `dirs::config_dir()`). Store notes (text + bold ranges), active note, window x/y/w/h, collapsed + expanded height, settings. Debounced autosave 400 ms after any change + save on quit/close. **Atomic write**: write `notes.json.tmp`, `sync_all`, rename over `notes.json`; keep previous as `notes.json.bak`. On load: corrupt → try `.bak` → else start fresh and rename the corrupt file to `notes.corrupt.json` (never silently overwrite). If saved position is off all displays, place top-right of primary display. Version field in JSON.

## Look & feel

- Dark: body `#171717`, titlebar `#1D1D1D`, 1 px border `#2A2A2A`, dim text `#7A746B`, accents from the text-color palette. Text default warm white `#F2E8D8`. Rounded corners only if verified working on Windows; otherwise square + border.
- Icons: tiny inline SVGs via an `AssetSource` (settings circle, plus, trash, check) — keep stroke 1.5 px, 14 px.
- Motion: 80–180 ms, ease-out, no bounce. Do not animate typing, caret moves, bold toggles, scrolling, dragging, or first show.
- Startup must feel instant.

## Code quality

- Files (keep it this small): `main.rs` (bootstrap, keymap, window), `app.rs` (root view: titlebar, dots, settings, toast, collapse tween), `editor.rs` (gpui editor element + input handler), `doc.rs` (**pure logic, no gpui**: text + bold ranges, edit ops, Ctrl+B toggle, auto-list Enter, undo stack), `store.rs` (serde model, load/save atomic), `win.rs` (Win32 topmost), `build.rs`.
- Keybindings use `secondary-` (Ctrl on Windows), not `cmd-`.
- `cargo build` with **zero warnings**, `cargo clippy -- -D warnings` clean, `cargo fmt`.
- Unit tests in `doc.rs` and `store.rs` (`cargo test`): bold toggle/merge/shift on insert+delete, auto-list for `- ` and `3. `, empty-item ends list, toggle off, undo/redo, store roundtrip + corrupt-file fallback.
- No new deps beyond: gpui, serde, serde_json, dirs, windows 0.61 (`Win32_Foundation`, `Win32_UI_WindowsAndMessaging`), raw-window-handle (match gpui's version), embed-resource (build-dep). Ask before adding anything else.
- `ponytail:` comment on any deliberate shortcut with a known ceiling.

## Git

Private repo `origin` = github.com/GitNimay/notes, branch `main`. Commit + push after each milestone that **builds** (e.g. window+titlebar, editor, bold+lists, persistence, settings, polish). Clear messages. Never commit `target/`.
