//! Settings import flow over the pure domain/sync rules.
//!
//! Web contract: `components/ImportCalendar.tsx` and `components/FeedRefresh.tsx`.

use std::collections::BTreeSet;

use classping_domain::imports::{ImportPlan, SavedFeed, TermDateSuggestion};
use classping_sync::imports::{FeedPlan, default_accepts, entry_key};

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

#[derive(Debug, Clone, Default)]
pub struct State {
    pub url: String,
    pub busy: bool,
    pub error: String,
    pub status: String,
    pub use_term: bool,
    pub preview: Option<Preview>,
    pub feeds: Vec<SavedFeed>,
}

impl State {
    pub fn reset_preview(&mut self) {
        self.preview = None;
        self.error.clear();
        self.status.clear();
        self.use_term = false;
    }

    pub fn summary(&self) -> String {
        match &self.preview {
            Some(Preview::OneTime { plan, .. }) => {
                let skipped = if plan.held_back == 0 {
                    String::new()
                } else {
                    format!(" {} classes are held back by the free-plan limit.", plan.held_back)
                };
                format!(
                    "Ready to add {} class{} and {} deadline{}.{}",
                    plan.classes.len(),
                    plural(plan.classes.len()),
                    plan.tasks.len(),
                    plural(plan.tasks.len()),
                    skipped
                )
            }
            Some(Preview::Feed { plan, .. }) => {
                let count = |action| plan.totals.get(&action).copied().unwrap_or(0);
                format!(
                    "{} new · {} updates · {} conflicts · {} removals to review",
                    count(classping_sync::imports::FeedAction::Add),
                    count(classping_sync::imports::FeedAction::Update),
                    count(classping_sync::imports::FeedAction::Conflict),
                    count(classping_sync::imports::FeedAction::Withdrawn)
                        + count(classping_sync::imports::FeedAction::Missing),
                )
            }
            None => String::new(),
        }
    }

    pub fn has_term(&self) -> bool {
        match &self.preview {
            Some(Preview::OneTime { term, .. } | Preview::Feed { term, .. }) => term.is_some(),
            None => false,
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

pub fn feed_preview(feed: SavedFeed, plan: FeedPlan, term: Option<TermDateSuggestion>) -> Preview {
    let accepted = default_accepts(&plan);
    Preview::Feed { feed, plan, accepted, term }
}

pub fn preview_rows(preview: &Preview) -> Vec<(String, String, String, bool)> {
    let Preview::Feed { plan, accepted, .. } = preview else {
        return Vec::new();
    };
    plan.classes
        .iter()
        .map(|entry| {
            let key = entry_key(entry);
            let detail = entry
                .changes
                .iter()
                .map(|change| format!("{}: {} → {}", change.label, change.from, change.to))
                .collect::<Vec<_>>()
                .join(" · ");
            (key.clone(), entry.title.clone(), row_detail(entry.action.as_str(), &detail), accepted.contains(&key))
        })
        .chain(plan.tasks.iter().map(|entry| {
            let key = entry_key(entry);
            let detail = entry
                .changes
                .iter()
                .map(|change| format!("{}: {} → {}", change.label, change.from, change.to))
                .collect::<Vec<_>>()
                .join(" · ");
            (key.clone(), entry.title.clone(), row_detail(entry.action.as_str(), &detail), accepted.contains(&key))
        }))
        .filter(|(_, _, detail, _)| !detail.starts_with("unchanged"))
        .collect()
}

fn row_detail(action: &str, changes: &str) -> String {
    if changes.is_empty() { action.into() } else { format!("{action} · {changes}") }
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}
