//! How long a task usually takes, how much time to reserve for it, and how
//! much is left, from the student's own focus sessions.
//!
//! Port of iOS `Logic/PersonalPlanning.swift` (tests from
//! `PersonalPlanningTests.swift`); the web has no such estimate. Two choices
//! of the desktop's own:
//!
//! - The web and the desktop let a student type an estimate ("About how
//!   long?", `estimateMinutes`), which iOS doesn't have. It is the student's
//!   own number, so it stands in for the default by kind.
//! - iOS also trains a duration model in shadow mode: nothing on screen uses
//!   it and it's rebuilt from the saved examples. The examples are kept (they
//!   freeze each finished task's total, which the estimate does use); the
//!   unused model isn't ported.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

use crate::device_fields::{COMPLETED_AT, CREATED_AT, instant_ms, planning_override};
use crate::exam_prep::{MINUTES_PER_STEP, prep_ladder};
use crate::local_time::LocalTime;
use crate::model::{TaskItem, TaskKind};
use crate::study::StudySession;

/// The range a planning override is kept in.
pub const MIN_PLANNING: i64 = 10;
pub const MAX_PLANNING: i64 = 480;

/// Where a number came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EstimateSource {
    TaskDefault,
    /// The student's own "About how long?".
    OwnEstimate,
    ClassHistory,
    Override,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DurationEstimate {
    pub typical: i64,
    pub suggested: i64,
    pub effective: i64,
    pub remaining: i64,
    pub override_minutes: Option<i64>,
    pub source: EstimateSource,
    pub explanation: String,
}

/// One finished task's total, frozen when it was finished. JSON keys are the
/// phones', so backups move between them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainingExample {
    pub assignment_id: String,
    #[serde(default)]
    pub course_id: Option<String>,
    pub features: TaskFeatures,
    pub actual_focused_minutes: i64,
    pub completed_at_epoch_millis: i64,
}

/// What was known about the task when it was finished.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskFeatures {
    pub subtask_count: i64,
    pub title_word_count: i64,
    pub days_available: i64,
    pub baseline_minutes: i64,
    pub kind: TaskKind,
    #[serde(default = "one")]
    pub feature_schema_version: i64,
}

fn one() -> i64 {
    1
}

/// Minutes of focused work linked to `task` and finished by `now_ms`. Each
/// session counts once, and one from the future (a wrong clock) not at all.
pub fn focused_minutes(sessions: &[StudySession], task_id: &str, now_ms: i64) -> i64 {
    let mut seen = BTreeSet::new();
    sessions
        .iter()
        .filter(|s| seen.insert(s.id.as_str()))
        .filter(|s| s.task_id.as_deref() == Some(task_id) && s.completed_at <= now_ms)
        .map(|s| i64::from(s.minutes))
        .sum()
}

fn ceil_mul(n: i64, f: f64) -> i64 {
    (n as f64 * f).ceil() as i64
}

