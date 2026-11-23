//! The Add/Edit task form.
//!
//! Port of the save path in the web's `app/(app)/tasks/new/page.tsx` and the
//! checklist on `app/(app)/tasks/[id]/page.tsx`. Only a title is required: a
//! task with no class and no date is real work a student has, and lands in
//! the Inbox. Dates go through `makeDeadline`'s rule: a time without a day is
//! dropped, never guessed at.

use chrono::{Days, NaiveDate, NaiveDateTime};

use crate::deadline::{Deadline, is_overdue, short_due};
use crate::estimate::normalize_estimate;
use crate::model::{Extra, Subtask, TaskItem, TaskKind};
use crate::recurrence::{self, Repeat};
use crate::typed::{clock_text, day_text, minutes_of, parse_clock, parse_day, time_of};

/// The due-date shortcuts (`DUE_PRESETS`), days from today. `None` is "No
/// deadline", first because quick capture shouldn't need an invented date.
pub const DUE_PRESETS: [(&str, Option<u64>); 7] = [
    ("No deadline", None),
    ("Today", Some(0)),
    ("Tomorrow", Some(1)),
    ("2 days", Some(2)),
    ("3 days", Some(3)),
    ("1 week", Some(7)),
    ("2 weeks", Some(14)),
];

/// A new task is due in three days unless the student says otherwise.
pub const DEFAULT_DUE_DAYS: u64 = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskDraft {
    pub title: String,
    /// `""` is the Inbox.
    pub class_id: String,
    pub kind: TaskKind,
    /// Typed date; empty means no deadline.
    pub due: String,
    /// Typed time; empty means all day.
    pub due_time: String,
    pub estimate: Option<u16>,
    pub notes: String,
    pub subtasks: Vec<Subtask>,
    /// Weekly or monthly; `None` is "None". Only offered with a due date and
    /// not for reminders ([`recurrence::can_repeat`]).
    pub repeat: Option<Repeat>,
    /// Typed optional end date for the repeat; empty means it runs on.
    pub repeat_until: String,
}

impl TaskDraft {
    pub fn blank(kind: TaskKind, class_id: &str, today: NaiveDate) -> Self {
        Self {
            title: String::new(),
            class_id: class_id.into(),
            kind,
            due: today
                .checked_add_days(Days::new(DEFAULT_DUE_DAYS))
                .map(day_text)
                .unwrap_or_default(),
            due_time: String::new(),
            estimate: None,
            notes: String::new(),
            subtasks: Vec::new(),
            repeat: None,
            repeat_until: String::new(),
        }
    }

    pub fn from_task(t: &TaskItem) -> Self {
        Self {
            title: t.title.clone(),
            class_id: t.class_id.clone(),
            kind: t.kind,
            due: t.due.map(day_text).unwrap_or_default(),
            due_time: t.due_time.map(|t| clock_text(minutes_of(t))).unwrap_or_default(),
            estimate: t.estimate_minutes,
            notes: t.notes.clone().unwrap_or_default(),
            subtasks: t.subtasks.clone(),
            repeat: recurrence::repeat_of(t),
            repeat_until: recurrence::repeat_until_of(t).map(day_text).unwrap_or_default(),
        }
    }

    /// Pick a shortcut. "No deadline" clears the time too.
    pub fn choose_preset(&mut self, index: usize, today: NaiveDate) {
        let Some((_, days)) = DUE_PRESETS.get(index) else {
            return;
        };
        match days {
            None => {
                self.due.clear();
                self.due_time.clear();
            }
            Some(n) => {
                if let Some(d) = today.checked_add_days(Days::new(*n)) {
                    self.due = day_text(d);
                }
            }
        }
    }

    /// Which shortcut the typed date matches, to light it up.
    pub fn preset_selected(&self, today: NaiveDate) -> Option<usize> {
        if self.due.trim().is_empty() {
            return Some(0);
        }
        let due = parse_day(&self.due, today)?;
        DUE_PRESETS
            .iter()
            .position(|(_, days)| days.and_then(|n| today.checked_add_days(Days::new(n))) == Some(due))
    }

    /// Tap a preset estimate; tapping the chosen one again clears it.
    pub fn toggle_estimate(&mut self, mins: u16) {
        self.estimate = if self.estimate == Some(mins) {
            None
        } else {
            normalize_estimate(f64::from(mins))
        };
    }

    /// Add a checklist line. Blank lines are ignored, as on the web.
    pub fn add_subtask(&mut self, id: impl Into<String>, title: &str) -> bool {
        let title = title.trim();
        if title.is_empty() {
            return false;
        }
        self.subtasks.push(Subtask {
            id: id.into(),
            title: title.into(),
            done: false,
        });
        true
    }

