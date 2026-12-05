# GPUI 0.2.2 research: Windows sticky-notes app

Source root (all `file:line` refs are relative to it):
`C:\Users\Bhakti Kulkarni\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\gpui-0.2.2`

Refs are read from source. Items marked **UNVERIFIED** were not compiled or run here; they are inferred from source or Win32 knowledge. Snippets labelled *synthesis* are mine, built only from signatures that were checked.

---

## 0. Crate facts

- Edition 2024, `gpui` 0.2.2. Windows backend: Win32 windowing (`src/platform/windows/`), DirectX 11 + DirectComposition rendering, DirectWrite text.
- gpui's `windows` dep: **`windows = "0.61"`** (`Cargo.toml:667-717`). Also `raw-window-handle = "0.6"` (`Cargo.toml:326`).
- gpui already enables `Win32_UI_WindowsAndMessaging`. That feature chains to `Win32_Foundation` (`windows-0.61.3/Cargo.toml:728` → `:702` `Win32_UI = ["Win32"]` → `:397` `Win32 = ["Win32_Foundation"]`).
- Your app's `Cargo.toml`:
```toml
windows = { version = "0.61", features = ["Win32_Foundation", "Win32_UI_WindowsAndMessaging"] }
raw-window-handle = "0.6"
```
Use the same `windows` major version as gpui, or the `HWND` type will not match.

---

## 1. App bootstrap and window options

```rust
use gpui::*;  // or explicit imports
Application::new()                       // src/app.rs:132
    .with_assets(MyAssets {})            // src/app.rs:155  (optional)
    .run(|cx: &mut App| {                // src/app.rs:174  run<F: FnOnce(&mut App)>
        let bounds = Bounds::centered(None, size(px(300.), px(240.)), cx);
        let handle = cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |_window, cx| cx.new(|_cx| Note::default()),
        ).unwrap();                      // returns anyhow::Result<WindowHandle<V>>  src/app.rs:943
        cx.activate(true);               // src/app.rs:979
    });
```
`open_window` signature (`src/app.rs:943-947`):
`pub fn open_window<V: 'static + Render>(&mut self, options: WindowOptions, build_root_view: impl FnOnce(&mut Window, &mut App) -> Entity<V>) -> anyhow::Result<WindowHandle<V>>`

### WindowOptions (`src/platform.rs:1089-1135`, defaults `:1221-1240`)

All 14 fields, and what each does on Windows:

| field | type / default | Windows effect (source) |
|---|---|---|
| `window_bounds` | `Option<WindowBounds>`, `None` = inherit | Placed via `SetWindowPlacement` (`windows/window.rs:464-472`). Restores size/pos. |
| `titlebar` | `Option<TitlebarOptions>`, default `Some{appears_transparent:false}` | `appears_transparent` = `hide_title_bar` (`windows/window.rs:380-384`). `true` = no OS caption, custom frame. |
| `focus` | `bool`, `true` | |
| `show` | `bool`, `true` | `false` stores placement and hides (`windows/window.rs:~470`). |
| `kind` | `WindowKind`, `Normal` | See section 3. Big effect. |
| `is_movable` | `bool`, `true` | `false` makes `WM_NCHITTEST` return None, so the drag area is dead (`events.rs:856-860`). |
| `is_resizable` | `bool`, `true` | Adds `WS_THICKFRAME \| WS_MAXIMIZEBOX` (`windows/window.rs:397-401`). Non-PopUp only. |
| `is_minimizable` | `bool`, `true` | Adds `WS_MINIMIZEBOX` (`windows/window.rs:403-405`). Non-PopUp only. |
| `display_id` | `Option<DisplayId>`, `None` = primary | |
| `window_background` | `WindowBackgroundAppearance`, `Opaque` | Applied at creation (`src/window.rs:997-998`). See below. |
| `app_id` | `Option<String>`, `None` | **No-op on Windows** (trait default `src/platform.rs:541`, not overridden). |
| `window_min_size` | `Option<Size<Pixels>>`, `None` | Enforced in `WM_GETMINMAXINFO` (`events.rs:46`, `:156`). |
| `window_decorations` | `Option<WindowDecorations>`, `None` = Server | **Wayland only** per doc (`src/platform.rs:1129-1131`). No-op on Windows. |
| `tabbing_identifier` | `Option<String>` | macOS only. |

Other types:
```rust
pub enum WindowBounds { Windowed(Bounds<Pixels>), Maximized(Bounds<Pixels>), Fullscreen(Bounds<Pixels>) }  // src/platform.rs:1188
impl WindowBounds { pub fn centered(size: Size<Pixels>, cx: &App) -> Self }                                 // src/platform.rs:1216
pub struct TitlebarOptions { pub title: Option<SharedString>, pub appears_transparent: bool,
                             pub traffic_light_position: Option<Point<Pixels>> }                           // src/platform.rs:1248
pub enum WindowBackgroundAppearance { Opaque /*default*/, Transparent, Blurred }                           // src/platform.rs:1310
pub enum WindowDecorations { Server /*default*/, Client }                                                  // src/platform.rs:377
```

### Frameless, min-sized, transparent window

