//! The study timer sheet as data: what to show for one task's session, and
//! the record a finished focus block becomes.
//!
//! Web: `components/StudyTimer.tsx`, opened from `app/(app)/tasks/[id]`
//! ("Start studying"). The rules (plans, the clock, which block is credited)
//! live in `classping_domain::study`; this module only turns them into the
//! sheet's strings and the ring's shape, so it's tested without a window.

use classping_domain::study::{
    Advance, Dot, MAX_BLOCK_MINUTES, PRESETS, Phase, ROUND_CHOICES, StudyMatch, StudyMode, StudySession,
    Timer, focused_label, study_minutes,
};
use classping_domain::{TaskItem, TaskKind};

/// A session in progress for one task.
#[derive(Debug, Clone)]
pub struct Run {
    pub timer: Timer,
    pub task_id: String,
    pub class_id: Option<String>,
    pub title: String,
    /// Whether "Mark it done" may be offered when the session ends. Withheld
    /// for a task already done, so the button can never un-tick it.
    pub can_finish: bool,
}

impl Run {
    pub fn open(task: &TaskItem) -> Self {
        Self {
            timer: Timer::default(),
            task_id: task.id.clone(),
            // The web stores `task.classId || null`: an Inbox task has none.
            class_id: (!task.class_id.is_empty()).then(|| task.class_id.clone()),
            title: task.title.clone(),
            can_finish: !task.done,
        }
    }

    /// The study record for a block that just ended, if it was focus time.
    pub fn record(&self, advance: &Advance, id: String, now_ms: i64) -> Option<StudySession> {
        advance.focus_minutes.map(|minutes| StudySession {
            id,
            task_id: Some(self.task_id.clone()),
            class_id: self.class_id.clone(),
            minutes,
            completed_at: now_ms,
            mode: advance.mode,
        })
    }
}

/// Whether a task offers "Start studying": open, and not a plain reminder.
pub fn can_study(task: &TaskItem) -> bool {
    !task.done && task.kind != TaskKind::Reminder
}

/// The task editor's "Focused" line for a saved task.
pub fn focused_line(sessions: &[StudySession], task_id: &str) -> String {
    focused_label(study_minutes(
        sessions,
        StudyMatch {
            task_id: Some(task_id),
            ..StudyMatch::default()
        },
    ))
}

#[derive(Debug, Clone, PartialEq)]
pub struct SheetView {
    /// "setup", "running", "paused" or "done".
    pub phase: &'static str,
    pub pomodoro: bool,
    pub eyebrow: String,
    pub title: String,
    pub presets: Vec<i32>,
    pub minutes: i32,
    pub minutes_text: String,
    pub focus: i32,
    pub rounds: i32,
    pub round_choices: Vec<i32>,
    pub summary: String,
    pub start_label: String,
    pub clock: String,
    pub caption: String,
    /// The ring's arc as Slint path commands, in a 180×180 box.
    pub ring: String,
    /// How much of the block has gone, 0 to 1 (focus mode's line).
    pub progress: f32,
    pub is_break: bool,
    /// 0 done, 1 current, 2 still ahead.
    pub dots: Vec<i32>,
    pub done_line: String,
    pub can_finish: bool,
    pub toggle_label: String,
    pub zen: bool,
    pub zen_heading: String,
    pub max_minutes: i32,
}

fn phase_name(p: Phase) -> &'static str {
    match p {
        Phase::Setup => "setup",
        Phase::Running => "running",
        Phase::Paused => "paused",
        Phase::Done => "done",
    }
}

fn int(n: u32) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

/// The ring's progress arc: centre (90, 90), radius 74, starting at twelve
/// o'clock and running clockwise. Empty at 0, a full circle (two half arcs,
/// since one SVG arc can't close on itself) at 1.
pub fn ring_path(progress: f32) -> String {
    let p = f64::from(progress.clamp(0.0, 1.0));
    if p <= 0.0005 {
        return String::new();
    }
    if p >= 0.9995 {
        return "M 90 16 A 74 74 0 1 1 90 164 A 74 74 0 1 1 90 16".into();
    }
    let angle = p * std::f64::consts::TAU - std::f64::consts::FRAC_PI_2;
    let (x, y) = (90.0 + 74.0 * angle.cos(), 90.0 + 74.0 * angle.sin());
    let large = u8::from(p > 0.5);
    format!("M 90 16 A 74 74 0 {large} 1 {x:.2} {y:.2}")
}

