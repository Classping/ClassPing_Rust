//! Finds due dates (iOS `DateRecogniser.swift`). Where a date is unclear it
//! returns the readings it could mean ("next Friday" → this week's or next
//! week's) and picks neither: never invent a deadline.

use chrono::{Datelike, Duration, NaiveDate};

use super::text::{SP, has, word};
use super::{Span, Status, lexicon as l};

#[derive(Debug, Clone, PartialEq)]
pub struct DateFinding {
    pub value: Option<NaiveDate>,
    pub status: Status,
    /// Spans to take out of the title; only when resolved.
    pub parts: Vec<Span>,
    /// Possible readings when not resolved, best first.
    pub alternatives: Vec<NaiveDate>,
    pub span: Option<Span>,
}

impl DateFinding {
    pub fn missing() -> Self {
        Self {
            value: None,
            status: Status::Missing,
            parts: Vec::new(),
            alternatives: Vec::new(),
            span: None,
        }
    }
}

/// Dates in `lower` (which may be masked to one clause).
pub fn find(lower: &str, today: NaiveDate, month_first: bool) -> DateFinding {
    let lead = format!("(?:(?:{}){SP}+)?", l::alternation(l::DATE_LEAD_INS));
    let weekday = l::WEEKDAY;
    // The span takes in a lead-in ("due next Friday"), so picking a reading
    // takes "due" out of the title along with the date.
    let vague = word(&format!(
        "{lead}(?:next{SP}+{weekday}|{})",
        l::alternation(l::VAGUE_DATES)
    ));
    if let Some(first) = vague.find(lower) {
        let mut alternatives = Vec::new();
        for m in word(&format!("next{SP}+({weekday})")).captures_iter(lower) {
            let offset = days_until(&m[1], today, false);
            for day in [today + Duration::days(offset), today + Duration::days(offset + 7)] {
                if !alternatives.contains(&day) {
                    alternatives.push(day);
                }
            }
        }
        return DateFinding {
            status: Status::Vague,
            alternatives,
            span: Some(first.range()),
            ..DateFinding::missing()
        };
    }
    // "Study for the physics final on Monday": Monday is the exam's day.
    if has(&word(&l::alternation(&[l::STUDY_FOR])), lower)
        && has(&word(&l::alternation(l::STUDY_FOR_EXAMS)), lower)
        && has(&word(weekday), lower)
        && !has(&word("today|tonight|tomorrow|tmrw"), lower)
    {
        return DateFinding::missing();
    }

    let mut found: Vec<(Span, NaiveDate)> = Vec::new();
    let mut invalid: Option<Span> = None;
    let mut add = |range: Span, day: Option<NaiveDate>| match day {
        Some(d) => found.push((range, d)),
        None => {
            if invalid.is_none() {
                invalid = Some(range);
            }
        }
    };
    // ISO dates read the same everywhere.
    for m in word(&format!("{lead}([0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}})")).captures_iter(lower) {
        add(range_of(&m, 0), crate::deadline::parse_date(&m[1]));
    }
    // Slash dates are month first, and only trusted for en-US.
    let slash = word(&format!("{lead}([0-9]{{1,2}})/([0-9]{{1,2}})(?:/([0-9]{{4}}))?"));
    for m in slash.captures_iter(lower) {
        let (month, day) = (number(&m[1]), number(&m[2]));
        let date = if !month_first {
            None
        } else if let Some(year) = m.get(3) {
            NaiveDate::from_ymd_opt(number(year.as_str()) as i32, month, day)
        } else {
            // The next time that day comes round, today included.
            (today.year()..=today.year() + 4)
                .filter_map(|y| NaiveDate::from_ymd_opt(y, month, day))
                .find(|d| *d >= today)
        };
        add(range_of(&m, 0), date);
    }
    let relative: Vec<&str> = l::RELATIVE_DAYS.iter().map(|(w, _)| *w).collect();
    for m in word(&format!("{lead}({})", l::alternation(&relative))).captures_iter(lower) {
        let offset = l::RELATIVE_DAYS
            .iter()
            .find(|(w, _)| *w == &m[1])
            .map_or(0, |(_, o)| *o);
        add(range_of(&m, 0), Some(today + Duration::days(offset)));
    }
    for m in word(&format!("in{SP}+([0-9]{{1,3}}){SP}+days?")).captures_iter(lower) {
        add(
            range_of(&m, 0),
            Some(today + Duration::days(i64::from(number(&m[1])))),
        );
    }
    for m in word(&format!("{lead}({weekday})")).captures_iter(lower) {
        add(
            range_of(&m, 0),
            Some(today + Duration::days(days_until(&m[1], today, true))),
        );
    }

    let mut unique: Vec<NaiveDate> = Vec::new();
    for (_, d) in &found {
        if !unique.contains(d) {
            unique.push(*d);
        }
    }
    let first_span = found
        .iter()
        .map(|(s, _)| s.clone())
        .min_by_key(|s| s.start)
        .or(invalid.clone());
    if unique.len() > 1 {
        return DateFinding {
            status: Status::Conflicting,
            alternatives: unique,
            span: first_span,
            ..DateFinding::missing()
        };
    }
    let unsure = has(&word(&l::alternation(l::UNCERTAINTY)), lower);
    if invalid.is_some() || (!found.is_empty() && unsure) {
        return DateFinding {
            status: Status::Vague,
            alternatives: unique,
            span: first_span,
            ..DateFinding::missing()
        };
    }
    match unique.first() {
        Some(only) => DateFinding {
            value: Some(*only),
            status: Status::Resolved,
            parts: found.into_iter().map(|(s, _)| s).collect(),
            alternatives: Vec::new(),
            span: first_span,
        },
        None => DateFinding::missing(),
    }
}

fn range_of(m: &regex::Captures<'_>, group: usize) -> Span {
    m.get(group).map(|g| g.range()).unwrap_or_default()
}

fn number(text: &str) -> u32 {
    text.parse().unwrap_or(0)
}

/// A bare "Friday" on a Friday is today; "next Friday" is a week away.
fn days_until(name: &str, today: NaiveDate, including_today: bool) -> i64 {
    let index = l::WEEKDAYS
        .iter()
        .position(|d| d.starts_with(&name[..3]))
        .unwrap_or(0) as i64;
    let offset = (index - i64::from(today.weekday().num_days_from_monday())).rem_euclid(7);
    if offset == 0 && !including_today {
        7
    } else {
        offset
    }
}

/// "by midnight" with no date means tonight.
pub fn by_midnight(lower: &str) -> bool {
    has(&word(&format!("by{SP}+midnight")), lower)
}
