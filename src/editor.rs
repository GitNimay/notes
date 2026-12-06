//! Multi-line text editor element: input handling, layout, painting, scrolling.
//! Pattern from gpui's `examples/input.rs`, extended for wrapped multi-line text and bold runs.

use std::ops::Range;
use std::time::{Duration, Instant};

use gpui::{
    App, BorderStyle, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font,
    FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId, KeyBinding,
    LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render,
    ScrollWheelEvent, SharedString, Style, Task, TextAlign, TextRun, TransformationMatrix,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*, px,
    quad, relative, size,
};

use crate::app::ease_out;
use crate::doc::{self, Doc, ListEnter, MARKER_LEN};
use crate::store::NoteData;

actions!(
    editor,
    [
        Backspace,
        Delete,
        DeleteWordLeft,
        DeleteWordRight,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        WordLeft,
        WordRight,
        SelectWordLeft,
        SelectWordRight,
        Home,
        End,
        SelectHome,
        SelectEnd,
        SelectAll,
        Copy,
        Cut,
        Paste,
        Enter,
        Undo,
        Redo,
        ToggleBold,
        ConvertCheckboxes,
        ToggleDone,
    ]
);

const CONTEXT: &str = "Editor";
const CARET_BLINK: Duration = Duration::from_millis(500);
const CHECK_MS: f32 = 180.;
const UNCHECK_MS: f32 = 120.;
/// Struck-through and ticked text fades to this fraction of full opacity.
const DONE_ALPHA: f32 = 0.5;
/// Extra highlight width after a selected line break.
const NEWLINE_PAD: Pixels = px(4.);

pub fn bind_keys(cx: &mut App) {
    let ctx = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, ctx),
        KeyBinding::new("delete", Delete, ctx),
        KeyBinding::new("secondary-backspace", DeleteWordLeft, ctx),
        KeyBinding::new("secondary-delete", DeleteWordRight, ctx),
        KeyBinding::new("left", Left, ctx),
        KeyBinding::new("right", Right, ctx),
        KeyBinding::new("up", Up, ctx),
        KeyBinding::new("down", Down, ctx),
        KeyBinding::new("shift-left", SelectLeft, ctx),
        KeyBinding::new("shift-right", SelectRight, ctx),
        KeyBinding::new("shift-up", SelectUp, ctx),
        KeyBinding::new("shift-down", SelectDown, ctx),
        KeyBinding::new("secondary-left", WordLeft, ctx),
        KeyBinding::new("secondary-right", WordRight, ctx),
        KeyBinding::new("secondary-shift-left", SelectWordLeft, ctx),
        KeyBinding::new("secondary-shift-right", SelectWordRight, ctx),
        KeyBinding::new("home", Home, ctx),
        KeyBinding::new("end", End, ctx),
        KeyBinding::new("shift-home", SelectHome, ctx),
        KeyBinding::new("shift-end", SelectEnd, ctx),
        KeyBinding::new("secondary-a", SelectAll, ctx),
        KeyBinding::new("secondary-c", Copy, ctx),
        KeyBinding::new("secondary-x", Cut, ctx),
        KeyBinding::new("secondary-v", Paste, ctx),
        KeyBinding::new("enter", Enter, ctx),
        KeyBinding::new("shift-enter", Enter, ctx),
        KeyBinding::new("secondary-t", ConvertCheckboxes, ctx),
        KeyBinding::new("secondary-enter", ToggleDone, ctx),
        KeyBinding::new("secondary-z", Undo, ctx),
        KeyBinding::new("secondary-y", Redo, ctx),
        KeyBinding::new("secondary-shift-z", Redo, ctx),
        KeyBinding::new("secondary-b", ToggleBold, ctx),
    ]);
}

/// A running tick/untick animation, keyed by the marker's byte offset.
struct Anim {
    marker: usize,
    start: Instant,
    checked: bool,
}

/// Visual state of one checkbox; every field but `scale` runs 0 (open) to 1 (done).
#[derive(Clone, Copy)]
struct Look {
    scale: f32,
    fill: f32,
    check: f32,
    strike: f32,
    dim: f32,
}

impl Look {
    const OPEN: Self = Self {
        scale: 1.,
        fill: 0.,
        check: 0.,
        strike: 0.,
        dim: 0.,
    };
    const DONE: Self = Self {
        scale: 1.,
        fill: 1.,
        check: 1.,
        strike: 1.,
        dim: 1.,
    };

    fn of(done: bool) -> Self {
        if done { Self::DONE } else { Self::OPEN }
    }

