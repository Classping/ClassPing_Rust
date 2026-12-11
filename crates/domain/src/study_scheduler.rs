//! Study blocks: a task's remaining minutes placed in free time before its
//! deadline, around classes and earlier blocks.
//!
//! Port of iOS `Logic/StudyScheduler.swift` (tests from
//! `PersonalPlanningTests.swift`). Deterministic: the same inputs give the
//! same blocks and ids. Times are epoch ms, so a daylight-saving change is
//! counted in real minutes; days are the student's own (see `local_time`).
//!
//! One difference: iOS names blocks with a version-3 (MD5) UUID of their key.
//! The desktop uses the key itself, which is just as stable and unique
//! without an MD5 dependency. Ids are opaque to every client.

use std::collections::BTreeMap;

use chrono::{Duration, NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::device_fields::iso_instant;
use crate::local_time::LocalTime;
use crate::meetings;
use crate::model::{ClassItem, DayIndex, TaskItem};

const MINUTE: i64 = 60_000;

/// A half-open span of time, `[start, end)`, in epoch ms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: i64,
    pub end: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preferences {
    pub preferred_block: i64,
    pub minimum_block: i64,
    pub minimum_break: i64,
    pub max_blocks_per_day: usize,
    pub allow_short_finish: bool,
    pub study_start: i64,
    pub study_end: i64,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            preferred_block: 40,
            minimum_block: 15,
            minimum_break: 10,
            max_blocks_per_day: 3,
            allow_short_finish: false,
            study_start: 9 * 60,
            study_end: 21 * 60,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum BlockStatus {
    #[default]
    Pending,
    Completed,
    Skipped,
    Rescheduled,
}

/// One study block the student accepted, in the phones' JSON. Unknown keys
/// and defaults Android leaves out are both fine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudyBlockPlan {
    pub id: String,
    pub assignment_id: String,
    pub start_at_epoch_millis: i64,
    pub expected_duration_minutes: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actual_duration_minutes: Option<i64>,
    #[serde(default)]
    pub status: BlockStatus,
    #[serde(default = "suggested")]
    pub source: String,
    #[serde(default = "version")]
    pub estimate_version: i64,
}

fn suggested() -> String {
    "SUGGESTED".into()
}
fn version() -> i64 {
    1
}

impl StudyBlockPlan {
    pub fn end_ms(&self) -> i64 {
        self.start_at_epoch_millis + self.expected_duration_minutes * MINUTE
    }
    /// Pending and completed blocks hold their time; skipped ones don't.
    pub fn holds_time(&self) -> bool {
        matches!(self.status, BlockStatus::Pending | BlockStatus::Completed)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub blocks: Vec<StudyBlockPlan>,
    pub scheduled: i64,
    pub unscheduled: i64,
}

/// Stored blocks, forgivingly: an entry that isn't one is ignored, not fatal.
pub fn blocks_from(raw: &Value) -> Vec<StudyBlockPlan> {
    raw.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| serde_json::from_value(v.clone()).ok())
        .collect()
}

/// A task's accepted blocks still to come, soonest first.
pub fn pending_for(blocks: &[StudyBlockPlan], task_id: &str) -> Vec<StudyBlockPlan> {
    let mut out: Vec<StudyBlockPlan> = blocks
        .iter()
        .filter(|b| b.assignment_id == task_id && b.status == BlockStatus::Pending)
        .cloned()
        .collect();
    out.sort_by_key(|b| b.start_at_epoch_millis);
    out
}

/// Finishing a task skips its blocks, which frees their time.
pub fn skip_pending(blocks: &mut [StudyBlockPlan], task_id: &str) -> bool {
    let mut any = false;
    for b in blocks {
        if b.assignment_id == task_id && b.status == BlockStatus::Pending {
            b.status = BlockStatus::Skipped;
            any = true;
        }
    }
    any
}

/// What [`schedule`] works from.
pub struct Request<'a> {
    pub task_id: &'a str,
    pub remaining: i64,
    pub windows: &'a [Span],
    pub busy: &'a [Span],
    pub now: i64,
    pub deadline: i64,
    pub existing: &'a [StudyBlockPlan],
    pub prefs: Preferences,
}

