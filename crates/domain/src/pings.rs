//! Recent pings: what ClassPing nudged the student about lately, rebuilt from
//! the timetable and deadlines rather than stored.
//!
//! Web contract: `recentPings`, `pingAge`, `normalizePingsReadAt`,
//! `mergePingsReadAt` and `effectivePingsReadAt` in `lib/today.ts`, with
//! their tests from `lib/today.test.ts`.
//!
//! The web works in epoch milliseconds; this crate keeps wall-clock time as
//! naive local values (see `deadline.rs`), so a ping's `at` is a local
//! `NaiveDateTime`. The read marker is synced as epoch ms on the profile
//! (`pingsReadAt`), so `main.rs` converts it to local time before asking
//! whether a ping is unread.

use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use serde_json::Value;

use crate::deadline::{Deadline, instant};
use crate::meetings::Meeting;
use crate::model::{DayIndex, TaskItem};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PingKind {
    ClassEnded,
    DueSoon,
    Overdue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping {
    pub id: String,
    pub kind: PingKind,
    pub at: NaiveDateTime,
    /// The bold half of the line.
    pub title: String,
    /// The quiet half.
    pub detail: String,
    /// The class it belongs to, for the coloured tag. Empty for Inbox work.
    pub class_id: String,
    /// The task, when the ping is about one.
    pub task_id: Option<String>,
}

/// How far back pings reach, and how many show.
pub const LOOKBACK_HOURS: i64 = 48;
pub const PING_LIMIT: usize = 4;

fn at_minutes(day: NaiveDate, mins: u16) -> NaiveDateTime {
    let t = NaiveTime::from_hms_opt(u32::from(mins / 60), u32::from(mins % 60), 0).unwrap_or(NaiveTime::MIN);
    day.and_time(t)
}

/// The newest pings in the last `lookback_hours`, newest first.
///
/// - **class-ended**: every meeting that finished in the window;
/// - **due-soon**: open work due within the next 24 hours, dated to the
///   moment the daily nag starts (24h out);
/// - **overdue**: open work whose deadline passed inside the window.
///
/// `in_term` drops whole days outside the semester.
pub fn recent_pings(
    meetings: &[Meeting<'_>],
    tasks: &[TaskItem],
    now: NaiveDateTime,
    lookback_hours: i64,
    limit: usize,
    in_term: impl Fn(NaiveDate) -> bool,
) -> Vec<Ping> {
    let lookback = TimeDelta::hours(lookback_hours);
    let floor = now - lookback;
    let day_span = TimeDelta::days(1);
    let mut pings = Vec::new();

    // Walk back day by day far enough to cover the window, today included.
    let days_back = (lookback_hours + 23) / 24;
    for back in 0..=days_back {
        let Some(day) = now.date().checked_sub_days(Days::new(back.unsigned_abs())) else {
            continue;
        };
        if !in_term(day) {
            continue;
        }
        let dow = DayIndex::of(day);
        for m in meetings.iter().filter(|m| m.meets_on(dow)) {
            let at = at_minutes(day, m.end);
            if at > now || at < floor {
                continue;
            }
            pings.push(Ping {
                id: format!("ended:{}:{}", m.class.id, day.format("%Y-%-m-%-d")),
                kind: PingKind::ClassEnded,
                at,
                title: format!("{} ended", m.class.name),
                detail: "anything assigned?".into(),
                class_id: m.class.id.clone(),
                task_id: None,
            });
        }
    }

    for t in tasks.iter().filter(|t| !t.done) {
        let Some(due) = instant(Deadline::of(t)) else {
            continue;
        };
        let ping = |id: String, kind, at, detail: &str| Ping {
            id,
            kind,
            at,
            title: t.title.clone(),
            detail: detail.into(),
            class_id: t.class_id.clone(),
            task_id: Some(t.id.clone()),
        };
        if due <= now && due >= floor {
            pings.push(ping(
                format!("overdue:{}", t.id),
                PingKind::Overdue,
                due,
                "is overdue",
            ));
        } else if due > now && due - now <= day_span {
            let at = (due - day_span).max(floor);
            pings.push(ping(
                format!("soon:{}", t.id),
                PingKind::DueSoon,
                at,
                "is due within a day",
            ));
        }
    }

    pings.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.id.cmp(&b.id)));
    pings.truncate(limit);
    pings
}

