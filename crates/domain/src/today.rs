//! The maths behind the Today screen: the greeting, Tonight's short list, the
//! Next class countdown, the week strip captions and the finals bar.
//!
//! Port of the web's `lib/today.ts` and the small helpers at the top of
//! `app/(app)/home/page.tsx`.

use chrono::{Datelike, Days, NaiveDate, NaiveDateTime};

use crate::deadline::{Deadline, compare_tasks, days_until};
use crate::model::{DayIndex, TaskItem, TaskKind};

/// Matches the greeting the web shows at the top of Today.
pub fn greeting(hour: u32) -> &'static str {
    match hour {
        ..12 => "Good morning",
        12..17 => "Good afternoon",
        _ => "Good evening",
    }
}

/// The plan's heading follows the clock: "Tonight" from 5 PM.
pub fn plan_heading(hour: u32) -> &'static str {
    match hour {
        17.. | ..4 => "Tonight",
        12.. => "This afternoon",
        _ => "Today",
    }
}

/// A few open tasks worth an hour now: overdue first, then soonest, within
/// `horizon_days`, and never reminders, which are nudges rather than work.
pub fn tonight_picks<'a>(
    tasks: impl IntoIterator<Item = &'a TaskItem>,
    now: NaiveDateTime,
    limit: usize,
    horizon_days: i64,
) -> Vec<&'a TaskItem> {
    let mut picks: Vec<&TaskItem> = tasks
        .into_iter()
        .filter(|t| !t.done && t.is_live() && t.kind != TaskKind::Reminder)
        .filter(|t| days_until(Deadline::of(t), now).is_some_and(|d| d <= horizon_days))
        .collect();
    picks.sort_by(|a, b| compare_tasks(a, b));
    picks.truncate(limit);
    picks
}

/// "2d 14h", "3h 05m", "12m". Rounds down; `None` once the moment has passed.
pub fn countdown(from: NaiveDateTime, to: NaiveDateTime) -> Option<String> {
    let mins = (to - from).num_seconds().div_euclid(60);
    if mins < 0 {
        return None;
    }
    let (d, h, m) = (mins / 1440, (mins % 1440) / 60, mins % 60);
    Some(if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    })
}

/// The line under each day in the week strip.
pub fn day_caption(count: usize, day: NaiveDate, in_term: bool) -> String {
    if !in_term {
        return "–".into();
    }
    if count > 0 {
        return format!("{count} class{}", if count == 1 { "" } else { "es" });
    }
    if DayIndex::of(day).is_weekend() {
        "–".into()
    } else {
        "Free".into()
    }
}

/// 0..=1 from the start of term to finals, or `None` without both dates.
pub fn finals_progress(
    term_start: Option<NaiveDate>,
    finals: Option<NaiveDate>,
    now: NaiveDateTime,
) -> Option<f64> {
    let to_finals = days_until(
        Deadline {
            date: finals,
            time: None,
        },
        now,
    )?;
    let since_start = days_until(
        Deadline {
            date: term_start,
            time: None,
        },
        now,
    )?;
    let total = to_finals - since_start;
    (total > 0).then(|| (-since_start as f64 / total as f64).clamp(0.0, 1.0))
}

/// Monday-to-Sunday dates of the week holding `day`.
pub fn week_of(day: NaiveDate) -> [NaiveDate; 7] {
    let monday = day - Days::new(u64::from(DayIndex::of(day).get()));
    std::array::from_fn(|i| monday + Days::new(i as u64))
}

const MONTHS_UPPER: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];

/// "NOV 16 – 22", or "OCT 26 – NOV 1" across a month boundary.
pub fn week_range_label(week: &[NaiveDate; 7]) -> String {
    let (a, b) = (week[0], week[6]);
    let m = |d: NaiveDate| MONTHS_UPPER[d.month0() as usize];
    if a.month() == b.month() {
        format!("{} {} – {}", m(a), a.day(), b.day())
    } else {
        format!("{} {} – {} {}", m(a), a.day(), m(b), b.day())
    }
}

/// "This week", "Next week", "3 weeks ago".
pub fn week_chip(selected: NaiveDate, today: NaiveDate) -> String {
    let diff = (week_of(selected)[0] - week_of(today)[0]).num_days() / 7;
    match diff {
        0 => "This week".into(),
        1 => "Next week".into(),
        -1 => "Last week".into(),
        n if n > 0 => format!("In {n} weeks"),
        n => format!("{} weeks ago", -n),
    }
}

