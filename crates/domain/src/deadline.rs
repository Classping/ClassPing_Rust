//! What a deadline is, and the one place that decides when one has passed.
//!
//! Port of the web's `lib/deadline.ts` plus `dueLabel` from `lib/store.tsx`.
//!
//! A deadline is a point on the student's own calendar, not an instant on a
//! global timeline: "due Friday at 23:30" means 23:30 wherever the student is.
//! So it's a local calendar day plus an optional local time, and `chrono`'s
//! *naive* types model that exactly: they carry no time zone, so nothing can
//! silently convert them to UTC and move the day (the bug the web fixed).
//!
//! Three states, each meaningful to a student:
//! - undated: an Inbox capture with no deadline decided yet
//! - all-day: "some time on the 7th"
//! - exact:   "the 7th at 23:30"

use std::cmp::Ordering;

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

use crate::model::TaskItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Deadline {
    pub date: Option<NaiveDate>,
    pub time: Option<NaiveTime>,
}

impl Deadline {
    pub const UNDATED: Self = Self {
        date: None,
        time: None,
    };

    pub fn of(task: &TaskItem) -> Self {
        Self {
            date: task.due,
            time: task.due_time,
        }
    }

    pub fn is_undated(self) -> bool {
        self.date.is_none()
    }

    pub fn is_all_day(self) -> bool {
        self.date.is_some() && self.time.is_none()
    }
}

/// Strict `YYYY-MM-DD`, rejecting impossible days like `2026-02-31`.
pub fn parse_date(s: &str) -> Option<NaiveDate> {
    let b = s.as_bytes();
    let shaped = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    if !shaped {
        return None;
    }
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

/// Strict 24-hour `HH:mm`. Postgres's `HH:mm:ss` is accepted and trimmed.
pub fn parse_time(s: &str) -> Option<NaiveTime> {
    let short = s.get(..5)?;
    let b = short.as_bytes();
    let shaped = b[2] == b':' && b.iter().enumerate().all(|(i, c)| i == 2 || c.is_ascii_digit());
    if !shaped {
        return None;
    }
    NaiveTime::parse_from_str(short, "%H:%M").ok()
}

/// The moment a deadline expires, on the local clock.
///
/// An all-day deadline isn't overdue until its day is over, so it resolves to
/// the last millisecond of the day. Otherwise everything due "today" would show
/// as overdue all day long.
pub fn instant(d: Deadline) -> Option<NaiveDateTime> {
    let date = d.date?;
    let time = d.time.unwrap_or_else(|| {
        NaiveTime::from_hms_milli_opt(23, 59, 59, 999).expect("23:59:59.999 is a valid time")
    });
    Some(date.and_time(time))
}

pub fn is_overdue(d: Deadline, now: NaiveDateTime) -> bool {
    instant(d).is_some_and(|at| at < now)
}

/// Which section of the Tasks screen a deadline belongs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueBucket {
    Overdue,
    Today,
    Upcoming,
    None,
}

pub fn due_bucket(d: Deadline, now: NaiveDateTime) -> DueBucket {
    match d.date {
        None => DueBucket::None,
        Some(_) if is_overdue(d, now) => DueBucket::Overdue,
        Some(date) if date == now.date() => DueBucket::Today,
        Some(_) => DueBucket::Upcoming,
    }
}

/// Earliest first, undated last. On the same day an exact time comes before
/// all-day: "hand in at 09:00" really is before "some time Tuesday".
pub fn compare(a: Deadline, b: Deadline) -> Ordering {
    match (a.date, b.date) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(x), Some(y)) if x != y => x.cmp(&y),
        _ => match (a.time, b.time) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(x), Some(y)) => x.cmp(&y),
        },
    }
}

/// Deadline order with the title as tiebreak, so the list never reshuffles.
pub fn compare_tasks(a: &TaskItem, b: &TaskItem) -> Ordering {
    compare(Deadline::of(a), Deadline::of(b)).then_with(|| a.title.cmp(&b.title))
}

/// Whole calendar days from today to the deadline's day. Negative once past.
pub fn days_until(d: Deadline, now: NaiveDateTime) -> Option<i64> {
    d.date.map(|date| (date - now.date()).num_days())
}

/// 13:05 is "1:05 PM", the 12-hour clock the whole app shows.
pub fn format_time(t: NaiveTime) -> String {
    format_minutes(t.hour() * 60 + t.minute())
}