/// "now", "12m", "2h", "Yday", then a weekday: the right-hand column.
pub fn ping_age(at: NaiveDateTime, now: NaiveDateTime) -> String {
    let mins = (now - at).num_minutes();
    if mins < 1 {
        return "now".into();
    }
    if mins < 60 {
        return format!("{mins}m");
    }
    if at.date() == now.date() || mins < 6 * 60 {
        return format!("{}h", mins / 60);
    }
    if now.date().pred_opt() == Some(at.date()) {
        return "Yday".into();
    }
    at.format("%a").to_string()
}

/* ── the read marker ─────────────────────────────────────────────────── */

/// "Read up to", epoch ms. Anything that isn't a positive finite number is
/// "never" (`None`).
pub fn normalize_pings_read_at(value: Option<&Value>) -> Option<i64> {
    let n = value?.as_f64()?;
    // JSON numbers are always finite; the floor keeps whole milliseconds.
    (n > 0.0).then(|| n.floor() as i64)
}

/// Two devices disagree about how far the student has read: keep the later.
/// A read marker only moves forward, so this can never resurrect pings.
pub fn merge_pings_read_at(values: &[Option<&Value>]) -> Option<i64> {
    values.iter().filter_map(|v| normalize_pings_read_at(*v)).max()
}

/// How far ahead of this device's clock a read marker may sit.
pub const READ_AT_SKEW_MS: i64 = 5 * 60_000;

/// The marker to actually use: never later than now + 5 minutes, so a fast
/// clock elsewhere can't mark future pings as read. 0 for "never".
pub fn effective_pings_read_at(value: Option<&Value>, now_ms: i64) -> i64 {
    normalize_pings_read_at(value)
        .unwrap_or(0)
        .min(now_ms + READ_AT_SKEW_MS)
}

