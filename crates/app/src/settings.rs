//! Settings and the restore preview, as plain data.
//!
//! The rules live in `classping_domain::profile_form` and `::backup`; this
//! module phrases them for the screen.

use chrono::NaiveDate;
use classping_domain::Profile;
use classping_domain::backup::{Mode, Validated, describe_plan, plan_restore};
use classping_domain::profile_form::ProfileDraft;
use classping_domain::term::{Phase, term_progress};
use classping_domain::{ClassItem, TaskItem};
use classping_storage::Kept;

/// The Settings form while it's open.
#[derive(Debug, Clone, Default)]
pub struct Form {
    pub draft: ProfileDraft,
    /// The custom grading scale's rows. Saved on every edit, like the web.
    pub scale: classping_domain::grade_form::ScaleEditor,
    pub error: String,
    pub status: String,
}

impl Form {
    pub fn open(p: &Profile) -> Self {
        Self {
            draft: ProfileDraft::from_profile(p),
            scale: classping_domain::grade_form::ScaleEditor::open(
                p.extra.get("customScale"),
                &classping_domain::gpa::default_scale(),
            ),
            ..Self::default()
        }
    }

    pub fn set_text(&mut self, field: &str, value: &str) {
        let d = &mut self.draft;
        match field {
            "username" => d.username = value.into(),
            "term-name" => d.term_name = value.into(),
            "term-start" => d.term_start = value.into(),
            "term-end" => d.term_end = value.into(),
            "finals" => d.finals = value.into(),
            _ => {}
        }
        // Typing again means the last "Saved." no longer describes the form.
        self.status.clear();
    }
}

/// Under the dates: where the term stands today.
pub fn term_note(p: &Profile, today: NaiveDate) -> String {
    let Some(t) = term_progress(p.term_start, p.term_end, today) else {
        return String::new();
    };
    let days = |n: i64| {
        if n == 1 {
            "1 day".to_string()
        } else {
            format!("{n} days")
        }
    };
    match t.phase {
        Phase::Before => {
            let until = p.term_start.map_or(0, |s| (s - today).num_days());
            format!("Starts in {}.", days(until))
        }
        Phase::During => format!(
            "Week {} of {} · {} left.",
            t.week,
            t.total_weeks,
            days(t.remaining_days)
        ),
        Phase::After => "This term has ended.".into(),
    }
}

/// A backup file that passed validation, waiting for the student's yes.
#[derive(Debug, Clone)]
pub struct PendingRestore {
    pub file: Validated,
    pub file_name: String,
    pub mode: Mode,
    pub error: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreView {
    pub file_name: String,
    pub exported: String,
    pub lines: Vec<String>,
    pub warnings: Vec<String>,
    pub replace: bool,
    pub error: String,
}

pub fn restore_view(
    r: &PendingRestore,
    classes: &[ClassItem],
    tasks: &[TaskItem],
    kept: &Kept,
) -> RestoreView {
    let plan = plan_restore(&r.file, classes, tasks, kept, r.mode);
    let mut lines = describe_plan(&plan);
    if plan.restores_preferences {
        lines.push("Your name, term dates and look come back too.".into());
    }
    RestoreView {
        file_name: r.file_name.clone(),
        // "2026-11-19T12:00:00.000Z" reads as its day.
        exported: r.file.exported_at.get(..10).unwrap_or_default().to_string(),
        lines,
        warnings: r.file.warnings.clone(),
        replace: r.mode == Mode::Replace,
        error: r.error.clone(),
    }
}

/// What the status line says after a restore.
pub fn restored_message(total_changes: usize) -> String {
    match total_changes {
        0 => "Restored. Nothing needed to change.".into(),
        1 => "Restored 1 item.".into(),
        n => format!("Restored {n} items."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use classping_domain::backup::validate_backup;

    fn day(s: &str) -> NaiveDate {
        classping_domain::deadline::parse_date(s).unwrap()
    }

    #[test]
    fn term_note_tracks_the_semester() {
        let p = Profile {
            term_start: Some(day("2026-09-01")),
            term_end: Some(day("2026-12-18")),
            ..Profile::default()
        };
        assert_eq!(term_note(&p, day("2026-08-31")), "Starts in 1 day.");
        assert_eq!(term_note(&p, day("2026-09-01")), "Week 1 of 16 · 109 days left.");
        assert_eq!(term_note(&p, day("2026-12-19")), "This term has ended.");
        assert_eq!(term_note(&Profile::default(), day("2026-09-01")), "");
    }

    #[test]
    fn typing_clears_the_saved_note() {
        let mut f = Form::open(&Profile::default());
        f.status = "Saved.".into();
        f.set_text("term-end", "2026-12-18");
        assert!(f.status.is_empty());
        assert_eq!(f.draft.term_end, "2026-12-18");
    }

    #[test]
    fn restore_preview_lists_changes_and_the_profile() {
        let file = validate_backup(include_str!("../../../tests/fixtures/backup-v4.json")).unwrap();
        let r = PendingRestore {
            file,
            file_name: "classping-backup.json".into(),
            mode: Mode::Merge,
            error: String::new(),
        };
        let v = restore_view(&r, &[], &[], &Kept::new());
        assert_eq!(v.exported, "2026-11-19");
        assert_eq!(v.lines[0], "classes: 2 new");
        assert_eq!(
            v.lines.last().unwrap(),
            "Your name, term dates and look come back too."
        );
        assert!(!v.replace);
        assert_eq!(restored_message(1), "Restored 1 item.");
    }
}