    /// The look `ms` into an animation, or `None` once it has finished.
    fn at(checked: bool, ms: f32) -> Option<Self> {
        let total = if checked { CHECK_MS } else { UNCHECK_MS };
        if ms >= total {
            return None;
        }
        // Eased progress of a phase that starts `from` ms in and lasts `len` ms.
        let phase = |from: f32, len: f32| ease_out(((ms - from) / len).clamp(0., 1.));
        Some(if checked {
            let p = ms / total;
            // 0.85 -> 1.06 -> 1.0: a small overshoot, no spring.
            let scale = if p < 0.6 {
                0.85 + 0.21 * ease_out(p / 0.6)
            } else {
                1.06 - 0.06 * ease_out((p - 0.6) / 0.4)
            };
            Self {
                scale,
                fill: phase(0., 140.),
                check: phase(40., 140.),
                strike: phase(0., 160.),
                dim: phase(0., total),
            }
        } else {
            let r = 1. - phase(0., total);
            Self {
                scale: 1.,
                fill: r,
                check: r,
                strike: r,
                dim: r,
            }
        })
    }
}

impl Anim {
    fn look(&self, now: Instant) -> Option<Look> {
        Look::at(
            self.checked,
            now.duration_since(self.start).as_secs_f32() * 1000.,
        )
    }
}

/// Emitted whenever the text or its bold ranges change.
pub struct Changed;

/// Shaped text from the last paint, used for hit-testing and caret math.
struct Layout {
    lines: Vec<WrappedLine>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
    scroll: Pixels,
}

impl Layout {
    fn height(&self) -> Pixels {
        content_height(&self.lines, self.line_height)
    }

    /// Top-left of the caret for byte `index`, in content coordinates (scroll not applied).
    fn pos(&self, index: usize) -> Point<Pixels> {
        let (mut y, mut start) = (px(0.), 0);
        for (i, line) in self.lines.iter().enumerate() {
            let end = start + line.len();
            if index <= end || i + 1 == self.lines.len() {
                let p = line
                    .position_for_index(index.saturating_sub(start), self.line_height)
                    .unwrap_or_default();
                return point(p.x, y + p.y);
            }
            y += line.size(self.line_height).height;
            start = end + 1;
        }
        Point::default()
    }

    /// Byte index nearest to `p`, in content coordinates.
    fn index_at(&self, p: Point<Pixels>) -> usize {
        let (mut y, mut start) = (px(0.), 0);
        for line in &self.lines {
            let h = line.size(self.line_height).height;
            if p.y < y + h {
                let local = point(p.x, (p.y - y).max(px(0.)));
                let i = line.closest_index_for_position(local, self.line_height);
                return start + i.unwrap_or_else(|i| i);
            }
            y += h;
            start += line.len() + 1;
        }
        start.saturating_sub(1)
    }

    /// Per visual row, the start (content coordinates) and width of the part of `item` on it.
    fn row_spans(&self, item: &Range<usize>) -> Vec<(Point<Pixels>, Pixels)> {
        let (mut y0, mut start) = (px(0.), 0);
        for line in &self.lines {
            let end = start + line.len();
            if (start..=end).contains(&item.start) {
                let (a, b) = (item.start - start, item.end - start);
                let layout = &line.unwrapped_layout;
                // Wrap boundaries are the byte index of each continuation row's first glyph.
                let cuts = std::iter::once(0)
                    .chain(
                        line.wrap_boundaries()
                            .iter()
                            .map(|w| layout.runs[w.run_ix].glyphs[w.glyph_ix].index),
                    )
                    .chain([line.len()])
                    .collect::<Vec<_>>();
                return cuts
                    .windows(2)
                    .enumerate()
                    .filter_map(|(row, w)| {
                        let (s, e) = (a.max(w[0]), b.min(w[1]));
                        (s < e).then(|| {
                            let x = layout.x_for_index(s);
                            let at = point(
                                x - layout.x_for_index(w[0]),
                                y0 + self.line_height * row as f32,
                            );
                            (at, layout.x_for_index(e) - x)
                        })
                    })
                    .collect();
            }
            y0 += line.size(self.line_height).height;
            start = end + 1;
        }
        Vec::new()
    }