/// Whether `ping` is newer than the read marker (already in local time).
pub fn is_unread(ping: &Ping, read_at: Option<NaiveDateTime>) -> bool {
    read_at.is_none_or(|r| ping.at > r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::{parse_date, parse_time};
    use crate::meetings::expand;
    use crate::model::ClassItem;
    use serde_json::json;

    fn at(day: &str, time: &str) -> NaiveDateTime {
        parse_date(day).unwrap().and_time(parse_time(time).unwrap())
    }

    /// The web's NOW: Friday 6 November 2026, 19:30.
    fn now() -> NaiveDateTime {
        at("2026-11-06", "19:30")
    }

    fn task(id: &str, title: &str, due: &str, time: Option<&str>, class_id: &str) -> TaskItem {
        TaskItem {
            due: parse_date(due),
            due_time: time.and_then(parse_time),
            class_id: class_id.into(),
            ..TaskItem::new(id, title)
        }
    }

    fn ml() -> ClassItem {
        ClassItem {
            days: vec![DayIndex::new(3).unwrap(), DayIndex::new(4).unwrap()],
            start: 10 * 60,
            end: 12 * 60 + 15,
            ..ClassItem::new("ml", "Machine Learning")
        }
    }

    #[test]
    fn builds_newest_first_pings_from_class_ends_and_deadlines() {
        let ml = ml();
        let tasks = [
            task("math", "Math assignment", "2026-11-06", Some("17:00"), "la"),
            task("quiz", "Quiz 7", "2026-11-07", Some("09:00"), "net"),
            task("old", "Old essay", "2026-10-20", None, "la"),
        ];
        let pings = recent_pings(&expand([&ml]), &tasks, now(), LOOKBACK_HOURS, 10, |_| true);
        let ids: Vec<_> = pings.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "overdue:math",
                "ended:ml:2026-11-6",
                "soon:quiz",
                "ended:ml:2026-11-5"
            ]
        );
        assert_eq!(pings[0].kind, PingKind::Overdue);
        assert_eq!(pings[1].title, "Machine Learning ended");
        assert_eq!(pings[2].at, at("2026-11-06", "09:00"));
    }

    #[test]
    fn drops_days_outside_the_term_and_work_already_done() {
        let ml = ml();
        let done = TaskItem {
            done: true,
            ..task("x", "Task", "2026-11-06", Some("17:00"), "")
        };
        let pings = recent_pings(&expand([&ml]), &[done], now(), LOOKBACK_HOURS, PING_LIMIT, |_| {
            false
        });
        assert!(pings.is_empty());
    }

    #[test]
    fn keeps_only_the_newest_four_by_default() {
        let tasks: Vec<_> = (0..6)
            .map(|i| task(&format!("t{i}"), "T", "2026-11-06", Some(&format!("1{i}:00")), ""))
            .collect();
        let pings = recent_pings(&[], &tasks, now(), LOOKBACK_HOURS, PING_LIMIT, |_| true);
        assert_eq!(pings.len(), 4);
        assert_eq!(pings[0].id, "overdue:t5");
    }

    #[test]
    fn reads_like_a_notification_timestamp() {
        let n = now();
        assert_eq!(ping_age(n - TimeDelta::seconds(20), n), "now");
        assert_eq!(ping_age(n - TimeDelta::minutes(12), n), "12m");
        assert_eq!(ping_age(n - TimeDelta::hours(2), n), "2h");
        assert_eq!(ping_age(at("2026-11-05", "12:15"), n), "Yday");
        assert_eq!(ping_age(at("2026-11-03", "12:15"), n), "Tue");
    }

    #[test]
    fn normalises_junk_to_never() {
        assert_eq!(
            normalize_pings_read_at(Some(&json!(1_700_000_000_000.7))),
            Some(1_700_000_000_000)
        );
        for bad in [json!(0), json!(-1), json!("123"), json!(null)] {
            assert_eq!(normalize_pings_read_at(Some(&bad)), None, "{bad}");
        }
        assert_eq!(normalize_pings_read_at(None), None);
    }

    #[test]
    fn merges_by_keeping_the_latest() {
        let (a, b, c) = (json!(100), json!(300), json!(200));
        assert_eq!(merge_pings_read_at(&[Some(&a), Some(&b), Some(&c)]), Some(300));
        let fifty = json!(50);
        assert_eq!(merge_pings_read_at(&[None, Some(&fifty)]), Some(50));
        let (x, zero) = (json!("x"), json!(0));
        assert_eq!(merge_pings_read_at(&[None, Some(&x), Some(&zero)]), None);
    }

    #[test]
    fn clamps_a_marker_from_a_fast_clock_to_five_minutes_ahead() {
        let now_ms = 1_800_000_000_000_i64;
        let behind = json!(now_ms - 1000);
        assert_eq!(effective_pings_read_at(Some(&behind), now_ms), now_ms - 1000);
        let ahead = json!(now_ms + 86_400_000);
        assert_eq!(effective_pings_read_at(Some(&ahead), now_ms), now_ms + 5 * 60_000);
        assert_eq!(effective_pings_read_at(None, now_ms), 0);
    }

    #[test]
    fn a_ping_is_unread_until_the_marker_passes_it() {
        let ml = ml();
        let p = &recent_pings(&expand([&ml]), &[], now(), LOOKBACK_HOURS, PING_LIMIT, |_| true)[0];
        assert!(is_unread(p, None));
        assert!(is_unread(p, Some(at("2026-11-06", "12:00"))));
        assert!(!is_unread(p, Some(at("2026-11-06", "12:15"))));
    }
}