```rust
WindowOptions {
    window_bounds: Some(WindowBounds::Windowed(bounds)),
    titlebar: Some(TitlebarOptions { appears_transparent: true, ..Default::default() }),
    window_background: WindowBackgroundAppearance::Transparent,
    window_min_size: Some(size(px(160.), px(100.))),
    kind: WindowKind::Normal,            // see section 3 before changing this
    ..Default::default()
}
```

- Background mapping on Windows (`windows/window.rs:758-775`): `Opaque` calls `SetWindowCompositionAttribute` accent 0, `Transparent` uses accent 2 (`TRANSPARENTGRADIENT`), `Blurred` uses accent 4 (acrylic).
- The swapchain is DirectComposition with **premultiplied** alpha (`directx_renderer.rs:1041`), so transparent pixels can show the desktop. **UNVERIFIED visually.**
- `GPUI_DISABLE_DIRECT_COMPOSITION=1|true` disables composition (`windows/platform.rs:138`; const at `directx_renderer.rs:29`). That path uses `DXGI_ALPHA_MODE_IGNORE` (`directx_renderer.rs:1069`), so transparency is lost. Don't set it.

### Rounded corners

- gpui sets **no DWM corner preference**. Nothing in the crate uses `DWMWA_*` or `DwmSetWindowAttribute`.
- Draw the corners yourself: root `div().rounded(px(12.))` on a `Transparent` window. **UNVERIFIED** whether DWM still adds a shadow or rounding to a frameless composition window.

### examples/window_shadow.rs: do NOT copy for Windows

It uses `window_decorations: Some(Client)`, `window.set_client_inset`, `window.start_window_move()` and `start_window_resize()`. On Windows:
- `window.window_decorations()` returns `Decorations::Server` (trait default `src/platform.rs:538-540`, not overridden), so the `Client` branch never runs.
- `start_window_move` / `start_window_resize` / `set_client_inset` / `show_window_menu` are no-ops (defaults `src/platform.rs:536-537`, `:548`, `:535`).
- Net result on Windows: a plain square window, no drag, no inset.

---

## 2. Window control from a view

| need | API (signature, file:line) | Windows behaviour |
|---|---|---|
| Drag by titlebar | `window.start_window_move()` `src/window.rs:1753` | **NO-OP.** Use `WindowControlArea::Drag` instead (below). |
| Resize to size | `window.resize(size: Size<Pixels>)` `src/window.rs:1693` | `SetWindowPos(SWP_NOMOVE)` async (`windows/window.rs:539-560`). Keeps top-left. |
| Current bounds | `window.bounds() -> Bounds<Pixels>` `src/window.rs:1688` (global, logical px) | |
| Bounds + state | `window.window_bounds() -> WindowBounds` `:1466`, `window.is_maximized() -> bool` `:1450` | |
| Minimize | `window.minimize_window()` `src/window.rs:4117` | `ShowWindowAsync(SW_MINIMIZE)` (`windows/window.rs:778`). |
| Close this window | `window.remove_window()` `src/window.rs:1375` | |
| Quit app | `cx.quit()` `src/app.rs:749` | `PostQuitMessage` (`windows/platform.rs:324-328`). |
| Veto close | `window.on_window_should_close(cx, \|w, cx\| -> bool)` `src/window.rs:4329` | `WM_CLOSE` handler; return `false` to block (`events.rs:256-261`). Covers the close button and Alt+F4. |
| Observe move/resize | `cx.observe_window_bounds(window, \|this, window, cx\| ...)` `src/app/context.rs:429` (`.detach()` it) | Fires from `on_resize`/`on_moved` (`src/window.rs:1072`, `:1080`) via `bounds_changed` (`:1675`). Each `WM_MOVE` during drag fires it, so **debounce**. |
| Observe activation | `cx.observe_window_activation` `src/app/context.rs:447` | |
| Window title | `window.set_window_title(&str)` `src/window.rs:1779` | |

### Custom titlebar: drag

```rust
div()
    .window_control_area(WindowControlArea::Drag)   // src/elements/div.rs:1004 (InteractiveElement)
    .h(px(28.))
    .child("title")
```
Mechanism:
- Each frame the window records `(area, hitbox)` (`src/window.rs:3326`).
- `WM_NCHITTEST` asks the callback (`src/window.rs:1133-1145`), which returns the hovered `Drag` area.
- `events.rs:874` maps `Drag` to `HTCAPTION`, and the OS does the move loop.
- Use it with `appears_transparent: true`. Drag still works with `is_movable: true` (default).

### Double-click detection on a custom titlebar

- `MouseDownEvent.click_count: usize` (`src/interactive.rs:104`). `MouseUpEvent.click_count` is at `:131`.
- `ClickEvent::click_count(&self) -> usize` (`src/interactive.rs:256`) reads it from the mouse up. `ClickEvent` enum at `:164`.
- No `on_double_click` helper exists. Use `on_click` (`src/elements/div.rs:1117`, fluent) or `on_mouse_down(MouseButton::Left, ...)` (`div.rs:696`):
```rust
.on_click(cx.listener(|this, e: &ClickEvent, window, cx| {
    if e.click_count() == 2 { this.toggle_collapse(window, cx); }
}))
```
- **Windows gotcha:** `WM_NCLBUTTONDBLCLK` goes through the same handler as mouse down (`events.rs:63-65`). The source comment says that if no element handles it, Windows maximizes the window.
- Fix: in an `on_mouse_down` where `e.click_count == 2`, call `cx.stop_propagation()` (`src/app.rs:1712`). `handle_nc_mouse_down_msg` (`events.rs:949-990`) then returns `Some(0)` and skips `DefWindowProc`. The first press still drags, and the second press does your action without maximizing.

