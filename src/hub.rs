//! Shared state for all note windows: the store, the window list, the dot drag and the updater.
//!
//! Every window keeps its own `WindowData` and pushes a copy here on each change, so the hub can
//! always save the complete state. The drag runs as a polling task (not window events): the
//! source window owns the mouse capture, so other windows never see the release.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext, AsyncApp, Bounds, Context, Entity, Pixels, Task, TitlebarOptions, WeakEntity,
    WindowBounds, WindowHandle, WindowOptions, point, px, size,
};

use crate::app::{COLLAPSED_H, MIN_W, NotesApp};
use crate::store::{DEFAULT_SIZE, MAX_NOTES, Settings, Store, WinState, WindowData};
use crate::{update, win};

const SAVE_DELAY: Duration = Duration::from_millis(400);
const TICK: Duration = Duration::from_millis(8);
/// Logical px the cursor must travel before a press becomes a drag.
const DRAG_START: f32 = 5.;
/// How long a merged-away window fades before it is removed.
pub const FADE: Duration = Duration::from_millis(120);
const SCREEN_MARGIN: f32 = 24.;
const CASCADE: f32 = 24.;
/// Where the cursor sits on a torn-off window (logical px from its top edge).
const GRAB_Y: f32 = 18.;

#[derive(Clone, Copy, PartialEq)]
pub enum Phase {
    /// Button down on a dot, not moved far enough yet.
    Pressed,
    /// Dragging a ghost chip inside the source window.
    Ghost,
    /// A whole window follows the cursor.
    Moving,
}

pub struct Drag {
    pub src: u64,
    pub idx: usize,
    pub phase: Phase,
    pub pressed_at: Instant,
    pub ghost_at: Instant,
    /// Physical screen px.
    pub cursor: (i32, i32),
    /// Window that would take the note if released now.
    pub hover: Option<u64>,
    scale: f32,
}

pub struct WinRef {
    pub id: u64,
    pub handle: WindowHandle<NotesApp>,
    pub hwnd: isize,
}

pub struct Hub {
    dir: PathBuf,
    /// Mirror of every window's data, kept current by the windows.
    pub store: Store,
    pub wins: Vec<WinRef>,
    next_id: u64,
    save: Option<Task<()>>,
    pub drag: Option<Drag>,
    pub update: update::Status,
    /// "Later" was clicked: no update card until the next launch.
    pub update_later: bool,
}

#[derive(Clone, Copy)]
pub enum Place {
    /// Restore the saved geometry of the window at this position in the store.
    Restore(usize),
    /// A torn-off window: shown at this outer rectangle (physical px), created on the display
    /// with this scale factor. A window created hidden has no usable size until it is set.
    Spawn {
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        scale: f32,
    },
}

impl Hub {
    pub fn new(dir: PathBuf, store: Store) -> Self {
        let next_id = store.windows.iter().map(|w| w.id).max().unwrap_or(0) + 1;
        Self {
            dir,
            store,
            wins: Vec::new(),
            next_id,
            save: None,
            drag: None,
            update: update::Status::default(),
            update_later: false,
        }
    }

    pub fn take_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub fn note_count(&self, id: u64) -> usize {
        self.store
            .windows
            .iter()
            .find(|w| w.id == id)
            .map_or(0, |w| w.notes.len())
    }

    pub fn is_first(&self, id: u64) -> bool {
        self.wins.first().is_some_and(|w| w.id == id)
    }

    /// A window changed: replace its mirror (or add it) and schedule a save.
    pub fn put(&mut self, data: WindowData, cx: &mut Context<Self>) {
        match self.store.windows.iter_mut().find(|w| w.id == data.id) {
            Some(slot) => *slot = data,
            None => self.store.windows.push(data),
        }
        self.schedule_save(cx);
    }

    /// Forget a window that is going away. The last window is never removed.
    pub fn remove(&mut self, id: u64) {
        if self.store.windows.len() > 1 {
            self.store.windows.retain(|w| w.id != id);
            self.wins.retain(|w| w.id != id);
        }
    }

