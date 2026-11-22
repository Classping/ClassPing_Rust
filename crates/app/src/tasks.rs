//! The Add/Edit task sheet, as plain data and edits.
//!
//! The rules are in `classping_domain::task_form`; this module says how the
//! draft looks on screen and applies one change from the sheet to it.

use chrono::NaiveDate;
use classping_domain::estimate::{ESTIMATE_PRESETS, format_estimate};
use classping_domain::recurrence::{Repeat, can_repeat};
use classping_domain::task_form::{DUE_PRESETS, TaskDraft, title_hint};
use classping_domain::typed::parse_day;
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
    /// The REPEAT row shows only for dated work that isn't a reminder.
    pub show_repeat: bool,
    pub repeats: Vec<Choice>,
    /// `"none"`, `"weekly"` or `"monthly"`.
    pub repeat: String,
    pub repeat_until: String,
    pub error: String,
}

/// The web's segmented control: None · Weekly · Monthly.
const REPEATS: [(&str, &str); 3] = [("none", "None"), ("weekly", "Weekly"), ("monthly", "Monthly")];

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
            show_repeat: can_repeat(d.kind, parse_day(&d.due, today)),
            repeats: REPEATS
                .iter()
                .map(|(id, l)| ((*id).into(), (*l).into()))
                .collect(),
            repeat: d.repeat.map_or("none", Repeat::as_str).into(),
            repeat_until: d.repeat_until.clone(),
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
            "repeat-until" => d.repeat_until = value.into(),
            _ => {}
        }
    }

    /// A chip tap: kind, class, estimate or repeat.
    pub fn pick(&mut self, field: &str, id: &str) {
        let d = &mut self.draft;
        match field {
            "kind" => d.kind = TaskKind::parse(id),
            "class" => d.class_id = id.into(),
            "repeat" => d.repeat = Repeat::parse(id),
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

    #[test]
    fn repeat_shows_for_dated_work_and_reads_back_its_choice() {
        let mut e = Editor::new_task(TaskKind::Assignment, today());
        let v = e.view(&[], today());
        assert!(v.show_repeat);
        assert_eq!(v.repeat, "none");
        assert_eq!(v.repeats.len(), 3);
        e.pick("repeat", "monthly");
        e.set_text("repeat-until", "2026-12-31");
        let v = e.view(&[], today());
        assert_eq!(
            (v.repeat.as_str(), v.repeat_until.as_str()),
            ("monthly", "2026-12-31")
        );
        e.pick("repeat", "none");
        assert_eq!(e.draft.repeat, None);
        // No deadline, or a reminder: nothing to repeat.
        e.draft.choose_preset(0, today());
        assert!(!e.view(&[], today()).show_repeat);
        let mut r = Editor::new_task(TaskKind::Reminder, today());
        assert!(!r.view(&[], today()).show_repeat);
        r.pick("kind", "quiz");
        assert!(r.view(&[], today()).show_repeat);
    }
}

// ── the Tasks screen ─────────────────────────────────────────────────────

use chrono::NaiveDateTime;
use classping_domain::deadline::{Deadline, due_label, short_due};
use classping_domain::task_view::{
    ListChoices, Tab, TaskFilters, due_tone, group_by_class, task_list, visible_tasks,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRow {
    pub id: String,
    pub title: String,
    /// Lowercase task kind, used only to style the small Exam / Quiz badge.
    pub kind: String,
    /// "Exam · Cell Biology · Fri, Nov 20 · 9:00 AM · ~45 min".
    pub meta: String,
    /// "Due tomorrow", "Overdue".
    pub due: String,
    /// "danger", "accent" or "quiet" (`DueTone`).
    pub tone: &'static str,
    /// The class's colour; `None` for Inbox work.
    pub color: Option<usize>,
    /// The class's name, for a card; "Inbox" without one.
    pub place: String,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListGroup {
    pub label: String,
    /// "Overdue", grouped by due date: its heading is red.
    pub overdue: bool,
    /// A class's group wears the class's dot; the Inbox a plain one.
    pub color: Option<usize>,
    pub rows: Vec<ListRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListView {
    pub groups: Vec<ListGroup>,
    pub tab: String,
    pub subject: String,
    /// Classes that have tasks, plus "All classes" first.
    pub subjects: Vec<Choice>,
    pub kind: String,
    pub kinds: Vec<Choice>,
    pub include_archived: bool,
    /// Grouped by class instead of by due date.
    pub by_class: bool,
    /// Cards instead of rows.
    pub widgets: bool,
    pub filter_count: usize,
    /// "3 of 9" while a filter is on, or empty.
    pub showing: String,
    /// What an empty list says, by tab.
    pub empty: String,
}

fn plural(k: TaskKind) -> &'static str {
    match k {
        TaskKind::Assignment => "Assignments",
        TaskKind::Quiz => "Quizzes",
        TaskKind::Exam => "Exams",
        TaskKind::Reminder => "Reminders",
    }
}

pub fn tab_id(tab: Tab) -> &'static str {
    match tab {
        Tab::Open => "open",
        Tab::Done => "done",
        Tab::All => "all",
    }
}

pub fn parse_tab(s: &str) -> Tab {
    match s {
        "done" => Tab::Done,
        "all" => Tab::All,
        _ => Tab::Open,
    }
}

pub fn list_view(
    tasks: &[TaskItem],
    classes: &[ClassItem],
    choices: &ListChoices,
    now: NaiveDateTime,
) -> ListView {
    let (tab, filters) = (choices.tab, &choices.filters);
    let class_of = |id: &str| classes.iter().find(|c| c.id == id);
    let archived = |id: &str| class_of(id).is_some_and(|c| c.archived);
    let visible = visible_tasks(tasks, tab, filters, archived);
    let shown = visible.len();
    let total = visible_tasks(tasks, tab, &TaskFilters::default(), archived).len();
    // Each group: its heading, whether it's the overdue one, its class.
    let grouped: Vec<(String, bool, Option<usize>, Vec<&TaskItem>)> = if choices.by_class {
        group_by_class(&visible, classes)
            .into_iter()
            .map(|(c, list)| {
                let label = c.map_or_else(|| "Inbox".into(), |c| c.name.clone());
                (label, false, c.map(|c| c.color.index()), list)
            })
            .collect()
    } else {
        task_list(tasks, tab, filters, archived, now)
            .into_iter()
            .map(|g| (g.label.to_owned(), g.id == "overdue", None, g.tasks))
            .collect()
    };
    let groups = grouped
        .into_iter()
        .map(|(label, overdue, color, list)| ListGroup {
            label,
            overdue,
            color,
            rows: list
                .into_iter()
                .map(|t| {
                    let d = Deadline::of(t);
                    let class = class_of(&t.class_id);
                    let mut meta = vec![t.kind.label().to_string()];
                    let place = class.map_or_else(|| "Inbox".to_string(), |c| c.name.clone());
                    // Under its class's own heading the name would only repeat.
                    if !choices.by_class {
                        meta.push(place.clone());
                    }
                    if d.date.is_some() {
                        meta.push(short_due(d));
                    }
                    meta.extend(t.estimate_minutes.and_then(format_estimate));
                    if !t.subtasks.is_empty() {
                        let done = t.subtasks.iter().filter(|s| s.done).count();
                        meta.push(format!("{done}/{} steps", t.subtasks.len()));
                    }
                    let label = due_label(d, now);
                    ListRow {
                        id: t.id.clone(),
                        title: t.title.clone(),
                        kind: t.kind.as_str().to_string(),
                        meta: meta.join(" · "),
                        due: if t.done { "Done".into() } else { label.text },
                        tone: due_tone(t, now).as_str(),
                        color: class.map(|c| c.color.index()),
                        place,
                        done: t.done,
                    }
                })
                .collect(),
        })
        .collect();
    let mut subjects: Vec<Choice> = vec![(String::new(), "All classes".into())];
    subjects.extend(
        classes
            .iter()
            .filter(|c| c.deleted_at.is_none() && tasks.iter().any(|t| t.is_live() && t.class_id == c.id))
            .map(|c| (c.id.clone(), c.name.clone())),
    );
    let mut kinds: Vec<Choice> = vec![(String::new(), "All types".into())];
    kinds.extend(
        KINDS
            .iter()
            .map(|k| (k.as_str().to_string(), plural(*k).to_string())),
    );
    ListView {
        groups,
        tab: tab_id(tab).into(),
        subject: filters.subject.clone().unwrap_or_default(),
        subjects,
        kind: filters.kind.map(|k| k.as_str().to_string()).unwrap_or_default(),
        kinds,
        include_archived: filters.include_archived,
        by_class: choices.by_class,
        widgets: choices.widgets,
        filter_count: filters.active_count(),
        showing: if filters.active_count() > 0 {
            format!("{shown} of {total}")
        } else {
            String::new()
        },
        empty: match (tab, filters.active_count()) {
            (_, n) if n > 0 => "Nothing matches these filters.".into(),
            (Tab::Open, _) => "There’s no open work right now.".into(),
            (Tab::Done, _) => "Nothing completed yet.".into(),
            (Tab::All, _) => "No tasks yet.".into(),
        },
    }
}

/// A filter chip tap: "subject", "kind" (empty id clears) or "archived".
pub fn set_filter(f: &mut TaskFilters, field: &str, id: &str) {
    match field {
        "subject" => f.subject = (!id.is_empty()).then(|| id.to_string()),
        "kind" => f.kind = (!id.is_empty()).then(|| TaskKind::parse(id)),
        "archived" => f.include_archived = !f.include_archived,
        _ => {}
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;

    fn now() -> NaiveDateTime {
        NaiveDateTime::parse_from_str("2026-11-19 10:00", "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn rows_name_their_class_or_the_inbox() {
        let bio = ClassItem::new("bio", "Biology");
        let mut exam = TaskItem::new("t1", "Midterm");
        exam.class_id = "bio".into();
        exam.kind = TaskKind::Exam;
        exam.due = NaiveDate::from_ymd_opt(2026, 11, 20);
        exam.estimate_minutes = Some(90);
        let inbox = TaskItem::new("t2", "Buy pens");
        let v = list_view(&[exam, inbox], &[bio], &ListChoices::default(), now());
        assert_eq!(v.groups[0].label, "Next 7 days");
        assert_eq!(v.groups[0].rows[0].meta, "Exam · Biology · Fri, Nov 20 · ~1 h 30");
        assert_eq!(v.groups[0].rows[0].due, "Due tomorrow");
        assert_eq!(v.groups[1].label, "No deadline");
        assert_eq!(v.groups[1].rows[0].meta, "Assignment · Inbox");
        assert_eq!(v.groups[1].rows[0].color, None);
        assert_eq!(v.showing, "");
        assert_eq!(v.subjects.len(), 2);
    }

    #[test]
    fn a_class_group_wears_its_colour_and_does_not_repeat_its_name() {
        let bio = ClassItem::new("bio", "Biology");
        let mut lab = TaskItem::new("t1", "Lab");
        lab.class_id = "bio".into();
        let choices = ListChoices {
            by_class: true,
            filters: TaskFilters {
                kind: Some(TaskKind::Assignment),
                ..TaskFilters::default()
            },
            ..ListChoices::default()
        };
        let mut exam = TaskItem::new("t2", "Midterm");
        exam.kind = TaskKind::Exam;
        let v = list_view(&[lab, exam], std::slice::from_ref(&bio), &choices, now());
        assert_eq!(v.groups.len(), 1);
        assert_eq!(v.groups[0].color, Some(bio.color.index()));
        assert_eq!(v.groups[0].rows[0].meta, "Assignment");
        assert_eq!(v.groups[0].rows[0].place, "Biology");
        assert_eq!(v.showing, "1 of 2");
    }

    #[test]
    fn filter_chips_set_and_clear() {
        let mut f = TaskFilters::default();
        set_filter(&mut f, "subject", "bio");
        set_filter(&mut f, "kind", "exam");
        set_filter(&mut f, "archived", "");
        assert_eq!(f.active_count(), 3);
        set_filter(&mut f, "subject", "");
        set_filter(&mut f, "kind", "");
        assert_eq!(f.active_count(), 1);
        let filtered = ListChoices {
            filters: f,
            ..ListChoices::default()
        };
        let v = list_view(&[], &[], &filtered, now());
        assert_eq!(v.empty, "Nothing matches these filters.");
    }
}
