//! The class list and the Add/Edit class sheet, as plain data and edits.
//!
//! The rules (what's valid, what a save writes) are in
//! `classping_domain::class_form`; this module only says how the draft looks
//! on screen and applies one change from the sheet to it. `main.rs` copies
//! the views into Slint's generated types.

use classping_domain::class_form::{CHECKINS, ClassDraft, FORMATS, default_short, remind_choices};
use classping_domain::initials::class_initials;
use classping_domain::meetings::{MAX_MEETINGS, meeting_summary};
use classping_domain::{ClassItem, SubjectColor};

fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
    items
        .iter()
        .map(|(id, l)| ((*id).to_owned(), (*l).to_owned()))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingView {
    pub title: String,
    pub extra: bool,
    pub label: String,
    pub days: [bool; 7],
    pub start: String,
    pub end: String,
    pub room: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorView {
    pub title: String,
    pub editing: bool,
    pub name: String,
    pub short: String,
    pub short_hint: String,
    pub color: usize,
    pub unscheduled: bool,
    pub async_online: bool,
    pub meeting_url: String,
    pub meetings: Vec<MeetingView>,
    pub can_add_meeting: bool,
    pub remind: u16,
    pub remind_choices: Vec<u16>,
    pub archived: bool,
    pub alarm: bool,
    pub instructor: String,
    pub credits: String,
    pub notes: String,
    pub formats: Vec<(String, String)>,
    pub modality: String,
    pub checkins: Vec<(String, String)>,
    pub checkin: String,
    pub checkin_time: String,
    /// "Biology added. Ready for the next class."
    pub added: String,
    pub error: String,
}

/// The class editor's open state: the draft, which class (if any) it edits,
/// and the last save's problem.
#[derive(Debug, Clone)]
pub struct Editor {
    pub draft: ClassDraft,
    pub editing: Option<String>,
    /// The last class "Save & add another" saved.
    pub added: Option<String>,
    pub error: String,
}

impl Default for Editor {
    fn default() -> Self {
        Self::new_class()
    }
}

impl Editor {
    pub fn new_class() -> Self {
        Self {
            draft: ClassDraft::blank(),
            editing: None,
            added: None,
            error: String::new(),
        }
    }

    pub fn edit(c: &ClassItem) -> Self {
        Self {
            draft: ClassDraft::from_class(c),
            editing: Some(c.id.clone()),
            added: None,
            error: String::new(),
        }
    }

    /// After "Save & add another": a timetable is typed one class after
    /// another, so only the reminder choice carries over.
    pub fn next(&mut self) {
        let mut draft = ClassDraft::blank();
        draft.remind_before = self.draft.remind_before;
        draft.alarm = self.draft.alarm;
        self.added = Some(self.draft.name.trim().to_owned());
        self.draft = draft;
        self.error.clear();
    }

    pub fn view(&self) -> EditorView {
        let d = &self.draft;
        let many = d.meetings.len() > 1;
        EditorView {
            title: if self.editing.is_some() {
                "Edit class"
            } else {
                "New class"
            }
            .into(),
            editing: self.editing.is_some(),
            name: d.name.clone(),
            short: d.short.clone(),
            short_hint: match default_short(&d.name) {
                s if s.is_empty() => "BIO".into(),
                s => s,
            },
            color: d.color.index(),
            unscheduled: d.unscheduled,
            async_online: d.async_online,
            meeting_url: d.meeting_url.clone(),
            meetings: d
                .meetings
                .iter()
                .enumerate()
                .map(|(i, m)| MeetingView {
                    // The web's legend: one question, or numbered meetings.
                    title: if many {
                        if i == 0 {
                            "Meeting 1 · main".into()
                        } else {
                            format!("Meeting {}", i + 1)
                        }
                    } else {
                        "When does this class meet?".into()
                    },
                    extra: i > 0,
                    label: m.label.clone(),
                    days: m.days,
                    start: m.start.clone(),
                    end: m.end.clone(),
                    room: m.room.clone(),
                })
                .collect(),
            can_add_meeting: d.meetings.len() < MAX_MEETINGS,
            remind: d.remind_before,
            remind_choices: remind_choices(d.remind_before),
            archived: d.archived,
            alarm: d.alarm,
            instructor: d.instructor.clone(),
            credits: d.credits.clone(),
            notes: d.notes.clone(),
            formats: pairs(&FORMATS),
            modality: d.modality.clone(),
            checkins: CHECKINS
                .iter()
                .map(|(n, l)| (n.to_string(), (*l).to_owned()))
                .collect(),
            checkin: d.checkin_every.to_string(),
            checkin_time: d.checkin_time.clone(),
            added: self
                .added
                .as_ref()
                .map(|n| format!("{n} added. Ready for the next class."))
                .unwrap_or_default(),
            error: self.error.clone(),
        }
    }

    /// A typed field. Returns nothing to redraw: the text field already shows it.
    pub fn set_text(&mut self, field: &str, value: &str) {
        let d = &mut self.draft;
        match field {
            "name" => d.name = value.into(),
            "short" => d.short = value.into(),
            "meeting-url" => d.meeting_url = value.into(),
            "instructor" => d.instructor = value.into(),
            "credits" => d.credits = value.into(),
            "notes" => d.notes = value.chars().take(1000).collect(),
            "checkin-time" => d.checkin_time = value.into(),
            _ => {}
        }
    }

    pub fn set_meeting_text(&mut self, index: usize, field: &str, value: &str) {
        let Some(m) = self.draft.meetings.get_mut(index) else {
            return;
        };
        match field {
            "start" => m.start = value.into(),
            "end" => m.end = value.into(),
            "room" => m.room = value.into(),
            "label" => m.label = value.into(),
            _ => {}
        }
    }

    pub fn toggle(&mut self, field: &str) {
        let d = &mut self.draft;
        match field {
            "unscheduled" => d.unscheduled = !d.unscheduled,
            "async-online" => d.async_online = !d.async_online,
            "archived" => d.archived = !d.archived,
            "alarm" => d.alarm = !d.alarm,
            _ => {}
        }
    }

    /// A chip tap: the class format or the check-in rhythm.
    pub fn pick(&mut self, field: &str, id: &str) {
        match field {
            "modality" => self.draft.modality = id.into(),
            "checkin" => self.draft.checkin_every = id.parse().unwrap_or(0),
            _ => {}
        }
    }

    pub fn toggle_day(&mut self, index: usize, day: usize) {
        if let Some(on) = self
            .draft
            .meetings
            .get_mut(index)
            .and_then(|m| m.days.get_mut(day))
        {
            *on = !*on;
        }
    }

    pub fn set_color(&mut self, index: usize) {
        if let Some(c) = SubjectColor::ALL.get(index) {
            self.draft.color = *c;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub name: String,
    pub initials: String,
    pub color: usize,
    pub summary: String,
    pub archived: bool,
}

/// Live classes for the list, (active, archived), each by name. Deleted ones
/// live in Recently Deleted instead.
pub fn cards(classes: &[ClassItem]) -> (Vec<Card>, Vec<Card>) {
    let card = |c: &ClassItem| Card {
        id: c.id.clone(),
        name: c.name.clone(),
        // The same badge Today draws for this class.
        initials: class_initials(&c.name),
        color: c.color.index(),
        summary: meeting_summary(c),
        archived: c.archived,
    };
    let mut live: Vec<&ClassItem> = classes.iter().filter(|c| c.deleted_at.is_none()).collect();
    live.sort_by_key(|c| c.name.to_lowercase());
    let (archived, active): (Vec<&ClassItem>, Vec<&ClassItem>) = live.into_iter().partition(|c| c.archived);
    (
        active.into_iter().map(card).collect(),
        archived.into_iter().map(card).collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_meeting_asks_a_question_many_are_numbered() {
        let mut e = Editor::new_class();
        assert_eq!(e.view().meetings[0].title, "When does this class meet?");
        assert_eq!(e.view().title, "New class");
        e.draft.add_meeting("lab");
        let v = e.view();
        assert_eq!(v.meetings[1].title, "Meeting 2");
        assert!(v.meetings[1].extra && !v.meetings[0].extra);
    }

    #[test]
    fn edits_land_in_the_draft() {
        let mut e = Editor::new_class();
        e.set_text("name", "Chemistry");
        e.set_meeting_text(0, "start", "8:30");
        e.toggle_day(0, 4);
        e.toggle_day(9, 9); // out of range: ignored, not a panic
        e.set_color(3);
        e.toggle("unscheduled");
        let v = e.view();
        assert_eq!(v.name, "Chemistry");
        assert_eq!(v.short_hint, "Chemi");
        assert_eq!(v.meetings[0].start, "8:30");
        assert!(v.meetings[0].days[4]);
        assert_eq!(v.color, 3);
        assert!(v.unscheduled);
    }

    #[test]
    fn list_splits_archived_and_hides_deleted() {
        let mut a = ClassItem::new("a", "Zoology");
        a.archived = true;
        let b = ClassItem::new("b", "art history");
        let mut gone = ClassItem::new("c", "Gone");
        gone.deleted_at = Some(1);
        let (active, archived) = cards(&[a, b, gone]);
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].initials, class_initials("art history"));
        assert_eq!(active[0].summary, "No set schedule yet");
        assert_eq!(archived[0].name, "Zoology");
    }
}
