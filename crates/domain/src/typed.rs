//! Dates and times as a student types them into a text field.
//!
//! The web gets `<input type="time">` and `<input type="date">` for free; the
//! desktop's fields are plain text, so this is the one place that decides what
//! "9:30 pm" means. Anything it can't read is `None`, never a guess, the same
//! rule as `makeDeadline` in `lib/deadline.ts`.

use chrono::{Days, NaiveDate, NaiveTime, Timelike};

use crate::deadline::parse_date;

/// "9:30", "09:30", "21:30", "9:30 pm", "9pm", "12 am". Minutes from midnight.
pub fn parse_clock(raw: &str) -> Option<u16> {
    let s = raw.trim().to_ascii_lowercase().replace(' ', "");
    let (body, meridiem) = if let Some(b) = s.strip_suffix("am") {
        (b, Some(false))
    } else if let Some(b) = s.strip_suffix("pm") {
        (b, Some(true))
    } else {
        (s.as_str(), None)
    };
    let (h, m) = match body.split_once(':') {
        Some((h, m)) if m.len() == 2 => (h, m),
        Some(_) => return None,
        None if meridiem.is_some() => (body, "00"),
        None => return None,
    };
    if h.is_empty() || h.len() > 2 || !h.bytes().chain(m.bytes()).all(|c| c.is_ascii_digit()) {
        return None;
    }
    let (mut h, m): (u16, u16) = (h.parse().ok()?, m.parse().ok()?);
    if m > 59 {
        return None;
    }
    match meridiem {
        Some(pm) => {
            if !(1..=12).contains(&h) {
                return None;
            }
            h = h % 12 + if pm { 12 } else { 0 };
        }
        None if h > 23 => return None,
        None => {}
    }
    Some(h * 60 + m)
}

/// What the field shows for a stored time: "09:30".
pub fn clock_text(mins: u16) -> String {
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

pub fn time_of(mins: u16) -> Option<NaiveTime> {
    NaiveTime::from_hms_opt(u32::from(mins / 60), u32::from(mins % 60), 0)
}

pub fn minutes_of(t: NaiveTime) -> u16 {
    (t.hour() * 60 + t.minute()) as u16
}

/// "2026-11-20", or the words a student actually types: "today", "tomorrow".
pub fn parse_day(raw: &str, today: NaiveDate) -> Option<NaiveDate> {
    let s = raw.trim().to_ascii_lowercase();
    match s.as_str() {
        "today" => Some(today),
        "tomorrow" => today.checked_add_days(Days::new(1)),
        _ => parse_date(&s),
    }
}

pub fn day_text(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ways_people_type_a_time() {
        assert_eq!(parse_clock("9:30"), Some(570));
        assert_eq!(parse_clock("09:30"), Some(570));
        assert_eq!(parse_clock("21:30"), Some(1290));
        assert_eq!(parse_clock("9:30 pm"), Some(1290));
        assert_eq!(parse_clock("9PM"), Some(1260));
        assert_eq!(parse_clock("12 am"), Some(0));
        assert_eq!(parse_clock("12:15pm"), Some(735));
        assert_eq!(clock_text(570), "09:30");
    }

    #[test]
    fn refuses_rather_than_guessing() {
        for bad in [
            "", "9", "930", "24:00", "9:60", "13pm", "0am", "9:3", "nine", "1:2:3",
        ] {
            assert_eq!(parse_clock(bad), None, "{bad}");
        }
    }

    #[test]
    fn days_by_date_or_by_word() {
        let today = NaiveDate::from_ymd_opt(2026, 11, 19).unwrap();
        assert_eq!(parse_day("today", today), Some(today));
        assert_eq!(
            parse_day(" Tomorrow ", today).map(day_text).as_deref(),
            Some("2026-11-20")
        );
        assert_eq!(parse_day("2026-02-31", today), None);
        assert_eq!(parse_day("next week", today), None);
    }
}
