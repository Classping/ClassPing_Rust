//! "How did it go?": asking for the grade five days after finishing work.
//!
//! Port of iOS `Logic/AcademicFollowUp.swift` (tests from
//! `AcademicFollowUpTests.swift`); the web has no such check-in. The
//! completion time is the clock, so the rule survives a relaunch and needs no
//! timer. Days are calendar days: the app passes `to_local`, which turns an
//! instant into this computer's wall clock.

use std::collections::BTreeSet;

use chrono::{Duration, NaiveDateTime, Timelike};

use crate::device_fields::{COMPLETED_AT, FOLLOW_UP_SKIPPED_AT, instant_ms};
use crate::model::{GradeItem, GradeKind, Profile, TaskItem, TaskKind};
use crate::reminders::{Reminder, ReminderKind, may_fire, profile_quiet_hours};

/// How long instructors are given before ClassPing asks for the result.
pub const DELAY_DAYS: i64 = 5;
/// How long the check-in stays open. After that the result is stale, and the
/// first run on an old planner doesn't flood Today with finished work.
pub const WINDOW_DAYS: i64 = 14;
/// How late the one notification may still ring; the Today card asks anyway.
const GRACE_HOURS: i64 = 24;

/// When the check-in for this task starts, ignoring the clock: done, a graded
/// kind, not skipped, and no live grade linked yet. `None` never asks.
pub fn starts_at(
    task: &TaskItem,
    grades: &[GradeItem],
    to_local: &dyn Fn(i64) -> NaiveDateTime,
) -> Option<NaiveDateTime> {
    if !task.done
        || !task.is_live()
        || task.kind == TaskKind::Reminder
        || instant_ms(task, FOLLOW_UP_SKIPPED_AT).is_some()
        || grades
            .iter()
            .any(|g| g.is_live() && g.task_id.as_deref() == Some(task.id.as_str()))
    {
        return None;
    }
    Some(to_local(instant_ms(task, COMPLETED_AT)?) + Duration::days(DELAY_DAYS))
}

/// Is the check-in open right now?
pub fn is_open(
    task: &TaskItem,
    grades: &[GradeItem],
    now: NaiveDateTime,
    to_local: &dyn Fn(i64) -> NaiveDateTime,
) -> bool {
    starts_at(task, grades, to_local).is_some_and(|at| at <= now && now < at + Duration::days(WINDOW_DAYS))
}

/// The one task Today asks about: the longest finished.
pub fn next_to_ask<'a>(
    tasks: &'a [TaskItem],
    grades: &[GradeItem],
    now: NaiveDateTime,
    to_local: &dyn Fn(i64) -> NaiveDateTime,
) -> Option<&'a TaskItem> {
    tasks
        .iter()
        .filter(|t| is_open(t, grades, now, to_local))
        .min_by_key(|t| instant_ms(t, COMPLETED_AT).unwrap_or(i64::MAX))
}

/// The dedupe key, starting `task:<id>` so it lives as long as the task does.
pub fn key(task_id: &str) -> String {
    format!("task:{task_id}:grade")
}

/// The notifications due now: once per task, on the day its check-in starts,
/// held by quiet hours and dropped when more than a day late.
pub fn due(
    tasks: &[TaskItem],
    grades: &[GradeItem],
    profile: &Profile,
    now: NaiveDateTime,
    fired: &BTreeSet<String>,
    to_local: &dyn Fn(i64) -> NaiveDateTime,
) -> Vec<Reminder> {
    let mins = (now.hour() * 60 + now.minute()) as u16;
    if !may_fire(ReminderKind::GradeFollowUp, mins, profile_quiet_hours(profile)) {
        return Vec::new();
    }
    tasks
        .iter()
        .filter_map(|t| {
            let at = starts_at(t, grades, to_local)?;
            let key = key(&t.id);
            let on_time = at <= now && now <= at + Duration::hours(GRACE_HOURS);
            (on_time && !fired.contains(&key)).then(|| Reminder {
                kind: ReminderKind::GradeFollowUp,
                key,
                title: "How did it go?".into(),
                body: format!("Add your grade for {}.", t.title),
                join_url: None,
            })
        })
        .collect()
}

