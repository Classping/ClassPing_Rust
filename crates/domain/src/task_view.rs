//! How the Tasks screen decides what to show, and in what order.
//!
//! Port of the web's `lib/task-view.ts` and `displayGroups` in
//! `app/(app)/tasks/page.tsx`. Earliest deadline first, grouped by the
//! question a student asks: what have I missed, what's today, what's coming,
//! what have I written down but not scheduled. Undated work is never merged
//! into Upcoming: unscheduled isn't far away.

use chrono::NaiveDateTime;
use serde_json::{Value, json};

use crate::deadline::{Deadline, DueBucket, compare_tasks, days_until, due_bucket};
use crate::model::{ClassItem, TaskItem, TaskKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Open,
    Done,
    All,
}

/// How loud a task's date is (iOS `AssignmentsView.row`): red once it's
/// missed, the accent today and tomorrow, quiet otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DueTone {
    Danger,
    Accent,
    Quiet,
}

impl DueTone {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Danger => "danger",
            Self::Accent => "accent",
            Self::Quiet => "quiet",
        }
    }
}

/// Finished work is always quiet: its date no longer asks for anything.
pub fn due_tone(t: &TaskItem, now: NaiveDateTime) -> DueTone {
    if t.done {
        return DueTone::Quiet;
    }
    let d = Deadline::of(t);
    match due_bucket(d, now) {
        DueBucket::Overdue => DueTone::Danger,
        DueBucket::Today => DueTone::Accent,
        _ if days_until(d, now) == Some(1) => DueTone::Accent,
        _ => DueTone::Quiet,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskGroup<'a> {
    /// "overdue", "today", "soon", "later", "none".
    pub id: &'static str,
    pub label: &'static str,
    pub tasks: Vec<&'a TaskItem>,
}

/// The four buckets, each in deadline order, empty ones dropped (`groupTasks`).
pub fn group_tasks<'a>(tasks: &[&'a TaskItem], now: NaiveDateTime) -> Vec<TaskGroup<'a>> {
    let order = [
        (DueBucket::Overdue, "overdue", "Overdue"),
        (DueBucket::Today, "today", "Today"),
        (DueBucket::Upcoming, "upcoming", "Upcoming"),
        (DueBucket::None, "none", "No deadline"),
    ];
    order
        .into_iter()
        .filter_map(|(bucket, id, label)| {
            let mut in_bucket: Vec<&TaskItem> = tasks
                .iter()
                .copied()
                .filter(|t| due_bucket(Deadline::of(t), now) == bucket)
                .collect();
            if in_bucket.is_empty() {
                return None;
            }
            // The thing missed yesterday beats the one from three weeks ago.
            if bucket == DueBucket::Overdue {
                in_bucket.sort_by(|a, b| compare_tasks(b, a));
            } else {
                in_bucket.sort_by(|a, b| compare_tasks(a, b));
            }
            Some(TaskGroup {
                id,
                label,
                tasks: in_bucket,
            })
        })
        .collect()
}

/// The screen's groups: Upcoming cut at a week into "Next 7 days" and "Later".
pub fn display_groups<'a>(tasks: &[&'a TaskItem], now: NaiveDateTime) -> Vec<TaskGroup<'a>> {
    let mut out = Vec::new();
    for g in group_tasks(tasks, now) {
        if g.id != "upcoming" {
            out.push(g);
            continue;
        }
        let near = |t: &&TaskItem| days_until(Deadline::of(t), now).unwrap_or(0) <= 7;
        let (soon, later): (Vec<&TaskItem>, Vec<&TaskItem>) = g.tasks.into_iter().partition(near);
        for (id, label, tasks) in [("soon", "Next 7 days", soon), ("later", "Later", later)] {
            if !tasks.is_empty() {
                out.push(TaskGroup { id, label, tasks });
            }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskFilters {
    /// A class id; `None` for every subject.
    pub subject: Option<String>,
    pub kind: Option<TaskKind>,
    /// On by default: archiving a term clears the timetable, it doesn't
    /// finish the essay.
    pub include_archived: bool,
}

impl Default for TaskFilters {
    fn default() -> Self {
        Self {
            subject: None,
            kind: None,
            include_archived: true,
        }
    }
}

impl TaskFilters {
    /// How many filters narrow the list, for "Filters · 2".
    pub fn active_count(&self) -> usize {
        usize::from(self.subject.is_some())
            + usize::from(self.kind.is_some())
            + usize::from(!self.include_archived)
    }
}

pub fn filter_tasks<'a>(
    tasks: &'a [TaskItem],
    f: &TaskFilters,
    is_archived: impl Fn(&str) -> bool,
) -> Vec<&'a TaskItem> {
    tasks
        .iter()
        .filter(|t| t.is_live())
        .filter(|t| f.subject.as_ref().is_none_or(|s| &t.class_id == s))
        .filter(|t| f.kind.is_none_or(|k| t.kind == k))
        // An Inbox task has no class, so it can never be "archived".
        .filter(|t| f.include_archived || t.class_id.is_empty() || !is_archived(&t.class_id))
        .collect()
}

