//! The timetable and open work as a calendar file (`classping.ics`).
//!
//! Port of the web's `lib/calendar.ts` (tests from `lib/calendar.test.ts`);
//! iOS `Logic/CalendarExport.swift` builds the same file. Times are floating
//! local ones, no zone: "9:00 Monday" wherever the calendar is.

use std::collections::BTreeSet;

use chrono::{Duration, NaiveDate, NaiveDateTime, Timelike};
use serde_json::Value;

use crate::deadline::{Deadline, instant};
use crate::meetings::{Meeting, expand};
use crate::model::{ClassItem, DayIndex, TaskItem, TaskKind};
use crate::task_reminders::reminder_on;

/// The semester: events start no earlier and stop repeating after it.
#[derive(Debug, Clone, Copy, Default)]
pub struct Term {
    pub start: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
}

const BY_DAY: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

/// `utc` is the moment it's made, for the stamp every event carries.
pub fn build_calendar(
    classes: &[ClassItem],
    tasks: &[TaskItem],
    now: NaiveDateTime,
    utc: NaiveDateTime,
    term: Term,
) -> String {
    let stamp = utc.format("%Y%m%dT%H%M%SZ").to_string();
    // An end before the start is a typo, not a term.
    let window = match (term.start, term.end) {
        (Some(s), Some(e)) if e < s => None,
        (None, None) => None,
        (s, e) => Some((s, e.and_then(|d| d.and_hms_opt(23, 59, 0)))),
    };
    let mut lines: Vec<String> = [
        "BEGIN:VCALENDAR",
        "VERSION:2.0",
        "PRODID:-//ClassPing//Timetable//EN",
        "CALSCALE:GREGORIAN",
        "METHOD:PUBLISH",
        "X-WR-CALNAME:ClassPing",
    ]
    .map(String::from)
    .to_vec();
    for m in expand(classes.iter().filter(|c| c.is_active())) {
        class_event(&m, &stamp, now, window, &mut lines);
    }
    for t in tasks.iter().filter(|t| t.is_live()) {
        let class = classes
            .iter()
            .find(|c| c.is_active() && c.id == t.class_id)
            .map(|c| c.name.as_str());
        task_event(t, class, &stamp, &mut lines);
    }
    lines.push("END:VCALENDAR".into());
    lines.iter().map(|l| fold(l)).collect::<Vec<_>>().join("\r\n") + "\r\n"
}

fn local(t: NaiveDateTime) -> String {
    t.format("%Y%m%dT%H%M00").to_string()
}

fn minute(day: NaiveDate, mins: u16) -> NaiveDateTime {
    day.and_hms_opt(u32::from(mins) / 60, u32::from(mins) % 60, 0)
        .unwrap_or_default()
}

type Window = Option<(Option<NaiveDate>, Option<NaiveDateTime>)>;