    pub fn toggle_subtask(&mut self, index: usize) {
        if let Some(s) = self.subtasks.get_mut(index) {
            s.done = !s.done;
        }
    }

    pub fn remove_subtask(&mut self, index: usize) {
        if index < self.subtasks.len() {
            self.subtasks.remove(index);
        }
    }
}

/// The title placeholder, by kind.
pub fn title_hint(kind: TaskKind) -> &'static str {
    match kind {
        TaskKind::Exam => "e.g. Midterm, Chapters 1–6",
        TaskKind::Reminder => "e.g. Bring safety goggles",
        _ => "e.g. Reading response: Rawls, Ch. 3",
    }
}

/// Save the form: the task to write, or the first thing to fix. `existing`
/// keeps what the form doesn't show (done, deleted, the web's extra fields).
pub fn build(
    draft: &TaskDraft,
    existing: Option<&TaskItem>,
    new_id: &str,
    today: NaiveDate,
) -> Result<TaskItem, String> {
    let title = draft.title.trim();
    if title.is_empty() {
        return Err("Give it a title.".into());
    }
    let due = match draft.due.trim() {
        "" => None,
        typed => {
            Some(parse_day(typed, today).ok_or("Enter the due date like 2026-11-20, or pick a shortcut.")?)
        }
    };
    // `makeDeadline`: a time only means something with a day.
    let due_time = match (due, draft.due_time.trim()) {
        (None, _) | (_, "") => None,
        (Some(_), typed) => Some(
            parse_clock(typed)
                .and_then(time_of)
                .ok_or("Enter the time like 23:30 or 11:30 pm, or leave it empty for all day.")?,
        ),
    };

    // Read only when the task repeats: a stale end date under "None" is
    // ignored, as the web hides that field and drops its value on save.
    let repeat_until = match (draft.repeat, draft.repeat_until.trim()) {
        (None, _) | (_, "") => None,
        (Some(_), typed) => {
            Some(parse_day(typed, today).ok_or("Enter the repeat end like 2026-12-11, or leave it empty.")?)
        }
    };

    let mut t = existing.cloned().unwrap_or_else(|| {
        let mut t = TaskItem::new(new_id, title);
        // The web's required `reminder` flag, on by default for new work.
        t.extra = Extra::from([("reminder".to_string(), serde_json::Value::Bool(true))]);
        t
    });
    t.title = title.into();
    t.class_id = draft.class_id.clone();
    t.kind = draft.kind;
    t.due = due;
    t.due_time = due_time;
    // A reminder is a nudge, not work: it has no effort.
    t.estimate_minutes = if draft.kind == TaskKind::Reminder {
        None
    } else {
        draft.estimate.and_then(|m| normalize_estimate(f64::from(m)))
    };
    t.notes = Some(draft.notes.trim().to_string()).filter(|n| !n.is_empty());
    t.subtasks = draft.subtasks.clone();
    // Applied after kind and due, which decide whether it may repeat at all.
    recurrence::set_repeat(&mut t, draft.repeat, repeat_until);
    Ok(t)
}