---

## 3. Always-on-top on Windows

### What WindowKind does on Windows (`src/platform/windows/window.rs:394-411`)

```rust
let (mut dwexstyle, dwstyle) = if params.kind == WindowKind::PopUp {
    (WS_EX_TOOLWINDOW, WINDOW_STYLE(0x0))
} else {
    let mut dwstyle = WS_SYSMENU;
    if params.is_resizable { dwstyle |= WS_THICKFRAME | WS_MAXIMIZEBOX; }
    if params.is_minimizable { dwstyle |= WS_MINIMIZEBOX; }
    (WS_EX_APPWINDOW, dwstyle)
};
if !disable_direct_composition { dwexstyle |= WS_EX_NOREDIRECTIONBITMAP; }
```

- `WindowKind` enum: `Normal`, `PopUp` ("appears above all other windows... use sparingly"), `Floating` ("appears on top of its parent window") (`src/platform.rs:1262-1272`).
- **PopUp on Windows:** `WS_EX_TOOLWINDOW` (no taskbar button, not in Alt+Tab), style 0 (no caption, sysmenu, thickframe, min/max). So it is not edge-resizable and has no min box. **It is NOT topmost.** Nothing in gpui ever passes `HWND_TOPMOST`. The only `SetWindowPos` calls use `SWP_NOZORDER` or `SWP_NOMOVE`.
- **Floating on Windows:** no Windows branch at all (grep `Floating` in `src/platform/windows/` = 0 hits). It behaves exactly like `Normal`. It does nothing on Windows.
- Normal: `WS_EX_APPWINDOW` forces a taskbar button.
- Contrast on macOS: PopUp sets `NSPopUpWindowLevel` (`src/platform/mac/window.rs:805`). That is the only place gpui sets a real level.

**Conclusion:** gpui cannot make a window always-on-top on Windows through `WindowKind`. Use `SetWindowPos(HWND_TOPMOST)` yourself.

### Getting the raw HWND

- `Window` implements `raw_window_handle::HasWindowHandle` (`src/window.rs:4845-4849`). It delegates to `WindowsWindow::window_handle` (`src/platform/windows/window.rs:484-492`), which returns `Win32WindowHandle { hwnd: NonZeroIsize }` (raw-window-handle `src/windows.rs:54`).
- **Name clash:** `Window` also has an inherent `pub fn window_handle(&self) -> AnyWindowHandle` (`src/window.rs:1362`). It shadows the trait method. `window.window_handle()` returns gpui's `AnyWindowHandle`, not the raw handle. Call the trait fully qualified.
- **Do not call `display_handle()`.** The Windows impl is `unimplemented!()` (`src/platform/windows/window.rs:495-500`) and will panic.
- `PlatformWindow::get_raw_handle()` (`src/platform.rs:527-528`, impl `windows/window.rs:852`) is `pub(crate)`. Not usable from app code.

### Windows API verified against windows-0.61.3

- `SetWindowPos(hwnd: HWND, hwndinsertafter: Option<HWND>, x, y, cx, cy, uflags: SET_WINDOW_POS_FLAGS) -> windows_core::Result<()>` (`windows-0.61.3/src/Windows/Win32/UI/WindowsAndMessaging/mod.rs:2279`).
- `HWND_TOPMOST` (`mod.rs:4063`), `SWP_NOMOVE` (`:6399`), `SWP_NOSIZE` (`:6404`), `SWP_NOACTIVATE` (`:6397`), `SWP_FRAMECHANGED` (`:6395`).
- `GetWindowLongPtrW` (`:1132`), `SetWindowLongPtrW` (`:2262`), `GWL_EXSTYLE` (`:3755`), `WS_EX_APPWINDOW` (`:7264`), `WS_EX_TOOLWINDOW` (`:7286`).
- `HWND(pub *mut core::ffi::c_void)` (`windows-0.61.3/src/Windows/Win32/Foundation/mod.rs:5670`).

### Recipe (synthesis; signatures verified, runtime behaviour **UNVERIFIED**)

```rust
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};

fn win_hwnd(window: &Window) -> Option<HWND> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {   // fully-qualified: avoids the inherent clash
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut core::ffi::c_void)),
        _ => None,
    }
}

// after cx.open_window(...) returns `handle: WindowHandle<Note>`:
handle.update(cx, |_, window, _| {
    let Some(hwnd) = win_hwnd(window) else { return };
    unsafe {
        // Option A: keep WindowKind::Normal (keeps edge resize), swap taskbar/Alt+Tab style
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let ex = (ex & !(WS_EX_APPWINDOW.0 as isize)) | WS_EX_TOOLWINDOW.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex);
        // Option B: make it topmost
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}).ok();
```
- Option A is a Win32 style trick, not gpui. **UNVERIFIED:** the taskbar button may linger until the window is hidden and shown again. Test it.
- gpui's own `window.resize()` calls `SetWindowPos` without `SWP_NOZORDER` (`windows/window.rs:549-557`). With a `None` insert-after it does not clear topmost, per Win32 docs. Re-assert topmost after resize if you see it drop.
- Trade-off: `WindowKind::PopUp` would also hide from taskbar but removes the resize border and min box. Option A keeps both.
- **Win32 knowledge (not gpui):** tool windows have no taskbar button, so a minimized tool window cannot be restored from the taskbar. Give the user another way back (tray icon or hotkey), or don't minimize these notes.

