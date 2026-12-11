//! The Add/Edit class form: what's typed, what it means, and what's wrong.
//!
//! Port of the save path in the web's `components/ClassForm.tsx` and
//! `components/MeetingFields.tsx`. The form holds text exactly as typed (a
//! [`ClassDraft`]); [`build`] turns it into a [`ClassItem`] or the first
//! problem, in the web's order and with the web's words.

use chrono::NaiveDate;
use serde_json::{Value, json};

use crate::grade_view::js_string;
use crate::meetings::meeting_error;
use crate::model::{ClassItem, ClassMeeting, DayIndex, SubjectColor};
use crate::online::{meeting_url_error, normalize_meeting_url};
use crate::paste_schedule::credits_json;
use crate::reminders::{DEFAULT_CHECKIN_TIME, normalize_checkin};
use crate::typed::{clock_text, day_text, parse_clock};

/// The "Remind me before class" choices (`[10, 15, 30, 60]`).
pub const REMIND_CHOICES: [u16; 4] = [10, 15, 30, 60];
/// A new class reminds 15 minutes ahead, as on the web.
pub const DEFAULT_REMIND: u16 = 15;
pub const MAX_LABEL: usize = 80;
/// Class formats (web `lib/class-format.ts`), and how they read.
pub const FORMATS: [(&str, &str); 4] = [
    ("", "Not specified"),
    ("inPerson", "In person"),
    ("online", "Online"),
    ("hybrid", "Hybrid"),
];
pub const CHECKINS: [(u8, &str); 4] = [
    (0, "Off"),
    (1, "Every day"),
    (2, "Every 2 days"),
    (3, "Every 3 days"),
];

fn text_of(c: &ClassItem, key: &str) -> String {
    c.extra
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// One meeting as the form holds it: days as seven toggles, times as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingDraft {
    pub id: String,
    pub days: [bool; 7],
    pub start: String,
    pub end: String,
    pub room: String,
    /// Extra meetings only ("Lab"); the main meeting has none.
    pub label: String,
}