    /// Highlight rectangles for `sel`, in content coordinates.
    fn selection_rects(&self, sel: &Range<usize>) -> Vec<Bounds<Pixels>> {
        if sel.is_empty() {
            return Vec::new();
        }
        let lh = self.line_height;
        let width = self.bounds.size.width;
        let (mut out, mut y0, mut start) = (Vec::new(), px(0.), 0);
        for line in &self.lines {
            let end = start + line.len();
            let (a, b) = (sel.start.max(start), sel.end.min(end));
            let newline = sel.start <= end && sel.end > end;
            if a < b || newline {
                let pa = line.position_for_index(a - start, lh).unwrap_or_default();
                let pb = line.position_for_index(b - start, lh).unwrap_or_default();
                let (ra, rb) = ((pa.y / lh).round() as usize, (pb.y / lh).round() as usize);
                for row in ra..=rb {
                    let x0 = if row == ra { pa.x } else { px(0.) };
                    let x1 = match (row == rb, newline) {
                        (false, _) => width,
                        (true, true) => pb.x + NEWLINE_PAD,
                        (true, false) => pb.x,
                    };
                    out.push(Bounds::new(
                        point(x0, y0 + lh * row as f32),
                        size(x1 - x0, lh),
                    ));
                }
            }
            y0 += line.size(lh).height;
            start = end + 1;
        }
        out
    }
}

fn content_height(lines: &[WrappedLine], line_height: Pixels) -> Pixels {
    lines
        .iter()
        .fold(px(0.), |h, l| h + l.size(line_height).height)
}

pub struct Editor {
    focus: FocusHandle,
    doc: Doc,
    sel: Range<usize>,
    reversed: bool,
    marked: Option<Range<usize>>,
    /// Style applied to the next typed text (follows the caret, flipped by Ctrl+B).
    typing_bold: bool,
    auto_list: bool,
    layout: Option<Layout>,
    selecting: bool,
    scroll: Pixels,
    /// Scroll the caret into view on the next paint.
    reveal: bool,
    /// Column kept across consecutive Up/Down presses.
    goal_x: Option<Pixels>,
    caret_on: bool,
    blink: Option<Task<()>>,
    /// Note background; the tick mark is drawn in it.
    bg: Hsla,
    /// Running checkbox animations. Cleared by any edit, since offsets may shift.
    anims: Vec<Anim>,
}

