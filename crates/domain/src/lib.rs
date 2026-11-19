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

pub mod attention;
pub mod deadline;
pub mod initials;
pub mod meetings;
pub mod model;
pub mod term;
pub mod today;

pub use model::{
    Accent, ClassItem, ClassMeeting, DayIndex, Profile, SubjectColor, TaskItem, TaskKind, Theme,
};
