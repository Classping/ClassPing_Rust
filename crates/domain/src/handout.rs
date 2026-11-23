//! Handout import: turn a syllabus's text into the assignments, quizzes and
//! exams it mentions, plus the class format it states.
//!
//! Port of the web's `lib/handout.ts` and `lib/class-format.ts` (tests from
//! `handout.test.ts` and `class-format.test.ts`); iOS `HandoutWorkflow.swift`
//! differs in places, and the web wins (C-1).
//!
//! Deterministic and local: no model, no network. A line is a candidate only
//! when it names a piece of work *and* gives a deadline signal (a date, or
//! "due"/"submit"), so a grading table ("Midterm exam 25%") stays out.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Duration, NaiveDate, NaiveTime};
use regex::Regex;
use serde_json::json;

use crate::model::{ClassItem, TaskItem, TaskKind};
use crate::notes::{MAX_NOTE_CHARS, Note, js_len};

/// One page of the source: its 1-based number and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub page: usize,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Stable for the same line on the same page.
    pub id: String,
    pub page: usize,
    /// The line it was read from, shown so the student can check it.
    pub source: String,
    pub title: String,
    pub kind: TaskKind,
    pub due: Option<NaiveDate>,
    pub due_time: Option<NaiveTime>,
    /// No date was found: it needs a look.
    pub needs_review: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Analysis {
    pub tasks: Vec<Candidate>,
    /// "inPerson", "online" or "hybrid", when the handout says so plainly.
    pub format: Option<&'static str>,
}

/// Longest line treated as one item; longer runs are split into sentences.
const MAX_LINE: usize = 240;
const MAX_TITLE: usize = 120;
/// A cap that stops a runaway scan; a syllabus has a few dozen dated items.
pub const MAX_TASKS: usize = 60;

const EXAM_CUES: &[&str] = &["exam", "midterm", "mid-term", "final exam", "test"];
const QUIZ_CUES: &[&str] = &["quiz"];
const WORK_CUES: &[&str] = &[
    "assignment",
    "homework",
    "hw",
    "problem set",
    "pset",
    "paper",
    "essay",
    "project",
    "lab report",
    "lab",
    "report",
    "presentation",
    "worksheet",
    "reading response",
    "discussion post",
];
const DUE_CUES: &[&str] = &["due", "deadline", "submit", "submission", "turn in", "hand in"];

// ── the class format ─────────────────────────────────────────────────────

// Hybrid first (a hybrid syllabus also says "online"), then online.
const HYBRID_CUES: &[&str] = &["hybrid class", "hybrid course", "blended class", "blended course"];
const ONLINE_CUES: &[&str] = &[
    "online class",
    "online course",
    "fully online",
    "remote instruction",
    "remote class",
    "remote course",
    "virtual class",
    "virtual course",
    "asynchronous course",
    "asynchronous class",
    "synchronous online",
    "zoom class",
];
const IN_PERSON_CUES: &[&str] = &[
    "in-person class",
    "in person class",
    "in-person course",
    "in person course",
    "meets in room",
    "classroom meeting",
];

/// The format a handout states, or `None`: a wrong guess is worse than
/// "not specified", since the student can always pick it.
pub fn detect_class_format(text: &str) -> Option<&'static str> {
    let w = words(text);
    if has_any(&w, HYBRID_CUES) {
        Some("hybrid")
    } else if has_any(&w, ONLINE_CUES) {
        Some("online")
    } else if has_any(&w, IN_PERSON_CUES) {
        Some("inPerson")
    } else {
        None
    }
}

// ── text ─────────────────────────────────────────────────────────────────

