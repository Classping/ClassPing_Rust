//! Dev-only: put the window in a state a click would reach, for snapshots.
//!
//! `CLASSPING_STATE=widgets,options` with `CLASSPING_SNAPSHOT`. Everything
//! here changes memory only, in a process that renders one image and quits:
//! nothing is saved, sent or deleted.

use classping_domain::reminders::{DEFAULT_QUIET_HOURS, with_quiet_hours};
use classping_domain::task_view::Tab;
use slint::ComponentHandle;

use crate::{AppWindow, Dev, State, nav};

pub fn apply(w: &AppWindow, s: &mut State, states: &str) {
    for state in states.split(',').map(str::trim) {
        match state {
            // Open every "See exactly what changed", answer and class card.
            "open" => w.global::<Dev>().set_open(true),
            "bottom" => w.global::<Dev>().set_bottom(true),
            "options" => w.set_task_options(true),
            "widgets" => {
                s.task_choices.widgets = true;
                s.notes_layout = classping_domain::layout::NotesLayout::Widgets;
            }
            "by-class" => s.task_choices.by_class = true,
            "done" => s.task_choices.tab = Tab::Done,
            "filtered" => {
                s.task_choices.filters.kind = Some(classping_domain::TaskKind::Exam);
            }
            "quiet" => {
                s.profile = with_quiet_hours(&s.profile, Some(DEFAULT_QUIET_HOURS));
            }
            // Notes on one class's page, or the Inbox's.
            "notebook" => {
                let first = s.classes.iter().find(|c| c.is_active());
                s.note_filter = first.map(|c| c.id.clone()).unwrap_or_default();
            }
            "inbox" => s.note_filter.clear(),
            "menu" => {
                s.sheet = nav::Sheet::NewMenu;
                s.menu_more = true;
            }
            "undo" => {
                s.undo = Some(classping_domain::recovery::PendingUndo {
                    action: classping_domain::recovery::UndoAction::Complete,
                    label: "Problem set 7 done".into(),
                    id: String::new(),
                    at: crate::now_ms(),
                });
            }
            _ => {}
        }
    }
}
