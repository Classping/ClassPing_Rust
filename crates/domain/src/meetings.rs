//! A class's weekly meetings, and what's next on the timetable.
//!
//! Port of the web's `lib/class-meetings.ts`. A class has a primary slot (its
//! own days/start/end/room) plus optional extra meetings, such as a lab on
//! Thursday. Screens work with *meetings*, each carrying its class.

use chrono::{Days, NaiveDate, NaiveDateTime, Timelike};

use crate::model::{ClassItem, ClassMeeting, DayIndex};

pub const MAX_MEETINGS: usize = 20;

/// One slot on the timetable, borrowed from its class.
#[derive(Debug, Clone, PartialEq)]
pub struct Meeting<'a> {
    pub class: &'a ClassItem,
    /// `"primary"` or the extra meeting's id.
    pub meeting_id: &'a str,
    pub days: &'a [DayIndex],
    pub start: u16,
    pub end: u16,
    pub room: Option<&'a str>,
}

impl Meeting<'_> {
    /// The web's `meetingKey`: old primary keys stay the bare class id.
    pub fn key(&self) -> String {
        if self.meeting_id == "primary" {
            self.class.id.clone()
        } else {
            format!("{}:{}", self.class.id, self.meeting_id)
        }
    }

    pub fn meets_on(&self, day: DayIndex) -> bool {
        self.days.contains(&day)
    }
}

/// The same checks as `validMeeting`: days 0..=6 without repeats, a real span.
pub fn valid_meeting(m: &ClassMeeting) -> bool {
    let id_ok =
        !m.id.is_empty() && m.id.len() <= 80 && m.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    let mut days: Vec<u8> = m.days.iter().map(|d| d.get()).collect();
    days.sort_unstable();
    days.dedup();
    id_ok
        && !m.days.is_empty()
        && days.len() == m.days.len()
        && m.end < 1440
        && m.end > m.start
        && m.room.as_ref().is_none_or(|r| r.chars().count() <= 200)
}

/// Extra meetings are used only when *all* of them are valid, as on the web:
/// one corrupt row must not half-apply.
fn valid_extras(extras: &[ClassMeeting]) -> bool {
    let mut ids: Vec<&str> = extras.iter().map(|m| m.id.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    extras.len() < MAX_MEETINGS
        && ids.len() == extras.len()
        && extras.iter().all(|m| m.id != "primary" && valid_meeting(m))
}

/// Every meeting of one class, primary first.
pub fn class_meetings(c: &ClassItem) -> Vec<Meeting<'_>> {
    let primary = Meeting {
        class: c,
        meeting_id: "primary",
        days: &c.days,
        start: c.start,
        end: c.end,
        room: c.room.as_deref(),
    };
    let extras: &[ClassMeeting] = if valid_extras(&c.additional_meetings) {
        &c.additional_meetings
    } else {
        &[]
    };
    let extras = extras.iter().map(|m| Meeting {
        class: c,
        meeting_id: &m.id,
        days: &m.days,
        start: m.start,
        end: m.end,
        room: m.room.as_deref(),
    });
    std::iter::once(primary).chain(extras).collect()
}

pub fn expand<'a>(classes: impl IntoIterator<Item = &'a ClassItem>) -> Vec<Meeting<'a>> {
    classes.into_iter().flat_map(class_meetings).collect()
}

/// A subject added before its timetable was known: no meeting has days.
pub fn is_unscheduled(c: &ClassItem) -> bool {
    class_meetings(c).iter().all(|m| m.days.is_empty())
}

/// The meetings on one calendar day, earliest first.
pub fn meetings_on<'a>(meetings: &[Meeting<'a>], day: NaiveDate) -> Vec<Meeting<'a>> {
    let dow = DayIndex::of(day);
    let mut out: Vec<Meeting<'a>> = meetings.iter().filter(|m| m.meets_on(dow)).cloned().collect();
    out.sort_by_key(|m| m.start);
    out
}

