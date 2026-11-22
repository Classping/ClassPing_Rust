//! The planner's records: classes, tasks and the profile.
//!
//! Mirrors `ClassItem`, `TaskItem` and `Profile` in the web's `lib/store.tsx`.
//! Only the fields the desktop uses so far are here; the rest arrive with the
//! features that need them, keeping the same names so backups and sync rows
//! map one to one.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};

/// Web fields the desktop doesn't use yet (instructor, credits, repeat, …),
/// kept exactly as they arrived so a backup restored here and exported again
/// loses nothing. Keys are the web's camelCase names.
pub type Extra = BTreeMap<String, serde_json::Value>;

/// A weekday, Monday = 0 through Sunday = 6: the app's one day convention.
///
/// A newtype rather than a bare `u8` so an out-of-range day (7, 255) can't be
/// built at all. `chrono` counts from Monday too, so converting is a lookup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u8", into = "u8")]
pub struct DayIndex(u8);

impl DayIndex {
    pub const MONDAY: Self = Self(0);
    pub const SUNDAY: Self = Self(6);

    /// `None` for anything outside 0..=6.
    pub fn new(index: u8) -> Option<Self> {
        (index <= 6).then_some(Self(index))
    }

    pub fn of(date: NaiveDate) -> Self {
        // `num_days_from_monday` is 0..=6 by definition, so this never fails.
        Self(date.weekday().num_days_from_monday() as u8)
    }

    pub fn get(self) -> u8 {
        self.0
    }

    pub fn is_weekend(self) -> bool {
        self.0 >= 5
    }

    pub fn short_name(self) -> &'static str {
        ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][usize::from(self.0)]
    }

    pub fn long_name(self) -> &'static str {
        [
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ][usize::from(self.0)]
    }
}

impl TryFrom<u8> for DayIndex {
    type Error = String;
    fn try_from(v: u8) -> Result<Self, Self::Error> {
        Self::new(v).ok_or_else(|| format!("day index {v} is outside 0..=6"))
    }
}

impl From<DayIndex> for u8 {
    fn from(d: DayIndex) -> u8 {
        d.0
    }
}

/// A class's colour, the student's choice per class (`lib/palette.ts`).
///
/// Stored as the same lowercase words the web and the database use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SubjectColor {
    Amber,
    #[default]
    Indigo,
    Coral,
    Teal,
    Pink,
    Violet,
    Mint,
    Ocean,
    Slate,
}

impl SubjectColor {
    pub const ALL: [Self; 9] = [
        Self::Amber,
        Self::Indigo,
        Self::Coral,
        Self::Teal,
        Self::Pink,
        Self::Violet,
        Self::Mint,
        Self::Ocean,
        Self::Slate,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Amber => "amber",
            Self::Indigo => "indigo",
            Self::Coral => "coral",
            Self::Teal => "teal",
            Self::Pink => "pink",
            Self::Violet => "violet",
            Self::Mint => "mint",
            Self::Ocean => "ocean",
            Self::Slate => "slate",
        }
    }

    /// Unknown words fall back to indigo, the web's default for a missing class.
    pub fn parse(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .unwrap_or_default()
    }

    /// Position in [`Self::ALL`]; the UI keeps its colour table in this order.
    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(1)
    }
}

/// One weekly time slot. Minutes from local midnight, `start < end < 1440`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClassMeeting {
    /// `"primary"` for the class's own days/start/end, anything else for extras.
    pub id: String,
    pub days: Vec<DayIndex>,
    pub start: u16,
    pub end: u16,
    pub room: Option<String>,
    /// "Lab", "Tutorial": optional, extra meetings only, up to 80 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClassItem {
    pub id: String,
    pub name: String,
    pub short: String,
    pub color: SubjectColor,
    pub days: Vec<DayIndex>,
    /// Minutes from midnight, 8:30 is 510.
    pub start: u16,
    pub end: u16,
    pub room: Option<String>,
    pub additional_meetings: Vec<ClassMeeting>,
    /// Minutes before class to remind.
    pub remind_before: u16,
    pub archived: bool,
    /// http(s) link to a live online session.
    pub meeting_url: Option<String>,
    /// Self-paced online: no meetings on purpose.
    pub async_online: bool,
    /// Epoch ms when moved to Recently Deleted; `None` while live.
    pub deleted_at: Option<i64>,
    pub extra: Extra,
}

