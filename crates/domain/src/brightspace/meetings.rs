//! When a class meets. Brightspace has no field for it, so it is recognised:
//! from calendar events that repeat week after week, and from text such as
//! "Meets MWF 10:00-10:50 AM" in a course description or a schedule the
//! student pastes from MaineStreet ("MoWeFr 10:00AM - 10:50AM").
//!
//! A recognised time is only a suggestion: it lands in an editable row, and
//! the paste-timetable parser checks it again before anything is saved.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use chrono::{Datelike, NaiveDateTime, Timelike};
use regex::Regex;

use super::{CourseTitle, RemoteEvent, kinds};
use crate::imports::{parse_days, parse_time};
use crate::meetings::MAX_MEETINGS;
use crate::model::{DayIndex, TaskKind};
use crate::paste_schedule::{parse_row, read_pasted_schedule};

/// One weekly meeting, before it's a class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meeting {
    pub days: Vec<DayIndex>,
    /// Minutes after midnight, local.
    pub start: u16,
    pub end: u16,
    pub room: Option<String>,
}

/// The ISO weeks (year, week) one weekly slot was seen in, and its rooms.
type Sightings = (BTreeSet<(i32, u32)>, Vec<String>);

fn minutes(t: NaiveDateTime) -> u16 {
    (t.hour() * 60 + t.minute()) as u16
}

/// A class meeting is an event that recurs: the same weekday and times in at
/// least two different weeks. Due dates, exams, all-day entries and office
/// hours are not meetings.
pub fn infer_meetings(events: &[RemoteEvent]) -> Vec<Meeting> {
    // (weekday, start, end) → the weeks it happened in, and its rooms.
    let mut slots: BTreeMap<(DayIndex, u16, u16), Sightings> = BTreeMap::new();
    for e in events {
        let length = (e.end - e.start).num_minutes();
        let title = e.title.to_lowercase();
        if e.associated
            || e.all_day
            || !(20..=300).contains(&length)
            || e.start.date() != e.end.date()
            || kinds(&e.title).0 == TaskKind::Exam
            || title.contains("office hour")
            || title.contains("due")
        {
            continue;
        }
        let week = e.start.date().iso_week();
        let slot = slots
            .entry((DayIndex::of(e.start.date()), minutes(e.start), minutes(e.end)))
            .or_default();
        slot.0.insert((week.year(), week.week()));
        slot.1.extend(e.location.clone());
    }
    // Days sharing a time and room are one meeting: Mon/Wed/Fri at 10.
    let mut merged: BTreeMap<(u16, u16, Option<String>), Vec<DayIndex>> = BTreeMap::new();
    for ((day, start, end), (weeks, rooms)) in slots {
        if weeks.len() < 2 {
            continue;
        }
        merged
            .entry((start, end, most_common(rooms)))
            .or_default()
            .push(day);
    }
    let mut out: Vec<Meeting> = merged
        .into_iter()
        .map(|((start, end, room), days)| Meeting {
            days,
            start,
            end,
            room,
        })
        .collect();
    out.sort_by_key(|m| (m.days.first().copied(), m.start));
    out.truncate(MAX_MEETINGS);
    out
}

fn most_common(items: Vec<String>) -> Option<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for i in items {
        *counts.entry(i).or_default() += 1;
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(s, _)| s)
}

const TIME: &str = r"\d{1,2}(?::\d{2})?\s*(?:[ap]\.?m\.?)?";
static RANGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"(?i)\b({TIME})\s*(?:-|–|—|to)\s*({TIME})")).expect("valid pattern")
});
/// Two clock times side by side with no dash, as portal tables print them:
/// only when both carry minutes and AM/PM, so a stray number can't match.
static PAIR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(\d{1,2}:\d{2}\s*[ap]\.?m\.?)\s+(\d{1,2}:\d{2}\s*[ap]\.?m\.?)").expect("valid pattern")
});

