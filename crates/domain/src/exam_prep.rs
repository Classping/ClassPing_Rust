//! Exam prep: a short plan counted back from the exam.
//!
//! Port of the web's `lib/exam-prep.ts` (tests from `lib/exam-prep.test.ts`),
//! which iOS `Logic/ExamPrep.swift` ports too. Five steps rather than seven: a
//! plan a student finishes beats one that's honest about how much revision is
//! possible. Pure: `today` is passed in.

use chrono::{Duration, NaiveDate};

use crate::model::{Subtask, TaskItem};
use crate::study::{StudyMatch, StudySession, study_minutes};

/// (days before the exam, what to do), furthest first. The gaps shrink near
/// the exam because those are the days that actually get used.
const LADDER: [(i64, &str); 5] = [
    (7, "Gather everything, notes, slides, past papers"),
    (5, "First full pass through the material"),
    (3, "Practice questions under time"),
    (2, "Fix the weak spots that pass found"),
    (1, "Final review, formulas, definitions, dates"),
];

/// Minutes of focused work each step is scoped to.
pub const MINUTES_PER_STEP: u32 = 45;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepStep {
    pub days_before: i64,
    pub date: NaiveDate,
    pub focus: &'static str,
    /// The checklist line this becomes.
    pub title: String,
}

fn days(n: i64) -> String {
    format!("{n} day{}", if n == 1 { "" } else { "s" })
}

/// The plan for an exam, as seen from `today`. Steps already behind are left
/// out rather than back-dated: a plan that opens with "7 days before" three
/// days out tells the student they have already failed. An exam that's today,
/// past or undated gets nothing.
pub fn prep_ladder(exam: Option<NaiveDate>, today: NaiveDate) -> Vec<PrepStep> {
    let Some(exam) = exam.filter(|d| *d > today) else {
        return Vec::new();
    };
    LADDER
        .iter()
        .filter_map(|(before, focus)| {
            let date = exam - Duration::days(*before);
            (date >= today).then(|| PrepStep {
                days_before: *before,
                date,
                focus,
                title: format!("{} before · {focus}", days(*before)),
            })
        })
        .collect()
}

/// The ladder as checklist rows, with ids from the caller.
pub fn prep_subtasks(steps: &[PrepStep], mut make_id: impl FnMut() -> String) -> Vec<Subtask> {
    steps
        .iter()
        .map(|s| Subtask {
            id: make_id(),
            title: s.title.clone(),
            done: false,
        })
        .collect()
}

/// Does this checklist already carry a plan? Read from the line titles rather
/// than a stored flag: the checklist is the student's to edit, and a flag
/// would keep claiming a plan after every line was deleted.
pub fn has_prep_ladder(subtasks: &[Subtask]) -> bool {
    LADDER.iter().any(|(before, focus)| {
        let start = format!("{before} day");
        subtasks
            .iter()
            .any(|s| s.title.starts_with(&start) && s.title.contains(focus))
    })
}

