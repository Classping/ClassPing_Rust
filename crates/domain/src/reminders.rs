//! When a nudge may fire, and when it must not.
//!
//! Web contract: `lib/reminders.ts` (quiet hours, snooze, lead times, what
//! fires now, pruning the fired map), the check-in schedule in
//! `lib/online-class.ts`, and the reminder loop in `lib/store.tsx`, with their
//! tests. Everything here is pure: callers pass `now` and the set of keys
//! already fired, and get back what to show. The app owns the clock, the
//! notifier and where the fired keys are kept.

use std::collections::BTreeSet;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use serde_json::Value;

use crate::deadline::{Deadline, instant};
use crate::meetings::expand;
use crate::{ClassItem, DayIndex, Profile, TaskItem, TaskKind};

/* ── quiet hours ─────────────────────────────────────────────────── */

/// A nightly window in minutes from local midnight; `start` inclusive, `end`
/// exclusive. It wraps midnight whenever `start > end` (22:00 → 07:00).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietHours {
    pub start: u16,
    pub end: u16,
}

/// 22:00 → 07:00, what the switch proposes the first time it is turned on.
pub const DEFAULT_QUIET_HOURS: QuietHours = QuietHours {
    start: 22 * 60,
    end: 7 * 60,
};

fn whole_minutes(value: Option<&Value>) -> Option<i64> {
    let number = match value? {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    number.is_finite().then(|| number.round() as i64)
}

/// Anything persisted or synced, as a usable window. An empty window is "off".
pub fn normalize_quiet_hours(raw: Option<&Value>) -> Option<QuietHours> {
    let obj = raw?.as_object()?;
    let start = whole_minutes(obj.get("start"))?;
    let end = whole_minutes(obj.get("end"))?;
    let valid = |m: i64| (0..=1439).contains(&m);
    (valid(start) && valid(end) && start != end).then_some(QuietHours {
        start: start as u16,
        end: end as u16,
    })
}

/// The profile's quiet hours, or `None` when they are off.
pub fn profile_quiet_hours(profile: &Profile) -> Option<QuietHours> {
    normalize_quiet_hours(profile.extra.get("quietHours"))
}

/// The profile with quiet hours set, or switched off (stored as null, as on
/// the web, so the off state syncs too).
pub fn with_quiet_hours(profile: &Profile, quiet: Option<QuietHours>) -> Profile {
    let mut next = profile.clone();
    let value = quiet.map_or(
        Value::Null,
        |q| serde_json::json!({ "start": q.start, "end": q.end }),
    );
    next.extra.insert("quietHours".into(), value);
    next
}

/// Move one end of the window (iOS `setQuiet`, web `setEnd`). Two equal ends
/// would be an empty window, which means "off", so the end goes on a minute
/// rather than the whole feature switching off under the student.
pub fn move_quiet_hours(quiet: QuietHours, start: Option<u16>, end: Option<u16>) -> QuietHours {
    let mut next = QuietHours {
        start: start.unwrap_or(quiet.start),
        end: end.unwrap_or(quiet.end),
    };
    if next.start == next.end {
        next.end = (next.end + 1) % 1440;
    }
    next
}

/// The line under the switch, at `mins` past midnight.
pub fn quiet_line(quiet: Option<QuietHours>, mins: u16) -> String {
    let at = |m: u16| crate::deadline::format_minutes(u32::from(m));
    match quiet {
        None => "Off, reminders can arrive at any hour.".into(),
        Some(q) if in_quiet_hours(mins, quiet) => format!("Quiet now, nudges resume at {}.", at(q.end)),
        Some(q) => format!(
            "On, nothing between {} and {}, except a class alarm.",
            at(q.start),
            at(q.end)
        ),
    }
}

/// Whether the after-class "did it come with homework?" nudge is on.
pub fn post_class_nudge(profile: &Profile) -> bool {
    flag(&profile.extra, "postClassNudge", true)
}

pub fn with_post_class_nudge(profile: &Profile, on: bool) -> Profile {
    let mut next = profile.clone();
    next.extra.insert("postClassNudge".into(), Value::Bool(on));
    next
}

pub fn in_quiet_hours(mins: u16, quiet: Option<QuietHours>) -> bool {
    let Some(QuietHours { start, end }) = quiet else {
        return false;
    };
    if start == end {
        false
    } else if start < end {
        mins >= start && mins < end
    } else {
        mins >= start || mins < end
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReminderKind {
    Class,
    PostClass,
    Checkin,
    TaskNag,
    TaskLead,
    /// "How did it go?" after graded work (`follow_up.rs`).
    GradeFollowUp,
}

/// Only a pre-class alarm rings through quiet hours: the student set that
/// class for that morning. Everything else is the app's idea, so it waits.
/// (Check-ins wait out the window by moving their time, see `checkin_fire_at`.)
pub fn survives_quiet_hours(kind: ReminderKind) -> bool {
    kind == ReminderKind::Class
}

pub fn may_fire(kind: ReminderKind, mins: u16, quiet: Option<QuietHours>) -> bool {
    survives_quiet_hours(kind) || !in_quiet_hours(mins, quiet)
}

/* ── snooze ──────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnoozePreset {
    OneHour,
    ThreeHours,
    Evening,
    Tomorrow,
}

pub const SNOOZE_PRESETS: [(SnoozePreset, &str); 4] = [
    (SnoozePreset::OneHour, "1 hour"),
    (SnoozePreset::ThreeHours, "3 hours"),
    (SnoozePreset::Evening, "This evening"),
    (SnoozePreset::Tomorrow, "Tomorrow"),
];

const EVENING_HOUR: u32 = 18;
const MORNING_HOUR: u32 = 8;

/// The local moment a preset ends. The named presets are wall-clock moments:
/// "tomorrow" is tomorrow at 08:00, not this time tomorrow.
pub fn snooze_until(preset: SnoozePreset, now: NaiveDateTime) -> NaiveDateTime {
    let at_hour =
        |date: NaiveDate, hour| date.and_time(NaiveTime::from_hms_opt(hour, 0, 0).unwrap_or_default());
    match preset {
        SnoozePreset::OneHour => now + Duration::hours(1),
        SnoozePreset::ThreeHours => now + Duration::hours(3),
        SnoozePreset::Evening => {
            let today = at_hour(now.date(), EVENING_HOUR);
            if today <= now {
                today + Duration::days(1)
            } else {
                today
            }
        }
        SnoozePreset::Tomorrow => at_hour(now.date() + Duration::days(1), MORNING_HOUR),
    }
}

/// True while a task is snoozed; `snoozedUntil` is epoch milliseconds.
pub fn is_snoozed(task: &TaskItem, now_ms: i64) -> bool {
    task.extra
        .get("snoozedUntil")
        .and_then(Value::as_f64)
        .is_some_and(|until| until > now_ms as f64)
}

/* ── lead times ──────────────────────────────────────────────────── */

pub const MAX_LEAD_MINUTES: u32 = 20_160;
pub const LEAD_CHOICES: [(u32, &str); 3] = [(10_080, "1 week"), (4_320, "3 days"), (2_880, "2 days")];
pub const EXAM_LEAD_MINUTES: [u32; 3] = [10_080, 4_320, 2_880];

/// Valid leads, longest first, deduplicated; `None` when nothing usable.
pub fn normalize_leads(raw: Option<&Value>) -> Option<Vec<u32>> {
    let values = raw?.as_array()?;
    let set: BTreeSet<u32> = values
        .iter()
        .filter_map(|value| whole_minutes(Some(value)))
        .filter(|m| *m > 0 && *m <= i64::from(MAX_LEAD_MINUTES))
        .map(|m| m as u32)
        .collect();
    (!set.is_empty()).then(|| set.into_iter().rev().collect())
}

/// What the student chose, or the exam ladder, or nothing.
pub fn effective_leads(task: &TaskItem) -> Vec<u32> {
    normalize_leads(task.extra.get("remindLeads")).unwrap_or_else(|| {
        if task.kind == TaskKind::Exam {
            EXAM_LEAD_MINUTES.to_vec()
        } else {
            Vec::new()
        }
    })
}

pub fn lead_label(minutes: u32) -> String {
    if let Some((_, label)) = LEAD_CHOICES.iter().find(|(m, _)| *m == minutes) {
        return (*label).into();
    }
    let unit = |n: u32, word: &str| format!("{n} {word}{}", if n == 1 { "" } else { "s" });
    if minutes.is_multiple_of(1440) {
        unit(minutes / 1440, "day")
    } else if minutes.is_multiple_of(60) {
        unit(minutes / 60, "hour")
    } else {
        format!("{minutes} min")
    }
}

pub const NAG_WINDOW_MS: i64 = 24 * 3600 * 1000;
pub const LEAD_GRACE_MS: i64 = NAG_WINDOW_MS;

/// `task:<id>:lead:<minutes>@YYYY-MM-DDTHHMM`: moving the deadline re-arms it.
pub fn lead_key(task_id: &str, lead: u32, deadline: NaiveDateTime) -> String {
    format!("task:{task_id}:lead:{lead}@{}", deadline.format("%Y-%m-%dT%H%M"))
}

/// `YYYY-MM-DD` for a local day, the per-day half of every daily key.
pub fn day_key(date: NaiveDate) -> String {
    date.format("%Y-%m-%d").to_string()
}

/* ── what fires now ──────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reminder {
    pub kind: ReminderKind,
    /// Stable dedupe id: the same ping computed twice has the same key.
    pub key: String,
    pub title: String,
    pub body: String,
    /// An online class's meeting link, for a click that joins the call.
    pub join_url: Option<String>,
}

fn flag(extra: &crate::Extra, key: &str, default: bool) -> bool {
    extra.get(key).and_then(Value::as_bool).unwrap_or(default)
}

/// Every task notification earned at `now` and not yet in `fired`.
pub fn due_reminders(
    task: &TaskItem,
    now: NaiveDateTime,
    now_ms: i64,
    fired: &BTreeSet<String>,
    day: &str,
) -> Vec<Reminder> {
    if !flag(&task.extra, "reminder", false) || task.done || is_snoozed(task, now_ms) {
        return Vec::new();
    }
    let Some(at) = instant(Deadline::of(task)) else {
        return Vec::new();
    };
    let until_due = (at - now).num_milliseconds();
    let mut out = Vec::new();
    for lead in effective_leads(task) {
        let lead_ms = i64::from(lead) * 60_000;
        if lead_ms <= NAG_WINDOW_MS || until_due > lead_ms || until_due < lead_ms - LEAD_GRACE_MS {
            continue;
        }
        let key = lead_key(&task.id, lead, at);
        if fired.contains(&key) {
            continue;
        }
        let what = if task.kind == TaskKind::Exam {
            "your exam"
        } else {
            "this is due"
        };
        out.push(Reminder {
            kind: ReminderKind::TaskLead,
            key,
            title: format!("{} until {what}", lead_label(lead)),
            body: format!("{}, worth starting now.", task.title),
            join_url: None,
        });
    }
    if until_due <= NAG_WINDOW_MS {
        let key = format!("task:{}:{day}", task.id);
        if !fired.contains(&key) {
            out.push(Reminder {
                kind: ReminderKind::TaskNag,
                key,
                title: if until_due <= 0 {
                    "Overdue"
                } else {
                    "Due in 24 hours"
                }
                .into(),
                body: format!("{}, tap ✓ when it's done.", task.title),
                join_url: None,
            });
        }
    }
    out
}

/// Whether a key is still worth keeping in the fired set. Per-day keys die
/// with their day; lead keys live exactly as long as their task.
pub fn keep_fired_key(key: &str, today: NaiveDate, live_task_ids: &BTreeSet<String>) -> bool {
    let day = day_key(today);
    if key.starts_with("class:") || key.starts_with("postclass:") {
        return key.ends_with(&format!(":{day}"));
    }
    if let Some(rest) = key.strip_prefix("checkin:") {
        let own = &rest[rest.rfind(':').map_or(0, |i| i + 1)..];
        let yesterday = day_key(today - Duration::days(1));
        return own == day || own == yesterday;
    }
    let Some(rest) = key.strip_prefix("task:") else {
        return false;
    };
    // The grade check-in rings once per task, ever.
    if let Some(id) = rest.strip_suffix(":grade") {
        return live_task_ids.contains(id);
    }
    if let Some(at) = rest.find(":lead:") {
        return live_task_ids.contains(&rest[..at]);
    }
    let Some(sep) = rest.rfind(':') else {
        return false;
    };
    key.ends_with(&format!(":{day}")) && live_task_ids.contains(&rest[..sep])
}

/* ── check-ins for fully online classes ──────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Checkin {
    /// Every 1, 2 or 3 days.
    pub every: u8,
    /// Local minutes from midnight.
    pub time: u16,
    /// The day the cadence counts from.
    pub anchor: NaiveDate,
}

pub const DEFAULT_CHECKIN_TIME: u16 = 18 * 60;

/// A class's check-in settings, or `None` when they are off or malformed.
pub fn normalize_checkin(extra: &crate::Extra) -> Option<Checkin> {
    let every = extra
        .get("checkinEvery")
        .and_then(Value::as_u64)
        .filter(|e| (1..=3).contains(e))?;
    let time = extra
        .get("checkinTime")
        .and_then(Value::as_u64)
        .filter(|t| *t < 1440)
        .map_or(DEFAULT_CHECKIN_TIME, |t| t as u16);
    let anchor = extra
        .get("checkinAnchor")
        .and_then(Value::as_str)
        .and_then(crate::deadline::parse_date)
        .unwrap_or_else(|| NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or_default());
    Some(Checkin {
        every: every as u8,
        time,
        anchor,
    })
}

pub fn is_checkin_day(cfg: Checkin, day: NaiveDate) -> bool {
    let diff = (day - cfg.anchor).num_days();
    diff >= 0 && diff % i64::from(cfg.every) == 0
}

/// When a check-in for `day` really goes out: a time inside quiet hours waits
/// until the window ends, which can be the next calendar day.
pub fn checkin_fire_at(cfg: Checkin, day: NaiveDate, quiet: Option<QuietHours>) -> (NaiveDate, u16) {
    match quiet {
        Some(q) if in_quiet_hours(cfg.time, quiet) => {
            let next_day = q.start > q.end && cfg.time >= q.start;
            (if next_day { day + Duration::days(1) } else { day }, q.end)
        }
        _ => (day, cfg.time),
    }
}

fn order(day: NaiveDate, mins: u16) -> i64 {
    i64::from(day.num_days_from_ce()) * 1440 + i64::from(mins)
}

/// The check-in day due at (today, mins), if any, within `window_mins`.
pub fn checkin_due(
    cfg: Checkin,
    today: NaiveDate,
    mins: u16,
    quiet: Option<QuietHours>,
    window_mins: i64,
) -> Option<NaiveDate> {
    let now = order(today, mins);
    [today, today - Duration::days(1)].into_iter().find(|day| {
        if !is_checkin_day(cfg, *day) {
            return false;
        }
        let (at_day, at_mins) = checkin_fire_at(cfg, *day, quiet);
        let at = order(at_day, at_mins);
        now >= at && now - at <= window_mins
    })
}

/* ── the loop: everything due right now ──────────────────────────── */

/// How long after a class ends its "did it come with homework?" may go out.
pub const POST_CLASS_WINDOW_MIN: u16 = 20;
/// How late the in-app loop may still deliver a check-in.
pub const CHECKIN_LOCAL_WINDOW_MIN: i64 = 120;

fn clock(mins: u16) -> String {
    crate::deadline::format_minutes(u32::from(mins))
}

/// Every notification due at `now` that `fired` hasn't had, in the web
/// loop's order: class alarms, after-class nudges, check-ins, then tasks.
pub fn due_now(
    classes: &[ClassItem],
    tasks: &[TaskItem],
    profile: &Profile,
    now: NaiveDateTime,
    now_ms: i64,
    fired: &BTreeSet<String>,
) -> Vec<Reminder> {
    let mins = (now.hour() * 60 + now.minute()) as u16;
    let today = now.date();
    let day = day_key(today);
    let dow = DayIndex::new(today.weekday().num_days_from_monday() as u8);
    let quiet = profile_quiet_hours(profile);
    let live: Vec<&ClassItem> = classes
        .iter()
        .filter(|c| c.deleted_at.is_none() && !c.archived)
        .collect();
    let mut out = Vec::new();

    if let Some(dow) = dow {
        if may_fire(ReminderKind::Class, mins, quiet) {
            for m in expand(live.iter().copied()) {
                if !flag(&m.class.extra, "alarm", true) || !m.meets_on(dow) {
                    continue;
                }
                let key = format!("class:{}:{day}", m.key());
                let lead = m.class.remind_before;
                if mins + lead >= m.start && mins < m.start && !fired.contains(&key) {
                    let left = m.start - mins;
                    let join = m.class.meeting_url.clone();
                    out.push(Reminder {
                        kind: ReminderKind::Class,
                        key,
                        title: format!("{} starts at {}", m.class.name, clock(m.start)),
                        body: format!(
                            "That's in {left} minute{}.{}",
                            if left == 1 { "" } else { "s" },
                            if join.is_some() {
                                " Click to join online."
                            } else {
                                ""
                            }
                        ),
                        join_url: join,
                    });
                }
            }
        }
        if post_class_nudge(profile) && may_fire(ReminderKind::PostClass, mins, quiet) {
            for m in expand(live.iter().copied()) {
                let key = format!("postclass:{}:{day}", m.key());
                if m.meets_on(dow)
                    && mins >= m.end
                    && mins < m.end + POST_CLASS_WINDOW_MIN
                    && !fired.contains(&key)
                {
                    out.push(Reminder {
                        kind: ReminderKind::PostClass,
                        key,
                        title: format!("{} just ended", m.class.name),
                        body: "Did it come with homework? Add it before you forget.".into(),
                        join_url: None,
                    });
                }
            }
        }
    }

    for c in live.iter().filter(|c| c.async_online) {
        let Some(cfg) = normalize_checkin(&c.extra) else {
            continue;
        };
        let Some(due_day) = checkin_due(cfg, today, mins, quiet, CHECKIN_LOCAL_WINDOW_MIN) else {
            continue;
        };
        let key = format!("checkin:{}:{}", c.id, day_key(due_day));
        if !fired.contains(&key) {
            out.push(Reminder {
                kind: ReminderKind::Checkin,
                key,
                title: format!("Check in on {}", c.name),
                body: "A quick look at its assignments keeps you on track.".into(),
                join_url: None,
            });
        }
    }

    for task in tasks.iter().filter(|t| t.deleted_at.is_none()) {
        out.extend(
            due_reminders(task, now, now_ms, fired, &day)
                .into_iter()
                .filter(|r| may_fire(r.kind, mins, quiet)),
        );
    }
    out
}

/// The fired set after pruning: what to keep from `stored`, plus `new` keys.
pub fn next_fired<'a>(
    stored: &BTreeSet<String>,
    new: impl IntoIterator<Item = &'a str>,
    today: NaiveDate,
    tasks: &[TaskItem],
) -> BTreeSet<String> {
    let live: BTreeSet<String> = tasks
        .iter()
        .filter(|t| t.deleted_at.is_none())
        .map(|t| t.id.clone())
        .collect();
    stored
        .iter()
        .filter(|key| keep_fired_key(key, today, &live))
        .cloned()
        .chain(new.into_iter().map(str::to_owned))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, min, 0)
            .unwrap()
    }

    fn date(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn ms(t: NaiveDateTime) -> i64 {
        t.and_utc().timestamp_millis()
    }

    fn task() -> TaskItem {
        let mut t = TaskItem::new("t1", "Essay");
        t.class_id = "c1".into();
        t.due = Some(date("2026-09-10"));
        t.due_time = NaiveTime::from_hms_opt(23, 30, 0);
        t.extra.insert("reminder".into(), json!(true));
        t
    }

    fn with(mut t: TaskItem, key: &str, value: Value) -> TaskItem {
        t.extra.insert(key.into(), value);
        t
    }

    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    fn keys(rs: &[Reminder]) -> Vec<&str> {
        rs.iter().map(|r| r.key.as_str()).collect()
    }

    const Q: Option<QuietHours> = Some(DEFAULT_QUIET_HOURS);

    #[test]
    fn quiet_hours_wrap_midnight_with_inclusive_start_and_exclusive_end() {
        assert!(in_quiet_hours(23 * 60, Q));
        assert!(in_quiet_hours(2 * 60, Q));
        assert!(!in_quiet_hours(12 * 60, Q));
        assert!(!in_quiet_hours(22 * 60 - 1, Q));
        assert!(in_quiet_hours(22 * 60, Q));
        assert!(in_quiet_hours(7 * 60 - 1, Q));
        assert!(!in_quiet_hours(7 * 60, Q));
        let day = Some(QuietHours { start: 540, end: 660 });
        assert!(in_quiet_hours(600, day) && !in_quiet_hours(480, day) && !in_quiet_hours(1380, day));
        assert!(!in_quiet_hours(180, None));
    }

    #[test]
    fn quiet_hours_move_and_never_collapse_to_off() {
        let q = DEFAULT_QUIET_HOURS;
        assert_eq!(move_quiet_hours(q, Some(1380), None).start, 1380);
        assert_eq!(move_quiet_hours(q, None, Some(1320)).end, 1321);
        let late = QuietHours { start: 1439, end: 60 };
        assert_eq!(move_quiet_hours(late, None, Some(1439)).end, 0);
    }

    #[test]
    fn the_quiet_line_says_what_happens_now() {
        assert_eq!(quiet_line(None, 600), "Off, reminders can arrive at any hour.");
        assert_eq!(quiet_line(Q, 23 * 60), "Quiet now, nudges resume at 7:00 AM.");
        assert_eq!(
            quiet_line(Q, 600),
            "On, nothing between 10:00 PM and 7:00 AM, except a class alarm."
        );
    }

    #[test]
    fn quiet_hours_store_off_as_an_empty_window_and_reject_junk() {
        assert_eq!(
            normalize_quiet_hours(Some(&json!({"start": 480, "end": 480}))),
            None
        );
        assert_eq!(
            normalize_quiet_hours(Some(&json!({"start": 1320, "end": 420}))),
            Some(QuietHours {
                start: 1320,
                end: 420
            })
        );
        for bad in [
            json!({"start": -1, "end": 60}),
            json!({"start": 0, "end": 1440}),
            json!({"start": "x", "end": 60}),
            Value::Null,
        ] {
            assert_eq!(normalize_quiet_hours(Some(&bad)), None);
        }
    }

    #[test]
    fn only_a_class_alarm_rings_through_the_night() {
        assert!(may_fire(ReminderKind::Class, 180, Q));
        for kind in [
            ReminderKind::PostClass,
            ReminderKind::TaskNag,
            ReminderKind::TaskLead,
        ] {
            assert!(!may_fire(kind, 180, Q));
            assert!(may_fire(kind, 720, Q));
        }
    }

    #[test]
    fn snooze_presets_follow_the_wall_clock() {
        let now = at(2026, 9, 8, 14, 20);
        assert_eq!(snooze_until(SnoozePreset::OneHour, now), at(2026, 9, 8, 15, 20));
        assert_eq!(
            snooze_until(SnoozePreset::ThreeHours, now),
            at(2026, 9, 8, 17, 20)
        );
        assert_eq!(snooze_until(SnoozePreset::Evening, now), at(2026, 9, 8, 18, 0));
        assert_eq!(
            snooze_until(SnoozePreset::Evening, at(2026, 9, 8, 21, 0)),
            at(2026, 9, 9, 18, 0)
        );
        assert_eq!(
            snooze_until(SnoozePreset::Tomorrow, at(2026, 9, 8, 2, 0)),
            at(2026, 9, 9, 8, 0)
        );
        let t = with(task(), "snoozedUntil", json!(ms(now) + 60_000));
        assert!(is_snoozed(&t, ms(now)));
        assert!(!is_snoozed(&t, ms(now) + 120_000));
        assert!(!is_snoozed(&task(), ms(now)));
    }

    #[test]
    fn leads_normalise_default_for_exams_and_label_naturally() {
        assert_eq!(
            normalize_leads(Some(&json!([1440, 10080, 1440, 0, -5, "x"]))),
            Some(vec![10080, 1440])
        );
        assert_eq!(normalize_leads(Some(&json!([MAX_LEAD_MINUTES + 1]))), None);
        assert_eq!(
            normalize_leads(Some(&json!([MAX_LEAD_MINUTES]))),
            Some(vec![MAX_LEAD_MINUTES])
        );
        assert_eq!(normalize_leads(Some(&json!([]))), None);
        assert_eq!(normalize_leads(Some(&json!("nope"))), None);
        let mut exam = task();
        exam.kind = TaskKind::Exam;
        assert_eq!(effective_leads(&exam), EXAM_LEAD_MINUTES.to_vec());
        assert!(effective_leads(&task()).is_empty());
        assert_eq!(
            effective_leads(&with(exam, "remindLeads", json!([2880]))),
            vec![2880]
        );
        assert_eq!(lead_label(10080), "1 week");
        assert_eq!(lead_label(1440), "1 day");
        assert_eq!(lead_label(4320), "3 days");
        assert_eq!(lead_label(180), "3 hours");
        assert_eq!(lead_label(45), "45 min");
    }

    #[test]
    fn the_daily_nag_fires_once_a_day_and_says_overdue_after() {
        let now = at(2026, 9, 10, 9, 0);
        let out = due_reminders(&task(), now, ms(now), &none(), "2026-09-10");
        assert_eq!(keys(&out), ["task:t1:2026-09-10"]);
        assert_eq!(out[0].title, "Due in 24 hours");
        let later = at(2026, 9, 11, 9, 0);
        assert_eq!(
            due_reminders(&task(), later, ms(later), &none(), "2026-09-11")[0].title,
            "Overdue"
        );
        let fired = BTreeSet::from(["task:t1:2026-09-10".to_string()]);
        assert!(due_reminders(&task(), now, ms(now), &fired, "2026-09-10").is_empty());
    }

    #[test]
    fn undated_done_switched_off_and_snoozed_tasks_stay_silent() {
        let now = at(2026, 9, 10, 9, 0);
        let quiet = |t: &TaskItem| due_reminders(t, now, ms(now), &none(), "2026-09-10").is_empty();
        let mut undated = task();
        undated.due = None;
        undated.due_time = None;
        let mut done = task();
        done.done = true;
        assert!(quiet(&undated) && quiet(&done) && quiet(&with(task(), "reminder", json!(false))));
        let snoozed = with(task(), "snoozedUntil", json!(ms(now) + 3_600_000));
        assert!(quiet(&snoozed));
        let after = now + Duration::hours(2);
        assert_eq!(
            due_reminders(&snoozed, after, ms(after), &none(), "2026-09-10").len(),
            1
        );
    }

    #[test]
    fn an_early_one_shot_fires_once_and_rearms_when_the_deadline_moves() {
        let t = with(task(), "remindLeads", json!([4320]));
        let before = at(2026, 9, 7, 20, 0);
        assert!(due_reminders(&t, before, ms(before), &none(), "2026-09-07").is_empty());
        let now = at(2026, 9, 8, 8, 0);
        let out = due_reminders(&t, now, ms(now), &none(), "2026-09-08");
        assert_eq!(
            keys(&out),
            [lead_key("t1", 4320, at(2026, 9, 10, 23, 30)).as_str()]
        );
        assert_eq!(out[0].kind, ReminderKind::TaskLead);
        let spent = BTreeSet::from([out[0].key.clone()]);
        assert!(due_reminders(&t, now, ms(now), &spent, "2026-09-08").is_empty());
        let mut moved = t.clone();
        moved.due = Some(date("2026-09-24"));
        let later = at(2026, 9, 22, 8, 0);
        let again = due_reminders(&moved, later, ms(later), &spent, "2026-09-22");
        assert_eq!(
            again.iter().map(|r| r.kind).collect::<Vec<_>>(),
            [ReminderKind::TaskLead]
        );
    }

    #[test]
    fn stale_leads_and_leads_inside_the_nag_window_are_dropped() {
        let week = with(task(), "remindLeads", json!([10080]));
        let stale = at(2026, 9, 6, 12, 0);
        assert!(due_reminders(&week, stale, ms(stale), &none(), "2026-09-06").is_empty());
        let close = with(task(), "remindLeads", json!([1440, 120]));
        let now = at(2026, 9, 10, 9, 0);
        let kinds: Vec<_> = due_reminders(&close, now, ms(now), &none(), "2026-09-10")
            .iter()
            .map(|r| r.kind)
            .collect();
        assert_eq!(kinds, [ReminderKind::TaskNag]);
    }

    #[test]
    fn an_exam_climbs_its_ladder_one_rung_at_a_time() {
        let mut exam = task();
        exam.id = "e1".into();
        exam.kind = TaskKind::Exam;
        exam.title = "Physics final".into();
        let due = at(2026, 9, 10, 23, 30);
        let three = at(2026, 9, 8, 8, 0);
        let out = due_reminders(&exam, three, ms(three), &none(), "2026-09-08");
        assert_eq!(keys(&out), [lead_key("e1", 4320, due).as_str()]);
        assert_eq!(out[0].title, "3 days until your exam");
        let two = at(2026, 9, 9, 8, 0);
        assert_eq!(
            keys(&due_reminders(&exam, two, ms(two), &none(), "2026-09-09")),
            [lead_key("e1", 2880, due).as_str()]
        );
    }

    #[test]
    fn pruning_keeps_today_leads_for_live_tasks_and_recent_checkins() {
        let live = BTreeSet::from(["t1".to_string()]);
        let today = date("2026-09-10");
        assert!(keep_fired_key("class:c1:2026-09-10", today, &live));
        assert!(!keep_fired_key("class:c1:2026-09-09", today, &live));
        assert!(keep_fired_key("checkin:c1:2026-09-10", today, &live));
        assert!(keep_fired_key("checkin:c1:2026-09-09", today, &live));
        assert!(!keep_fired_key("checkin:c1:2026-09-08", today, &live));
        assert!(keep_fired_key("checkin:c1:2026-02-28", date("2026-03-01"), &live));
        assert!(keep_fired_key("postclass:c1:2026-09-10", today, &live));
        let lead = lead_key("t1", 10080, at(2026, 9, 10, 23, 30));
        assert!(keep_fired_key(&lead, today, &live));
        assert!(keep_fired_key(&lead, date("2026-11-01"), &live));
        assert!(!keep_fired_key(
            &lead_key("gone", 10080, at(2026, 9, 10, 0, 0)),
            today,
            &live
        ));
        assert!(keep_fired_key("task:t1:2026-09-10", today, &live));
        assert!(!keep_fired_key("task:t1:2026-09-09", today, &live));
        assert!(!keep_fired_key("task:gone:2026-09-10", today, &live));
        assert!(!keep_fired_key("task:t1", today, &live));
        assert!(!keep_fired_key("nonsense", today, &live));
    }

    fn checkin(every: u64, time: u64, anchor: &str) -> Checkin {
        let extra = crate::Extra::from([
            ("checkinEvery".to_string(), json!(every)),
            ("checkinTime".to_string(), json!(time)),
            ("checkinAnchor".to_string(), json!(anchor)),
        ]);
        normalize_checkin(&extra).unwrap()
    }

    #[test]
    fn checkins_normalise_and_count_from_their_anchor() {
        assert_eq!(
            normalize_checkin(&crate::Extra::from([("checkinEvery".to_string(), json!(4))])),
            None
        );
        assert_eq!(normalize_checkin(&crate::Extra::new()), None);
        assert_eq!(checkin(1, 9999, "2026-11-02").time, DEFAULT_CHECKIN_TIME);
        let third = checkin(3, 1080, "2026-10-30");
        assert!(is_checkin_day(third, date("2026-10-30")));
        assert!(!is_checkin_day(third, date("2026-10-31")));
        assert!(is_checkin_day(third, date("2026-11-02")));
        let other = checkin(2, 1080, "2026-11-02");
        assert!(is_checkin_day(other, date("2026-11-04")));
        assert!(!is_checkin_day(other, date("2026-11-03")));
        assert!(!is_checkin_day(other, date("2026-10-31")));
    }

    #[test]
    fn checkins_are_due_in_their_window_and_wait_out_quiet_hours() {
        let other = checkin(2, 1080, "2026-11-02");
        let d = date("2026-11-04");
        assert_eq!(checkin_due(other, d, 1079, None, 35), None);
        assert_eq!(checkin_due(other, d, 1090, None, 35), Some(d));
        assert_eq!(checkin_due(other, d, 1120, None, 35), None);
        assert_eq!(checkin_due(other, date("2026-11-05"), 1090, None, 35), None);
        let late = checkin(1, 23 * 60 + 30, "2026-11-02");
        let next = d + Duration::days(1);
        assert_eq!(checkin_fire_at(late, d, Q), (next, 420));
        assert_eq!(checkin_due(late, d, 23 * 60 + 30, Q, 35), None);
        assert_eq!(checkin_due(late, next, 425, Q, 35), Some(d));
        assert_eq!(checkin_fire_at(checkin(1, 360, "2026-11-02"), d, Q), (d, 420));
        let day_window = Some(QuietHours {
            start: 1020,
            end: 1140,
        });
        assert_eq!(
            checkin_fire_at(checkin(1, 1080, "2026-11-02"), d, day_window),
            (d, 1140)
        );
    }

    fn class(id: &str, start: u16, end: u16) -> ClassItem {
        let mut c = ClassItem::new(id, "Biology");
        c.days = vec![DayIndex::new(3).unwrap()]; // Thursday
        c.start = start;
        c.end = end;
        c.remind_before = 15;
        c
    }

    #[test]
    fn the_loop_rings_classes_through_quiet_hours_and_asks_after_class() {
        // Thursday 10 Sep 2026.
        let mut profile = Profile::default();
        profile
            .extra
            .insert("quietHours".into(), json!({"start": 1320, "end": 420}));
        let early = class("c1", 7 * 60 + 15, 8 * 60);
        let now = at(2026, 9, 10, 7, 0);
        let out = due_now(std::slice::from_ref(&early), &[], &profile, now, ms(now), &none());
        assert_eq!(keys(&out), ["class:c1:2026-09-10"]);
        assert_eq!(out[0].body, "That's in 15 minutes.");
        let mut silent = early.clone();
        silent.extra.insert("alarm".into(), json!(false));
        assert!(due_now(&[silent], &[], &profile, now, ms(now), &none()).is_empty());
        let ended = at(2026, 9, 10, 8, 5);
        let out = due_now(
            std::slice::from_ref(&early),
            &[],
            &profile,
            ended,
            ms(ended),
            &none(),
        );
        assert_eq!(keys(&out), ["postclass:c1:2026-09-10"]);
        profile.extra.insert("postClassNudge".into(), json!(false));
        assert!(due_now(&[early], &[], &profile, ended, ms(ended), &none()).is_empty());
    }

    #[test]
    fn the_loop_holds_task_nags_in_quiet_hours_and_skips_deleted_rows() {
        let mut profile = Profile::default();
        profile
            .extra
            .insert("quietHours".into(), json!({"start": 1320, "end": 420}));
        let night = at(2026, 9, 10, 3, 0);
        assert!(due_now(&[], &[task()], &profile, night, ms(night), &none()).is_empty());
        let morning = at(2026, 9, 10, 8, 0);
        assert_eq!(
            due_now(&[], &[task()], &profile, morning, ms(morning), &none()).len(),
            1
        );
        let mut gone = task();
        gone.deleted_at = Some(1);
        assert!(due_now(&[], &[gone], &profile, morning, ms(morning), &none()).is_empty());
    }

    #[test]
    fn next_fired_prunes_and_adds() {
        let stored = BTreeSet::from(["task:t1:2026-09-09".to_string(), "task:t1:2026-09-10".to_string()]);
        let next = next_fired(&stored, ["class:c1:2026-09-10"], date("2026-09-10"), &[task()]);
        assert_eq!(
            next,
            BTreeSet::from([
                "class:c1:2026-09-10".to_string(),
                "task:t1:2026-09-10".to_string()
            ])
        );
    }

    #[test]
    fn reminder_settings_round_trip_through_the_profile() {
        let p = Profile::default();
        assert_eq!(profile_quiet_hours(&p), None);
        assert!(post_class_nudge(&p));
        let on = with_quiet_hours(&p, Some(DEFAULT_QUIET_HOURS));
        assert_eq!(profile_quiet_hours(&on), Some(DEFAULT_QUIET_HOURS));
        let off = with_quiet_hours(&on, None);
        assert_eq!(off.extra["quietHours"], Value::Null);
        assert_eq!(profile_quiet_hours(&off), None);
        assert!(!post_class_nudge(&with_post_class_nudge(&p, false)));
    }
}