    pub fn save_now(&mut self) {
        self.save = None;
        if let Err(e) = self.store.save(&self.dir) {
            eprintln!("notes: save failed: {e}");
        }
    }

    /// Debounced autosave; replacing the task cancels the pending one.
    pub fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, _| this.save_now()).ok();
        }));
    }

    /// Change a global setting and re-apply "always on top" to every window.
    pub fn change_settings(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        f(&mut self.store.settings);
        for w in &self.wins {
            win::set_topmost_hwnd(w.hwnd, self.store.settings.always_on_top);
        }
        self.schedule_save(cx);
        cx.notify();
    }

    /// Mouse went down on dot `idx` of window `src`: start the polling loop.
    pub fn begin_press(&mut self, src: u64, idx: usize, scale: f32, cx: &mut Context<Self>) {
        if self.drag.is_some() {
            return;
        }
        let now = Instant::now();
        self.drag = Some(Drag {
            src,
            idx,
            phase: Phase::Pressed,
            pressed_at: now,
            ghost_at: now,
            cursor: win::cursor_px().unwrap_or_default(),
            hover: None,
            scale,
        });
        cx.notify();
        cx.spawn(async move |hub, cx| {
            run_drag(&hub, cx).await;
            hub.update(cx, |h, cx| {
                h.drag = None;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn win(&self, id: u64) -> Option<(WindowHandle<NotesApp>, isize)> {
        self.wins
            .iter()
            .find(|w| w.id == id)
            .map(|w| (w.handle, w.hwnd))
    }

    /// The window under the cursor that could take a note, if any. A full window blocks the
    /// windows beneath it, so it yields `None`.
    fn target_at(&self, at: (i32, i32), dragged: u64) -> Option<u64> {
        let hwnds: Vec<isize> = self
            .wins
            .iter()
            .filter(|w| w.id != dragged)
            .map(|w| w.hwnd)
            .collect();
        let hit = win::topmost_at(&hwnds, at)?;
        let id = self.wins.iter().find(|w| w.hwnd == hit)?.id;
        (self.note_count(id) < MAX_NOTES).then_some(id)
    }

    fn set_drag(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Drag)) {
        if let Some(d) = &mut self.drag {
            f(d);
            cx.notify();
        }
    }
}

/// Squared distance; comparing against a squared threshold avoids a `sqrt` per tick.
fn dist2((ax, ay): (i32, i32), (bx, by): (i32, i32)) -> f32 {
    let (dx, dy) = ((ax - bx) as f32, (ay - by) as f32);
    dx * dx + dy * dy
}

/// The whole press -> ghost -> tear-off -> follow -> drop sequence. Hub borrows are short and
/// never held across `open_window` or window updates.
async fn run_drag(hub: &WeakEntity<Hub>, cx: &mut AsyncApp) -> Option<()> {
    let (src, idx, scale) = hub
        .read_with(cx, |h, _| h.drag.as_ref().map(|d| (d.src, d.idx, d.scale)))
        .ok()??;
    let (src_handle, src_hwnd) = hub.read_with(cx, |h, _| h.win(src)).ok()??;
    let start = win::cursor_px()?;
    // Press: wait for the threshold; a release first is a plain click.
    loop {
        cx.background_executor().timer(TICK).await;
        let p = win::cursor_px()?;
        if !win::lbutton_down() {
            src_handle
                .update(cx, |app, window, cx| app.switch_to(idx, window, cx))
                .ok();
            return Some(());
        }
        let threshold = DRAG_START * scale;
        if dist2(p, start) > threshold * threshold {
            break;
        }
        hub.update(cx, |h, cx| h.set_drag(cx, |d| d.cursor = p))
            .ok()?;
    }

    let (moving, moving_hwnd, grab) = if hub.read_with(cx, |h, _| h.note_count(src)).ok()? <= 1 {
        // A single note: the dot drags its whole window.
        let r = win::outer_rect(src_hwnd)?;
        let p = win::cursor_px()?;
        hub.update(cx, |h, cx| h.set_drag(cx, |d| d.phase = Phase::Moving))
            .ok()?;
        (src_handle, src_hwnd, (p.0 - r.left, p.1 - r.top))
    } else {
        hub.update(cx, |h, cx| {
            h.set_drag(cx, |d| {
                d.phase = Phase::Ghost;
                d.ghost_at = Instant::now();
            })
        })
        .ok()?;
        // Ghost: follow the cursor until it leaves the source window.
        let p = loop {
            cx.background_executor().timer(TICK).await;
            let p = win::cursor_px()?;
            if !win::lbutton_down() {
                return Some(());
            }
            hub.update(cx, |h, cx| h.set_drag(cx, |d| d.cursor = p))
                .ok()?;
            let r = win::outer_rect(src_hwnd)?;
            if !((r.left..r.right).contains(&p.0) && (r.top..r.bottom).contains(&p.1)) {
                break p;
            }
        };
        let (note, appearance, (w, h, cur_h)) = src_handle
            .update(cx, |app, window, cx| app.tear_note(idx, window, cx))
            .ok()?;
        let id = hub.update(cx, |h, _| h.take_id()).ok()?;
        let data = WindowData {
            id,
            notes: vec![note],
            active: 0,
            geometry: Some(WinState {
                x: 0.,
                y: 0.,
                w,
                h,
                collapsed: false,
                expanded_h: h,
            }),
            appearance,
        };
        // Same outer size as the source (which includes the invisible resize frame), at the
        // expanded height even if the source was collapsed.
        let r = win::outer_rect(src_hwnd)?;
        let (ow, oh) = (r.right - r.left, r.bottom - r.top);
        let oh = oh + ((h - cur_h) * scale).round() as i32;
        let grab = (ow / 2, (GRAB_Y * scale) as i32);
        let hub_entity = hub.upgrade()?;
        let place = Place::Spawn {
            x: p.0 - grab.0,
            y: p.1 - grab.1,
            w: ow,
            h: oh,
            scale,
        };
        let handle = cx
            .update(|cx| open_note_window(cx, &hub_entity, data, place))
            .ok()??;
        hub.update(cx, |h, cx| h.set_drag(cx, |d| d.phase = Phase::Moving))
            .ok()?;
        let hwnd = hub.read_with(cx, |h, _| h.win(id)).ok()??.1;
        (handle, hwnd, grab)
    };
    let moving_id = hub
        .read_with(cx, |h, _| {
            h.wins.iter().find(|w| w.hwnd == moving_hwnd).map(|w| w.id)
        })
        .ok()??;

    // Follow: the window sticks to the cursor, the drop target is re-evaluated each tick.
    let hover = loop {
        let p = win::cursor_px()?;
        win::move_to(moving_hwnd, p.0 - grab.0, p.1 - grab.1);
        let hover = hub
            .update(cx, |h, cx| {
                let hover = h.target_at(p, moving_id);
                if h.drag.as_ref().is_some_and(|d| d.hover != hover) {
                    h.set_drag(cx, |d| d.hover = hover);
                }
                hover
            })
            .ok()?;
        if !win::lbutton_down() {
            break hover;
        }
        cx.background_executor().timer(TICK).await;
    };

    match hover {
        Some(target) => {
            merge(hub, cx, moving_id, moving, target).await;
        }
        None => {
            moving
                .update(cx, |app, window, cx| app.settle(window, cx))
                .ok();
        }
    }
    Some(())
}

/// Move the dragged window's only note into `target`, fade the window out and remove it.
async fn merge(
    hub: &WeakEntity<Hub>,
    cx: &mut AsyncApp,
    dragged_id: u64,
    dragged: WindowHandle<NotesApp>,
    target: u64,
) -> Option<()> {
    let (target_handle, _) = hub.read_with(cx, |h, _| h.win(target)).ok()??;
    let note = dragged
        .update(cx, |app, _, cx| {
            app.begin_fade(cx);
            app.active_note(cx)
        })
        .ok()?;
    // Forget the dragged window first so no save ever holds the note twice.
    hub.update(cx, |h, _| h.remove(dragged_id)).ok()?;
    target_handle
        .update(cx, |app, window, cx| app.receive(note, window, cx))
        .ok();
    cx.background_executor().timer(FADE).await;
    hub.update(cx, |h, _| h.save_now()).ok();
    // Saved above, because `remove_window` skips the should-close hook.
    dragged
        .update(cx, |_, window, _| window.remove_window())
        .ok();
    Some(())
}

/// Logical bounds for window `index` of the store: saved geometry kept on its display, else a
/// cascade from the primary display's top-right.
fn initial_bounds(geometry: Option<WinState>, index: usize, cx: &App) -> Bounds<Pixels> {
    let (w, h) = geometry.map_or(DEFAULT_SIZE, |ws| {
        // Collapsed windows always reopen at the current collapsed height (it shrank in v0.4.1).
        let h = if ws.collapsed {
            COLLAPSED_H
        } else {
            ws.h.max(COLLAPSED_H)
        };
        (ws.w.max(MIN_W), h)
    });
    let window_size = size(px(w), px(h));
    if let Some(ws) = geometry {
        let grab = point(px(ws.x + 40.), px(ws.y + 15.));
        if let Some(area) = cx
            .displays()
            .iter()
            .map(|d| d.bounds())
            .find(|b| b.contains(&grab))
        {
            // Keep the whole window on the display it was last on.
            let x = px(ws.x)
                .min(area.right() - window_size.width)
                .max(area.left());
            let y = px(ws.y)
                .min(area.bottom() - window_size.height)
                .max(area.top());
            return Bounds::new(point(x, y), window_size);
        }
    }
    let shift = px(CASCADE * index as f32);
    match cx.primary_display() {
        Some(d) => {
            let area = d.bounds();
            let origin = point(
                area.right() - window_size.width - px(SCREEN_MARGIN) - shift,
                area.top() + px(SCREEN_MARGIN) + shift,
            );
            Bounds::new(origin, window_size)
        }
        None => Bounds::centered(None, window_size, cx),
    }
}

/// Open a note window for `data` and register it with the hub.
pub fn open_note_window(
    cx: &mut App,
    hub: &Entity<Hub>,
    data: WindowData,
    place: Place,
) -> Option<WindowHandle<NotesApp>> {
    let id = data.id;
    let spawned = matches!(place, Place::Spawn { .. });
    let bounds = match place {
        Place::Restore(i) => initial_bounds(data.geometry, i, cx),
        Place::Spawn { x, y, scale, .. } => {
            // Logical coordinates, so the window is created on the cursor's display and gets
            // that display's size; the exact position is set in physical px after creation.
            let g = data.geometry?;
            let origin = point(px(x as f32 / scale), px(y as f32 / scale));
            Bounds::new(origin, size(px(g.w), px(g.h)))
        }
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some("Notes".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        window_min_size: Some(size(px(MIN_W), px(COLLAPSED_H))),
        // `focus` is ignored on Windows; hidden-then-shown-without-activation is what works.
        show: !spawned,
        ..Default::default()
    };
    let hub_entity = hub.clone();
    let handle = match cx.open_window(options, move |window, cx| {
        cx.new(|cx| NotesApp::new(hub_entity, data, spawned, window, cx))
    }) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("notes: could not open window: {e}");
            return None;
        }
    };
    let on_top = hub.read(cx).store.settings.always_on_top;
    let hwnd = handle
        .update(cx, |_, window, _| {
            match place {
                Place::Restore(_) => {
                    win::place_client_origin(window, bounds.origin);
                    win::set_topmost(window, on_top);
                }
                Place::Spawn { x, y, w, h, .. } => {
                    if let Some(hwnd) = win::hwnd(window) {
                        win::show_at(hwnd, (x, y, w, h), on_top);
                    }
                }
            }
            let hwnd = win::hwnd(window);
            if let Some(h) = hwnd {
                win::no_maximize(h);
            }
            hwnd
        })
        .ok()??;
    hub.update(cx, |h, _| h.wins.push(WinRef { id, handle, hwnd }));
    Some(handle)
}
