//! Finds due times (iOS `TimeRecogniser.swift`). No AM or PM is ever
//! invented: "at 5" lists 5 PM and 5 AM and the student picks.

use chrono::NaiveTime;

use super::text::{LEFT, SP, collapse_spaces, has, overlaps, regex, word};
use super::{Span, Status, lexicon as l};

#[derive(Debug, Clone, PartialEq)]
pub struct TimeFinding {
    pub value: Option<NaiveTime>,
    /// `Resolved` covers a range ("3-4pm"); `Vague` is a part of the day.
    pub status: Status,
    pub parts: Vec<Span>,
    /// The words kept as a note ("3-4pm", "tonight").
    pub note: Option<String>,
    pub alternatives: Vec<NaiveTime>,
    pub span: Option<Span>,
}

impl TimeFinding {
    fn missing() -> Self {
        Self {
            value: None,
            status: Status::Missing,
            parts: Vec::new(),
            note: None,
            alternatives: Vec::new(),
            span: None,
        }
    }
}

fn clock(h: u32, m: u32) -> Option<NaiveTime> {
    NaiveTime::from_hms_opt(h, m, 0)
}

/// A 12-hour clock, or `None` for an impossible one ("13pm").
fn twelve(hour: u32, minute: u32, suffix: &str) -> Option<NaiveTime> {
    if !(1..=12).contains(&hour) {
        return None;
    }
    clock(hour % 12 + if suffix.starts_with('p') { 12 } else { 0 }, minute)
}

/// The readings of a clock with no AM/PM, likeliest first for a student: 1–6
/// is usually afternoon, 7–11 morning, 12 noon. 13–23 is only a 24-hour time.
fn readings(hour: u32, minute: u32) -> Vec<NaiveTime> {
    let hours: &[u32] = match hour {
        1..=6 => &[hour + 12, hour],
        7..=11 => &[hour, hour + 12],
        12 => &[12, 0],
        13..=23 => &[hour],
        _ => &[],
    };
    hours.iter().filter_map(|h| clock(*h, minute)).collect()
}

fn num(m: &regex::Captures<'_>, i: usize) -> u32 {
    m.get(i).and_then(|g| g.as_str().parse().ok()).unwrap_or(0)
}

fn span_of(m: &regex::Captures<'_>) -> Span {
    m.get(0).map(|g| g.range()).unwrap_or_default()
}

