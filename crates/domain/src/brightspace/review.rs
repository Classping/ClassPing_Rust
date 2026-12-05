//! The work-and-grades review: one table per class (subject), each grade on
//! the row of the work it marks, and in plain words what importing that row
//! will do.
//!
//! The matching mirrors [`super::plan_import`] so the table never promises
//! something the import won't do: a grade belongs to the assignment folder
//! Brightspace links it to (`grade_object`), else to the work with the same
//! title in that course. A grade with no work of its own gets its own row.

use std::cmp::Ordering;

use chrono::NaiveDate;

use super::plan::same_title;
use super::{CoursePlan, Destination, PlannerNow, RemoteGrade, RemoteWork};
use crate::recurrence::repeat_of;

/// What importing one row will do, given what's ticked now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowOutcome {
    /// A new task, still to do.
    NewTask,
    /// A new task, added already finished, with its grade.
    NewTaskWithGrade,
    /// The grade is added and ticks off a task already in the planner.
    GradeForExistingTask,
    /// Everything ticked on this row is already in the planner.
    AlreadyThere,
    /// Not ticked.
    LeftOut,
    /// Only a grade is ticked, and Brightspace gave it no date.
    NoDate,
}

impl RowOutcome {
    /// The "What happens" cell.
    pub fn label(self) -> &'static str {
        match self {
            Self::NewTask => "Adds a task",
            Self::NewTaskWithGrade => "Adds it as done, with the grade",
            Self::GradeForExistingTask => "Adds the grade, ticks off your task",
            Self::AlreadyThere => "Already in ClassPing",
            Self::LeftOut => "Left out",
            Self::NoDate => "Grade has no date, can't add",
        }
    }

    /// Whether the row adds anything.
    pub fn adds(self) -> bool {
        matches!(
            self,
            Self::NewTask | Self::NewTaskWithGrade | Self::GradeForExistingTask
        )
    }
}

/// One table row: a piece of work, its grade, or both.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewRow {
    /// Index into the preview's work list.
    pub work: Option<usize>,
    /// Index into the preview's grade list.
    pub grade: Option<usize>,
    /// The row's tick: on when either half is.
    pub on: bool,
    pub outcome: RowOutcome,
}

/// One class's table.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassReview {
    /// The Brightspace course (`org_unit`) the rows come from.
    pub org_unit: i64,
    pub rows: Vec<ReviewRow>,
    /// Tasks and grades the ticked rows add.
    pub tasks_added: usize,
    pub grades_added: usize,
}

/// The review tables, one per course that isn't skipped, in course order.
pub fn review_tables(
    courses: &[CoursePlan],
    work: &[(RemoteWork, bool)],
    grades: &[(RemoteGrade, bool)],
    planner: &PlannerNow<'_>,
    user_id: &str,
    grade_id: &dyn Fn(&str) -> String,
) -> Vec<ClassReview> {
    courses
        .iter()
        .filter(|plan| plan.destination != Destination::Skip)
        .map(|plan| {
            let class_id = class_of(plan, planner);
            let mut rows = pair_rows(plan.course.id, work, grades);
            rows.sort_by(|a, b| row_order(a, b, work, grades));
            let rows: Vec<ReviewRow> = rows
                .into_iter()
                .map(|(w, g)| {
                    let on = w.is_some_and(|i| work[i].1) || g.is_some_and(|i| grades[i].1);
                    let outcome = outcome(
                        w.map(|i| &work[i]),
                        g.map(|i| &grades[i]),
                        class_id.as_deref(),
                        planner,
                        user_id,
                        grade_id,
                    );
                    ReviewRow {
                        work: w,
                        grade: g,
                        on,
                        outcome,
                    }
                })
                .collect();
            let tasks_added = rows
                .iter()
                .filter(|r| matches!(r.outcome, RowOutcome::NewTask | RowOutcome::NewTaskWithGrade))
                .count();
            let grades_added = rows
                .iter()
                .filter(|r| {
                    matches!(
                        r.outcome,
                        RowOutcome::NewTaskWithGrade | RowOutcome::GradeForExistingTask
                    )
                })
                .count();
            ClassReview {
                org_unit: plan.course.id,
                rows,
                tasks_added,
                grades_added,
            }
        })
        .collect()
}

