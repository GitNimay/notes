//! One note window: titlebar with note dots, settings page, delete toast, collapse tween, and
//! the tear-off visuals (ghost chip, drop-target glow, spawn/fade/pop animations).

mod settings;
mod updates;

use std::borrow::Cow;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, App, AssetSource, Context, Entity, FocusHandle, Focusable,
    Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Render,
    Result, SharedString, Stateful, StatefulInteractiveElement, Styled, Subscription, Window,
    WindowControlArea, actions, div, prelude::*, px, rgb, size, svg,
};

use crate::editor::{Changed, Editor};
use crate::hub::{FADE, Hub, Phase};
use crate::store::{Appearance, MAX_NOTES, NoteData, Settings, WinState, WindowData};
use crate::theme::{self, Theme};

actions!(
    app,
    [
        NewNote,
        DeleteNote,
        NextNote,
        PrevNote,
        ToggleSettings,
        CloseSettings,
        UndoDelete,
        Quit
    ]
);

pub const TITLEBAR_H: f32 = 36.;
/// The slimmer titlebar of a collapsed note.
const COLLAPSED_BAR_H: f32 = 30.;
/// Collapsed titlebar plus the 1px window border above and below.
pub const COLLAPSED_H: f32 = COLLAPSED_BAR_H + 2.;
pub const MIN_W: f32 = 260.;
/// Minimum height while expanded. The OS-level minimum is only `COLLAPSED_H`, because it also
/// applies to programmatic resizes and would otherwise block collapsing.
pub const MIN_H: f32 = 180.;
/// Width of one note dot's slot in the titlebar (nine fit beside the buttons at minimum width).
const DOT_SLOT: f32 = 14.;
const TOAST_TIME: Duration = Duration::from_secs(5);
const COLLAPSE_TIME: f32 = 0.16;

/// (family, bundled with the app). Non-bundled fonts are only offered when installed.
const FONTS: [(&str, bool); 12] = [
    ("Segoe UI", false),
    ("Inter", true),
    ("JetBrains Mono", true),
    ("Arial", false),
    ("Calibri", false),
    ("Verdana", false),
    ("Georgia", false),
    ("Times New Roman", false),
    ("Cascadia Code", false),
    ("Consolas", false),
    ("Comic Sans MS", false),
    ("Candara", false),
];
const FALLBACK_FONT: &str = "Segoe UI";
const SIZES: std::ops::RangeInclusive<u32> = 12..=26;

/// Static Regular + Bold faces of the bundled families (SIL OFL, see assets/fonts).
const BUNDLED_FONTS: [&[u8]; 4] = [
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Bold.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf"),
    include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf"),
];

pub fn register_fonts(cx: &App) {
    let fonts = BUNDLED_FONTS.iter().map(|b| Cow::Borrowed(*b)).collect();
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("notes: could not load bundled fonts: {e}");
    }
}

