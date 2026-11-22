//! A timetable pasted from a school portal or a spreadsheet, checked row by
//! row before any of it becomes classes.
//!
//! Port of the web's `lib/paste-schedule.ts` (tests from
//! `lib/paste-schedule.test.ts`); iOS `Logic/PasteSchedule.swift` adds
//! `reviewRows`, the first tick for repeats. The text never leaves this
//! device: only what the student pastes is read.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use crate::imports::{aliases, normalized_header, parse_days, parse_rows, parse_time};
use crate::meetings::{MAX_MEETINGS, class_meetings};
use crate::model::{ClassItem, ClassMeeting, DayIndex, SubjectColor};
use crate::notes::js_len;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Column {
    Name,
    Days,
    Start,
    End,
    Room,
    Instructor,
    Credits,
}

impl Column {
    pub const ALL: [Self; 7] = [
        Self::Name,
        Self::Days,
        Self::Start,
        Self::End,
        Self::Room,
        Self::Instructor,
        Self::Credits,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Course",
            Self::Days => "Days",
            Self::Start => "Start",
            Self::End => "End",
            Self::Room => "Room",
            Self::Instructor => "Teacher",
            Self::Credits => "Credits",
        }
    }

    /// The headings that mean this column: one list with the CSV import, as
    /// on the web (`HEADER_ALIASES`).
    fn aliases(self) -> &'static [&'static str] {
        aliases(match self {
            Self::Name => "name",
            Self::Days => "days",
            Self::Start => "start",
            Self::End => "end",
            Self::Room => "room",
            Self::Instructor => "instructor",
            Self::Credits => "credits",
        })
    }
}

/// One pasted meeting, still editable text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PasteRow {
    cells: [String; 7],
    pub selected: bool,
}

impl PasteRow {
    pub fn get(&self, c: Column) -> &str {
        &self.cells[c as usize]
    }
    pub fn set(&mut self, c: Column, text: &str) {
        self.cells[c as usize] = text.to_owned();
    }
}

pub const MAX_PASTE_LENGTH: usize = 100_000;
pub const MAX_PASTE_ROWS: usize = 200;

/// The example offered on the empty step.
pub const EXAMPLE: &str = "Course\tDays\tStart\tEnd\tRoom\nBiology\tMon/Wed\t9:00 AM\t10:00 AM\tScience 204\nBiology\tThu\t2:00 PM\t4:00 PM\tLab 3";

/// The pasted text as rows, or why it can't be read. Too much is refused,
/// never cut short.
pub fn read_pasted_schedule(text: &str) -> Result<Vec<PasteRow>, String> {
    if js_len(text) > MAX_PASTE_LENGTH {
        return Err("Paste up to 100,000 characters at a time.".into());
    }
    // A tab anywhere means cells copied from a portal or a spreadsheet.
    let delimiter = if text.contains('\t') { '\t' } else { ',' };
    let rows = parse_rows(text.trim(), delimiter, true)?;
    let Some(first) = rows.first() else {
        return Err("Paste a timetable first.".into());
    };
    let header: Vec<String> = first.iter().map(|c| normalized_header(c)).collect();
    let names = Column::Name.aliases();
    let has_header = header.iter().any(|h| names.contains(&h.as_str()));
    let positions: Vec<Option<usize>> = Column::ALL
        .iter()
        .enumerate()
        .map(|(i, c)| {
            if has_header {
                header.iter().position(|h| c.aliases().contains(&h.as_str()))
            } else {
                Some(i)
            }
        })
        .collect();
    if has_header && positions[..4].contains(&None) {
        return Err("Include Course, Days, Start and End columns. You can copy the example below.".into());
    }
    let data = if has_header { &rows[1..] } else { &rows[..] };
    if data.is_empty() {
        return Err("The table has headers but no classes.".into());
    }
    if data.len() > MAX_PASTE_ROWS {
        return Err("Paste up to 200 meetings at a time.".into());
    }
    Ok(data
        .iter()
        .map(|cells| {
            let mut row = PasteRow {
                selected: true,
                ..PasteRow::default()
            };
            for (c, at) in Column::ALL.iter().zip(&positions) {
                if let Some(text) = at.and_then(|i| cells.get(i)) {
                    row.set(*c, text.trim());
                }
            }
            row
        })
        .collect())
}

