//! Lecture notes: the data model and the plain-text rules around it.
//!
//! Port of the web's `lib/notes.ts` (tests: `lib/notes.test.ts`). The web is
//! the contract (C-1): when this module and that file disagree, this one has
//! the bug.
//!
//! A note body is stored as the web's small Markdown dialect (see
//! [`markdown`] for the parser). This file holds everything that treats a note
//! as data: the budget, reading untrusted note arrays, merging two copies,
//! day keys and labels, the pen colours, and the plain-text projections used
//! by titles, previews, search and export.
//!
//! Lengths: JavaScript measures strings in UTF-16 code units (`.length`), so
//! every limit here does too ([`js_len`]). A cut never splits a character,
//! where the web's `.slice` could split an emoji's surrogate pair; that is
//! the one deliberate difference.

pub mod document;
pub mod editor;
pub mod markdown;
pub mod reader;
pub mod tidy;

use chrono::{Datelike, Days, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Longest single note. A dense 90-minute lecture runs 4-6k characters.
pub const MAX_NOTE_CHARS: usize = 20_000;
/// Most notes we keep. Five classes, three a week, a 15-week term is about 225.
pub const MAX_NOTES: usize = 400;
/// Longest typed title `normalize_notes` keeps.
pub const MAX_TITLE_CHARS: usize = 200;

/// One note. Belongs to a class ("" is the Inbox) and to the day it was taken.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    #[serde(default)]
    pub class_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub date: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
}

/* ── lengths, the way JavaScript counts them ─────────────────────────── */

/// `s.length` in JavaScript: UTF-16 code units, so an emoji counts as two.
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The longest prefix of `s` that is at most `max` UTF-16 units long.
pub fn truncate_js(s: &str, max: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &s[..i];
        }
    }
    s
}

/// JavaScript's `\s` (and what `String.trim` removes): Unicode white space
/// plus the byte-order mark, which Rust's `char::is_whitespace` leaves out.
pub(crate) fn is_js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// `String.prototype.trim`.
pub fn js_trim(s: &str) -> &str {
    s.trim_matches(is_js_space)
}

/* ── conflicts ───────────────────────────────────────────────────────── */

/// Title given to the losing side of a simultaneous edit. The unsent body is
/// kept as a new ordinary note with this prefix rather than a hidden
/// `conflict_of` column, so it syncs, exports and deletes like any note.
pub const CONFLICT_TITLE_PREFIX: &str = "Conflicted copy";

pub fn conflict_title(original: &str) -> String {
    let base = js_trim(original);
    if base.is_empty() {
        CONFLICT_TITLE_PREFIX.to_owned()
    } else {
        format!("{CONFLICT_TITLE_PREFIX}, {base}")
    }
}

/* ── budget ──────────────────────────────────────────────────────────── */

/// Characters currently spent on notes (titles and bodies, UTF-16 units).
pub fn notes_size(notes: &[Note]) -> usize {
    notes.iter().map(|n| js_len(&n.body) + js_len(&n.title)).sum()
}

/// Is there room for note `id` to become `next_body_len` characters?
///
/// Asked before an edit is accepted, so it measures the *replacement*: cutting
/// a full note down is always allowed. Notes sync as separate rows, so the
/// other notes and the id no longer matter (the web keeps both parameters for
/// the same reason: the call sites stay put if an account ceiling returns).
pub fn fits_budget(notes: &[Note], id: &str, next_body_len: usize) -> bool {
    let _ = (notes, id);
    next_body_len <= MAX_NOTE_CHARS
}

/* ── reading untrusted note arrays ───────────────────────────────────── */