/// Lower case, dashes made plain, punctuation to spaces, padded so a cue
/// only matches whole words.
fn words(text: &str) -> String {
    let mut out = String::from(" ");
    for c in text.to_lowercase().chars() {
        let c = if ('\u{2010}'..='\u{2015}').contains(&c) {
            '-'
        } else {
            c
        };
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    if !out.ends_with(' ') {
        out.push(' ');
    }
    out
}

fn has_any(padded: &str, cues: &[&str]) -> bool {
    cues.iter().any(|c| padded.contains(&format!(" {c} ")))
}

/// A long line at its sentence ends, as `split(/(?<=[.!?])\s+/)`.
fn sentences(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut ended = false;
    let mut gap: Option<usize> = None;
    for (i, c) in line.char_indices() {
        if c.is_whitespace() {
            if ended && gap.is_none() {
                gap = Some(i);
            }
            continue;
        }
        if let Some(at) = gap.take() {
            out.push(&line[start..at]);
            start = i;
        }
        ended = matches!(c, '.' | '!' | '?');
    }
    out.push(&line[start..]);
    out
}

fn lines(text: &str) -> Vec<String> {
    text.lines()
        .flat_map(|l| {
            if js_len(l) > MAX_LINE {
                sentences(l)
            } else {
                vec![l]
            }
        })
        .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|l| js_len(l) >= 4)
        .collect()
}

/// A short, stable fingerprint (FNV-1a over UTF-16, in base 36, as the web).
fn fingerprint(text: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for u in text.encode_utf16() {
        h = (h ^ u32::from(u)).wrapping_mul(0x0100_0193);
    }
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit(h % 36, 36).unwrap_or('0'));
        h /= 36;
        if h == 0 {
            break;
        }
    }
    digits.into_iter().rev().collect()
}

// ── dates and times ──────────────────────────────────────────────────────

struct Patterns {
    iso: Regex,
    month_day: Regex,
    day_month: Regex,
    numeric: Regex,
    relative: Regex,
    weekday: Regex,
    noon: Regex,
    clock12: Regex,
    clock24: Regex,
    due_words: Regex,
    trailing: Regex,
}

fn patterns() -> Option<Patterns> {
    // `(?-u:\b)` and `[0-9]`: JavaScript's word boundaries and digits are
    // ASCII's.
    const B: &str = r"(?-u:\b)";
    const MONTH: &str = r"(jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sept?(?:ember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\.?";
    let r = |s: String| Regex::new(&s).ok();
    Some(Patterns {
        iso: r(format!("{B}([0-9]{{4}})-([0-9]{{2}})-([0-9]{{2}}){B}"))?,
        month_day: r(format!(
            r"{B}{MONTH}\s+([0-9]{{1,2}})(?:st|nd|rd|th)?{B}(?:,?\s+([0-9]{{4}}))?"
        ))?,
        day_month: r(format!(
            r"{B}([0-9]{{1,2}})(?:st|nd|rd|th)?\s+{MONTH}(?:,?\s+([0-9]{{4}}))?"
        ))?,
        // No look-around here, so the characters either side are matched and
        // the date itself is the group.
        numeric: r(
            r"(?:^|[^0-9/])(([0-9]{1,2})/([0-9]{1,2})(?:/([0-9]{4}|[0-9]{2}))?)(?:[^0-9/]|$)".to_owned(),
        )?,
        relative: r(format!("{B}(today|tonight|tomorrow){B}"))?,
        weekday: r(format!(
            r"(?:{B}(?:on|by|this|next)\s+)?{B}(sun|mon|tue|tues|wed|thu|thur|thurs|fri|sat)(?:day|nesday|sday|urday|r?s?day)?{B}\.?"
        ))?,
        noon: r(format!("{B}(noon|midnight){B}"))?,
        clock12: r(format!(
            r"{B}([0-9]{{1,2}})(?::([0-9]{{2}}))?\s*([ap])\.?\s?m{B}\.?"
        ))?,
        clock24: r(format!(r"{B}([01]?[0-9]|2[0-3]):([0-5][0-9]){B}"))?,
        due_words: r(format!(
            r"(?i){B}(?:is |are )?(?:due|deadline|submit(?:ted)?|turn in|hand in){B}(?: (?:on|by|at))?"
        ))?,
        trailing: r(format!(r"(?i){B}(?:at|by|on)\s*$"))?,
    })
}

