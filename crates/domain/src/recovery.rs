//! Deleting is undoable, and deleting is not the same as destroying.
//!
//! Port of the web's `lib/recovery.ts`. Three layers: Undo for a few seconds,
//! Recently Deleted for 30 days, then the row is purged for good. The window
//! must equal the server's `purge_deleted` retention, so sync (phase 3) can
//! tell a purged row from a missing one.

use crate::model::{ClassItem, GradeItem, TaskItem};

pub const RETENTION_DAYS: i64 = 30;
pub const RETENTION_MS: i64 = RETENTION_DAYS * DAY_MS;
/// How long the Undo bar stays after a delete or a tick.
pub const UNDO_WINDOW_MS: i64 = 8_000;

const DAY_MS: i64 = 86_400_000;

/// Days left before an item is purged. Zero means "today".
pub fn days_until_purge(deleted_at: i64, now_ms: i64) -> i64 {
    let left = RETENTION_MS - (now_ms - deleted_at);
    // Ceiling division that stays correct for negative numbers.
    (left.max(0) + DAY_MS - 1) / DAY_MS
}

pub fn is_purgeable(deleted_at: i64, now_ms: i64) -> bool {
    now_ms - deleted_at >= RETENTION_MS
}

/// Has this device been away long enough that its cache may hold rows the
/// server has already purged (`isCacheStale`)? `None` (never synced) is not
/// stale: a device that never synced has nothing to reconcile against, and
/// its local work is the only copy there is.
pub fn is_cache_stale(last_synced_at: Option<i64>, now_ms: i64) -> bool {
    last_synced_at.is_some_and(|at| now_ms - at > RETENTION_MS)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    Class,
    Task,
    Note,
    Grade,
}

/// One row in Recently Deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrashEntry {
    pub kind: EntityKind,
    pub id: String,
    pub title: String,
    /// The class it belonged to, for a task or a grade.
    pub detail: Option<String>,
    pub deleted_at: i64,
    /// Deleted because its class went. Restoring the class brings it back,
    /// so the list shows it but offers no restore on its own.
    pub via_class: bool,
}

/// Recently Deleted, newest first (`buildTrash`). A class's name resolves even
/// when the class itself is deleted, so a missing essay says where it went.
pub fn build_trash(classes: &[ClassItem], tasks: &[TaskItem], grades: &[GradeItem]) -> Vec<TrashEntry> {
    let class_gone = |id: &str| classes.iter().any(|c| c.id == id && c.deleted_at.is_some());
    let name_of = |id: &str| classes.iter().find(|c| c.id == id).map(|c| c.name.clone());
    let mut out: Vec<TrashEntry> = classes
        .iter()
        .filter_map(|c| {
            Some(TrashEntry {
                kind: EntityKind::Class,
                id: c.id.clone(),
                title: c.name.clone(),
                detail: c.extra.get("term").and_then(|t| t.as_str()).map(str::to_owned),
                deleted_at: c.deleted_at?,
                via_class: false,
            })
        })
        .collect();
    out.extend(tasks.iter().filter_map(|t| {
        let deleted_at = t.deleted_at?;
        let via_class = classes
            .iter()
            .any(|c| c.id == t.class_id && c.deleted_at.is_some());
        Some(TrashEntry {
            kind: EntityKind::Task,
            id: t.id.clone(),
            title: t.title.clone(),
            detail: name_of(&t.class_id),
            deleted_at,
            via_class,
        })
    }));
    out.extend(grades.iter().filter_map(|g| {
        Some(TrashEntry {
            kind: EntityKind::Grade,
            id: g.id.clone(),
            title: g.title.clone(),
            detail: name_of(&g.class_id),
            deleted_at: g.deleted_at?,
            via_class: class_gone(&g.class_id),
        })
    }));
    out.sort_by_key(|e| std::cmp::Reverse(e.deleted_at));
    out
}

/// What the Undo bar can reverse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoAction {
    Delete(EntityKind),
    /// A task was ticked done; Undo un-ticks it.
    Complete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingUndo {
    pub action: UndoAction,
    pub id: String,
    /// "Essay 2 deleted", already phrased for display.
    pub label: String,
    pub at: i64,
}

pub fn undo_expired(undo: &PendingUndo, now_ms: i64) -> bool {
    now_ms - undo.at > UNDO_WINDOW_MS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cache_is_stale_only_after_the_retention_window() {
        assert!(!is_cache_stale(None, 10 * RETENTION_MS));
        assert!(!is_cache_stale(Some(0), RETENTION_MS));
        assert!(is_cache_stale(Some(0), RETENTION_MS + 1));
    }

    // Same cases as lib/recovery.test.ts.
    #[test]
    fn purge_countdown() {
        let now = 1_000 * DAY_MS;
        assert_eq!(days_until_purge(now, now), 30);
        assert_eq!(days_until_purge(now - DAY_MS, now), 29);
        assert_eq!(days_until_purge(now - DAY_MS / 2, now), 30);
        assert_eq!(days_until_purge(now - 31 * DAY_MS, now), 0);
        assert!(!is_purgeable(now - 29 * DAY_MS, now));
        assert!(is_purgeable(now - 30 * DAY_MS, now));
    }

    #[test]
    fn trash_is_newest_first_and_marks_children_of_a_deleted_class() {
        let mut bio = ClassItem::new("bio", "Biology");
        bio.deleted_at = Some(200);
        let live = ClassItem::new("chem", "Chemistry");
        let mut essay = TaskItem::new("t1", "Lab report");
        essay.class_id = "bio".into();
        essay.deleted_at = Some(200);
        let mut quiz = TaskItem::new("t2", "Quiz");
        quiz.class_id = "chem".into();
        quiz.deleted_at = Some(300);
        let open = TaskItem::new("t3", "Still here");

        let mut midterm = GradeItem::new("g1", "bio", "Midterm");
        midterm.deleted_at = Some(250);
        let kept = GradeItem::new("g2", "chem", "Kept");

        let trash = build_trash(&[bio, live], &[essay, quiz, open], &[midterm, kept]);
        let ids: Vec<_> = trash.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["t2", "g1", "bio", "t1"]);
        assert!(trash[1].via_class && trash[3].via_class);
        assert_eq!(trash[1].kind, EntityKind::Grade);
        assert_eq!(trash[3].detail.as_deref(), Some("Biology"));
        assert!(!trash[0].via_class);
    }

    #[test]
    fn undo_lasts_eight_seconds() {
        let u = PendingUndo {
            action: UndoAction::Complete,
            id: "t".into(),
            label: "Done".into(),
            at: 0,
        };
        assert!(!undo_expired(&u, 8_000));
        assert!(undo_expired(&u, 8_001));
    }
}
