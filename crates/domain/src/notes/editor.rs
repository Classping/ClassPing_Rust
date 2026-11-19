//! Editing a note's Markdown source: toolbar commands, table Tab, the budget.
//!
//! Port of what the web's `components/NoteEditor.tsx` does, for a plain-text
//! editor. The web edits a `contentEditable` DOM with `execCommand` and
//! serialises it back with `htmlToMd`; the desktop edits the Markdown itself,
//! so each toolbar command here rewrites the source and says where the
//! selection lands. Offsets are UTF-8 byte offsets, which is what Slint's
//! text input reports.
//!
//! Ported: headings and body text, bold, italic, underline, highlight, the
//! five pens and "default colour", bulleted, numbered and checklist lines,
//! quote, inline code, code block, two columns, a starter 3x3 table, link,
//! Tab and Shift+Tab between table cells (a new row off the last cell), and
//! the near-full and full budget warnings. Not ported: emoji (the OS picker
//! does it), paste-as-plain-text (the source editor only holds plain text),
//! and table row/column delete (a line delete in the source).

use super::markdown::{is_table_delimiter, split_row};
use super::{MAX_NOTE_CHARS, NoteColor, block_marker_len, is_js_space, js_len};

/// The result of an edit: the new text and the selection to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub text: String,
    pub anchor: usize,
    pub cursor: usize,
}

/// A toolbar command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Heading(u8),
    Body,
    Bold,
    Italic,
    Underline,
    Highlight,
    Pen(NoteColor),
    /// Back to the default ink: drops a `[[pen|...]]` around the selection.
    DefaultInk,
    Bullet,
    Numbered,
    Checklist,
    Quote,
    InlineCode,
    CodeBlock,
    Columns,
    Table,
    Link,
}

impl Format {
    /// The names the Slint toolbar sends: `h1`, `bold`, `pen-red`...
    pub fn parse(name: &str) -> Option<Self> {
        if let Some(pen) = name.strip_prefix("pen-") {
            return NoteColor::from_name(pen).map(Self::Pen);
        }
        Some(match name {
            "h1" => Self::Heading(1),
            "h2" => Self::Heading(2),
            "h3" => Self::Heading(3),
            "body" => Self::Body,
            "bold" => Self::Bold,
            "italic" => Self::Italic,
            "underline" => Self::Underline,
            "highlight" => Self::Highlight,
            "ink" => Self::DefaultInk,
            "bullet" => Self::Bullet,
            "numbered" => Self::Numbered,
            "checklist" => Self::Checklist,
            "quote" => Self::Quote,
            "code" => Self::InlineCode,
            "code-block" => Self::CodeBlock,
            "columns" => Self::Columns,
            "table" => Self::Table,
            "link" => Self::Link,
            _ => return None,
        })
    }

    /// The command a Ctrl/Cmd shortcut runs, as in the web editor: B, I, U.
    pub fn for_shortcut(key: &str) -> Option<Self> {
        match key.to_lowercase().as_str() {
            "b" => Some(Self::Bold),
            "i" => Some(Self::Italic),
            "u" => Some(Self::Underline),
            _ => None,
        }
    }
}

