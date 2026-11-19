//! Recurring task rules (web contract: `lib/store.tsx`, setTaskDone).
use chrono::{Datelike, NaiveDate};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Weekly,
    Monthly,
}

/// Compute the next occurrence, respecting the inclusive repeat-until date.
pub fn next_due(current: NaiveDate, repeat: Repeat, repeat_until: Option<NaiveDate>) -> Option<NaiveDate> {
    let next = match repeat {
        Repeat::Weekly => current.checked_add_days(chrono::Days::new(7))?,
        Repeat::Monthly => {
            let month = current.month0() + 1;
            let year = current.year() + (month / 12) as i32;
            let month = month % 12 + 1;
            let day = current.day().min(days_in_month(year, month));
            NaiveDate::from_ymd_opt(year, month, day)?
        }
    };
    repeat_until.is_none_or(|end| next <= end).then_some(next)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    let (year, month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(year, month, 1)
        .unwrap_or(NaiveDate::MAX)
        .pred_opt()
        .unwrap_or(NaiveDate::MAX)
        .day()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn monthly_clamps_end_of_month_and_honors_repeat_until() {
        let d = NaiveDate::from_ymd_opt(2026, 1, 31).unwrap();
        assert_eq!(
            next_due(d, Repeat::Monthly, None),
            NaiveDate::from_ymd_opt(2026, 2, 28)
        );
        assert_eq!(
            next_due(
                d,
                Repeat::Monthly,
                Some(NaiveDate::from_ymd_opt(2026, 2, 27).unwrap())
            ),
            None
        );
    }
}
