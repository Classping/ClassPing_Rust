//! Turning the reviewed preview into planner rows, without touching the
//! planner: the caller saves everything returned in one transaction.
//!
//! The rules are iOS `Store.importBrightspaceGrades`, extended to classes
//! and work:
//!
//! - An import only adds. It never deletes, and a row an earlier import made
//!   (matched by `sourceUid`, or by the grade's deterministic id) is left as
//!   the student edited it.
//! - A graded item is finished work, so it ticks its task off: the task made
//!   from its assignment folder, else an open task with the same title, else
//!   a finished task is added. The grade links to it, so the "How did it go?"
//!   check-in doesn't ask for a result ClassPing already has. Repeating tasks
//!   are never ticked here; only the student's own tick schedules the next.
//! - A grade the student deleted comes back only when they tick it again,
//!   with Brightspace's current values.

use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveTime;
use serde_json::json;

use super::meetings::match_key;
use super::{CourseTitle, Meeting, RemoteCourse, RemoteGrade, RemoteWork, kinds, short_code};
use crate::deadline::format_minutes;
use crate::model::{ClassItem, ClassMeeting, GradeItem, SubjectColor, TaskItem};
use crate::paste_schedule::{Column, PasteRow, parse_row};
use crate::recurrence::repeat_of;

/// Where one Brightspace course goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    /// A new ClassPing class, built from the course's meeting rows.
    New,
    /// A class the student already has (its id). Its times aren't changed.
    Existing(String),
    /// Left out, with everything in it.
    Skip,
}

/// One course under review.
#[derive(Debug, Clone, PartialEq)]
pub struct CoursePlan {
    pub course: RemoteCourse,
    pub title: CourseTitle,
    pub destination: Destination,
    /// Editable meeting rows, in the paste-timetable shape. Used only for a
    /// new class. A row with no days and no times means "no set times yet".
    pub rows: Vec<PasteRow>,
}

/// What the student ticked.
pub struct ImportChoice<'a> {
    pub user_id: &'a str,
    pub courses: &'a [CoursePlan],
    pub work: &'a [(RemoteWork, bool)],
    pub grades: &'a [(RemoteGrade, bool)],
    /// The weight of a grade Brightspace gives none (iOS: 1).
    pub default_weight: f64,
}

/// The planner as it stands, and the instant this import happens.
pub struct PlannerNow<'a> {
    pub classes: &'a [ClassItem],
    pub tasks: &'a [TaskItem],
    pub grades: &'a [GradeItem],
    /// ISO instant for `completedAt` on tasks this import finishes.
    pub completed_at: &'a str,
}

/// What one import would change, for the screen to say exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportSummary {
    pub classes_added: usize,
    pub tasks_added: usize,
    /// Open tasks that are now ticked off by a grade.
    pub tasks_completed: usize,
    pub grades_added: usize,
    /// Grades the student had deleted and chose to bring back.
    pub grades_restored: usize,
    /// Ticked items already in the planner, left alone.
    pub already_there: usize,
}

impl ImportSummary {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// "Added 4 classes, 12 tasks and 9 grades." for the result line.
    pub fn sentence(&self) -> String {
        fn count(n: usize, one: &str, many: &str) -> Option<String> {
            match n {
                0 => None,
                1 => Some(format!("1 {one}")),
                n => Some(format!("{n} {many}")),
            }
        }
        let added: Vec<String> = [
            count(self.classes_added, "class", "classes"),
            count(self.tasks_added, "task", "tasks"),
            count(self.grades_added + self.grades_restored, "grade", "grades"),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut out = match added.len() {
            0 => "Nothing new to add.".to_owned(),
            1 => format!("Added {}.", added[0]),
            n => format!("Added {} and {}.", added[..n - 1].join(", "), added[n - 1]),
        };
        if let Some(done) = count(self.tasks_completed, "task", "tasks") {
            out.push_str(&format!(" Ticked off {done} with a grade."));
        }
        if self.already_there > 0 {
            out.push_str(&format!(" {} already in your planner.", self.already_there));
        }
        out
    }
}

/// The rows to save. All new or changed; nothing here is a delete.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ImportOutcome {
    pub classes: Vec<ClassItem>,
    pub tasks: Vec<TaskItem>,
    pub grades: Vec<GradeItem>,
    pub summary: ImportSummary,
}