/// Day spellings, longest first so "thu" wins over "th" and "t".
const DAY_PARTS: [(&str, u8); 22] = [
    ("thurs", 3),
    ("tues", 1),
    ("thur", 3),
    ("mon", 0),
    ("tue", 1),
    ("wed", 2),
    ("thu", 3),
    ("fri", 4),
    ("sat", 5),
    ("sun", 6),
    ("mo", 0),
    ("tu", 1),
    ("we", 2),
    ("th", 3),
    ("fr", 4),
    ("sa", 5),
    ("su", 6),
    ("m", 0),
    ("t", 1),
    ("w", 2),
    ("r", 3),
    ("f", 4),
];

/// The days one word names: "MWF", "TTh", "MoWeFr", "Tues", "Mondays".
/// `None` unless every letter is part of a day.
fn day_word(word: &str) -> Option<Vec<DayIndex>> {
    let lower = word.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    if lower.is_empty() {
        return None;
    }
    // Whole names, singular or plural.
    let singular = lower.strip_suffix('s').unwrap_or(&lower);
    for name in [lower.as_str(), singular] {
        if name.ends_with("day") {
            let days = parse_days(name);
            if !days.is_empty() {
                return Some(days);
            }
        }
    }
    let mut rest = lower.as_str();
    let mut days = BTreeSet::new();
    while !rest.is_empty() {
        let (part, day) = DAY_PARTS.iter().find(|(p, _)| rest.starts_with(p))?;
        days.insert(DayIndex::new(*day)?);
        rest = &rest[part.len()..];
    }
    Some(days.into_iter().collect())
}

/// Words allowed between day words and the time: "Mon and Wed from 2-3".
const JOINERS: [&str; 4] = ["and", "from", "at", "@"];

/// The days written just before a time range on the same line.
fn days_before(text: &str) -> Vec<DayIndex> {
    let mut found = BTreeSet::new();
    for word in text
        .split(|c: char| c.is_whitespace() || ",;/&|".contains(c))
        .filter(|w| !w.is_empty())
        .rev()
    {
        if JOINERS.contains(&word.to_lowercase().as_str()) {
            continue;
        }
        match day_word(word) {
            Some(days) => found.extend(days),
            None => break,
        }
    }
    found.into_iter().collect()
}

fn suffix(text: &str) -> Option<bool> {
    let t = text.to_lowercase().replace('.', "");
    if t.trim_end().ends_with("pm") {
        Some(true)
    } else if t.trim_end().ends_with("am") {
        Some(false)
    } else {
        None
    }
}

/// Clock text to minutes, borrowing AM/PM across the range: "11:00-12:15 PM"
/// starts at 11 AM, "1:00-2:15 PM" at 1 PM, and a bare "1:00-2:15" is read
/// as afternoon, because classes don't meet at 1 AM.
fn range_minutes(a: &str, b: &str) -> Option<(u16, u16)> {
    let (sa, sb) = (suffix(a), suffix(b));
    let bare = |t: &str| parse_time(t.trim());
    let with = |t: &str, pm: bool| parse_time(&format!("{} {}", t.trim(), if pm { "pm" } else { "am" }));
    let end = match sb {
        Some(_) => bare(b)?,
        None => {
            let e = bare(b)?;
            if sa.is_none() && e < 7 * 60 {
                e + 12 * 60
            } else {
                e
            }
        }
    };
    let start = match (sa, sb) {
        (Some(_), _) => bare(a)?,
        (None, Some(pm)) => with(a, pm).filter(|s| *s < end).or_else(|| with(a, !pm))?,
        (None, None) => {
            let s = bare(a)?;
            if s < 7 * 60 { s + 12 * 60 } else { s }
        }
    };
    (start < end && end - start <= 6 * 60 && end < 24 * 60).then_some((start, end))
}

/// Every "days + time range" written in `text`, one per line or more.
pub fn meetings_in_text(text: &str) -> Vec<Meeting> {
    let mut out: Vec<Meeting> = Vec::new();
    for line in text.lines() {
        // A dashed range is the usual form; side-by-side times are the
        // fallback, so one line never yields the same meeting read twice.
        let mut found = meetings_on_line(line, &RANGE);
        if found.is_empty() {
            found = meetings_on_line(line, &PAIR);
        }
        for m in found {
            if !out.contains(&m) {
                out.push(m);
            }
        }
    }
    out.truncate(MAX_MEETINGS);
    out
}

