//! Recurring tasks.
//!
//! Web contract: `lib/planning.ts` (`nextRepeatDate`), `lib/store.tsx`
//! (`toggleTask` / `setTaskDone`, the task normaliser) and the repeat fields
//! of `app/(app)/tasks/new/page.tsx`. Tests ported from `lib/planning.test.ts`.
//!
//! The three web fields (`repeat`, `repeatUntil`, `recurrenceParentId`) live
//! in [`TaskItem::extra`] under their web names. That is where backups and
//! the database already keep them, so no migration is needed and a backup
//! round trip stays byte-for-byte the web's. These functions are the typed
//! door onto them.

use chrono::{Datelike, NaiveDate};
use serde_json::Value;

use crate::deadline::parse_date;
use crate::model::{TaskItem, TaskKind};

const REPEAT: &str = "repeat";
const REPEAT_UNTIL: &str = "repeatUntil";
const PARENT: &str = "recurrenceParentId";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Weekly,
    Monthly,
}

impl Repeat {
    /// The web's spelling. Anything else is "doesn't repeat", as the web's
    /// normaliser treats it.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "weekly" => Some(Self::Weekly),
            "monthly" => Some(Self::Monthly),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }
}

/// The task's repeat, read as defensively as the web's normaliser.
pub fn repeat_of(task: &TaskItem) -> Option<Repeat> {
    task.extra
        .get(REPEAT)
        .and_then(Value::as_str)
        .and_then(Repeat::parse)
}

/// The inclusive last day a repeat may land on. An unreadable date is none.
pub fn repeat_until_of(task: &TaskItem) -> Option<NaiveDate> {
    task.extra
        .get(REPEAT_UNTIL)
        .and_then(Value::as_str)
        .and_then(parse_date)
}

/// The task this one was spawned from, if any.
pub fn parent_of(task: &TaskItem) -> Option<&str> {
    task.extra.get(PARENT).and_then(Value::as_str)
}

/// Whether the editor offers Repeat at all: only for dated work that isn't a
/// reminder (the web hides the control otherwise).
pub fn can_repeat(kind: TaskKind, due: Option<NaiveDate>) -> bool {
    due.is_some() && kind != TaskKind::Reminder
}

/// Write the editor's choice, applying the web form's rules on save: no
/// repeat for undated work or reminders, and an end date only when the task
/// repeats and the end is on or after the due day. Cleared fields are removed,
/// not nulled, as the web leaves them `undefined`.
pub fn set_repeat(task: &mut TaskItem, repeat: Option<Repeat>, until: Option<NaiveDate>) {
    let repeat = repeat.filter(|_| can_repeat(task.kind, task.due));
    let until = repeat.and(until).filter(|u| task.due.is_some_and(|d| *u >= d));
    match repeat {
        Some(r) => task.extra.insert(REPEAT.into(), Value::from(r.as_str())),
        None => task.extra.remove(REPEAT),
    };
    match until {
        Some(u) => task.extra.insert(REPEAT_UNTIL.into(), Value::from(u.to_string())),
        None => task.extra.remove(REPEAT_UNTIL),
    };
}

/// `nextRepeatDate`: a week on, or the same day next month clamped to the
/// month's last day (Jan 31 → Feb 28/29, never a spill into March).
pub fn next_repeat_date(date: NaiveDate, repeat: Repeat) -> Option<NaiveDate> {
    match repeat {
        Repeat::Weekly => date.checked_add_days(chrono::Days::new(7)),
        Repeat::Monthly => {
            let (year, month) = if date.month() == 12 {
                (date.year() + 1, 1)
            } else {
                (date.year(), date.month() + 1)
            };
            let day = date.day().min(days_in_month(year, month)?);
            NaiveDate::from_ymd_opt(year, month, day)
        }
    }
}