/// What one row says, once it can be read.
#[derive(Debug, Clone, PartialEq)]
pub struct PastedMeeting {
    pub name: String,
    pub days: Vec<DayIndex>,
    pub start: u16,
    pub end: u16,
    pub room: Option<String>,
    pub instructor: Option<String>,
    pub credits: Option<f64>,
}

fn filled(text: &str) -> Option<String> {
    Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

pub fn parse_row(row: &PasteRow) -> Result<PastedMeeting, String> {
    let raw_name = row.get(Column::Name);
    let name = raw_name.trim();
    if name.is_empty() || js_len(raw_name) > 200 {
        return Err("Enter a course name (up to 200 characters).".into());
    }
    // Every word in Days must be a day: "Mon/maybe" is refused, not read as
    // Monday alone (which is what `parse_days` on its own would do).
    let days_text = row.get(Column::Days).to_lowercase().replace('.', "");
    let mut tokens = days_text
        .split(|c: char| c.is_whitespace() || ",;/&".contains(c))
        .filter(|t| !t.is_empty())
        .peekable();
    if tokens.peek().is_none() || tokens.any(|t| parse_days(t).is_empty()) {
        return Err(
            "Use days such as Mon/Wed, Tue/Thu, Sat or Sun. Expand ambiguous day abbreviations.".into(),
        );
    }
    let (Some(start), Some(end)) = (
        parse_time(row.get(Column::Start)),
        parse_time(row.get(Column::End)),
    ) else {
        return Err(TIMES.into());
    };
    if end <= start {
        return Err(TIMES.into());
    }
    if js_len(row.get(Column::Room)) > 200 || js_len(row.get(Column::Instructor)) > 200 {
        return Err("Room and teacher must each be 200 characters or fewer.".into());
    }
    let credits_text = row.get(Column::Credits).trim();
    let credits = if credits_text.is_empty() {
        None
    } else {
        match credits_text.parse::<f64>() {
            Ok(n) if n.is_finite() && n > 0.0 => Some(n),
            _ => return Err("Credits must be greater than zero, or empty.".into()),
        }
    };
    Ok(PastedMeeting {
        name: name.into(),
        days: parse_days(row.get(Column::Days)),
        start,
        end,
        room: filled(row.get(Column::Room)),
        instructor: filled(row.get(Column::Instructor)),
        credits,
    })
}

const TIMES: &str = "Enter valid start/end times, with the end after the start (e.g. 9:00 AM, 10:00 AM).";

/// One meeting's identity: two ways of writing it give one key.
pub type SlotKey = (String, Vec<DayIndex>, u16, u16, String);

fn key(name: &str, days: &[DayIndex], start: u16, end: u16, room: Option<&str>) -> SlotKey {
    let mut days = days.to_vec();
    days.sort_unstable();
    (
        name.trim().to_lowercase(),
        days,
        start,
        end,
        room.unwrap_or_default().trim().to_lowercase(),
    )
}

fn key_of(m: &PastedMeeting) -> SlotKey {
    key(&m.name, &m.days, m.start, m.end, m.room.as_deref())
}

/// The meetings already on the timetable, to spot repeats.
pub fn existing_slots(classes: &[ClassItem]) -> BTreeSet<SlotKey> {
    classes
        .iter()
        .filter(|c| c.is_active())
        .flat_map(|c| {
            class_meetings(c)
                .into_iter()
                .map(|m| key(&c.name, m.days, m.start, m.end, m.room))
        })
        .collect()
}

pub fn already_there(m: &PastedMeeting, existing: &BTreeSet<SlotKey>) -> bool {
    existing.contains(&key_of(m))
}

/// Untick exact repeats, of the planner or of an earlier row.
pub fn review_rows(rows: Vec<PasteRow>, existing: &BTreeSet<SlotKey>) -> Vec<PasteRow> {
    let mut seen = existing.clone();
    rows.into_iter()
        .map(|mut row| {
            if let Ok(m) = parse_row(&row) {
                row.selected = seen.insert(key_of(&m));
            }
            row
        })
        .collect()
}

/// The ticked rows as classes. With `group`, rows naming one course become
/// one class with several meetings. `ids` gives each class and extra meeting
/// its id.
pub fn build_classes(
    rows: &[PasteRow],
    group: bool,
    mut ids: impl FnMut() -> String,
) -> Result<Vec<ClassItem>, String> {
    let mut out: Vec<(ClassItem, PastedMeeting)> = Vec::new();
    let mut seen: BTreeMap<SlotKey, PastedMeeting> = BTreeMap::new();
    for row in rows.iter().filter(|r| r.selected) {
        let m = parse_row(row)?;
        // The same meeting again: added once, unless the two disagree.
        if let Some(previous) = seen.get(&key_of(&m)) {
            if previous.credits != m.credits || previous.instructor != m.instructor {
                return Err(format!(
                    "\u{201C}{}\u{201D} repeats a meeting with different teachers or credits. Correct or uncheck the conflicting row.",
                    m.name
                ));
            }
            continue;
        }
        seen.insert(key_of(&m), m.clone());
        let same = out
            .iter_mut()
            .find(|(c, _)| group && c.name.to_lowercase() == m.name.to_lowercase());
        let Some((class, first)) = same else {
            out.push((class_of(&m, ids()), m));
            continue;
        };
        if class.additional_meetings.len() >= MAX_MEETINGS - 1 {
            return Err(format!(
                "A subject can have at most {MAX_MEETINGS} meeting times."
            ));
        }
        if first.credits != m.credits || first.instructor != m.instructor {
            return Err(format!(
                "\u{201C}{}\u{201D} has different teachers or credits. Correct the rows or turn off grouping.",
                m.name
            ));
        }
        class.additional_meetings.push(ClassMeeting {
            id: ids(),
            days: m.days,
            start: m.start,
            end: m.end,
            room: m.room,
            label: None,
        });
    }
    Ok(out.into_iter().map(|(c, _)| c).collect())
}

fn class_of(m: &PastedMeeting, id: String) -> ClassItem {
    let mut c = ClassItem {
        short: m
            .name
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .chars()
            .take(5)
            .collect(),
        color: SubjectColor::Indigo,
        days: m.days.clone(),
        start: m.start,
        end: m.end,
        room: m.room.clone(),
        remind_before: 15,
        ..ClassItem::new(id, &m.name)
    };
    c.extra.insert("alarm".into(), json!(true));
    if let Some(t) = &m.instructor {
        c.extra.insert("instructor".into(), json!(t));
    }
    if let Some(n) = m.credits {
        c.extra.insert("credits".into(), credits_json(n));
    }
    c
}

/// A whole number of credits as an integer, as the web writes it.
pub fn credits_json(n: f64) -> serde_json::Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<PasteRow> {
        read_pasted_schedule(text).unwrap()
    }
    fn days(m: &PastedMeeting) -> Vec<u8> {
        m.days.iter().map(|d| d.get()).collect()
    }
    fn build(rows: &[PasteRow], group: bool) -> Result<Vec<ClassItem>, String> {
        let mut n = 0;
        build_classes(rows, group, || {
            n += 1;
            format!("id{n}")
        })
    }

    #[test]
    fn reads_portal_aliases_weekends_and_am_pm() {
        let r = rows(
            "Course title\tMeeting days\tStart time\tEnd time\tLocation\nBiology\tSat/Sun\t2 PM\t3:30 PM\tLab 3",
        );
        let m = parse_row(&r[0]).unwrap();
        assert_eq!(
            (m.name.as_str(), days(&m), m.start, m.end),
            ("Biology", vec![5, 6], 840, 930)
        );
        assert_eq!(m.room.as_deref(), Some("Lab 3"));
    }

    #[test]
    fn quoted_commas_newlines_and_headerless_tables() {
        let r = rows("\"Art, studio\",MWF,09:00,10:00,\"Building A, 2\"");
        let m = parse_row(&r[0]).unwrap();
        assert_eq!((m.name.as_str(), days(&m)), ("Art, studio", vec![0, 2, 4]));
        assert_eq!(m.room.as_deref(), Some("Building A, 2"));
        let r = rows("Course,Days,Start,End,Room\nBiology,Mon,9,10,\"A\nB\"");
        assert_eq!(r[0].get(Column::Room), "A\nB");
        assert!(
            read_pasted_schedule("\"Art").is_err(),
            "an open quote would swallow the rest"
        );
    }

    #[test]
    fn invalid_rows_stay_editable_and_are_refused() {
        let mut r = rows("Biology\tMon/maybe\t9\t8");
        assert_eq!(r.len(), 1);
        assert!(parse_row(&r[0]).unwrap_err().starts_with("Use days such as"));
        assert!(build(&r, true).is_err());
        r[0].set(Column::Days, "Mon");
        assert!(parse_row(&r[0]).unwrap_err().starts_with("Enter valid start/end"));
        r[0].selected = false;
        assert_eq!(build(&r, true).unwrap(), []);
    }

    #[test]
    fn groups_lectures_and_labs_without_duplicates() {
        let r = rows("Biology\tMon\t9\t10\tHall\nBiology\tThu\t14\t16\tLab\nBiology\tThu\t14\t16\tLab");
        let out = build(&r, true).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].additional_meetings.len(), 1);
        let lab = &out[0].additional_meetings[0];
        assert_eq!((lab.start, lab.end, lab.room.as_deref()), (840, 960, Some("Lab")));
        assert_eq!(out[0].short, "Biolo");
        assert_eq!(build(&r, false).unwrap().len(), 2);
    }

    #[test]
    fn conflicting_details_are_never_silently_dropped() {
        let r = rows("Bio\tMon\t9\t10\tA\tTeacher A\t3\nBio\tThu\t14\t16\tB\tTeacher B\t4");
        assert!(
            build(&r, true)
                .unwrap_err()
                .contains("different teachers or credits")
        );
        let same = rows("Bio\tMon\t9\t10\tA\tTeacher A\nBio\tMon\t9\t10\tA\tTeacher B");
        assert!(build(&same, true).unwrap_err().contains("repeats a meeting"));
        assert!(parse_row(&rows("Bio\tMon\t9\t10\t\t\t0")[0]).is_err());
        let ok = build(&rows("Bio\tMon\t9\t10\t\tDr Okafor\t3"), true).unwrap();
        assert_eq!(ok[0].extra["credits"], 3);
        assert_eq!(ok[0].extra["instructor"], "Dr Okafor");
    }

    #[test]
    fn unsupported_headers_and_oversized_input_are_refused() {
        assert!(
            read_pasted_schedule("Course\tTime\nBio\t9-10")
                .unwrap_err()
                .contains("Include Course")
        );
        assert!(
            read_pasted_schedule(&"x".repeat(100_001))
                .unwrap_err()
                .contains("100,000")
        );
        let many = vec!["Bio\tMon\t9\t10"; 201].join("\n");
        assert!(read_pasted_schedule(&many).unwrap_err().contains("200"));
        assert_eq!(
            read_pasted_schedule("  ").unwrap_err(),
            "Paste a timetable first."
        );
    }

    #[test]
    fn repeats_start_unticked() {
        let existing = build(&rows("Biology\tMon\t9\t10\tHall"), true).unwrap();
        let slots = existing_slots(&existing);
        let r = review_rows(
            rows("biology \tMon\t9:00 AM\t10:00 AM\thall\nBiology\tTue\t9\t10\nBiology\tTue\t9\t10"),
            &slots,
        );
        let ticked: Vec<bool> = r.iter().map(|r| r.selected).collect();
        assert_eq!(ticked, [false, true, false]);
        assert!(already_there(&parse_row(&r[0]).unwrap(), &slots));
        assert_eq!(rows(EXAMPLE).len(), 2);
    }
}