/// The typed deadline read back in words ("Due Fri, Nov 27 · 5:00 PM"), so a
/// slip shows before it's saved (iOS's form footer). Half-typed says nothing.
pub fn due_words(due: &str, due_time: &str, now: NaiveDateTime) -> String {
    let Some(date) = parse_day(due, now.date()) else {
        return String::new();
    };
    let typed = due_time.trim();
    let time = parse_clock(typed).and_then(time_of);
    if !typed.is_empty() && time.is_none() {
        return String::new();
    }
    let d = Deadline {
        date: Some(date),
        time,
    };
    let past = if is_overdue(d, now) { ", already past" } else { "" };
    format!("Due {}{past}", short_due(d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::parse_time;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 19).unwrap()
    }

    #[test]
    fn a_new_task_is_due_in_three_days_in_the_inbox() {
        let d = TaskDraft::blank(TaskKind::Assignment, "", today());
        assert_eq!(d.due, "2026-11-22");
        assert_eq!(d.preset_selected(today()), Some(4));
        assert_eq!(d.class_id, "");
    }

    #[test]
    fn only_a_title_is_required() {
        let mut d = TaskDraft::blank(TaskKind::Assignment, "", today());
        assert_eq!(build(&d, None, "x", today()).unwrap_err(), "Give it a title.");
        d.title = "  Essay  ".into();
        d.choose_preset(0, today());
        let t = build(&d, None, "x", today()).unwrap();
        assert_eq!(t.title, "Essay");
        assert_eq!((t.due, t.due_time), (None, None));
        assert_eq!(t.extra["reminder"], true);
    }

    #[test]
    fn a_time_needs_a_day_and_typed_text_must_read() {
        let mut d = TaskDraft::blank(TaskKind::Exam, "bio", today());
        d.title = "Midterm".into();
        d.due = "tomorrow".into();
        d.due_time = "11:30 pm".into();
        let t = build(&d, None, "x", today()).unwrap();
        assert_eq!(t.due.map(day_text).as_deref(), Some("2026-11-20"));
        assert_eq!(t.due_time, parse_time("23:30"));

        d.due_time = "late".into();
        assert!(
            build(&d, None, "x", today())
                .unwrap_err()
                .starts_with("Enter the time")
        );
        d.due = "soon".into();
        assert!(
            build(&d, None, "x", today())
                .unwrap_err()
                .starts_with("Enter the due date")
        );
        // No day: the stray time is dropped, not an error.
        d.due.clear();
        assert_eq!(build(&d, None, "x", today()).unwrap().due_time, None);
    }

    #[test]
    fn reminders_have_no_estimate() {
        let mut d = TaskDraft::blank(TaskKind::Reminder, "", today());
        d.title = "Bring goggles".into();
        d.toggle_estimate(30);
        assert_eq!(build(&d, None, "x", today()).unwrap().estimate_minutes, None);
        d.kind = TaskKind::Assignment;
        assert_eq!(build(&d, None, "x", today()).unwrap().estimate_minutes, Some(30));
        d.toggle_estimate(30);
        assert_eq!(d.estimate, None, "tapping the chosen estimate clears it");
    }

    #[test]
    fn checklist_and_edit_round_trip() {
        let mut d = TaskDraft::blank(TaskKind::Assignment, "", today());
        d.title = "Lab report".into();
        d.notes = "  Figures 2-4 ".into();
        assert!(!d.add_subtask("s0", "   "));
        assert!(d.add_subtask("s1", " Draft "));
        assert!(d.add_subtask("s2", "Proofread"));
        d.toggle_subtask(0);
        d.remove_subtask(1);
        let mut t = build(&d, None, "t1", today()).unwrap();
        assert_eq!(t.notes.as_deref(), Some("Figures 2-4"));
        assert_eq!(t.subtasks.len(), 1);
        assert!(t.subtasks[0].done);

        t.done = true;
        t.extra.insert("repeat".into(), serde_json::json!("weekly"));
        let again = TaskDraft::from_task(&t);
        let saved = build(&again, Some(&t), "ignored", today()).unwrap();
        assert_eq!(saved, t, "an untouched edit changes nothing");
    }

    #[test]
    fn repeat_saves_with_the_web_form_rules() {
        let mut d = TaskDraft::blank(TaskKind::Assignment, "", today());
        d.title = "Problem set".into();
        d.repeat = Some(Repeat::Weekly);
        d.repeat_until = "2026-12-11".into();
        let t = build(&d, None, "t1", today()).unwrap();
        assert_eq!(recurrence::repeat_of(&t), Some(Repeat::Weekly));
        assert_eq!(t.extra["repeatUntil"], "2026-12-11");
        assert_eq!(TaskDraft::from_task(&t).repeat_until, "2026-12-11");

        // An end before the due day (Nov 22) is dropped, not an error.
        d.repeat_until = "2026-11-20".into();
        assert!(
            !build(&d, None, "t1", today())
                .unwrap()
                .extra
                .contains_key("repeatUntil")
        );
        // Unreadable text is an error only while it repeats.
        d.repeat_until = "someday".into();
        assert!(build(&d, None, "t1", today()).is_err());
        d.repeat = None;
        let plain = build(&d, Some(&t), "x", today()).unwrap();
        assert!(!plain.extra.contains_key("repeat") && !plain.extra.contains_key("repeatUntil"));

        // Clearing the due date, or making it a reminder, ends the repeat.
        d.repeat = Some(Repeat::Monthly);
        d.repeat_until.clear();
        d.due.clear();
        assert_eq!(
            recurrence::repeat_of(&build(&d, None, "x", today()).unwrap()),
            None
        );
    }

    #[test]
    fn a_typed_deadline_is_read_back_in_words() {
        let now = NaiveDateTime::parse_from_str("2026-11-22 15:00", "%Y-%m-%d %H:%M").unwrap();
        assert_eq!(due_words("2026-11-27", "17:00", now), "Due Fri, Nov 27 · 5:00 PM");
        assert_eq!(due_words("tomorrow", "", now), "Due Mon, Nov 23");
        assert_eq!(due_words("2026-11-20", "", now), "Due Fri, Nov 20, already past");
        assert_eq!(due_words("", "17:00", now), "");
        assert_eq!(due_words("2026-11-", "", now), "", "half-typed");
        assert_eq!(due_words("2026-11-27", "5:", now), "", "half-typed time");
    }
}