impl ClassItem {
    /// A live, in-term class with the web's defaults for everything optional.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            short: String::new(),
            color: SubjectColor::default(),
            days: Vec::new(),
            start: 9 * 60,
            end: 10 * 60,
            room: None,
            additional_meetings: Vec::new(),
            remind_before: 10,
            archived: false,
            meeting_url: None,
            async_online: false,
            deleted_at: None,
            extra: Extra::new(),
        }
    }

    /// Shown on Today and the week strip: not archived and not deleted.
    pub fn is_active(&self) -> bool {
        !self.archived && self.deleted_at.is_none()
    }
}

/// What a task is. Absent on old rows, which means assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum TaskKind {
    #[default]
    Assignment,
    Quiz,
    Exam,
    /// A non-graded nudge ("bring goggles"), never on the Tonight list.
    Reminder,
}

impl TaskKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Assignment => "Assignment",
            Self::Quiz => "Quiz",
            Self::Exam => "Exam",
            Self::Reminder => "Reminder",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assignment => "assignment",
            Self::Quiz => "quiz",
            Self::Exam => "exam",
            Self::Reminder => "reminder",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "quiz" => Self::Quiz,
            "exam" => Self::Exam,
            "reminder" => Self::Reminder,
            _ => Self::Assignment,
        }
    }
}

/// What a graded item was (`GradeKind`). `None` on grades logged before the
/// web had the field; the title was the only clue then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GradeKind {
    Exam,
    Quiz,
    Assignment,
    Project,
}

impl GradeKind {
    pub const ALL: [Self; 4] = [Self::Exam, Self::Quiz, Self::Assignment, Self::Project];

    pub fn label(self) -> &'static str {
        match self {
            Self::Exam => "Exam",
            Self::Quiz => "Quiz",
            Self::Assignment => "Assignment",
            Self::Project => "Project",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exam => "exam",
            Self::Quiz => "quiz",
            Self::Assignment => "assignment",
            Self::Project => "project",
        }
    }

    /// The web's spelling, or `None` for anything else.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
}

/// A graded event belonging to a class (`GradeItem` in `lib/store.tsx`).
///
/// Numbers are `f64` because the web's are JavaScript numbers: a score of
/// 17.5 or a weight of 12.5 is ordinary. `date` stays the web's text, as a
/// note's does, so a backup round trip can't reshape it.
///
/// Serialises in the web's camelCase shape, with whole numbers written as
/// integers (`90`, not `90.0`) so a backup round trip stays identical. Read
/// stored or imported grades with `gpa::normalize_grades`, which is forgiving.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GradeItem {
    pub id: String,
    /// `""` when the class is unknown (the web's `class_id ?? ""`).
    pub class_id: String,
    pub title: String,
    /// Points earned. Above `max` is extra credit, not an error.
    #[serde(serialize_with = "js_number")]
    pub score: f64,
    /// Points possible. 0 makes the grade unusable for averages.
    #[serde(serialize_with = "js_number")]
    pub max: f64,
    /// Share of the class, in percent. 0 makes it unusable for averages.
    #[serde(serialize_with = "js_number")]
    pub weight: f64,
    /// ISO date of the graded event.
    pub date: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<GradeKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    /// The finished task this result answers. Device-only (the server has no
    /// column), in backups under iOS's `taskId`; see `device_fields`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

/// A number as JSON.stringify writes it: whole values without a fraction.
fn js_number<S: serde::Serializer>(n: &f64, s: S) -> Result<S::Ok, S::Error> {
    // Exactly representable integers only (|n| < 2^53), as JavaScript prints them.
    if n.fract() == 0.0 && n.abs() < 9_007_199_254_740_992.0 {
        s.serialize_i64(*n as i64)
    } else {
        s.serialize_f64(*n)
    }
}