---

## 4. Text editing

### 4a. Single-line pattern (`examples/input.rs`, 746 lines)

Core structure:
```rust
actions!(text_input, [Backspace, Delete, Left, Right, SelectLeft, SelectRight, SelectAll,
                      Home, End, ShowCharacterPalette, Paste, Cut, Copy, Quit]);   // input.rs:13
struct TextInput {                                   // input.rs:33
    focus_handle: FocusHandle,
    content: SharedString,
    selected_range: Range<usize>,       // BYTE offsets
    selection_reversed: bool,
    marked_range: Option<Range<usize>>, // IME composition
    last_layout: Option<ShapedLine>,    // from last paint, for hit-testing
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
}
```

Wiring:
- **Keys:** `cx.bind_keys([KeyBinding::new("backspace", Backspace, None), ...])` (`input.rs:680-693`). `KeyBinding::new(keystrokes: &str, action: A, context: Option<&str>)` (`src/keymap/binding.rs:33`). Use a context string to scope bindings, e.g. `Some("TextInput")`.
- **Actions:** on the element, `.on_action(cx.listener(Self::backspace))` (`input.rs:~572-580`). Handler signature: `fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>)`.
- **Context/focus:** `.key_context("TextInput").track_focus(&self.focus_handle(cx))` (`input.rs:566-568`). Focus with `window.focus(&handle)` (`src/window.rs:1386`). Test with `focus_handle.is_focused(window)`.
- **Mouse:** `.on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))`, `.on_mouse_up(...)`, `.on_mouse_up_out(...)` (for drags that leave the element), `.on_mouse_move(...)` (`input.rs:~586-590`). Selection drag uses `is_selecting` (`input.rs:97-125`).
- **Mouse to byte index:** `line.closest_index_for_x(position.x - bounds.left())` (`input.rs:166-180`; `src/text_system/line_layout.rs:75`).
- **Clipboard:** `cx.read_from_clipboard().and_then(|item| item.text())` (`input.rs:131-135`). `cx.write_to_clipboard(ClipboardItem::new_string(s))` (`input.rs:137-141`).
- **Keystroke observation:** `cx.observe_keystrokes(|ev, window, cx| ...)` (`input.rs:723`; `src/app.rs:1628`).
- **Shortcuts on Windows:** see the `cmd` gotcha in section 10. The example's `cmd-a/v/c/x` need to be `secondary-a/v/c/x`.

IME, `impl EntityInputHandler for TextInput` (`input.rs:261`; trait at `src/input.rs:10`):
- `text_for_range`, `selected_text_range` (returns `UTF16Selection`, `src/platform.rs:982`), `marked_text_range`, `unmark_text`, `replace_text_in_range` (`input.rs:300`), `replace_and_mark_text_in_range`, `bounds_for_range` (`input.rs:352`), `character_index_for_point` (`input.rs:373`).
- **All ranges are UTF-16** at this boundary. Convert with `offset_to_utf16` / `offset_from_utf16` (`input.rs:~200-235`).
- Windows IME candidate position is never updated (`update_ime_position` is empty, `windows/window.rs:860-862`). CJK candidate windows appear at a default spot.

Element that paints it (`input.rs:388-560`):
- `request_layout`: `style.size.width = relative(1.)`, `style.size.height = window.line_height()`, then `window.request_layout(style, [], cx)` (`input.rs:~410-420`).
- `prepaint`: reads text and runs, builds `TextRun` (`input.rs:~450-475`), shapes with `window.text_system().shape_line(display_text, font_size, &runs, None)` (`input.rs:490`).
- `paint`: `window.handle_input(&focus_handle, ElementInputHandler::new(bounds, self.input.clone()), cx)` (`input.rs:540`; `src/window.rs:3400`). Then selection quad, text, cursor (`window.paint_quad`), and save `last_layout` and `last_bounds` back into the entity.
- Pitfall: `character_index_for_point` asserts `last_layout.text == content` (`input.rs:~386`). Keep the cached layout in sync with `content`.

### Cursor blink

- gpui has **no blink support**. A grep of `src/` and `examples/` for `blink` returns nothing.
- Pattern: a `bool` plus a spawned timer loop that calls `cx.notify()`. Reset the bool to visible on every keystroke. Paint the cursor only when `visible && focused`.

### 4b. Multi-line text with per-range styling

Building blocks:

```rust
// src/text_system.rs:365, 409
pub fn shape_line(&self, text: SharedString, font_size: Pixels, runs: &[TextRun], force_width: Option<Pixels>) -> ShapedLine;
pub fn shape_text(&self, text: SharedString, font_size: Pixels, runs: &[TextRun],
                  wrap_width: Option<Pixels>, line_clamp: Option<usize>) -> Result<SmallVec<[WrappedLine; 1]>>;
// window.text_system() -> &Arc<WindowTextSystem>   src/window.rs:1435
```
- `shape_line` is **single line only**. It `debug_assert`s there is no `\n` (`text_system.rs:369-372`).
- `shape_text` is multi-line. It splits on `'\n'` itself (`text_system.rs:504`) and returns **one `WrappedLine` per paragraph**, wrapped at `wrap_width`. `None` means no wrap.

