# Tear-off note windows on Windows: gpui 0.2.2 research

Source read: `G = C:\Users\Bhakti Kulkarni\.cargo\registry\src\index.crates.io-1949cf8c6b5b557f\gpui-0.2.2` (gpui paths below are relative to `G/src`, so `windows/x.rs` means `src/platform/windows/x.rs`). App paths are relative to `D:\NimsWorkspace\notes`.

Legend: **[SRC]** read in source at that line. **[DOC]** Win32 documented behaviour, not in gpui source. **UNVERIFIED** = needs a runtime test. Nothing was run; this is source reading only.

## 0. Answers in brief

- No gpui multi-window state helper exists. Use one `Entity<Hub>` for store, window list and drag state (§1).
- Closing a non-last window does not quit on Windows [SRC platform.rs:717-745].
- `Window::remove_window()` skips `on_window_should_close`. Save before calling it.
- gpui sets mouse capture on every left button-down [SRC events.rs:451], so the source window gets moves and button-up outside its bounds. A timer polling `GetAsyncKeyState`/`GetCursorPos` is still the more robust primary (§2).
- gpui has no `set_position`. Move with `SetWindowPos(SWP_NOSIZE)`. A move made while the App is borrowed does not fire `observe_window_bounds` (§3).
- `WindowOptions.focus` is ignored on Windows. Use `show:false` then `SetWindowPos(SWP_SHOWWINDOW|SWP_NOACTIVATE)` (§4).
- gpui drag-and-drop cannot cross windows (§5).
- Divs animate opacity, size, margin/position, colours and box-shadow. Divs have no transform or scale. There is no window-level opacity API (§6).

## 1. Multi-window state

### 1a. Global vs Entity

- Global: `impl Global for T {}` [SRC global.rs:22-27]. `cx.set_global` [SRC app.rs:1497], `cx.global::<T>()` [app.rs:1457], `cx.update_global` via `UpdateGlobal` [global.rs:59-67], `cx.observe_global::<T>(|cx| ..)` [app.rs:1522-1535]. The observer gets only `&mut App`, so it must reach views through handles.
- Entity: `cx.new(..)` (used at main.rs:58), `cx.observe(&entity, |this, _, cx| ..)` [SRC app/context.rs:63-67], `cx.notify()` [context.rs:229], `cx.spawn(async move |this, cx| ..)` [context.rs:237; app.rs:255-258 is the existing debounce pattern].
- **Recommendation: `Entity<Hub>`**, created once in the `run` closure and cloned into each `NotesApp`. Each view observes it and re-renders only itself. Keep a Global only for immutable config.
- Re-entrancy rules (same for both):
  - Entity double-lease panics: "cannot {op} .. while it is already being updated" [SRC app/entity_map.rs:181-189].
  - `WindowHandle::update` on the window currently being updated returns `Err("window not found")` because the window is taken out of `cx.windows` [SRC app.rs:1361-1366, 1388].
  - `lease_global` removes the value, so a nested `update_global` of the same type unwraps `None` [SRC app.rs:1539-1544].

### 1b. Window APIs

| Need | API | Source |
|---|---|---|
| Open window B from A | `cx.open_window(WindowOptions, \|w, cx\| cx.new(..)) -> anyhow::Result<WindowHandle<V>>`. Draws once before returning. | app.rs:943-976 |
| Open from a click in another window | Works. Example opens a window from a button handler. | examples/window.rs:80-93 |
| Open from async | `AsyncApp::open_window` | app/async_context.rs:166 |
| Typed handle | `WindowHandle<V>` is Copy + Hash. `.downcast::<V>()` on `AnyWindowHandle`. | window.rs:4761-4781, 4804 |
| Update another window's view | `handle.update(cx, \|view, window, cx\| ..) -> Result<R>` | window.rs:4695-4710 |
| Read | `handle.read_with(cx, \|v, cx\| ..)`, `handle.read(cx)` | window.rs:4715, 4734 |
| List windows | `cx.windows() -> Vec<AnyWindowHandle>` (order not guaranteed) | app.rs:919-924 |
| Front-to-back order | `cx.window_stack()` returns `None` on Windows (no override) | app.rs:931-933; platform.rs:179-181 |
| OS-active window | `cx.active_window()` = GetActiveWindow | app.rs:936; platform/windows/platform.rs:402-405 |
| Close one window | `window.remove_window()` sets a flag. App drops the `Window`, which destroys the HWND and runs `on_window_closed` observers. | window.rs:1375-1377; app.rs:1374-1381 |
| Close observer (all windows) | `cx.on_window_closed(\|cx\| ..)` | app.rs:1806-1810 |
| Close with X button | WM_CLOSE -> `should_close` callback -> DefWindowProc -> WM_DESTROY -> `on_close` calls `remove_window` | events.rs:256-261, 263-281; window.rs:1008-1016 |

