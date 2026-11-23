//! Clauses and reminders (iOS `ReminderRecogniser.swift`,
//! `ReminderLeads.swift`): "essay due Friday, remind me Thursday at 6" has a
//! due clause and a reminder clause; "don't remind me" turns it off.

use chrono::{NaiveDate, NaiveTime};
use regex::Regex;

use super::text::{LEFT, RIGHT, SP, regex, word};
use super::{ReminderSpec, Span, lexicon as l};
use crate::local_time::LocalTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Plain,
    Due,
    Event,
    Reminder,
    Negated,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Clause {
    /// The clause's own words, spaces trimmed.
    pub range: Span,
    /// What to take out of the title: the clause plus its separator.
    pub removal: Span,
    pub role: Role,
    /// The cue words that decided the role.
    pub cue: Option<Span>,
}

/// The reminder verbs that start a new clause even without a comma.
const VERB: &str = "(?:remind|ping me|nudge me|notify me|alert me)";

fn negation() -> String {
    format!("(?:{})(?:{SP}+ever)?", l::alternation(l::NEGATIONS))
}

pub fn clauses(lower: &str) -> Vec<Clause> {
    let total = lower.len();
    // 1. Punctuation and joining words: ",", ";", "but", "then", and an "and"
    //    that leads into a reminder.
    let separator = regex(&format!(
        "{SP}*(?:[,;]|{LEFT}(?:{}){RIGHT}|{LEFT}(and)){SP}*",
        l::alternation(l::CLAUSE_JOINERS)
    ));
    let leads_in = regex(&format!("^{SP}+(?:{}{SP}+)?{VERB}", negation()));
    let mut pieces: Vec<Span> = Vec::new();
    let (mut start, mut from) = (0, 0);
    while let Some(m) = separator.captures_at(lower, from) {
        let whole = m.get(0).map(|g| g.range()).unwrap_or_default();
        if let Some(and) = m.get(1)
            && !leads_in.is_match(&lower[and.end()..])
        {
            // An ordinary "and" joins nothing; look again past it.
            from = and.end();
            continue;
        }
        if whole.start > start {
            pieces.push(start..whole.start);
        }
        start = whole.end;
        // An empty match can't happen (it needs a word or a mark).
        from = whole.end;
    }
    if start < total {
        pieces.push(start..total);
    }

    // 2. A reminder verb part-way through a piece starts its own clause:
    //    "essay due friday remind me thursday".
    let cue_start = regex(&format!("{LEFT}(?:(?:please|{}){SP}+)*{VERB}{RIGHT}", negation()));
    let mut cut: Vec<Span> = Vec::new();
    for piece in pieces {
        let piece = trim(piece, lower);
        if piece.is_empty() {
            continue;
        }
        match first_in(&cue_start, lower, &piece) {
            Some(m) if m.start > piece.start => {
                cut.push(trim(piece.start..m.start, lower));
                cut.push(m.start..piece.end);
            }
            _ => cut.push(piece),
        }
    }
    cut.retain(|r| !r.is_empty());

    cut.iter()
        .enumerate()
        .map(|(i, range)| {
            let removal = if i > 0 {
                cut[i - 1].end..range.end
            } else if cut.len() > 1 {
                0..cut[1].start
            } else {
                0..total
            };
            let (role, cue) = role_of(range, lower);
            Clause {
                range: range.clone(),
                removal,
                role,
                cue,
            }
        })
        .collect()
}

/// The first match inside `range` only, as if the rest weren't there.
fn first_in(r: &Regex, text: &str, range: &Span) -> Option<Span> {
    r.find(&text[range.clone()])
        .map(|m| range.start + m.start()..range.start + m.end())
}

