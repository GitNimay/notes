//! Pure note logic: text, bold ranges, edits, list continuation, undo. No gpui.

use std::ops::Range;

const UNDO_LIMIT: usize = 200;

/// Full copy of the document state. ponytail: whole-text snapshots, fine for short notes;
/// switch to op deltas if notes ever get large.
#[derive(Clone)]
struct Snap {
    text: String,
    bold: Vec<Range<usize>>,
    sel: Range<usize>,
}

/// What Enter should do on the current line.
#[derive(Debug, PartialEq)]
pub enum ListEnter {
    /// Not a list line: insert a plain newline.
    Plain,
    /// Insert this text (newline plus next marker).
    Continue(String),
    /// Empty item: delete this range (the marker) and do not add a line.
    End(Range<usize>),
}

#[derive(Default)]
pub struct Doc {
    pub text: String,
    /// Sorted, non-empty, non-touching byte ranges.
    pub bold: Vec<Range<usize>>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    typing: bool,
}

impl Doc {
    pub fn new(text: String, mut bold: Vec<Range<usize>>) -> Self {
        let len = text.len();
        for r in &mut bold {
            r.end = r.end.min(len);
            r.start = r.start.min(r.end);
            while !text.is_char_boundary(r.start) {
                r.start -= 1;
            }
            while !text.is_char_boundary(r.end) {
                r.end += 1;
            }
        }
        normalize(&mut bold);
        Self {
            text,
            bold,
            ..Self::default()
        }
    }

    /// Replace `range` with `with`. `bold` styles the inserted text; `sel` is the selection
    /// before the edit (restored by undo); `typing` merges consecutive typing into one undo step.
    pub fn replace(
        &mut self,
        range: Range<usize>,
        with: &str,
        bold: bool,
        sel: Range<usize>,
        typing: bool,
    ) {
        if !(typing && self.typing) {
            self.push_undo(sel);
        }
        self.typing = typing;
        self.redo.clear();
        self.text.replace_range(range.clone(), with);
        self.bold = shift(&self.bold, &range, with.len());
        if bold && !with.is_empty() {
            self.bold.push(range.start..range.start + with.len());
            normalize(&mut self.bold);
        }
    }

    /// Ctrl+B on a selection: all bold becomes plain, anything else becomes bold.
    pub fn toggle_bold(&mut self, range: Range<usize>, sel: Range<usize>) {
        if range.is_empty() {
            return;
        }
        self.push_undo(sel);
        self.typing = false;
        if self.is_bold(&range) {
            self.bold = shift_out(&self.bold, &range);
        } else {
            self.bold.push(range);
            normalize(&mut self.bold);
        }
    }

    pub fn is_bold(&self, range: &Range<usize>) -> bool {
        if range.is_empty() {
            return false;
        }
        // Ranges are sorted and non-touching, so only the last one starting at or
        // before `range.start` can cover it.
        let i = self.bold.partition_point(|b| b.start <= range.start);
        i > 0 && self.bold[i - 1].end >= range.end
    }

    /// Whether the character just before `pos` is bold (typing continues the style).
    pub fn bold_before(&self, pos: usize) -> bool {
        // Only the last range starting before `pos` can contain it.
        let i = self.bold.partition_point(|b| b.start < pos);
        i > 0 && self.bold[i - 1].end >= pos
    }

    /// Decide what Enter does with the caret at `cursor`.
    pub fn list_enter(&self, cursor: usize) -> ListEnter {
        let line = line_range(&self.text, cursor);
        let text = &self.text[line.clone()];
        let (indent, kind, marker_len) = classify(text);
        let next = match kind {
            Kind::Dash => "- ".to_string(),
            Kind::Check(_) => "[ ] ".to_string(),
            Kind::Num => match text[indent..indent + marker_len - 2].parse::<u64>() {
                Ok(n) => format!("{}. ", n + 1),
                Err(_) => return ListEnter::Plain,
            },
            Kind::Plain | Kind::Empty => return ListEnter::Plain,
        };
        if cursor < line.start + indent + marker_len {
            ListEnter::Plain
        } else if text.len() == indent + marker_len {
            ListEnter::End(line)
        } else {
            ListEnter::Continue(format!("\n{}{}", &text[..indent], next))
        }
    }

