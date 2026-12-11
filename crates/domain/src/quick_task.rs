//! The small form a note's bell and plus open: file a reminder or an
//! assignment for the note's class without leaving the note.
//!
//! Port of iOS `Logic/QuickTask.swift` (tests from `QuickTaskTests.swift`),
//! which follows `QuickTaskCard` in the web's `app/(app)/classes/page.tsx`.

use chrono::{Duration, NaiveDate, NaiveTime};
use serde_json::json;

use crate::model::{TaskItem, TaskKind};
use crate::notes::js_trim;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Reminder,
    Assignment,
}

/// What the plus may file; never a reminder, that's the bell's.
pub const TYPES: [TaskKind; 3] = [TaskKind::Assignment, TaskKind::Quiz, TaskKind::Exam];

/// Tomorrow for a reminder, three days out for work.
pub fn starting_day(mode: Mode, today: NaiveDate) -> NaiveDate {
    today + Duration::days(if mode == Mode::Reminder { 1 } else { 3 })
}

/// A reminder needs its words; a blank assignment is named after its class.
pub fn can_save(mode: Mode, title: &str) -> bool {
    mode == Mode::Assignment || !js_trim(title).is_empty()
}

pub fn title(mode: Mode, typed: &str, class_name: &str, kind: TaskKind) -> String {
    let typed = js_trim(typed);
    // Typed words always win.
    if !typed.is_empty() {
        typed.to_owned()
    } else if mode == Mode::Reminder {
        "Reminder".into()
    } else {
        format!("{class_name} {}", kind.as_str())
    }
}

/// The task to file: that class, that day, the daily nudge on.
#[allow(clippy::too_many_arguments)]
pub fn build(
    mode: Mode,
    typed: &str,
    class_id: &str,
    class_name: &str,
    kind: TaskKind,
    day: NaiveDate,
    time: Option<NaiveTime>,
    id: String,
) -> TaskItem {
    let kind = if mode == Mode::Reminder {
        TaskKind::Reminder
    } else {
        kind
    };
    let mut t = TaskItem {
        class_id: class_id.into(),
        due: Some(day),
        due_time: time,
        kind,
        ..TaskItem::new(id, title(mode, typed, class_name, kind))
    };
    t.extra.insert("reminder".into(), json!(true));
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, d).unwrap()
    }

    #[test]
    fn starts_tomorrow_for_a_reminder_and_three_days_out_for_work() {
        assert_eq!(starting_day(Mode::Reminder, day(28)), day(29));
        assert_eq!(starting_day(Mode::Assignment, day(28)), day(31));
    }

    #[test]
    fn a_reminder_needs_words_and_a_blank_assignment_is_named() {
        assert!(!can_save(Mode::Reminder, "  "));
        assert!(can_save(Mode::Reminder, "Bring goggles"));
        assert!(can_save(Mode::Assignment, ""));
        assert_eq!(
            title(Mode::Assignment, " ", "Chemistry", TaskKind::Quiz),
            "Chemistry quiz"
        );
        assert_eq!(
            title(Mode::Assignment, " Lab 3 ", "Chemistry", TaskKind::Quiz),
            "Lab 3"
        );
        assert_eq!(
            title(Mode::Reminder, "", "Chemistry", TaskKind::Reminder),
            "Reminder"
        );
    }

    #[test]
    fn files_for_the_notes_class_with_the_nudge_on() {
        let t = build(
            Mode::Reminder,
            "Goggles",
            "c1",
            "Chem",
            TaskKind::Exam,
            day(29),
            None,
            "id".into(),
        );
        assert_eq!(
            (t.kind, t.class_id.as_str(), t.due),
            (TaskKind::Reminder, "c1", Some(day(29)))
        );
        assert_eq!(t.extra["reminder"], true);
        let t = build(
            Mode::Assignment,
            "",
            "c1",
            "Chem",
            TaskKind::Exam,
            day(31),
            None,
            "id".into(),
        );
        assert_eq!((t.kind, t.title.as_str()), (TaskKind::Exam, "Chem exam"));
    }
}