/// The next due date, or `None` once it would pass the inclusive end date.
pub fn next_due(current: NaiveDate, repeat: Repeat, repeat_until: Option<NaiveDate>) -> Option<NaiveDate> {
    let next = next_repeat_date(current, repeat)?;
    repeat_until.is_none_or(|end| next <= end).then_some(next)
}

fn days_in_month(year: i32, month: u32) -> Option<u32> {
    let first = NaiveDate::from_ymd_opt(year, month, 1)?;
    let next_first = first.checked_add_months(chrono::Months::new(1))?;
    Some(next_first.pred_opt()?.day())
}

/// What ticking `task` done spawns, the web's `toggleTask` with `done: true`:
/// a fresh copy due on the next repeat, unticked, subtasks unticked, linked
/// back by `recurrenceParentId`. Everything else carries over (time, class,
/// estimate, notes, the repeat itself).
///
/// `None` when the task doesn't repeat, is undated, its run has ended, or a
/// live copy already exists. That last check is what stops a tick, Undo, tick
/// sequence (or two ticks racing) from spawning twice; a deleted copy doesn't
/// count, so restoring the chain after deleting the next one still works.
///
/// `tasks` is every task the planner holds, `new_id` the id to give the copy
/// (the caller owns id generation, keeping this pure).
pub fn next_occurrence(task: &TaskItem, tasks: &[TaskItem], new_id: String) -> Option<TaskItem> {
    let repeat = repeat_of(task)?;
    let due = task.due?;
    let spawned = tasks
        .iter()
        .any(|t| t.is_live() && parent_of(t) == Some(task.id.as_str()));
    if spawned {
        return None;
    }
    let next = next_due(due, repeat, repeat_until_of(task))?;
    let mut copy = task.clone();
    copy.id = new_id;
    copy.due = Some(next);
    copy.done = false;
    copy.deleted_at = None;
    for s in &mut copy.subtasks {
        s.done = false;
    }
    crate::device_fields::reset_for_next_occurrence(&mut copy);
    copy.extra.insert(PARENT.into(), Value::from(task.id.clone()));
    Some(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Subtask;

    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    fn repeating(id: &str, due: &str, repeat: Repeat) -> TaskItem {
        let mut t = TaskItem::new(id, "Essay");
        t.due = Some(d(due));
        set_repeat(&mut t, Some(repeat), None);
        t
    }

    // ── lib/planning.test.ts: "advances weekly and clamps monthly repeats" ──

    #[test]
    fn advances_weekly_and_clamps_monthly_repeats() {
        assert_eq!(
            next_repeat_date(d("2026-09-08"), Repeat::Weekly),
            Some(d("2026-09-15"))
        );
        assert_eq!(
            next_repeat_date(d("2027-01-31"), Repeat::Monthly),
            Some(d("2027-02-28"))
        );
        assert_eq!(
            next_repeat_date(d("2028-01-31"), Repeat::Monthly),
            Some(d("2028-02-29"))
        );
    }

    #[test]
    fn monthly_crosses_the_year_and_keeps_short_days() {
        assert_eq!(
            next_repeat_date(d("2026-12-15"), Repeat::Monthly),
            Some(d("2027-01-15"))
        );
        assert_eq!(
            next_repeat_date(d("2026-03-31"), Repeat::Monthly),
            Some(d("2026-04-30"))
        );
        assert_eq!(
            next_repeat_date(d("2026-12-31"), Repeat::Weekly),
            Some(d("2027-01-07"))
        );
    }

    #[test]
    fn repeat_until_is_inclusive() {
        let start = d("2026-01-31");
        assert_eq!(next_due(start, Repeat::Monthly, None), Some(d("2026-02-28")));
        assert_eq!(
            next_due(start, Repeat::Monthly, Some(d("2026-02-28"))),
            Some(d("2026-02-28"))
        );
        assert_eq!(next_due(start, Repeat::Monthly, Some(d("2026-02-27"))), None);
    }

    // ── store.tsx toggleTask: the spawn ──

    #[test]
    fn spawns_an_unticked_copy_linked_to_its_parent() {
        let mut t = repeating("t1", "2026-09-08", Repeat::Weekly);
        t.done = true;
        t.notes = Some("pp. 4–9".into());
        t.subtasks = vec![Subtask {
            id: "s".into(),
            title: "draft".into(),
            done: true,
        }];
        let next = next_occurrence(&t, std::slice::from_ref(&t), "t2".into()).unwrap();
        assert_eq!(next.id, "t2");
        assert_eq!(next.due, Some(d("2026-09-15")));
        assert!(!next.done);
        assert!(!next.subtasks[0].done);
        assert_eq!(next.notes.as_deref(), Some("pp. 4–9"));
        assert_eq!(parent_of(&next), Some("t1"));
        // The repeat travels, so ticking the copy carries the chain on.
        assert_eq!(repeat_of(&next), Some(Repeat::Weekly));
    }

    #[test]
    fn never_spawns_twice_from_one_parent() {
        let t = repeating("t1", "2026-09-08", Repeat::Weekly);
        let child = next_occurrence(&t, std::slice::from_ref(&t), "t2".into()).unwrap();
        assert_eq!(
            next_occurrence(&t, &[t.clone(), child.clone()], "t3".into()),
            None
        );
        // A deleted copy no longer counts.
        let mut gone = child;
        gone.deleted_at = Some(1);
        assert!(next_occurrence(&t, &[t.clone(), gone], "t3".into()).is_some());
    }

    #[test]
    fn no_spawn_without_a_repeat_a_due_date_or_room_before_the_end() {
        let plain = TaskItem::new("p", "Read");
        assert_eq!(next_occurrence(&plain, &[], "x".into()), None);

        let mut undated = repeating("u", "2026-09-08", Repeat::Weekly);
        undated.due = None;
        assert_eq!(next_occurrence(&undated, &[], "x".into()), None);

        let mut ending = repeating("e", "2026-09-08", Repeat::Weekly);
        set_repeat(&mut ending, Some(Repeat::Weekly), Some(d("2026-09-14")));
        assert_eq!(next_occurrence(&ending, &[], "x".into()), None);
    }

    #[test]
    fn reads_web_fields_defensively() {
        let mut t = TaskItem::new("t", "x");
        t.extra.insert(REPEAT.into(), Value::from("daily"));
        t.extra.insert(REPEAT_UNTIL.into(), Value::from("soon"));
        t.extra.insert(PARENT.into(), Value::from(3));
        assert_eq!(repeat_of(&t), None);
        assert_eq!(repeat_until_of(&t), None);
        assert_eq!(parent_of(&t), None);
    }

    // ── the task form's save rules ──

    #[test]
    fn set_repeat_follows_the_form_rules() {
        let mut t = repeating("t", "2026-09-08", Repeat::Monthly);
        // An end before the due day is dropped; on or after is kept.
        set_repeat(&mut t, Some(Repeat::Monthly), Some(d("2026-09-07")));
        assert_eq!(repeat_until_of(&t), None);
        set_repeat(&mut t, Some(Repeat::Monthly), Some(d("2026-09-08")));
        assert_eq!(repeat_until_of(&t), Some(d("2026-09-08")));
        // Turning repeat off removes both keys, so nothing stale is exported.
        set_repeat(&mut t, None, Some(d("2026-12-01")));
        assert!(!t.extra.contains_key(REPEAT) && !t.extra.contains_key(REPEAT_UNTIL));
        // Reminders and undated work can't repeat.
        t.kind = TaskKind::Reminder;
        set_repeat(&mut t, Some(Repeat::Weekly), None);
        assert_eq!(repeat_of(&t), None);
        t.kind = TaskKind::Assignment;
        t.due = None;
        set_repeat(&mut t, Some(Repeat::Weekly), None);
        assert_eq!(repeat_of(&t), None);
    }
}