impl GradeItem {
    pub fn new(id: impl Into<String>, class_id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            class_id: class_id.into(),
            title: title.into(),
            score: 0.0,
            max: 100.0,
            weight: 0.0,
            date: String::new(),
            kind: None,
            deleted_at: None,
            task_id: None,
        }
    }

    pub fn is_live(&self) -> bool {
        self.deleted_at.is_none()
    }
}

/// One line of a task's small checklist (`TaskSubtask` on the web).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subtask {
    pub id: String,
    pub title: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskItem {
    pub id: String,
    pub title: String,
    /// The class it belongs to, or `""` for an Inbox task.
    pub class_id: String,
    /// Local calendar day it's due. `None` means undated.
    pub due: Option<NaiveDate>,
    /// Local wall-clock time on that day. `None` means all-day.
    pub due_time: Option<NaiveTime>,
    pub done: bool,
    pub kind: TaskKind,
    /// Rough effort in whole minutes, 1..=1440.
    pub estimate_minutes: Option<u16>,
    /// The brief, what to bring, a page range.
    pub notes: Option<String>,
    pub subtasks: Vec<Subtask>,
    pub deleted_at: Option<i64>,
    pub extra: Extra,
}

impl TaskItem {
    pub fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            class_id: String::new(),
            due: None,
            due_time: None,
            done: false,
            kind: TaskKind::default(),
            estimate_minutes: None,
            notes: None,
            subtasks: Vec::new(),
            deleted_at: None,
            extra: Extra::new(),
        }
    }

    pub fn is_live(&self) -> bool {
        self.deleted_at.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
}

/// The app-wide accent: Baby Pink by default, Ocean as the switch (C-4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Pink,
    Ocean,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub username: String,
    pub theme: Theme,
    pub accent: Accent,
    /// How far ahead "Needs attention" looks: 3 or 4 days.
    pub attention_days: u8,
    pub term_start: Option<NaiveDate>,
    pub term_end: Option<NaiveDate>,
    pub finals_date: Option<NaiveDate>,
    /// Portable web profile keys the desktop doesn't edit yet (termName,
    /// gradeScale, …), carried through backups untouched.
    #[serde(default)]
    pub extra: Extra,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            username: String::new(),
            theme: Theme::default(),
            accent: Accent::default(),
            attention_days: 3,
            term_start: None,
            term_end: None,
            finals_date: None,
            extra: Extra::new(),
        }
    }
}

impl Profile {
    /// "kelvin.wilch" greets as "kelvin", the same split the web uses.
    pub fn first_name(&self) -> &str {
        self.username
            .split(['.', ' ', '_', '-'])
            .find(|s| !s.is_empty())
            .unwrap_or(&self.username)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn day_index_rejects_out_of_range() {
        assert!(DayIndex::new(6).is_some());
        assert!(DayIndex::new(7).is_none());
        assert!(serde_json::from_str::<DayIndex>("9").is_err());
    }

    #[test]
    fn day_index_is_monday_first() {
        let monday = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        let sunday = NaiveDate::from_ymd_opt(2026, 11, 22).unwrap();
        assert_eq!(DayIndex::of(monday), DayIndex::MONDAY);
        assert_eq!(DayIndex::of(sunday), DayIndex::SUNDAY);
        assert!(DayIndex::SUNDAY.is_weekend());
    }

    #[test]
    fn subject_colour_round_trips_and_defaults() {
        for c in SubjectColor::ALL {
            assert_eq!(SubjectColor::parse(c.as_str()), c);
        }
        assert_eq!(SubjectColor::parse("neon"), SubjectColor::Indigo);
    }

    #[test]
    fn first_name_splits_like_the_web() {
        let mut p = Profile {
            username: "kelvin.wilch".into(),
            ..Profile::default()
        };
        assert_eq!(p.first_name(), "kelvin");
        p.username = "Kelvin Wilch".into();
        assert_eq!(p.first_name(), "Kelvin");
        p.username = String::new();
        assert_eq!(p.first_name(), "");
    }
}