pub fn find(lower: &str) -> TimeFinding {
    if let Some(range) = time_range(lower) {
        return range;
    }
    let ampm = l::AMPM;
    let mut found: Vec<(Span, NaiveTime)> = Vec::new();
    let mut hard_invalid: Option<Span> = None;
    // "at 5:00": a one-digit hour with no AM/PM. Ambiguous, but readable.
    let mut loose: Vec<(Span, u32, u32)> = Vec::new();

    let with_suffix = word(&format!(
        "(?:at{SP}+|by{SP}+)?([0-9]{{1,2}})(?::([0-9]{{2}}))?{SP}*({ampm})"
    ));
    for m in with_suffix.captures_iter(lower) {
        match twelve(num(&m, 1), num(&m, 2), &m[3]) {
            Some(t) => found.push((span_of(&m), t)),
            None => {
                hard_invalid.get_or_insert(span_of(&m));
            }
        }
    }
    let plain = word(&format!("(?:at{SP}+|by{SP}+)?([0-9]{{1,2}}):([0-9]{{2}})"));
    for m in plain.captures_iter(lower) {
        let span = span_of(&m);
        if found.iter().any(|(s, _)| overlaps(s, &span)) {
            continue;
        }
        let (hour, minute) = (num(&m, 1), num(&m, 2));
        match (m[1].len(), clock(hour, minute)) {
            (2, Some(t)) => found.push((span, t)),
            (1, _) if (1..=12).contains(&hour) && minute <= 59 => loose.push((span, hour, minute)),
            _ => {
                hard_invalid.get_or_insert(span);
            }
        }
    }
    for m in word(&format!("(?:by{SP}+|at{SP}+)?midnight")).find_iter(lower) {
        let t = if m.as_str().starts_with("by") {
            clock(23, 59)
        } else {
            clock(0, 0)
        };
        found.extend(t.map(|t| (m.range(), t)));
    }
    for m in word(&format!("(?:by{SP}+|at{SP}+)?noon")).find_iter(lower) {
        found.extend(clock(12, 0).map(|t| (m.range(), t)));
    }
    // "by 10/30" is a date, not an ambiguous "by 10" clock. (The phones say
    // this with a lookahead, which the regex crate doesn't have.)
    let bare: Vec<(Span, u32)> = regex(&format!("{LEFT}(?:at|by){SP}+([0-9]{{1,2}})"))
        .captures_iter(lower)
        .filter_map(|m| {
            let span = span_of(&m);
            let next = lower.as_bytes().get(span.end).copied();
            let cut =
                next.is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'/' | b'-'));
            (!cut).then(|| (span, num(&m, 1)))
        })
        .filter(|(s, _)| !found.iter().any(|(f, _)| overlaps(f, s)))
        .filter(|(s, _)| !loose.iter().any(|(f, _, _)| overlaps(f, s)))
        .collect();

    let mut unique: Vec<NaiveTime> = Vec::new();
    for (_, t) in &found {
        if !unique.contains(t) {
            unique.push(*t);
        }
    }
    let unsure = !found.is_empty() && has(&word(&l::alternation(l::UNCERTAINTY)), lower);
    let first_span = found
        .iter()
        .map(|(s, _)| s.clone())
        .chain(loose.iter().map(|(s, _, _)| s.clone()))
        .chain(bare.iter().map(|(s, _)| s.clone()))
        .chain(hard_invalid.clone())
        .min_by_key(|s| s.start);

    if hard_invalid.is_some() || !bare.is_empty() || !loose.is_empty() || unique.len() > 1 || unsure {
        let alternatives = if hard_invalid.is_some() {
            Vec::new()
        } else if found.is_empty() && bare.len() + loose.len() == 1 {
            // Exactly one clock with no AM/PM: offer both readings.
            match (loose.first(), bare.first()) {
                (Some((_, h, m)), _) => readings(*h, *m),
                (None, Some((_, h))) => readings(*h, 0),
                (None, None) => Vec::new(),
            }
        } else if bare.is_empty() && loose.is_empty() {
            unique
        } else {
            Vec::new()
        };
        return TimeFinding {
            status: Status::Ambiguous,
            alternatives,
            span: first_span,
            ..TimeFinding::missing()
        };
    }
    if let Some(only) = unique.first() {
        return TimeFinding {
            value: Some(*only),
            status: Status::Resolved,
            parts: found.into_iter().map(|(s, _)| s).collect(),
            span: first_span,
            ..TimeFinding::missing()
        };
    }
    match word(&l::alternation(l::DAY_PARTS)).find(lower) {
        Some(m) => TimeFinding {
            status: Status::Vague,
            parts: vec![m.range()],
            note: Some(m.as_str().to_owned()),
            span: Some(m.range()),
            ..TimeFinding::missing()
        },
        None => TimeFinding::missing(),
    }
}

/// "3-4pm": the start time, with the whole range kept as a note.
fn time_range(lower: &str) -> Option<TimeFinding> {
    let ampm = l::AMPM;
    let pattern = word(&format!(
        "(?:at{SP}+)?([0-9]{{1,2}})(?::([0-9]{{2}}))?{SP}*[-\u{2013}]{SP}*([0-9]{{1,2}})(?::([0-9]{{2}}))?{SP}*({ampm})"
    ));
    let m = pattern.captures(lower)?;
    let span = span_of(&m);
    let start = twelve(num(&m, 1), num(&m, 2), &m[5]);
    let end = twelve(num(&m, 3), num(&m, 4), &m[5]);
    let remainder = format!("{}{}", &lower[..span.start], &lower[span.end..]);
    let another = has(
        &word(&format!(
            "at{SP}+[0-9]{{1,2}}|[0-9]{{1,2}}(?::[0-9]{{2}})?{SP}*{ampm}"
        )),
        &remainder,
    );
    match (start, end) {
        (Some(start), Some(end)) if start < end && !another => {
            let note = collapse_spaces(&lower[span.clone()]);
            Some(TimeFinding {
                value: Some(start),
                status: Status::Resolved,
                parts: vec![span.clone()],
                note: Some(note.strip_prefix("at ").map_or(note.clone(), str::to_owned)),
                alternatives: Vec::new(),
                span: Some(span),
            })
        }
        _ => Some(TimeFinding {
            status: Status::Ambiguous,
            span: Some(span),
            ..TimeFinding::missing()
        }),
    }
}