/// `offset` moved back to a character boundary inside `text`.
fn clamp(text: &str, offset: usize) -> usize {
    let mut at = offset.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The byte range of the line holding `at` (without its `\n`).
fn line_at(text: &str, at: usize) -> (usize, usize) {
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    (start, end)
}

/// Apply a toolbar command to `text` with the selection `anchor..cursor`.
pub fn apply(text: &str, anchor: usize, cursor: usize, format: Format) -> Edit {
    let (a, c) = (clamp(text, anchor), clamp(text, cursor));
    let (start, end) = (a.min(c), a.max(c));
    match format {
        Format::Heading(level) => {
            let prefix = format!("{} ", "#".repeat(usize::from(level.clamp(1, 3))));
            lines(text, start, end, |all| {
                let on = all.iter().all(|l| marker(l) == prefix);
                all.iter()
                    .map(|l| {
                        if on {
                            body(l).to_owned()
                        } else {
                            format!("{prefix}{}", body(l))
                        }
                    })
                    .collect()
            })
        }
        Format::Body => lines(text, start, end, |all| {
            all.iter().map(|l| body(l).to_owned()).collect()
        }),
        Format::Bullet => toggle_lines(text, start, end, |_| "- ".into(), |m| m == "- " || m == "* "),
        Format::Numbered => toggle_lines(text, start, end, |i| format!("{}. ", i + 1), is_numbered),
        Format::Quote => toggle_lines(text, start, end, |_| "> ".into(), |m| m.starts_with('>')),
        Format::Checklist => lines(text, start, end, |all| {
            let on = all.iter().all(|l| is_check(marker(l)));
            all.iter()
                .map(|l| match (on, is_check(marker(l))) {
                    // Checklist off: back to a plain bulleted list, as the web does.
                    (true, _) => format!("- {}", body(l)),
                    // Already a checkbox: keep its tick.
                    (false, true) => (*l).to_owned(),
                    (false, false) => format!("- [ ] {}", body(l)),
                })
                .collect()
        }),
        Format::Bold => wrap(text, start, end, "**", "**"),
        Format::Italic => wrap(text, start, end, "*", "*"),
        Format::Underline => wrap(text, start, end, "__", "__"),
        Format::Highlight => wrap(text, start, end, "==", "=="),
        Format::InlineCode => wrap(text, start, end, "`", "`"),
        Format::Pen(pen) => paint(text, start, end, Some(pen)),
        Format::DefaultInk => paint(text, start, end, None),
        Format::CodeBlock => code_block(text, start, end),
        Format::Columns => insert_block(
            text,
            start,
            ":::columns\n:::col\n\n:::col\n\n:::",
            ":::columns\n:::col\n".len(),
        ),
        Format::Table => insert_block(
            text,
            start,
            "|  |  |  |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |",
            "| ".len(),
        ),
        Format::Link => link(text, start, end),
    }
}

/* ── line commands ───────────────────────────────────────────────────── */

/// The block marker a line starts with (`## `, `- [ ] `, `1. `, `> `...).
fn marker(line: &str) -> &str {
    &line[..block_marker_len(line)]
}

/// A line without its block marker.
fn body(line: &str) -> &str {
    &line[block_marker_len(line)..]
}

fn is_check(marker: &str) -> bool {
    let m = marker.trim_start_matches(is_js_space);
    m.len() > 2 && (m.starts_with('-') || m.starts_with('*')) && m.contains('[')
}

fn is_numbered(marker: &str) -> bool {
    marker
        .trim_start_matches(is_js_space)
        .starts_with(|c: char| c.is_ascii_digit())
}

/// Rewrite every line the selection touches. The result selects the whole
/// rewritten run (or puts the caret at its end when nothing was selected).
fn lines(text: &str, start: usize, end: usize, rewrite: impl Fn(&[&str]) -> Vec<String>) -> Edit {
    let from = line_at(text, start).0;
    let to = line_at(text, end).1;
    let old: Vec<&str> = text[from..to].split('\n').collect();
    let new = rewrite(&old).join("\n");
    let out = format!("{}{new}{}", &text[..from], &text[to..]);
    let last = from + new.len();
    if start == end {
        Edit {
            text: out,
            anchor: last,
            cursor: last,
        }
    } else {
        Edit {
            text: out,
            anchor: from,
            cursor: last,
        }
    }
}

/// Turn a list or quote marker on for every line, or off when all have it.
fn toggle_lines(
    text: &str,
    start: usize,
    end: usize,
    prefix: impl Fn(usize) -> String,
    has: impl Fn(&str) -> bool,
) -> Edit {
    lines(text, start, end, |all| {
        let on = all.iter().all(|l| has(marker(l)));
        all.iter()
            .enumerate()
            .map(|(i, l)| {
                if on {
                    body(l).to_owned()
                } else {
                    format!("{}{}", prefix(i), body(l))
                }
            })
            .collect()
    })
}

/* ── inline commands ─────────────────────────────────────────────────── */

/// Wrap the selection in a marker pair, or unwrap it when it already is.
///
/// Edge spaces stay outside the markers (`** a**` would not parse), and a
/// selection over several lines is wrapped line by line, because the
/// dialect's inline markers never cross a line.
fn wrap(text: &str, start: usize, end: usize, open: &str, close: &str) -> Edit {
    let sel = &text[start..end];
    // Already wrapped, inside or just outside the selection: take it off.
    if sel.len() >= open.len() + close.len()
        && sel.starts_with(open)
        && sel.ends_with(close)
        && !sel.contains('\n')
    {
        let inner = &sel[open.len()..sel.len() - close.len()];
        let out = format!("{}{inner}{}", &text[..start], &text[end..]);
        return Edit {
            text: out,
            anchor: start,
            cursor: start + inner.len(),
        };
    }
    if start != end && text[..start].ends_with(open) && text[end..].starts_with(close) {
        let from = start - open.len();
        let out = format!("{}{sel}{}", &text[..from], &text[end + close.len()..]);
        return Edit {
            text: out,
            anchor: from,
            cursor: from + sel.len(),
        };
    }
    if start == end {
        let out = format!("{}{open}{close}{}", &text[..start], &text[start..]);
        let at = start + open.len();
        return Edit {
            text: out,
            anchor: at,
            cursor: at,
        };
    }
    let wrapped: Vec<String> = sel
        .split('\n')
        .map(|line| {
            let core = line.trim_matches(is_js_space);
            if core.is_empty() {
                return line.to_owned();
            }
            let lead = &line[..line.len() - line.trim_start_matches(is_js_space).len()];
            let trail = &line[line.trim_end_matches(is_js_space).len()..];
            format!("{lead}{open}{core}{close}{trail}")
        })
        .collect();
    let new = wrapped.join("\n");
    let out = format!("{}{new}{}", &text[..start], &text[end..]);
    Edit {
        text: out,
        anchor: start,
        cursor: start + new.len(),
    }
}

/// Where a `[[pen|` marker ending exactly at `at` starts, and its length.
fn pen_open_before(text: &str, at: usize) -> Option<usize> {
    NoteColor::ALL
        .into_iter()
        .map(|pen| format!("[[{}|", pen.name()))
        .find(|open| text[..at].ends_with(open.as_str()))
        .map(|open| open.len())
}

/// Colour the selection with a pen, swap the pen it already has, or (with
/// `None`) take the pen off.
fn paint(text: &str, start: usize, end: usize, pen: Option<NoteColor>) -> Edit {
    let sel = &text[start..end];
    let open = pen.map(|p| format!("[[{}|", p.name()));
    // The selection sits right inside a coloured run: swap or remove its pen.
    if let Some(len) = pen_open_before(text, start)
        && text[end..].starts_with("]]")
    {
        let from = start - len;
        let opener = open.unwrap_or_default();
        let closer = if pen.is_some() { "]]" } else { "" };
        let out = format!("{}{opener}{sel}{closer}{}", &text[..from], &text[end + 2..]);
        let at = from + opener.len();
        return Edit {
            text: out,
            anchor: at,
            cursor: at + sel.len(),
        };
    }
    // The selection is a whole coloured run, markers included.
    if let Some(rest) = sel.strip_prefix("[[")
        && let Some(bar) = rest.find('|')
        && NoteColor::from_name(&rest[..bar]).is_some()
        && sel.len() >= 2 + bar + 1 + 2
        && sel.ends_with("]]")
    {
        let inner = &sel[3 + bar..sel.len() - 2];
        let run = match pen {
            Some(p) => format!("[[{}|{inner}]]", p.name()),
            None => inner.to_owned(),
        };
        let out = format!("{}{run}{}", &text[..start], &text[end..]);
        return Edit {
            text: out,
            anchor: start,
            cursor: start + run.len(),
        };
    }
    match open {
        Some(open) => wrap(text, start, end, &open, "]]"),
        None => Edit {
            text: text.to_owned(),
            anchor: start,
            cursor: end,
        },
    }
}

/// `[text](https://)` with the address selected, ready to be typed over.
/// Only `http(s)` and `mailto` links render (see `safe_href`), so a
/// half-typed or unsafe address stays visible as plain text.
fn link(text: &str, start: usize, end: usize) -> Edit {
    let words = text[start..end].trim();
    let words = if words.is_empty() || words.contains('\n') {
        "link"
    } else {
        words
    };
    let inserted = format!("[{words}](https://)");
    let out = format!("{}{inserted}{}", &text[..start], &text[end..]);
    let url = start + words.len() + 3;
    Edit {
        text: out,
        anchor: url,
        cursor: url + "https://".len(),
    }
}

/* ── block inserts ───────────────────────────────────────────────────── */

/// Fence the selected lines as a code block, or open an empty one.
fn code_block(text: &str, start: usize, end: usize) -> Edit {
    let from = line_at(text, start).0;
    let to = line_at(text, end).1;
    let inner = &text[from..to];
    let out = format!("{}```\n{inner}\n```{}", &text[..from], &text[to..]);
    let caret = from + 4 + inner.len();
    Edit {
        text: out,
        anchor: if start == end { caret } else { from + 4 },
        cursor: caret,
    }
}

/// Put a block after the caret's line, the way the web drops columns and
/// tables at the top level: an empty line the caret rested on is replaced,
/// and an empty line always follows so there's somewhere to write after it.
fn insert_block(text: &str, at: usize, block: &str, caret_in_block: usize) -> Edit {
    let (from, to) = line_at(text, at);
    let line_is_blank = text[from..to].trim().is_empty();
    let (head, tail) = if line_is_blank {
        (&text[..from], &text[to..])
    } else {
        (&text[..to], &text[to..])
    };
    let joiner = if line_is_blank { "" } else { "\n" };
    let out = format!("{head}{joiner}{block}\n{tail}");
    let caret = head.len() + joiner.len() + caret_in_block;
    Edit {
        text: out,
        anchor: caret,
        cursor: caret,
    }
}

/* ── tables: Tab walks the cells ─────────────────────────────────────── */

fn is_row(line: &str) -> bool {
    line.trim_start_matches(is_js_space).starts_with('|') && !is_table_delimiter(line)
}

/// Is the caret on a table row? Drives the status-line hint.
pub fn in_table(text: &str, cursor: usize) -> bool {
    let at = clamp(text, cursor);
    let (from, to) = line_at(text, at);
    text[from..to].trim_start_matches(is_js_space).starts_with('|')
}

/// The caret positions of each cell's text on one row: just after `| `.
fn cell_starts(line: &str, line_start: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'|' && (i == 0 || bytes[i - 1] != b'\\') && i + 1 < line.len() {
            let skip = usize::from(bytes.get(i + 1) == Some(&b' '));
            let pos = i + 1 + skip;
            // A trailing pipe ends the row; it isn't the start of a cell.
            if line[i + 1..].trim().is_empty() {
                continue;
            }
            out.push(line_start + pos.min(line.len()));
        }
    }
    out
}

