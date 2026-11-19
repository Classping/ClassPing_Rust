//! How the Tasks screen decides what to show, and in what order.
//!
//! Port of the web's `lib/task-view.ts` and `displayGroups` in
//! `app/(app)/tasks/page.tsx`. Earliest deadline first, grouped by the
//! question a student asks: what have I missed, what's today, what's coming,
//! what have I written down but not scheduled. Undated work is never merged
//! into Upcoming: unscheduled isn't far away.

use chrono::NaiveDateTime;

use crate::deadline::{Deadline, DueBucket, compare_tasks, days_until, due_bucket};
use crate::model::{TaskItem, TaskKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Open,
    Done,
    All,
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
    let visible: Vec<&TaskItem> = filter_tasks(tasks, f, is_archived)
        .into_iter()
        .filter(|t| match tab {
            Tab::Open => !t.done,
            Tab::Done => t.done,
            Tab::All => true,
        })
        .collect();
    display_groups(&visible, now)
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
