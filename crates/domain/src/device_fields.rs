//! Task and grade details the server has no column for.
//!
//! iOS keeps them in `Models.swift` (`createdAt`, `completedAt`,
//! `planningOverrideMinutes`, `gradeFollowUpSkippedAt`, `Grade.assignmentID`)
//! and puts them back after every pull (`Store+Sync.swift`, commit `fc011cd`).
//! The web has none of them, so they live on this device and in backups only,
//! under the same key names iOS writes, so a backup moves between the two.
//!
//! A row rebuilt from its server row arrives without them. Taking that row as
//! it is would wipe them on every sync, and with them the five-day grade
//! check-in and the grade-to-task link. [`keep_task_fields`] and
//! [`keep_grade_link`] are what the merge calls so that can't happen.

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{Value, json};

use crate::model::{GradeItem, TaskItem};

pub const CREATED_AT: &str = "createdAt";
pub const COMPLETED_AT: &str = "completedAt";
pub const PLANNING_OVERRIDE: &str = "planningOverrideMinutes";
pub const FOLLOW_UP_SKIPPED_AT: &str = "gradeFollowUpSkippedAt";

/// Every task key that never reaches the server.
pub const TASK_DEVICE_KEYS: [&str; 4] = [CREATED_AT, COMPLETED_AT, PLANNING_OVERRIDE, FOLLOW_UP_SKIPPED_AT];

/// An instant as iOS backups write it: `2026-11-22T18:30:05Z`.
pub fn iso_instant(ms: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(ms)
        .unwrap_or_default()
        .to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// An instant key read back as epoch ms. Accepts ISO text (what iOS and this
/// app write) and a plain number (what the web uses for its own instants).
pub fn instant_ms(task: &TaskItem, key: &str) -> Option<i64> {
    match task.extra.get(key)? {
        Value::String(s) => DateTime::parse_from_rfc3339(s.trim())
            .ok()
            .map(|d| d.timestamp_millis()),
        Value::Number(n) => n.as_f64().filter(|n| *n > 0.0).map(|n| n as i64),
        _ => None,
    }
}

/// When the task was added; kept if it already has one.
pub fn stamp_created(task: &mut TaskItem, now_ms: i64) {
    task.extra
        .entry(CREATED_AT.into())
        .or_insert_with(|| json!(iso_instant(now_ms)));
}

/// Mark done or open again, keeping `completedAt` in step ("nil while open").
pub fn set_done(task: &mut TaskItem, done: bool, now_ms: i64) {
    task.done = done;
    if done {
        task.extra.insert(COMPLETED_AT.into(), json!(iso_instant(now_ms)));
    } else {
        task.extra.remove(COMPLETED_AT);
    }
}

/// "No grade for this one": stops the check-in for the task.
pub fn skip_follow_up(task: &mut TaskItem, now_ms: i64) {
    task.extra
        .insert(FOLLOW_UP_SKIPPED_AT.into(), json!(iso_instant(now_ms)));
}

/// The student's own planning minutes, or `None` for the suggestion.
pub fn planning_override(task: &TaskItem) -> Option<i64> {
    task.extra
        .get(PLANNING_OVERRIDE)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n.round() as i64)
}

/// A new copy of a repeating task starts fresh: added now, not finished, with
/// none of the last one's planning (iOS `toggleAssignment`).
pub fn reset_for_next_occurrence(task: &mut TaskItem) {
    for key in TASK_DEVICE_KEYS {
        task.extra.remove(key);
    }
}

/// `merged` (which may be the server's copy) with this device's details kept.
pub fn keep_task_fields(merged: &mut TaskItem, local: &TaskItem) {
    for key in TASK_DEVICE_KEYS {
        if let Some(v) = local.extra.get(key) {
            merged.extra.insert(key.into(), v.clone());
        }
    }
}

/// `merged` with this device's task link kept when the server's has none, so
/// a pull can't reopen a closed check-in.
pub fn keep_grade_link(merged: &mut GradeItem, local: &GradeItem) {
    if merged.task_id.is_none() {
        merged.task_id = local.task_id.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1_793_188_800_000;

    #[test]
    fn completing_stamps_and_reopening_clears() {
        let mut t = TaskItem::new("t", "Essay");
        stamp_created(&mut t, MS);
        stamp_created(&mut t, MS + 9_000_000);
        assert_eq!(instant_ms(&t, CREATED_AT), Some(MS), "the first stamp stays");
        set_done(&mut t, true, MS);
        assert!(t.done);
        assert_eq!(instant_ms(&t, COMPLETED_AT), Some(MS));
        set_done(&mut t, false, MS);
        assert_eq!(instant_ms(&t, COMPLETED_AT), None);
    }

    #[test]
    fn instants_read_as_iso_text_or_numbers() {
        let mut t = TaskItem::new("t", "Essay");
        t.extra.insert(COMPLETED_AT.into(), json!("2026-11-22T18:30:05Z"));
        assert_eq!(
            instant_ms(&t, COMPLETED_AT).map(iso_instant).as_deref(),
            Some("2026-11-22T18:30:05Z")
        );
        t.extra.insert(COMPLETED_AT.into(), json!(MS));
        assert_eq!(instant_ms(&t, COMPLETED_AT), Some(MS));
        t.extra.insert(COMPLETED_AT.into(), json!("soon"));
        assert_eq!(instant_ms(&t, COMPLETED_AT), None);
    }

    #[test]
    fn a_pulled_row_keeps_this_devices_details() {
        let mut local = TaskItem::new("t", "Essay");
        set_done(&mut local, true, MS);
        local.extra.insert(PLANNING_OVERRIDE.into(), json!(90));
        skip_follow_up(&mut local, MS);
        let mut server = TaskItem::new("t", "Essay, renamed on the web");
        keep_task_fields(&mut server, &local);
        assert_eq!(
            server.title, "Essay, renamed on the web",
            "the server's edit stays"
        );
        assert_eq!(instant_ms(&server, COMPLETED_AT), Some(MS));
        assert_eq!(planning_override(&server), Some(90));
        assert_eq!(instant_ms(&server, FOLLOW_UP_SKIPPED_AT), Some(MS));

        let mut local = GradeItem::new("g", "c", "Quiz");
        local.task_id = Some("t".into());
        let mut server = GradeItem::new("g", "c", "Quiz");
        keep_grade_link(&mut server, &local);
        assert_eq!(server.task_id.as_deref(), Some("t"));
        server.task_id = Some("other".into());
        keep_grade_link(&mut server, &local);
        assert_eq!(server.task_id.as_deref(), Some("other"));
    }
}