/// Tab (or Shift+Tab) inside a table: move to the next (previous) cell, and
/// off the last cell add a row, as the web editor does. None outside a table,
/// so Tab keeps its ordinary meaning there.
pub fn table_tab(text: &str, cursor: usize, backwards: bool) -> Option<Edit> {
    let at = clamp(text, cursor);
    let (from, _) = line_at(text, at);
    if !in_table(text, at) {
        return None;
    }
    // Every row of this table, top to bottom, with its byte range.
    let mut first = from;
    while first > 0 {
        let (s, e) = line_at(text, first - 1);
        if !text[s..e].trim_start_matches(is_js_space).starts_with('|') {
            break;
        }
        first = s;
    }
    let mut rows = Vec::new();
    let mut pos = first;
    loop {
        let (s, e) = line_at(text, pos);
        if !text[s..e].trim_start_matches(is_js_space).starts_with('|') {
            break;
        }
        if is_row(&text[s..e]) {
            rows.push((s, e));
        }
        if e >= text.len() {
            break;
        }
        pos = e + 1;
    }
    let cells: Vec<usize> = rows
        .iter()
        .flat_map(|&(s, e)| cell_starts(&text[s..e], s))
        .collect();
    let here = cells.iter().rposition(|&c| c <= at.max(from));
    let keep = |c: usize| Edit {
        text: text.to_owned(),
        anchor: c,
        cursor: c,
    };
    if backwards {
        let target = match here {
            Some(i) if cells[i] < at => cells[i],
            Some(i) if i > 0 => cells[i - 1],
            _ => return Some(keep(at)),
        };
        return Some(keep(target));
    }
    match here.map(|i| i + 1).unwrap_or(0) {
        next if next < cells.len() => Some(keep(cells[next])),
        _ => {
            // Off the last cell: a new empty row as wide as the header.
            let (hs, he) = *rows.first()?;
            let width = split_row(&text[hs..he]).len().max(1);
            let (_, last_end) = *rows.last()?;
            let row = format!("|{}", "  |".repeat(width));
            let out = format!("{}\n{row}{}", &text[..last_end], &text[last_end..]);
            let caret = last_end + 1 + 2;
            Some(Edit {
                text: out,
                anchor: caret,
                cursor: caret,
            })
        }
    }
}