Run and decoration types:
```rust
pub struct TextRun {                       // src/text_system.rs:733
    pub len: usize,                        // UTF-8 BYTES
    pub font: Font,
    pub color: Hsla,
    pub background_color: Option<Hsla>,
    pub underline: Option<UnderlineStyle>,
    pub strikethrough: Option<StrikethroughStyle>,
}
pub struct UnderlineStyle { pub thickness: Pixels, pub color: Option<Hsla>, pub wavy: bool }      // src/style.rs:788
pub struct StrikethroughStyle { pub thickness: Pixels, pub color: Option<Hsla> }                  // src/style.rs:803
pub struct Font { pub family: SharedString, pub features: FontFeatures,
                  pub fallbacks: Option<FontFallbacks>, pub weight: FontWeight, pub style: FontStyle }  // src/text_system.rs:787
pub fn font(family: impl Into<SharedString>) -> Font                                              // src/text_system.rs:807
impl Font { pub fn bold(self) -> Self; pub fn italic(self) -> Self }                              // text_system.rs ~819-830
pub struct FontWeight(pub f32)   // consts THIN 100 .. NORMAL 400, MEDIUM 500, SEMIBOLD 600, BOLD 700, BLACK 900   :633+
pub enum FontStyle { Normal, Italic, Oblique }                                                    // :715
pub struct HighlightStyle { pub color, pub font_weight, pub font_style, pub background_color, /* underline, strikethrough */ }  // src/style.rs:496
```
- Per-run font: `TextRun.font` is resolved per run (`resolve_font`, `src/text_system.rs:150`). Glyph advances change with the font, so **all caret and hit positions must come from layout** (`position_for_index` and `index_for_position`), never from a fixed char width.

Quick read-only path: `StyledText::new(text).with_runs(runs)` (`src/elements/text.rs:148`, `:236`), then `.layout()` gives a `TextLayout` (`text.rs:312`) with `index_for_position` (`:483`) and `position_for_index` (`:517`). It measures width with `request_measured_layout` (`text.rs:343`). It is not editable, but it is the cheapest way to render a styled note.

#### Mouse position to byte index, and back

gpui's own multi-paragraph mapping (`src/elements/text.rs:483-546`) is the model. Adapted to your own `Vec<WrappedLine>`:

```rust
// Adapted from text.rs:483-516. paras = shape_text output; origin = text origin in window coords.
fn index_for_point(p: Point<Pixels>, paras: &[WrappedLine], origin: Point<Pixels>, lh: Pixels) -> usize {
    let mut y = origin.y;
    let mut start = 0;                                      // byte offset of current paragraph
    for para in paras {
        let h = para.size(lh).height;                        // WrappedLineLayout::size, line_layout.rs:248
        if p.y > y + h { y += h; start += para.len() + 1; continue; }   // +1 skips the '\n'
        let local = point(p.x - origin.x, p.y - y);
        return start + para.closest_index_for_position(local, lh).unwrap_or_else(|i| i);  // line_layout.rs:296
    }
    start.saturating_sub(1)
}
```
- `WrappedLine` derefs to `WrappedLineLayout` (`src/text_system/line.rs:111-118`), so `para.size`, `para.len`, `para.closest_index_for_position`, and `para.position_for_index` are callable directly.
- `index_for_position` (`line_layout.rs:283`) and `closest_index_for_position` (`:296`) take a point **relative to the paragraph origin** and derive the visual line from `y / line_height` (`:310`).
- `closest_*` always yields a usable index. The non-closest variant returns `Err` on misses. Use `closest_*` for mouse clicks.
- `position_for_index(index, lh) -> Option<Point<Pixels>>` (`line_layout.rs:362`) is the reverse. Walk the paragraphs the same way (`text.rs:517-546`) to find the paragraph that contains the index, then add its origin.
- Painting: `para.paint(origin, lh, TextAlign, Some(bounds), window, cx)` and `para.paint_background(...)` (`src/text_system/line.rs:128` and `:158`). Advance `origin.y += para.size(lh).height` (pattern at `src/elements/text.rs:478`).

#### Pitfalls

1. **Runs must cover the text exactly, including the `\n` bytes.** `StyledText::with_runs` asserts this (`text.rs:236-244`). `shape_text` consumes one byte of run length per `\n` (`text_system.rs:~495-500`). Off by one gives a panic or garbage. Build runs from a span list, split at span boundaries and at every `\n`.
2. `TextRun.len` is **bytes**. Split on UTF-8 char boundaries.
3. `shape_text` re-shapes everything. Cache the `Vec<WrappedLine>` keyed by `(text, runs, wrap width)`, and rebuild only on change.
4. Wrap width must be real. Either shape in `prepaint` from `bounds.size.width`, or use `window.request_measured_layout` (`src/window.rs:3246`; pattern at `text.rs:343`).
5. Pass paragraph-relative points into `index_for_position`. Subtract cumulative y first.
6. `shape_text` on an empty string returns one empty paragraph. A trailing `\n` produces a trailing empty paragraph. Keep this consistent with `content`.
7. **Scroll-into-view does not work for plain divs.** `window.request_autoscroll` (`src/window.rs:2484`) is consumed only by `List` (`src/elements/list.rs:808-819`). Store the cursor's y in content coordinates during paint. On cursor move, set the offset yourself with `ScrollHandle::set_offset` (section 9).
8. Text-input bindings: Enter needs its own action that inserts `"\n"` through `replace_text_in_range`. It does not fall out of the single-line code.