    /// Ctrl+T on the lines touched by `sel`: dash, numbered and plain lines become checkboxes;
    /// if they all are checkboxes already they go back to dashes. One undo step.
    /// Returns the selection mapped through the edit, or `None` when there was nothing to do.
    pub fn convert_checkboxes(&mut self, sel: Range<usize>) -> Option<Range<usize>> {
        let lines: Vec<_> = self
            .touched_lines(&sel)
            .into_iter()
            .filter_map(|l| {
                let (indent, kind, len) = classify(&self.text[l.clone()]);
                (kind != Kind::Empty).then_some((l.start + indent, kind, len))
            })
            .collect();
        if lines.is_empty() {
            return None;
        }
        let revert = lines.iter().all(|l| matches!(l.1, Kind::Check(_)));
        let edits: Vec<Edit> = lines
            .iter()
            .filter_map(|&(at, kind, len)| match (revert, kind) {
                (true, _) => Some((at..at + len, "- ")),
                (false, Kind::Check(_)) => None,
                (false, _) => Some((at..at + len, "[ ] ")),
            })
            .collect();
        let mapped = map_pos(&edits, sel.start)..map_pos(&edits, sel.end);
        self.apply(edits, sel);
        Some(mapped)
    }

    /// Ctrl+Enter / click: if any checkbox on the lines touched by `at` is open, tick them all,
    /// otherwise untick them all. Flips one byte per box, so no text or bold range moves.
    /// Returns `(marker, now_done)` for every box that changed.
    pub fn toggle_done(&mut self, at: Range<usize>, sel: Range<usize>) -> Vec<(usize, bool)> {
        let span = self.touched_span(&at);
        let boxes: Vec<_> = checkboxes(&self.text)
            .into_iter()
            .filter(|c| span.contains(&c.marker))
            .collect();
        let to_done = boxes.iter().any(|c| !c.done);
        let changed: Vec<_> = boxes
            .iter()
            .filter(|c| c.done != to_done)
            .map(|c| (c.marker, to_done))
            .collect();
        let edits = changed
            .iter()
            .map(|&(m, done)| (m + 1..m + 2, if done { "x" } else { " " }))
            .collect();
        if !changed.is_empty() {
            self.apply(edits, sel);
        }
        changed
    }

    /// Byte span of the whole lines touched by `sel`. A selection that ends right after a
    /// newline does not touch the next line.
    fn touched_span(&self, sel: &Range<usize>) -> Range<usize> {
        let mut end = sel.end;
        if end > sel.start && self.text[..end].ends_with('\n') {
            end -= 1;
        }
        line_range(&self.text, sel.start).start..line_range(&self.text, end).end
    }

    fn touched_lines(&self, sel: &Range<usize>) -> Vec<Range<usize>> {
        let span = self.touched_span(sel);
        let mut start = span.start;
        self.text[span.clone()]
            .split('\n')
            .map(|l| {
                let r = start..start + l.len();
                start = r.end + 1;
                r
            })
            .collect()
    }

    /// Apply same-purpose edits (ascending, non-overlapping) as ONE undo step. Applied back to
    /// front so earlier offsets stay valid. Same-length edits leave bold ranges alone.
    fn apply(&mut self, edits: Vec<Edit>, sel: Range<usize>) {
        self.push_undo(sel);
        self.typing = false;
        self.redo.clear();
        for (range, with) in edits.into_iter().rev() {
            self.text.replace_range(range.clone(), with);
            if range.len() != with.len() {
                self.bold = shift(&self.bold, &range, with.len());
            }
        }
    }