/// Filter, pick the tab, group: what the screen lists.
pub fn task_list<'a>(
    tasks: &'a [TaskItem],
    tab: Tab,
    f: &TaskFilters,
    is_archived: impl Fn(&str) -> bool,
    now: NaiveDateTime,
) -> Vec<TaskGroup<'a>> {
    display_groups(&visible_tasks(tasks, tab, f, is_archived), now)
}

/// Tasks under their class, classes by name, then the Inbox for work with no
/// class or one that's gone (iOS `groupByCourse`; the web has no such view).
pub fn group_by_class<'a>(
    tasks: &[&'a TaskItem],
    classes: &'a [ClassItem],
) -> Vec<(Option<&'a ClassItem>, Vec<&'a TaskItem>)> {
    let mut known: Vec<&ClassItem> = classes.iter().filter(|c| c.deleted_at.is_none()).collect();
    known.sort_by_key(|c| c.name.to_lowercase());
    let sorted = |mut list: Vec<&'a TaskItem>| {
        list.sort_by(|a, b| compare_tasks(a, b));
        list
    };
    let mut out: Vec<(Option<&ClassItem>, Vec<&TaskItem>)> = known
        .iter()
        .map(|c| {
            let of = tasks.iter().copied().filter(|t| t.class_id == c.id).collect();
            (Some(*c), sorted(of))
        })
        .collect();
    let inbox = tasks
        .iter()
        .copied()
        .filter(|t| !known.iter().any(|c| c.id == t.class_id))
        .collect();
    out.push((None, sorted(inbox)));
    out.retain(|(_, list)| !list.is_empty());
    out
}

/// Filter and pick the tab, not grouped yet.
pub fn visible_tasks<'a>(
    tasks: &'a [TaskItem],
    tab: Tab,
    f: &TaskFilters,
    is_archived: impl Fn(&str) -> bool,
) -> Vec<&'a TaskItem> {
    filter_tasks(tasks, f, is_archived)
        .into_iter()
        .filter(|t| match tab {
            Tab::Open => !t.done,
            Tab::Done => t.done,
            Tab::All => true,
        })
        .collect()
}

/// How the list looks, remembered on this device (iOS `@AppStorage` in
/// `AssignmentsView`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListChoices {
    pub tab: Tab,
    pub filters: TaskFilters,
    pub by_class: bool,
    /// Cards instead of rows (iOS "Widgets"). The desktop starts as a list,
    /// as the web is.
    pub widgets: bool,
}

impl ListChoices {
    pub fn to_json(&self) -> String {
        json!({
            "tab": if self.tab == Tab::Done { "done" } else { "open" },
            "subject": self.filters.subject,
            "kind": self.filters.kind.map(|k| k.as_str()),
            "includeArchived": self.filters.include_archived,
            "byClass": self.by_class,
            "widgets": self.widgets,
        })
        .to_string()
    }

    /// Anything unreadable is the ordinary open list. A class that's gone is
    /// forgotten, or the list would be empty with no way to see why.
    pub fn from_json(raw: &str, classes: &[ClassItem]) -> Self {
        let Ok(v) = serde_json::from_str::<Value>(raw) else {
            return Self::default();
        };
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        Self {
            tab: if text("tab") == Some("done") {
                Tab::Done
            } else {
                Tab::Open
            },
            filters: TaskFilters {
                subject: text("subject")
                    .filter(|id| classes.iter().any(|c| c.id == *id && c.deleted_at.is_none()))
                    .map(str::to_owned),
                kind: text("kind").map(TaskKind::parse),
                include_archived: v.get("includeArchived").and_then(Value::as_bool).unwrap_or(true),
            },
            by_class: v.get("byClass").and_then(Value::as_bool).unwrap_or(false),
            widgets: v.get("widgets").and_then(Value::as_bool).unwrap_or(false),
        }
    }
}