impl EventEmitter<Changed> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(note: &NoteData, auto_list: bool, bg: Hsla, cx: &mut Context<Self>) -> Self {
        let mut editor = Self {
            focus: cx.focus_handle(),
            doc: Doc::default(),
            sel: 0..0,
            reversed: false,
            marked: None,
            typing_bold: false,
            auto_list,
            layout: None,
            selecting: false,
            scroll: px(0.),
            reveal: false,
            goal_x: None,
            caret_on: true,
            blink: None,
            bg,
            anims: Vec::new(),
        };
        editor.load(note, cx);
        editor
    }

    /// Replace the content (switching notes). Undo history is per displayed note session.
    pub fn load(&mut self, note: &NoteData, cx: &mut Context<Self>) {
        self.doc = Doc::new(note.text.clone(), note.bold.clone());
        let end = self.doc.text.len();
        self.sel = end..end;
        self.reversed = false;
        self.marked = None;
        self.anims.clear();
        self.scroll = px(0.);
        self.touched(cx);
    }

    pub fn note(&self) -> NoteData {
        NoteData {
            text: self.doc.text.clone(),
            bold: self.doc.bold.clone(),
        }
    }

    pub fn configure(&mut self, auto_list: bool, bg: Hsla) {
        self.auto_list = auto_list;
        self.bg = bg;
    }

    fn cursor(&self) -> usize {
        if self.reversed {
            self.sel.start
        } else {
            self.sel.end
        }
    }

    /// Selection or caret moved without a text change.
    fn touched(&mut self, cx: &mut Context<Self>) {
        self.doc.seal();
        self.typing_bold = self.doc.bold_before(self.cursor());
        self.goal_x = None;
        self.reveal = true;
        self.pulse(cx);
        cx.notify();
    }

    /// Show the caret solid, then restart the blink timer.
    fn pulse(&mut self, cx: &mut Context<Self>) {
        self.caret_on = true;
        self.blink = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(CARET_BLINK).await;
                let toggled = this.update(cx, |e, cx| {
                    e.caret_on = !e.caret_on;
                    cx.notify();
                });
                if toggled.is_err() {
                    break;
                }
            }
        }));
    }

    fn move_to(&mut self, i: usize, cx: &mut Context<Self>) {
        let i = self.clamp(i);
        self.sel = i..i;
        self.reversed = false;
        self.touched(cx);
    }

    fn select_to(&mut self, i: usize, cx: &mut Context<Self>) {
        let i = self.clamp(i);
        if self.reversed {
            self.sel.start = i;
        } else {
            self.sel.end = i;
        }
        if self.sel.end < self.sel.start {
            self.reversed = !self.reversed;
            self.sel = self.sel.end..self.sel.start;
        }
        self.touched(cx);
    }

    /// Clamp to the text and snap down to a char boundary (layouts can lag one frame).
    fn clamp(&self, mut i: usize) -> usize {
        i = i.min(self.doc.text.len());
        while !self.doc.text.is_char_boundary(i) {
            i -= 1;
        }
        i
    }

    /// Replace `range`, leave the caret after the new text, and announce the change.
    fn edit(
        &mut self,
        range: Range<usize>,
        text: &str,
        bold: bool,
        typing: bool,
        cx: &mut Context<Self>,
    ) {
        let range = self.clamp(range.start)..self.clamp(range.end);
        self.doc
            .replace(range.clone(), text, bold, self.sel.clone(), typing);
        let caret = range.start + text.len();
        self.sel = caret..caret;
        self.reversed = false;
        self.marked = None;
        self.anims.clear();
        self.typing_bold = self.doc.bold_before(caret);
        self.goal_x = None;
        self.reveal = true;
        self.pulse(cx);
        cx.emit(Changed);
        cx.notify();
    }

    fn restore(&mut self, sel: Option<Range<usize>>, cx: &mut Context<Self>) {
        let Some(sel) = sel else { return };
        self.anims.clear();
        self.sel = self.clamp(sel.start)..self.clamp(sel.end);
        self.reversed = false;
        self.marked = None;
        self.touched(cx);
        cx.emit(Changed);
    }

    fn index_for_point(&self, p: Point<Pixels>) -> usize {
        let Some(l) = &self.layout else { return 0 };
        if self.doc.text.is_empty() {
            return 0;
        }
        let i = l.index_at(point(
            p.x - l.bounds.left(),
            p.y - l.bounds.top() + l.scroll,
        ));
        self.clamp(i)
    }

    fn vertical(&mut self, dir: f32, select: bool, cx: &mut Context<Self>) {
        let Some(l) = &self.layout else { return };
        let p = l.pos(self.cursor());
        let x = self.goal_x.unwrap_or(p.x);
        let y = p.y + l.line_height * (dir + 0.5);
        let target = if y < px(0.) {
            0
        } else {
            l.index_at(point(x, y))
        };
        let target = self.skip_marker(target, true);
        if select {
            self.select_to(target, cx);
        } else {
            self.move_to(target, cx);
        }
        self.goal_x = Some(x);
    }

    // ponytail: Home/End use the logical line, not the wrapped visual line.
    fn line_edge(&self, end: bool) -> usize {
        let line = doc::line_range(&self.doc.text, self.cursor());
        if end { line.end } else { line.start }
    }

    /// Move a caret that would rest inside a checkbox marker (invisible text) to its edge.
    fn skip_marker(&self, i: usize, forward: bool) -> usize {
        doc::marker_containing(&self.doc.text, i).map_or(i, |marker| {
            if forward { marker + MARKER_LEN } else { marker }
        })
    }

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let i = doc::prev_char(&self.doc.text, self.cursor());
            self.move_to(self.skip_marker(i, false), cx);
        } else {
            self.move_to(self.sel.start, cx);
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            let i = doc::next_char(&self.doc.text, self.cursor());
            self.move_to(self.skip_marker(i, true), cx);
        } else {
            self.move_to(self.sel.end, cx);
        }
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1., false, cx);
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1., false, cx);
    }

    fn select_up(&mut self, _: &SelectUp, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1., true, cx);
    }

    fn select_down(&mut self, _: &SelectDown, _: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1., true, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, _: &mut Window, cx: &mut Context<Self>) {
        let i = doc::prev_char(&self.doc.text, self.cursor());
        self.select_to(self.skip_marker(i, false), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        let i = doc::next_char(&self.doc.text, self.cursor());
        self.select_to(self.skip_marker(i, true), cx);
    }

    fn word_left(&mut self, _: &WordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(doc::prev_word(&self.doc.text, self.cursor()), cx);
    }

    fn word_right(&mut self, _: &WordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(doc::next_word(&self.doc.text, self.cursor()), cx);
    }

    fn select_word_left(&mut self, _: &SelectWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(doc::prev_word(&self.doc.text, self.cursor()), cx);
    }

    fn select_word_right(&mut self, _: &SelectWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(doc::next_word(&self.doc.text, self.cursor()), cx);
    }

    fn home(&mut self, _: &Home, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_edge(false), cx);
    }

    fn end(&mut self, _: &End, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.line_edge(true), cx);
    }

    fn select_home(&mut self, _: &SelectHome, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_edge(false), cx);
    }

    fn select_end(&mut self, _: &SelectEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.line_edge(true), cx);
    }

    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.sel = 0..self.doc.text.len();
        self.reversed = false;
        self.touched(cx);
    }

    /// Delete the selection, or the span from the caret to `edge` when nothing is selected.
    fn delete_to(&mut self, edge: usize, cx: &mut Context<Self>) {
        let range = if self.sel.is_empty() {
            let c = self.cursor();
            c.min(edge)..c.max(edge)
        } else {
            self.sel.clone()
        };
        if !range.is_empty() {
            self.edit(range, "", false, false, cx);
        }
    }

    fn backspace(&mut self, _: &Backspace, _: &mut Window, cx: &mut Context<Self>) {
        // Right after a checkbox marker: remove the whole marker, not one invisible byte.
        let c = self.cursor();
        if self.sel.is_empty() && doc::marker_ends_at(&self.doc.text, c) {
            return self.edit(c - MARKER_LEN..c, "", false, false, cx);
        }
        self.delete_to(doc::prev_char(&self.doc.text, self.cursor()), cx);
    }

    fn delete(&mut self, _: &Delete, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(doc::next_char(&self.doc.text, self.cursor()), cx);
    }

    fn delete_word_left(&mut self, _: &DeleteWordLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(doc::prev_word(&self.doc.text, self.cursor()), cx);
    }

    fn delete_word_right(&mut self, _: &DeleteWordRight, _: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(doc::next_word(&self.doc.text, self.cursor()), cx);
    }

    fn enter(&mut self, _: &Enter, _: &mut Window, cx: &mut Context<Self>) {
        if self.auto_list && self.sel.is_empty() {
            match self.doc.list_enter(self.sel.start) {
                ListEnter::Continue(text) => {
                    return self.edit(self.sel.clone(), &text, false, false, cx);
                }
                ListEnter::End(range) => return self.edit(range, "", false, false, cx),
                ListEnter::Plain => {}
            }
        }
        self.edit(self.sel.clone(), "\n", false, false, cx);
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.sel.is_empty() {
            let text = self.doc.text[self.sel.clone()].to_string();
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn cut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.copy(&Copy, window, cx);
        self.delete_to(self.sel.start, cx);
    }

    fn paste(&mut self, _: &Paste, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = text.replace("\r\n", "\n").replace('\r', "\n");
            self.edit(self.sel.clone(), &text, false, false, cx);
        }
    }

    fn undo(&mut self, _: &Undo, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.undo(self.sel.clone());
        self.restore(sel, cx);
    }

    fn redo(&mut self, _: &Redo, _: &mut Window, cx: &mut Context<Self>) {
        let sel = self.doc.redo(self.sel.clone());
        self.restore(sel, cx);
    }

    fn toggle_bold(&mut self, _: &ToggleBold, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            self.typing_bold = !self.typing_bold;
            cx.notify();
        } else {
            self.doc.toggle_bold(self.sel.clone(), self.sel.clone());
            cx.emit(Changed);
            cx.notify();
        }
    }

    fn convert_checkboxes(
        &mut self,
        _: &ConvertCheckboxes,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sel = self.doc.convert_checkboxes(self.sel.clone());
        self.restore(sel, cx);
    }

    fn toggle_done(&mut self, _: &ToggleDone, _: &mut Window, cx: &mut Context<Self>) {
        self.toggle_boxes(self.sel.clone(), cx);
    }

    /// Tick or untick the boxes on the lines touched by `at`, and start their animations.
    fn toggle_boxes(&mut self, at: Range<usize>, cx: &mut Context<Self>) {
        let changed = self.doc.toggle_done(at, self.sel.clone());
        let now = Instant::now();
        for (marker, checked) in changed {
            self.anims.retain(|a| a.marker != marker);
            self.anims.push(Anim {
                marker,
                start: now,
                checked,
            });
        }
        cx.emit(Changed);
        cx.notify();
    }

    /// The checkbox whose marker (plus a few px) is under window point `p`.
    fn box_at(&self, p: Point<Pixels>) -> Option<usize> {
        let l = self.layout.as_ref()?;
        let c = point(p.x - l.bounds.left(), p.y - l.bounds.top() + l.scroll);
        doc::checkboxes(&self.doc.text)
            .into_iter()
            .find(|b| {
                let (a, e) = (l.pos(b.marker), l.pos(b.marker + MARKER_LEN));
                let right = if e.y == a.y { e.x } else { a.x + l.line_height };
                c.y >= a.y
                    && c.y < a.y + l.line_height
                    && c.x >= a.x - px(3.)
                    && c.x <= right + px(3.)
            })
            .map(|b| b.marker)
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
        if let Some(marker) = self.box_at(e.position) {
            // A click on a box only toggles it: no caret move, no selection.
            return self.toggle_boxes(marker..marker, cx);
        }
        self.selecting = true;
        let i = self.index_for_point(e.position);
        match e.click_count {
            1 if e.modifiers.shift => self.select_to(i, cx),
            1 => self.move_to(i, cx),
            n => {
                let text = &self.doc.text;
                self.sel = if n == 2 {
                    doc::word_range(text, i)
                } else {
                    doc::line_range(text, i)
                };
                self.reversed = false;
                self.touched(cx);
            }
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.selecting {
            let i = self.index_for_point(e.position);
            self.select_to(i, cx);
        }
    }

    fn on_scroll(&mut self, e: &ScrollWheelEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll -= e.delta.pixel_delta(window.line_height()).y;
        cx.notify();
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.doc.text.chars() {
            if utf16 >= offset {
                break;
            }
            utf16 += ch.len_utf16();
            utf8 += ch.len_utf8();
        }
        utf8
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let (mut utf8, mut utf16) = (0, 0);
        for ch in self.doc.text.chars() {
            if utf8 >= offset {
                break;
            }
            utf8 += ch.len_utf8();
            utf16 += ch.len_utf16();
        }
        utf16
    }

    fn range_to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(r.start)..self.offset_to_utf16(r.end)
    }

    fn range_from_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(r.start)..self.offset_from_utf16(r.end)
    }

    /// Runs covering the whole text: bold spans, the IME composition underline and per-range
    /// colors (`tinted`, ascending: hidden checkbox markers and dimmed done items).
    fn runs(&self, font: &Font, color: Hsla, tinted: &[(Range<usize>, Hsla)]) -> Vec<TextRun> {
        let text_len = self.doc.text.len();
        let bold = &self.doc.bold;
        let mut cap = 2 + bold.len() * 2 + tinted.len() * 2;
        if self.marked.is_some() {
            cap += 2;
        }
        let mut cuts = Vec::with_capacity(cap);
        cuts.push(0);
        cuts.push(text_len);
        for r in bold
            .iter()
            .chain(&self.marked)
            .chain(tinted.iter().map(|t| &t.0))
        {
            cuts.extend([r.start, r.end]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let bold_font = Font {
            weight: FontWeight::BOLD,
            ..font.clone()
        };
        // Bold ranges are sorted, so a single forward cursor replaces an O(runs x bold) scan.
        let mut bold_ix = 0;
        cuts.windows(2)
            .map(|w| {
                let span = w[0]..w[1];
                while bold_ix < bold.len() && bold[bold_ix].end <= span.start {
                    bold_ix += 1;
                }
                let is_bold = bold
                    .get(bold_ix)
                    .is_some_and(|b| b.start <= span.start && b.end >= span.end);
                let marked = self
                    .marked
                    .as_ref()
                    .is_some_and(|m| m.start <= span.start && m.end >= span.end);
                let i = tinted.partition_point(|(r, _)| r.end <= span.start);
                let color = tinted
                    .get(i)
                    .filter(|(r, _)| r.start <= span.start)
                    .map_or(color, |t| t.1);
                TextRun {
                    len: span.len(),
                    font: if is_bold {
                        bold_font.clone()
                    } else {
                        font.clone()
                    },
                    color,
                    background_color: None,
                    underline: marked.then_some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(color),
                        wavy: false,
                    }),
                    strikethrough: None,
                }
            })
            .collect()
    }
}