/// Tick the work beside every ticked grade. Past work starts unticked, but
/// when its grade is ticked the row is on; without this the import would
/// add the grade's own title in place of the work's, with no due date.
pub fn tick_graded_work(work: &mut [(RemoteWork, bool)], grades: &[(RemoteGrade, bool)]) {
    let mut units: Vec<i64> = grades.iter().map(|(g, _)| g.org_unit).collect();
    units.sort_unstable();
    units.dedup();
    for org_unit in units {
        for (w, g) in pair_rows(org_unit, work, grades) {
            if let (Some(w), Some(g)) = (w, g)
                && grades[g].1
            {
                work[w].1 = true;
            }
        }
    }
}

/// The planner class a course's rows land in, when it exists already.
fn class_of(plan: &CoursePlan, planner: &PlannerNow<'_>) -> Option<String> {
    match &plan.destination {
        Destination::Existing(id) => Some(id.clone()),
        Destination::Skip => None,
        Destination::New => {
            let key = plan.course.source_key();
            planner
                .classes
                .iter()
                .find(|c| c.deleted_at.is_none() && source_uid(&c.extra) == Some(key.as_str()))
                .map(|c| c.id.clone())
        }
    }
}

fn source_uid(extra: &crate::model::Extra) -> Option<&str> {
    extra.get("sourceUid").and_then(|v| v.as_str())
}

/// Each grade beside the work it marks: linked folder first, then the same
/// title. Every piece of work and every grade appears exactly once.
fn pair_rows(
    org_unit: i64,
    work: &[(RemoteWork, bool)],
    grades: &[(RemoteGrade, bool)],
) -> Vec<(Option<usize>, Option<usize>)> {
    let mine: Vec<usize> = (0..work.len())
        .filter(|i| work[*i].0.org_unit == org_unit)
        .collect();
    let mut grade_of: Vec<Option<usize>> = vec![None; mine.len()];
    let mut loose = Vec::new();
    for (gi, (g, _)) in grades
        .iter()
        .enumerate()
        .filter(|(_, (g, _))| g.org_unit == org_unit)
    {
        let free = |slot: &usize| grade_of[*slot].is_none();
        let linked = (0..mine.len())
            .filter(free)
            .find(|slot| work[mine[*slot]].0.grade_object == Some(g.object_id));
        let titled = || {
            (0..mine.len())
                .filter(free)
                .find(|slot| same_title(&work[mine[*slot]].0.title, &g.title))
        };
        match linked.or_else(titled) {
            Some(slot) => grade_of[slot] = Some(gi),
            None => loose.push(gi),
        }
    }
    mine.into_iter()
        .zip(grade_of)
        .map(|(w, g)| (Some(w), g))
        .chain(loose.into_iter().map(|g| (None, Some(g))))
        .collect()
}

