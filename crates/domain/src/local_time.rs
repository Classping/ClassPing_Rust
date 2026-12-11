//! Wall clock ↔ instant, for the few rules that need both.
//!
//! Deadlines are local wall-clock values and most rules never leave them. A
//! study block or a "remind me at 6" is different: it's a real moment, and a
//! daylight-saving change between two wall clocks makes a difference of real
//! minutes. The domain never reads the computer's time zone, so the app hands
//! over the two conversions (and tests hand over a fixed zone).

use chrono::{NaiveDateTime, NaiveTime};

/// The app's time zone, as two functions over epoch milliseconds.
#[derive(Clone, Copy)]
pub struct LocalTime<'a> {
    pub to_local: &'a dyn Fn(i64) -> NaiveDateTime,
    /// A wall time that doesn't exist (a spring-forward gap) maps forward,
    /// as java.time and iOS do.
    pub to_ms: &'a dyn Fn(NaiveDateTime) -> i64,
}

impl LocalTime<'_> {
    /// `minute` past midnight of `day`; 1440 is the next local midnight.
    pub fn at_minute(&self, day: chrono::NaiveDate, minute: i64) -> i64 {
        let midnight = day.and_time(NaiveTime::MIN);
        (self.to_ms)(midnight + chrono::Duration::minutes(minute))
    }
}

/// Tests: UTC, and New York's two 2026 offsets with real changeover days.
#[cfg(test)]
pub(crate) mod zones {
    use super::*;
    use chrono::{DateTime, Duration, NaiveDate};

    pub fn utc_local(ms: i64) -> NaiveDateTime {
        DateTime::from_timestamp_millis(ms).unwrap().naive_utc()
    }
    pub fn utc_ms(t: NaiveDateTime) -> i64 {
        t.and_utc().timestamp_millis()
    }
    pub const UTC: LocalTime<'static> = LocalTime {
        to_local: &utc_local,
        to_ms: &utc_ms,
    };

    fn d(y: i32, m: u32, day: u32, h: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, day)
            .unwrap()
            .and_hms_opt(h, 0, 0)
            .unwrap()
    }
    /// EDT runs from 2026-03-08 07:00Z to 2026-11-01 06:00Z.
    pub fn ny_local(ms: i64) -> NaiveDateTime {
        let utc = utc_local(ms);
        let edt = utc >= d(2026, 3, 8, 7) && utc < d(2026, 11, 1, 6);
        utc - Duration::hours(if edt { 4 } else { 5 })
    }
    pub fn ny_ms(t: NaiveDateTime) -> i64 {
        let edt = t >= d(2026, 3, 8, 3) && t < d(2026, 11, 1, 2);
        // The missing hour (02:00–03:00 on Mar 8) moves forward.
        utc_ms(t + Duration::hours(if edt { 4 } else { 5 }))
    }
    pub const NEW_YORK: LocalTime<'static> = LocalTime {
        to_local: &ny_local,
        to_ms: &ny_ms,
    };
}

#[cfg(test)]
mod tests {
    use super::zones::*;
    use chrono::NaiveDate;

    #[test]
    fn wall_clock_times_resolve_across_dst() {
        let iso = |ms: i64| utc_local(ms).format("%Y-%m-%dT%H:%MZ").to_string();
        let day = |m, d| NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        assert_eq!(iso(NEW_YORK.at_minute(day(3, 8), 540)), "2026-03-08T13:00Z");
        assert_eq!(iso(NEW_YORK.at_minute(day(3, 7), 540)), "2026-03-07T14:00Z");
        assert_eq!(iso(NEW_YORK.at_minute(day(3, 8), 150)), "2026-03-08T07:30Z");
        assert_eq!(
            NEW_YORK.at_minute(day(3, 8), 1440),
            NEW_YORK.at_minute(day(3, 9), 0)
        );
    }
}