fn source_uid(extra: &crate::model::Extra) -> Option<&str> {
    extra.get("sourceUid").and_then(|v| v.as_str())
}

/// The best guess for where a course goes (iOS
/// `suggestedBrightspaceDestination`): the class an earlier import made,
/// then an active class with the same name or code, then one whose name
/// appears in the course's name when only one does. Otherwise a new class.
pub fn suggested_destination(
    course: &RemoteCourse,
    title: &CourseTitle,
    classes: &[ClassItem],
) -> Destination {
    if let Some(made) = classes
        .iter()
        .find(|c| c.deleted_at.is_none() && source_uid(&c.extra) == Some(course.source_key().as_str()))
    {
        return Destination::Existing(made.id.clone());
    }
    let active: Vec<&ClassItem> = classes.iter().filter(|c| c.is_active()).collect();
    let wanted = [match_key(&title.title), match_key(&course.name)];
    let code = title.code.as_deref().map(match_key);
    if let Some(same) = active.iter().find(|c| {
        let key = match_key(&c.name);
        wanted.contains(&key)
            || code
                .as_ref()
                .is_some_and(|k| *k == key || *k == match_key(&c.short))
    }) {
        return Destination::Existing(same.id.clone());
    }
    let full = match_key(&course.name);
    let contained: Vec<&&ClassItem> = active
        .iter()
        .filter(|c| {
            let key = match_key(&c.name);
            key.len() >= 4 && full.contains(&key)
        })
        .collect();
    if let [only] = contained[..] {
        return Destination::Existing(only.id.clone());
    }
    Destination::New
}

fn days_text(m: &Meeting) -> String {
    m.days
        .iter()
        .map(|d| d.short_name())
        .collect::<Vec<_>>()
        .join("/")
}

/// The editable rows for a course: one per recognised meeting, or one blank
/// row ("no set times yet") when nothing was recognised.
pub fn course_rows(title: &CourseTitle, meetings: &[Meeting]) -> Vec<PasteRow> {
    let row = |m: Option<&Meeting>| {
        let mut r = PasteRow::default();
        r.selected = true;
        r.set(Column::Name, &title.title);
        if let Some(m) = m {
            r.set(Column::Days, &days_text(m));
            r.set(Column::Start, &format_minutes(u32::from(m.start)));
            r.set(Column::End, &format_minutes(u32::from(m.end)));
            r.set(Column::Room, m.room.as_deref().unwrap_or_default());
        }
        r
    };
    if meetings.is_empty() {
        vec![row(None)]
    } else {
        meetings.iter().map(|m| row(Some(m))).collect()
    }
}

/// True for a row the student left without days or times: a class with no
/// set times yet, not a mistake.
pub fn untimed(row: &PasteRow) -> bool {
    [Column::Days, Column::Start, Column::End]
        .iter()
        .all(|c| row.get(*c).trim().is_empty())
}

/// A new class from a course's rows, checked by the paste parser.
fn new_class(
    plan: &CoursePlan,
    color: SubjectColor,
    new_id: &mut dyn FnMut() -> String,
) -> Result<ClassItem, String> {
    let rows: Vec<&PasteRow> = plan.rows.iter().filter(|r| r.selected).collect();
    let name = rows
        .iter()
        .map(|r| r.get(Column::Name).trim())
        .find(|n| !n.is_empty())
        .unwrap_or(&plan.title.title)
        .to_owned();
    let mut meetings = Vec::new();
    for row in rows.iter().filter(|r| !untimed(r)) {
        let m = parse_row(row).map_err(|e| format!("{name}: {e}"))?;
        let meeting = Meeting {
            days: m.days,
            start: m.start,
            end: m.end,
            room: m.room,
        };
        if !meetings.contains(&meeting) {
            meetings.push(meeting);
        }
    }
    if meetings.len() > crate::meetings::MAX_MEETINGS {
        return Err(format!(
            "{name}: a class can have at most {} meeting times.",
            crate::meetings::MAX_MEETINGS
        ));
    }
    let mut c = ClassItem {
        short: short_code(&plan.title),
        color,
        remind_before: 15,
        ..ClassItem::new(new_id(), &name)
    };
    let mut times = meetings.into_iter();
    if let Some(first) = times.next() {
        c.days = first.days;
        c.start = first.start;
        c.end = first.end;
        c.room = first.room;
    }
    c.additional_meetings = times
        .map(|m| ClassMeeting {
            id: new_id(),
            days: m.days,
            start: m.start,
            end: m.end,
            room: m.room,
            label: None,
        })
        .collect();
    c.extra.insert("alarm".into(), json!(true));
    c.extra
        .insert("sourceUid".into(), json!(plan.course.source_key()));
    Ok(c)
}