/// The next meeting to start after `from`, looking up to a week ahead.
///
/// `in_term` drops days outside the semester: a class doesn't meet before its
/// term starts.
pub fn next_meeting<'a>(
    meetings: &[Meeting<'a>],
    from: NaiveDateTime,
    in_term: impl Fn(NaiveDate) -> bool,
) -> Option<(Meeting<'a>, NaiveDate)> {
    let from_min = (from.hour() * 60 + from.minute()) as u16;
    (0..=7u64).find_map(|ahead| {
        let date = from.date().checked_add_days(Days::new(ahead))?;
        if !in_term(date) {
            return None;
        }
        meetings_on(meetings, date)
            .into_iter()
            .find(|m| ahead > 0 || m.start > from_min)
            .map(|m| (m, date))
    })
}

/// A class that ended in the last half hour: Today asks "did it come with an
/// assignment?" (`justEndedClass` in `lib/store.tsx`).
pub fn just_ended<'a>(meetings: &[Meeting<'a>], now: NaiveDateTime) -> Option<Meeting<'a>> {
    let now_min = (now.hour() * 60 + now.minute()) as u16;
    meetings_on(meetings, now.date())
        .into_iter()
        .filter(|m| m.end <= now_min && now_min - m.end <= 30)
        .max_by_key(|m| m.end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(i: u8) -> DayIndex {
        DayIndex::new(i).unwrap()
    }

    fn class(id: &str, days: &[u8], start: u16, end: u16) -> ClassItem {
        ClassItem {
            days: days.iter().map(|i| d(*i)).collect(),
            start,
            end,
            ..ClassItem::new(id, id)
        }
    }

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn expands_valid_extra_meetings_only() {
        let mut c = class("bio", &[0], 540, 600);
        c.additional_meetings = vec![ClassMeeting {
            id: "lab".into(),
            days: vec![d(3)],
            start: 780,
            end: 900,
            room: Some("Lab 2".into()),
        }];
        let ms = class_meetings(&c);
        assert_eq!(ms.len(), 2);
        assert_eq!(ms[1].key(), "bio:lab");
        assert_eq!(ms[0].key(), "bio");

        // A duplicate day makes the whole extra list invalid.
        c.additional_meetings[0].days = vec![d(3), d(3)];
        assert_eq!(class_meetings(&c).len(), 1);
    }

    #[test]
    fn unscheduled_means_no_days_anywhere() {
        assert!(is_unscheduled(&class("x", &[], 0, 60)));
        assert!(!is_unscheduled(&class("x", &[2], 0, 60)));
    }

    #[test]
    fn next_meeting_skips_classes_already_started_today() {
        // 2026-11-16 is a Monday.
        let classes = [class("a", &[0], 540, 600), class("b", &[0, 2], 780, 840)];
        let ms = expand(&classes);
        let (m, date) = next_meeting(&ms, at("2026-11-16 10:00"), |_| true).unwrap();
        assert_eq!(m.class.id, "b");
        assert_eq!(date, at("2026-11-16 00:00").date());

        let (m, date) = next_meeting(&ms, at("2026-11-16 14:00"), |_| true).unwrap();
        assert_eq!(m.class.id, "b");
        assert_eq!(date.to_string(), "2026-11-18");
    }

    #[test]
    fn next_meeting_wraps_to_same_weekday_next_week() {
        let classes = [class("a", &[0], 540, 600)];
        let ms = expand(&classes);
        let (_, date) = next_meeting(&ms, at("2026-11-16 12:00"), |_| true).unwrap();
        assert_eq!(date.to_string(), "2026-11-23");
    }

    #[test]
    fn next_meeting_respects_the_term() {
        let classes = [class("a", &[0, 1, 2, 3, 4], 540, 600)];
        let ms = expand(&classes);
        assert!(next_meeting(&ms, at("2026-11-16 12:00"), |_| false).is_none());
    }

    #[test]
    fn just_ended_looks_back_thirty_minutes() {
        let classes = [class("a", &[0], 540, 600)];
        let ms = expand(&classes);
        assert!(just_ended(&ms, at("2026-11-16 10:20")).is_some());
        assert!(just_ended(&ms, at("2026-11-16 10:31")).is_none());
        assert!(just_ended(&ms, at("2026-11-16 09:59")).is_none());
    }
}