/// Embedded SVG icons (14-unit grid, 1.5 stroke).
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let bytes: &'static [u8] = match path {
            "icons/plus.svg" => include_bytes!("../assets/icons/plus.svg"),
            "icons/minus.svg" => include_bytes!("../assets/icons/minus.svg"),
            "icons/chevron.svg" => include_bytes!("../assets/icons/chevron.svg"),
            "icons/check.svg" => include_bytes!("../assets/icons/check.svg"),
            "icons/check-bold.svg" => include_bytes!("../assets/icons/check-bold.svg"),
            "icons/trash.svg" => include_bytes!("../assets/icons/trash.svg"),
            "icons/settings.svg" => include_bytes!("../assets/icons/settings.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

struct Toast {
    id: usize,
    note: NoteData,
    index: usize,
    /// The deleted note was the only one, so an empty note took its place.
    was_last: bool,
}

/// Fraction (0..=1) of a `ms` animation that has run since `since`.
fn prog(since: Instant, ms: f32) -> f32 {
    (since.elapsed().as_secs_f32() * 1000. / ms).min(1.)
}

pub struct NotesApp {
    hub: Entity<Hub>,
    data: WindowData,
    editor: Entity<Editor>,
    focus: FocusHandle,
    fonts: Vec<&'static str>,
    /// Derived from `data.appearance` and refreshed only when it changes, so a render does not
    /// re-derive the theme/accent or re-allocate the font name each frame.
    theme_cache: Theme,
    ink_rgb: u32,
    ink_color: Hsla,
    font_shared: SharedString,
    font_menu: bool,
    menu_gen: usize,
    /// When the font menu last closed by clicking outside it (see `toggle_font_menu`).
    menu_closed: Instant,
    settings_open: bool,
    /// Bumped on every pane change; restarts the pane animation.
    pane_gen: usize,
    collapsed: bool,
    /// Body is only dropped once the collapse tween has finished.
    body_hidden: bool,
    animating: bool,
    expanded_h: f32,
    toast: Option<Toast>,
    toast_count: usize,
    /// Created by a tear-off: fade and slide the content in.
    born: Option<Instant>,
    /// Content fades out (merged away or closing).
    fade: Option<Instant>,
    /// Drop-target highlight and when it last switched.
    glow_on: bool,
    glow_since: Instant,
    /// A dot that just arrived by merge pops in.
    pop: Option<(usize, Instant)>,
    /// A dot slot that is collapsing after a tear-off: (index, generation).
    gap: Option<(usize, usize)>,
    /// This window was part of the last drag redraw (so it redraws once more when it ends).
    drag_view: bool,
    _subs: Vec<Subscription>,
}

pub(crate) fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

impl NotesApp {
    pub fn new(
        hub: Entity<Hub>,
        mut data: WindowData,
        spawned: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let installed = cx.text_system().all_font_names();
        let fonts: Vec<&'static str> = FONTS
            .into_iter()
            .filter(|(f, bundled)| {
                *bundled || *f == FALLBACK_FONT || installed.iter().any(|n| n == f)
            })
            .map(|(f, _)| f)
            .collect();
        let look = &mut data.appearance;
        if !fonts.contains(&look.font.as_str()) {
            look.font = FALLBACK_FONT.into();
        }
        look.color = look.color.min(theme::TEXT_COLOR_COUNT - 1);
        look.theme = look.theme.min(theme::THEME_COUNT - 1);
        look.font_size = look.font_size.clamp(*SIZES.start(), *SIZES.end());

        let theme_cache = theme::theme(data.appearance.theme);
        let ink_rgb = theme::text_color(&theme_cache, data.appearance.color);
        let font_shared = SharedString::from(data.appearance.font.clone());
        let note = data.notes[data.active].clone();
        let auto_list = hub.read(cx).store.settings.auto_list;
        let bg = rgb(theme_cache.bg).into();
        let editor = cx.new(|cx| Editor::new(&note, auto_list, bg, cx));
        let ws = data.geometry;
        let collapsed = ws.is_some_and(|w| w.collapsed);
        let expanded_h = ws.map_or(crate::store::DEFAULT_SIZE.1, |w| w.expanded_h);

        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            // Closing any window saves every window and ends the app.
            this.update(cx, |this, cx| {
                this.record_bounds(window);
                this.flush(cx);
            })
            .ok();
            cx.quit();
            true
        });
        let subs = vec![
            cx.subscribe(&editor, |this, _, _: &Changed, cx| this.publish(cx)),
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.animating {
                    return;
                }
                let b = window.bounds();
                if !this.collapsed && b.size.height < px(MIN_H) {
                    window.resize(size(b.size.width, px(MIN_H)));
                } else {
                    this.record_bounds(window);
                    this.publish(cx);
                }
            }),
            cx.observe(&hub, |this, hub, cx| {
                let (auto_list, dragging, drag_active) = {
                    let h = hub.read(cx);
                    let id = this.data.id;
                    let involved = h
                        .drag
                        .as_ref()
                        .is_some_and(|d| d.src == id || d.hover == Some(id));
                    (h.store.settings.auto_list, involved, h.drag.is_none())
                };
                let bg = rgb(this.theme().bg).into();
                this.editor.update(cx, |e, _| e.configure(auto_list, bg));
                if dragging || this.drag_view || drag_active {
                    this.drag_view = dragging;
                    cx.notify();
                }
            }),
        ];
        window.focus(&editor.focus_handle(cx));
        let mut app = Self {
            hub,
            data,
            editor,
            focus: cx.focus_handle(),
            fonts,
            theme_cache,
            ink_rgb,
            ink_color: rgb(ink_rgb).into(),
            font_shared,
            font_menu: false,
            menu_gen: 0,
            menu_closed: Instant::now(),
            settings_open: false,
            pane_gen: 0,
            collapsed,
            body_hidden: collapsed,
            animating: false,
            expanded_h,
            toast: None,
            toast_count: 0,
            born: spawned.then(Instant::now),
            fade: None,
            glow_on: false,
            glow_since: Instant::now() - Duration::from_secs(1),
            pop: None,
            gap: None,
            drag_view: false,
            _subs: subs,
        };
        if spawned {
            app.publish(cx);
        }
        app
    }

    fn record_bounds(&mut self, window: &Window) {
        let b = window.bounds();
        let h = f32::from(b.size.height);
        if !self.collapsed {
            self.expanded_h = h;
        }
        self.data.geometry = Some(WinState {
            x: f32::from(b.origin.x),
            y: f32::from(b.origin.y),
            w: f32::from(b.size.width),
            h,
            collapsed: self.collapsed,
            expanded_h: self.expanded_h,
        });
    }

    /// Copy the editor's live note into this window's data.
    fn sync(&mut self, cx: &App) {
        self.data.notes[self.data.active] = self.editor.read(cx).note();
    }

    /// Push this window's data to the hub (which debounces the save).
    fn publish(&mut self, cx: &mut Context<Self>) {
        self.sync(cx);
        let data = self.data.clone();
        self.hub.update(cx, |h, cx| h.put(data, cx));
    }

    /// Publish and write the hub's complete state to disk now.
    fn flush(&mut self, cx: &mut Context<Self>) {
        self.publish(cx);
        self.hub.update(cx, |h, _| h.save_now());
    }

    pub fn active_note(&mut self, cx: &App) -> NoteData {
        self.sync(cx);
        self.data.notes[self.data.active].clone()
    }

    /// A drag ended on this window: remember where it is.
    pub fn settle(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.record_bounds(window);
        self.flush(cx);
    }

    pub fn begin_fade(&mut self, cx: &mut Context<Self>) {
        self.fade = Some(Instant::now());
        cx.notify();
    }

    /// Remove note `idx` for a tear-off; returns it with this window's look and size.
    pub fn tear_note(
        &mut self,
        idx: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (NoteData, Appearance, (f32, f32, f32)) {
        self.sync(cx);
        let note = self.data.notes.remove(idx);
        let was_active = idx == self.data.active;
        if idx < self.data.active {
            self.data.active -= 1;
        }
        self.data.active = self.data.active.min(self.data.notes.len() - 1);
        self.toast_count += 1;
        self.gap = Some((idx, self.toast_count));
        let b = window.bounds();
        let h = if self.collapsed {
            self.expanded_h
        } else {
            f32::from(b.size.height)
        };
        if was_active {
            self.show_note(window, cx);
        } else {
            self.publish(cx);
            cx.notify();
        }
        (
            note,
            self.data.appearance.clone(),
            (f32::from(b.size.width), h, f32::from(b.size.height)),
        )
    }

    /// Take a note dropped on this window; it becomes the active note.
    pub fn receive(&mut self, note: NoteData, window: &mut Window, cx: &mut Context<Self>) {
        if self.data.notes.len() >= MAX_NOTES {
            return;
        }
        self.sync(cx);
        self.data.notes.push(note);
        self.data.active = self.data.notes.len() - 1;
        self.pop = Some((self.data.active, Instant::now()));
        self.show_note(window, cx);
    }

    fn show_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.data.notes[self.data.active].clone();
        self.editor.update(cx, |e, cx| e.load(&note, cx));
        self.settings_open = false;
        self.pane_gen += 1;
        window.focus(&self.editor.focus_handle(cx));
        self.publish(cx);
        cx.notify();
    }

    pub fn switch_to(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i == self.data.active && !self.settings_open || i >= self.data.notes.len() {
            return;
        }
        self.sync(cx);
        self.data.active = i;
        self.show_note(window, cx);
    }

    fn new_note(&mut self, _: &NewNote, window: &mut Window, cx: &mut Context<Self>) {
        if self.data.notes.len() >= MAX_NOTES {
            return;
        }
        self.sync(cx);
        self.data.notes.push(NoteData::default());
        self.data.active = self.data.notes.len() - 1;
        self.show_note(window, cx);
    }

    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.data.notes.len() as isize;
        self.switch_to(
            (self.data.active as isize + delta).rem_euclid(n) as usize,
            window,
            cx,
        );
    }

    /// Fade this window out and close it (its last note was deleted).
    fn close_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_fade(cx);
        let (hub, id) = (self.hub.clone(), self.data.id);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FADE).await;
            this.update_in(cx, |_, window, cx| {
                hub.update(cx, |h, _| {
                    h.remove(id);
                    h.save_now();
                });
                window.remove_window();
            })
            .ok();
        })
        .detach();
    }

    fn delete_note(&mut self, _: &DeleteNote, window: &mut Window, cx: &mut Context<Self>) {
        if self.data.notes.len() == 1 && self.hub.read(cx).wins.len() > 1 {
            return self.close_window(window, cx);
        }
        self.sync(cx);
        let index = self.data.active;
        let note = self.data.notes.remove(index);
        let was_last = self.data.notes.is_empty();
        if was_last {
            self.data.notes.push(NoteData::default());
        }
        self.data.active = index.min(self.data.notes.len() - 1);
        self.toast_count += 1;
        let id = self.toast_count;
        self.toast = Some(Toast {
            id,
            note,
            index,
            was_last,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_TIME).await;
            this.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|t| t.id == id) {
                    this.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        self.show_note(window, cx);
    }

    fn undo_delete(&mut self, _: &UndoDelete, window: &mut Window, cx: &mut Context<Self>) {
        let Some(toast) = self.toast.take() else {
            return;
        };
        self.sync(cx);
        if toast.was_last {
            self.data.notes.clear();
        }
        let at = toast.index.min(self.data.notes.len());
        self.data.notes.insert(at, toast.note);
        self.data.active = at;
        self.show_note(window, cx);
    }

    fn toggle_settings(&mut self, _: &ToggleSettings, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = !self.settings_open;
        self.font_menu = false;
        self.pane_gen += 1;
        if self.settings_open {
            window.focus(&self.focus);
        } else {
            window.focus(&self.editor.focus_handle(cx));
        }
        cx.notify();
    }

    fn close_settings(&mut self, _: &CloseSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.font_menu {
            self.font_menu = false;
            cx.notify();
        } else if self.settings_open {
            self.toggle_settings(&ToggleSettings, window, cx);
        }
    }

    fn quit(&mut self, cx: &mut Context<Self>) {
        self.flush(cx);
        cx.quit();
    }

    /// Edit this window's look.
    fn change_appearance(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Appearance)) {
        f(&mut self.data.appearance);
        self.refresh_look();
        let auto_list = self.hub.read(cx).store.settings.auto_list;
        let bg = rgb(self.theme().bg).into();
        self.editor.update(cx, |e, _| e.configure(auto_list, bg));
        self.publish(cx);
        cx.notify();
    }

    /// Edit a setting shared by every window.
    fn change_global(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        self.hub.update(cx, |h, cx| h.change_settings(cx, f));
    }

    /// Double-click on the titlebar: tween the window height between full and titlebar-only.
    fn toggle_collapse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.animating {
            return;
        }
        let bounds = window.bounds();
        let (from, w) = (f32::from(bounds.size.height), bounds.size.width);
        let to = if self.collapsed {
            self.body_hidden = false;
            self.expanded_h
        } else {
            self.expanded_h = from;
            COLLAPSED_H
        };
        self.collapsed = !self.collapsed;
        self.animating = true;
        cx.spawn_in(window, async move |this, cx| {
            let start = Instant::now();
            loop {
                let t = (start.elapsed().as_secs_f32() / COLLAPSE_TIME).min(1.);
                let h = from + (to - from) * ease_out(t);
                if cx
                    .update(|window, _| window.resize(size(w, px(h))))
                    .is_err()
                    || t >= 1.
                {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
            }
            this.update_in(cx, |this, window, cx| {
                this.animating = false;
                this.body_hidden = this.collapsed;
                this.record_bounds(window);
                if !this.collapsed && !this.settings_open {
                    window.focus(&this.editor.focus_handle(cx));
                }
                this.publish(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Recompute the cached look; call after `data.appearance` changes.
    fn refresh_look(&mut self) {
        let t = theme::theme(self.data.appearance.theme);
        self.theme_cache = t;
        self.ink_rgb = theme::text_color(&t, self.data.appearance.color);
        self.ink_color = rgb(self.ink_rgb).into();
        self.font_shared = SharedString::from(self.data.appearance.font.clone());
    }

    fn theme(&self) -> Theme {
        self.theme_cache
    }

    /// Text color of the note: the theme ink or the chosen accent.
    fn ink(&self) -> Hsla {
        self.ink_color
    }

    fn icon_button(
        id: &'static str,
        icon: &'static str,
        color: Hsla,
        hover: u32,
    ) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .size(px(28.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(6.))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(hover)))
            .child(svg().path(icon).size(px(16.)).text_color(color))
    }

    fn titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let notes = self.data.notes.len();
        let active = self.data.active;
        let t = self.theme();
        let accent = self.ink();
        let dim: Hsla = rgb(t.dim).into();
        let hover_only =
            |el: Stateful<gpui::Div>| el.opacity(0.).group_hover("titlebar", |s| s.opacity(1.));
        // Collapsed, the bar is just the note's first line; every control waits for hover.
        let collapsed = self.collapsed;
        let bar_h = if collapsed {
            COLLAPSED_BAR_H
        } else {
            TITLEBAR_H
        };
        let id = self.data.id;
        // (dot index, phase, press time) while one of this window's dots is being dragged.
        let press = self
            .hub
            .read(cx)
            .drag
            .as_ref()
            .filter(|d| d.src == id)
            .map(|d| (d.idx, d.phase, d.pressed_at));
        let dot_size = |i: usize| -> f32 {
            if let Some((idx, phase, at)) = press
                && idx == i
                && phase != Phase::Moving
            {
                return 7. + 3. * ease_out(prog(at, 80.));
            }
            match self.pop {
                // 0 -> 10 -> 7
                Some((idx, at)) if idx == i => {
                    let p = prog(at, 160.);
                    if p < 0.5 {
                        10. * ease_out(p / 0.5)
                    } else {
                        10. - 3. * ease_out((p - 0.5) / 0.5)
                    }
                }
                _ => 7.,
            }
        };
        let gap = |g: usize| {
            div().flex_none().h(px(bar_h)).with_animation(
                ("gap", g),
                Animation::new(Duration::from_millis(120)).with_easing(ease_out),
                |el, t| el.w(px(DOT_SLOT * (1. - t))),
            )
        };

        let mut dots = div().flex().items_center();
        for i in 0..notes {
            if let Some((at, g)) = self.gap
                && at == i
            {
                dots = dots.child(gap(g));
            }
            let color: Hsla = if i == active {
                accent
            } else {
                rgb(t.faint).into()
            };
            let ghosted = press.is_some_and(|(idx, phase, _)| idx == i && phase == Phase::Ghost);
            dots = dots.child(
                div()
                    .id(("dot", i))
                    .w(px(DOT_SLOT))
                    .h(px(bar_h))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            let (id, scale) = (this.data.id, window.scale_factor());
                            this.hub.update(cx, |h, cx| h.begin_press(id, i, scale, cx));
                        }),
                    )
                    .child(
                        div()
                            .size(px(dot_size(i)))
                            .rounded_full()
                            .bg(color)
                            .opacity(if ghosted { 0.3 } else { 1. }),
                    ),
            );
        }
        if let Some((at, g)) = self.gap
            && at >= notes
        {
            dots = dots.child(gap(g));
        }
        let full = notes >= MAX_NOTES;

        let preview = collapsed.then(|| {
            let text = self.data.notes[active]
                .text
                .lines()
                .find(|l| !l.trim().is_empty());
            div()
                .pl(px(12.))
                .text_size(px(13.))
                .font_family(self.data.appearance.font.clone())
                .text_color(dim)
                .truncate()
                .child(text.unwrap_or("").trim().to_string())
        });
        let controls = div().flex().items_center().pr(px(6.)).when(collapsed, |d| {
            d.opacity(0.).group_hover("titlebar", |s| s.opacity(1.))
        });

        div()
            .group("titlebar")
            .h(px(bar_h))
            .flex_none()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .children(preview)
                    .window_control_area(WindowControlArea::Drag)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, window, cx| {
                            if e.click_count == 2 {
                                // Stops Windows from treating the double-click as "maximize".
                                cx.stop_propagation();
                                this.toggle_collapse(window, cx);
                            }
                        }),
                    ),
            )
            .child(
                controls
                    .child(
                        hover_only(Self::icon_button("trash", "icons/trash.svg", dim, t.tint))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.delete_note(&DeleteNote, window, cx)
                            })),
                    )
                    .child(
                        // At the cap the plus is dimmed and has no hover feedback.
                        hover_only(Self::icon_button(
                            "plus",
                            "icons/plus.svg",
                            if full { rgb(t.faint).into() } else { dim },
                            if full { t.bg } else { t.tint },
                        ))
                        .on_click(
                            cx.listener(|this, _, window, cx| this.new_note(&NewNote, window, cx)),
                        ),
                    )
                    .child(dots)
                    .child(
                        Self::icon_button(
                            "settings",
                            "icons/settings.svg",
                            if self.settings_open { accent } else { dim },
                            t.tint,
                        )
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_settings(&ToggleSettings, window, cx);
                        })),
                    ),
            )
    }

    fn note_pane(&self) -> gpui::Div {
        let s = &self.data.appearance;
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .font_family(self.font_shared.clone())
            .text_size(px(s.font_size as f32))
            .line_height(px((s.font_size as f32 * 1.5).round()))
            .text_color(self.ink())
            .child(self.editor.clone())
    }

    fn toast(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let toast = self.toast.as_ref()?;
        let t = self.theme();
        let pill = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .h(px(32.))
            .rounded(px(8.))
            .bg(rgb(t.tint))
            .border_1()
            .border_color(rgb(t.border))
            .text_size(px(13.))
            .text_color(rgb(t.ink))
            .child("Note deleted")
            .child(div().text_color(rgb(t.dim)).child("·"))
            .child(
                div()
                    .id("undo")
                    .cursor_pointer()
                    .text_color(self.ink())
                    .child("Undo")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.undo_delete(&UndoDelete, window, cx);
                    })),
            )
            .with_animation(
                ("toast", toast.id),
                Animation::new(Duration::from_millis(140)).with_easing(ease_out),
                |el, t| el.opacity(t).mb(px(-6. * (1. - t))),
            );
        Some(
            div()
                .absolute()
                .bottom(px(14.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(pill)
                .into_any_element(),
        )
    }
}

