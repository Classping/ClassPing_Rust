//! The task detail's reminder card: what it says and what each tap changes.
//!
//! Port of the web's `TaskReminderCard` (`components/TaskReminders.tsx`) and
//! iOS `TaskReminderCard.swift` with `Store+Planning.swift`. The rules about
//! *when* something rings are in `reminders.rs`; this edits one task.

use chrono::{Duration, NaiveDateTime, Timelike};
use serde_json::{Value, json};

use crate::deadline::{format_minutes, month_short};
use crate::model::TaskItem;
use crate::reminders::{
    LEAD_CHOICES, SnoozePreset, effective_leads, is_snoozed, lead_label, normalize_leads, snooze_until,
};

/// Is the daily nudge on?
pub fn reminder_on(task: &TaskItem) -> bool {
    task.extra
        .get("reminder")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Turn the daily nudge on or off. Off also ends any snooze, so switching it
/// back on starts fresh.
pub fn set_reminder(task: &mut TaskItem, on: bool) {
    task.extra.insert("reminder".into(), json!(on));
    if !on {
        task.extra.remove("snoozedUntil");
    }
}

/// Add or remove one early warning. It starts from the warnings in force, so
/// the first tap on an exam edits its default ladder. Removing the last one
/// leaves "not chosen", which gives an exam its ladder back, as on the web.
pub fn toggle_lead(task: &mut TaskItem, minutes: u32) {
    let mut next = effective_leads(task);
    match next.iter().position(|m| *m == minutes) {
        Some(i) => {
            next.remove(i);
        }
        None => next.push(minutes),
    }
    next.sort_unstable_by(|a, b| b.cmp(a));
    if next.is_empty() {
        task.extra.remove("remindLeads");
    } else {
        task.extra.insert("remindLeads".into(), json!(next));
    }
}

/// Put a task down until the preset's moment. `to_ms` turns a local wall
/// clock into an instant, because the snooze is stored and synced as one.
pub fn snooze(
    task: &mut TaskItem,
    preset: SnoozePreset,
    now: NaiveDateTime,
    to_ms: &dyn Fn(NaiveDateTime) -> i64,
) {
    task.extra
        .insert("snoozedUntil".into(), json!(to_ms(snooze_until(preset, now))));
}

/// End a snooze early.
pub fn wake(task: &mut TaskItem) {
    task.extra.remove("snoozedUntil");
}

/// "8:00 AM", "tomorrow 8:00 AM" or "Sep 12 6:00 PM": enough to trust it.
pub fn snooze_label(until: NaiveDateTime, now: NaiveDateTime) -> String {
    let time = format_minutes(until.hour() * 60 + until.minute());
    if until.date() == now.date() {
        time
    } else if until.date() == now.date() + Duration::days(1) {
        format!("tomorrow {time}")
    } else {
        format!(
            "{} {} {time}",
            month_short(until.date()),
            chrono::Datelike::day(&until.date())
        )
    }
}

/// The card, as words and switches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReminderCard {
    pub on: bool,
    /// "A nudge each day from 24 hours out…"
    pub hint: String,
    /// The warnings and snooze choices only matter for a dated task that's on.
    pub show_controls: bool,
    /// (minutes, label, chosen), in the web's order.
    pub leads: Vec<(u32, &'static str, bool)>,
    pub lead_caption: String,
    /// "Snoozed until tomorrow 8:00 AM", or nothing when awake.
    pub snoozed: Option<String>,
}

pub fn card(
    task: &TaskItem,
    now: NaiveDateTime,
    now_ms: i64,
    to_local: &dyn Fn(i64) -> NaiveDateTime,
) -> ReminderCard {
    let on = reminder_on(task);
    let leads = effective_leads(task);
    let chosen = normalize_leads(task.extra.get("remindLeads")).is_some();
    let names = leads
        .iter()
        .map(|m| lead_label(*m))
        .collect::<Vec<_>>()
        .join(", ");
    ReminderCard {
        on,
        hint: if task.due.is_none() {
            "Give this a deadline and we can nudge you about it."
        } else if on {
            "A nudge each day from 24 hours out, until it's ticked off."
        } else {
            "No nudges for this one."
        }
        .into(),
        show_controls: on && task.due.is_some(),
        leads: LEAD_CHOICES
            .iter()
            .map(|(m, label)| (*m, *label, leads.contains(m)))
            .collect(),
        lead_caption: if leads.is_empty() {
            "Just the daily nudge.".into()
        } else if chosen {
            format!("One heads-up at {names} before.")
        } else {
            format!("Exams get {names} by default, tap to change.")
        },
        snoozed: is_snoozed(task, now_ms).then(|| {
            let until = task
                .extra
                .get("snoozedUntil")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            format!("Snoozed until {}", snooze_label(to_local(until as i64), now))
        }),
    }
}

/// The details row's one line. It names a snooze first: someone asking "why
/// did this go quiet?" is looking right here.
pub fn summary(task: &TaskItem, now_ms: i64) -> String {
    if !reminder_on(task) {
        "Off".into()
    } else if is_snoozed(task, now_ms) {
        "Snoozed".into()
    } else if task.due.is_none() {
        "On once it has a deadline".into()
    } else if let Some(first) = effective_leads(task).first() {
        format!("Nudging, from {} before", lead_label(*first))
    } else {
        "Nudging until it's done".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::parse_date;
    use crate::model::TaskKind;
    use chrono::{DateTime, NaiveDate};

    fn at(d: u32, h: u32, m: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(2026, 9, d)
            .unwrap()
            .and_hms_opt(h, m, 0)
            .unwrap()
    }
    fn ms(t: NaiveDateTime) -> i64 {
        t.and_utc().timestamp_millis()
    }
    fn local(ms: i64) -> NaiveDateTime {
        DateTime::from_timestamp_millis(ms).unwrap().naive_utc()
    }
    fn dated(kind: TaskKind) -> TaskItem {
        let mut t = TaskItem {
            kind,
            due: parse_date("2026-09-20"),
            ..TaskItem::new("t", "Essay")
        };
        set_reminder(&mut t, true);
        t
    }

    #[test]
    fn switching_off_ends_a_snooze() {
        let mut t = dated(TaskKind::Assignment);
        snooze(&mut t, SnoozePreset::Tomorrow, at(1, 10, 0), &ms);
        let c = card(&t, at(1, 10, 0), ms(at(1, 10, 0)), &local);
        assert_eq!(c.snoozed.as_deref(), Some("Snoozed until tomorrow 8:00 AM"));
        assert_eq!(summary(&t, ms(at(1, 10, 0))), "Snoozed");
        set_reminder(&mut t, false);
        set_reminder(&mut t, true);
        assert!(card(&t, at(1, 10, 0), ms(at(1, 10, 0)), &local).snoozed.is_none());
    }

    #[test]
    fn a_snooze_runs_out_by_itself_and_can_be_woken() {
        let mut t = dated(TaskKind::Assignment);
        snooze(&mut t, SnoozePreset::OneHour, at(1, 10, 0), &ms);
        assert!(card(&t, at(1, 11, 1), ms(at(1, 11, 1)), &local).snoozed.is_none());
        wake(&mut t);
        assert!(!t.extra.contains_key("snoozedUntil"));
    }

    #[test]
    fn the_first_tap_on_an_exam_edits_its_default_ladder() {
        let mut t = dated(TaskKind::Exam);
        let c = card(&t, at(1, 10, 0), 0, &local);
        assert_eq!(
            c.lead_caption,
            "Exams get 1 week, 3 days, 2 days by default, tap to change."
        );
        assert!(c.leads.iter().all(|(_, _, on)| *on));
        toggle_lead(&mut t, 4_320);
        assert_eq!(t.extra["remindLeads"], json!([10_080, 2_880]));
        assert_eq!(
            card(&t, at(1, 10, 0), 0, &local).lead_caption,
            "One heads-up at 1 week, 2 days before."
        );
        toggle_lead(&mut t, 10_080);
        toggle_lead(&mut t, 2_880);
        // Nothing chosen gives an exam its ladder back.
        assert_eq!(effective_leads(&t), [10_080, 4_320, 2_880]);
    }

    #[test]
    fn an_undated_task_explains_itself_and_hides_the_rest() {
        let mut t = dated(TaskKind::Assignment);
        assert_eq!(
            card(&t, at(1, 1, 0), 0, &local).lead_caption,
            "Just the daily nudge."
        );
        t.due = None;
        let c = card(&t, at(1, 1, 0), 0, &local);
        assert!(!c.show_controls);
        assert_eq!(c.hint, "Give this a deadline and we can nudge you about it.");
        assert_eq!(summary(&t, 0), "On once it has a deadline");
        set_reminder(&mut t, false);
        assert_eq!(summary(&t, 0), "Off");
    }

    #[test]
    fn snooze_labels_say_which_day() {
        assert_eq!(snooze_label(at(1, 18, 0), at(1, 10, 0)), "6:00 PM");
        assert_eq!(snooze_label(at(2, 8, 0), at(1, 10, 0)), "tomorrow 8:00 AM");
        assert_eq!(snooze_label(at(12, 18, 0), at(1, 10, 0)), "Sep 12 6:00 PM");
    }
}