thread_local! {
    static PATTERNS: Option<Patterns> = patterns();
}

fn with<T>(f: impl FnOnce(&Patterns) -> Option<T>) -> Option<T> {
    PATTERNS.with(|p| p.as_ref().and_then(f))
}

/// Something a line states, and where its words sit (bytes), so the title can
/// drop them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found<T> {
    pub value: T,
    pub start: usize,
    pub end: usize,
}

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];
const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

fn month_of(name: &str) -> Option<u32> {
    let i = MONTHS.iter().position(|m| name.get(..3) == Some(*m))?;
    u32::try_from(i + 1).ok()
}

/// The day, with the year it most likely means: whichever of last, this or
/// next year lands nearest today.
fn day_of(year: Option<i32>, month: u32, day: u32, today: NaiveDate) -> Option<NaiveDate> {
    if let Some(y) = year {
        return NaiveDate::from_ymd_opt(y, month, day);
    }
    [today.year() - 1, today.year(), today.year() + 1]
        .into_iter()
        .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
        .min_by_key(|d| (*d - today).num_days().abs())
}

/// The first date a line states. Numeric dates are read month first.
pub fn find_date(line: &str, today: NaiveDate) -> Option<Found<NaiveDate>> {
    // ASCII lower case keeps every byte where it was, so the spans still fit.
    let text = line.to_ascii_lowercase();
    let number = |m: Option<regex::Match<'_>>| m.and_then(|m| m.as_str().parse::<u32>().ok());
    let year = |m: Option<regex::Match<'_>>| m.and_then(|m| m.as_str().parse::<i32>().ok());
    with(|p| {
        let iso = || {
            let m = p.iso.captures(&text)?;
            let value = NaiveDate::from_ymd_opt(year(m.get(1))?, number(m.get(2))?, number(m.get(3))?)?;
            Some((value, m.get(0)?.range()))
        };
        let month_day = || {
            let m = p.month_day.captures(&text)?;
            let value = day_of(
                year(m.get(3)),
                month_of(m.get(1)?.as_str())?,
                number(m.get(2))?,
                today,
            )?;
            Some((value, m.get(0)?.range()))
        };
        let day_month = || {
            let m = p.day_month.captures(&text)?;
            let value = day_of(
                year(m.get(3)),
                month_of(m.get(2)?.as_str())?,
                number(m.get(1))?,
                today,
            )?;
            Some((value, m.get(0)?.range()))
        };
        let numeric = || {
            let m = p.numeric.captures(&text)?;
            let y = m.get(4).and_then(|y| {
                let n = y.as_str().parse::<i32>().ok()?;
                Some(if y.len() == 2 { 2000 + n } else { n })
            });
            let value = day_of(y, number(m.get(2))?, number(m.get(3))?, today)?;
            Some((value, m.get(1)?.range()))
        };
        let relative = || {
            let m = p.relative.captures(&text)?;
            let ahead = i64::from(m.get(1)?.as_str() == "tomorrow");
            Some((today + Duration::days(ahead), m.get(0)?.range()))
        };
        let weekday = || {
            let m = p.weekday.captures(&text)?;
            let whole = m.get(0)?;
            let target = WEEKDAYS
                .iter()
                .position(|d| m.get(1).and_then(|n| n.as_str().get(..3)) == Some(*d))?;
            let mut ahead = (target as i64 - i64::from(today.weekday().num_days_from_sunday())).rem_euclid(7);
            if ahead == 0 && whole.as_str().starts_with("next ") {
                ahead = 7;
            }
            Some((today + Duration::days(ahead), whole.range()))
        };
        iso()
            .or_else(month_day)
            .or_else(day_month)
            .or_else(numeric)
            .or_else(relative)
            .or_else(weekday)
            .map(|(value, at)| Found {
                value,
                start: at.start,
                end: at.end,
            })
    })
}