Verified close semantics [SRC platform/windows/platform.rs:717-745]:

```rust
WM_GPUI_CLOSE_ONE_WINDOW => { if self.close_one_window(HWND(lparam.0 as _)) { PostQuitMessage(0) }; .. }
fn close_one_window(..) -> bool { .. lock.remove(index); lock.is_empty() }
```

So PostQuitMessage fires only when the last platform window is gone. Closing a tear-off does not quit. This matches the idiom in examples/on_window_close_quit.rs:42-47. Consequence: if the main window is closed while tear-offs exist, the process keeps running with no visible main window. Decide the policy.

`window.remove_window()` path, for merge and fade-out [SRC app.rs:1361-1389]:

```rust
let mut window = cx.windows.get_mut(id)?.take()?;   // 1366: leased window
let result = update(root_view, &mut window, cx);
if window.removed { cx.windows.remove(id); cx.window_closed_observers.. }   // 1374-1381
```

`on_window_should_close` (app.rs:175-182) is NOT called here. Save explicitly first.

App-level `cx.quit()` [SRC app.rs:749] calls `PostQuitMessage` [platform/windows/platform.rs:324-328].

Single-window start-up path (main.rs:45-69) opens exactly one window. Multi-window persistence needs a loop over saved window entries at start-up.

## 2. Cursor tracking during a drag that leaves the window

### 2a. What gpui does on Windows [SRC]

- Left button-down: `SetCapture(handle)` is the first statement, unconditional [events.rs:445-451]. Button-up: `ReleaseCapture()` [events.rs:476-482].
- Mouse move: no bounds filter. Every `WM_MOUSEMOVE` becomes `MouseMoveEvent` with `position = logical_point(lparam)` [events.rs:283-316].
- Window-level mouse listeners are not hitbox-gated. `dispatch_mouse_event` runs every listener in capture and bubble phases [window.rs:3677-3714].
- `on_mouse_event` must be called in the paint phase [window.rs:3421-3434, debug_assert at 3425]. Use `canvas()` (elements/canvas.rs:10-16) to register per frame.
- gpui never handles `WM_CAPTURECHANGED` (grep: none). If capture is lost, nothing notices until the next button-up.
- `[DOC]` Captured windows keep receiving mouse input outside their bounds. `[UNVERIFIED]` whether `WM_MOUSELEAVE` is suppressed while captured.
- Mouse-up goes to the **source** window. Other note windows never see the release, so drop targets must be found geometrically (§5).

### 2b. Recommendation

Primary: a timer loop started on dot mouse-down. It does not depend on gpui input routing, capture or paint-phase listeners:

```rust
// Sketch. Runs on the foreground executor, outside any App borrow between ticks (same shape as app.rs:255-258).
cx.spawn(async move |this, cx| loop {
    cx.background_executor().timer(Duration::from_millis(8)).await;
    match this.update(cx, |hub, cx| hub.drag_tick(cx)) { Ok(true) => {}, _ => break }
}).detach();
```

Optional: a `canvas()`-registered `window.on_mouse_event::<MouseMoveEvent>` for the in-window phase only. It saves no code and adds paint-phase coupling.