fn class_event(m: &Meeting<'_>, stamp: &str, now: NaiveDateTime, window: Window, out: &mut Vec<String>) {
    let days: BTreeSet<DayIndex> = m.days.iter().copied().collect();
    if days.is_empty() {
        return;
    }
    let c = m.class;
    let (from, until) = window.unwrap_or_default();
    // The first meeting inside the term: its opening week before the semester
    // begins, otherwise from today.
    let anchor = from
        .filter(|f| f.and_hms_opt(0, 0, 0).is_some_and(|f| f > now))
        .unwrap_or(now.date());
    let mut day = anchor;
    for _ in 0..7 {
        if days.contains(&DayIndex::of(day)) {
            break;
        }
        day += Duration::days(1);
    }
    let start = minute(day, m.start);
    if until.is_some_and(|u| start > u) {
        return;
    }
    let by_day: Vec<&str> = days.iter().map(|d| BY_DAY[usize::from(d.get())]).collect();
    // UNTIL is floating local time, like DTSTART: RFC 5545 wants the two to
    // agree, and a UTC one could add or drop the last week.
    let until = until.map_or(String::new(), |u| format!(";UNTIL={}", local(u)));
    out.extend([
        "BEGIN:VEVENT".into(),
        // Stable, so importing again updates instead of duplicating.
        format!("UID:classping-class-{}@classping", m.key()),
        format!("DTSTAMP:{stamp}"),
        format!("DTSTART:{}", local(start)),
        format!("DTEND:{}", local(minute(day, m.end))),
        format!("RRULE:FREQ=WEEKLY;BYDAY={}{until}", by_day.join(",")),
        format!("SUMMARY:{}", escape(&c.name)),
    ]);
    if let Some(room) = m.room.filter(|r| !r.is_empty()) {
        out.push(format!("LOCATION:{}", escape(room)));
    }
    let text = |k: &str| c.extra.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let detail: Vec<String> = [
        text("instructor").map(|t| format!("With {t}")),
        text("notes").map(str::to_owned),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !detail.is_empty() {
        out.push(format!("DESCRIPTION:{}", escape(&detail.join("\n"))));
    }
    if c.extra.get("alarm").and_then(Value::as_bool).unwrap_or(true) {
        // One alarm per distinct lead time, the earliest heads-up first.
        let leads: BTreeSet<u64> = c
            .extra
            .get("reminders")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .chain([u64::from(c.remind_before)])
            .collect();
        for mins in leads.into_iter().rev() {
            out.extend(alarm(
                &format!("-PT{mins}M"),
                &format!("{} starts in {}", c.name, lead(mins)),
            ));
        }
    }
    out.push("END:VEVENT".into());
}

fn task_event(t: &TaskItem, class: Option<&str>, stamp: &str, out: &mut Vec<String>) {
    // An undated task has no day to be put on.
    let Some(due) = instant(Deadline::of(t)).filter(|_| !t.done) else {
        return;
    };
    let exam = t.kind == TaskKind::Exam;
    // An exam blocks out a sitting; anything else is a short marker.
    let end = due + Duration::minutes(if exam { 90 } else { 30 });
    out.extend([
        "BEGIN:VEVENT".into(),
        format!("UID:classping-task-{}@classping", t.id),
        format!("DTSTAMP:{stamp}"),
        format!("DTSTART:{}", local(due.with_second(0).unwrap_or(due))),
        format!("DTEND:{}", local(end)),
        format!(
            "SUMMARY:{}",
            escape(&if exam {
                format!("\u{1F4DD} {}", t.title)
            } else {
                format!("{} due", t.title)
            })
        ),
    ]);
    if let Some(name) = class.filter(|n| !n.is_empty()) {
        out.push(format!("DESCRIPTION:{}", escape(name)));
    }
    if reminder_on(t) {
        let due_word = if exam { "" } else { "due " };
        if exam {
            out.extend(alarm("-P7D", &format!("{} is in a week", t.title)));
        }
        out.extend(alarm("-PT24H", &format!("{} is {due_word}in 24 hours", t.title)));
    }
    out.push("END:VEVENT".into());
}

fn alarm(trigger: &str, text: &str) -> [String; 5] {
    [
        "BEGIN:VALARM".into(),
        "ACTION:DISPLAY".into(),
        format!("TRIGGER:{trigger}"),
        format!("DESCRIPTION:{}", escape(text)),
        "END:VALARM".into(),
    ]
}

/// "1 day", "3 hours", "15 minutes".
fn lead(mins: u64) -> String {
    let unit = |n: u64, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    if mins.is_multiple_of(1440) {
        unit(mins / 1440, "day")
    } else if mins.is_multiple_of(60) {
        unit(mins / 60, "hour")
    } else {
        unit(mins, "minute")
    }
}

/// Text per RFC 5545: backslash, semicolon, comma and newlines escaped.
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace(';', "\\;")
        .replace(',', "\\,")
        .replace("\r\n", "\\n")
        .replace('\n', "\\n")
}

/// Long lines folded: 74 UTF-16 units, then 73 after each leading space, and
/// never through the middle of a character.
fn fold(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let (mut used, mut width) = (0, 74);
    for c in line.chars() {
        if used + c.len_utf16() > width {
            out.push_str("\r\n ");
            (used, width) = (0, 73);
        }
        used += c.len_utf16();
        out.push(c);
    }
    out
}