const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// "Thursday, November 19", the date under the greeting.
pub fn long_today(day: NaiveDate) -> String {
    format!(
        "{}, {} {}",
        DayIndex::of(day).long_name(),
        MONTHS_LONG[day.month0() as usize],
        day.day()
    )
}

/// "Thursday, Nov 19" (`longDate` in `lib/store.tsx`).
pub fn long_date(day: NaiveDate) -> String {
    format!(
        "{}, {} {}",
        DayIndex::of(day).long_name(),
        crate::deadline::month_short(day),
        day.day()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::parse_date;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    #[test]
    fn greeting_and_heading_follow_the_clock() {
        assert_eq!(greeting(9), "Good morning");
        assert_eq!(greeting(12), "Good afternoon");
        assert_eq!(greeting(17), "Good evening");
        assert_eq!(plan_heading(9), "Today");
        assert_eq!(plan_heading(13), "This afternoon");
        assert_eq!(plan_heading(21), "Tonight");
        assert_eq!(plan_heading(2), "Tonight");
    }

    #[test]
    fn tonight_skips_reminders_far_work_and_undated() {
        let mk = |id: &str, due: Option<&str>, kind| TaskItem {
            due: due.and_then(parse_date),
            kind,
            ..TaskItem::new(id, id)
        };
        let tasks = [
            mk("far", Some("2026-12-30"), TaskKind::Assignment),
            mk("nudge", Some("2026-11-17"), TaskKind::Reminder),
            mk("late", Some("2026-11-10"), TaskKind::Assignment),
            mk("soon", Some("2026-11-18"), TaskKind::Exam),
            mk("inbox", None, TaskKind::Assignment),
        ];
        let picks = tonight_picks(&tasks, at("2026-11-16 18:00"), 3, 7);
        let ids: Vec<&str> = picks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, ["late", "soon"]);
    }

    #[test]
    fn countdown_uses_two_units_and_rounds_down() {
        let from = at("2026-11-16 09:00");
        assert_eq!(countdown(from, at("2026-11-18 23:30")).as_deref(), Some("2d 14h"));
        assert_eq!(countdown(from, at("2026-11-16 12:05")).as_deref(), Some("3h 05m"));
        assert_eq!(countdown(from, at("2026-11-16 09:12")).as_deref(), Some("12m"));
        assert_eq!(countdown(from, from).as_deref(), Some("0m"));
        assert_eq!(countdown(from, at("2026-11-16 08:59")), None);
    }

    #[test]
    fn captions_say_free_only_on_weekdays() {
        assert_eq!(day_caption(2, d("2026-11-16"), true), "2 classes");
        assert_eq!(day_caption(1, d("2026-11-16"), true), "1 class");
        assert_eq!(day_caption(0, d("2026-11-16"), true), "Free");
        assert_eq!(day_caption(0, d("2026-11-21"), true), "–");
        assert_eq!(day_caption(3, d("2026-11-16"), false), "–");
    }

    #[test]
    fn finals_progress_is_clamped_and_needs_both_dates() {
        let now = at("2026-10-01 12:00");
        let p = finals_progress(Some(d("2026-09-01")), Some(d("2026-12-10")), now).unwrap();
        assert!((p - 30.0 / 100.0).abs() < 1e-9);
        assert_eq!(finals_progress(None, Some(d("2026-12-10")), now), None);
        assert_eq!(
            finals_progress(Some(d("2026-12-10")), Some(d("2026-09-01")), now),
            None
        );
        assert_eq!(
            finals_progress(Some(d("2026-10-05")), Some(d("2026-12-10")), now),
            Some(0.0)
        );
    }

    #[test]
    fn week_helpers_are_monday_first() {
        let w = week_of(d("2026-11-19"));
        assert_eq!(w[0], d("2026-11-16"));
        assert_eq!(w[6], d("2026-11-22"));
        assert_eq!(week_range_label(&w), "NOV 16 – 22");
        assert_eq!(week_range_label(&week_of(d("2026-10-28"))), "OCT 26 – NOV 1");
        assert_eq!(week_chip(d("2026-11-25"), d("2026-11-19")), "Next week");
        assert_eq!(week_chip(d("2026-11-02"), d("2026-11-19")), "2 weeks ago");
        assert_eq!(long_today(d("2026-11-19")), "Thursday, November 19");
        assert_eq!(long_date(d("2026-12-10")), "Thursday, Dec 10");
    }
}