fn meetings_on_line(line: &str, pattern: &Regex) -> Vec<Meeting> {
    pattern
        .captures_iter(line)
        .filter_map(|c| {
            let (whole, a, b) = (c.get(0)?, c.get(1)?, c.get(2)?);
            let days = days_before(&line[..whole.start()]);
            let (start, end) = range_minutes(a.as_str(), b.as_str())?;
            (!days.is_empty()).then_some(Meeting {
                days,
                start,
                end,
                room: None,
            })
        })
        .collect()
}

/// Lowercase letters and digits only, so "BIO-100: Biology" and "bio 100
/// biology" match (iOS `matchKey`).
pub(crate) fn match_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Which of `courses` a line of schedule text is about: by course code
/// first, then by a title that appears in it when only one does.
fn course_named(line: &str, courses: &[(i64, CourseTitle)]) -> Option<i64> {
    let key = match_key(line);
    let by_code: Vec<i64> = courses
        .iter()
        .filter(|(_, t)| t.code.as_deref().is_some_and(|c| key.contains(&match_key(c))))
        .map(|(id, _)| *id)
        .collect();
    if let [only] = by_code[..] {
        return Some(only);
    }
    let by_title: Vec<i64> = courses
        .iter()
        .filter(|(_, t)| {
            let k = match_key(&t.title);
            k.len() >= 4 && key.contains(&k)
        })
        .map(|(id, _)| *id)
        .collect();
    if let [only] = by_title[..] {
        Some(only)
    } else {
        None
    }
}

