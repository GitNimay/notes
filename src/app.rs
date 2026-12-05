//! Root view: titlebar, note dots, settings page, delete toast, collapse tween, autosave.

mod settings;
mod updates;

use std::borrow::Cow;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, App, AssetSource, Context, Entity, FocusHandle, Focusable,
    Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, ParentElement, Render,
    Result, SharedString, Stateful, StatefulInteractiveElement, Styled, Subscription, Task, Window,
    WindowControlArea, actions, div, prelude::*, px, rgb, size, svg,
};

use crate::editor::{Changed, Editor};
use crate::store::{NoteData, Settings, Store, WinState};
use crate::theme::{self, Theme};
use crate::update;
use crate::win;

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
/// Titlebar plus the 1px window border above and below.
pub const COLLAPSED_H: f32 = TITLEBAR_H + 2.;
pub const MIN_W: f32 = 260.;
/// Minimum height while expanded. The OS-level minimum is only `COLLAPSED_H`, because it also
/// applies to programmatic resizes and would otherwise block collapsing.
pub const MIN_H: f32 = 180.;
const MAX_DOTS: usize = 7;
const SAVE_DELAY: Duration = Duration::from_millis(400);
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

pub struct NotesApp {
    store: Store,
    dir: PathBuf,
    editor: Entity<Editor>,
    focus: FocusHandle,
    fonts: Vec<&'static str>,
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
    save: Option<Task<()>>,
    update: update::Status,
    /// "Later" was clicked: no card until the next launch.
    update_later: bool,
    _subs: Vec<Subscription>,
}

pub(crate) fn ease_out(t: f32) -> f32 {
    1. - (1. - t).powi(3)
}

