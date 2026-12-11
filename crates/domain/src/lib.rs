//! ClassPing's planner rules, ported from the web app's `lib/` folder.
//!
//! Everything here is pure: functions take `now` as an argument and never read
//! the clock, never touch the disk and never call the network. That is what
//! lets the tests pin a moment ("Friday 23:30") and check day boundaries, which
//! is exactly where off-by-one bugs hide. The web app made the same choice for
//! the same reason (see `lib/today.ts`).
//!
//! The web app is the contract (decision C-1), so each module names the
//! TypeScript file it mirrors. When the two disagree, the web is right and this
//! crate has a bug.

pub mod ambient;
pub mod attention;
pub mod backup;
pub mod brightspace;
pub mod calendar_export;
pub mod capture;
pub mod class_form;
pub mod contrast;
pub mod deadline;
pub mod device_fields;
pub mod estimate;
pub mod exam_prep;
pub mod follow_up;
pub mod gpa;
pub mod grade_form;
pub mod grade_report;
pub mod grade_view;
pub mod handout;
pub mod handout_study;
pub mod home;
pub mod imports;
pub mod initials;
pub mod layout;
pub mod local_time;
pub mod meetings;
pub mod model;
pub mod notes;
pub mod online;
pub mod paste_schedule;
pub mod personal_planning;
pub mod pings;
pub mod planning;
pub mod profile_form;
pub mod profile_hub;
pub mod quick_task;
pub mod quotes;
pub mod recovery;
pub mod recurrence;
pub mod reminders;
pub mod study;
pub mod study_scheduler;
pub mod task_form;
pub mod task_reminders;
pub mod task_view;
pub mod term;
pub mod term_setup;
pub mod today;
pub mod typed;
pub mod web_account;
pub mod week;

pub use model::{
    Accent, ClassItem, ClassMeeting, DayIndex, Extra, GradeItem, GradeKind, Profile, SubjectColor, Subtask,
    TaskItem, TaskKind, Theme,
};