/// The grade form's kind for a task's kind (iOS `GradeFormView`).
pub fn grade_kind(kind: TaskKind) -> Option<GradeKind> {
    match kind {
        TaskKind::Assignment => Some(GradeKind::Assignment),
        TaskKind::Quiz => Some(GradeKind::Quiz),
        TaskKind::Exam => Some(GradeKind::Exam),
        TaskKind::Reminder => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_fields::{set_done, skip_follow_up};
    use crate::reminders::keep_fired_key;
    use chrono::{DateTime, NaiveDate};

    const DONE_MS: i64 = 1_793_188_800_000;

    fn utc(ms: i64) -> NaiveDateTime {
        DateTime::from_timestamp_millis(ms).unwrap().naive_utc()
    }

    fn done_task(kind: TaskKind) -> TaskItem {
        let mut t = TaskItem {
            kind,
            ..TaskItem::new("t1", "Problem set")
        };
        set_done(&mut t, true, DONE_MS);
        t
    }

    fn after(days: i64, seconds: i64) -> NaiveDateTime {
        utc(DONE_MS) + Duration::days(days) + Duration::seconds(seconds)
    }

    #[test]
    fn begins_five_calendar_days_after_completion() {
        let t = done_task(TaskKind::Assignment);
        assert!(!is_open(&t, &[], after(5, -1), &utc));
        assert!(is_open(&t, &[], after(5, 0), &utc));
    }

    #[test]
    fn a_linked_grade_stops_it_until_deleted() {
        let t = done_task(TaskKind::Exam);
        let mut g = GradeItem::new("g", "c", "Final");
        g.task_id = Some("t1".into());
        assert!(!is_open(&t, std::slice::from_ref(&g), after(6, 0), &utc));
        g.deleted_at = Some(1);
        assert!(is_open(&t, &[g], after(6, 0), &utc));
    }

    #[test]
    fn reminders_open_work_and_unstamped_work_never_ask() {
        assert!(!is_open(&done_task(TaskKind::Reminder), &[], after(6, 0), &utc));
        let mut open = done_task(TaskKind::Assignment);
        set_done(&mut open, false, DONE_MS);
        assert!(!is_open(&open, &[], after(6, 0), &utc));
        // Ticked off on another client: no completion time, so no question.
        let mut unstamped = TaskItem::new("t", "x");
        unstamped.done = true;
        assert!(!is_open(&unstamped, &[], after(6, 0), &utc));
    }

    #[test]
    fn skipping_or_the_window_closing_stops_it() {
        let mut t = done_task(TaskKind::Assignment);
        let last = DELAY_DAYS + WINDOW_DAYS;
        assert!(is_open(&t, &[], after(last, -1), &utc));
        assert!(!is_open(&t, &[], after(last, 0), &utc));
        skip_follow_up(&mut t, DONE_MS + 1000);
        assert!(!is_open(&t, &[], after(7, 0), &utc));
    }

    #[test]
    fn today_asks_about_the_longest_finished() {
        let newer = done_task(TaskKind::Assignment);
        let mut older = done_task(TaskKind::Quiz);
        older.id = "t2".into();
        set_done(&mut older, true, DONE_MS - 86_400_000);
        let list = [newer, older];
        assert_eq!(next_to_ask(&list, &[], after(6, 0), &utc).unwrap().id, "t2");
        assert!(next_to_ask(&list, &[], after(1, 0), &utc).is_none());
    }

    #[test]
    fn the_notification_rings_once_and_not_late() {
        let t = [done_task(TaskKind::Assignment)];
        let p = Profile::default();
        let none = BTreeSet::new();
        assert!(due(&t, &[], &p, after(5, -1), &none, &utc).is_empty());
        let rang = due(&t, &[], &p, after(5, 0), &none, &utc);
        assert_eq!(rang.len(), 1);
        assert_eq!(rang[0].title, "How did it go?");
        let fired = BTreeSet::from([key("t1")]);
        assert!(due(&t, &[], &p, after(5, 60), &fired, &utc).is_empty());
        assert!(due(&t, &[], &p, after(8, 0), &none, &utc).is_empty());
    }

    #[test]
    fn quiet_hours_hold_it_and_its_key_lives_with_the_task() {
        let t = [done_task(TaskKind::Assignment)];
        let p = crate::reminders::with_quiet_hours(
            &Profile::default(),
            Some(crate::reminders::QuietHours { start: 0, end: 1439 }),
        );
        assert!(due(&t, &[], &p, after(5, 0), &BTreeSet::new(), &utc).is_empty());
        let day = NaiveDate::from_ymd_opt(2026, 11, 14).unwrap();
        assert!(keep_fired_key(
            &key("t1"),
            day,
            &BTreeSet::from(["t1".to_string()])
        ));
        assert!(!keep_fired_key(&key("t1"), day, &BTreeSet::new()));
    }

    #[test]
    fn the_grade_form_gets_the_matching_kind() {
        assert_eq!(grade_kind(TaskKind::Quiz), Some(GradeKind::Quiz));
        assert_eq!(grade_kind(TaskKind::Reminder), None);
    }
}