---

## 5. Animations

### Types and engine (`src/elements/animation.rs`)

```rust
pub struct Animation { pub duration: Duration, pub oneshot: bool, pub easing: Rc<dyn Fn(f32) -> f32> }  // :15
impl Animation {
    pub fn new(duration: Duration) -> Self;                       // :28  default linear, one-shot
    pub fn repeat(mut self) -> Self;                              // :37
    pub fn with_easing(mut self, easing: impl Fn(f32) -> f32 + 'static) -> Self;   // :45
}
pub trait AnimationExt {                                          // :52
    fn with_animation(self, id: impl Into<ElementId>, animation: Animation,
                      animator: impl Fn(Self, f32) -> Self + 'static) -> AnimationElement<Self>;   // :54
    fn with_animations(self, id, animations: Vec<Animation>, animator: impl Fn(Self, usize, f32) -> Self) -> AnimationElement<Self>; // :72
}
impl<E: IntoElement + 'static> AnimationExt for E {}
```

Engine notes:
- State is keyed by element id through `window.with_element_state` (`:141`). The start `Instant` lives in that state. **Changing the id restarts the animation.** Use this to trigger on state change, e.g. `("collapse", self.generation)`, bumping `generation` on each toggle.
- Progress is `elapsed / duration`. Repeat uses `delta %= 1.0` (`:162`). One-shot clamps to 1.0 and stops requesting frames once done (`:176`).
- The animator gets the element by value, so set style with normal setters inside it.

#### Easing functions (the full list, `animation.rs:209-263`)

| function | type | note |
|---|---|---|
| `linear(delta)` | `fn(f32)->f32` | `:213` (default) |
| `quadratic(delta)` | `fn(f32)->f32` | `:218` |
| `ease_in_out(delta)` | `fn(f32)->f32` | `:223` |
| `ease_out_quint()` | **factory**, returns `impl Fn(f32)->f32` | `:233`. Call it: `ease_out_quint()` |
| `bounce(easing)` | wraps another easing, returns `impl Fn` | `:238`. Goes forward then back |
| `pulsating_between(min, max)` | factory | `:249` |

There is **no** `ease_in`, `ease_out`, cubic, elastic or back. Write them as `|t: f32| -> f32` closures.

#### Animating size, opacity, position of a div

```rust
div()
    .id(("note-body", self.generation))  // stateful id if you need interactivity
    .with_animation(
        ("collapse", self.generation),   // animation id: changes restart it
        Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
        move |el, t| el
            .h(px(from + (to - from) * t))       // size (Styled)
            .opacity(0.4 + 0.6 * t),              // opacity, src/styled.rs:652
    )
```
- `.absolute()` for overlays (used in `examples/window_shadow.rs`). `.top()` and `.left()` come from `gpui_macros::style_helpers!()` (`src/styled.rs:25`).
- The animated element must be a real element (`Div` works). The animation example puts it on an `svg()` with `.with_transformation(Transformation::rotate(percentage(delta)))` (`examples/animation.rs:73-82`).

### Continuous or manual animation

- `window.request_animation_frame()` (`src/window.rs:1654`): notifies the current view on the next frame. Use it when you drive the animation yourself.
- `window.on_next_frame(cb)` (`src/window.rs:1644`) for a one-off hook.

### Manual tween: window height (Instant-based)

Use a spawned timer loop. **UNVERIFIED** compile; signatures are checked.

```rust
fn animate_height(&mut self, window: &mut Window, cx: &mut Context<Self>, to: Pixels) {
    let from = window.bounds().size.height;
    let w = window.bounds().size.width;
    let Some(wh) = window.window_handle().downcast::<Note>() else { return };   // window.rs:1362 + AnyWindowHandle::downcast
    let start = Instant::now();
    let dur = Duration::from_millis(180);
    cx.spawn(async move |_this, cx| loop {               // Context::spawn, context.rs:237
        let t = (start.elapsed().as_secs_f32() / dur.as_secs_f32()).min(1.0);
        let e = ease_out_quint()(t);
        let h = px(from.0 + (to.0 - from.0) * e);
        if wh.update(cx, |_, window, _| window.resize(size(w, h))).is_err() { break; }
        if t >= 1.0 { break; }
        cx.background_executor().timer(Duration::from_millis(16)).await;  // executor.rs:357
    }).detach();
}
```
- `WindowHandle::update(&self, cx, |&mut V, &mut Window, &mut Context<V>| -> R)` (`src/window.rs:4695`). `AnyWindowHandle::update` is at `:4818`.
- `window.resize` is async on Windows (`windows/window.rs:539`). Keep the origin fixed.

---

## 6. Fonts