/// Meeting times from schedule text the student pasted, filed under the
/// semester's courses. A table with headers goes through the paste parser;
/// anything else is read line by line, where a line naming a course starts
/// that course's block and each time range after it belongs to it.
pub fn apply_pasted_schedule(text: &str, courses: &[(i64, CourseTitle)]) -> BTreeMap<i64, Vec<Meeting>> {
    let mut out: BTreeMap<i64, Vec<Meeting>> = BTreeMap::new();
    let mut add = |id: i64, m: Meeting| {
        let list = out.entry(id).or_default();
        if !list.contains(&m) && list.len() < MAX_MEETINGS {
            list.push(m);
        }
    };
    if let Ok(rows) = read_pasted_schedule(text) {
        let mut matched = false;
        for row in &rows {
            if let Ok(m) = parse_row(row)
                && let Some(id) = course_named(&m.name, courses)
            {
                matched = true;
                add(
                    id,
                    Meeting {
                        days: m.days,
                        start: m.start,
                        end: m.end,
                        room: m.room,
                    },
                );
            }
        }
        if matched {
            return out;
        }
    }
    let mut current = None;
    for line in text.lines() {
        if let Some(id) = course_named(line, courses) {
            current = Some(id);
        }
        let Some(id) = current else { continue };
        for m in meetings_in_text(line) {
            add(id, m);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brightspace::read_course_title;
    use chrono::NaiveDate;

    fn days(list: &[u8]) -> Vec<DayIndex> {
        list.iter().filter_map(|d| DayIndex::new(*d)).collect()
    }

    fn at(day: &str, hm: (u32, u32), minutes: i64) -> (NaiveDateTime, NaiveDateTime) {
        let start = NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .unwrap()
            .and_hms_opt(hm.0, hm.1, 0)
            .unwrap();
        (start, start + chrono::Duration::minutes(minutes))
    }

    fn event(id: i64, title: &str, day: &str, hm: (u32, u32), minutes: i64) -> RemoteEvent {
        let (start, end) = at(day, hm, minutes);
        RemoteEvent {
            org_unit: 1,
            id,
            title: title.into(),
            start,
            end,
            all_day: false,
            associated: false,
            location: Some("Neville 101".into()),
        }
    }

    #[test]
    fn repeating_events_become_one_meeting_per_time() {
        // Mon/Wed 10:00-10:50 for two weeks, a Thursday lab once, an exam.
        let events = vec![
            event(1, "Lecture", "2026-09-07", (10, 0), 50),
            event(2, "Lecture", "2026-09-09", (10, 0), 50),
            event(3, "Lecture", "2026-09-14", (10, 0), 50),
            event(4, "Lecture", "2026-09-16", (10, 0), 50),
            event(5, "Lab", "2026-09-10", (14, 0), 110),
            event(6, "Midterm Exam", "2026-09-21", (10, 0), 50),
            event(7, "Midterm Exam", "2026-09-28", (10, 0), 50),
        ];
        let m = infer_meetings(&events);
        assert_eq!(
            m,
            vec![Meeting {
                days: days(&[0, 2]),
                start: 600,
                end: 650,
                room: Some("Neville 101".into())
            }]
        );
    }

    #[test]
    fn day_words_cover_portal_spellings() {
        assert_eq!(day_word("MWF"), Some(days(&[0, 2, 4])));
        assert_eq!(day_word("TTh"), Some(days(&[1, 3])));
        assert_eq!(day_word("TuTh"), Some(days(&[1, 3])));
        assert_eq!(day_word("MoWeFr"), Some(days(&[0, 2, 4])));
        assert_eq!(day_word("Tues"), Some(days(&[1])));
        assert_eq!(day_word("Mondays"), Some(days(&[0])));
        assert_eq!(day_word("Room"), None);
        assert_eq!(day_word("Chapters"), None);
    }

    #[test]
    fn text_meetings_need_days_and_a_sane_range() {
        let found = meetings_in_text(
            "Class meets MWF 10:00-10:50 AM in Neville 101.\nLab: Thursday 2:00 PM - 3:50 PM\nRead chapters 3-5.",
        );
        assert_eq!(
            found,
            vec![
                Meeting {
                    days: days(&[0, 2, 4]),
                    start: 600,
                    end: 650,
                    room: None
                },
                Meeting {
                    days: days(&[3]),
                    start: 840,
                    end: 950,
                    room: None
                },
            ]
        );
    }

    #[test]
    fn am_pm_is_borrowed_across_the_range() {
        assert_eq!(range_minutes("11:00", "12:15 PM"), Some((660, 735)));
        assert_eq!(range_minutes("1:00", "2:15 PM"), Some((780, 855)));
        assert_eq!(range_minutes("1:00", "2:15"), Some((780, 855)));
        assert_eq!(range_minutes("9", "10"), Some((540, 600)));
        assert_eq!(range_minutes("10:00 AM", "9:00 AM"), None);
    }

    #[test]
    fn mainestreet_text_files_times_under_each_course() {
        let courses = vec![
            (
                1,
                read_course_title("COS 125: Intro to Problem Solving (Fall 2026)", None),
            ),
            (2, read_course_title("MAT 126 Calculus II", None)),
        ];
        let pasted = "COS 125 - Intro Problem Solving\n\
            Class Nbr\tSection\tComponent\tDays & Times\tRoom\n\
            81234\t0001\tLecture\tMoWeFr 10:00AM - 10:50AM\tNeville Hall 101\n\
            81235\t0101\tLaboratory\tTh 2:00PM - 3:50PM\tBoardman 220\n\
            MAT 126 - Calculus II\n\
            81900\t0002\tLecture\tTuTh 11:00AM - 12:15PM\tLittle Hall 140";
        let found = apply_pasted_schedule(pasted, &courses);
        assert_eq!(found[&1].len(), 2);
        assert_eq!(found[&1][0].days, days(&[0, 2, 4]));
        assert_eq!((found[&1][1].start, found[&1][1].end), (840, 950));
        assert_eq!(found[&2][0].days, days(&[1, 3]));
        assert_eq!((found[&2][0].start, found[&2][0].end), (660, 735));
    }

    #[test]
    fn a_pasted_table_with_headers_goes_through_the_paste_parser() {
        let courses = vec![(7, read_course_title("BIO 100 Basic Biology", None))];
        let pasted = "Course\tDays\tStart\tEnd\tRoom\nBIO 100\tMon/Wed\t9:00 AM\t10:00 AM\tScience 204";
        let found = apply_pasted_schedule(pasted, &courses);
        assert_eq!(found[&7][0].room.as_deref(), Some("Science 204"));
        assert_eq!(found[&7][0].start, 540);
    }
}