/// The next step still ahead of (or on) today: where "Study on …" points.
pub fn next_prep_date(steps: &[PrepStep], today: NaiveDate) -> Option<NaiveDate> {
    steps.iter().find(|s| s.date >= today).map(|s| s.date)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrepProgress {
    /// Whole days from today to the exam; negative once it has passed.
    pub days_left: i64,
    /// Focused minutes already recorded against this task.
    pub logged: u32,
    /// Minutes the steps still ahead are scoped to. Measuring against steps
    /// that can't be climbed any more would report failure for time passing.
    pub target: u32,
    /// 0–1; 1 when the target is met or nothing is left to do.
    pub ratio: f64,
}

pub fn prep_progress(task: &TaskItem, sessions: &[StudySession], today: NaiveDate) -> PrepProgress {
    let target = prep_ladder(task.due, today).len() as u32 * MINUTES_PER_STEP;
    let logged = study_minutes(
        sessions,
        StudyMatch {
            task_id: Some(&task.id),
            ..StudyMatch::default()
        },
    );
    PrepProgress {
        days_left: task.due.map_or(0, |d| (d - today).num_days()),
        logged,
        target,
        ratio: if target == 0 {
            1.0
        } else {
            (f64::from(logged) / f64::from(target)).clamp(0.0, 1.0)
        },
    }
}

/// Write the plan onto the checklist, after any steps already there, and only
/// once (iOS `Store.addPrepSteps`). `false` when there was nothing to add.
pub fn add_prep_steps(task: &mut TaskItem, today: NaiveDate, make_id: impl FnMut() -> String) -> bool {
    if has_prep_ladder(&task.subtasks) {
        return false;
    }
    let rows = prep_subtasks(&prep_ladder(task.due, today), make_id);
    let any = !rows.is_empty();
    task.subtasks.extend(rows);
    any
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::TaskKind;
    use crate::study::StudyMode;

    fn d(s: &str) -> NaiveDate {
        crate::deadline::parse_date(s).unwrap()
    }

    fn exam() -> TaskItem {
        TaskItem {
            kind: TaskKind::Exam,
            due: Some(d("2026-09-20")),
            ..TaskItem::new("e1", "Physics final")
        }
    }

    fn session(id: &str, task: &str, minutes: u32) -> StudySession {
        StudySession {
            id: id.into(),
            task_id: Some(task.into()),
            class_id: None,
            minutes,
            completed_at: 0,
            mode: StudyMode::Timer,
        }
    }

    #[test]
    fn counts_back_from_the_exam_in_local_calendar_days() {
        let dates = |exam, today| -> Vec<String> {
            prep_ladder(Some(d(exam)), d(today))
                .iter()
                .map(|s| s.date.to_string())
                .collect()
        };
        assert_eq!(
            dates("2026-09-20", "2026-09-01"),
            [
                "2026-09-13",
                "2026-09-15",
                "2026-09-17",
                "2026-09-18",
                "2026-09-19"
            ]
        );
        assert_eq!(
            dates("2026-10-02", "2026-09-20"),
            [
                "2026-09-25",
                "2026-09-27",
                "2026-09-29",
                "2026-09-30",
                "2026-10-01"
            ]
        );
    }

    #[test]
    fn drops_steps_already_behind_the_student() {
        let left: Vec<i64> = prep_ladder(Some(d("2026-09-20")), d("2026-09-18"))
            .iter()
            .map(|s| s.days_before)
            .collect();
        assert_eq!(left, [2, 1]);
    }

    #[test]
    fn nothing_for_an_exam_today_past_or_undated() {
        assert!(prep_ladder(Some(d("2026-09-20")), d("2026-09-20")).is_empty());
        assert!(prep_ladder(Some(d("2026-09-19")), d("2026-09-20")).is_empty());
        assert!(prep_ladder(None, d("2026-09-20")).is_empty());
    }

    #[test]
    fn every_step_says_what_to_do() {
        let steps = prep_ladder(Some(d("2026-09-20")), d("2026-09-01"));
        assert_eq!(
            steps[0].title,
            "7 days before · Gather everything, notes, slides, past papers"
        );
        assert!(steps[4].title.starts_with("1 day before ·"));
    }

    #[test]
    fn the_plan_is_written_once_and_recognised() {
        let mut t = exam();
        t.subtasks.push(Subtask {
            id: "own".into(),
            title: "Read chapter 4".into(),
            done: false,
        });
        assert!(!has_prep_ladder(&t.subtasks));
        let mut n = 0;
        let mut id = || {
            n += 1;
            format!("step-{n}")
        };
        assert!(add_prep_steps(&mut t, d("2026-09-01"), &mut id));
        assert_eq!(t.subtasks.len(), 6);
        assert_eq!(t.subtasks[1].id, "step-1");
        assert!(has_prep_ladder(&t.subtasks));
        assert!(!add_prep_steps(&mut t, d("2026-09-01"), &mut id), "only once");
        // Deleting every line stops it claiming a plan.
        t.subtasks.truncate(1);
        assert!(!has_prep_ladder(&t.subtasks));
    }

    #[test]
    fn points_at_the_next_step_still_ahead() {
        let steps = prep_ladder(Some(d("2026-09-20")), d("2026-09-01"));
        assert_eq!(next_prep_date(&steps, d("2026-09-14")), Some(d("2026-09-15")));
        assert_eq!(next_prep_date(&steps, d("2026-09-13")), Some(d("2026-09-13")));
        assert_eq!(next_prep_date(&[], d("2026-09-14")), None);
    }

    #[test]
    fn progress_counts_this_tasks_sessions_against_reachable_steps() {
        let p = prep_progress(&exam(), &[], d("2026-09-18"));
        assert_eq!((p.target, p.days_left, p.logged, p.ratio), (90, 2, 0, 0.0));
        let logged = [session("s1", "e1", 30), session("s2", "other", 90)];
        assert_eq!(prep_progress(&exam(), &logged, d("2026-09-18")).logged, 30);
        // Over the target clamps to 1.
        assert_eq!(
            prep_progress(&exam(), &[session("s", "e1", 240)], d("2026-09-19")).ratio,
            1.0
        );
        // Nothing left to schedule counts as complete, and time keeps moving.
        let after = prep_progress(&exam(), &[], d("2026-09-21"));
        assert_eq!((after.target, after.ratio, after.days_left), (0, 1.0, -1));
    }
}