- **Load by family:** `gpui::font("Segoe UI")` (`src/text_system.rs:807`). Or build `Font { family: "Segoe UI".into(), ..gpui::font("Segoe UI") }`. Put it in a `TextRun.font`.
- **Missing family:** falls back to the default font stack (`text_system.rs:144`).
- **List installed families:** `cx.text_system().all_font_names() -> Vec<String>` (`src/text_system.rs:90-101`). Returns sorted and deduped platform names, plus fallbacks and `".SystemUIFont"`. `App::text_system()` is `src/app.rs:1446`.
- **Embed a font:**
```rust
use std::borrow::Cow;
cx.text_system().add_fonts(vec![Cow::Borrowed(include_bytes!("../assets/Inter.ttf"))])?;  // text_system.rs:104
```
  The Windows impl loads it via DirectWrite's in-memory loader (`windows/direct_write.rs:284-291`). **UNVERIFIED:** family name resolution from the font's name table on Windows. Test with `all_font_names()` after the call.

---

## 7. Persistence hooks and autosave

- **Window move/resize:** `cx.observe_window_bounds` (`src/app/context.rs:429`). Save `window.bounds()`, and `window.is_maximized()` if you need it.
- **Restore:** `WindowOptions { window_bounds: Some(WindowBounds::Windowed(saved)), .. }`. Check the saved rect against `cx.displays()` (`src/app.rs:999`) first, in case a monitor was unplugged. Fall back to `Bounds::centered`.
- **Window close:** `cx.on_window_closed(|cx| ...)` (`src/app.rs:1806`). The window is already gone. `on_window_should_close` (`src/window.rs:4329`) runs before close.
- **App quit:** `cx.on_app_quit(|cx| async move { ... })` (`src/app/context.rs:208`; App version `src/app.rs:1771`). Budget is `SHUTDOWN_TIMEOUT = 100ms` (`src/app.rs:55`). Runs from `shutdown()` (`src/app.rs:698-715`).
- **Windows quit path:** when the last window is removed, `close_one_window` returns true and posts `PostQuitMessage` (`windows/platform.rs:718-721`, `:732-744`). The message loop ends, and the `quit` callback runs `shutdown()` (`windows/platform.rs:319-321`). So closing the last note runs `on_app_quit`. **A killed process runs nothing**, so save on every change too.
- **Debounce:** keep the `Task` in the view and replace it on each change. Dropping the old task cancels it. The contract is "returned task must be held or detached" (`context.rs:235`).

```rust
self.save_task = Some(cx.spawn(async move |this, cx| {          // Context::spawn, context.rs:237
    cx.background_executor().timer(Duration::from_millis(400)).await;  // executor.rs:357
    this.update(cx, |note, _| note.save()).ok();
}));
```
- `gpui::Timer` (`src/gpui.rs:94`) is `smol::Timer` if you prefer `Timer::after(d).await`. `examples/window.rs:191` uses it.
- **Gotcha:** closing the last note window quits the whole app on Windows, because no windows remain (see above). If notes should survive with zero visible windows, keep one hidden window alive (`show: false`). **UNVERIFIED.**

---

## 8. Assets and icons

- **Trait** (`src/assets.rs:13-19`):
```rust
pub trait AssetSource: 'static + Send + Sync {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>>;
    fn list(&self, path: &str) -> Result<Vec<SharedString>>;
}
```
- **Wire it:** `Application::new().with_assets(MyAssets {})` (`src/app.rs:155`). It sets both the asset source and the SVG renderer.
- **Embedded assets:** match on `path` and return `include_bytes!` slices. The example reads from disk (`examples/animation.rs:12-27`).
- **SVG icons:** `svg().path("icons/pin.svg").size_4().text_color(gpui::black())` (`src/elements/svg.rs:28`; usage at `examples/animation.rs:72-82`). Painted as a monochrome mask with a color (`src/window.rs:3065-3071` takes `color: Hsla`), so `text_color` sets the icon color.
- **Window / taskbar icon:** there is **no** `WindowOptions` field and **no** runtime setter. On Windows, the window class uses `load_icon()` (`windows/window.rs:1149`; `windows/platform.rs:1000-1013`), which calls `LoadImageW(module, PCWSTR(1), IMAGE_ICON, ...)`. **The exe must contain an `ICON` resource with ID 1.** gpui's own `resources/windows/gpui.rc` only has the manifest (`RT_MANIFEST`), so it adds no icon. Embed one from your own `build.rs` (for example `embed-resource` or `winres` with `1 ICON "app.ico"`). **UNVERIFIED end-to-end** (the resource convention is from source; I have not built it).

---

## 9. Scroll

- `overflow_y_scroll()` needs a stateful element, so `.id(...)` first. It lives on `StatefulInteractiveElement` (`src/elements/div.rs:1041`, `:1062`).
- `track_scroll(&ScrollHandle)` (`div.rs:1077`).
- `ScrollHandle` (`div.rs:3068`): `new()` (`:3078`), `offset() -> Point<Pixels>` (`:3083`, negative when scrolled down), `max_offset() -> Size<Pixels>` (`:3088`), `bounds()` (`:3131`, container bounds, **UNVERIFIED** against its doc comment), `bounds_for_item(ix)` (`:3136`), `scroll_to_item(ix)` (`:3141`), `scroll_to_top_of_item(ix)` (`:3151`), `scroll_to_bottom()` (`:3203`), `set_offset(Point<Pixels>)` (`:3211`).
- The `scroll_to_*` methods scroll **children added with `.child()`**. They are meant for a column of note cards.
- Caret visible inside a tall text body: `ScrollHandle::set_offset` with a manual calculation (see 4b pitfall 7).