### 2c. Win32 calls (windows 0.61.3, the crate the app already depends on)

Cargo.toml features to add (current: Win32_Foundation, Win32_System_Threading, Win32_UI_WindowsAndMessaging):

```toml
windows = { version = "0.61", features = ["Win32_Foundation", "Win32_System_Threading",
  "Win32_UI_WindowsAndMessaging", "Win32_UI_Input_KeyboardAndMouse", "Win32_Graphics_Gdi"] }
# Win32_Graphics_Gdi only for MonitorFromPoint / GetMonitorInfoW. Win32_UI_HiDpi only if GetDpiForWindow is used.
```

Signatures [SRC windows-0.61.3/src/Windows/Win32]:

| Fn | Module / feature | Signature |
|---|---|---|
| `GetCursorPos` | UI::WindowsAndMessaging | `unsafe fn GetCursorPos(*mut POINT) -> Result<()>` |
| `GetWindowRect` | UI::WindowsAndMessaging | `unsafe fn GetWindowRect(HWND, *mut RECT) -> Result<()>` |
| `SetWindowPos` | UI::WindowsAndMessaging | `unsafe fn SetWindowPos(HWND, Option<HWND>, i32, i32, i32, i32, SET_WINDOW_POS_FLAGS) -> Result<()>` |
| `ShowWindow` | UI::WindowsAndMessaging | `unsafe fn ShowWindow(HWND, SHOW_WINDOW_CMD) -> BOOL` |
| `GetAsyncKeyState` | UI::Input::KeyboardAndMouse | `unsafe fn GetAsyncKeyState(i32) -> i16` |
| `VK_LBUTTON` | UI::Input::KeyboardAndMouse | `VIRTUAL_KEY(1)` |
| `SetCapture` / `ReleaseCapture` | UI::Input::KeyboardAndMouse | `-> HWND` / `-> Result<()>` |
| `ScreenToClient` | Graphics::Gdi | `unsafe fn ScreenToClient(HWND, *mut POINT) -> BOOL` |
| `GetDpiForWindow` | UI::HiDpi | `unsafe fn GetDpiForWindow(HWND) -> u32` |

```rust
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowRect, SetWindowPos,
    HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW};

pub fn cursor_px() -> Option<(i32, i32)> {            // physical screen px
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).ok()? };
    Some((p.x, p.y))
}
pub fn lbutton_down() -> bool {                        // high bit = currently down [DOC]
    (unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0
}
pub fn outer_rect(hwnd: HWND) -> Option<RECT> {       // physical, includes invisible frame
    let mut r = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut r).ok()? };
    Some(r)
}
pub fn move_to(hwnd: HWND, x: i32, y: i32) {          // move only: no WM_SIZE, no z-order change
    let _ = unsafe { SetWindowPos(hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
}
pub fn place_shown_topmost(hwnd: HWND, r: RECT) {     // physical outer rect; no activation [DOC]
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), r.left, r.top,
        r.right - r.left, r.bottom - r.top, SWP_NOACTIVATE | SWP_SHOWWINDOW) };
}
```

