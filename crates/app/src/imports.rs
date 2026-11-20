//! Settings import flow over the pure domain/sync rules.
//!
//! Web contract: `components/ImportCalendar.tsx` and `components/FeedRefresh.tsx`.
//! Nothing here touches storage or the network: `main.rs` reads files, runs
//! the feed request off the UI thread, and commits what this module plans.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use classping_domain::imports::{ImportPlan, ImportResult, SavedFeed, TermDateSuggestion};
use classping_sync::imports::{FeedAction, FeedPlan, default_accepts, entry_key};

/// Largest file the importer reads, as on the web.
pub const MAX_FILE_BYTES: u64 = 3 * 1024 * 1024;

#[derive(Debug, Clone)]
pub enum Preview {
    OneTime {
        plan: ImportPlan,
        term: Option<TermDateSuggestion>,
    },
    Feed {
        feed: SavedFeed,
        plan: FeedPlan,
        accepted: BTreeSet<String>,
        term: Option<TermDateSuggestion>,
    },
}

/// A finished feed request, waiting for the UI thread to pick it up.
pub type Arrival = (u64, SavedFeed, Result<ImportResult, String>);

#[derive(Debug, Default)]
pub struct State {
    /// The feed URL as typed. Kept here, not redrawn, so the caret stays put.
    pub url: String,
    pub busy: bool,
    pub error: String,
    pub status: String,
    pub use_term: bool,
    pub preview: Option<Preview>,
    /// Bumped on every request and cancel, so a late answer is dropped.
    pub generation: u64,
    pub inbox: Arc<Mutex<Option<Arrival>>>,
}

impl State {
    pub fn reset_preview(&mut self) {
        self.preview = None;
        self.error.clear();
        self.status.clear();
        self.use_term = false;
    }

    pub fn term(&self) -> Option<&TermDateSuggestion> {
        match &self.preview {
            Some(Preview::OneTime { term, .. } | Preview::Feed { term, .. }) => term.as_ref(),
            None => None,
        }
    }

    pub fn summary(&self) -> String {
        match &self.preview {
            Some(Preview::OneTime { plan, .. }) => one_time_summary(plan),
            Some(Preview::Feed { plan, .. }) => feed_summary(plan),
            None => String::new(),
        }
    }

    pub fn toggle(&mut self, key: &str) {
        let Some(Preview::Feed { accepted, .. }) = self.preview.as_mut() else {
            return;
        };
        if !accepted.remove(key) {
            accepted.insert(key.into());
        }
    }
}

/// Why a picked file can't be a calendar, or `None` when it reads as one.
pub fn ics_problem(text: &str) -> Option<&'static str> {
    (!text.contains("BEGIN:VCALENDAR")).then_some("That file isn't a calendar (.ics) file.")
}

fn one_time_summary(plan: &ImportPlan) -> String {
    let held = if plan.held_back == 0 {
        String::new()
    } else {
        format!(
            " {} classes are held back by the free-plan limit.",
            plan.held_back
        )
    };
    format!(
        "Ready to add {} class{} and {} deadline{}.{held}",
        plan.classes.len(),
        if plan.classes.len() == 1 { "" } else { "es" },
        plan.tasks.len(),
        plural(plan.tasks.len()),
    )
}

fn feed_summary(plan: &FeedPlan) -> String {
    let count = |action| plan.totals.get(&action).copied().unwrap_or(0);
    let new = count(FeedAction::Add) + count(FeedAction::Adopt);
    let removals = count(FeedAction::Withdrawn) + count(FeedAction::Missing);
    if new + count(FeedAction::Update) + count(FeedAction::Conflict) + removals == 0 {
        return "Everything from this feed is already in your planner.".into();
    }
    format!(
        "{new} new · {} updates · {} conflicts · {removals} removals. Tick what to apply.",
        count(FeedAction::Update),
        count(FeedAction::Conflict),
    )
}

pub fn feed_preview(feed: SavedFeed, plan: FeedPlan, term: Option<TermDateSuggestion>) -> Preview {
    let accepted = default_accepts(&plan);
    Preview::Feed {
        feed,
        plan,
        accepted,
        term,
    }
}

/// One reviewable line of a feed refresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceRow {
    pub key: String,
    pub title: String,
    pub detail: String,
    pub on: bool,
}