/// What goes in, or why there's nothing to export.
pub fn summary(classes: usize, open_tasks: usize) -> String {
    if classes == 0 && open_tasks == 0 {
        return "Add a class or assignment first.".into();
    }
    format!(
        "Exports {classes} {} and {open_tasks} open {}. Add it again after you change your schedule.",
        if classes == 1 { "class" } else { "classes" },
        if open_tasks == 1 {
            "assignment"
        } else {
            "assignments"
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::{parse_date, parse_time};
    use serde_json::json;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }
    fn class() -> ClassItem {
        ClassItem {
            days: [0, 2].into_iter().filter_map(DayIndex::new).collect(),
            start: 600,
            end: 680,
            remind_before: 15,
            ..ClassItem::new("c1", "Chemistry")
        }
    }
    fn task(kind: TaskKind) -> TaskItem {
        let mut t = TaskItem {
            class_id: "c1".into(),
            kind,
            due: parse_date("2026-08-20"),
            due_time: parse_time("17:00"),
            ..TaskItem::new("t1", "Essay")
        };
        t.extra.insert("reminder".into(), json!(true));
        t
    }
    /// Thursday 2026-08-06, 09:00.
    fn build(classes: &[ClassItem], tasks: &[TaskItem], term: Term) -> String {
        build_calendar(
            classes,
            tasks,
            at("2026-08-06 09:00"),
            at("2026-08-06 13:00"),
            term,
        )
    }
    fn term(start: Option<&str>, end: Option<&str>) -> Term {
        Term {
            start: start.and_then(parse_date),
            end: end.and_then(parse_date),
        }
    }

    #[test]
    fn wraps_in_a_calendar_with_crlf_and_balanced_parts() {
        let ics = build(&[class()], &[task(TaskKind::Exam)], Term::default());
        assert!(ics.starts_with("BEGIN:VCALENDAR\r\n") && ics.ends_with("END:VCALENDAR\r\n"));
        assert!(!ics.replace("\r\n", "").contains('\n'));
        let count = |word: &str| ics.lines().filter(|l| l.starts_with(word)).count();
        assert_eq!(count("BEGIN:"), count("END:"));
        assert!(ics.contains("DTSTAMP:20260806T130000Z"));
    }

    #[test]
    fn writes_a_weekly_rule_from_the_next_meeting_in_floating_time() {
        let ics = build(&[class()], &[], Term::default());
        assert!(ics.contains("RRULE:FREQ=WEEKLY;BYDAY=MO,WE\r\n"));
        assert!(ics.contains("DTSTART:20260810T100000\r\n"));
        assert!(ics.contains("DTEND:20260810T112000\r\n"));
        assert!(ics.contains("UID:classping-class-c1"));
        let mut none = class();
        none.days.clear();
        assert!(!build(&[none], &[], Term::default()).contains("VEVENT"));
    }

    #[test]
    fn the_term_bounds_the_rule() {
        let of = |s, e| build(&[class()], &[], term(s, e));
        assert!(of(None, Some("2026-12-18")).contains(";UNTIL=20261218T235900"));
        assert!(of(Some("2026-09-01"), None).contains("DTSTART:20260902T100000"));
        assert!(of(Some("2026-08-01"), None).contains("DTSTART:20260810T100000"));
        assert!(
            !of(None, Some("2026-08-01")).contains("VEVENT"),
            "the term has ended"
        );
        let inverted = of(Some("2026-12-01"), Some("2026-08-01"));
        assert!(inverted.contains("VEVENT") && !inverted.contains("UNTIL"));
        // Deadlines stay even outside the term.
        let ics = build(&[], &[task(TaskKind::Assignment)], term(None, Some("2026-08-01")));
        assert!(ics.contains("SUMMARY:Essay due"));
    }

    #[test]
    fn alarms_are_distinct_and_earliest_first() {
        let mut c = class();
        c.extra.insert("reminders".into(), json!([1440, 15, 60]));
        let ics = build(&[c.clone()], &[], Term::default());
        let triggers: Vec<&str> = ics.lines().filter(|l| l.starts_with("TRIGGER")).collect();
        assert_eq!(triggers, ["TRIGGER:-PT1440M", "TRIGGER:-PT60M", "TRIGGER:-PT15M"]);
        assert!(ics.contains("Chemistry starts in 1 day") && ics.contains("starts in 1 hour"));
        c.extra.insert("alarm".into(), json!(false));
        assert!(!build(&[c], &[], Term::default()).contains("VALARM"));
    }

    #[test]
    fn room_teacher_and_notes_come_along() {
        let mut c = class();
        c.room = Some("Sci 204".into());
        c.extra.insert("instructor".into(), json!("Dr. Okafor"));
        c.extra.insert("notes".into(), json!("Bring goggles\nand gloves"));
        let ics = build(&[c], &[], Term::default());
        assert!(ics.contains("LOCATION:Sci 204\r\n"));
        assert!(ics.contains("DESCRIPTION:With Dr. Okafor\\nBring goggles\\nand gloves"));
        assert!(!build(&[class()], &[], Term::default()).contains("LOCATION"));
    }

    #[test]
    fn exams_block_a_sitting_and_warn_a_week_out() {
        let exam = build(&[class()], &[task(TaskKind::Exam)], Term::default());
        assert!(exam.contains("DTEND:20260820T183000"));
        assert!(exam.contains("TRIGGER:-P7D") && exam.contains("Essay is in a week"));
        let work = build(&[class()], &[task(TaskKind::Assignment)], Term::default());
        assert!(work.contains("DTEND:20260820T173000"));
        assert!(work.contains("Essay is due in 24 hours") && !work.contains("-P7D"));
        assert!(work.contains("DESCRIPTION:Chemistry\r\n"));
    }

    #[test]
    fn done_undated_and_deleted_work_is_left_out() {
        let mut done = task(TaskKind::Assignment);
        done.done = true;
        let mut undated = task(TaskKind::Assignment);
        undated.due = None;
        let mut gone = task(TaskKind::Assignment);
        gone.deleted_at = Some(1);
        assert!(!build(&[], &[done, undated, gone], Term::default()).contains("VEVENT"));
        let mut quiet = task(TaskKind::Assignment);
        quiet.extra.insert("reminder".into(), json!(false));
        assert!(!build(&[], &[quiet], Term::default()).contains("VALARM"));
    }

    #[test]
    fn reserved_characters_are_escaped_and_long_lines_folded() {
        let mut c = class();
        c.name = format!("A\\B;C,{}", "\u{1F600}x".repeat(60));
        let ics = build(&[c], &[], Term::default());
        assert!(ics.contains("SUMMARY:A\\\\B\\;C\\,"));
        for line in ics.split("\r\n") {
            assert!(line.encode_utf16().count() <= 74, "{line}");
        }
        // Unfolding gives the whole name back, no character cut in half.
        assert!(ics.replace("\r\n ", "").contains(&"\u{1F600}x".repeat(60)));
    }

    #[test]
    fn the_summary_counts_or_explains() {
        assert_eq!(summary(0, 0), "Add a class or assignment first.");
        assert!(summary(1, 2).starts_with("Exports 1 class and 2 open assignments."));
    }
}