/// The first clock time a line states. "Midnight" is 23:59, the end of that
/// day, which is what a deadline at midnight means to a student.
pub fn find_time(line: &str) -> Option<Found<NaiveTime>> {
    let text = line.to_ascii_lowercase();
    let at = |h: u32, m: u32, r: std::ops::Range<usize>| {
        NaiveTime::from_hms_opt(h, m, 0).map(|value| Found {
            value,
            start: r.start,
            end: r.end,
        })
    };
    let number = |m: Option<regex::Match<'_>>| m.and_then(|m| m.as_str().parse::<u32>().ok());
    with(|p| {
        if let Some(m) = p.noon.find(&text) {
            return if m.as_str() == "noon" {
                at(12, 0, m.range())
            } else {
                at(23, 59, m.range())
            };
        }
        if let Some(m) = p.clock12.captures(&text) {
            let (mut hour, minute) = (number(m.get(1))?, number(m.get(2)).unwrap_or(0));
            if !(1..=12).contains(&hour) || minute > 59 {
                return None;
            }
            hour %= 12;
            if m.get(3)?.as_str() == "p" {
                hour += 12;
            }
            return at(hour, minute, m.get(0)?.range());
        }
        let m = p.clock24.captures(&text)?;
        at(number(m.get(1))?, number(m.get(2))?, m.get(0)?.range())
    })
}

// ── candidates ───────────────────────────────────────────────────────────

/// Exam beats quiz beats assignment: "quiz and exam review" is the exam's.
pub fn kind_of(line: &str) -> Option<TaskKind> {
    let w = words(line);
    if has_any(&w, EXAM_CUES) {
        Some(TaskKind::Exam)
    } else if has_any(&w, QUIZ_CUES) {
        Some(TaskKind::Quiz)
    } else if has_any(&w, WORK_CUES) {
        Some(TaskKind::Assignment)
    } else {
        None
    }
}

/// The line without its date, time and deadline words; the line itself when
/// that leaves almost nothing.
fn title_from(line: &str, mut cuts: Vec<(usize, usize)>) -> String {
    let mut title = line.to_owned();
    cuts.sort_by_key(|c| std::cmp::Reverse(c.0));
    for (start, end) in cuts {
        // A date and a time never overlap in practice; a stale span is skipped.
        if title.is_char_boundary(start) && end <= title.len() && title.is_char_boundary(end) {
            title.replace_range(start..end, " ");
        }
    }
    let title = with(|p| {
        let t = p.due_words.replace_all(&title, " ");
        Some(p.trailing.replace(&t, "").into_owned())
    })
    .unwrap_or(title);
    let edge = |c: char| c.is_whitespace() || "-–—:•*·.,|".contains(c);
    let mut title = title
        .trim_matches(edge)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if js_len(&title) < 3 {
        title = line.trim().to_owned();
    }
    if js_len(&title) > MAX_TITLE {
        let cut: String = title.chars().take(MAX_TITLE - 1).collect();
        return format!("{}…", cut.trim_end());
    }
    title
}

fn candidate(line: &str, page: usize, today: NaiveDate) -> Option<Candidate> {
    let kind = kind_of(line);
    let due_word = has_any(&words(line), DUE_CUES);
    if kind.is_none() && !due_word {
        return None;
    }
    let date = find_date(line, today);
    // A work word alone is a description or a grading-table row.
    if date.is_none() && !due_word {
        return None;
    }
    let time = date.and_then(|_| find_time(line));
    let cuts = date
        .iter()
        .map(|d| (d.start, d.end))
        .chain(time.iter().map(|t| (t.start, t.end)))
        .collect();
    Some(Candidate {
        id: format!("p{page}-{}", fingerprint(line)),
        page,
        source: line.to_owned(),
        title: title_from(line, cuts),
        kind: kind.unwrap_or(TaskKind::Assignment),
        due: date.map(|d| d.value),
        due_time: time.map(|t| t.value),
        needs_review: date.is_none(),
    })
}

