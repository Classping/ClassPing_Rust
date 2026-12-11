//! This computer's time zone, for the few rules that need real instants
//! (`domain::local_time`). The only other clock read is `main.rs`'s `now()`.

use chrono::{DateTime, Duration, Local, LocalResult, NaiveDateTime, TimeZone};
use classping_domain::local_time::LocalTime;

pub fn to_local(ms: i64) -> NaiveDateTime {
    DateTime::from_timestamp_millis(ms)
        .unwrap_or_default()
        .with_timezone(&Local)
        .naive_local()
}

/// A wall time as an instant. The hour a clock change repeats means its first
/// pass; the hour one skips moves forward, as java.time and iOS do.
pub fn to_ms(t: NaiveDateTime) -> i64 {
    match Local.from_local_datetime(&t) {
        LocalResult::Single(at) | LocalResult::Ambiguous(at, _) => at.timestamp_millis(),
        LocalResult::None => Local
            .from_local_datetime(&(t + Duration::hours(1)))
            .earliest()
            .map_or(0, |at| at.timestamp_millis()),
    }
}

pub const LOCAL: LocalTime<'static> = LocalTime {
    to_local: &to_local,
    to_ms: &to_ms,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_there_and_back() {
        let ms = 1_793_188_800_000;
        assert_eq!(to_ms(to_local(ms)), ms);
    }
}