/* ── budget ──────────────────────────────────────────────────────────── */

/// How full a note is, as the web editor's footer shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub chars: usize,
    /// Past 90%: the count appears, in the warning ink.
    pub near: bool,
    /// Past the cap: saving is refused.
    pub full: bool,
}

pub fn budget(body: &str) -> Budget {
    let chars = js_len(body);
    Budget {
        chars,
        near: chars * 10 > MAX_NOTE_CHARS * 9,
        full: chars > MAX_NOTE_CHARS,
    }
}

/// `18,500` the way `toLocaleString()` writes it in English.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// "18,500 / 20,000" once the note nears its cap, else empty.
pub fn budget_label(b: Budget) -> String {
    if b.near || b.full {
        format!("{} / {}", thousands(b.chars), thousands(MAX_NOTE_CHARS))
    } else {
        String::new()
    }
}

/// The editor's footer line, in the web's order of importance. The desktop
/// saves on Save or Ctrl/Cmd+S rather than as you type, so "Saving…" reads
/// "Unsaved changes" here.
pub fn status_label(b: Budget, in_table: bool, dirty: bool) -> &'static str {
    if b.full {
        "This note is full, nothing more will be saved"
    } else if in_table {
        "Tab moves between cells, Tab at the last cell adds a row"
    } else if dirty {
        "Unsaved changes"
    } else {
        "Saved"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Apply `format` to text whose selection is marked `«...»`, or whose
    /// caret is `^`, and draw the result the same way.
    fn run(marked: &str, format: Format) -> String {
        let (text, a, c) = unmark(marked);
        show(&apply(&text, a, c, format))
    }

    fn unmark(marked: &str) -> (String, usize, usize) {
        if let Some(at) = marked.find('^') {
            return (marked.replacen('^', "", 1), at, at);
        }
        let a = marked.find('«').unwrap_or(0);
        let text = marked.replacen('«', "", 1);
        let c = text.find('»').unwrap_or(text.len());
        (text.replacen('»', "", 1), a, c)
    }

    fn show(e: &Edit) -> String {
        let (s, t) = (e.anchor.min(e.cursor), e.anchor.max(e.cursor));
        if s == t {
            format!("{}^{}", &e.text[..s], &e.text[s..])
        } else {
            format!("{}«{}»{}", &e.text[..s], &e.text[s..t], &e.text[t..])
        }
    }

    #[test]
    fn toolbar_names_parse() {
        assert_eq!(Format::parse("h2"), Some(Format::Heading(2)));
        assert_eq!(Format::parse("pen-blue"), Some(Format::Pen(NoteColor::Blue)));
        assert_eq!(Format::parse("pen-chartreuse"), None);
        assert_eq!(Format::parse("code-block"), Some(Format::CodeBlock));
        assert_eq!(Format::for_shortcut("B"), Some(Format::Bold));
        assert_eq!(Format::for_shortcut("s"), None);
    }

    #[test]
    fn bold_wraps_and_unwraps() {
        assert_eq!(run("a «word» b", Format::Bold), "a «**word**» b");
        assert_eq!(run("a «**word**» b", Format::Bold), "a «word» b");
        assert_eq!(run("a **«word»** b", Format::Bold), "a «word» b");
        assert_eq!(run("a ^b", Format::Bold), "a **^**b");
    }

    #[test]
    fn wrapping_leaves_edge_spaces_outside_and_works_per_line() {
        assert_eq!(run("« two words »", Format::Italic), "« *two words* »");
        assert_eq!(run("«one\n\ntwo»", Format::Underline), "«__one__\n\n__two__»");
    }

    #[test]
    fn highlight_code_and_underline_use_the_dialects_markers() {
        assert_eq!(run("«x»", Format::Highlight), "«==x==»");
        assert_eq!(run("«x»", Format::InlineCode), "«`x`»");
        assert_eq!(run("«x»", Format::Underline), "«__x__»");
    }

    #[test]
    fn pens_paint_swap_and_wash_off() {
        assert_eq!(
            run("a «late» b", Format::Pen(NoteColor::Red)),
            "a «[[red|late]]» b"
        );
        assert_eq!(
            run("a [[red|«late»]] b", Format::Pen(NoteColor::Blue)),
            "a [[blue|«late»]] b"
        );
        assert_eq!(run("a [[red|«late»]] b", Format::DefaultInk), "a «late» b");
        assert_eq!(
            run("a «[[red|late]]» b", Format::Pen(NoteColor::Green)),
            "a «[[green|late]]» b"
        );
        assert_eq!(run("a «[[red|late]]» b", Format::DefaultInk), "a «late» b");
        assert_eq!(run("a «late» b", Format::DefaultInk), "a «late» b");
    }

    #[test]
    fn headings_replace_any_block_marker_and_toggle_off() {
        assert_eq!(run("Cells^", Format::Heading(1)), "# Cells^");
        assert_eq!(run("## Cells^", Format::Heading(1)), "# Cells^");
        assert_eq!(run("# Cel^ls", Format::Heading(1)), "Cells^");
        assert_eq!(run("- item^", Format::Heading(3)), "### item^");
        assert_eq!(run("> quote^", Format::Body), "quote^");
    }

    #[test]
    fn lists_apply_to_every_selected_line() {
        assert_eq!(run("«a\nb»", Format::Bullet), "«- a\n- b»");
        assert_eq!(run("«- a\n- b»", Format::Bullet), "«a\nb»");
        assert_eq!(run("«a\nb\nc»", Format::Numbered), "«1. a\n2. b\n3. c»");
        assert_eq!(run("x\n«a»", Format::Quote), "x\n«> a»");
    }

    #[test]
    fn checklist_keeps_ticks_and_turns_off_to_bullets() {
        assert_eq!(
            run("«- [x] done\nnew»", Format::Checklist),
            "«- [x] done\n- [ ] new»"
        );
        assert_eq!(
            run("«- [x] done\n- [ ] new»", Format::Checklist),
            "«- done\n- new»"
        );
        assert_eq!(run("- item^", Format::Checklist), "- [ ] item^");
    }

    #[test]
    fn code_block_fences_the_selected_lines() {
        assert_eq!(run("«let x = 1;»", Format::CodeBlock), "```\n«let x = 1;»\n```");
        assert_eq!(run("^", Format::CodeBlock), "```\n^\n```");
    }

    #[test]
    fn columns_and_tables_land_after_the_caret_line() {
        assert_eq!(
            run("intro^", Format::Columns),
            "intro\n:::columns\n:::col\n^\n:::col\n\n:::\n"
        );
        assert_eq!(
            run("^", Format::Columns),
            ":::columns\n:::col\n^\n:::col\n\n:::\n"
        );
        assert_eq!(
            run("a^\nb", Format::Table),
            "a\n| ^ |  |  |\n| --- | --- | --- |\n|  |  |  |\n|  |  |  |\n\nb"
        );
    }

    #[test]
    fn link_selects_the_address_to_type_over() {
        assert_eq!(
            run("see «slides» now", Format::Link),
            "see [slides](«https://») now"
        );
        assert_eq!(run("^", Format::Link), "[link](«https://»)");
    }

    #[test]
    fn offsets_inside_a_character_are_pulled_back() {
        let e = apply("é", 1, 1, Format::Bold);
        assert_eq!(e.text, "****é");
    }

    #[test]
    fn tab_walks_the_cells_and_adds_a_row_off_the_last() {
        let table = "| a | b |\n| --- | --- |\n| c | d |";
        let (text, at, _) = unmark("| a^ | b |\n| --- | --- |\n| c | d |");
        assert_eq!(text, table);
        assert_eq!(
            show(&table_tab(&text, at, false).unwrap()),
            "| a | ^b |\n| --- | --- |\n| c | d |"
        );
        let (_, at, _) = unmark("| a | b |\n| --- | --- |\n| c | d^ |");
        assert_eq!(
            show(&table_tab(table, at, false).unwrap()),
            "| a | b |\n| --- | --- |\n| c | d |\n| ^ |  |"
        );
        let (_, at, _) = unmark("| a | b |\n| --- | --- |\n| ^c | d |");
        assert_eq!(
            show(&table_tab(table, at, true).unwrap()),
            "| a | ^b |\n| --- | --- |\n| c | d |"
        );
        assert_eq!(table_tab("plain", 2, false), None);
    }

    #[test]
    fn in_table_reads_the_caret_line() {
        assert!(in_table("x\n| a |", 4));
        assert!(!in_table("x\n| a |", 1));
    }

    #[test]
    fn budget_warns_near_the_cap_and_refuses_past_it() {
        let ok = budget(&"x".repeat(18_000));
        assert!(!ok.near && !ok.full);
        assert_eq!(budget_label(ok), "");
        let near = budget(&"x".repeat(18_500));
        assert!(near.near && !near.full);
        assert_eq!(budget_label(near), "18,500 / 20,000");
        let full = budget(&"x".repeat(MAX_NOTE_CHARS + 1));
        assert!(full.full);
        assert_eq!(
            status_label(full, false, true),
            "This note is full, nothing more will be saved"
        );
        assert_eq!(
            status_label(ok, true, true),
            "Tab moves between cells, Tab at the last cell adds a row"
        );
        assert_eq!(status_label(ok, false, true), "Unsaved changes");
        assert_eq!(status_label(ok, false, false), "Saved");
    }
}