impl EntityInputHandler for Editor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.doc.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.sel),
            reversed: self.reversed,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.range_to_utf16(r))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.sel.clone());
        let typing = range.is_empty() && new_text.chars().count() == 1;
        self.edit(range, new_text, self.typing_bold, typing, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .map(|r| self.range_from_utf16(&r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.sel.clone());
        let start = range.start;
        self.edit(range, new_text, self.typing_bold, true, cx);
        self.marked = (!new_text.is_empty()).then(|| start..start + new_text.len());
        if let Some(r) = new_selected_utf16 {
            // Offsets are relative to the composition; map them through the new text.
            let base = self.offset_to_utf16(start);
            let r = self.range_from_utf16(&(r.start + base..r.end + base));
            self.sel = r;
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let l = self.layout.as_ref()?;
        let range = self.range_from_utf16(&range_utf16);
        let (a, b) = (l.pos(range.start), l.pos(range.end));
        let origin = point(l.bounds.left() + a.x, l.bounds.top() + a.y - l.scroll);
        let width = if a.y == b.y { b.x - a.x } else { px(1.) };
        Some(Bounds::new(origin, size(width, l.line_height)))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        self.layout.as_ref()?;
        Some(self.offset_to_utf16(self.index_for_point(p)))
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .size_full()
            .px(px(18.))
            .pt(px(4.))
            .pb(px(10.))
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_home))
            .on_action(cx.listener(Self::select_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(|e, _: &Cut, w, cx| e.cut(w, cx)))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::toggle_bold))
            .on_action(cx.listener(Self::convert_checkboxes))
            .on_action(cx.listener(Self::toggle_done))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_scroll_wheel(cx.listener(Self::on_scroll))
            .child(EditorElement {
                editor: cx.entity(),
            })
    }
}