fn str_field(obj: &serde_json::Map<String, Value>, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn number_field(obj: &serde_json::Map<String, Value>, key: &str) -> Option<i64> {
    // A JSON number of any shape counts, as `typeof n === "number"` does;
    // fractions are cut towards zero (epoch milliseconds are whole anyway).
    obj.get(key).and_then(Value::as_f64).map(|n| n as i64)
}

/// Read a note array defensively: it may come from a backup or another
/// device written by a build that didn't have a field yet.
///
/// Only a missing id drops a note, since nothing could address it; a note
/// with no class is an Inbox note, not a broken one. Over-long titles and
/// bodies are cut rather than rejected, and at most [`MAX_NOTES`] are kept.
pub fn normalize_notes(raw: &Value) -> Vec<Note> {
    let Some(items) = raw.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else { continue };
        let id = str_field(obj, "id");
        if id.is_empty() {
            continue;
        }
        let task_id = str_field(obj, "taskId");
        out.push(Note {
            id,
            class_id: str_field(obj, "classId"),
            task_id: (!task_id.is_empty()).then_some(task_id),
            date: str_field(obj, "date"),
            title: truncate_js(&str_field(obj, "title"), MAX_TITLE_CHARS).to_owned(),
            body: truncate_js(&str_field(obj, "body"), MAX_NOTE_CHARS).to_owned(),
            updated_at: number_field(obj, "updatedAt").unwrap_or(0),
            deleted_at: number_field(obj, "deletedAt").filter(|&at| at > 0),
        });
        if out.len() >= MAX_NOTES {
            break;
        }
    }
    out
}

/// Merge two note arrays, the newer edit of each id winning.
///
/// A note missing from one side is kept, never deleted: a deletion that has
/// to beat an edit needs a tombstone, and losing a lecture is worse than
/// keeping a note the student meant to bin. Newest day first, then newest
/// edit, at most [`MAX_NOTES`]. Unwired for now, kept for the offline outbox
/// (phase 3a), exactly as on the web.
pub fn merge_notes(a: &[Note], b: &[Note]) -> Vec<Note> {
    // A Vec keeps first-seen order, like the web's Map, so equal keys sort
    // the same way on both platforms (both sorts are stable).
    let mut merged: Vec<Note> = Vec::new();
    for note in a.iter().chain(b) {
        match merged.iter_mut().find(|m| m.id == note.id) {
            None => merged.push(note.clone()),
            Some(mine) if note.updated_at > mine.updated_at => *mine = note.clone(),
            Some(_) => {}
        }
    }
    merged.sort_by(|x, y| y.date.cmp(&x.date).then(y.updated_at.cmp(&x.updated_at)));
    merged.truncate(MAX_NOTES);
    merged
}

/* ── day keys ────────────────────────────────────────────────────────── */

/// `YYYY-MM-DD` for a local date, the key notes are filed under.
pub fn day_key(day: NaiveDate) -> String {
    format!("{:04}-{:02}-{:02}", day.year(), day.month(), day.day())
}

/// The date JavaScript's `new Date(y, m - 1, d)` lands on: out-of-range
/// months and days roll over (`2026-02-30` is March 2), and years 0-99 mean
/// 1900-1999. Matching that keeps a hand-typed odd key labelled the same way.
fn js_local_date(year: i32, month: u32, day: u32) -> Option<NaiveDate> {
    let year = if (0..100).contains(&year) {
        year + 1900
    } else {
        year
    };
    let jan_first = NaiveDate::from_ymd_opt(year, 1, 1)?;
    let month_start = if month == 0 {
        jan_first.checked_sub_months(Months::new(1))?
    } else {
        jan_first.checked_add_months(Months::new(month - 1))?
    };
    if day == 0 {
        month_start.checked_sub_days(Days::new(1))
    } else {
        month_start.checked_add_days(Days::new(u64::from(day - 1)))
    }
}

fn parse_key(key: &str) -> Option<NaiveDate> {
    let b = key.as_bytes();
    let shaped = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    if !shaped {
        return None;
    }
    js_local_date(
        key[0..4].parse().ok()?,
        key[5..7].parse().ok()?,
        key[8..10].parse().ok()?,
    )
}

/// "Today", "Yesterday" or "Tue, Sep 1" for a day key, relative to `today`
/// (the caller reads the clock). Anything unreadable comes back as typed.
pub fn day_label(key: &str, today: NaiveDate) -> String {
    let Some(day) = parse_key(key) else {
        return key.to_owned();
    };
    if day == today {
        return "Today".into();
    }
    if today.pred_opt() == Some(day) {
        return "Yesterday".into();
    }
    day.format("%a, %b %-d").to_string()
}

/* ── pens ────────────────────────────────────────────────────────────── */

/// The pens the editor writes in. A note stores the *name* (`[[red|late!]]`),
/// never a shade; each theme picks its own ink in `ui/theme.slint`, because a
/// red that reads on cream paper is unreadable on true black.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteColor {
    Red,
    Orange,
    Green,
    Blue,
    Purple,
}

