//! Today's two task sections: what needs attention now, and what's coming up.
//!
//! Port of the web's `lib/attention.ts`. "Needs attention" is open work due
//! within the student's window (3 or 4 days), overdue work included. "Coming
//! up" is every other dated open task. Undated Inbox work is in neither: it has
//! no deadline to approach, and the Tasks screen holds it.

use chrono::NaiveDateTime;

use crate::deadline::{Deadline, compare_tasks, days_until};
use crate::model::TaskItem;

pub const DEFAULT_ATTENTION_DAYS: u8 = 3;

/// Only 3 and 4 are offered; anything else stored falls back to 3.
pub fn normalize_attention_days(v: u8) -> u8 {
    if v == 4 { 4 } else { DEFAULT_ATTENTION_DAYS }
}

#[derive(Debug, Default)]
pub struct Split<'a> {
    pub attention: Vec<&'a TaskItem>,
    pub upcoming: Vec<&'a TaskItem>,
}

/// Counted in calendar days, never hours: a task due at 09:00 four days out is
/// inside a four-day window all day long.
pub fn split_attention<'a>(tasks: &'a [TaskItem], now: NaiveDateTime, window: u8) -> Split<'a> {
    let mut split = Split::default();
    for t in tasks.iter().filter(|t| !t.done && t.is_live()) {
        let Some(days) = days_until(Deadline::of(t), now) else {
            continue;
        };
        // Today counts as day 0, so a 3-day window is today plus three more.
        if days <= i64::from(window) {
            split.attention.push(t);
        } else {
            split.upcoming.push(t);
        }
    }
    split.attention.sort_by(|a, b| compare_tasks(a, b));
    split.upcoming.sort_by(|a, b| compare_tasks(a, b));
    split
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::parse_date;

    fn task(id: &str, due: Option<&str>) -> TaskItem {
        TaskItem {
            due: due.and_then(parse_date),
            ..TaskItem::new(id, id)
        }
    }

    fn now() -> NaiveDateTime {
        NaiveDateTime::parse_from_str("2026-11-16 09:00", "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn splits_on_the_window_and_skips_undated_and_done() {
        let mut done = task("done", Some("2026-11-16"));
        done.done = true;
        let tasks = vec![
            task("late", Some("2026-11-10")),
            task("edge", Some("2026-11-19")),
            task("later", Some("2026-11-20")),
            task("inbox", None),
            done,
        ];
        let s = split_attention(&tasks, now(), 3);
        let ids = |v: &[&TaskItem]| v.iter().map(|t| t.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s.attention), ["late", "edge"]);
        assert_eq!(ids(&s.upcoming), ["later"]);

        let s4 = split_attention(&tasks, now(), 4);
        assert_eq!(ids(&s4.attention), ["late", "edge", "later"]);
    }

    #[test]
    fn deleted_tasks_are_left_out() {
        let mut t = task("gone", Some("2026-11-16"));
        t.deleted_at = Some(1);
        assert!(split_attention(&[t], now(), 3).attention.is_empty());
    }

    #[test]
    fn normalizes_the_window() {
        assert_eq!(normalize_attention_days(4), 4);
        assert_eq!(normalize_attention_days(7), 3);
    }
}