/// 510 is "8:30 AM" (`fmtTime` in the web's `lib/time.ts`).
pub fn format_minutes(mins: u32) -> String {
    let h24 = mins / 60;
    let suffix = if h24 >= 12 { "PM" } else { "AM" };
    let h12 = if h24.is_multiple_of(12) { 12 } else { h24 % 12 };
    format!("{h12}:{:02} {suffix}", mins % 60)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub fn month_short(date: NaiveDate) -> &'static str {
    MONTHS[date.month0() as usize]
}

/// The short label: "Today · 11:30 PM", "Tomorrow", "3 days overdue".
///
/// Undated work says "No deadline" rather than inventing one: the Inbox exists
/// so a student can write something down before deciding when to do it.
pub fn format_deadline(d: Deadline, now: NaiveDateTime) -> String {
    let Some(date) = d.date else {
        return "No deadline".into();
    };
    let days = days_until(d, now).unwrap_or(0);
    let clock = d
        .time
        .map(|t| format!(" · {}", format_time(t)))
        .unwrap_or_default();

    if is_overdue(d, now) {
        if days == 0 {
            return format!("Overdue{clock}");
        }
        let n = days.abs();
        return format!("{n} day{} overdue", if n == 1 { "" } else { "s" });
    }
    match days {
        0 => format!("Today{clock}"),
        1 => format!("Tomorrow{clock}"),
        2..=6 => format!("In {days} days{clock}"),
        _ if date.year() == now.year() => format!("{} {}{clock}", month_short(date), date.day()),
        _ => format!("{} {}, {}{clock}", month_short(date), date.day(), date.year()),
    }
}

/// The due label on Today's rows, with whether to colour it as urgent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueLabel {
    pub text: String,
    pub urgent: bool,
}

/// Port of `dueLabel` in `lib/store.tsx`.
pub fn due_label(d: Deadline, now: NaiveDateTime) -> DueLabel {
    let label = |text: &str, urgent| DueLabel {
        text: text.into(),
        urgent,
    };
    if d.date.is_none() {
        return label("No deadline", false);
    }
    match due_bucket(d, now) {
        DueBucket::Overdue => return label("Overdue", true),
        DueBucket::Today => return label("Due today", true),
        _ => {}
    }
    let diff = days_until(d, now).unwrap_or(0);
    match diff {
        1 => label("Due tomorrow", true),
        ..7 => DueLabel {
            text: format!("In {diff} days"),
            urgent: false,
        },
        7 => label("In 1 week", false),
        // Round half up, like JavaScript's Math.round.
        _ => DueLabel {
            text: format!("In {} weeks", (diff + 3) / 7),
            urgent: false,
        },
    }
}