impl Render for NotesApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        // A collapsed window drops the pane below, so do not build it at all.
        let pane: Option<AnyElement> = if self.body_hidden {
            None
        } else if self.settings_open {
            Some(
                self.settings_pane(window, cx)
                    .with_animation(
                        ("pane", self.pane_gen),
                        Animation::new(Duration::from_millis(160)).with_easing(ease_out),
                        |el, t| el.opacity(t).mt(px(8. * (1. - t))),
                    )
                    .into_any_element(),
            )
        } else if self.pane_gen > 0 {
            Some(
                self.note_pane()
                    .with_animation(
                        ("pane", self.pane_gen),
                        Animation::new(Duration::from_millis(100)).with_easing(ease_out),
                        |el, t| el.opacity(0.3 + 0.7 * t),
                    )
                    .into_any_element(),
            )
        } else {
            Some(self.note_pane().into_any_element())
        };

        // Time-driven visuals: all of these are plain functions of elapsed time, and a frame is
        // requested only while one of them is still running.
        let id = self.data.id;
        let (hover, ghost, pressing) = {
            let d = self.hub.read(cx).drag.as_ref();
            let mine = d.filter(|d| d.src == id);
            (
                d.is_some_and(|d| d.hover == Some(id)),
                mine.filter(|d| d.phase == Phase::Ghost)
                    .map(|d| (d.idx, d.cursor, d.ghost_at)),
                mine.is_some_and(|d| d.phase == Phase::Pressed && prog(d.pressed_at, 80.) < 1.),
            )
        };
        if hover != self.glow_on {
            self.glow_on = hover;
            self.glow_since = Instant::now();
        }
        let glow_p = prog(self.glow_since, 100.);
        let glow = if self.glow_on {
            ease_out(glow_p)
        } else {
            1. - ease_out(glow_p)
        };
        let (mut opacity, mut slide) = (1., 0.);
        let mut busy = glow_p < 1. || pressing;
        if let Some(at) = self.born {
            let p = prog(at, 160.);
            opacity = ease_out(p);
            slide = 6. * (1. - ease_out(p));
            busy |= p < 1.;
        }
        if let Some(at) = self.fade {
            let p = prog(at, FADE.as_secs_f32() * 1000.);
            opacity *= 1. - p;
            busy |= p < 1.;
        }
        if let Some((_, at)) = self.pop {
            busy |= prog(at, 160.) < 1.;
        }
        if let Some((_, _, at)) = ghost {
            busy |= prog(at, 100.) < 1.;
        }
        if busy {
            window.request_animation_frame();
        }
        let ghost_chip = ghost.map(|(idx, cursor, at)| {
            let scale = window.scale_factor();
            let o = window.bounds().origin;
            let x = cursor.0 as f32 / scale - f32::from(o.x);
            let y = cursor.1 as f32 / scale - f32::from(o.y);
            let text = self
                .data
                .notes
                .get(idx)
                .map_or(String::new(), |n| chip_text(&n.text));
            div()
                .absolute()
                .left(px(x - 60.))
                .top(px(y - 14.))
                .w(px(120.))
                .h(px(28.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .bg(rgb(t.tint))
                .border_1()
                .border_color(rgb(t.border))
                .shadow_md()
                .text_size(px(12.))
                .text_color(self.ink())
                .overflow_hidden()
                .opacity(ease_out(prog(at, 100.)))
                .child(text)
        });

        div()
            // No `track_focus` here: a focusable ancestor calls `prevent_default` on every
            // mouse-down, which makes gpui skip DefWindowProc and breaks titlebar dragging.
            .key_context("Notes")
            .on_action(cx.listener(Self::new_note))
            .on_action(cx.listener(Self::delete_note))
            .on_action(cx.listener(|this, _: &NextNote, window, cx| this.step(1, window, cx)))
            .on_action(cx.listener(|this, _: &PrevNote, window, cx| this.step(-1, window, cx)))
            .on_action(cx.listener(Self::toggle_settings))
            .on_action(cx.listener(Self::close_settings))
            .on_action(cx.listener(Self::undo_delete))
            .on_action(cx.listener(|this, _: &Quit, _, cx| this.quit(cx)))
            .size_full()
            .overflow_hidden()
            .bg(rgb(theme::mix(t.bg, self.ink_rgb, 0.07 * glow)))
            .border_1()
            .border_color(rgb(t.border))
            .child(
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .opacity(opacity)
                    .mt(px(slide))
                    .child(self.titlebar(cx))
                    .children(pane)
                    .children(self.update_card(cx))
                    .children(self.toast(cx)),
            )
            .when(glow > 0., |d| {
                d.child(
                    div()
                        .absolute()
                        // Without an inset, absolute children sit at their flow position,
                        // i.e. below the full-height content and off-screen.
                        .top_0()
                        .left_0()
                        .size_full()
                        .border_2()
                        .border_color(self.ink_color.opacity(0.9 * glow)),
                )
            })
            .children(ghost_chip)
    }
}

/// First non-empty line of a note, short enough for the drag chip.
fn chip_text(text: &str) -> String {
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("Empty note")
        .trim();
    if line.chars().count() > 18 {
        format!("{}…", line.chars().take(17).collect::<String>())
    } else {
        line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::chip_text;

    #[test]
    fn chip_shows_first_line_truncated() {
        assert_eq!(chip_text("\n  hello\nworld"), "hello");
        assert_eq!(chip_text(""), "Empty note");
        assert_eq!(
            chip_text("abcdefghijklmnopqrstuvwxyz"),
            "abcdefghijklmnopq…"
        );
    }
}