    /// Stop merging the next typed character into the previous undo step.
    pub fn seal(&mut self) {
        self.typing = false;
    }

    /// Returns the selection to restore.
    pub fn undo(&mut self, sel: Range<usize>) -> Option<Range<usize>> {
        let snap = self.undo.pop()?;
        self.redo.push(self.snap(sel));
        Some(self.restore(snap))
    }

    pub fn redo(&mut self, sel: Range<usize>) -> Option<Range<usize>> {
        let snap = self.redo.pop()?;
        self.undo.push(self.snap(sel));
        Some(self.restore(snap))
    }

    fn snap(&self, sel: Range<usize>) -> Snap {
        Snap {
            text: self.text.clone(),
            bold: self.bold.clone(),
            sel,
        }
    }

    fn push_undo(&mut self, sel: Range<usize>) {
        if self.undo.len() >= UNDO_LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(self.snap(sel));
    }

    fn restore(&mut self, snap: Snap) -> Range<usize> {
        self.text = snap.text;
        self.bold = snap.bold;
        self.typing = false;
        snap.sel
    }
}

/// A replacement of a byte range by static text.
type Edit = (Range<usize>, &'static str);

/// Length of a checkbox marker (`[ ] ` or `[x] `).
pub const MARKER_LEN: usize = 4;

/// A to-do line: `[ ] ` (open) or `[x] ` (done) after optional indentation.
#[derive(Debug, PartialEq)]
pub struct Checkbox {
    /// Byte offset of the `[`.
    pub marker: usize,
    pub done: bool,
    /// The item text: after the marker to the end of the line.
    pub item: Range<usize>,
}

pub fn checkboxes(text: &str) -> Vec<Checkbox> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in text.split('\n') {
        if let (indent, Kind::Check(done), _) = classify(line) {
            let marker = start + indent;
            out.push(Checkbox {
                marker,
                done,
                item: marker + MARKER_LEN..start + line.len(),
            });
        }
        start += line.len() + 1;
    }
    out
}

/// Start of the checkbox marker that strictly contains byte `i`, without scanning
/// or allocating the whole document.
pub fn marker_containing(text: &str, i: usize) -> Option<usize> {
    let line = line_range(text, i);
    let (indent, kind, len) = classify(&text[line.clone()]);
    let marker = line.start + indent;
    (matches!(kind, Kind::Check(_)) && marker < i && i < marker + len).then_some(marker)
}

/// Whether a checkbox marker ends exactly at byte `i` (the caret just after it).
pub fn marker_ends_at(text: &str, i: usize) -> bool {
    let line = line_range(text, i);
    let (indent, kind, len) = classify(&text[line.clone()]);
    matches!(kind, Kind::Check(_)) && line.start + indent + len == i
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Empty,
    Plain,
    Dash,
    Num,
    Check(bool),
}

/// Indentation length, kind and marker length (0 for plain/empty) of one line.
fn classify(line: &str) -> (usize, Kind, usize) {
    let rest = line.trim_start_matches([' ', '\t']);
    let indent = line.len() - rest.len();
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (kind, len) = if rest.is_empty() {
        (Kind::Empty, 0)
    } else if rest.starts_with("[ ] ") {
        (Kind::Check(false), MARKER_LEN)
    } else if rest.starts_with("[x] ") {
        (Kind::Check(true), MARKER_LEN)
    } else if rest.starts_with("- ") {
        (Kind::Dash, 2)
    } else if digits > 0 && rest[digits..].starts_with(". ") {
        (Kind::Num, digits + 2)
    } else {
        (Kind::Plain, 0)
    };
    (indent, kind, len)
}

/// Where byte `p` lands after `edits` (ascending) are applied.
fn map_pos(edits: &[Edit], p: usize) -> usize {
    let mut delta = 0isize;
    for (r, with) in edits {
        if r.end <= p {
            delta += with.len() as isize - r.len() as isize;
        } else if r.start < p {
            return (r.start as isize + delta) as usize + with.len();
        } else {
            break;
        }
    }
    (p as isize + delta) as usize
}

