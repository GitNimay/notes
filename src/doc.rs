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
        !range.is_empty()
            && self
                .bold
                .iter()
                .any(|b| b.start <= range.start && b.end >= range.end)
    }

    /// Whether the character just before `pos` is bold (typing continues the style).
    pub fn bold_before(&self, pos: usize) -> bool {
        self.bold.iter().any(|b| b.start < pos && b.end >= pos)
    }

    /// Decide what Enter does with the caret at `cursor`.
    pub fn list_enter(&self, cursor: usize) -> ListEnter {
        let line = line_range(&self.text, cursor);
        let text = &self.text[line.clone()];
        let rest = text.trim_start_matches([' ', '\t']);
        let indent = text.len() - rest.len();
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let (marker_len, next) = if rest.starts_with("- ") {
            (2, "- ".to_string())
        } else if digits > 0 && rest[digits..].starts_with(". ") {
            match rest[..digits].parse::<u64>() {
                Ok(n) => (digits + 2, format!("{}. ", n + 1)),
                Err(_) => return ListEnter::Plain,
            }
        } else {
            return ListEnter::Plain;
        };
        if cursor < line.start + indent + marker_len {
            ListEnter::Plain
        } else if rest.len() == marker_len {
            ListEnter::End(line)
        } else {
            ListEnter::Continue(format!("\n{}{}", &text[..indent], next))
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

/// Merge overlapping or touching ranges and drop empty ones.
fn normalize(v: &mut Vec<Range<usize>>) {
    v.retain(|r| r.start < r.end);
    v.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(v.len());
    for r in v.drain(..) {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    *v = out;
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
}