/// "Wed, Dec 16", with " · 11:30 PM" when the student gave a time.
pub fn short_due(d: Deadline) -> String {
    let Some(date) = d.date else {
        return "No deadline".into();
    };
    let day = crate::model::DayIndex::of(date).short_name();
    let base = format!("{day}, {} {}", month_short(date), date.day());
    match d.time {
        Some(t) => format!("{base} · {}", format_time(t)),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn dl(d: &str, t: Option<&str>) -> Deadline {
        Deadline {
            date: Some(date(d)),
            time: t.and_then(parse_time),
        }
    }

    #[test]
    fn parses_only_real_dates_and_times() {
        assert!(parse_date("2026-09-07").is_some());
        assert!(parse_date("2026-02-31").is_none());
        assert!(parse_date("2026-9-7").is_none());
        assert!(parse_date("2026-09-07T10:00").is_none());
        assert_eq!(parse_time("23:30"), NaiveTime::from_hms_opt(23, 30, 0));
        assert_eq!(parse_time("08:05:00"), NaiveTime::from_hms_opt(8, 5, 0));
        assert!(parse_time("24:00").is_none());
        assert!(parse_time("9:30").is_none());
        assert!(parse_time("").is_none());
    }

    #[test]
    fn all_day_is_not_overdue_until_the_day_ends() {
        let d = dl("2026-09-07", None);
        assert!(!is_overdue(d, at("2026-09-07 23:59")));
        assert!(is_overdue(d, at("2026-09-08 00:00")));
        assert_eq!(due_bucket(d, at("2026-09-07 12:00")), DueBucket::Today);
    }

    #[test]
    fn exact_time_is_overdue_after_its_minute() {
        let d = dl("2026-09-07", Some("09:00"));
        assert!(!is_overdue(d, at("2026-09-07 09:00")));
        assert!(is_overdue(d, at("2026-09-07 09:01")));
        assert_eq!(due_bucket(d, at("2026-09-07 10:00")), DueBucket::Overdue);
    }

    #[test]
    fn undated_is_never_overdue() {
        assert!(!is_overdue(Deadline::UNDATED, at("2030-01-01 00:00")));
        assert_eq!(
            due_bucket(Deadline::UNDATED, at("2026-01-01 00:00")),
            DueBucket::None
        );
    }

    #[test]
    fn sorts_exact_before_all_day_and_undated_last() {
        let mut v = [
            Deadline::UNDATED,
            dl("2026-09-07", None),
            dl("2026-09-07", Some("09:00")),
            dl("2026-09-06", None),
        ];
        v.sort_by(|a, b| compare(*a, *b));
        assert_eq!(v[0], dl("2026-09-06", None));
        assert_eq!(v[1], dl("2026-09-07", Some("09:00")));
        assert_eq!(v[2], dl("2026-09-07", None));
        assert_eq!(v[3], Deadline::UNDATED);
    }

    #[test]
    fn days_until_counts_calendar_days_not_hours() {
        // 23:59 to 00:01 the next day is one day away, not zero.
        assert_eq!(
            days_until(dl("2026-09-08", None), at("2026-09-07 23:59")),
            Some(1)
        );
        assert_eq!(
            days_until(dl("2026-09-01", None), at("2026-09-07 08:00")),
            Some(-6)
        );
        // Across the US DST change in early November.
        assert_eq!(
            days_until(dl("2026-11-02", None), at("2026-10-31 12:00")),
            Some(2)
        );
    }

    #[test]
    fn formats_times_on_a_twelve_hour_clock() {
        assert_eq!(format_minutes(510), "8:30 AM");
        assert_eq!(format_minutes(0), "12:00 AM");
        assert_eq!(format_minutes(12 * 60), "12:00 PM");
        assert_eq!(format_time(parse_time("13:05").unwrap()), "1:05 PM");
    }

    #[test]
    fn formats_deadlines_like_the_web() {
        let now = at("2026-09-07 10:00");
        assert_eq!(format_deadline(Deadline::UNDATED, now), "No deadline");
        assert_eq!(
            format_deadline(dl("2026-09-07", Some("23:30")), now),
            "Today · 11:30 PM"
        );
        assert_eq!(
            format_deadline(dl("2026-09-07", Some("09:00")), now),
            "Overdue · 9:00 AM"
        );
        assert_eq!(format_deadline(dl("2026-09-06", None), now), "1 day overdue");
        assert_eq!(format_deadline(dl("2026-09-04", None), now), "3 days overdue");
        assert_eq!(format_deadline(dl("2026-09-08", None), now), "Tomorrow");
        assert_eq!(format_deadline(dl("2026-09-10", None), now), "In 3 days");
        assert_eq!(format_deadline(dl("2026-10-01", None), now), "Oct 1");
        assert_eq!(format_deadline(dl("2027-01-05", None), now), "Jan 5, 2027");
    }

    #[test]
    fn due_labels_match_store_due_label() {
        let now = at("2026-09-07 10:00");
        let l = |d: Deadline| due_label(d, now);
        assert_eq!(
            l(Deadline::UNDATED),
            DueLabel {
                text: "No deadline".into(),
                urgent: false
            }
        );
        assert_eq!(l(dl("2026-09-06", None)).text, "Overdue");
        assert!(l(dl("2026-09-07", None)).urgent);
        assert_eq!(l(dl("2026-09-08", None)).text, "Due tomorrow");
        assert_eq!(
            l(dl("2026-09-10", None)),
            DueLabel {
                text: "In 3 days".into(),
                urgent: false
            }
        );
        assert_eq!(l(dl("2026-09-14", None)).text, "In 1 week");
        // 10 days → 1.43 weeks → "In 1 weeks" in the web too; 11 → 2 weeks.
        assert_eq!(l(dl("2026-09-17", None)).text, "In 1 weeks");
        assert_eq!(l(dl("2026-09-18", None)).text, "In 2 weeks");
    }

    #[test]
    fn short_due_names_the_weekday() {
        assert_eq!(short_due(dl("2026-12-16", None)), "Wed, Dec 16");
        assert_eq!(
            short_due(dl("2026-12-16", Some("23:30"))),
            "Wed, Dec 16 · 11:30 PM"
        );
        assert_eq!(short_due(Deadline::UNDATED), "No deadline");
    }
}