Note: `NoZORDER` and `HWND_TOPMOST` must not be combined. `windows` 0.57 (gpui's) and 0.61 (ours) coexist in Cargo.lock. Convert HWNDs through the existing `win::hwnd` pattern (win.rs:20-27) rather than passing types across.

### 2d. Coordinate spaces

| Value | Space | Source |
|---|---|---|
| GetCursorPos, GetWindowRect, SetWindowPos args, MONITORINFO | physical screen px | [DOC] |
| `window.bounds().origin` | logical, **client** origin in screen coords, divided by the window's scale | events.rs:120-127 (`lock.origin` set from WM_MOVE lparam); util.rs:168-173 |
| `window.bounds().size` | logical client size | windows/window.rs:158-163 |
| Client origin vs outer rect | differ by `border_offset` | windows/window.rs:1111-1134, 1276-1294 |
| `MouseDown/Move/UpEvent.position` | logical, client-relative, may be negative | events.rs:305-308, 463-466, 487-495 |
| `window.mouse_position()` | cached logical client px, not live | window.rs:1893-1895 (live variant is platform-internal: windows/window.rs:577-588) |
| `window.scale_factor()` | cached; GetDpiForWindow/96 at creation; changes only on WM_DPICHANGED | windows/window.rs:90-92; events.rs:775-785 |
| `cx.displays()[i].bounds()` | logical, that display's scale | app.rs:999-1001; windows/display.rs:35-56 |
| `WindowOptions.window_bounds` | logical; converted using the scale of the window at creation, not the target monitor | windows/window.rs:1296-1317 |
| Store `WinState` | logical (store.rs:50-58) | store.rs:50-58 |

Conversions: `phys = logical * scale`, `logical = phys / scale` (util.rs:168-173; window.rs:1314 `to_device_pixels`). Use the scale of the monitor the point is on, from `GetDpiForMonitor` / `get_scale_factor_for_monitor` (display.rs:252-254), not the window's cached scale.

DPI awareness: gpui's manifest (`PerMonitorV2`) is embedded by build.rs:267-276 under the default feature `windows-manifest` (Cargo.toml:42). `[SRC]` The manifest string is present in the debug binary (`target/debug/deps/notes-*.exe`, string grep). `UNVERIFIED` for the release exe. Without it, `GetCursorPos` returns virtualised coordinates on scaled monitors.

## 3. Moving a window every frame

- No setter. Only `Window::resize` [window.rs:1693-1695], which calls `SetWindowPos(SWP_NOMOVE)` on the executor [windows/window.rs:539-563]. There is no `set_bounds` or `set_position` on `Window`. (The Linux X11 `set_bounds` is platform-internal only.)
- `win::place_client_origin` (win.rs:50-72) already moves by outer-rect delta with `SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE`. Reuse that flag set for the per-frame move (`move_to` above). Do not add `SWP_NOREDRAW` or `SWP_ASYNCWINDOWPOS`: `[UNVERIFIED]` benefit, and ASYNC changes ordering.
- `observe_window_bounds` does **not** fire during an in-event-handler move:
  - WM_MOVE -> `on_moved` [window.rs:1076-1083] -> `handle.update(&mut cx, ..)`.
  - `AsyncApp::update_window` uses `try_borrow_mut()?` [async_context.rs:83-89]. Input dispatch and the run closure hold the App borrow [window.rs:1124-1131; app.rs:180-183], so the call errors. `log_err()` swallows it.
  - `WindowsWindowState.origin` is still updated synchronously [events.rs:120-127]. `Window::bounds()` is correct; observers are not called.
  - Consequence: record the final position explicitly on drop and on close (`record_bounds`, app.rs:225-239, per window).
- **Do not resize with `SetWindowPos` inside a borrow.** WM_SIZE updates the renderer and `logical_size` [events.rs:197-214], but `Window.viewport_size` refreshes only in `bounds_changed` [window.rs:1675-1685], which is also skipped. The result is a stale viewport. Set size through `WindowOptions.window_bounds` at creation, or use `window.resize` (async) [window.rs:1693].

## 4. Opening at the cursor without stealing focus, and topmost

- `WindowOptions { focus: bool, show: bool, kind, window_bounds, display_id, titlebar, window_min_size, .. }` [platform.rs:1089-1135]. Defaults: `focus: true`, `show: true`, `kind: Normal` [window.rs:1221-1244].
- **`focus` is dead on Windows.** `params.focus` is never read in platform/windows (grep: no hits in window.rs or platform.rs). platform.rs:1173 is cfg-allowed dead code on Windows. `examples/window_positioning.rs` uses `focus:false` and does not get the effect on Windows.
- `show: true` calls `SetWindowPlacement` at creation [windows/window.rs:471-472]. With `show:false`, placement is only applied later in `activate()` [windows/window.rs:302-325, 690-696]; the window stays hidden until then.
- `cx.activate(..)` is a no-op on Windows [platform/windows/platform.rs:368]. `window.activate_window()` calls SetForegroundWindow and an Alt keystroke [windows/window.rs:690-742; window.rs:4112-4114]. Avoid it for the tear-off.
- `WindowKind`: `PopUp` = WS_EX_TOOLWINDOW, no caption, no frame [windows/window.rs:394-395]. `Floating` = `Normal` on Windows [windows/window.rs:394-408; platform.rs:1262-1272]. Keep `Normal` so HTCAPTION dragging works as on the main window.
- Recommended tear-off creation:
  - **Option A (test first):** `show:true`, `window_bounds` = logical bounds near cursor, then `SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE|SWP_NOACTIVATE)` to fix the position in physical px. Activation risk comes from `SetWindowPlacement`. `[UNVERIFIED]` whether it activates.
  - **Option B:** `show:false`, then `place_shown_topmost(hwnd, physical_rect)` (`SWP_NOACTIVATE|SWP_SHOWWINDOW`, no activation [DOC]). Caveat: the size is set after creation, so the stale-viewport risk in §3 applies. `[UNVERIFIED]` visible glitch.
- Always-on-top: `win::set_topmost` works per HWND [win.rs:30-46]. Call it for the tear-off at spawn. app.rs:378 changes only the focused window; a global "always on top" needs a loop over `cx.windows()`.

## 5. gpui drag-and-drop across windows: no

- Drag starts only from an in-window `MouseMoveEvent` past `DRAG_THRESHOLD` = 2px [elements/div.rs:47, 2150-2175].
- Drag preview is painted in the same window at `mouse_position` [window.rs:2048-2080].
- Drag ends on `MouseUp` in the window that receives it; `can_drop`/`drop` are hitbox-based there [window.rs:3716-3726; div.rs:462-473, 2498-2540].
- `cx.active_drag` is App-wide [app.rs:545], but the mouse-up goes to the captured source window (§2), so no other window can complete the drop.
- `window.rs:461` `register_drag_drop` is for OS file drops only.
- `[UNVERIFIED]` an OLE `DoDragDrop` handoff would work but is overkill and not used by gpui.
- **Use geometric hit-testing:** for each other note window, `outer_rect(hwnd)` contains the physical cursor point.

## 6. Animation

### 6a. What a div can animate [SRC styled.rs, style.rs, gpui-macros styles.rs]

- Opacity: `div.opacity(f32)` [styled.rs:652-655].
- Size: `w/h/size`; margin and padding: `mt/mb/...` (app uses `mt`/`mb`, app.rs:597, 621).
- Position: `absolute()` plus `left/top/inset`. Relative `mt` also works.
- Colours: `bg`, `border_color`, `text_color`. Use `Hsla::opacity(f)` (color.rs:549, in `impl Hsla` from color.rs:435) for alpha.
- Shadows: `shadow(Vec<BoxShadow>)` [gpui-macros styles.rs:396-400]. `BoxShadow { color, offset, blur_radius, spread_radius }` [style.rs:308-317]. Rebuild the Vec per frame to animate blur or alpha. Presets: `shadow_sm` etc. [styles.rs:440-461].
- **No transform, scale or rotate on divs.** No such field in style.rs, styled.rs or elements/div.rs (grep). The only transform is on SVG: `svg().with_transformation(Transformation::scale/translate/rotate)` [elements/svg.rs:35-37, 150-211]. A "scale" on a div must be simulated with size or offset.

### 6b. Animation API [SRC elements/animation.rs]

```rust
let anim = Animation::new(Duration::from_millis(160)).with_easing(ease_out);     // 15-48
el.with_animation(("spawn", id), anim, |el, t| el.opacity(t).mt(px(-6. * (1. - t))))   // 54-69
```

- The element state is keyed by the id. Change the id to restart: the app does this with `("pane", pane_gen)` (app.rs:619-621).
- It requests the next frame itself [animation.rs:176]. Manual loops: `window.request_animation_frame()` [window.rs:1654-1657; examples/opacity.rs:66].
- `.repeat()` loops [animation.rs:37].
- Easings [animation.rs:213-262]: `linear`, `quadratic`, `ease_in_out`, `ease_out_quint()`, `bounce(f)`, `pulsating_between(min,max)`. The app's cubic `ease_out` is at app.rs:140-142.

### 6c. Window-level opacity and Win32 layered windows

- No window opacity API in gpui.
- `WindowBackgroundAppearance::Transparent` = accent state 2 via an undocumented user32 export loaded with GetProcAddress [windows/window.rs:766-769, 1319-1345].
- gpui sets `WS_EX_NOREDIRECTIONBITMAP` on every window unless `GPUI_DISABLE_DIRECT_COMPOSITION` is set [windows/window.rs:409-411; platform.rs:138; directx_renderer.rs:29].
- `SetLayeredWindowAttributes` requires WS_EX_LAYERED. Combining it with the no-redirection-bitmap DirectComposition path is `[UNVERIFIED]` and likely broken. **Do not use it.**
- Alternative: fade the root div's opacity. `[UNVERIFIED]` whether `Opaque` shows a backdrop over the faded content. If so, use `Transparent`.

### 6d. Proposed micro-animations

| # | Moment | Properties | Duration, easing | Mechanism |
|---|---|---|---|---|
| 1 | Dot press/lift | size 7->9px, `mt(-1px)` | 90ms, app `ease_out` | `pressed: Option<usize>` set on mouse-down; keyed `("press", i)` |
| 2 | Ghost chip (cursor still inside source) | `absolute().left/top` = cursor - grab, `shadow_md`, opacity .9 | no tween (1:1) | `cx.notify()` per tick; disappears when the tear-off spawns |
| 3 | Tear-off spawn | content: opacity 0->1, `mt -6->0` | 160ms, `ease_out` | keyed `("spawn", id)`. The OS window appears instantly. |
| 4 | Source dot collapse and reflow | slot width 16->0 | 120ms, `ease_out` | `removing: Option<usize>`; commit removal after a timer. `[UNVERIFIED]` visual smoothness |
| 5 | Drop-target glow | root `border_color(accent.opacity(a))`, `a` from `pulsating_between(.35, 1.0)` | 600ms loop while hovered; 180ms `ease_out` back | `.repeat()` keyed by hover generation |
| 6 | Merge pop (new dot in target) | size 0->7, opacity | 220ms, `ease_out_quint()` | keyed `("pop", note_id)` |
| 7 | Dragged window fade on merge | root opacity 1->0 | 140ms, `ease_in_out` | then `handle.update(cx, \|_, w, _\| w.remove_window())` from a timer. Save first. |

## 7. Pitfalls

1. **Re-entrancy in Hub.** Do not call `cx.open_window` (builds views that read the Hub), `WindowHandle::update` closures that read the Hub, or `Hub.read` inside `Hub.update`. Decide inside the update, act after it returns, from the timer loop (entity_map.rs:181-189).
2. **Self-update.** Inside a window's own event handler, `handle.update` on that window fails (app.rs:1366). Use `window.remove_window()` on `&mut Window` directly, or update the Entity.
3. **Global nesting** panics (app.rs:1539-1544). Prefer Entity.
4. **Focus.** `window.focus(&h)` is per window [window.rs:1386-1394]. OS focus follows the foreground HWND. Re-focus the editor in `cx.observe_window_activation` [app/context.rs:447-462]. `focus:false` does nothing on Windows (§4).
5. **Single-instance.** `FindWindowW(None, "Notes")` finds the first window with that title [win.rs:89]. Give every note window `TitlebarOptions.title = "Notes"` [windows/window.rs:385-392], or the lookup misses. It may also find a tear-off, which is acceptable. `set_window_title` [window.rs:1779] if needed.
6. **Topmost.** Per HWND [win.rs:30-46]. Apply to each window and to the tear-off at spawn.
7. **Debounced save.** `save_now` writes the whole `Store` from one window's copy (app.rs:246-251; store.rs:136-148). With N windows, the last writer erases the others' notes. Use one Hub and one debounce task (app.rs:254-259 pattern). Copy each note into the Hub on `Changed` (app.rs:184).
8. **Close paths.** X button runs `on_window_should_close` (app.rs:175-182). `remove_window` (merge, fade) does not. Save before removing. `on_window_closed` runs for both (app.rs:1378-1381).
9. **Bounds observers miss moves** (§3). Record bounds explicitly.
10. **Start-up** opens one window only (main.rs:45-69). Restore every saved window. Store is VERSION 3 (store.rs:10); v4 needs migration (see the existing v1/v2 migrate at store.rs:113-133).
11. **Note limit.** The request says max 9 notes per window. The code shows `MAX_DOTS = 7` (app.rs:44), which switches to "n/m" text above 7. Enforce the cap on merge: reject the drop and keep dragging.
12. **Last note in source.** Tearing off the only note leaves an empty window. Treat it as moving the whole window instead.
13. **Click vs press.** Dots use `on_click` (app.rs:485), which fires on button-up over the same element. Use `on_mouse_down` for press and drag start, and do not also switch on click.
14. **Logical storage.** `WinState` is logical (store.rs:50-58). Across DPI changes, restoring shifts positions. Store physical values per monitor, or re-clamp with the display list (main.rs:75-109).
15. **Cross-monitor DPI.** On WM_DPICHANGED gpui resizes the window itself [events.rs:775-800]. Expect a resize during drags across monitors. `[UNVERIFIED]` visual result.
16. **Lost capture.** gpui does not handle WM_CAPTURECHANGED. Polling avoids the problem (§2).
17. **Mixed windows crates.** gpui uses windows 0.57, the app uses 0.61. Do not pass HWNDs between them directly.

## 8. Recommended implementation outline

1. `Entity<Hub>` created in the run closure (`cx.new`, like main.rs:58). Holds `Vec<NoteWin{id, notes, active, theme, settings, bounds}>`, `HashMap<id, isize /*HWND*/ + WindowHandle<NotesApp>>`, the drag state and one save task.
2. Store v4: `windows: Vec<WinEntry>`. Migrate v3 to one entry. main.rs opens one window per entry.
3. `NotesApp::new(hub, id, window, cx)`: read its `NoteWin`, `cx.observe(&hub, |_,_,cx| cx.notify())`, and copy `editor.note()` into the Hub on `Changed`.
4. Dot: `on_mouse_down` calls `hub.begin_press(id, idx, cursor_phys)`. Starts the 8ms `cx.spawn` loop (§2b).
5. Each tick: `lbutton_down()` and `cursor_px()` inside `hub.update` only decide what to do; return the action.
6. Leave source rect (`outer_rect`) -> spawn outside the Hub update: `cx.open_window(WindowOptions{show:false, kind:Normal, titlebar:"Notes", window_min_size, window_bounds, ..})`, then `place_shown_topmost(hwnd, rect)`. Grab offset keeps the cursor on the same point of the window.
7. Following: `move_to(tear_off_hwnd, cursor - grab)` per tick (pure move, no resize).
8. Button-up: find target by `outer_rect` containing the cursor and count < 9. Merge: append note to target (`handle.update`), play pop and glow, then fade and `remove_window` the tear-off (save first). No target: `record_bounds` and `schedule_save`.
9. Apply always-on-top per HWND via `win::set_topmost`. Loop `cx.windows()` for a global setting.
10. `win::hwnd` made `pub(crate)`. Add `Win32_UI_Input_KeyboardAndMouse` (and `Win32_Graphics_Gdi` if clamping) to Cargo.toml features.
11. Keep the single-instance title "Notes" on every note window (win.rs:89).
12. Test list (all UNVERIFIED until run): capture behaviour and whether `WM_MOUSELEAVE` fires during a drag; focus steal on `show:true` vs `show:false`; viewport after `SetWindowPos` resize; `Opaque` vs `Transparent` root fade; release-exe DPI manifest; multi-monitor mixed-DPI drop positions.