/// Whole focused minutes with breaks, a cap per day, and nothing past the
/// deadline. Whatever doesn't fit comes back as unscheduled.
pub fn schedule(r: &Request<'_>, zone: LocalTime<'_>) -> Schedule {
    let p = r.prefs;
    let pause = p.minimum_break * MINUTE;

    // 1. Clip each window to [now, deadline) and merge overlapping ones.
    let mut windows: Vec<Span> = r.windows.iter().copied().filter(|w| w.end > w.start).collect();
    windows.sort_by_key(|w| w.start);
    let mut free: Vec<Span> = Vec::new();
    for w in windows {
        let clipped = Span {
            start: w.start.max(r.now),
            end: w.end.min(r.deadline),
        };
        if clipped.end <= clipped.start {
            continue;
        }
        match free.last_mut() {
            Some(last) if clipped.start <= last.end => last.end = last.end.max(clipped.end),
            _ => free.push(clipped),
        }
    }

    // 2–3. Cut out busy time and held blocks, padded by a break each side.
    let held: Vec<&StudyBlockPlan> = r.existing.iter().filter(|b| b.holds_time()).collect();
    let occupied = r.busy.iter().copied().chain(held.iter().map(|b| Span {
        start: b.start_at_epoch_millis,
        end: b.end_ms(),
    }));
    for b in occupied {
        let (start, end) = (b.start - pause, b.end + pause);
        free = free
            .into_iter()
            .flat_map(|w| {
                if end <= w.start || start >= w.end {
                    return vec![w];
                }
                let mut pieces = Vec::new();
                if start > w.start {
                    pieces.push(Span {
                        start: w.start,
                        end: start,
                    });
                }
                if end < w.end {
                    pieces.push(Span {
                        start: end,
                        end: w.end,
                    });
                }
                pieces
            })
            .collect();
    }

    // 4. Blocks already on a local day count toward its cap.
    let day_of = |ms: i64| (zone.to_local)(ms).date();
    let mut counts: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    for b in &held {
        *counts.entry(day_of(b.start_at_epoch_millis)).or_default() += 1;
    }

    // 5. Walk the free time. A break separates new blocks even when they fall
    // in two windows with only a small gap between them.
    let mut remaining = r.remaining.max(0);
    let mut blocks: Vec<StudyBlockPlan> = Vec::new();
    let mut previous_end: Option<i64> = None;
    for window in free {
        let mut cursor = window.start.max(previous_end.map_or(window.start, |e| e + pause));
        while cursor < window.end && remaining > 0 {
            let day = day_of(cursor);
            let next_day = zone.at_minute(day, 1440);
            let capacity = (window.end.min(next_day) - cursor) / MINUTE;
            let minutes = remaining.min(p.preferred_block).min(capacity);
            let too_short = minutes < p.minimum_block && !(p.allow_short_finish && minutes == remaining);
            let full = counts.get(&day).copied().unwrap_or(0) >= p.max_blocks_per_day;
            if full || minutes <= 0 || too_short {
                cursor = next_day;
                continue;
            }
            blocks.push(StudyBlockPlan {
                id: format!("{}:{}:{minutes}", r.task_id, iso_instant(cursor)),
                assignment_id: r.task_id.into(),
                start_at_epoch_millis: cursor,
                expected_duration_minutes: minutes,
                actual_duration_minutes: None,
                status: BlockStatus::Pending,
                source: suggested(),
                estimate_version: version(),
            });
            *counts.entry(day).or_default() += 1;
            remaining -= minutes;
            let end = cursor + minutes * MINUTE;
            previous_end = Some(end);
            cursor = end + pause;
        }
    }
    Schedule {
        blocks,
        scheduled: r.remaining.max(0) - remaining,
        unscheduled: remaining,
    }
}