/// Everything the review needs. Repeats (a header on every page, a deadline in
/// a table and a paragraph) collapse to the first.
pub fn analyze(pages: &[Page], today: NaiveDate) -> Analysis {
    let mut seen = BTreeSet::new();
    let mut tasks = Vec::new();
    for p in pages {
        for line in lines(&p.text) {
            let Some(c) = candidate(&line, p.page, today) else {
                continue;
            };
            let key = format!("{}|{}|{:?}", c.kind.as_str(), c.title.to_lowercase(), c.due);
            if seen.contains(&key) || seen.contains(&c.id) {
                continue;
            }
            seen.insert(key);
            seen.insert(c.id.clone());
            tasks.push(c);
            if tasks.len() >= MAX_TASKS {
                break;
            }
        }
        if tasks.len() >= MAX_TASKS {
            break;
        }
    }
    let all: Vec<&str> = pages.iter().map(|p| p.text.as_str()).collect();
    Analysis {
        tasks,
        format: detect_class_format(&all.join("\n")),
    }
}

/// The note saved with the import: the text, page-headed when there are several.
pub fn note_body(pages: &[Page]) -> String {
    let kept: Vec<&Page> = pages.iter().filter(|p| !p.text.trim().is_empty()).collect();
    kept.iter()
        .map(|p| {
            if kept.len() == 1 {
                p.text.trim().to_owned()
            } else {
                format!("Page {}\n\n{}", p.page, p.text.trim())
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

// ── saving ───────────────────────────────────────────────────────────────

/// What saving the review writes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub tasks: Vec<TaskItem>,
    pub note: Option<Note>,
    /// The class with its stated format set.
    pub class: Option<ClassItem>,
}

/// Every chosen candidate goes under the chosen class. The note keeps the
/// readable text, so the handout is still searchable after its deadlines.
#[allow(clippy::too_many_arguments)]
pub fn plan_import(
    chosen: &[Candidate],
    class: Option<&ClassItem>,
    format: Option<&str>,
    source_name: &str,
    pages: &[Page],
    today: NaiveDate,
    now_ms: i64,
    mut new_id: impl FnMut() -> String,
) -> Plan {
    let class_id = class.map(|c| c.id.clone()).unwrap_or_default();
    let tasks = chosen
        .iter()
        .map(|c| {
            let mut t = TaskItem {
                class_id: class_id.clone(),
                due: c.due,
                due_time: c.due.and(c.due_time),
                kind: c.kind,
                notes: Some(format!("From {source_name}, page {}: “{}”", c.page, c.source)),
                ..TaskItem::new(new_id(), c.title.clone())
            };
            t.extra = BTreeMap::from([("reminder".to_owned(), json!(true))]);
            t
        })
        .collect();
    let body = note_body(pages);
    let note = (!body.is_empty()).then(|| Note {
        id: new_id(),
        class_id,
        task_id: None,
        date: today.to_string(),
        title: without_extension(source_name).chars().take(120).collect(),
        body: if js_len(&body) > MAX_NOTE_CHARS {
            clip(&body, MAX_NOTE_CHARS - 1) + "…"
        } else {
            body
        },
        updated_at: now_ms,
        deleted_at: None,
    });
    let class = class.zip(format).map(|(c, f)| {
        let mut c = c.clone();
        c.extra.insert("modality".into(), json!(f));
        c
    });
    Plan { tasks, note, class }
}

/// At most `units` UTF-16 units, never half a character.
fn clip(text: &str, units: usize) -> String {
    let mut left = units;
    text.chars()
        .take_while(|c| {
            let fits = c.len_utf16() <= left;
            left = left.saturating_sub(c.len_utf16());
            fits
        })
        .collect()
}

/// "Syllabus.pdf" → "Syllabus".
fn without_extension(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((stem, ext))
            if (2..=5).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()) =>
        {
            stem
        }
        _ => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        crate::deadline::parse_date(s).unwrap()
    }

    /// Thursday.
    fn today() -> NaiveDate {
        d("2026-10-15")
    }

    #[test]
    fn finds_the_dates_the_web_finds() {
        for (line, want) in [
            ("Essay due 2026-10-29", "2026-10-29"),
            ("Midterm exam Oct 29", "2026-10-29"),
            ("Final exam: December 14th, 2026", "2026-12-14"),
            ("Lab report due 3 November", "2026-11-03"),
            ("Problem set due 11/2", "2026-11-02"),
            ("Quiz 10/20/26", "2026-10-20"),
            ("Homework due tomorrow", "2026-10-16"),
            ("Paper due Friday", "2026-10-16"),
            ("Quiz on Thursday", "2026-10-15"),
            ("Quiz next Thursday", "2026-10-22"),
        ] {
            assert_eq!(find_date(line, today()).map(|f| f.value), Some(d(want)), "{line}");
        }
    }

    #[test]
    fn a_yearless_date_goes_to_the_nearest_year() {
        assert_eq!(find_date("Exam Sep 12", today()).unwrap().value, d("2026-09-12"));
        assert_eq!(
            find_date("Exam Jan 20", d("2026-12-10")).unwrap().value,
            d("2027-01-20")
        );
    }

    #[test]
    fn refuses_impossible_days_and_fractions() {
        for line in [
            "Exam Feb 30, 2026",
            "worth 1/4/3 of the grade",
            "Read chapter four",
        ] {
            assert_eq!(find_date(line, today()), None, "{line}");
        }
    }

    #[test]
    fn finds_the_times_the_web_finds() {
        for (line, want) in [
            ("due at 5pm", "17:00"),
            ("by 11:59 p.m.", "23:59"),
            ("at 9:30 AM", "09:30"),
            ("at 12am", "00:00"),
            ("17:45 sharp", "17:45"),
            ("at midnight", "23:59"),
            ("noon", "12:00"),
        ] {
            let found = find_time(line).map(|f| f.value.format("%H:%M").to_string());
            assert_eq!(found.as_deref(), Some(want), "{line}");
        }
        assert_eq!(find_time("due Friday"), None);
    }

    #[test]
    fn ranks_exam_over_quiz_over_assignment() {
        assert_eq!(kind_of("Quiz and midterm review"), Some(TaskKind::Exam));
        assert_eq!(kind_of("Quiz 3"), Some(TaskKind::Quiz));
        assert_eq!(kind_of("Homework 2"), Some(TaskKind::Assignment));
        assert_eq!(kind_of("Office hours"), None);
    }

    fn page() -> Page {
        Page {
            page: 1,
            text: [
                "CS 340 Database Systems — Fall 2026",
                "This is a fully online course.",
                "Grading: Midterm exam 25%, Final exam 30%",
                "Database exam due tomorrow at 5pm.",
                "Normalization assignment due Friday.",
                "Quiz 2 on Oct 22",
                "Submit the project proposal by email.",
                "Office hours Monday 2-4",
            ]
            .join("\n"),
        }
    }

    #[test]
    fn finds_dated_work_and_skips_grading_rows() {
        let a = analyze(&[page()], today());
        let got: Vec<_> = a
            .tasks
            .iter()
            .map(|t| {
                (
                    t.kind,
                    t.due.map(|x| x.to_string()),
                    t.due_time.map(|x| x.format("%H:%M").to_string()),
                )
            })
            .collect();
        let s = |x: &str| Some(x.to_owned());
        assert_eq!(
            got,
            vec![
                (TaskKind::Exam, s("2026-10-16"), s("17:00")),
                (TaskKind::Assignment, s("2026-10-16"), None),
                (TaskKind::Quiz, s("2026-10-22"), None),
                (TaskKind::Assignment, None, None),
            ]
        );
        assert_eq!(a.tasks[0].title, "Database exam");
        assert_eq!(a.tasks[1].title, "Normalization assignment");
        assert!(a.tasks[3].needs_review);
        assert_eq!(a.format, Some("online"));
    }

    #[test]
    fn the_same_line_keeps_its_id_and_repeats_are_dropped() {
        let again = analyze(&[page(), Page { page: 2, ..page() }], today());
        assert_eq!(again.tasks.len(), 4);
        assert_eq!(analyze(&[page()], today()).tasks[0].id, again.tasks[0].id);
    }

    #[test]
    fn finds_nothing_where_there_is_no_work() {
        let p = Page {
            page: 1,
            text: "Welcome to the course!".into(),
        };
        assert_eq!(analyze(&[p], today()), Analysis::default());
    }

    #[test]
    fn heads_pages_only_when_there_are_several() {
        let p = |page, text: &str| Page {
            page,
            text: text.into(),
        };
        assert_eq!(note_body(&[p(1, " One ")]), "One");
        assert_eq!(note_body(&[p(1, "A"), p(2, "B")]), "Page 1\n\nA\n\nPage 2\n\nB");
    }

    #[test]
    fn saves_only_what_was_chosen_under_the_class() {
        let pages = [Page {
            page: 1,
            text: "Online course.\nEssay due Oct 20 at 5pm\nQuiz 1 on Oct 22".into(),
        }];
        let tasks = analyze(&pages, today()).tasks;
        let class = ClassItem::new("c1", "Databases");
        let mut n = 0;
        let plan = plan_import(
            &tasks[..1],
            Some(&class),
            Some("online"),
            "Syllabus.pdf",
            &pages,
            today(),
            7,
            || {
                n += 1;
                format!("id{n}")
            },
        );
        let t = &plan.tasks[0];
        assert_eq!(
            (t.title.as_str(), t.class_id.as_str(), t.done),
            ("Essay", "c1", false)
        );
        assert_eq!(t.due, Some(d("2026-10-20")));
        assert_eq!(t.due_time, NaiveTime::from_hms_opt(17, 0, 0));
        assert!(
            t.notes
                .as_deref()
                .unwrap()
                .starts_with("From Syllabus.pdf, page 1:")
        );
        let note = plan.note.unwrap();
        assert_eq!((note.title.as_str(), note.class_id.as_str()), ("Syllabus", "c1"));
        assert_eq!(plan.class.unwrap().extra["modality"], "online");
    }

    #[test]
    fn no_format_without_a_class_and_no_note_without_text() {
        let plan = plan_import(&[], None, Some("online"), "x.png", &[], today(), 7, String::new);
        assert_eq!(plan, Plan::default());
    }

    #[test]
    fn a_long_handout_is_clipped_to_a_note() {
        let pages = [Page {
            page: 1,
            text: "word ".repeat(6_000),
        }];
        let note = plan_import(&[], None, None, "Syllabus", &pages, today(), 7, String::new)
            .note
            .unwrap();
        assert!(js_len(&note.body) <= MAX_NOTE_CHARS && note.body.ends_with('…'));
    }

    #[test]
    fn detects_only_a_plainly_stated_format() {
        for (text, want) in [
            ("This is a fully online course.", "online"),
            ("Remote instruction via Zoom", "online"),
            ("A virtual class with live sessions", "online"),
            ("This hybrid course has online modules", "hybrid"),
            ("Blended class: Tuesdays on campus", "hybrid"),
            ("This is an in-person class.", "inPerson"),
            ("The class meets in Room 204", "inPerson"),
            ("In\u{2011}person course", "inPerson"),
        ] {
            assert_eq!(detect_class_format(text), Some(want), "{text}");
        }
        assert_eq!(detect_class_format("Submit online by Friday"), None);
        assert_eq!(detect_class_format("Welcome to Biology"), None);
    }

    #[test]
    fn long_lines_split_at_sentences() {
        assert_eq!(sentences("One. Two!  Three"), vec!["One.", "Two!", "Three"]);
        assert_eq!(sentences("v1.2 stays. End"), vec!["v1.2 stays.", "End"]);
    }
}