/// The feed lines a student can tick. Unchanged rows aren't worth a line.
pub fn preview_rows(preview: &Preview) -> Vec<ChoiceRow> {
    let Preview::Feed { plan, accepted, .. } = preview else {
        return Vec::new();
    };
    let class_rows = plan.classes.iter().map(|entry| {
        row(
            entry_key(entry),
            &entry.title,
            entry.action,
            &entry.changes,
            accepted,
        )
    });
    let task_rows = plan.tasks.iter().map(|entry| {
        row(
            entry_key(entry),
            &entry.title,
            entry.action,
            &entry.changes,
            accepted,
        )
    });
    class_rows.chain(task_rows).flatten().collect()
}

fn row(
    key: String,
    title: &str,
    action: FeedAction,
    changes: &[classping_sync::imports::FieldChange],
    accepted: &BTreeSet<String>,
) -> Option<ChoiceRow> {
    if action == FeedAction::Unchanged {
        return None;
    }
    let changes = changes
        .iter()
        .map(|change| format!("{}: {} → {}", change.label, change.from, change.to))
        .collect::<Vec<_>>()
        .join(" · ");
    let detail = if changes.is_empty() {
        action.as_str().into()
    } else {
        format!("{} · {changes}", action.as_str())
    };
    Some(ChoiceRow {
        on: accepted.contains(&key),
        key,
        title: title.into(),
        detail,
    })
}

/// What the status line says after an import commits.
pub fn applied_message(changed: usize) -> String {
    match changed {
        0 => "Nothing needed changing.".into(),
        1 => "Imported 1 item.".into(),
        n => format!("Imported {n} items."),
    }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use classping_domain::{ClassItem, TaskItem};
    use classping_sync::imports::reconcile_feed;

    fn plan(classes: usize, tasks: usize, held_back: usize) -> ImportPlan {
        ImportPlan {
            classes: (0..classes)
                .map(|i| ClassItem::new(format!("c{i}"), "Bio"))
                .collect(),
            tasks: (0..tasks)
                .map(|i| TaskItem::new(format!("t{i}"), "Quiz"))
                .collect(),
            held_back,
            room: None,
            total: classes + tasks,
        }
    }

    #[test]
    fn one_time_summary_counts_and_pluralises() {
        assert_eq!(
            one_time_summary(&plan(1, 1, 0)),
            "Ready to add 1 class and 1 deadline."
        );
        assert_eq!(
            one_time_summary(&plan(2, 0, 3)),
            "Ready to add 2 classes and 0 deadlines. 3 classes are held back by the free-plan limit."
        );
    }

    #[test]
    fn a_feed_preview_lists_new_rows_ticked_and_toggles() {
        let mut incoming = TaskItem::new("", "Lab report");
        incoming
            .extra
            .insert("sourceUid".into(), serde_json::json!("uid-1"));
        let found = ImportResult {
            tasks: vec![incoming],
            ..ImportResult::default()
        };
        let feed = SavedFeed {
            id: "f1".into(),
            url: "https://example.edu/a.ics".into(),
            label: "example.edu".into(),
            last_synced_at: 0,
        };
        let preview = feed_preview(feed, reconcile_feed("f1", &found, &[], &[]), None);
        let rows = preview_rows(&preview);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].on && rows[0].detail == "add");
        let mut state = State {
            preview: Some(preview),
            ..State::default()
        };
        assert!(state.summary().starts_with("1 new"));
        state.toggle(&rows[0].key);
        assert!(!preview_rows(state.preview.as_ref().unwrap())[0].on);
    }

    #[test]
    fn a_feed_with_nothing_new_says_so() {
        let preview = feed_preview(
            SavedFeed {
                id: "f1".into(),
                url: "https://example.edu/a.ics".into(),
                label: "x".into(),
                last_synced_at: 0,
            },
            reconcile_feed("f1", &ImportResult::default(), &[], &[]),
            None,
        );
        assert!(preview_rows(&preview).is_empty());
        assert_eq!(
            feed_summary(match &preview {
                Preview::Feed { plan, .. } => plan,
                Preview::OneTime { .. } => unreachable!(),
            }),
            "Everything from this feed is already in your planner."
        );
    }

    #[test]
    fn non_calendar_files_are_refused() {
        assert!(ics_problem("Course,Days\n").is_some());
        assert!(ics_problem("BEGIN:VCALENDAR\r\nEND:VCALENDAR").is_none());
    }
}
