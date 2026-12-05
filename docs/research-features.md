# Notes: Feature Research and MVP Spec

Single-window, always-on-top sticky notes app. Windows 11, Rust/GPUI, dark UI, warm white default text.
"MVP" = required for first release. Opinions are deliberate; the owner's brief is "minimal, clean, professional".

## 0. What the research showed

- **Windows Sticky Notes**: Ctrl+B / Ctrl+I / Ctrl+U, Ctrl+T strikethrough, Ctrl+Shift+L bullets, Ctrl+D delete, Ctrl+Tab cycles notes. No highlight or font picker documented. [Microsoft shortcuts](https://support.microsoft.com/article/feb2133e-5b3e-4447-8c71-9803349eeeb5)
- **Apple Stickies**: Float on Top, a Fonts window, Tab/Shift+Tab for list levels, and Return twice to end a list. Avoid the double-Return exit; one Return on an empty item should exit. [Apple guide](https://support.apple.com/en-am/guide/stickies)
- **Tot**: capped at 7 notes, switched with 7 colour dots. Reviewers flag the lack of undo/version history. [App Store](https://apps.apple.com/gb/app/tot/id1491071483?mt=12)
- **Raycast Notes**: floating window on a hotkey, pinned notes, a switcher, Markdown. [Raycast](https://www.raycast.com/blog/raycast-notes)
- **Notion**: "1. ", "- " and "* " + Space start lists; numbers are generated automatically. [Notion](https://www.notion.com/en-gb/help/keyboard-shortcuts)
- **Bear**: Enter on an empty list item has behaved inconsistently across versions; numbered lists continue across line breaks. [Bear forum](https://community.bear.app/t/enter-after-an-empty-list-doesnt-delete-anymore-the-bullet/14762)
- **Obsidian**: auto-renumbers on Enter; users complain it fights non-sequential starts. [Obsidian forum](https://forum.obsidian.md/t/automatically-keep-numbered-list-ordered-in-editor-adding-removing-swapping/28428/24)
- **Windows Sticky Notes deletion**: no "recently deleted" UI found. An undo toast fills that gap.
- **Not researched**: Zed (no note feature relevant here).

## 1. Editing behaviours

Store lists as structure, per line: `list` (none | bullet | number | check), `level` (0 to 3), `checked`. **Numbers are derived at render, never stored.** Renumbering is then free.

| Input | Rule |
|---|---|
| `1. ` + Space at line start | Starts a numbered list. The typed number is the start (default 1). Later items are start+1, start+2... |
| Enter on non-empty item | New item, same kind and level, number = previous + 1 |
| Enter on empty item | Exits the list: marker removed, plain line. One press. |
| Shift+Enter | Soft line break inside the item; no new item |
| Backspace at start of item | Level > 0: outdent. Level 0: remove marker, keep text as a plain line. |
| Insert or delete an item | Renumber following siblings at the same level until the list ends. Nested lists restart at 1 under each parent. |
| `- ` or `* ` + Space | Bullet (rendered •) |
| `[ ] ` + Space | Unchecked box ☐. `[x] ` gives ☑. |
| Click ☐/☑, or Ctrl+Enter | Toggle |
| Checked item | Text dims to about 55% opacity. No automatic strikethrough. |
| Tab / Shift+Tab in a list | Indent / outdent, max 3 levels |
| Tab outside a list | Inserts 4 spaces. Never moves focus. |

**Inline Markdown**: support only the line-start list triggers above. Do not support `**bold**`, `*italic*`, `` `code` ``, `#` headings, `[links]()` or `---` rules. Ctrl+B is the path for styling, sticky notes are for literal typed text, and each Markdown rule adds rendering edge cases. A `*` or `1.` mid-line stays literal.

## 2. Formatting set

**Inline styles**

| Style | Verdict |
|---|---|
| Bold | MVP, Ctrl+B |
| Highlight | MVP, Ctrl+Shift+H |
| Text colour | MVP, swatch popover |
| Font family | MVP, applies to selection |
| Italic | Later, Ctrl+I |
| Strikethrough | Later, Ctrl+Shift+X (checklists) |
| Underline | Skip. Reads as a link, and there are no links. |

**Highlight backgrounds** (warm white `#F2E8D8` text stays at roughly 5:1 to 7:1 on each)

| Name | Hex |
|---|---|
| Amber | `#7A5A12` |
| Sage | `#3D6B3A` |
| Teal | `#2F5F6E` |
| Rose | `#7A3B45` |
| Violet | `#54407A` |

**Text colours** (all at or above 4.5:1 on `#1A1A1A`)

| Name | Hex |
|---|---|
| Warm white (default) | `#F2E8D8` |
| Amber | `#E3B865` |
| Sage | `#A8C79A` |
| Sky | `#8FB8DE` |
| Rose | `#E09A9A` |
| Lavender | `#B9A6E0` |
| Warm grey | `#9A948A` |

**Fonts** (all ship with Windows 11, per [Microsoft's Windows 11 font list](https://learn.microsoft.com/typography/fonts/windows_11_font_list))

| Font | Role |
|---|---|
| Segoe UI Variable | Default. Matches the OS UI. |
| Candara | Warm humanist sans, alternative body face |
| Georgia | Serif for longer notes |
| Cascadia Mono | Monospace for data and code |
| Consolas (optional) | Older monospace alternative |

Verify in GPUI that "Segoe UI Variable" resolves to the Text optical size at body sizes, and fall back to Segoe UI if it doesn't.

## 3. Keyboard shortcuts

Avoid Windows-reserved keys: Win+*, Alt+F4, Ctrl+Esc, Ctrl+Alt+Del.

| Action | Keys | Phase |
|---|---|---|
| New note | Ctrl+N | MVP |
| Delete note | Ctrl+Shift+Backspace (also Ctrl+W, as the owner asked) | MVP |
| Undo / Redo | Ctrl+Z / Ctrl+Y (also Ctrl+Shift+Z) | MVP |
| Next / previous note | Ctrl+Tab / Ctrl+Shift+Tab | MVP |
| Bold | Ctrl+B | MVP |
| Highlight | Ctrl+Shift+H | MVP |
| Bullet list | Ctrl+Shift+L (Sticky Notes precedent) | MVP |
| Numbered list | Ctrl+Shift+7 | MVP |
| Toggle checkbox | Ctrl+Enter | MVP |
| Indent / outdent | Tab / Shift+Tab | MVP |
| Soft line break | Shift+Enter | MVP |
| Collapse / expand | Ctrl+. (double-click titlebar also works) | MVP |
| Settings | Ctrl+, | MVP |
| Italic | Ctrl+I | Later |
| Strikethrough | Ctrl+Shift+X | Later |
| Show / hide window (global) | Ctrl+Alt+N as a candidate; check for conflicts | Later |

Ctrl+W conventionally means "close", so the undo toast is the safety net for it.

## 4. Multiple notes model

- **Recommend: a dot pager in the titlebar strip.** One dot per note, active filled. Click to switch. Up to 7 dots; beyond that show `‹ 8 / 14 ›`. Hovering a dot shows that note's first line. Ctrl+Tab cycles and Ctrl+N creates and switches.
- **Why not tabs**: they eat width in a thin strip. **Why not a list view**: it adds a second screen of chrome. Tot's 7-dot model is the precedent.
- **Delete**: Ctrl+Shift+Backspace or Ctrl+W removes the active note immediately, with no confirm dialog. A bottom toast shows "Note deleted  [Undo]" for 5 s. Undo restores text, styles and dot position, via the button or Ctrl+Z while the toast is up. After the toast expires the note is gone. Deleting the last note creates a fresh empty one.
- **Later**: keep deleted notes in a `trash` array in `notes.json` for 7 days.

## 5. Settings page

Opens from the circle button top-right of the titlebar, or Ctrl+,. It replaces the note body as an in-window panel. Esc closes it.

| # | Setting | Control | Default | Phase |
|---|---|---|---|---|
| 1 | Default font | dropdown (4 to 5 fonts) | Segoe UI Variable | MVP |
| 2 | Font size | stepper, 10 to 24 px | 14 px | MVP |
| 3 | Default text colour | 7 swatches | `#F2E8D8` | MVP |
| 4 | Always on top | toggle | On | MVP |
| 5 | Reduce motion | toggle | Follow Windows "Animation effects" | MVP |
| 6 | Background tint | 4 swatches (`#1A1A1A`, graphite, ink blue, warm brown) | `#1A1A1A` | Later |
| 7 | Window opacity | slider, 60 to 100% | 100% | Later |
| 8 | Launch at Windows startup | toggle | Off | Later |
| 9 | Global show / hide hotkey | key recorder | Ctrl+Alt+N (candidate) | Later |

**Skipped**: spell-check (Windows covers it, and it's clutter here), an auto-numbering toggle (always on; a toggle is noise), a light theme (the owner wants dark), accounts or sync.

## 6. Animation (snappy)

Rules: 120 to 180 ms, ease-out for entering and expanding, ease-in-out for crossfades. No springs or bounce. Nothing over 250 ms. With Reduce motion on, use 0 ms or opacity only at 80 ms or less.

| Element | Duration | Curve | Notes |
|---|---|---|---|
| Collapse / expand height | 150 ms collapse, 180 ms expand | ease-out cubic | Step the window height per frame. If native resize jitters, fade content over 100 ms and snap the size. |
| Settings panel in / out | 160 ms / 120 ms | ease-out | Opacity plus 12 px translateX. Not a full slide. |
| Note switch | 100 ms | ease-in-out | Opacity crossfade only, no slide |
| Toast in / out | 150 ms / 120 ms | ease-out | Opacity plus 8 px translateY. Auto-dismiss after 5 s. |
| Hover / press feedback | 80 ms | linear | Background colour only |
| Active dot | 120 ms | ease-out | Colour and size |
| Delete | 120 ms | ease-in | Fade, then remove. No shrink. |

**Do NOT animate**: typing, caret, text reflow, applying bold / colour / highlight / font, list renumbering, checkbox toggle, always-on-top change, dragging (window follows the cursor 1:1), scrolling, or first show at startup (appear instantly).

## 7. Persistence

- **Location**: `%APPDATA%\Notes\notes.json`. Create the folder on first run. Keep `notes.json.bak` (the previous good copy) and write through `notes.json.tmp`.
- **Atomic write**: serialise, write the temp file, flush it (`sync_all`), then rename over `notes.json`. Rust's `std::fs::rename` on Windows replaces the target via `MoveFileEx`. Never write `notes.json` in place.
- **Debounce**: save 500 ms after the last edit, and force a save if the document has been dirty for 2 s so long typing still persists.
- **Save immediately on**: note switch, collapse / expand, delete, settings change, focus loss, and window move or resize end (debounced).
- **Shutdown**: handle `WM_QUERYENDSESSION` and `WM_ENDSESSION` and flush synchronously. The file is small, so this is fast. A crash loses at most about 2 s of typing.
- **Load**: if `notes.json` is corrupt, load `.bak`. If that is also bad, start empty and keep the corrupt file as `notes.corrupt-<timestamp>.json`. Don't overwrite it silently.
- **Window restore**: if the saved position is off every monitor, move to the primary monitor.
- **Store**: text, list structure, style spans, the active note, window position and size, collapsed flag and expanded height, and settings. Do not store undo history.

Schema sketch (spec, not code):

```json
{
  "version": 1,
  "active": "n_ab12",
  "window": {"x": 1600, "y": 80, "w": 320, "h": 360, "collapsed": false, "expandedH": 360},
  "settings": {"font": "Segoe UI Variable", "size": 14, "color": "#F2E8D8", "alwaysOnTop": true, "reduceMotion": null},
  "notes": [{
    "id": "n_ab12",
    "updated": "2026-12-05T16:00:00Z",
    "lines": [{
      "text": "Buy milk", "list": "check", "level": 0, "checked": false,
      "spans": [{"s": 0, "e": 3, "b": true, "hl": "amber", "c": "#E3B865", "f": "Candara"}]
    }]
  }]
}
```

## Open items to verify

- Segoe UI Variable family resolution in GPUI (section 2).
- Ctrl+Alt+N conflicts on the owner's machine (section 3).
- Shutdown flush time under `WM_QUERYENDSESSION` on a real PC (section 7).