pub(super) fn same_title(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

fn finish(task: &mut TaskItem, completed_at: &str) {
    task.done = true;
    task.extra.insert("completedAt".into(), json!(completed_at));
}

/// Everything the reviewed choice adds, or the first row that can't be read.
pub fn plan_import(
    choice: &ImportChoice<'_>,
    planner: &PlannerNow<'_>,
    new_id: &mut dyn FnMut() -> String,
    grade_id: &dyn Fn(&str) -> String,
) -> Result<ImportOutcome, String> {
    let mut out = ImportOutcome::default();

    // 1. Classes: where each course's work goes.
    let live_classes = planner.classes.iter().filter(|c| c.deleted_at.is_none()).count();
    let mut class_of: BTreeMap<i64, String> = BTreeMap::new();
    for plan in choice.courses {
        let id = match &plan.destination {
            Destination::Skip => continue,
            Destination::Existing(id) => {
                if !planner
                    .classes
                    .iter()
                    .any(|c| c.id == *id && c.deleted_at.is_none())
                {
                    continue;
                }
                id.clone()
            }
            Destination::New => {
                let key = plan.course.source_key();
                if let Some(made) = planner
                    .classes
                    .iter()
                    .find(|c| c.deleted_at.is_none() && source_uid(&c.extra) == Some(key.as_str()))
                {
                    made.id.clone()
                } else {
                    let n = live_classes + out.classes.len();
                    let color = SubjectColor::ALL[n % SubjectColor::ALL.len()];
                    let c = new_class(plan, color, new_id)?;
                    let id = c.id.clone();
                    out.classes.push(c);
                    out.summary.classes_added += 1;
                    id
                }
            }
        };
        class_of.insert(plan.course.id, id);
    }

    // Tasks as they will stand: the planner's, then this import's.
    let mut tasks: Vec<TaskItem> = planner.tasks.to_vec();
    let mut touched: BTreeSet<String> = BTreeSet::new();
    let has_source = |tasks: &[TaskItem], key: &str| {
        tasks
            .iter()
            .position(|t| t.is_live() && source_uid(&t.extra) == Some(key))
    };

    // 2. Work: assignments, quizzes and exams to do.
    for (w, on) in choice.work {
        let Some(class_id) = class_of.get(&w.org_unit).filter(|_| *on) else {
            continue;
        };
        let key = w.source_key(choice.user_id);
        let mine = tasks.iter().any(|t| {
            t.is_live() && t.class_id == *class_id && repeat_of(t).is_none() && same_title(&t.title, &w.title)
        });
        if has_source(&tasks, &key).is_some() || mine {
            out.summary.already_there += 1;
            continue;
        }
        let mut t = TaskItem::new(new_id(), w.title.trim());
        t.class_id = class_id.clone();
        t.kind = w.kind;
        t.due = w.due.map(|d| d.date());
        t.due_time = w.due.map(|d| d.time()).filter(|t| *t != NaiveTime::MIN);
        t.extra.insert("sourceUid".into(), json!(key));
        touched.insert(t.id.clone());
        tasks.push(t);
        out.summary.tasks_added += 1;
    }

    // 3. Grades, each ticking off the work it marks.
    let mut grades: Vec<GradeItem> = planner.grades.to_vec();
    for (g, on) in choice.grades {
        let (Some(class_id), Some(date)) = (class_of.get(&g.org_unit).filter(|_| *on), g.date) else {
            continue;
        };
        let id = grade_id(&g.source_key());
        let existing = grades.iter().position(|x| x.id == id);
        if existing.is_some_and(|i| grades[i].deleted_at.is_none()) {
            out.summary.already_there += 1;
            continue;
        }
        let title = g.title.trim().to_owned();
        let (task_kind, grade_kind) = kinds(&title);
        let linked: BTreeSet<&str> = grades
            .iter()
            .filter(|x| x.deleted_at.is_none())
            .filter_map(|x| x.task_id.as_deref())
            .collect();
        // The folder this grade marks, when Brightspace links them.
        let folder = choice
            .work
            .iter()
            .find(|(w, _)| w.org_unit == g.org_unit && w.grade_object == Some(g.object_id))
            .map(|(w, _)| w.source_key(choice.user_id));
        let found = has_source(&tasks, &g.source_key())
            .or_else(|| folder.as_deref().and_then(|k| has_source(&tasks, k)))
            .or_else(|| {
                tasks.iter().position(|t| {
                    t.is_live()
                        && t.class_id == *class_id
                        && repeat_of(t).is_none()
                        && !linked.contains(t.id.as_str())
                        && same_title(&t.title, &title)
                })
            });
        let task_id = match found {
            Some(i) => {
                if !tasks[i].done && repeat_of(&tasks[i]).is_none() {
                    finish(&mut tasks[i], planner.completed_at);
                    // A task this import adds is counted once, as added.
                    if !touched.contains(&tasks[i].id) {
                        out.summary.tasks_completed += 1;
                    }
                    touched.insert(tasks[i].id.clone());
                }
                tasks[i].id.clone()
            }
            None => {
                let mut t = TaskItem::new(new_id(), &title);
                t.class_id = class_id.clone();
                t.kind = task_kind;
                t.due = Some(date);
                t.extra.insert("sourceUid".into(), json!(g.source_key()));
                finish(&mut t, planner.completed_at);
                touched.insert(t.id.clone());
                out.summary.tasks_added += 1;
                let id = t.id.clone();
                tasks.push(t);
                id
            }
        };
        let grade = GradeItem {
            id,
            class_id: class_id.clone(),
            title,
            score: g.points,
            max: g.possible,
            weight: g.weight.unwrap_or(choice.default_weight),
            date: date.format("%Y-%m-%d").to_string(),
            kind: Some(grade_kind),
            deleted_at: None,
            task_id: Some(task_id),
        };
        match existing {
            Some(i) => {
                grades[i] = grade.clone();
                out.summary.grades_restored += 1;
            }
            None => {
                grades.push(grade.clone());
                out.summary.grades_added += 1;
            }
        }
        out.grades.push(grade);
    }

    out.tasks = tasks.into_iter().filter(|t| touched.contains(&t.id)).collect();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brightspace::{WorkSource, read_course_title};
    use crate::model::{DayIndex, GradeKind, TaskKind};
    use chrono::{NaiveDate, NaiveDateTime};

    fn course(id: i64, name: &str) -> RemoteCourse {
        RemoteCourse {
            id,
            name: name.into(),
            code: None,
            description: None,
            final_percent: None,
        }
    }

    fn plan(c: RemoteCourse, destination: Destination, meetings: &[Meeting]) -> CoursePlan {
        let title = read_course_title(&c.name, None);
        let rows = course_rows(&title, meetings);
        CoursePlan {
            course: c,
            title,
            destination,
            rows,
        }
    }

    fn mwf() -> Meeting {
        Meeting {
            days: [0, 2, 4].iter().filter_map(|d| DayIndex::new(*d)).collect(),
            start: 600,
            end: 650,
            room: Some("Neville 101".into()),
        }
    }

    fn due(s: &str) -> Option<NaiveDateTime> {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").ok()
    }

    fn work(org: i64, id: i64, title: &str, grade_object: Option<i64>) -> RemoteWork {
        RemoteWork {
            org_unit: org,
            source: WorkSource::Dropbox,
            id,
            title: title.into(),
            due: due("2026-12-10 23:59"),
            kind: TaskKind::Assignment,
            grade_object,
        }
    }

    fn grade(org: i64, object: i64, title: &str) -> RemoteGrade {
        RemoteGrade {
            user_id: "42".into(),
            org_unit: org,
            object_id: object,
            title: title.into(),
            points: 9.0,
            possible: 10.0,
            weight: None,
            date: NaiveDate::from_ymd_opt(2026, 10, 1),
        }
    }

    struct Ids(u32);
    impl Ids {
        fn next(&mut self) -> String {
            self.0 += 1;
            format!("id-{}", self.0)
        }
    }

    fn grade_id(key: &str) -> String {
        format!("g:{key}")
    }

    fn run(
        courses: &[CoursePlan],
        w: &[(RemoteWork, bool)],
        g: &[(RemoteGrade, bool)],
        classes: &[ClassItem],
        tasks: &[TaskItem],
        grades: &[GradeItem],
    ) -> Result<ImportOutcome, String> {
        let mut ids = Ids(0);
        plan_import(
            &ImportChoice {
                user_id: "42",
                courses,
                work: w,
                grades: g,
                default_weight: 1.0,
            },
            &PlannerNow {
                classes,
                tasks,
                grades,
                completed_at: "2026-12-05T12:00:00.000Z",
            },
            &mut || ids.next(),
            &grade_id,
        )
    }

    #[test]
    fn rows_show_recognised_times_in_the_paste_shape() {
        let title = read_course_title("COS 125 Intro to Problem Solving", None);
        let rows = course_rows(&title, &[mwf()]);
        assert_eq!(rows[0].get(Column::Name), "Intro to Problem Solving");
        assert_eq!(rows[0].get(Column::Days), "Mon/Wed/Fri");
        assert_eq!(rows[0].get(Column::Start), "10:00 AM");
        assert_eq!(rows[0].get(Column::End), "10:50 AM");
        assert!(
            parse_row(&rows[0]).is_ok(),
            "the paste parser reads its own rows back"
        );
        assert!(untimed(&course_rows(&title, &[])[0]));
    }

    #[test]
    fn a_new_class_gets_its_times_code_and_source() {
        let courses = [plan(
            course(7, "COS 125 Intro to Problem Solving"),
            Destination::New,
            &[mwf()],
        )];
        let out = run(&courses, &[], &[], &[], &[], &[]).unwrap();
        assert_eq!(out.summary.classes_added, 1);
        let c = &out.classes[0];
        assert_eq!(c.name, "Intro to Problem Solving");
        assert_eq!(c.short, "COS125");
        assert_eq!(c.days.len(), 3);
        assert_eq!((c.start, c.end), (600, 650));
        assert_eq!(c.room.as_deref(), Some("Neville 101"));
        assert_eq!(c.extra["sourceUid"], "brightspace:ums:course:7");
    }

    #[test]
    fn a_class_without_times_is_still_added() {
        let courses = [plan(course(7, "Online Seminar"), Destination::New, &[])];
        let out = run(&courses, &[], &[], &[], &[], &[]).unwrap();
        assert!(out.classes[0].days.is_empty());
    }

    #[test]
    fn half_filled_times_are_refused_with_the_class_named() {
        let mut p = plan(course(7, "Biology"), Destination::New, &[]);
        p.rows[0].set(Column::Days, "Mon");
        let e = run(&[p], &[], &[], &[], &[], &[]).unwrap_err();
        assert!(e.starts_with("Biology: "), "{e}");
    }

    #[test]
    fn an_earlier_import_is_reused_not_repeated() {
        let mut made = ClassItem::new("c1", "Intro");
        made.extra
            .insert("sourceUid".into(), json!("brightspace:ums:course:7"));
        let courses = [plan(course(7, "COS 125 Intro"), Destination::New, &[])];
        let w = [(work(7, 1, "Essay", None), true)];
        let out = run(&courses, &w, &[], &[made], &[], &[]).unwrap();
        assert!(out.classes.is_empty());
        assert_eq!(out.tasks[0].class_id, "c1");
    }

    #[test]
    fn suggestions_match_source_then_name_then_code() {
        let mut made = ClassItem::new("c1", "Something else");
        made.extra
            .insert("sourceUid".into(), json!("brightspace:ums:course:7"));
        let same = ClassItem::new("c2", "Basic Biology");
        let mut coded = ClassItem::new("c3", "Calc");
        coded.short = "MAT126".into();
        let classes = [made, same, coded];
        let pick = |id: i64, name: &str| {
            let c = course(id, name);
            suggested_destination(&c, &read_course_title(name, None), &classes)
        };
        assert_eq!(pick(7, "Anything"), Destination::Existing("c1".into()));
        assert_eq!(
            pick(8, "BIO 100 Basic Biology"),
            Destination::Existing("c2".into())
        );
        assert_eq!(pick(9, "MAT 126 Calculus II"), Destination::Existing("c3".into()));
        assert_eq!(pick(10, "PHY 111 Physics"), Destination::New);
    }

    #[test]
    fn work_becomes_tasks_once() {
        let courses = [plan(course(7, "Bio"), Destination::Existing("c1".into()), &[])];
        let classes = [ClassItem::new("c1", "Bio")];
        let w = [
            (work(7, 1, "Essay 1", None), true),
            (work(7, 2, "Essay 2", None), false),
            (work(8, 3, "Other course", None), true),
        ];
        let out = run(&courses, &w, &[], &classes, &[], &[]).unwrap();
        assert_eq!(out.tasks.len(), 1);
        let t = &out.tasks[0];
        assert_eq!(t.due.unwrap().to_string(), "2026-12-10");
        assert_eq!(t.due_time.unwrap().to_string(), "23:59:00");
        assert_eq!(t.extra["sourceUid"], "brightspace:ums:user:42:course:7:dropbox:1");
        // Again: nothing new.
        let again = run(&courses, &w, &[], &classes, &out.tasks, &[]).unwrap();
        assert!(again.tasks.is_empty());
        assert_eq!(again.summary.already_there, 1);
    }

    #[test]
    fn a_task_the_student_typed_is_not_doubled() {
        let courses = [plan(course(7, "Bio"), Destination::Existing("c1".into()), &[])];
        let mut mine = TaskItem::new("t1", "essay 1 ");
        mine.class_id = "c1".into();
        let w = [(work(7, 1, "Essay 1", None), true)];
        let out = run(&courses, &w, &[], &[ClassItem::new("c1", "Bio")], &[mine], &[]).unwrap();
        assert!(out.tasks.is_empty());
    }

    #[test]
    fn a_grade_ticks_off_its_linked_folder_task() {
        let courses = [plan(course(7, "Bio"), Destination::Existing("c1".into()), &[])];
        let w = [(work(7, 1, "Essay One (upload)", Some(55)), true)];
        let g = [(grade(7, 55, "Essay 1"), true)];
        let out = run(&courses, &w, &g, &[ClassItem::new("c1", "Bio")], &[], &[]).unwrap();
        assert_eq!(out.tasks.len(), 1, "one task, made and finished together");
        assert!(out.tasks[0].done);
        assert_eq!(out.summary.tasks_added, 1);
        assert_eq!(out.summary.tasks_completed, 0);
        let grade = &out.grades[0];
        assert_eq!(grade.task_id.as_deref(), Some(out.tasks[0].id.as_str()));
        assert_eq!(grade.id, "g:brightspace:ums:user:42:grade:7:55");
        assert_eq!(grade.weight, 1.0);
        assert_eq!(grade.kind, Some(GradeKind::Assignment));
    }

    #[test]
    fn a_grade_ticks_off_an_open_task_with_its_title() {
        let courses = [plan(course(7, "Bio"), Destination::Existing("c1".into()), &[])];
        let mut open = TaskItem::new("t1", "Quiz 2");
        open.class_id = "c1".into();
        let g = [(grade(7, 3, "Quiz 2"), true)];
        let out = run(&courses, &[], &g, &[ClassItem::new("c1", "Bio")], &[open], &[]).unwrap();
        assert_eq!(out.summary.tasks_completed, 1);
        assert!(out.tasks[0].done);
        assert_eq!(out.tasks[0].extra["completedAt"], "2026-12-05T12:00:00.000Z");
        assert_eq!(out.grades[0].kind, Some(GradeKind::Quiz));
    }

    #[test]
    fn a_grade_without_a_task_adds_a_finished_one() {
        let courses = [plan(course(7, "Bio"), Destination::Existing("c1".into()), &[])];
        let g = [(grade(7, 3, "Lab report"), true)];
        let out = run(&courses, &[], &g, &[ClassItem::new("c1", "Bio")], &[], &[]).unwrap();
        assert_eq!(out.summary.tasks_added, 1);
        assert!(out.tasks[0].done);
        assert_eq!(out.tasks[0].due, NaiveDate::from_ymd_opt(2026, 10, 1));
    }

    #[test]
    fn kept_grades_stay_edited_and_deleted_ones_come_back_only_when_ticked() {
        let courses = [plan(course(7, "Bio"), Destination::Existing("c1".into()), &[])];
        let classes = [ClassItem::new("c1", "Bio")];
        let g = [(grade(7, 3, "Lab"), true)];
        let first = run(&courses, &[], &g, &classes, &[], &[]).unwrap();
        let mut edited = first.grades[0].clone();
        edited.score = 10.0;
        let again = run(
            &courses,
            &[],
            &g,
            &classes,
            &first.tasks,
            std::slice::from_ref(&edited),
        )
        .unwrap();
        assert!(again.grades.is_empty());
        assert_eq!(again.summary.already_there, 1);

        let mut deleted = edited.clone();
        deleted.deleted_at = Some(1);
        let unticked = [(grade(7, 3, "Lab"), false)];
        let none = run(
            &courses,
            &[],
            &unticked,
            &classes,
            &first.tasks,
            std::slice::from_ref(&deleted),
        )
        .unwrap();
        assert!(none.grades.is_empty());
        let back = run(&courses, &[], &g, &classes, &first.tasks, &[deleted]).unwrap();
        assert_eq!(back.summary.grades_restored, 1);
        assert_eq!(back.grades[0].score, 9.0);
        assert_eq!(back.grades[0].deleted_at, None);
    }

    #[test]
    fn skipped_courses_take_their_work_with_them() {
        let courses = [plan(course(7, "Bio"), Destination::Skip, &[])];
        let w = [(work(7, 1, "Essay", None), true)];
        let g = [(grade(7, 3, "Lab"), true)];
        let out = run(&courses, &w, &g, &[], &[], &[]).unwrap();
        assert_eq!(out, ImportOutcome::default());
    }

    #[test]
    fn the_summary_reads_as_a_sentence() {
        let s = ImportSummary {
            classes_added: 4,
            tasks_added: 12,
            tasks_completed: 1,
            grades_added: 9,
            grades_restored: 0,
            already_there: 2,
        };
        assert_eq!(
            s.sentence(),
            "Added 4 classes, 12 tasks and 9 grades. Ticked off 1 task with a grade. 2 already in your planner."
        );
        assert_eq!(ImportSummary::default().sentence(), "Nothing new to add.");
    }

    #[test]
    fn a_repeating_task_is_never_ticked_by_a_grade() {
        let courses = [plan(course(7, "Bio"), Destination::Existing("c1".into()), &[])];
        let mut weekly = TaskItem::new("t1", "Reading quiz");
        weekly.class_id = "c1".into();
        weekly.extra.insert("repeat".into(), json!("weekly"));
        let g = [(grade(7, 3, "Reading quiz"), true)];
        let out = run(&courses, &[], &g, &[ClassItem::new("c1", "Bio")], &[weekly], &[]).unwrap();
        assert_eq!(out.summary.tasks_completed, 0);
        assert!(out.tasks.iter().all(|t| t.id != "t1"));
    }
}