impl NotesApp {
    pub fn new(
        mut store: Store,
        dir: PathBuf,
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
        if !fonts.contains(&store.settings.font.as_str()) {
            store.settings.font = FALLBACK_FONT.into();
        }
        store.settings.color = store.settings.color.min(theme::TEXT_COLOR_COUNT - 1);
        store.settings.theme = store.settings.theme.min(theme::THEME_COUNT - 1);
        store.settings.font_size = store.settings.font_size.clamp(*SIZES.start(), *SIZES.end());

        let note = store.notes[store.active].clone();
        let auto_list = store.settings.auto_list;
        let bg = rgb(theme::theme(store.settings.theme).bg).into();
        let editor = cx.new(|cx| Editor::new(&note, auto_list, bg, cx));
        let ws = store.window;
        let collapsed = ws.is_some_and(|w| w.collapsed);
        let expanded_h = ws.map_or(crate::store::DEFAULT_SIZE.1, |w| w.expanded_h);

        let this = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            this.update(cx, |this, cx| {
                this.record_bounds(window);
                this.save_now(cx);
            })
            .ok();
            true
        });
        let subs = vec![
            cx.subscribe(&editor, |this, _, _: &Changed, cx| this.schedule_save(cx)),
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.animating {
                    return;
                }
                let b = window.bounds();
                if !this.collapsed && b.size.height < px(MIN_H) {
                    window.resize(size(b.size.width, px(MIN_H)));
                } else {
                    this.record_bounds(window);
                    this.schedule_save(cx);
                }
            }),
        ];
        window.focus(&editor.focus_handle(cx));
        let mut app = Self {
            store,
            dir,
            editor,
            focus: cx.focus_handle(),
            fonts,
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
            save: None,
            update: update::Status::default(),
            update_later: false,
            _subs: subs,
        };
        app.start_update_loop(cx);
        app
    }

    fn record_bounds(&mut self, window: &Window) {
        let b = window.bounds();
        let h = f32::from(b.size.height);
        if !self.collapsed {
            self.expanded_h = h;
        }
        self.store.window = Some(WinState {
            x: f32::from(b.origin.x),
            y: f32::from(b.origin.y),
            w: f32::from(b.size.width),
            h,
            collapsed: self.collapsed,
            expanded_h: self.expanded_h,
        });
    }

    /// Copy the editor's live note into the store.
    fn sync(&mut self, cx: &App) {
        self.store.notes[self.store.active] = self.editor.read(cx).note();
    }

    fn save_now(&mut self, cx: &App) {
        self.sync(cx);
        if let Err(e) = self.store.save(&self.dir) {
            eprintln!("notes: save failed: {e}");
        }
    }

    /// Debounced autosave; replacing the task cancels the pending one.
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        self.save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            this.update(cx, |this, cx| this.save_now(cx)).ok();
        }));
    }

    fn show_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let note = self.store.notes[self.store.active].clone();
        self.editor.update(cx, |e, cx| e.load(&note, cx));
        self.settings_open = false;
        self.pane_gen += 1;
        window.focus(&self.editor.focus_handle(cx));
        self.schedule_save(cx);
        cx.notify();
    }

    fn switch_to(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        if i == self.store.active && !self.settings_open || i >= self.store.notes.len() {
            return;
        }
        self.sync(cx);
        self.store.active = i;
        self.show_note(window, cx);
    }

    fn new_note(&mut self, _: &NewNote, window: &mut Window, cx: &mut Context<Self>) {
        self.sync(cx);
        self.store.notes.push(NoteData::default());
        self.store.active = self.store.notes.len() - 1;
        self.show_note(window, cx);
    }

    fn step(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.store.notes.len() as isize;
        self.switch_to(
            (self.store.active as isize + delta).rem_euclid(n) as usize,
            window,
            cx,
        );
    }

    fn delete_note(&mut self, _: &DeleteNote, window: &mut Window, cx: &mut Context<Self>) {
        self.sync(cx);
        let index = self.store.active;
        let note = self.store.notes.remove(index);
        let was_last = self.store.notes.is_empty();
        if was_last {
            self.store.notes.push(NoteData::default());
        }
        self.store.active = index.min(self.store.notes.len() - 1);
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
            self.store.notes.clear();
        }
        let at = toast.index.min(self.store.notes.len());
        self.store.notes.insert(at, toast.note);
        self.store.active = at;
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
        self.save_now(cx);
        cx.quit();
    }

    fn change_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Settings),
    ) {
        f(&mut self.store.settings);
        let s = &self.store.settings;
        let auto_list = s.auto_list;
        let bg = rgb(self.theme().bg).into();
        self.editor.update(cx, |e, _| e.configure(auto_list, bg));
        win::set_topmost(window, s.always_on_top);
        self.schedule_save(cx);
        cx.notify();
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
                this.schedule_save(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn theme(&self) -> Theme {
        theme::theme(self.store.settings.theme)
    }

    /// Text color of the note: the theme ink or the chosen accent.
    fn ink(&self) -> Hsla {
        rgb(theme::text_color(&self.theme(), self.store.settings.color)).into()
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
        let notes = self.store.notes.len();
        let active = self.store.active;
        let t = self.theme();
        let accent = self.ink();
        let dim: Hsla = rgb(t.dim).into();
        let hover_only =
            |el: Stateful<gpui::Div>| el.opacity(0.).group_hover("titlebar", |s| s.opacity(1.));

        let dots = if notes <= MAX_DOTS {
            div()
                .flex()
                .items_center()
                .children((0..notes).map(|i| {
                    let color: Hsla = if i == active {
                        accent
                    } else {
                        rgb(t.faint).into()
                    };
                    div()
                        .id(("dot", i))
                        .w(px(16.))
                        .h(px(TITLEBAR_H))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.switch_to(i, window, cx);
                        }))
                        .child(div().size(px(7.)).rounded_full().bg(color))
                }))
                .into_any_element()
        } else {
            div()
                .px(px(4.))
                .text_size(px(12.))
                .text_color(dim)
                .child(format!("{}/{}", active + 1, notes))
                .into_any_element()
        };

        div()
            .group("titlebar")
            .h(px(TITLEBAR_H))
            .flex_none()
            .flex()
            .items_center()
            .child(
                div()
                    .flex_1()
                    .h_full()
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
                div()
                    .flex()
                    .items_center()
                    .pr(px(6.))
                    .child(
                        hover_only(Self::icon_button("trash", "icons/trash.svg", dim, t.tint))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.delete_note(&DeleteNote, window, cx)
                            })),
                    )
                    .child(
                        hover_only(Self::icon_button("plus", "icons/plus.svg", dim, t.tint))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.new_note(&NewNote, window, cx)
                            })),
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
        let s = &self.store.settings;
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .font_family(s.font.clone())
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
        let pane = if self.settings_open {
            self.settings_pane(window, cx)
                .with_animation(
                    ("pane", self.pane_gen),
                    Animation::new(Duration::from_millis(160)).with_easing(ease_out),
                    |el, t| el.opacity(t).mt(px(8. * (1. - t))),
                )
                .into_any_element()
        } else if self.pane_gen > 0 {
            self.note_pane()
                .with_animation(
                    ("pane", self.pane_gen),
                    Animation::new(Duration::from_millis(100)).with_easing(ease_out),
                    |el, t| el.opacity(0.3 + 0.7 * t),
                )
                .into_any_element()
        } else {
            self.note_pane().into_any_element()
        };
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
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(rgb(t.bg))
            .border_1()
            .border_color(rgb(t.border))
            .child(self.titlebar(cx))
            .when(!self.body_hidden, |d| d.child(pane))
            .children(self.update_card(cx))
            .children(self.toast(cx))
    }
}