struct EditorElement {
    editor: Entity<Editor>,
}

struct Frame {
    lines: Vec<WrappedLine>,
    scroll: Pixels,
    /// Content coordinates.
    selection: Vec<Bounds<Pixels>>,
    caret: Option<Bounds<Pixels>>,
    color: Hsla,
    bg: Hsla,
    boxes: Vec<BoxPaint>,
    /// Strikethrough rectangles, already scaled by their animation progress.
    strikes: Vec<Bounds<Pixels>>,
    animating: bool,
}

struct BoxPaint {
    /// Content coordinates.
    bounds: Bounds<Pixels>,
    look: Look,
    hit: Hitbox,
}

impl IntoElement for EditorElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Frame;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Frame {
        let editor = self.editor.read(cx);
        let style = window.text_style();
        let line_height = window.line_height();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let empty = editor.doc.text.is_empty();
        let now = Instant::now();
        let cbs = doc::checkboxes(&editor.doc.text);
        let looks: Vec<Look> = cbs
            .iter()
            .map(|c| {
                editor
                    .anims
                    .iter()
                    .find(|a| a.marker == c.marker)
                    .and_then(|a| a.look(now))
                    .unwrap_or(Look::of(c.done))
            })
            .collect();
        // Marker text is hidden (the box is painted instead); done items fade.
        let hidden = style.color.opacity(0.);
        let tinted: Vec<(Range<usize>, Hsla)> = cbs
            .iter()
            .zip(&looks)
            .flat_map(|(c, l)| {
                [
                    (c.marker..c.marker + MARKER_LEN, hidden),
                    (
                        c.item.clone(),
                        style.color.opacity(1. - (1. - DONE_ALPHA) * l.dim),
                    ),
                ]
            })
            .filter(|(r, _)| !r.is_empty())
            .collect();
        // One pass over the animations instead of evaluating each look twice.
        let (mut animating, mut finished) = (false, false);
        for a in &editor.anims {
            if a.look(now).is_some() {
                animating = true;
            } else {
                finished = true;
            }
            if animating && finished {
                break;
            }
        }
        let (text, runs) = if empty {
            let text = SharedString::from("Write something…");
            let dim = TextRun {
                len: text.len(),
                font: style.font(),
                color: style.color.opacity(0.45),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            (text, vec![dim])
        } else {
            // Shape every (hidden) marker as `[ ] `: `x` is wider than a space in proportional
            // fonts, so ticking would nudge the item text. Same byte length, so offsets hold.
            let text = if cbs.iter().any(|c| c.done) {
                let mut shaped = editor.doc.text.clone().into_bytes();
                for c in cbs.iter().filter(|c| c.done) {
                    shaped[c.marker + 1] = b' ';
                }
                SharedString::from(String::from_utf8(shaped).unwrap_or_default())
            } else {
                // Nothing to rewrite: build the shared string in one copy.
                SharedString::new(editor.doc.text.as_str())
            };
            (text, editor.runs(&style.font(), style.color, &tinted))
        };
        // ponytail: re-shapes every frame; cache by (text, runs, width) if notes get large.
        let lines = window
            .text_system()
            .shape_text(text, font_size, &runs, Some(bounds.size.width), None)
            .map(|l| l.into_vec())
            .unwrap_or_default();

        let layout = Layout {
            lines,
            bounds,
            line_height,
            scroll: px(0.),
        };
        let caret_pos = layout.pos(editor.cursor());
        let max_scroll = (layout.height() - bounds.size.height).max(px(0.));
        let mut scroll = editor.scroll;
        // Keep the caret visible after window resizes and font changes too.
        let reflowed = editor
            .layout
            .as_ref()
            .is_none_or(|l| l.bounds.size != bounds.size || l.line_height != line_height);
        let reveal = editor.reveal || reflowed;
        if reveal {
            if caret_pos.y < scroll {
                scroll = caret_pos.y;
            } else if caret_pos.y + line_height > scroll + bounds.size.height {
                scroll = caret_pos.y + line_height - bounds.size.height;
            }
        }
        let scroll = scroll.max(px(0.)).min(max_scroll);

        let sel = editor.sel.clone();
        let selection = if empty {
            Vec::new()
        } else {
            layout.selection_rects(&sel)
        };
        let caret = (sel.is_empty() && editor.caret_on)
            .then(|| Bounds::new(caret_pos, size(px(1.5), line_height)));
        let origin = point(bounds.left(), bounds.top() - scroll);
        let (mut boxes, mut strikes) = (Vec::new(), Vec::new());
        for (c, &look) in cbs.iter().zip(&looks) {
            let p = layout.pos(c.marker);
            let end = layout.pos(c.marker + MARKER_LEN);
            // Never wider than the (hidden) marker, so the box cannot overlap the item text.
            let room = if end.y == p.y { end.x - p.x } else { font_size };
            let side = (font_size * 0.9).min(room - px(3.)).max(px(8.));
            let area = Bounds::new(
                origin + point(p.x - px(3.), p.y),
                size(room.max(side) + px(6.), line_height),
            );
            boxes.push(BoxPaint {
                bounds: Bounds::new(
                    point(p.x, p.y + (line_height - side) / 2.),
                    size(side, side),
                ),
                look,
                hit: window.insert_hitbox(area, HitboxBehavior::Normal),
            });
            if look.strike > 0. {
                for (at, width) in layout.row_spans(&c.item) {
                    strikes.push(Bounds::new(
                        point(at.x, at.y + line_height / 2. + px(1.)),
                        size(width * look.strike, px(1.5)),
                    ));
                }
            }
        }
        let frame = Frame {
            lines: layout.lines,
            scroll,
            selection,
            caret,
            color: style.color,
            bg: editor.bg,
            boxes,
            strikes,
            animating,
        };
        if scroll != editor.scroll || reveal || finished {
            self.editor.update(cx, |e, _| {
                e.scroll = scroll;
                e.reveal = false;
                e.anims.retain(|a| a.look(now).is_some());
            });
        }
        frame
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        frame: &mut Frame,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus = self.editor.read(cx).focus.clone();
        window.handle_input(
            &focus,
            ElementInputHandler::new(bounds, self.editor.clone()),
            cx,
        );
        let line_height = window.line_height();
        let origin = point(bounds.left(), bounds.top() - frame.scroll);
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for r in &frame.selection {
                let r = Bounds::new(origin + r.origin, r.size);
                window.paint_quad(fill(r, frame.color.opacity(0.25)));
            }
            let mut y = origin.y;
            for line in &frame.lines {
                let _ = line.paint(
                    point(origin.x, y),
                    line_height,
                    TextAlign::Left,
                    Some(bounds),
                    window,
                    cx,
                );
                y += line.size(line_height).height;
            }
            for r in &frame.strikes {
                let r = Bounds::new(origin + r.origin, r.size);
                window.paint_quad(fill(r, frame.color.opacity(DONE_ALPHA)));
            }
            for b in &frame.boxes {
                window.set_cursor_style(CursorStyle::PointingHand, &b.hit);
                let (look, rect) = (b.look, Bounds::new(origin + b.bounds.origin, b.bounds.size));
                let scaled = Bounds::centered_at(rect.center(), rect.size.map(|v| v * look.scale));
                // The border blends into the fill as it comes in.
                let edge = frame.color.opacity(0.55 + 0.45 * look.fill);
                window.paint_quad(quad(
                    scaled,
                    px(4.),
                    frame.color.opacity(look.fill),
                    px(1.5),
                    edge,
                    BorderStyle::Solid,
                ));
                if look.check > 0. {
                    let glyph = Bounds::centered_at(scaled.center(), rect.size.map(|v| v * 0.72));
                    // Reveal left to right by clipping.
                    let reveal = Bounds::new(
                        glyph.origin,
                        size(glyph.size.width * look.check, glyph.size.height),
                    );
                    window.with_content_mask(Some(ContentMask { bounds: reveal }), |window| {
                        let _ = window.paint_svg(
                            glyph,
                            "icons/check-bold.svg".into(),
                            TransformationMatrix::unit(),
                            frame.bg,
                            cx,
                        );
                    });
                }
            }
            if focus.is_focused(window)
                && let Some(c) = frame.caret
            {
                window.paint_quad(fill(Bounds::new(origin + c.origin, c.size), frame.color));
            }
        });
        if frame.animating {
            window.request_animation_frame();
        }
        let lines = std::mem::take(&mut frame.lines);
        let scroll = frame.scroll;
        self.editor.update(cx, |e, _| {
            e.layout = Some(Layout {
                lines,
                bounds,
                line_height,
                scroll,
            });
        });
    }
}