impl NoteColor {
    /// `NOTE_COLORS`, in the web's order.
    pub const ALL: [NoteColor; 5] = [Self::Red, Self::Orange, Self::Green, Self::Blue, Self::Purple];

    pub fn name(self) -> &'static str {
        match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.name() == name)
    }

    /// The pen whose name starts `s`, with the name's length in bytes.
    pub(crate) fn prefix_of(s: &str) -> Option<(Self, usize)> {
        Self::ALL
            .into_iter()
            .find(|c| s.starts_with(c.name()))
            .map(|c| (c, c.name().len()))
    }
}

/* ── plain text ──────────────────────────────────────────────────────── */

/// Replace every `[[pen|text]]` with its text (the web's `COLOR_MARKER`, `$2`).
/// The body is lazy, so a run ends at its own `]]` and a line can hold two.
pub(crate) fn strip_color_markers(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("[[") {
        let after = &rest[at + 2..];
        let body = NoteColor::prefix_of(after)
            .and_then(|(_, n)| after[n..].strip_prefix('|'))
            .and_then(|body| body.find("]]").map(|end| (&body[..end], &body[end + 2..])));
        match body {
            Some((text, tail)) => {
                out.push_str(&rest[..at]);
                out.push_str(text);
                rest = tail;
            }
            None => {
                out.push_str(&rest[..at + 1]);
                rest = &rest[at + 1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Length in bytes of the block marker `stripMarkers` removes from the start
/// of a line: `^\s{0,3}(#{1,3}\s+|>\s?|[-*]\s+\[[ xX]\]\s*|[-*]\s+|\d+\.\s+)`.
pub(crate) fn block_marker_len(line: &str) -> usize {
    let lead: usize = line
        .chars()
        .take_while(|&c| is_js_space(c))
        .take(3)
        .map(char::len_utf8)
        .sum();
    let s = &line[lead..];
    let spaces = |t: &str| t.len() - t.trim_start_matches(is_js_space).len();
    let hashes = s.len() - s.trim_start_matches('#').len();
    let marker = if (1..=3).contains(&hashes) && spaces(&s[hashes..]) > 0 {
        hashes + spaces(&s[hashes..])
    } else if let Some(rest) = s.strip_prefix('>') {
        1 + rest
            .chars()
            .next()
            .filter(|&c| is_js_space(c))
            .map_or(0, char::len_utf8)
    } else if let Some(rest) = s.strip_prefix(['-', '*']).filter(|r| spaces(r) > 0) {
        let gap = spaces(rest);
        let b = &rest.as_bytes()[gap..];
        if b.len() >= 3 && b[0] == b'[' && matches!(b[1], b' ' | b'x' | b'X') && b[2] == b']' {
            1 + gap + 3 + spaces(&rest[gap + 3..])
        } else {
            1 + gap
        }
    } else {
        let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        match s[digits..].strip_prefix('.') {
            Some(rest) if digits > 0 && spaces(rest) > 0 => digits + 1 + spaces(rest),
            _ => return 0,
        }
    };
    lead + marker
}

/// `.*$` in JavaScript stops at a line terminator, so a pattern ending in it
/// only matches when the rest of the line holds none.
pub(crate) fn js_dot_all(s: &str) -> bool {
    !s.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
}

/// `[text](anything)` becomes `text` (the web's `\[([^\]]*)\]\([^)]*\)`).
fn strip_links(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('[') {
        let after = &rest[at + 1..];
        let found = after.find(']').and_then(|close| {
            let tail = after[close + 1..].strip_prefix('(')?;
            let end = tail.find(')')?;
            Some((&after[..close], &tail[end + 1..]))
        });
        match found {
            Some((text, tail)) => {
                out.push_str(&rest[..at]);
                out.push_str(text);
                rest = tail;
            }
            None => {
                out.push_str(&rest[..at + 1]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Remove `**`, `__`, `==`, backticks and `*`, scanning left to right as the
/// web's `(\*\*|__|==|`|\*)` does (so a lone `_` or `=` survives).
fn strip_inline_markers(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '*' | '`' => {}
            '_' | '=' if chars.peek() == Some(&c) => {
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// `\x` becomes `x` for the characters the dialect escapes.
fn unescape_markers(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(&next) if c == '\\' && markdown::is_escapable(next) => {
                out.push(next);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

/// Drop block and inline markers from one line, leaving readable text.
///
/// The passes run in the web's order, which matters: inline markers go before
/// escapes are undone, so `\*` reads as `\` (as it does on the web).
pub fn strip_markers(line: &str) -> String {
    // A table row reads as its words; the `| --- |` ruler is pure scaffolding.
    if line.trim_start_matches(is_js_space).starts_with('|') {
        if markdown::is_table_delimiter(line) {
            return String::new();
        }
        let joined = markdown::split_row(line).join(" ");
        return js_trim(&strip_color_markers(&joined)).to_owned();
    }
    let text = &line[block_marker_len(line)..];
    if text.starts_with("```") && js_dot_all(text) {
        return String::new();
    }
    if let Some(rest) = text.strip_prefix(":::") {
        let fence = ["columns", "col", ""].into_iter().any(|word| {
            rest.strip_prefix(word)
                .is_some_and(|tail| tail.chars().all(is_js_space))
        });
        if fence {
            return String::new();
        }
    }
    let text = strip_color_markers(text);
    let text = strip_links(&text);
    unescape_markers(&strip_inline_markers(&text))
}

/// Plain text of the whole note, what search and `.txt` export read.
pub fn note_text(body: &str) -> String {
    body.split('\n').map(strip_markers).collect::<Vec<_>>().join("\n")
}

/// What to call a note in a list: the typed title, else the first line of
/// the body without its markers, else "Untitled note".
pub fn note_title(note: &Note) -> String {
    let typed = js_trim(&note.title);
    if !typed.is_empty() {
        return typed.to_owned();
    }
    note.body
        .split('\n')
        .map(strip_markers)
        .find_map(|line| {
            let text = js_trim(&line);
            (!text.is_empty()).then(|| truncate_js(text, 80).to_owned())
        })
        .unwrap_or_else(|| "Untitled note".into())
}

/// A one-line preview: everything after the line the title took, cut to
/// `max` characters with an ellipsis.
pub fn note_preview(body: &str, max: usize) -> String {
    let lines: Vec<String> = body
        .split('\n')
        .map(|l| js_trim(&strip_markers(l)).to_owned())
        .collect();
    let text = match lines.iter().position(|l| !l.is_empty()) {
        Some(first) => lines[first + 1..]
            .iter()
            .filter(|l| !l.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join(" "),
        None => String::new(),
    };
    let text = js_trim(&text);
    if js_len(text) > max {
        format!("{}…", truncate_js(text, max.saturating_sub(1)))
    } else {
        text.to_owned()
    }
}

/// The list preview length the web uses.
pub const PREVIEW_CHARS: usize = 120;

/// Does the note match a search query? Case-insensitive, over the typed title
/// and the body's plain text, so markers never get in the way.
pub fn matches_search(note: &Note, query: &str) -> bool {
    let query = js_trim(query).to_lowercase();
    query.is_empty()
        || note.title.to_lowercase().contains(&query)
        || note_text(&note.body).to_lowercase().contains(&query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn note(id: &str, body: &str, updated_at: i64) -> Note {
        Note {
            id: id.into(),
            class_id: "c1".into(),
            task_id: None,
            date: "2026-09-08".into(),
            title: String::new(),
            body: body.into(),
            updated_at,
            deleted_at: None,
        }
    }

    fn titled(title: &str, body: &str) -> Note {
        Note {
            title: title.into(),
            ..note("n1", body, 1000)
        }
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    // ── budget (web: describe "budget") ──

    #[test]
    fn refuses_a_single_note_past_the_per_note_cap() {
        assert!(!fits_budget(&[], "n1", MAX_NOTE_CHARS + 1));
        assert!(fits_budget(&[], "n1", MAX_NOTE_CHARS));
    }

    #[test]
    fn does_not_cap_an_account_because_other_notes_are_large() {
        let big = note("other", &"x".repeat(MAX_NOTE_CHARS), 1);
        assert!(fits_budget(&[big], "n1", MAX_NOTE_CHARS));
    }

    #[test]
    fn notes_size_counts_titles_and_bodies_in_utf16_units() {
        let mut n = note("a", "abc", 1);
        n.title = "😀".into();
        assert_eq!(notes_size(&[n, note("b", "de", 1)]), 3 + 2 + 2);
    }

    // ── mergeNotes ──

    #[test]
    fn merge_keeps_the_newer_edit_of_the_same_note() {
        let mine = note("n1", "laptop", 2000);
        let theirs = note("n1", "phone", 1000);
        assert_eq!(
            merge_notes(std::slice::from_ref(&mine), std::slice::from_ref(&theirs))[0].body,
            "laptop"
        );
        assert_eq!(merge_notes(&[theirs], &[mine])[0].body, "laptop");
    }

    #[test]
    fn merge_keeps_notes_that_exist_on_only_one_side() {
        let merged = merge_notes(&[note("a", "lecture", 5)], &[note("b", "other", 5)]);
        let mut ids: Vec<&str> = merged.iter().map(|n| n.id.as_str()).collect();
        ids.sort();
        assert_eq!(ids, ["a", "b"]);
    }

    #[test]
    fn merge_sorts_newest_day_then_newest_edit() {
        let mut old = note("old", "", 9);
        old.date = "2026-09-01".into();
        let merged = merge_notes(&[old, note("x", "", 1)], &[note("y", "", 2)]);
        let ids: Vec<&str> = merged.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["y", "x", "old"]);
    }

    // ── normalizeNotes ──

    #[test]
    fn normalize_drops_anything_without_an_id_but_keeps_a_note_with_no_class() {
        let full = serde_json::to_value(note("n1", "", 1000)).unwrap();
        assert_eq!(
            normalize_notes(&json!([{ "classId": "c" }, full, "nonsense", null])).len(),
            1
        );
        let inbox = normalize_notes(&json!([{ "id": "a" }]));
        assert_eq!(inbox.len(), 1);
        assert_eq!(inbox[0].class_id, "");
    }

    #[test]
    fn normalize_survives_a_document_that_isnt_an_array() {
        assert!(normalize_notes(&Value::Null).is_empty());
        assert!(normalize_notes(&json!({ "notes": [] })).is_empty());
    }

    #[test]
    fn normalize_truncates_a_body_past_the_cap_rather_than_rejecting_the_note() {
        let long = normalize_notes(&json!([{ "id": "n1", "body": "x".repeat(MAX_NOTE_CHARS + 50) }]));
        assert_eq!(js_len(&long[0].body), MAX_NOTE_CHARS);
    }

    #[test]
    fn normalize_reads_optional_fields_defensively() {
        let n = &normalize_notes(&json!([{
            "id": "a", "taskId": "", "title": "t".repeat(250), "updatedAt": "soon", "deletedAt": 0
        }]))[0];
        assert_eq!(n.task_id, None);
        assert_eq!(js_len(&n.title), MAX_TITLE_CHARS);
        assert_eq!(n.updated_at, 0);
        assert_eq!(n.deleted_at, None);
        let gone = &normalize_notes(&json!([{ "id": "a", "taskId": "t1", "deletedAt": 5 }]))[0];
        assert_eq!(gone.task_id.as_deref(), Some("t1"));
        assert_eq!(gone.deleted_at, Some(5));
    }

    #[test]
    fn normalize_keeps_at_most_max_notes() {
        let many: Vec<Value> = (0..MAX_NOTES + 5)
            .map(|i| json!({ "id": i.to_string() }))
            .collect();
        assert_eq!(normalize_notes(&Value::Array(many)).len(), MAX_NOTES);
    }

    // ── titles and previews ──

    #[test]
    fn title_prefers_the_typed_title() {
        assert_eq!(note_title(&titled("Week 3", "# Something else")), "Week 3");
    }

    #[test]
    fn title_falls_back_to_the_first_line_with_its_markers_stripped() {
        assert_eq!(
            note_title(&titled("", "# Photosynthesis\nmore")),
            "Photosynthesis"
        );
    }

    #[test]
    fn title_names_an_empty_note_rather_than_showing_a_blank_row() {
        assert_eq!(note_title(&titled("", "")), "Untitled note");
    }

    #[test]
    fn preview_reads_the_body_after_the_line_the_title_took() {
        assert_eq!(
            note_preview("# Title\nfirst body line\nsecond", PREVIEW_CHARS),
            "first body line second"
        );
    }

    #[test]
    fn preview_cuts_long_text_with_an_ellipsis() {
        let body = format!("t\n{}", "a".repeat(200));
        let preview = note_preview(&body, 10);
        assert_eq!(preview, format!("{}…", "a".repeat(9)));
    }

    // ── text colour, in previews and exports ──

    #[test]
    fn plain_text_reads_the_words_not_the_pen() {
        assert_eq!(note_text("[[red|late]] again"), "late again");
        assert_eq!(note_title(&titled("", "[[blue|Lecture 4]]")), "Lecture 4");
    }

    // ── column blocks and tables in plain text ──

    #[test]
    fn column_fences_do_not_leak_into_a_preview_or_plain_text() {
        let source = ":::columns\n:::col\nleft\n:::col\n- right\n:::";
        assert!(!note_text(source).contains(":::"));
        assert!(!note_preview(source, PREVIEW_CHARS).contains(":::"));
    }

    #[test]
    fn table_pipes_and_the_ruler_stay_out_of_plain_text() {
        let source = "| Week | Topic |\n| --- | --- |\n| 1 | Intro |";
        assert!(!note_text(source).contains('|'));
        assert!(!note_text(source).contains("---"));
        assert!(note_text(source).contains("Week Topic"));
    }

    #[test]
    fn strip_markers_follows_the_web_pass_by_pass() {
        assert_eq!(strip_markers("## Heading"), "Heading");
        assert_eq!(strip_markers("#### four"), "#### four");
        assert_eq!(strip_markers("> quote"), "quote");
        assert_eq!(strip_markers("- [x] done"), "done");
        assert_eq!(strip_markers("* item"), "item");
        assert_eq!(strip_markers("12. twelfth"), "twelfth");
        assert_eq!(strip_markers("```rust"), "");
        assert_eq!(strip_markers(":::col"), "");
        assert_eq!(strip_markers(":::colx"), ":::colx");
        assert_eq!(
            strip_markers("see [the slides](https://x.test) now"),
            "see the slides now"
        );
        assert_eq!(strip_markers("**b** __u__ ==h== `c` *i* a_b"), "b u h c i a_b");
        // Escapes are undone after the markers go, as on the web.
        assert_eq!(strip_markers("\\[x\\]"), "[x]");
        assert_eq!(strip_markers("\\*x"), "\\x");
    }

    #[test]
    fn search_reads_the_body_without_markers() {
        assert!(matches_search(&titled("", "# Photosynthesis"), "photo"));
        assert!(matches_search(&titled("", "**ATP** synthase"), "atp synthase"));
        assert!(!matches_search(&titled("", "cells"), "atp"));
    }

    // ── conflicts ──

    #[test]
    fn conflict_title_prefixes_the_original() {
        assert_eq!(conflict_title("  Week 3 "), "Conflicted copy, Week 3");
        assert_eq!(conflict_title(" "), CONFLICT_TITLE_PREFIX);
    }

    // ── day keys ──

    #[test]
    fn day_key_formats_a_local_date_without_drifting_a_day() {
        assert_eq!(day_key(d(2026, 9, 8)), "2026-09-08");
    }

    #[test]
    fn day_label_names_today_and_yesterday() {
        let today = d(2026, 9, 8);
        assert_eq!(day_label("2026-09-08", today), "Today");
        assert_eq!(day_label("2026-09-07", today), "Yesterday");
        assert_eq!(day_label("2026-09-01", today), "Tue, Sep 1");
    }

    #[test]
    fn day_label_hands_back_anything_it_cant_read() {
        let today = d(2026, 9, 8);
        assert_eq!(day_label("", today), "");
        assert_eq!(day_label("nonsense", today), "nonsense");
    }

    #[test]
    fn day_label_rolls_an_impossible_day_over_like_javascript_dates() {
        let today = d(2026, 9, 8);
        assert_eq!(day_label("2026-02-30", today), "Mon, Mar 2");
        assert_eq!(day_label("2026-09-00", today), "Mon, Aug 31");
    }

    #[test]
    fn pens_know_their_names() {
        assert_eq!(NoteColor::from_name("purple"), Some(NoteColor::Purple));
        assert_eq!(NoteColor::from_name("chartreuse"), None);
        let names: Vec<&str> = NoteColor::ALL.iter().map(|c| c.name()).collect();
        assert_eq!(names, ["red", "orange", "green", "blue", "purple"]);
    }
}