/// A plan for `task`: study hours from today to its due day (90 days at
/// most), minus class meetings and accepted blocks. An all-day deadline plans
/// up to the next local midnight.
pub fn suggest_plan(
    task: &TaskItem,
    remaining: i64,
    classes: &[ClassItem],
    existing: &[StudyBlockPlan],
    now: NaiveDateTime,
    now_ms: i64,
    zone: LocalTime<'_>,
) -> Schedule {
    let Some(due) = task.due else {
        return Schedule {
            blocks: Vec::new(),
            scheduled: 0,
            unscheduled: remaining,
        };
    };
    let prefs = Preferences::default();
    let deadline = match task.due_time {
        Some(t) => (zone.to_ms)(due.and_time(t)),
        None => zone.at_minute(due, 1440),
    };
    let meetings = meetings::expand(classes.iter().filter(|c| c.is_active()));
    let (mut windows, mut busy) = (Vec::new(), Vec::new());
    let mut day = now.date();
    let last = due.min(day + Duration::days(90));
    while day <= last {
        windows.push(Span {
            start: zone.at_minute(day, prefs.study_start),
            end: zone.at_minute(day, prefs.study_end),
        });
        for m in meetings
            .iter()
            .filter(|m| m.meets_on(DayIndex::of(day)) && m.end > m.start)
        {
            busy.push(Span {
                start: zone.at_minute(day, i64::from(m.start)),
                end: zone.at_minute(day, i64::from(m.end)),
            });
        }
        day += Duration::days(1);
    }
    schedule(
        &Request {
            task_id: &task.id,
            remaining,
            windows: &windows,
            busy: &busy,
            now: now_ms,
            deadline,
            existing,
            prefs,
        },
        zone,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::{parse_date, parse_time};
    use crate::local_time::zones::{NEW_YORK, UTC, ny_local, utc_local};

    const NOW: i64 = 1_793_188_800_000; // 2026-10-28T12:00:00Z

    fn at(seconds: i64) -> i64 {
        NOW + seconds * 1000
    }
    fn request<'a>(windows: &'a [Span], busy: &'a [Span], remaining: i64, deadline: i64) -> Request<'a> {
        Request {
            task_id: "a",
            remaining,
            windows,
            busy,
            now: NOW,
            deadline,
            existing: &[],
            prefs: Preferences::default(),
        }
    }

    #[test]
    fn windows_merge_busy_time_is_avoided_and_the_rest_comes_back() {
        let w = Span {
            start: at(-3600),
            end: at(7200),
        };
        let busy = Span {
            start: at(1800),
            end: at(3600),
        };
        let s = schedule(&request(&[w, w], &[busy], 180, w.end), UTC);
        assert_eq!(s.scheduled + s.unscheduled, 180);
        assert!(s.unscheduled > 0 && s.blocks.len() <= 3);
        for b in &s.blocks {
            assert!(b.start_at_epoch_millis >= NOW && b.end_ms() <= w.end);
            assert!(b.end_ms() <= busy.start || b.start_at_epoch_millis >= busy.end);
        }
        assert_eq!(
            s,
            schedule(&request(&[w, w], &[busy], 180, w.end), UTC),
            "deterministic"
        );
    }

    #[test]
    fn a_break_is_kept_across_separate_windows() {
        let windows = [
            Span {
                start: NOW,
                end: at(40 * 60),
            },
            Span {
                start: at(45 * 60),
                end: at(85 * 60),
            },
        ];
        let s = schedule(&request(&windows, &[], 80, at(85 * 60)), UTC);
        assert_eq!(s.blocks.len(), 2);
        assert!(s.blocks[1].start_at_epoch_millis - s.blocks[0].end_ms() >= 600_000);
        assert_eq!((s.scheduled, s.unscheduled), (75, 5));
    }

    #[test]
    fn a_short_finish_needs_permission() {
        let windows = [Span {
            start: NOW,
            end: at(600),
        }];
        let mut r = request(&windows, &[], 10, at(600));
        assert_eq!(schedule(&r, UTC).unscheduled, 10);
        r.prefs.allow_short_finish = true;
        assert_eq!(schedule(&r, UTC).unscheduled, 0);
    }

    #[test]
    fn the_daily_cap_and_existing_blocks_are_respected() {
        let windows = [Span {
            start: NOW,
            end: at(2 * 86_400),
        }];
        let existing = [StudyBlockPlan {
            id: "x".into(),
            assignment_id: "other".into(),
            start_at_epoch_millis: at(3600),
            expected_duration_minutes: 60,
            actual_duration_minutes: None,
            status: BlockStatus::Pending,
            source: suggested(),
            estimate_version: 1,
        }];
        let mut r = request(&windows, &[], 480, at(2 * 86_400));
        r.existing = &existing;
        let s = schedule(&r, UTC);
        let mut per_day = BTreeMap::from([(utc_local(at(3600)).date(), 1)]);
        for b in &s.blocks {
            *per_day
                .entry(utc_local(b.start_at_epoch_millis).date())
                .or_insert(0) += 1;
            assert!(b.end_ms() <= at(3000) || b.start_at_epoch_millis >= at(7200 + 600));
        }
        assert!(per_day.values().all(|n| *n <= 3));
        assert!(s.unscheduled > 0);
        // A skipped block frees its time.
        let mut skipped = existing.to_vec();
        assert!(skip_pending(&mut skipped, "other"));
        assert!(!skipped[0].holds_time());
        assert!(pending_for(&skipped, "other").is_empty());
    }

    fn physics() -> ClassItem {
        ClassItem {
            days: (0..7).filter_map(DayIndex::new).collect(),
            start: 600,
            end: 660,
            ..ClassItem::new("p", "Physics")
        }
    }
    fn due(day: &str, time: Option<&str>) -> TaskItem {
        TaskItem {
            due: parse_date(day),
            due_time: time.and_then(parse_time),
            ..TaskItem::new("t", "Study")
        }
    }

    #[test]
    fn a_suggested_plan_avoids_classes_and_fits_before_the_deadline() {
        let s = suggest_plan(
            &due("2026-10-31", None),
            75,
            &[physics()],
            &[],
            ny_local(NOW),
            NOW,
            NEW_YORK,
        );
        assert_eq!((s.scheduled, s.unscheduled), (75, 0));
        for b in &s.blocks {
            let start = ny_local(b.start_at_epoch_millis);
            let mins = i64::from(chrono::Timelike::num_seconds_from_midnight(&start.time()) / 60);
            let end = mins + b.expected_duration_minutes;
            assert!(end <= 590 || mins >= 670, "10 minutes clear of the 10:00 class");
            assert!(mins >= 540 && end <= 1260);
            assert_eq!(b.assignment_id, "t");
        }
    }

    #[test]
    fn an_all_day_deadline_ends_at_the_next_local_midnight() {
        // 20:30 in New York on the due day: only 30 study minutes are left.
        let evening = 1_793_233_800_000; // 2026-10-29T00:30:00Z
        let plan = |t: TaskItem| suggest_plan(&t, 75, &[], &[], ny_local(evening), evening, NEW_YORK);
        let s = plan(due("2026-10-28", None));
        assert_eq!((s.scheduled, s.unscheduled), (30, 45));
        assert_eq!(plan(due("2026-10-28", Some("20:45"))).scheduled, 15);
    }

    #[test]
    fn no_due_date_schedules_nothing() {
        let s = suggest_plan(&TaskItem::new("t", "x"), 75, &[], &[], utc_local(NOW), NOW, UTC);
        assert!(s.blocks.is_empty());
        assert_eq!(s.unscheduled, 75);
    }

    #[test]
    fn stored_blocks_read_forgivingly() {
        let blocks = blocks_from(&serde_json::json!([
            {"id": "b", "assignmentId": "t", "startAtEpochMillis": 2, "expectedDurationMinutes": 40},
            {"id": "c", "assignmentId": "t", "startAtEpochMillis": 1, "expectedDurationMinutes": 40, "status": "SKIPPED"},
            {"nonsense": true},
        ]));
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].status, BlockStatus::Pending);
        assert_eq!(pending_for(&blocks, "t").len(), 1);
        assert_eq!(serde_json::to_value(&blocks[1]).unwrap()["status"], "SKIPPED");
    }
}