fn role_of(range: &Span, lower: &str) -> (Role, Option<Span>) {
    let cues = [
        (
            format!("{}{SP}+(?:{})", negation(), l::alternation(l::REMINDER_CUES)),
            Role::Negated,
        ),
        (l::alternation(l::REMINDER_CUES), Role::Reminder),
        (l::alternation(l::DUE_CUES), Role::Due),
        (l::alternation(l::EVENT_CUES), Role::Event),
    ];
    for (pattern, role) in cues {
        if let Some(cue) = first_in(&word(&pattern), lower, range) {
            return (role, Some(cue));
        }
    }
    (Role::Plain, None)
}

fn trim(range: Span, text: &str) -> Span {
    let bytes = text.as_bytes();
    let space = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r');
    let (mut lo, mut hi) = (range.start, range.end);
    while lo < hi && space(bytes[lo]) {
        lo += 1;
    }
    while hi > lo && space(bytes[hi - 1]) {
        hi -= 1;
    }
    lo..hi
}

/// A task stores reminders as minutes *before* the deadline, not as times.
/// This is the one lead that fires at the moment the student named, or `None`
/// when it can't be stored exactly: the form then says so and asks. It never
/// rounds a reminder to fit. Real minutes, so a clock change is counted.
pub fn leads_for(
    reminder: ReminderSpec,
    due_day: Option<NaiveDate>,
    due_time: Option<NaiveTime>,
    zone: LocalTime<'_>,
) -> Option<u32> {
    if reminder.suppressed {
        return None;
    }
    let (time, due_day, due_time) = (reminder.time?, due_day?, due_time?);
    let due = (zone.to_ms)(due_day.and_time(due_time));
    let fire = (zone.to_ms)(reminder.day.unwrap_or(due_day).and_time(time));
    let ms = due - fire;
    let minutes = ms / 60_000;
    (ms % 60_000 == 0 && (1..=i64::from(crate::reminders::MAX_LEAD_MINUTES)).contains(&minutes))
        .then_some(minutes as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::{parse_date, parse_time};
    use crate::local_time::zones::NEW_YORK;

    fn spec(day: Option<&str>, time: Option<&str>) -> ReminderSpec {
        ReminderSpec {
            day: day.and_then(parse_date),
            time: time.and_then(parse_time),
            suppressed: false,
        }
    }
    fn leads(r: ReminderSpec, day: Option<&str>, time: Option<&str>) -> Option<u32> {
        leads_for(r, day.and_then(parse_date), time.and_then(parse_time), NEW_YORK)
    }
    const DUE: Option<&str> = Some("2026-10-30");
    const FIVE: Option<&str> = Some("17:00");

    #[test]
    fn a_named_moment_becomes_one_lead() {
        assert_eq!(
            leads(spec(Some("2026-10-29"), Some("18:00")), DUE, FIVE),
            Some(1380)
        );
        // A time alone is on the due day.
        assert_eq!(leads(spec(None, Some("09:00")), DUE, FIVE), Some(480));
        assert_eq!(leads(spec(Some("2026-10-16"), FIVE), DUE, FIVE), Some(20_160));
    }

    #[test]
    fn real_minutes_across_the_clock_change() {
        // Clocks go back on 1 Nov 2026 in New York: 49 hours, not 48.
        let r = spec(Some("2026-10-31"), Some("09:00"));
        assert_eq!(leads(r, Some("2026-11-02"), Some("09:00")), Some(2940));
    }

    #[test]
    fn refuses_what_cannot_be_stored_exactly() {
        let thursday = spec(Some("2026-10-29"), Some("18:00"));
        assert_eq!(leads(thursday, DUE, None), None);
        assert_eq!(leads(thursday, None, FIVE), None);
        assert_eq!(leads(spec(Some("2026-10-29"), None), DUE, FIVE), None);
        assert_eq!(
            leads(spec(DUE, Some("18:00")), DUE, FIVE),
            None,
            "after the deadline"
        );
        assert_eq!(leads(spec(None, FIVE), DUE, FIVE), None, "at the deadline");
        assert_eq!(
            leads(spec(Some("2026-10-01"), FIVE), DUE, FIVE),
            None,
            "over two weeks"
        );
        assert_eq!(leads(ReminderSpec::OFF, DUE, FIVE), None);
    }
}