/// The estimate for `task`: with three or more finished tasks of its kind in
/// its class, the median of their totals; otherwise the student's own number,
/// or a default by kind. A task never counts toward its own history.
pub fn duration_estimate(
    task: &TaskItem,
    tasks: &[TaskItem],
    sessions: &[StudySession],
    examples: &[TrainingExample],
    today: NaiveDate,
    now_ms: i64,
) -> DurationEstimate {
    // The frozen total wins: sessions logged after an old task was finished
    // must not change what new predictions are based on.
    let mut frozen: BTreeMap<&str, i64> = BTreeMap::new();
    for e in examples {
        frozen
            .entry(e.assignment_id.as_str())
            .or_insert(e.actual_focused_minutes);
    }
    let mut totals: Vec<i64> = Vec::new();
    if !task.class_id.is_empty() {
        totals = tasks
            .iter()
            .filter(|t| {
                t.id != task.id && t.class_id == task.class_id && t.kind == task.kind && t.done && t.is_live()
            })
            .map(|t| match frozen.get(t.id.as_str()) {
                Some(total) if *total > 0 => *total,
                _ => focused_minutes(
                    sessions,
                    &t.id,
                    now_ms.min(instant_ms(t, COMPLETED_AT).unwrap_or(now_ms)),
                ),
            })
            .filter(|m| *m > 0)
            .collect();
        totals.sort_unstable();
    }
    let history = totals.len() >= 3;
    let own = task.estimate_minutes.map(i64::from);
    let raw = if history {
        let mid = totals.len() / 2;
        if totals.len().is_multiple_of(2) {
            (totals[mid - 1] + totals[mid]) / 2
        } else {
            totals[mid]
        }
    } else if let Some(own) = own {
        own
    } else {
        match task.kind {
            TaskKind::Reminder => 15,
            TaskKind::Quiz => 45,
            TaskKind::Assignment => 60,
            TaskKind::Exam => {
                let steps = if task.subtasks.is_empty() {
                    prep_ladder(task.due, today).len()
                } else {
                    task.subtasks.iter().filter(|s| !s.done).count()
                };
                steps as i64 * i64::from(MINUTES_PER_STEP)
            }
        }
    };
    let typical = raw.clamp(MIN_PLANNING, MAX_PLANNING);
    // Room on top of the typical time, or the 85th percentile with 5+ totals.
    let p85 = if history && totals.len() >= 5 {
        let i = (ceil_mul(totals.len() as i64, 0.85) - 1).clamp(0, totals.len() as i64 - 1);
        totals[i as usize]
    } else {
        0
    };
    let planning = ceil_mul(typical, 1.25).max(p85).clamp(typical, MAX_PLANNING);
    let by_kind = !history && own.is_none();
    let suggested = match task.kind {
        TaskKind::Reminder if by_kind => 20,
        TaskKind::Quiz if by_kind => 60,
        _ => planning,
    };
    let override_minutes = planning_override(task).map(|m| m.clamp(MIN_PLANNING, MAX_PLANNING));
    let effective = override_minutes.unwrap_or(suggested);
    let source = if override_minutes.is_some() {
        EstimateSource::Override
    } else if history {
        EstimateSource::ClassHistory
    } else if own.is_some() {
        EstimateSource::OwnEstimate
    } else {
        EstimateSource::TaskDefault
    };
    DurationEstimate {
        typical,
        suggested,
        effective,
        remaining: (effective - focused_minutes(sessions, &task.id, now_ms)).max(0),
        override_minutes,
        source,
        explanation: if history {
            format!(
                "Based on {} previous {} tasks in this class.",
                totals.len(),
                task.kind.as_str()
            )
        } else if own.is_some() {
            "Based on your own estimate.".into()
        } else {
            "Based on the task type; this will improve with linked study sessions.".into()
        },
    }
}

/// The example a finished task leaves behind: once, and only with linked
/// focus time. Captured before it joins its own history.
#[allow(clippy::too_many_arguments)]
pub fn completion_example(
    task: &TaskItem,
    tasks: &[TaskItem],
    sessions: &[StudySession],
    examples: &[TrainingExample],
    now: NaiveDateTime,
    now_ms: i64,
    zone: LocalTime<'_>,
) -> Option<TrainingExample> {
    let actual = focused_minutes(sessions, &task.id, now_ms);
    if actual <= 0 || examples.iter().any(|e| e.assignment_id == task.id) {
        return None;
    }
    let created = instant_ms(task, CREATED_AT).map(|ms| (zone.to_local)(ms).date());
    let days = match (created, task.due) {
        (Some(c), Some(d)) => (d - c).num_days().clamp(0, 365),
        _ => 0,
    };
    Some(TrainingExample {
        assignment_id: task.id.clone(),
        course_id: Some(task.class_id.clone()).filter(|id| !id.is_empty()),
        features: TaskFeatures {
            subtask_count: task.subtasks.len() as i64,
            title_word_count: task.title.split_whitespace().count() as i64,
            days_available: days,
            baseline_minutes: duration_estimate(task, tasks, sessions, examples, now.date(), now_ms).typical,
            kind: task.kind,
            feature_schema_version: 1,
        },
        actual_focused_minutes: actual,
        completed_at_epoch_millis: now_ms,
    })
}