/// Merge overlapping or touching ranges and drop empty ones.
fn normalize(v: &mut Vec<Range<usize>>) {
    v.retain(|r| r.start < r.end);
    v.sort_by_key(|r| r.start);
    // Merge in place: `w` is the number of kept ranges.
    let mut w = 0;
    for i in 0..v.len() {
        if w > 0 && v[i].start <= v[w - 1].end {
            v[w - 1].end = v[w - 1].end.max(v[i].end);
        } else {
            v.swap(w, i);
            w += 1;
        }
    }
    v.truncate(w);
}

/// Remove `cut` from every range.
fn shift_out(bold: &[Range<usize>], cut: &Range<usize>) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    for r in bold {
        if r.start < cut.start {
            out.push(r.start..r.end.min(cut.start));
        }
        if r.end > cut.end {
            out.push(r.start.max(cut.end)..r.end);
        }
    }
    out.retain(|r| r.start < r.end);
    out
}

/// Move ranges for "delete `del`, then insert `ins` bytes at `del.start`".
/// Inserted text is never covered here; the caller adds it if it is bold.
fn shift(bold: &[Range<usize>], del: &Range<usize>, ins: usize) -> Vec<Range<usize>> {
    // No styled ranges means nothing to move; skip the allocation entirely.
    if bold.is_empty() {
        return Vec::new();
    }
    let a = del.start;
    let cut = del.end - del.start;
    let map = |p: usize| {
        if p <= a {
            p
        } else if p >= del.end {
            p - cut
        } else {
            a
        }
    };
    let mut out = Vec::with_capacity(bold.len() + 1);
    for r in bold {
        let (s, e) = (map(r.start), map(r.end));
        if s >= e {
            continue;
        }
        if s >= a {
            out.push(s + ins..e + ins);
        } else if e > a && ins > 0 {
            out.push(s..a);
            out.push(a + ins..e + ins);
        } else {
            out.push(s..e);
        }
    }
    normalize(&mut out);
    out
}

fn class(c: char) -> u8 {
    match c {
        '\n' => 3,
        c if c.is_alphanumeric() || c == '_' => 1,
        c if c.is_whitespace() => 0,
        _ => 2,
    }
}

/// Range of the line (without its newline) containing `i`.
pub fn line_range(text: &str, i: usize) -> Range<usize> {
    let start = text[..i].rfind('\n').map_or(0, |p| p + 1);
    let end = text[i..].find('\n').map_or(text.len(), |p| i + p);
    start..end
}

// ponytail: moves by char, not grapheme cluster; combined emoji take extra keypresses.
pub fn prev_char(text: &str, i: usize) -> usize {
    text[..i].char_indices().next_back().map_or(0, |(p, _)| p)
}

