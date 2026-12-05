//! Multi-line text editor element: input handling, layout, painting, scrolling.
//! Pattern from gpui's `examples/input.rs`, extended for wrapped multi-line text and bold runs.

use std::ops::Range;
use std::time::Duration;

use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, CursorStyle, Element, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, Font,
    FontWeight, GlobalElementId, Hsla, InspectorElementId, KeyBinding, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Render, ScrollWheelEvent,
    SharedString, Style, Task, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
    WrappedLine, actions, div, fill, point, prelude::*, px, relative, rgb, size,
};

use crate::app::DIM;
use crate::doc::{self, Doc, ListEnter};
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
    ]
);

const CONTEXT: &str = "Editor";
const CARET_BLINK: Duration = Duration::from_millis(500);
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
        KeyBinding::new("secondary-z", Undo, ctx),
        KeyBinding::new("secondary-y", Redo, ctx),
        KeyBinding::new("secondary-shift-z", Redo, ctx),
        KeyBinding::new("secondary-b", ToggleBold, ctx),
    ]);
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

    /// Highlight rectangles for `sel`, in content coordinates.
    fn selection_rects(&self, sel: &Range<usize>) -> Vec<Bounds<Pixels>> {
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
}

impl EventEmitter<Changed> for Editor {}

impl Focusable for Editor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Editor {
    pub fn new(note: &NoteData, auto_list: bool, cx: &mut Context<Self>) -> Self {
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
        self.scroll = px(0.);
        self.touched(cx);
    }

    pub fn note(&self) -> NoteData {
        NoteData {
            text: self.doc.text.clone(),
            bold: self.doc.bold.clone(),
        }
    }

    pub fn set_auto_list(&mut self, on: bool) {
        self.auto_list = on;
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
        self.typing_bold = self.doc.bold_before(caret);
        self.goal_x = None;
        self.reveal = true;
        self.pulse(cx);
        cx.emit(Changed);
        cx.notify();
    }

    fn restore(&mut self, sel: Option<Range<usize>>, cx: &mut Context<Self>) {
        let Some(sel) = sel else { return };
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

    fn left(&mut self, _: &Left, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            self.move_to(doc::prev_char(&self.doc.text, self.cursor()), cx);
        } else {
            self.move_to(self.sel.start, cx);
        }
    }

    fn right(&mut self, _: &Right, _: &mut Window, cx: &mut Context<Self>) {
        if self.sel.is_empty() {
            self.move_to(doc::next_char(&self.doc.text, self.cursor()), cx);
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
        self.select_to(doc::prev_char(&self.doc.text, self.cursor()), cx);
    }

    fn select_right(&mut self, _: &SelectRight, _: &mut Window, cx: &mut Context<Self>) {
        self.select_to(doc::next_char(&self.doc.text, self.cursor()), cx);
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

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus);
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

    /// Runs covering the whole text: bold spans plus the IME composition underline.
    fn runs(&self, font: &Font, color: Hsla) -> Vec<TextRun> {
        let text_len = self.doc.text.len();
        let mut cuts = vec![0, text_len];
        for r in self.doc.bold.iter().chain(&self.marked) {
            cuts.extend([r.start, r.end]);
        }
        cuts.sort_unstable();
        cuts.dedup();
        let bold_font = Font {
            weight: FontWeight::BOLD,
            ..font.clone()
        };
        cuts.windows(2)
            .map(|w| {
                let span = w[0]..w[1];
                let marked = self
                    .marked
                    .as_ref()
                    .is_some_and(|m| m.start <= span.start && m.end >= span.end);
                TextRun {
                    len: span.len(),
                    font: if self.doc.is_bold(&span) {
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
            .px(px(12.))
            .py(px(8.))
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
        let (text, runs) = if empty {
            let text = SharedString::from("Write something…");
            let dim = TextRun {
                len: text.len(),
                font: style.font(),
                color: rgb(DIM).into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            (text, vec![dim])
        } else {
            let text = SharedString::from(editor.doc.text.clone());
            (text, editor.runs(&style.font(), style.color))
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
        let frame = Frame {
            lines: layout.lines,
            scroll,
            selection,
            caret,
            color: style.color,
        };
        if scroll != editor.scroll || reveal {
            self.editor.update(cx, |e, _| {
                e.scroll = scroll;
                e.reveal = false;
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
            if focus.is_focused(window)
                && let Some(c) = frame.caret
            {
                window.paint_quad(fill(Bounds::new(origin + c.origin, c.size), frame.color));
            }
        });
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