/// By date (the work's due date, else the grade's), undated last, then title.
fn row_order(
    a: &(Option<usize>, Option<usize>),
    b: &(Option<usize>, Option<usize>),
    work: &[(RemoteWork, bool)],
    grades: &[(RemoteGrade, bool)],
) -> Ordering {
    let date = |r: &(Option<usize>, Option<usize>)| -> Option<NaiveDate> {
        r.0.and_then(|i| work[i].0.due.map(|d| d.date()))
            .or_else(|| r.1.and_then(|i| grades[i].0.date))
    };
    let title = |r: &(Option<usize>, Option<usize>)| -> String {
        r.0.map(|i| work[i].0.title.to_lowercase())
            .or_else(|| r.1.map(|i| grades[i].0.title.to_lowercase()))
            .unwrap_or_default()
    };
    match (date(a), date(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
    .then_with(|| title(a).cmp(&title(b)))
}

fn outcome(
    work: Option<&(RemoteWork, bool)>,
    grade: Option<&(RemoteGrade, bool)>,
    class_id: Option<&str>,
    planner: &PlannerNow<'_>,
    user_id: &str,
    grade_id: &dyn Fn(&str) -> String,
) -> RowOutcome {
    let live_task = |key: &str| {
        planner
            .tasks
            .iter()
            .any(|t| t.is_live() && source_uid(&t.extra) == Some(key))
    };
    // A task of the student's own with this title, in the class it lands in.
    let own_task = |title: &str| {
        class_id.is_some_and(|class_id| {
            planner.tasks.iter().any(|t| {
                t.is_live() && t.class_id == class_id && repeat_of(t).is_none() && same_title(&t.title, title)
            })
        })
    };
    let work_there = work.is_some_and(|(w, _)| live_task(&w.source_key(user_id)) || own_task(&w.title));
    let work_adds = work.is_some_and(|(_, on)| *on) && !work_there;

    let Some((g, grade_on)) = grade.filter(|(_, on)| *on) else {
        return match (work, work_adds) {
            (Some((_, true)), true) => RowOutcome::NewTask,
            (Some((_, true)), false) => RowOutcome::AlreadyThere,
            _ => RowOutcome::LeftOut,
        };
    };
    debug_assert!(*grade_on);
    let grade_there = planner
        .grades
        .iter()
        .any(|x| x.deleted_at.is_none() && x.id == grade_id(&g.source_key()));
    if g.date.is_none() {
        return if work_adds {
            RowOutcome::NewTask
        } else {
            RowOutcome::NoDate
        };
    }
    if grade_there {
        return if work_adds {
            RowOutcome::NewTask
        } else {
            RowOutcome::AlreadyThere
        };
    }
    let task_there = work_there || live_task(&g.source_key()) || own_task(&g.title);
    if task_there && !work_adds {
        RowOutcome::GradeForExistingTask
    } else {
        RowOutcome::NewTaskWithGrade
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brightspace::{RemoteCourse, WorkSource, read_course_title};
    use crate::model::{GradeItem, TaskItem, TaskKind};
    use serde_json::json;

    const USER: &str = "42";

    fn plan(id: i64, destination: Destination) -> CoursePlan {
        let course = RemoteCourse {
            id,
            name: format!("COS {id} Course"),
            code: None,
            description: None,
            final_percent: None,
        };
        CoursePlan {
            title: read_course_title(&course.name, None),
            course,
            destination,
            rows: vec![],
        }
    }

    fn work(org_unit: i64, id: i64, title: &str, due: Option<&str>, grade_object: Option<i64>) -> RemoteWork {
        RemoteWork {
            org_unit,
            source: WorkSource::Dropbox,
            id,
            title: title.into(),
            due: due.map(|d| {
                NaiveDate::parse_from_str(d, "%Y-%m-%d")
                    .unwrap()
                    .and_hms_opt(23, 59, 0)
                    .unwrap()
            }),
            kind: TaskKind::Assignment,
            grade_object,
        }
    }

    fn grade(org_unit: i64, object_id: i64, title: &str, date: Option<&str>) -> RemoteGrade {
        RemoteGrade {
            user_id: USER.into(),
            org_unit,
            object_id,
            title: title.into(),
            points: 18.0,
            possible: 20.0,
            weight: None,
            date: date.map(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap()),
        }
    }

    fn id_of(key: &str) -> String {
        format!("grade-{key}")
    }

    fn review(
        courses: &[CoursePlan],
        work: &[(RemoteWork, bool)],
        grades: &[(RemoteGrade, bool)],
        tasks: &[TaskItem],
        planner_grades: &[GradeItem],
    ) -> Vec<ClassReview> {
        let planner = PlannerNow {
            classes: &[],
            tasks,
            grades: planner_grades,
            completed_at: "2026-12-05T12:00:00Z",
        };
        review_tables(courses, work, grades, &planner, USER, &id_of)
    }

    #[test]
    fn each_grade_sits_beside_the_work_it_marks_in_its_own_class() {
        let courses = [plan(1, Destination::New), plan(2, Destination::New)];
        let work = [
            (work(1, 10, "Lab 1", Some("2026-09-10"), Some(500)), false),
            (work(1, 11, "Essay", Some("2026-12-20"), None), true),
            (work(2, 20, "Lab 1", Some("2026-09-12"), None), false),
        ];
        let grades = [
            // Linked by folder in course 1.
            (grade(1, 500, "Lab one (graded)", Some("2026-09-15")), true),
            // Same title in course 2: must not land in course 1's "Lab 1".
            (grade(2, 600, "Lab 1", Some("2026-09-16")), true),
            // No work of its own.
            (grade(1, 501, "Participation", Some("2026-10-01")), true),
        ];
        let tables = review(&courses, &work, &grades, &[], &[]);
        assert_eq!(tables.len(), 2);

        let first = &tables[0];
        assert_eq!(first.org_unit, 1);
        let pairs: Vec<_> = first.rows.iter().map(|r| (r.work, r.grade)).collect();
        // Sorted by date: Lab 1 (Sep 10), Participation (Oct 1), Essay (Dec 20).
        assert_eq!(pairs, vec![(Some(0), Some(0)), (None, Some(2)), (Some(1), None)]);
        assert_eq!(first.rows[0].outcome, RowOutcome::NewTaskWithGrade);
        assert!(first.rows[0].on, "a ticked grade ticks its row");
        assert_eq!(first.rows[1].outcome, RowOutcome::NewTaskWithGrade);
        assert_eq!(first.rows[2].outcome, RowOutcome::NewTask);
        assert_eq!((first.tasks_added, first.grades_added), (3, 2));

        let second = &tables[1];
        assert_eq!(
            second.rows.iter().map(|r| (r.work, r.grade)).collect::<Vec<_>>(),
            vec![(Some(2), Some(1))]
        );
    }

    #[test]
    fn a_skipped_course_has_no_table() {
        let courses = [plan(1, Destination::Skip), plan(2, Destination::New)];
        let work = [(work(1, 10, "Lab", None, None), true)];
        let tables = review(&courses, &work, &[], &[], &[]);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].org_unit, 2);
        assert!(tables[0].rows.is_empty());
    }

    #[test]
    fn unticked_and_undated_rows_say_so() {
        let courses = [plan(1, Destination::New)];
        let work = [(work(1, 10, "Old lab", Some("2026-09-01"), None), false)];
        let grades = [(grade(1, 7, "Bonus", None), true)];
        let tables = review(&courses, &work, &grades, &[], &[]);
        let outcomes: Vec<_> = tables[0].rows.iter().map(|r| r.outcome).collect();
        assert_eq!(outcomes, vec![RowOutcome::LeftOut, RowOutcome::NoDate]);
        assert_eq!((tables[0].tasks_added, tables[0].grades_added), (0, 0));
    }

    #[test]
    fn what_an_earlier_import_or_the_student_made_is_recognised() {
        let courses = [plan(1, Destination::Existing("c1".into()))];
        let work_items = [
            (work(1, 10, "Lab 1", Some("2026-09-10"), Some(500)), true),
            (work(1, 11, "Essay", Some("2026-12-20"), None), true),
            (work(1, 12, "Reading", Some("2026-12-21"), None), true),
        ];
        let grades = [(grade(1, 500, "Lab 1", Some("2026-09-15")), true)];
        // An earlier import's task for the essay, and the student's own "Lab 1".
        let mut essay = TaskItem::new("t-essay", "Essay");
        essay.class_id = "c1".into();
        essay
            .extra
            .insert("sourceUid".into(), json!(work_items[1].0.source_key(USER)));
        let mut lab = TaskItem::new("t-lab", "lab 1");
        lab.class_id = "c1".into();
        let tables = review(&courses, &work_items, &grades, &[essay, lab], &[]);
        let outcomes: Vec<_> = tables[0].rows.iter().map(|r| r.outcome).collect();
        assert_eq!(
            outcomes,
            vec![
                RowOutcome::GradeForExistingTask,
                RowOutcome::AlreadyThere,
                RowOutcome::NewTask,
            ]
        );
        assert_eq!((tables[0].tasks_added, tables[0].grades_added), (1, 1));
    }

    #[test]
    fn a_grade_already_imported_is_already_there() {
        let courses = [plan(1, Destination::New)];
        let g = grade(1, 9, "Quiz 1", Some("2026-10-01"));
        let existing = GradeItem {
            id: id_of(&g.source_key()),
            class_id: "c1".into(),
            title: "Quiz 1".into(),
            score: 18.0,
            max: 20.0,
            weight: 1.0,
            date: "2026-10-01".into(),
            kind: None,
            deleted_at: None,
            task_id: None,
        };
        let tables = review(&courses, &[], &[(g, true)], &[], &[existing]);
        assert_eq!(tables[0].rows[0].outcome, RowOutcome::AlreadyThere);
        assert!(!tables[0].rows[0].outcome.adds());
    }

    #[test]
    fn past_work_with_a_ticked_grade_is_ticked_too() {
        let mut items = [
            (work(1, 10, "Lab 1", Some("2026-09-10"), Some(500)), false),
            (work(1, 11, "Lab 2", Some("2026-09-17"), Some(501)), false),
            (work(1, 12, "Lab 3", Some("2026-09-24"), None), false),
        ];
        let grades = [
            (grade(1, 500, "Lab one (graded)", Some("2026-09-15")), true),
            // Unticked grade: its work stays as it was.
            (grade(1, 501, "Lab 2", Some("2026-09-20")), false),
        ];
        tick_graded_work(&mut items, &grades);
        assert_eq!(items.map(|(_, on)| on), [true, false, false]);
    }

    #[test]
    fn labels_are_plain_words() {
        assert_eq!(RowOutcome::NewTask.label(), "Adds a task");
        assert!(RowOutcome::GradeForExistingTask.label().contains("ticks off"));
        assert!(RowOutcome::NoDate.label().contains("no date"));
    }
}
