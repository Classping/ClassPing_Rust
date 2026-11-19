//! The semester window. Port of `isWithinTerm` and `termProgress` in the web's
//! `lib/time.ts`.
//!
//! A timetable only exists inside its semester. The dates *bound* a schedule
//! and must never hide one by accident, so a half-set or inverted term counts
//! as "no limit" on that side.

use chrono::NaiveDate;

/// True when the term isn't set, or for whichever half is set. An inverted
/// range (end before start) is a typo and is ignored.
pub fn is_within_term(start: Option<NaiveDate>, end: Option<NaiveDate>, day: NaiveDate) -> bool {
    if let (Some(s), Some(e)) = (start, end)
        && e < s
    {
        return true;
    }
    start.is_none_or(|s| day >= s) && end.is_none_or(|e| day <= e)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Before,
    During,
    After,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TermProgress {
    pub phase: Phase,
    /// Whole days in the term, both ends included.
    pub total_days: i64,
    pub elapsed_days: i64,
    pub remaining_days: i64,
    /// 0..=1 for a progress bar.
    pub fraction: f64,
    /// 1-based teaching week, clamped to the term.
    pub week: i64,
    pub total_weeks: i64,
}

/// `None` unless both dates are set and the right way round.
pub fn term_progress(
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    today: NaiveDate,
) -> Option<TermProgress> {
    let (s, e) = (start?, end?);
    if e < s {
        return None;
    }
    let total_days = (e - s).num_days() + 1;
    let total_weeks = (total_days + 6) / 7;
    let since = (today - s).num_days();
    let clamp = |v: i64| v.clamp(0, total_days);
    let elapsed_days = clamp(since + 1);
    let phase = if today < s {
        Phase::Before
    } else if today > e {
        Phase::After
    } else {
        Phase::During
    };
    Some(TermProgress {
        phase,
        total_days,
        elapsed_days,
        remaining_days: clamp((e - today).num_days() + 1),
        fraction: elapsed_days as f64 / total_days as f64,
        week: (since.div_euclid(7) + 1).clamp(1, total_weeks),
        total_weeks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::parse_date;

    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    #[test]
    fn unset_or_half_set_terms_never_hide_the_timetable() {
        assert!(is_within_term(None, None, d("2026-01-01")));
        assert!(is_within_term(Some(d("2026-09-01")), None, d("2027-06-01")));
        assert!(!is_within_term(Some(d("2026-09-01")), None, d("2026-08-31")));
        assert!(!is_within_term(None, Some(d("2026-12-15")), d("2026-12-16")));
        // Inverted is a typo, not an empty term.
        assert!(is_within_term(
            Some(d("2026-12-15")),
            Some(d("2026-09-01")),
            d("2030-01-01")
        ));
    }

    #[test]
    fn progress_counts_inclusive_days_and_weeks() {
        let p = term_progress(Some(d("2026-09-01")), Some(d("2026-09-14")), d("2026-09-08")).unwrap();
        assert_eq!(p.phase, Phase::During);
        assert_eq!(p.total_days, 14);
        assert_eq!(p.elapsed_days, 8);
        assert_eq!(p.remaining_days, 7);
        assert_eq!(p.week, 2);
        assert_eq!(p.total_weeks, 2);

        let before = term_progress(Some(d("2026-09-01")), Some(d("2026-09-14")), d("2026-08-01")).unwrap();
        assert_eq!(before.phase, Phase::Before);
        assert_eq!(before.elapsed_days, 0);
        assert_eq!(before.week, 1);

        assert!(term_progress(Some(d("2026-09-14")), Some(d("2026-09-01")), d("2026-09-08")).is_none());
    }
}