impl MeetingDraft {
    /// `newMeeting`: no days yet, 10:00–11:00.
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            days: [false; 7],
            start: clock_text(600),
            end: clock_text(660),
            room: String::new(),
            label: String::new(),
        }
    }

    fn from_parts(m: &ClassMeeting) -> Self {
        let mut days = [false; 7];
        for d in &m.days {
            days[usize::from(d.get())] = true;
        }
        Self {
            id: m.id.clone(),
            days,
            start: clock_text(m.start),
            end: clock_text(m.end),
            room: m.room.clone().unwrap_or_default(),
            label: m.label.clone().unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassDraft {
    pub name: String,
    /// Empty means "work it out from the name".
    pub short: String,
    pub color: SubjectColor,
    /// Primary first. Never empty.
    pub meetings: Vec<MeetingDraft>,
    /// "Schedule not known yet": saved with no meeting days.
    pub unscheduled: bool,
    /// Fully online, self-paced: no meetings on purpose.
    pub async_online: bool,
    pub meeting_url: String,
    pub remind_before: u16,
    pub archived: bool,
    /// The pre-class reminder, on or off.
    pub alarm: bool,
    pub instructor: String,
    /// Credit hours as typed; empty means not set.
    pub credits: String,
    pub notes: String,
    /// `inPerson`, `online`, `hybrid`, or empty for not specified.
    pub modality: String,
    /// Self-paced: check in every 1, 2 or 3 days; 0 is off.
    pub checkin_every: u8,
    pub checkin_time: String,
}

impl ClassDraft {
    pub fn blank() -> Self {
        Self {
            name: String::new(),
            short: String::new(),
            color: SubjectColor::Indigo,
            meetings: vec![MeetingDraft::new("primary")],
            unscheduled: false,
            async_online: false,
            meeting_url: String::new(),
            remind_before: DEFAULT_REMIND,
            archived: false,
            alarm: true,
            instructor: String::new(),
            credits: String::new(),
            notes: String::new(),
            modality: String::new(),
            checkin_every: 0,
            checkin_time: clock_text(DEFAULT_CHECKIN_TIME),
        }
    }

    /// The form opened on an existing class.
    pub fn from_class(c: &ClassItem) -> Self {
        let primary = ClassMeeting {
            id: "primary".into(),
            days: c.days.clone(),
            start: c.start,
            end: c.end,
            room: c.room.clone(),
            label: None,
        };
        let meetings = std::iter::once(&primary)
            .chain(&c.additional_meetings)
            .map(MeetingDraft::from_parts)
            .collect();
        Self {
            name: c.name.clone(),
            short: c.short.clone(),
            color: c.color,
            meetings,
            unscheduled: crate::meetings::is_unscheduled(c) && !c.async_online,
            async_online: c.async_online,
            meeting_url: c.meeting_url.clone().unwrap_or_default(),
            remind_before: c.remind_before,
            archived: c.archived,
            alarm: c.extra.get("alarm").and_then(Value::as_bool).unwrap_or(true),
            instructor: text_of(c, "instructor"),
            credits: c
                .extra
                .get("credits")
                .and_then(Value::as_f64)
                .map(js_string)
                .unwrap_or_default(),
            notes: text_of(c, "notes"),
            modality: Some(text_of(c, "modality"))
                .filter(|m| FORMATS.iter().any(|(id, _)| id == m))
                .unwrap_or_default(),
            checkin_every: normalize_checkin(&c.extra).map_or(0, |x| x.every),
            checkin_time: clock_text(
                c.extra
                    .get("checkinTime")
                    .and_then(Value::as_u64)
                    .filter(|t| *t < 1440)
                    .map_or(DEFAULT_CHECKIN_TIME, |t| t as u16),
            ),
        }
    }

    pub fn add_meeting(&mut self, id: impl Into<String>) {
        if self.meetings.len() < crate::meetings::MAX_MEETINGS {
            self.meetings.push(MeetingDraft::new(id));
        }
    }

    /// Only extra meetings can go; the main one always stays.
    pub fn remove_meeting(&mut self, index: usize) {
        if index > 0 && index < self.meetings.len() {
            self.meetings.remove(index);
        }
    }

    /// Whether there are meetings to check and save.
    fn has_meetings(&self) -> bool {
        !(self.unscheduled || self.async_online)
    }
}

/// The reminder picker's options: the four presets, plus the class's own
/// value if it's something else (`new Set([10, 15, 30, 60, remind])`).
pub fn remind_choices(current: u16) -> Vec<u16> {
    let mut out = REMIND_CHOICES.to_vec();
    if !out.contains(&current) {
        out.push(current);
    }
    out
}

/// The badge text when none is typed: the first word, up to five letters.
pub fn default_short(name: &str) -> String {
    name.split_whitespace()
        .next()
        .unwrap_or("")
        .chars()
        .take(5)
        .collect()
}

fn trimmed(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Text times to minutes. Typed text can't be trusted, so a time that can't
/// be read is its own message before the web's meeting checks run.
fn to_meetings(drafts: &[MeetingDraft]) -> Result<Vec<ClassMeeting>, String> {
    drafts
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let (Some(start), Some(end)) = (parse_clock(&m.start), parse_clock(&m.end)) else {
                return Err(format!(
                    "Meeting {}: enter the start and end as times, like 09:00 or 2:30 pm.",
                    i + 1
                ));
            };
            let days = (0u8..7)
                .filter(|d| m.days[usize::from(*d)])
                .filter_map(DayIndex::new)
                .collect();
            Ok(ClassMeeting {
                id: m.id.clone(),
                days,
                start,
                end,
                room: trimmed(&m.room),
                label: if i == 0 { None } else { trimmed(&m.label) },
            })
        })
        .collect()
}

/// Save the form: the class to write, or the first thing to fix.
///
/// `existing` is the class being edited, so everything the form doesn't
/// show (deleted state, the web's extra fields) is kept as it was.
pub fn build(
    draft: &ClassDraft,
    existing: Option<&ClassItem>,
    new_id: &str,
    today: NaiveDate,
) -> Result<ClassItem, String> {
    let name = draft.name.trim();
    if name.is_empty() {
        return Err("Enter a class name.".into());
    }
    if let Some(e) = meeting_url_error(&draft.meeting_url) {
        return Err(e.into());
    }
    if let Some(m) = draft
        .meetings
        .iter()
        .skip(1)
        .find(|m| m.label.trim().chars().count() > MAX_LABEL)
    {
        return Err(format!(
            "Keep the label “{}” under {MAX_LABEL} characters.",
            m.label.trim()
        ));
    }
    let meetings = if draft.has_meetings() {
        let meetings = to_meetings(&draft.meetings)?;
        if let Some(e) = meeting_error(&meetings) {
            return Err(e);
        }
        meetings
    } else {
        // Times aren't checked for a class with no schedule, but keep what
        // was there so switching the box back on doesn't lose them.
        to_meetings(&draft.meetings[..1]).unwrap_or_default()
    };

    let credits = match draft.credits.trim() {
        "" => None,
        typed => match typed.parse::<f64>() {
            Ok(n) if n.is_finite() && n > 0.0 => Some(n),
            _ => return Err("Credit hours must be greater than zero, or left empty.".into()),
        },
    };
    let checkin = if draft.async_online && draft.checkin_every > 0 {
        let time = parse_clock(&draft.checkin_time).ok_or("Enter the check-in time like 18:00 or 6 pm.")?;
        Some((draft.checkin_every.min(3), time))
    } else {
        None
    };

    let mut c = existing.cloned().unwrap_or_else(|| ClassItem::new(new_id, name));
    c.name = name.to_string();
    c.short = trimmed(&draft.short).unwrap_or_else(|| default_short(name));
    c.color = draft.color;
    let (first, extras) = match meetings.split_first() {
        Some((f, rest)) => (Some(f.clone()), rest.to_vec()),
        None => (None, Vec::new()),
    };
    if let Some(f) = &first {
        c.start = f.start;
        c.end = f.end;
    }
    if draft.has_meetings() {
        let f = first.unwrap_or_else(|| ClassMeeting {
            id: "primary".into(),
            days: Vec::new(),
            start: c.start,
            end: c.end,
            room: None,
            label: None,
        });
        c.days = f.days;
        c.room = f.room;
        c.additional_meetings = extras;
    } else {
        c.days = Vec::new();
        c.room = None;
        c.additional_meetings = Vec::new();
    }
    c.meeting_url = normalize_meeting_url(&draft.meeting_url);
    c.async_online = draft.async_online;
    c.remind_before = draft.remind_before;
    c.archived = draft.archived;
    let mut put = |key: &str, value: Option<Value>| match value {
        Some(v) => {
            c.extra.insert(key.into(), v);
        }
        None => {
            c.extra.remove(key);
        }
    };
    put("alarm", Some(json!(draft.alarm)));
    put("instructor", trimmed(&draft.instructor).map(Value::from));
    put("credits", credits.map(credits_json));
    put("notes", trimmed(&draft.notes).map(Value::from));
    put("modality", trimmed(&draft.modality).map(Value::from));
    put("checkinEvery", checkin.map(|(every, _)| json!(every)));
    put("checkinTime", checkin.map(|(_, time)| json!(time)));
    if !draft.async_online {
        put("checkinAnchor", None);
    } else if checkin.is_some() && !c.extra.contains_key("checkinAnchor") {
        // The rhythm counts from the day it was first turned on.
        c.extra.insert("checkinAnchor".into(), json!(day_text(today)));
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 22).unwrap()
    }

    fn bio() -> ClassDraft {
        let mut d = ClassDraft::blank();
        d.name = "  Cell Biology  ".into();
        d.meetings[0].days[0] = true;
        d.meetings[0].days[2] = true;
        d.meetings[0].start = "9:00".into();
        d.meetings[0].end = "10:15".into();
        d.meetings[0].room = " Sci 204 ".into();
        d
    }

    #[test]
    fn a_new_class_starts_like_the_web() {
        let d = ClassDraft::blank();
        assert_eq!(d.meetings.len(), 1);
        assert_eq!(d.meetings[0].id, "primary");
        assert_eq!(
            (d.meetings[0].start.as_str(), d.meetings[0].end.as_str()),
            ("10:00", "11:00")
        );
        assert_eq!(d.remind_before, 15);
        assert_eq!(d.color, SubjectColor::Indigo);
    }

    #[test]
    fn saves_a_trimmed_class_with_a_derived_badge() {
        let c = build(&bio(), None, "new-id", day()).unwrap();
        assert_eq!(c.id, "new-id");
        assert_eq!(c.name, "Cell Biology");
        assert_eq!(c.short, "Cell");
        assert_eq!(c.days, vec![DayIndex::new(0).unwrap(), DayIndex::new(2).unwrap()]);
        assert_eq!((c.start, c.end), (540, 615));
        assert_eq!(c.room.as_deref(), Some("Sci 204"));
        assert_eq!(default_short("Mathematics II"), "Mathe");
    }

    #[test]
    fn errors_come_in_the_web_order() {
        let mut d = bio();
        d.name = "   ".into();
        d.meeting_url = "javascript:alert(1)".into();
        assert_eq!(build(&d, None, "x", day()).unwrap_err(), "Enter a class name.");
        d.name = "Bio".into();
        assert!(build(&d, None, "x", day()).unwrap_err().contains("meeting link"));
        d.meeting_url = "zoom.us/j/1".into();
        d.meetings[0].days = [false; 7];
        assert_eq!(
            build(&d, None, "x", day()).unwrap_err(),
            "Meeting 1: choose at least one day and an end time after the start time."
        );
        d.meetings[0].days[1] = true;
        d.meetings[0].end = "8:00".into();
        assert!(
            build(&d, None, "x", day())
                .unwrap_err()
                .starts_with("Meeting 1: choose")
        );
        d.meetings[0].end = "later".into();
        assert!(
            build(&d, None, "x", day())
                .unwrap_err()
                .starts_with("Meeting 1: enter the start and end")
        );
    }

    #[test]
    fn extra_meetings_keep_their_label_and_can_be_removed() {
        let mut d = bio();
        d.add_meeting("lab-1");
        d.meetings[1].days[3] = true;
        d.meetings[1].start = "1 pm".into();
        d.meetings[1].end = "3 pm".into();
        d.meetings[1].label = " Lab ".into();
        let c = build(&d, None, "x", day()).unwrap();
        assert_eq!(c.additional_meetings.len(), 1);
        assert_eq!(c.additional_meetings[0].label.as_deref(), Some("Lab"));
        assert_eq!(
            (c.additional_meetings[0].start, c.additional_meetings[0].end),
            (780, 900)
        );

        // Reopening shows the same meetings; the main one can't be removed.
        let mut again = ClassDraft::from_class(&c);
        assert_eq!(again.meetings.len(), 2);
        again.remove_meeting(0);
        assert_eq!(again.meetings.len(), 2);
        again.remove_meeting(1);
        assert_eq!(
            build(&again, Some(&c), "x", day()).unwrap().additional_meetings,
            vec![]
        );
    }

    #[test]
    fn no_schedule_and_online_classes_skip_meeting_checks() {
        let mut d = ClassDraft::blank();
        d.name = "Seminar".into();
        d.unscheduled = true;
        let c = build(&d, None, "x", day()).unwrap();
        assert!(c.days.is_empty() && c.additional_meetings.is_empty());
        assert!(ClassDraft::from_class(&c).unscheduled);

        d.unscheduled = false;
        d.async_online = true;
        d.meeting_url = "meet.google.com/abc".into();
        let c = build(&d, None, "x", day()).unwrap();
        assert!(c.async_online && c.days.is_empty());
        assert_eq!(c.meeting_url.as_deref(), Some("https://meet.google.com/abc"));
        let back = ClassDraft::from_class(&c);
        assert!(back.async_online && !back.unscheduled);
    }

    #[test]
    fn editing_keeps_what_the_form_does_not_show() {
        let mut existing = build(&bio(), None, "bio", day()).unwrap();
        existing
            .extra
            .insert("instructor".into(), serde_json::json!("Dr. Okafor"));
        let mut d = ClassDraft::from_class(&existing);
        d.short = "BIO".into();
        d.archived = true;
        d.color = SubjectColor::Teal;
        let c = build(&d, Some(&existing), "ignored", day()).unwrap();
        assert_eq!(c.id, "bio");
        assert_eq!(c.short, "BIO");
        assert!(c.archived);
        assert_eq!(c.extra["instructor"], "Dr. Okafor");
    }

    #[test]
    fn reminder_choices_include_an_unusual_saved_value() {
        assert_eq!(remind_choices(15), vec![10, 15, 30, 60]);
        assert_eq!(remind_choices(5), vec![10, 15, 30, 60, 5]);
    }

    #[test]
    fn details_round_trip_through_the_webs_keys_and_clear_when_emptied() {
        let mut d = bio();
        d.instructor = " Dr. Okafor ".into();
        d.credits = "1.5".into();
        d.notes = "Office hours Tue".into();
        d.modality = "hybrid".into();
        d.alarm = false;
        let c = build(&d, None, "id", day()).unwrap();
        assert_eq!(c.extra["instructor"], "Dr. Okafor");
        assert_eq!(c.extra["credits"], 1.5);
        assert_eq!(c.extra["alarm"], false);
        assert_eq!(c.extra["modality"], "hybrid");
        let mut back = ClassDraft::from_class(&c);
        assert_eq!(
            (back.instructor.as_str(), back.credits.as_str(), back.alarm),
            ("Dr. Okafor", "1.5", false)
        );
        back.instructor = "  ".into();
        back.credits.clear();
        back.modality.clear();
        let cleared = build(&back, Some(&c), "id", day()).unwrap();
        for key in ["instructor", "credits", "modality", "checkinEvery"] {
            assert!(!cleared.extra.contains_key(key), "{key}");
        }
        d.credits = "0".into();
        assert!(
            build(&d, None, "id", day())
                .unwrap_err()
                .starts_with("Credit hours")
        );
    }

    #[test]
    fn a_self_paced_class_checks_in_from_the_day_it_was_turned_on() {
        let mut d = bio();
        d.async_online = true;
        assert!(
            !build(&d, None, "id", day())
                .unwrap()
                .extra
                .contains_key("checkinEvery")
        );
        d.checkin_every = 2;
        d.checkin_time = "6:30 pm".into();
        let c = build(&d, None, "id", day()).unwrap();
        assert_eq!(c.extra["checkinEvery"], 2);
        assert_eq!(c.extra["checkinTime"], 1110);
        assert_eq!(c.extra["checkinAnchor"], "2026-11-22");
        // Editing later keeps the rhythm; leaving self-paced drops it.
        let later = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let mut back = ClassDraft::from_class(&c);
        assert_eq!((back.checkin_every, back.checkin_time.as_str()), (2, "18:30"));
        assert_eq!(
            build(&back, Some(&c), "id", later).unwrap().extra["checkinAnchor"],
            "2026-11-22"
        );
        back.async_online = false;
        back.unscheduled = true;
        let live = build(&back, Some(&c), "id", later).unwrap();
        assert!(!live.extra.contains_key("checkinAnchor") && !live.extra.contains_key("checkinEvery"));
        d.checkin_time = "soon".into();
        assert!(build(&d, None, "id", day()).is_err());
    }
}