pub fn next_char(text: &str, i: usize) -> usize {
    text[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}

pub fn prev_word(text: &str, i: usize) -> usize {
    let mut i = i;
    while i > 0 && class(text[..i].chars().next_back().unwrap_or(' ')) == 0 {
        i = prev_char(text, i);
    }
    let Some(c) = text[..i].chars().next_back().map(class) else {
        return 0;
    };
    while i > 0 && class(text[..i].chars().next_back().unwrap_or(' ')) == c {
        i = prev_char(text, i);
    }
    i
}

pub fn next_word(text: &str, i: usize) -> usize {
    let mut i = i;
    if let Some(c) = text[i..].chars().next().map(class) {
        while i < text.len() && class(text[i..].chars().next().unwrap_or(' ')) == c {
            i = next_char(text, i);
        }
    }
    while i < text.len() && class(text[i..].chars().next().unwrap_or('x')) == 0 {
        i = next_char(text, i);
    }
    i
}

/// Range of the word (or whitespace/punctuation run) around `i`.
pub fn word_range(text: &str, i: usize) -> Range<usize> {
    let at = text[i..].chars().next().map(|c| (i, class(c))).or_else(|| {
        text[..i]
            .char_indices()
            .next_back()
            .map(|(p, c)| (p, class(c)))
    });
    let Some((p, c)) = at else { return i..i };
    let mut start = p;
    while start > 0 && class(text[..start].chars().next_back().unwrap_or(' ')) == c {
        start = prev_char(text, start);
    }
    let mut end = p;
    while end < text.len() && class(text[end..].chars().next().unwrap_or(' ')) == c {
        end = next_char(text, end);
    }
    start..end
}

#[cfg(test)]
#[allow(clippy::single_range_in_vec_init)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Doc {
        Doc::new(s.into(), vec![])
    }

    fn typed(d: &mut Doc, at: usize, s: &str, bold: bool) {
        d.replace(at..at, s, bold, at..at, false);
    }

    #[test]
    fn toggle_bold_on_off_and_merge() {
        let mut d = doc("hello world");
        d.toggle_bold(0..5, 0..5);
        d.toggle_bold(5..11, 0..0);
        assert_eq!(d.bold, vec![0..11], "touching ranges merge");
        d.toggle_bold(0..11, 0..0);
        assert!(d.bold.is_empty(), "all bold toggles off");
        d.toggle_bold(0..5, 0..0);
        d.toggle_bold(0..11, 0..0);
        assert_eq!(d.bold, vec![0..11], "mixed selection becomes bold");
        d.toggle_bold(3..6, 0..0);
        assert_eq!(d.bold, vec![0..3, 6..11], "partial unbold splits");
    }

    #[test]
    fn bold_shifts_on_insert() {
        let mut d = doc("abcdef");
        d.toggle_bold(2..4, 0..0);
        typed(&mut d, 0, "XX", false);
        assert_eq!(d.bold, vec![4..6]);
        typed(&mut d, 5, "Y", false);
        assert_eq!(d.bold, vec![4..5, 6..7], "plain insert inside splits");
        typed(&mut d, 7, "Z", true);
        assert_eq!(d.bold, vec![4..5, 6..8], "bold insert at end extends");
        typed(&mut d, 4, "Q", false);
        assert_eq!(
            d.bold,
            vec![5..6, 7..9],
            "plain insert at start is not bold"
        );
    }

    #[test]
    fn bold_shifts_on_delete_and_replace() {
        let mut d = doc("0123456789");
        d.toggle_bold(3..7, 0..0);
        d.replace(0..2, "", false, 0..0, false);
        assert_eq!(d.bold, vec![1..5]);
        d.replace(0..3, "", false, 0..0, false);
        assert_eq!(d.bold, vec![0..2], "deletion overlapping the start trims");
        d.replace(0..5, "", false, 0..0, false);
        assert!(d.bold.is_empty(), "fully deleted span vanishes");
        let mut d = doc("abcd");
        d.toggle_bold(0..4, 0..0);
        d.replace(1..3, "xyz", false, 0..0, false);
        assert_eq!(d.bold, vec![0..1, 4..5]);
    }

    #[test]
    fn typing_bold_follows_caret() {
        let mut d = doc("ab");
        d.toggle_bold(0..2, 0..0);
        assert!(d.bold_before(2));
        assert!(!d.bold_before(0));
        d.replace(2..2, "c", d.bold_before(2), 2..2, false);
        assert_eq!(d.bold, vec![0..3]);
    }

    #[test]
    fn new_clamps_bad_ranges() {
        let d = Doc::new("héllo".into(), vec![0..99, 3..3]);
        assert_eq!(d.bold, vec![0..6]);
        let d = Doc::new("é".into(), vec![1..1, 0..1]);
        assert_eq!(d.bold, vec![0..2], "ranges snap to char boundaries");
    }

    #[test]
    fn list_dash_continues() {
        let d = doc("- one");
        assert_eq!(d.list_enter(5), ListEnter::Continue("\n- ".into()));
        let d = doc("  - one");
        assert_eq!(d.list_enter(7), ListEnter::Continue("\n  - ".into()));
        let d = doc("plain");
        assert_eq!(d.list_enter(5), ListEnter::Plain);
        let d = doc("- one");
        assert_eq!(d.list_enter(1), ListEnter::Plain, "caret inside marker");
    }

    #[test]
    fn list_number_increments() {
        let d = doc("x\n3. three");
        assert_eq!(d.list_enter(10), ListEnter::Continue("\n4. ".into()));
        let d = doc("9. nine");
        assert_eq!(d.list_enter(3), ListEnter::Continue("\n10. ".into()));
        let d = doc("3.five");
        assert_eq!(d.list_enter(6), ListEnter::Plain);
    }

    #[test]
    fn list_empty_item_ends_list() {
        let d = doc("- a\n- ");
        assert_eq!(d.list_enter(6), ListEnter::End(4..6));
        let d = doc("1. a\n  2. ");
        assert_eq!(d.list_enter(10), ListEnter::End(5..10));
    }

    #[test]
    fn undo_redo_and_coalesce() {
        let mut d = doc("");
        for (i, c) in ["a", "b", "c"].iter().enumerate() {
            d.replace(i..i, c, false, i..i, true);
        }
        assert_eq!(d.text, "abc");
        assert_eq!(d.undo(3..3), Some(0..0), "typing run is one step");
        assert_eq!(d.text, "");
        assert_eq!(d.undo(0..0), None);
        assert_eq!(d.redo(0..0), Some(3..3));
        assert_eq!(d.text, "abc");
        d.seal();
        d.replace(3..3, "d", false, 3..3, true);
        assert_eq!(d.undo(4..4), Some(3..3));
        assert_eq!(d.text, "abc", "seal splits typing runs");
        d.replace(0..0, "z", false, 0..0, false);
        assert_eq!(d.redo(0..0), None, "new edit clears redo");
    }

    #[test]
    fn undo_restores_bold() {
        let mut d = doc("abc");
        d.toggle_bold(0..3, 0..3);
        d.undo(0..3);
        assert!(d.bold.is_empty());
        d.redo(0..3);
        assert_eq!(d.bold, vec![0..3]);
    }

    #[test]
    fn word_and_line_helpers() {
        let t = "foo bar_1, baz\nnext";
        assert_eq!(line_range(t, 5), 0..14);
        assert_eq!(line_range(t, 14), 0..14);
        assert_eq!(line_range(t, 15), 15..19);
        assert_eq!(word_range(t, 5), 4..9);
        assert_eq!(word_range(t, 3), 3..4);
        assert_eq!(next_word(t, 0), 4);
        assert_eq!(next_word(t, 4), 9);
        assert_eq!(prev_word(t, 9), 4);
        assert_eq!(prev_word(t, 4), 0);
        assert_eq!(prev_word(t, 0), 0);
        assert_eq!(next_word("é a", 0), 3);
        assert_eq!(prev_char("aé", 3), 1);
        assert_eq!(next_char("aé", 1), 3);
    }

    fn bold_doc(s: &str, bold: Vec<Range<usize>>) -> Doc {
        Doc::new(s.into(), bold)
    }

    #[test]
    fn ctrl_t_converts_lines() {
        let mut d = doc("- a\n3. b\n  - c\nplain\n\n[x] done");
        let all = 0..d.text.len();
        let sel = d.convert_checkboxes(all).unwrap();
        assert_eq!(d.text, "[ ] a\n[ ] b\n  [ ] c\n[ ] plain\n\n[x] done");
        assert_eq!(sel.end, d.text.len());
    }

    #[test]
    fn ctrl_t_reverts_when_all_checkboxes() {
        let mut d = doc("[ ] a\n  [x] b\n\n");
        d.convert_checkboxes(0..d.text.len()).unwrap();
        assert_eq!(d.text, "- a\n  - b\n\n");
        let mut d = doc("\n\n");
        assert_eq!(d.convert_checkboxes(0..2), None);
    }

    #[test]
    fn ctrl_t_caret_line_only_and_selection_end() {
        let mut d = doc("- a\n- b\n- c");
        d.convert_checkboxes(4..4).unwrap();
        assert_eq!(d.text, "- a\n[ ] b\n- c");
        // Selection ending right after a newline does not touch the next line.
        let mut d = doc("- a\n- b");
        d.convert_checkboxes(0..4).unwrap();
        assert_eq!(d.text, "[ ] a\n- b");
    }

    #[test]
    fn ctrl_t_keeps_bold_and_is_one_undo() {
        // "- a\n3. b" with "a" and "b" bold.
        let mut d = bold_doc("- a\n3. b", vec![2..3, 7..8]);
        d.convert_checkboxes(0..8).unwrap();
        assert_eq!(d.text, "[ ] a\n[ ] b");
        assert_eq!(d.bold, vec![4..5, 10..11]);
        let sel = d.undo(0..0).unwrap();
        assert_eq!((d.text.as_str(), sel), ("- a\n3. b", 0..8));
        assert_eq!(d.bold, vec![2..3, 7..8]);
        assert!(d.undo(0..0).is_none(), "whole transform was one step");
        d.redo(0..0).unwrap();
        assert_eq!(d.text, "[ ] a\n[ ] b");
    }

    #[test]
    fn toggle_done_flips_one_byte() {
        let mut d = bold_doc("[ ] a\n[x] b\n[ ] c", vec![4..5]);
        let all = 0..d.text.len();
        // Mixed: any open means tick everything.
        let changed = d.toggle_done(all.clone(), all.clone());
        assert_eq!(changed, vec![(0, true), (12, true)]);
        assert_eq!(d.text, "[x] a\n[x] b\n[x] c");
        assert_eq!(d.bold, vec![4..5]);
        // All done: untick everything.
        d.toggle_done(all.clone(), all);
        assert_eq!(d.text, "[ ] a\n[ ] b\n[ ] c");
        d.undo(0..0);
        d.undo(0..0);
        assert_eq!(d.text, "[ ] a\n[x] b\n[ ] c");
        assert!(d.toggle_done(0..0, 0..0).len() == 1);
    }

    #[test]
    fn marker_helpers_match_checkbox_scan() {
        let t = "x\n [x] hi\n[ ] yo\n[ ] ";
        for i in 0..=t.len() {
            if !t.is_char_boundary(i) {
                continue;
            }
            let containing = checkboxes(t)
                .iter()
                .find(|c| c.marker < i && i < c.marker + MARKER_LEN)
                .map(|c| c.marker);
            assert_eq!(marker_containing(t, i), containing, "containing at {i}");
            let ends = checkboxes(t).iter().any(|c| c.marker + MARKER_LEN == i);
            assert_eq!(marker_ends_at(t, i), ends, "ends at {i}");
        }
    }

    #[test]
    fn list_enter_checkboxes() {
        let d = doc("[ ] a");
        assert_eq!(d.list_enter(5), ListEnter::Continue("\n[ ] ".into()));
        let d = doc("  [x] a");
        assert_eq!(d.list_enter(7), ListEnter::Continue("\n  [ ] ".into()));
        let d = doc("[ ] a\n[ ] ");
        assert_eq!(d.list_enter(10), ListEnter::End(6..10));
        let d = doc("[ ] a");
        assert_eq!(d.list_enter(2), ListEnter::Plain, "caret inside marker");
        assert_eq!(
            checkboxes("x\n [x] hi\n[ ] yo"),
            vec![
                Checkbox {
                    marker: 3,
                    done: true,
                    item: 7..9
                },
                Checkbox {
                    marker: 10,
                    done: false,
                    item: 14..16
                },
            ]
        );
    }
}