```rust
div().id("notes").overflow_y_scroll().track_scroll(&self.scroll).children(...)
```

---

## 10. Windows-specific gotchas (consolidated)

1. **No-op on Windows:** `start_window_move`, `start_window_resize`, `show_window_menu`, `request_decorations`, `set_client_inset`, `set_app_id`, `update_ime_position`, `show_character_palette`. Defaults are at `src/platform.rs:515-548`, and `windows/window.rs:860-862` confirms the IME one.
2. **Use `WindowControlArea::Drag`** for titlebar drag (section 2). Native edge resize still works when the window is frameless and `is_resizable: true`: `WS_THICKFRAME` plus the `DefWindowProc` resize hit-tests (`events.rs` "default handler for resize areas").
3. **`cmd` is the Windows key here.** `keystroke.rs:152-154` maps `cmd`, `super` and `win` to the platform modifier, which is Win on Windows. `secondary` maps to `ctrl` on non-mac (`keystroke.rs:143-148`). **Write bindings as `secondary-s`, `secondary-v` and so on.** `input.rs` `cmd-*` bindings bind to Win+key.
4. **`HasDisplayHandle` panics on Windows** (`windows/window.rs:495-500`). Only call `window_handle`.
5. **Inherent `Window::window_handle()` shadows the raw-handle trait** (`src/window.rs:1362`). Use `HasWindowHandle::window_handle(window)`.
6. **`WindowKind::Floating` is a no-op on Windows.** `PopUp` is not topmost. Use `SetWindowPos(HWND_TOPMOST)` (section 3).
7. **`PopUp` drops edge resize and min/max boxes** (style 0). Only use it if you don't need resize.
8. **`is_movable: false` kills drag** (`events.rs:856-860`).
9. **Last window close quits the app** (section 7). Plan for it.
10. **`window_decorations` and `window_shadow`'s client-side path** do nothing on Windows (section 1).
11. **Frameless transparency and rounded corners are not gpui-managed.** No DWM corner preference is set. **UNVERIFIED** whether DWM adds shadow or rounding. Test on Windows 11.
12. **`GPUI_DISABLE_DIRECT_COMPOSITION`** removes premultiplied alpha, so transparency breaks (section 1).
13. **App icon** must be an exe resource with ID 1 (section 8). No API.
14. **`gpui::Window` resizing** from `window.resize()` has no `SWP_NOZORDER` (`windows/window.rs:549-557`). Harmless for topmost, but it does reorder within the topmost band.
15. **Character palette** (`ShowCharacterPalette` in `input.rs`) is a no-op on Windows.
16. **`app_id`** is ignored on Windows, so there is no taskbar grouping control.
17. **Min size** is enforced by `WM_GETMINMAXINFO` (`events.rs:156`), so `window_min_size` works.

---

## 11. Recommended approach (10 lines)

1. One gpui window per note: `open_window` with `titlebar: appears_transparent: true`, `window_background: Transparent`, `window_min_size`, `kind: Normal`. Keep `window_bounds` for position and size restore.
2. Titlebar: `div().window_control_area(WindowControlArea::Drag)`. Double-click to collapse via `ClickEvent::click_count() == 2`, and call `cx.stop_propagation()` in the second `on_mouse_down` so Windows does not maximize.
3. Always-on-top and no taskbar button: after `open_window`, get the HWND with `HasWindowHandle::window_handle(window)`. Set `WS_EX_TOOLWINDOW` (drop `WS_EX_APPWINDOW`) and `SetWindowPos(HWND_TOPMOST)`. Do not rely on `WindowKind::PopUp` or `Floating`.
4. Rounded, transparent look: root `div().rounded(...)` with alpha background on a `Transparent` window. Expect no DWM help. Verify on Windows 11.
5. Title: single-line `TextInput` from `input.rs` (EntityInputHandler, `ElementInputHandler`, `shape_line`). Body: multi-line editor on `shape_text` with a span-to-`TextRun` builder and cached `Vec<WrappedLine>`, using the paragraph-aware mapping in 4b.
6. Shortcuts: `secondary-` (ctrl) bindings, scoped with `key_context`. Cursor blink via a spawned timer that calls `cx.notify()`.
7. Animations: `with_animation` keyed by a generation id for collapse and expand. For height, a `cx.spawn` loop that calls `window.resize` on each tick, with `ease_out_quint()`.
8. Persistence: `observe_window_bounds` and text edits feed a debounced save (`Task` held in the view). Flush on `on_window_should_close` and `on_app_quit`. Store per-note JSON under `%APPDATA%`. Keep one hidden window alive if notes should outlive their windows.
9. Fonts: `gpui::font("Segoe UI")` as default. Optionally embed one `.ttf` with `add_fonts` for a consistent look. Use `all_font_names()` for a font picker.
10. Icons: `svg()` via an `AssetSource` built on `include_bytes!`. App icon as exe resource ID 1 from `build.rs`. Verify the drag, double-click and always-on-top paths on a real Windows 11 machine first, since those are the riskiest parts.
