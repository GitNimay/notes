# Notes — build brief

A tiny, always-on-top short-note app for Windows 11. Native Rust + GPUI 0.2.2. **Minimal, clean, professional, snappy.**
This is NOT a full notes app. When in doubt, leave it out.

Read first: `docs/research-gpui.md` (verified GPUI API with file:line — trust it over memory), `assets/wireframe.png`.
`docs/research-features.md` is background only; **this brief overrides it** (the owner cut scope).

## Scope (exactly this)

1. **Window**: small frameless window (default 400×420, min 260×180). Custom titlebar strip (36 px) with the same background as the note: no divider, one seamless surface.
   - Drag anywhere on the titlebar (`window_control_area(WindowControlArea::Drag)` — `start_window_move` is a no-op on Windows).
   - **Double-click titlebar → collapse** to just the titlebar strip; double-click again → expand back to previous height. Animate window height (≈160 ms ease-out cubic, manual Instant tween calling `window.resize` each frame). If resizing per frame jitters, fall back to a content fade + snap.
   - **Always on top** via `SetWindowPos(hwnd, HWND_TOPMOST, …, SWP_NOMOVE|SWP_NOSIZE|SWP_NOACTIVATE)` (WindowKind can't do it). HWND via fully-qualified `raw_window_handle::HasWindowHandle::window_handle(window)`. Toggleable in settings (HWND_NOTOPMOST when off).
   - App icon: `assets/icon.ico` embedded as resource ID 1 from our own `build.rs` (check it does not collide with gpui's default `windows-manifest` resource; if it does, disable that feature and embed manifest+icon ourselves).
2. **Multiple notes, minimal**: the "•••" in the wireframe titlebar = note dots. One small dot per note on the right of the titlebar, active one brighter; click to switch (100 ms crossfade). A tiny `+` appears on titlebar hover to add a note. Ctrl+N new, Ctrl+Tab / Ctrl+Shift+Tab cycle. Delete with Ctrl+W (or a small trash icon shown on hover) → note removed immediately + toast "Note deleted · Undo" for 5 s. Deleting the last note leaves one empty note. Dots are 7 px in 16 px-wide hit areas; icons are 16 px in 28 px hit areas. Cap visible dots at 7 (then show `n/m`).
3. **Editor** (custom multi-line element, pattern from `examples/input.rs` extended per research §4b):
   - Typing, IME, selection by mouse (click, drag, double-click word, triple-click line) and keyboard (shift+arrows, home/end, ctrl+arrows word jump, ctrl+A), copy/cut/paste (plain text), undo/redo (Ctrl+Z / Ctrl+Y, Ctrl+Shift+Z; coalesce consecutive typing), word wrap, vertical scroll keeping caret visible, blinking caret (500 ms, solid while typing), placeholder "Write something…" in dim color.
   - **Only formatting: bold.** Ctrl+B toggles bold on the selection (all bold → unbold, otherwise bold). With no selection, Ctrl+B toggles bold for the next typed text. Bold is stored as byte ranges; edits shift/merge ranges correctly. Copy/paste is plain text.
   - **Auto-continue lists** (toggle in settings, default on): Enter on a line starting with `- ` inserts a new line starting with `- `; on a line starting with `N. ` inserts `N+1. ` (keep leading indentation). Enter on an item that is only the marker removes the marker (ends the list) instead of adding a line. Shift+Enter is the same as Enter. No other markdown (apart from to-do checkboxes, below), no highlight, no colors per span.
4. **Settings page** — circle button at the titlebar's top-right (per wireframe) or Ctrl+, ; replaces the note area in-window with a 160 ms fade + 8 px slide; Esc or the button again closes. Contents, nothing more:
   - Font: dropdown button showing the current font in its own face plus a chevron. It opens a popover (`deferred(anchored(..))`, 120 ms fade + 4 px slide) listing each font in its own face with a check on the current one and hover rows; it closes on select, Esc or a click outside, and scrolls if taller than the window. Fonts: Segoe UI (default), Inter, JetBrains Mono, Arial, Calibri, Verdana, Georgia, Times New Roman, Cascadia Code, Consolas, Comic Sans MS, Candara. Only installed ones are listed, except the bundled Inter and JetBrains Mono (static Regular + Bold TTFs and OFL licenses in `assets/fonts/`, registered at startup with `add_fonts`). Unknown saved family falls back to "Segoe UI".
   - Font size: stepper 12–26, default 16
   - Note color: 11 theme swatches. Each theme defines bg, ink, dim, border, tint and `is_light`; the whole window and settings recolor live. Dark: OLED `#000000` (true black; dim `#6e685f`, border `#1f1f1f`, tint `#161616`, first swatch), Charcoal `#171717` (default), Midnight `#151a23`, Sienna `#2b1f1a`. Light: Paper `#f7f5f0`, Lemon `#fff1a8`, Mint `#d4f0c8`, Sky `#d3e7f8`, Blush `#f8d5df`, Lavender `#e4dbf7`, Peach `#ffdcbc`.
   - Text color: 6 swatches. Auto (default) = theme ink (warm white `#F2E8D8` on dark, `#2A2622` on light); then Amber, Sage, Sky, Rose, Lavender, each with a dark-background and a light-background variant (the one matching the current theme is shown).
   - Auto-continue lists: toggle (stays visible on every theme)
   - Always on top: toggle (default on)
   - Quit button (closing the window also quits) + small version text
5. **Persistence**: `%APPDATA%\Notes\notes.json` (use `dirs::config_dir()`). Store notes (text + bold ranges), active note, window x/y/w/h, collapsed + expanded height, settings (including theme). `store::VERSION` is 3 (v2 files get their theme index +1 because OLED was inserted first); loading a v1 file raises the window to at least 400×420 and changes the old default font size 14 to 16. Debounced autosave 400 ms after any change + save on quit/close. **Atomic write**: write `notes.json.tmp`, `sync_all`, rename over `notes.json`; keep previous as `notes.json.bak`. On load: corrupt → try `.bak` → else start fresh and rename the corrupt file to `notes.corrupt.json` (never silently overwrite). If saved position is off all displays, place top-right of primary display. Version field in JSON.

## Look & feel

- Colors come from the selected note theme (see Settings); default Charcoal is dark with warm white text. No divider between titlebar and body. The 1 px window border is derived from the theme (a blend of bg and ink). Windows 11 rounds the frameless window corners itself.
- Sizes: settings text 13 px, labels 12 px, toggles 38×22, swatches 26 px, comfortable 14–20 px spacing.
- Icons: tiny inline SVGs via an `AssetSource` (settings circle, plus, minus, trash, check, chevron) — keep stroke 1.5 px, 14 px.
- Motion: 80–180 ms, ease-out, no bounce. Do not animate typing, caret moves, bold toggles, scrolling, dragging, or first show.
- Startup must feel instant.

## Code quality

- Files (keep it this small): `main.rs` (bootstrap, keymap, window), `app.rs` (root view: titlebar, dots, settings, toast, collapse tween), `editor.rs` (gpui editor element + input handler), `doc.rs` (**pure logic, no gpui**: text + bold ranges, edit ops, Ctrl+B toggle, auto-list Enter, undo stack), `store.rs` (serde model, load/save atomic), `win.rs` (Win32 topmost + window placement), `theme.rs` (themes, text colors; `DEFAULT_THEME` = Charcoal), `app/settings.rs` (settings page and font dropdown), `build.rs`.
- Keybindings use `secondary-` (Ctrl on Windows), not `cmd-`.
- `cargo build` with **zero warnings**, `cargo clippy -- -D warnings` clean, `cargo fmt`.
- Unit tests in `doc.rs` and `store.rs` (`cargo test`): bold toggle/merge/shift on insert+delete, auto-list for `- ` and `3. `, empty-item ends list, toggle off, undo/redo, store roundtrip + corrupt-file fallback.
- Bundled fonts (OFL) are the only extra assets. No new deps beyond: gpui, serde, serde_json, dirs, windows 0.61 (`Win32_Foundation`, `Win32_UI_WindowsAndMessaging`), raw-window-handle (match gpui's version), embed-resource (build-dep). Ask before adding anything else.
- `ponytail:` comment on any deliberate shortcut with a known ceiling.

## Git

Private repo `origin` = github.com/GitNimay/notes, branch `main`. Commit + push after each milestone that **builds** (e.g. window+titlebar, editor, bold+lists, persistence, settings, polish). Clear messages. Never commit `target/`.

## Distribution (round 3)

- **Installer**: `installer/notes.iss` (Inno Setup 6, per-user by default, `PrivilegesRequiredOverridesAllowed=commandline`). `scripts/build-installer.ps1` builds release + `dist\Notes-Setup-<ver>.exe`. Uninstall keeps `%APPDATA%\Notes` unless the user opts to delete it.
- **Single instance**: mutex `Local\NotesApp-GitNimay` (also the installer's `AppMutex`); a second launch focuses the first window. Release builds use `windows_subsystem = "windows"` (no console).
- **CI** (`.github/workflows/ci.yml`, actions pinned by SHA): PRs run fmt (ubuntu) and clippy `-D warnings` + test (windows) in parallel. Every push to main also builds the LTO release + installer in parallel and, when all pass, publishes a GitHub Release tagged with the next patch after the latest `v*` tag (or the Cargo.toml version if higher), so merged work reaches the self-updater in minutes. For a minor/major bump run `scripts/release.ps1 X.Y.Z`; never tag by hand from an agent session.
- **Updater** (`src/update.rs`, `src/app/updates.rs`): deps `ureq` (native-tls, provider set explicitly) and `sha2` only; semver compare is hand-rolled. 5 s after launch and every hour it reads `releases/latest`, and if newer downloads `Notes-Setup-*.exe` + `SHA256SUMS.txt` to `%TEMP%\Notes-update`, verifies the hash, and shows a card ("Update ready", What's new, Restart to update / Later). Failures are silent (stderr only). Restart saves notes, releases the mutex, runs the installer with `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /SP- /CLOSEAPPLICATIONS`, and quits; the installer relaunches the app. Settings has "Check for updates" with a status. Debug builds skip checks unless `NOTES_UPDATE_TEST=1`; `NOTES_UPDATE_API` overrides the API URL for testing.
- Tests: `update.rs` covers version compare, SHA256SUMS parsing and release-note cleanup.

## To-do checkboxes (round 4)

- **Model**: a checkbox is literal text, optional indent + `[ ] ` (open) or `[x] ` (done) + item. No schema change; copy/paste is raw text. Ticking flips one byte, so nothing reflows and bold ranges stay put.
- **Ctrl+T** (touched lines, or the caret line): `- x`, `N. x` and plain lines become `[ ] x` (indent kept, empty lines skipped, existing boxes untouched); if every non-empty line is already a box they become `- ` again. One undo step (`Doc::convert_checkboxes`, applied back to front under a single snapshot). **Ctrl+Enter** ticks all touched boxes if any is open, else unticks all (one undo step); clicking a box toggles it without moving the caret. Enter on `[ ] a` / `[x] a` continues with `[ ] `; an empty `[ ] ` ends the list.
- **Rendering** (`editor.rs`): the 4-byte marker is shaped with a transparent run and a box is painted at its x (about 0.9 x font size, never wider than the marker). Done items use ink at 50% plus a self-painted 1.5 px strikethrough per visual row (`Layout::row_spans`). Left/Right/Backspace treat the marker as one unit; the pointer is a hand over boxes.
- **Animation** (only quads, an svg and run colors, so no reshaping; gpui caches shaped lines by font runs): tick = box scale 0.85 -> 1.06 -> 1.0 and fill over 180 ms, check mark clip-revealed left to right (140 ms, starts at 40 ms), strike grows over 160 ms, text dims over 180 ms. Untick = the reverse in 120 ms. Active animations live in `Editor::anims`; frames are requested only while one runs, and any non-toggle edit clears them.

## Tear-off note windows (round 5)

- **Model**: store v4 = `windows: Vec<WindowData { id, notes, active, geometry, appearance }>` + global `settings { auto_list, always_on_top }`. Each window holds up to 9 notes (`MAX_NOTES`; `+`/Ctrl+N dim and do nothing at 9) and its own theme, text color, font, size, geometry and collapsed state; its settings pane edits that window only. v1-v3 files migrate through `Legacy::into_store` (more than 9 notes spill into extra windows). Only the first window shows the update card.
- **State**: one `Entity<Hub>` (`hub.rs`) owns the store mirror, the window registry (`WindowHandle` + hwnd), the debounced save, the drag state and the updater status. Each `NotesApp` keeps its own `WindowData` and pushes a copy to the hub on every change (`publish`), so a save always writes every window. Closing any window (X, Alt+F4) or Quit flushes the hub and quits; closing by merge or by deleting the last note saves, then `remove_window`.
- **Drag** (`hub::run_drag`, one polling task at 8 ms using `GetCursorPos` + `GetAsyncKeyState(VK_LBUTTON)`, alive only while the button is held): press on a dot, 5 px threshold, then a ghost chip follows the cursor inside the source window (dot at 30%). When the cursor leaves the source rect the note is removed and a new window is created hidden, then shown with `SetWindowPos(SWP_NOACTIVATE | SWP_SHOWWINDOW)` at the source's outer size, cursor over its titlebar; every tick moves it with a move-only `SetWindowPos`. A one-note window just moves itself. The drop target is the topmost other window under the cursor with fewer than 9 notes (border glow); releasing there moves the note in as the new active note, fades the dragged window (120 ms), saves, and removes it.
- **Animations** (all functions of elapsed time, `request_animation_frame` only while one runs): dot press 7 -> 10 px 80 ms; ghost chip fade-in 100 ms; source slot collapse 120 ms; spawn fade + 6 px slide 160 ms; drop-target glow 100 ms in/out (inner tint + 2 px accent border); merge: dragged content fades 120 ms while the new dot pops 0 -> 10 -> 7 px over 160 ms.
- **Pitfalls found**: a window created with `show: false` has no usable size, so its outer rect is set when shown; torn-off windows are created at logical coordinates on the cursor's display; PowerShell test drivers must call `SetProcessDPIAware` or coordinates are virtualized.