pub fn sheet_view(run: &Run, now_ms: i64) -> SheetView {
    let t = &run.timer;
    let v = t.view(now_ms, &run.title);
    SheetView {
        phase: phase_name(t.phase),
        pomodoro: t.mode == StudyMode::Pomodoro,
        // The web sets these small headings in capitals with CSS; Slint text
        // has no text-transform, so they're uppercased here.
        eyebrow: v.eyebrow.to_uppercase(),
        title: v.title,
        presets: PRESETS.iter().copied().map(int).collect(),
        minutes: int(t.minutes),
        minutes_text: t.minutes_text.clone(),
        focus: int(t.config.focus),
        rounds: int(t.config.rounds),
        round_choices: ROUND_CHOICES.iter().copied().map(int).collect(),
        summary: v.pomodoro_summary,
        start_label: v.start_label,
        clock: v.clock,
        caption: v.clock_caption,
        ring: ring_path(v.progress),
        progress: v.progress.clamp(0.0, 1.0),
        is_break: v.is_break,
        dots: v
            .dots
            .iter()
            .map(|d| match d {
                Dot::Done => 0,
                Dot::Current => 1,
                Dot::Ahead => 2,
            })
            .collect(),
        done_line: v.done_line,
        can_finish: run.can_finish,
        toggle_label: v.toggle_label,
        zen: t.zen && matches!(t.phase, Phase::Running | Phase::Paused),
        zen_heading: v.zen_heading.to_uppercase(),
        max_minutes: int(MAX_BLOCK_MINUTES),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(kind: TaskKind, done: bool, class_id: &str) -> TaskItem {
        TaskItem {
            class_id: class_id.into(),
            kind,
            done,
            ..TaskItem::new("t1", "Essay")
        }
    }

    #[test]
    fn reminders_and_finished_tasks_have_no_study_button() {
        assert!(can_study(&task(TaskKind::Assignment, false, "bio")));
        assert!(!can_study(&task(TaskKind::Reminder, false, "bio")));
        assert!(!can_study(&task(TaskKind::Exam, true, "bio")));
    }

    #[test]
    fn a_finished_focus_block_becomes_a_record_and_a_break_does_not() {
        let run = Run::open(&task(TaskKind::Assignment, false, ""));
        assert_eq!(run.class_id, None, "an Inbox task records no class");
        let focus = Advance {
            focus_minutes: Some(25),
            mode: StudyMode::Pomodoro,
            title: String::new(),
            body: String::new(),
        };
        let s = run.record(&focus, "s1".into(), 99).unwrap();
        assert_eq!(
            (s.task_id.as_deref(), s.minutes, s.completed_at),
            (Some("t1"), 25, 99)
        );
        assert_eq!(s.mode, StudyMode::Pomodoro);
        let rest = Advance {
            focus_minutes: None,
            ..focus
        };
        assert_eq!(run.record(&rest, "s2".into(), 99), None);
    }

    #[test]
    fn the_sheet_reads_like_the_web() {
        let mut run = Run::open(&task(TaskKind::Assignment, false, "bio"));
        let v = sheet_view(&run, 0);
        assert_eq!(
            (v.phase, v.start_label.as_str(), v.clock.as_str()),
            ("setup", "Start 25 minutes", "25:00")
        );
        assert_eq!(v.presets, vec![15, 25, 45, 60]);
        assert_eq!(v.ring, "");
        run.timer.start(0);
        let v = sheet_view(&run, 15 * 60_000);
        assert_eq!((v.phase, v.toggle_label.as_str()), ("running", "Pause"));
        assert!(
            v.ring.starts_with("M 90 16 A 74 74 0 1 1"),
            "past half way: {}",
            v.ring
        );
        assert!(v.can_finish);
        run.timer.zen = true;
        assert!(sheet_view(&run, 0).zen);
        run.timer.reset();
        assert!(!sheet_view(&run, 0).zen, "focus mode only shows during a block");
    }

    #[test]
    fn the_ring_starts_at_twelve_and_closes_at_the_end() {
        assert_eq!(ring_path(0.0), "");
        assert_eq!(ring_path(0.25), "M 90 16 A 74 74 0 0 1 164.00 90.00");
        assert_eq!(ring_path(1.0), "M 90 16 A 74 74 0 1 1 90 164 A 74 74 0 1 1 90 16");
    }

    #[test]
    fn the_focused_line_counts_only_this_task() {
        let s = |id: &str, task: &str, m: u32| StudySession {
            id: id.into(),
            task_id: Some(task.into()),
            class_id: None,
            minutes: m,
            completed_at: 1,
            mode: StudyMode::Timer,
        };
        let sessions = vec![s("a", "t1", 25), s("b", "t2", 15), s("c", "t1", 15)];
        assert_eq!(focused_line(&sessions, "t1"), "40 min recorded");
        assert_eq!(focused_line(&sessions, "t3"), "No sessions yet");
    }
}