/// Open graded work: the sidebar badge. Reminders don't count as work.
pub fn open_count(tasks: &[TaskItem]) -> usize {
    tasks
        .iter()
        .filter(|t| t.is_live() && !t.done && t.kind != TaskKind::Reminder)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::{parse_date, parse_time};

    // lib/task-view.test.ts pins "now" at Wednesday 15:00.
    fn now() -> NaiveDateTime {
        NaiveDateTime::parse_from_str("2026-03-11 15:00", "%Y-%m-%d %H:%M").unwrap()
    }

    fn task(id: &str, due: Option<&str>, time: Option<&str>) -> TaskItem {
        TaskItem {
            due: due.and_then(parse_date),
            due_time: time.and_then(parse_time),
            ..TaskItem::new(id, id)
        }
    }

    #[test]
    fn by_class_lists_classes_by_name_then_the_inbox() {
        let classes = [
            ClassItem::new("z", "Zoology"),
            ClassItem::new("a", "art"),
            ClassItem::new("e", "Empty"),
        ];
        let of = |id: &str, class: &str, due| TaskItem {
            class_id: class.into(),
            ..task(id, due, None)
        };
        let all = [
            of("late", "z", Some("2026-03-20")),
            of("none", "z", None),
            of("soon", "z", Some("2026-03-12")),
            of("paint", "a", None),
            of("pens", "", None),
            of("orphan", "gone", Some("2026-03-12")),
        ];
        let refs: Vec<&TaskItem> = all.iter().collect();
        let got: Vec<(String, Vec<&str>)> = group_by_class(&refs, &classes)
            .into_iter()
            .map(|(c, t)| {
                let label = c.map_or_else(|| "Inbox".to_owned(), |c| c.name.clone());
                (label, t.iter().map(|t| t.id.as_str()).collect())
            })
            .collect();
        assert_eq!(
            got,
            vec![
                ("art".to_owned(), vec!["paint"]),
                ("Zoology".to_owned(), vec!["soon", "late", "none"]),
                ("Inbox".to_owned(), vec!["orphan", "pens"]),
            ]
        );
    }

    #[test]
    fn choices_are_remembered_and_a_lost_class_is_forgotten() {
        let classes = [ClassItem::new("bio", "Biology")];
        let c = ListChoices {
            tab: Tab::Done,
            filters: TaskFilters {
                subject: Some("bio".into()),
                kind: Some(TaskKind::Exam),
                include_archived: false,
            },
            by_class: true,
            widgets: true,
        };
        assert_eq!(ListChoices::from_json(&c.to_json(), &classes), c);
        // Saved before there was a layout to remember: the list.
        assert!(!ListChoices::from_json(r#"{"tab":"open","byClass":true}"#, &classes).widgets);
        assert_eq!(ListChoices::from_json(&c.to_json(), &[]).filters.subject, None);
        assert_eq!(ListChoices::from_json("junk", &classes), ListChoices::default());
        assert_eq!(ListChoices::from_json("{}", &classes), ListChoices::default());
    }

    #[test]
    fn a_date_is_red_once_missed_and_accented_today_and_tomorrow() {
        let tone = |due, time| due_tone(&task("t", due, time), now());
        assert_eq!(tone(Some("2026-03-10"), None), DueTone::Danger);
        // Earlier today counts as missed; later today doesn't.
        assert_eq!(tone(Some("2026-03-11"), Some("09:00")), DueTone::Danger);
        assert_eq!(tone(Some("2026-03-11"), Some("23:00")), DueTone::Accent);
        assert_eq!(tone(Some("2026-03-12"), None), DueTone::Accent);
        assert_eq!(tone(Some("2026-03-13"), None), DueTone::Quiet);
        assert_eq!(tone(None, None), DueTone::Quiet);
        let done = TaskItem {
            done: true,
            ..task("t", Some("2026-03-10"), None)
        };
        assert_eq!(due_tone(&done, now()), DueTone::Quiet);
    }

    fn ids(g: &TaskGroup<'_>) -> Vec<String> {
        g.tasks.iter().map(|t| t.id.clone()).collect()
    }

    #[test]
    fn splits_work_into_the_four_questions_and_drops_empty_groups() {
        let tasks = [
            task("late", Some("2026-03-10"), None),
            task("today", Some("2026-03-11"), Some("23:00")),
            task("soon", Some("2026-03-13"), None),
            task("inbox", None, None),
        ];
        let refs: Vec<&TaskItem> = tasks.iter().collect();
        let groups: Vec<_> = group_tasks(&refs, now()).iter().map(|g| g.id).collect();
        assert_eq!(groups, ["overdue", "today", "upcoming", "none"]);
        let only = [task("inbox", None, None)];
        let refs: Vec<&TaskItem> = only.iter().collect();
        assert_eq!(group_tasks(&refs, now()).len(), 1);
    }

    #[test]
    fn overdue_is_most_recent_first_and_upcoming_soonest_first() {
        let tasks = [
            task("old", Some("2026-02-01"), None),
            task("yesterday", Some("2026-03-10"), None),
            task("far", Some("2026-03-20"), None),
            task("near", Some("2026-03-12"), None),
        ];
        let refs: Vec<&TaskItem> = tasks.iter().collect();
        let g = group_tasks(&refs, now());
        assert_eq!(ids(&g[0]), ["yesterday", "old"]);
        assert_eq!(ids(&g[1]), ["near", "far"]);
    }

    #[test]
    fn time_of_day_decides_overdue_and_all_day_waits_for_midnight() {
        let tasks = [
            task("morning", Some("2026-03-11"), Some("09:00")),
            task("allday", Some("2026-03-11"), None),
        ];
        let refs: Vec<&TaskItem> = tasks.iter().collect();
        let g = group_tasks(&refs, now());
        assert_eq!((g[0].id, ids(&g[0])), ("overdue", vec!["morning".to_string()]));
        assert_eq!((g[1].id, ids(&g[1])), ("today", vec!["allday".to_string()]));
    }

    #[test]
    fn exact_time_sorts_before_all_day_on_the_same_day() {
        let tasks = [
            task("allday", Some("2026-03-12"), None),
            task("nine", Some("2026-03-12"), Some("09:00")),
        ];
        let refs: Vec<&TaskItem> = tasks.iter().collect();
        assert_eq!(ids(&group_tasks(&refs, now())[0]), ["nine", "allday"]);
    }

    #[test]
    fn upcoming_splits_at_a_week() {
        let tasks = [
            task("week", Some("2026-03-18"), None),
            task("eight", Some("2026-03-19"), None),
        ];
        let refs: Vec<&TaskItem> = tasks.iter().collect();
        let g = display_groups(&refs, now());
        assert_eq!(
            (g[0].label, ids(&g[0])),
            ("Next 7 days", vec!["week".to_string()])
        );
        assert_eq!((g[1].label, ids(&g[1])), ("Later", vec!["eight".to_string()]));
    }

    #[test]
    fn filters_like_the_web() {
        let mut bio = task("bio", None, None);
        bio.class_id = "bio".into();
        let mut exam = task("exam", None, None);
        exam.class_id = "art".into();
        exam.kind = TaskKind::Exam;
        let inbox = task("inbox", None, None);
        let mut gone = task("gone", None, None);
        gone.deleted_at = Some(1);
        let tasks = [bio, exam, inbox, gone];
        let archived = |id: &str| id == "art";
        let names = |f: &TaskFilters| -> Vec<String> {
            filter_tasks(&tasks, f, archived)
                .iter()
                .map(|t| t.id.clone())
                .collect()
        };

        let all = TaskFilters::default();
        assert_eq!(names(&all), ["bio", "exam", "inbox"]);
        assert_eq!(all.active_count(), 0);
        let by_class = TaskFilters {
            subject: Some("bio".into()),
            ..TaskFilters::default()
        };
        assert_eq!(names(&by_class), ["bio"]);
        let by_kind = TaskFilters {
            kind: Some(TaskKind::Exam),
            ..TaskFilters::default()
        };
        assert_eq!(names(&by_kind), ["exam"]);
        let hide = TaskFilters {
            include_archived: false,
            ..TaskFilters::default()
        };
        // The Inbox task stays: it has no class to be archived.
        assert_eq!(names(&hide), ["bio", "inbox"]);
        assert_eq!(hide.active_count(), 1);
    }

    #[test]
    fn tabs_and_the_open_count() {
        let mut done = task("done", None, None);
        done.done = true;
        let mut nudge = task("nudge", None, None);
        nudge.kind = TaskKind::Reminder;
        let tasks = [done, nudge, task("open", None, None)];
        let f = TaskFilters::default();
        let count = |tab| task_list(&tasks, tab, &f, |_| false, now())[0].tasks.len();
        assert_eq!(count(Tab::Open), 2);
        assert_eq!(count(Tab::Done), 1);
        assert_eq!(count(Tab::All), 3);
        assert_eq!(open_count(&tasks), 1);
    }
}