/// The planning minutes typed in the card, when they're in range.
pub fn parse_planning_minutes(raw: &str) -> Option<i64> {
    raw.trim()
        .parse()
        .ok()
        .filter(|m| (MIN_PLANNING..=MAX_PLANNING).contains(m))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_fields::{PLANNING_OVERRIDE, set_done, stamp_created};
    use crate::local_time::zones::{NEW_YORK, UTC, utc_local};
    use crate::model::Subtask;
    use crate::study::StudyMode;
    use serde_json::json;

    const NOW: i64 = 1_793_188_800_000; // 2026-10-28T12:00:00Z

    fn today() -> NaiveDate {
        utc_local(NOW).date()
    }
    fn task(id: &str, class: &str, kind: TaskKind, done: bool) -> TaskItem {
        TaskItem {
            class_id: class.into(),
            kind,
            done,
            ..TaskItem::new(id, "Study")
        }
    }
    fn session(id: &str, task: &str, minutes: u32, at: i64) -> StudySession {
        StudySession {
            id: id.into(),
            task_id: Some(task.into()),
            class_id: None,
            minutes,
            completed_at: at,
            mode: StudyMode::Timer,
        }
    }
    fn estimate(t: &TaskItem, tasks: &[TaskItem], sessions: &[StudySession]) -> DurationEstimate {
        duration_estimate(t, tasks, sessions, &[], today(), NOW)
    }

    #[test]
    fn history_uses_task_totals_and_excludes_the_current_task() {
        let mut tasks: Vec<TaskItem> = (1..=3)
            .map(|i| task(&format!("o{i}"), "c", TaskKind::Assignment, true))
            .collect();
        let mut current = task("cur", "c", TaskKind::Assignment, false);
        current.extra.insert(PLANNING_OVERRIDE.into(), json!(120));
        let mut sessions = vec![session("x", "cur", 150, NOW)];
        for t in &tasks {
            sessions.push(session(&format!("{}a", t.id), &t.id, 20, NOW));
            sessions.push(session(&format!("{}b", t.id), &t.id, 40, NOW));
        }
        tasks.push(current.clone());
        let e = estimate(&current, &tasks, &sessions);
        assert_eq!(
            (e.typical, e.suggested, e.effective, e.remaining),
            (60, 75, 120, 0)
        );
        assert_eq!(e.source, EstimateSource::Override);
        assert_eq!(
            e.explanation,
            "Based on 3 previous assignment tasks in this class."
        );
    }

    #[test]
    fn the_median_uses_frozen_completion_totals() {
        let mut tasks: Vec<TaskItem> = (0..3)
            .map(|i| {
                let mut t = task(&format!("p{i}"), "c", TaskKind::Assignment, true);
                set_done(&mut t, true, NOW);
                t
            })
            .collect();
        let examples: Vec<TrainingExample> = (0..3)
            .map(|i| TrainingExample {
                assignment_id: format!("p{i}"),
                course_id: Some("c".into()),
                features: TaskFeatures {
                    subtask_count: 0,
                    title_word_count: 1,
                    days_available: 1,
                    baseline_minutes: 60,
                    kind: TaskKind::Assignment,
                    feature_schema_version: 1,
                },
                actual_focused_minutes: 30 + i * 30,
                completed_at_epoch_millis: NOW,
            })
            .collect();
        let late: Vec<StudySession> = (0..3)
            .map(|i| session(&format!("l{i}"), &format!("p{i}"), 240, NOW + 3_600_000))
            .collect();
        let current = task("cur", "c", TaskKind::Assignment, false);
        tasks.push(current.clone());
        let e = duration_estimate(&current, &tasks, &late, &examples, today(), NOW + 7_200_000);
        assert_eq!((e.typical, e.suggested), (60, 75));
        assert_eq!(e.source, EstimateSource::ClassHistory);
    }

    #[test]
    fn defaults_by_kind_without_history() {
        let of = |kind| estimate(&task("t", "", kind, false), &[], &[]);
        assert_eq!(
            (of(TaskKind::Reminder).typical, of(TaskKind::Reminder).suggested),
            (15, 20)
        );
        assert_eq!(
            (of(TaskKind::Quiz).typical, of(TaskKind::Quiz).suggested),
            (45, 60)
        );
        assert_eq!(
            (
                of(TaskKind::Assignment).typical,
                of(TaskKind::Assignment).suggested
            ),
            (60, 75)
        );
        // An undated exam has no ladder: 0 steps, clamped up to 10.
        assert_eq!(of(TaskKind::Exam).typical, 10);
        let mut exam = task("e", "", TaskKind::Exam, false);
        exam.due = crate::deadline::parse_date("2026-11-07");
        assert_eq!(estimate(&exam, &[], &[]).typical, 225);
        // Its own open steps win.
        exam.subtasks = [false, false, true]
            .iter()
            .enumerate()
            .map(|(i, done)| Subtask {
                id: i.to_string(),
                title: "step".into(),
                done: *done,
            })
            .collect();
        assert_eq!(estimate(&exam, &[], &[]).typical, 90);
    }

    #[test]
    fn the_students_own_estimate_replaces_the_default_but_not_the_history() {
        let mut t = task("t", "", TaskKind::Quiz, false);
        t.estimate_minutes = Some(20);
        let e = estimate(&t, &[], &[]);
        assert_eq!(
            (e.typical, e.suggested, e.source),
            (20, 25, EstimateSource::OwnEstimate)
        );
        assert_eq!(e.explanation, "Based on your own estimate.");
    }

    #[test]
    fn even_history_takes_the_middle_and_the_85th_percentile() {
        let totals = [10, 20, 30, 40, 50, 240];
        let mut tasks = Vec::new();
        let mut sessions = Vec::new();
        for (i, m) in totals.iter().enumerate() {
            let id = format!("p{i}");
            sessions.push(session(&format!("s{i}"), &id, *m, NOW));
            tasks.push(task(&id, "c", TaskKind::Assignment, true));
        }
        let current = task("cur", "c", TaskKind::Assignment, false);
        let e = estimate(&current, &tasks, &sessions);
        assert_eq!((e.typical, e.suggested), (35, 240));
    }

    #[test]
    fn overrides_are_clamped_and_typed_minutes_checked() {
        let mut t = task("t", "", TaskKind::Assignment, false);
        t.extra.insert(PLANNING_OVERRIDE.into(), json!(5000));
        assert_eq!(estimate(&t, &[], &[]).effective, 480);
        t.extra.insert(PLANNING_OVERRIDE.into(), json!(1));
        assert_eq!(estimate(&t, &[], &[]).effective, 10);
        assert_eq!(parse_planning_minutes(" 90 "), Some(90));
        for bad in ["", "9", "481", "1.5", "x"] {
            assert_eq!(parse_planning_minutes(bad), None, "{bad}");
        }
    }

    #[test]
    fn sessions_count_once_and_never_from_the_future() {
        let s = session("s", "t", 30, NOW);
        let future = session("f", "t", 30, NOW + 60_000);
        assert_eq!(focused_minutes(&[s.clone(), s, future], "t", NOW), 30);
    }

    #[test]
    fn a_finished_task_leaves_one_example_with_linked_minutes() {
        let mut t = task("t", "c", TaskKind::Assignment, false);
        t.due = crate::deadline::parse_date("2026-03-09");
        stamp_created(&mut t, 1_772_902_800_000); // 2026-03-07T17:00Z
        let now = utc_local(NOW);
        let none = completion_example(&t, &[], &[], &[], now, NOW, UTC);
        assert!(none.is_none(), "no linked minutes, nothing to learn");
        let s = [session("s", "t", 45, NOW)];
        let e = completion_example(&t, &[], &s, &[], now, NOW, NEW_YORK).unwrap();
        assert_eq!((e.actual_focused_minutes, e.features.days_available), (45, 2));
        assert!(completion_example(&t, &[], &s, std::slice::from_ref(&e), now, NOW, UTC).is_none());
        // The phones' JSON, with Android's omitted defaults.
        let json = serde_json::to_value(&e).unwrap();
        assert_eq!(json["assignmentId"], "t");
        assert_eq!(json["features"]["kind"], "assignment");
        let android: TaskFeatures = serde_json::from_value(json!({
            "subtaskCount":1,"titleWordCount":2,"daysAvailable":3,"baselineMinutes":60,"kind":"exam"
        }))
        .unwrap();
        assert_eq!(android.feature_schema_version, 1);
    }
}
