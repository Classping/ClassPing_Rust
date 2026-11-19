//! The Add/Edit task sheet, as plain data and edits.
//!
//! The rules are in `classping_domain::task_form`; this module says how the
//! draft looks on screen and applies one change from the sheet to it.

use chrono::NaiveDate;
use classping_domain::estimate::{ESTIMATE_PRESETS, format_estimate};
use classping_domain::task_form::{DUE_PRESETS, TaskDraft, title_hint};
use classping_domain::{ClassItem, TaskItem, TaskKind};

/// What a chip row offers: (id Rust understands, label).
pub type Choice = (String, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorView {
    pub heading: String,
    pub editing: bool,
    pub kind: String,
    pub kinds: Vec<Choice>,
    pub title: String,
    pub title_label: String,
    pub title_hint: String,
    pub class_id: String,
    pub classes: Vec<Choice>,
    pub presets: Vec<String>,
    pub preset: Option<usize>,
    pub due: String,
    pub due_time: String,
    pub show_estimate: bool,
    pub estimates: Vec<Choice>,
    pub estimate: String,
    pub notes: String,
    pub subtasks: Vec<(String, bool)>,
    pub subtask_count: String,
    pub error: String,
}

const KINDS: [TaskKind; 4] = [
    TaskKind::Assignment,
    TaskKind::Quiz,
    TaskKind::Exam,
    TaskKind::Reminder,
];

#[derive(Debug, Clone)]
pub struct Editor {
    pub draft: TaskDraft,
    pub editing: Option<String>,
    pub error: String,
}

impl Editor {
    pub fn new_task(kind: TaskKind, today: NaiveDate) -> Self {
        Self {
            draft: TaskDraft::blank(kind, "", today),
            editing: None,
            error: String::new(),
        }
    }

    pub fn edit(t: &TaskItem) -> Self {
        Self {
            draft: TaskDraft::from_task(t),
            editing: Some(t.id.clone()),
            error: String::new(),
        }
    }

    pub fn view(&self, classes: &[ClassItem], today: NaiveDate) -> EditorView {
        let d = &self.draft;
        let mut class_choices: Vec<Choice> = vec![(String::new(), "Inbox".into())];
        // Active classes, plus the task's own class even if it's archived, so
        // an edit never silently moves work to the Inbox.
        class_choices.extend(
            classes
                .iter()
                .filter(|c| c.deleted_at.is_none() && (!c.archived || c.id == d.class_id))
                .map(|c| (c.id.clone(), c.name.clone())),
        );
        let done = d.subtasks.iter().filter(|s| s.done).count();
        EditorView {
            heading: match (&self.editing, d.kind) {
                (Some(_), _) => "Edit task".into(),
                (None, k) => format!("New {}", k.label().to_lowercase()),
            },
            editing: self.editing.is_some(),
            kind: d.kind.as_str().into(),
            kinds: KINDS
                .iter()
                .map(|k| (k.as_str().into(), k.label().into()))
                .collect(),
            title: d.title.clone(),
            title_label: d.kind.label().into(),
            title_hint: title_hint(d.kind).into(),
            class_id: d.class_id.clone(),
            classes: class_choices,
            presets: DUE_PRESETS.iter().map(|(l, _)| (*l).to_string()).collect(),
            preset: d.preset_selected(today),
            due: d.due.clone(),
            due_time: d.due_time.clone(),
            show_estimate: d.kind != TaskKind::Reminder,
            estimates: ESTIMATE_PRESETS
                .iter()
                .map(|m| {
                    let label = format_estimate(*m).unwrap_or_default().replace('~', "");
                    (m.to_string(), label)
                })
                .collect(),
            estimate: d.estimate.map(|m| m.to_string()).unwrap_or_default(),
            notes: d.notes.clone(),
            subtasks: d.subtasks.iter().map(|s| (s.title.clone(), s.done)).collect(),
            subtask_count: if d.subtasks.is_empty() {
                String::new()
            } else {
                format!(" · {done}/{}", d.subtasks.len())
            },
            error: self.error.clone(),
        }
    }

    pub fn set_text(&mut self, field: &str, value: &str) {
        let d = &mut self.draft;
        match field {
            "title" => d.title = value.into(),
            "due" => d.due = value.into(),
            "due-time" => d.due_time = value.into(),
            "notes" => d.notes = value.into(),
            _ => {}
        }
    }

    /// A chip tap: kind, class or estimate.
    pub fn pick(&mut self, field: &str, id: &str) {
        let d = &mut self.draft;
        match field {
            "kind" => d.kind = TaskKind::parse(id),
            "class" => d.class_id = id.into(),
            "estimate" => {
                if let Ok(m) = id.parse() {
                    d.toggle_estimate(m);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 11, 19).unwrap()
    }

    #[test]
    fn heading_and_hint_follow_the_kind() {
        let mut e = Editor::new_task(TaskKind::Exam, today());
        assert_eq!(e.view(&[], today()).heading, "New exam");
        assert_eq!(e.view(&[], today()).title_hint, "e.g. Midterm, Chapters 1–6");
        e.pick("kind", "reminder");
        let v = e.view(&[], today());
        assert_eq!(v.heading, "New reminder");
        assert!(!v.show_estimate);
    }

    #[test]
    fn classes_offer_the_inbox_and_hide_archived_unless_chosen() {
        let live = ClassItem::new("bio", "Biology");
        let mut old = ClassItem::new("art", "Art");
        old.archived = true;
        let classes = [live, old];
        let mut e = Editor::new_task(TaskKind::Assignment, today());
        let ids: Vec<_> = e
            .view(&classes, today())
            .classes
            .into_iter()
            .map(|c| c.0)
            .collect();
        assert_eq!(ids, ["", "bio"]);
        e.pick("class", "art");
        assert_eq!(e.view(&classes, today()).classes.len(), 3);
    }

    #[test]
    fn estimates_and_presets_read_like_chips() {
        let mut e = Editor::new_task(TaskKind::Assignment, today());
        let v = e.view(&[], today());
        assert_eq!(v.estimates[0], ("15".into(), "15 min".into()));
        assert_eq!(v.estimates[4].1, "1 h 30");
        assert_eq!(v.preset, Some(4));
        e.pick("estimate", "45");
        assert_eq!(e.view(&[], today()).estimate, "45");
        e.draft.choose_preset(0, today());
        assert_eq!(e.view(&[], today()).due, "");
    }
}
