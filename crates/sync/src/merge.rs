//! Reconciling what this device has with what the server has.
//!
//! Port of the web's `lib/merge.ts` (tests from `lib/merge.test.ts`) and the
//! pull/flush bookkeeping around it in `lib/store.tsx`.
//!
//! A two-way "take the server's rows" destroys work made offline. A three-way
//! merge needs a third input: what the server held *the last time we agreed*.
//! That is the snapshot, a hash per row taken when the server acknowledged
//! it, persisted (storage's `sync_snapshot` table) so it survives a restart.
//! Without it, "on my device but not on the server" can't be told apart:
//! made offline (keep and push) or deleted elsewhere (drop).

use std::collections::{BTreeMap, BTreeSet};

use crate::hash::hash_row;
use crate::row::Row;

/// One table's snapshot: row id → hash of the row the server acknowledged.
pub type TableSnapshot = BTreeMap<String, String>;

/// Does `row` still match the snapshot hash, allowing for columns added
/// after the snapshot was taken?
///
/// A new optional column changes every row's text (`"estimate":null`
/// appears), so without this every row on an upgraded device would look
/// locally edited. `additive` lists a table's later-added columns **oldest
/// first**; this tries the row as is, then without the newest column if it's
/// null, then the newest two, and so on. Only nulls are stripped: a real
/// value in a new column can't predate the column, so it's a real change.
pub fn matches_base(row: &Row, base: Option<&str>, additive: &[&str]) -> bool {
    let Some(base) = base else { return false };
    if hash_row(&row.to_json()) == base {
        return true;
    }
    let mut cols = row.0.clone();
    for key in additive.iter().rev() {
        let Some(pos) = cols.iter().position(|(k, _)| k == key) else {
            continue;
        };
        if !cols[pos].1.is_null() {
            return false;
        }
        cols.remove(pos);
        if hash_row(&Row(cols.clone()).to_json()) == base {
            return true;
        }
    }
    false
}

/// A row's fate in the merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Both sides agree, or only the server moved: server row taken.
    Server,
    /// Only this device moved: local row kept, still to push.
    Local,
    /// Made here and never sent: kept, still to push.
    LocalNew,
    /// Gone from the server since we last agreed: dropped here.
    Removed,
    /// Both sides moved: the server's row takes the id; the caller keeps
    /// ours some other way (notes become a conflicted copy).
    Conflict,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conflict<T> {
    pub id: String,
    pub local: T,
    pub server: T,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MergeResult<T> {
    pub merged: Vec<T>,
    /// Ids whose local version must be pushed.
    pub pending: Vec<String>,
    pub conflicts: Vec<Conflict<T>>,
    pub outcomes: BTreeMap<String, Outcome>,
}

/// How the merge reads an item: its id, and its row as the mapper writes it
/// for the signed-in account (every row carries `user_id`).
pub trait Syncable: Clone {
    fn sync_id(&self) -> &str;
    fn to_row(&self, user_id: &str) -> Row;
}

/// Merge the server's rows into this device's, with the snapshot as the
/// common ancestor.
///
/// | server | device | snapshot           | result                         |
/// |--------|--------|--------------------|--------------------------------|
/// | yes    | yes    | matches local      | server's (no local edit)       |
/// | yes    | yes    | differs from local | local, unless the server moved too: conflict |
/// | yes    | no     | either             | server's (another device made it) |
/// | no     | yes    | absent             | keep and push (made offline)   |
/// | no     | yes    | present            | drop (deleted elsewhere)       |
///
/// Order: the server's order first, then rows only this device has, so
/// lists don't shuffle on every merge.
pub fn merge_with_server<T: Syncable>(
    local: &[T],
    server: &[T],
    snapshot: &TableSnapshot,
    user_id: &str,
    additive: &[&str],
) -> MergeResult<T> {
    let local_by_id: BTreeMap<&str, &T> = local.iter().map(|t| (t.sync_id(), t)).collect();
    let server_by_id: BTreeMap<&str, &T> = server.iter().map(|t| (t.sync_id(), t)).collect();
    let mut ids: Vec<&str> = Vec::new();
    let mut seen = BTreeSet::new();
    for id in server
        .iter()
        .map(Syncable::sync_id)
        .chain(local.iter().map(Syncable::sync_id))
    {
        if seen.insert(id) {
            ids.push(id);
        }
    }

    let mut out = MergeResult {
        merged: Vec::new(),
        pending: Vec::new(),
        conflicts: Vec::new(),
        outcomes: BTreeMap::new(),
    };
    for id in ids {
        let (mine, theirs) = (local_by_id.get(id).copied(), server_by_id.get(id).copied());
        let base = snapshot.get(id).map(String::as_str);
        let outcome = match (mine, theirs) {
            (None, Some(t)) => {
                out.merged.push(t.clone());
                Outcome::Server
            }
            (Some(m), None) if base.is_none() => {
                out.merged.push(m.clone());
                out.pending.push(id.to_owned());
                Outcome::LocalNew
            }
            (Some(_), None) => Outcome::Removed,
            (Some(m), Some(t)) => {
                let (mine_row, theirs_row) = (m.to_row(user_id), t.to_row(user_id));
                if hash_row(&mine_row.to_json()) == hash_row(&theirs_row.to_json()) {
                    out.merged.push(t.clone());
                    Outcome::Server
                } else {
                    let local_moved = base.is_some() && !matches_base(&mine_row, base, additive);
                    let server_moved = base.is_some() && !matches_base(&theirs_row, base, additive);
                    // No common ancestor for a row both sides have, or both
                    // moved: the server's takes the id; ours is handed back.
                    if base.is_none() || (local_moved && server_moved) {
                        out.conflicts.push(Conflict {
                            id: id.to_owned(),
                            local: m.clone(),
                            server: t.clone(),
                        });
                        out.merged.push(t.clone());
                        Outcome::Conflict
                    } else if local_moved {
                        out.merged.push(m.clone());
                        out.pending.push(id.to_owned());
                        Outcome::Local
                    } else {
                        out.merged.push(t.clone());
                        Outcome::Server
                    }
                }
            }
            (None, None) => continue,
        };
        out.outcomes.insert(id.to_owned(), outcome);
    }
    out
}

/// After a successful pull, the snapshot is exactly what the server said it
/// holds, including rows where we kept our own version (which leaves them
/// pending for the next push).
pub fn snapshot_of<T: Syncable>(server: &[T], user_id: &str) -> TableSnapshot {
    server
        .iter()
        .map(|t| (t.sync_id().to_owned(), hash_row(&t.to_row(user_id).to_json())))
        .collect()
}

/// Every item's `(id, row)`, ready for [`plan_push`].
pub fn rows_of<T: Syncable>(items: &[T], user_id: &str) -> Vec<(String, Row)> {
    items
        .iter()
        .map(|t| (t.sync_id().to_owned(), t.to_row(user_id)))
        .collect()
}

/// What one table's push sends.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PushPlan {
    /// Rows whose text differs from the snapshot, with their new hashes.
    pub upserts: Vec<(String, String)>,
    /// Ids in the snapshot that this device no longer has at all. Since soft
    /// delete, an ordinary delete is an update; reaching here means a purge
    /// (Recently Deleted emptied), so the server row really goes.
    pub purges: Vec<String>,
}

impl PushPlan {
    pub fn is_empty(&self) -> bool {
        self.upserts.is_empty() && self.purges.is_empty()
    }

    pub fn len(&self) -> usize {
        self.upserts.len() + self.purges.len()
    }
}

/// Diff live rows against the snapshot (the web's `syncTable`).
pub fn plan_push(snapshot: &TableSnapshot, rows: &[(String, Row)]) -> PushPlan {
    let upserts = rows
        .iter()
        .filter_map(|(id, row)| {
            let h = hash_row(&row.to_json());
            (snapshot.get(id) != Some(&h)).then(|| (id.clone(), h))
        })
        .collect();
    let live: BTreeSet<&str> = rows.iter().map(|(id, _)| id.as_str()).collect();
    let purges = snapshot
        .keys()
        .filter(|id| !live.contains(id.as_str()))
        .cloned()
        .collect();
    PushPlan { upserts, purges }
}

/// The server acknowledged `plan`: record it, so the next diff sees those
/// rows as agreed. Only call this after the write succeeded.
pub fn acknowledge(snapshot: &mut TableSnapshot, plan: &PushPlan) {
    for (id, h) in &plan.upserts {
        snapshot.insert(id.clone(), h.clone());
    }
    for id in &plan.purges {
        snapshot.remove(id);
    }
}

/// The profile is a single row with no id: the same three-way rule, written
/// out. `true` when this device changed it since the last agreement, so its
/// copy outranks the server's. `None` (no server row yet) is never pending:
/// the first push will insert it.
pub fn singleton_pending(local: &Row, snapshot: Option<&str>, additive: &[&str]) -> bool {
    snapshot.is_some() && !matches_base(local, snapshot, additive)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[derive(Debug, Clone, PartialEq)]
    struct Item {
        id: &'static str,
        title: &'static str,
    }

    impl Syncable for Item {
        fn sync_id(&self) -> &str {
            self.id
        }
        fn to_row(&self, _user: &str) -> Row {
            Row::new().col("id", self.id).col("title", self.title)
        }
    }

    fn it(id: &'static str, title: &'static str) -> Item {
        Item { id, title }
    }

    fn snap(rows: &[Item]) -> TableSnapshot {
        snapshot_of(rows, "u")
    }

    // ── lib/merge.test.ts: mergeWithServer ──

    #[test]
    fn keeps_a_row_created_offline_that_the_server_has_never_seen() {
        let local = [it("a", "Essay")];
        let r = merge_with_server(&local, &[], &TableSnapshot::new(), "u", &[]);
        assert_eq!(r.merged, local);
        assert_eq!(r.pending, ["a"]);
        assert_eq!(r.outcomes["a"], Outcome::LocalNew);
    }

    #[test]
    fn drops_a_row_the_server_no_longer_has_when_we_agreed_it_existed() {
        let row = it("a", "Essay");
        let r = merge_with_server(
            std::slice::from_ref(&row),
            &[],
            &snap(std::slice::from_ref(&row)),
            "u",
            &[],
        );
        assert!(r.merged.is_empty());
        assert!(r.pending.is_empty());
        assert_eq!(r.outcomes["a"], Outcome::Removed);
    }

    #[test]
    fn takes_a_row_created_on_another_device() {
        let theirs = it("b", "Lab report");
        let r = merge_with_server(
            &[],
            std::slice::from_ref(&theirs),
            &TableSnapshot::new(),
            "u",
            &[],
        );
        assert_eq!(r.merged, [theirs]);
        assert_eq!(r.outcomes["b"], Outcome::Server);
    }

    #[test]
    fn takes_the_servers_version_when_only_the_server_moved() {
        let (base, theirs) = (it("a", "Essay"), it("a", "Essay (revised)"));
        let r = merge_with_server(
            std::slice::from_ref(&base),
            std::slice::from_ref(&theirs),
            &snap(std::slice::from_ref(&base)),
            "u",
            &[],
        );
        assert_eq!(r.merged, [theirs]);
        assert!(r.pending.is_empty());
        assert_eq!(r.outcomes["a"], Outcome::Server);
    }

    #[test]
    fn keeps_the_local_version_and_marks_it_pending_when_only_we_moved() {
        let (base, mine) = (it("a", "Essay"), it("a", "Essay, final"));
        let r = merge_with_server(
            std::slice::from_ref(&mine),
            std::slice::from_ref(&base),
            &snap(std::slice::from_ref(&base)),
            "u",
            &[],
        );
        assert_eq!(r.merged, [mine]);
        assert_eq!(r.pending, ["a"]);
        assert_eq!(r.outcomes["a"], Outcome::Local);
    }

    #[test]
    fn reports_a_conflict_losing_neither_side_when_both_moved() {
        let base = it("a", "Lecture 4");
        let (mine, theirs) = (it("a", "Lecture 4, my notes"), it("a", "Lecture 4, laptop notes"));
        let r = merge_with_server(
            std::slice::from_ref(&mine),
            std::slice::from_ref(&theirs),
            &snap(std::slice::from_ref(&base)),
            "u",
            &[],
        );
        assert_eq!(r.outcomes["a"], Outcome::Conflict);
        assert_eq!(
            r.conflicts,
            [Conflict {
                id: "a".into(),
                local: mine,
                server: theirs.clone()
            }]
        );
        assert_eq!(r.merged, [theirs]);
    }

    #[test]
    fn treats_a_matching_row_as_settled_even_when_the_snapshot_is_stale() {
        let row = it("a", "Essay");
        let stale = snap(&[it("a", "old")]);
        let r = merge_with_server(
            std::slice::from_ref(&row),
            std::slice::from_ref(&row),
            &stale,
            "u",
            &[],
        );
        assert_eq!(r.outcomes["a"], Outcome::Server);
        assert!(r.pending.is_empty());
    }

    #[test]
    fn calls_a_divergent_row_with_no_common_ancestor_a_conflict_not_a_loss() {
        let r = merge_with_server(
            &[it("a", "mine")],
            &[it("a", "theirs")],
            &TableSnapshot::new(),
            "u",
            &[],
        );
        assert_eq!(r.outcomes["a"], Outcome::Conflict);
        assert_eq!(r.conflicts.len(), 1);
    }

    #[test]
    fn handles_a_realistic_reconnect() {
        let kept = it("1", "Reading");
        let (edited_base, edited_local) = (it("2", "Essay"), it("2", "Essay draft 2"));
        let made_offline = it("3", "Lab prep");
        let gone_elsewhere = it("4", "Old quiz");
        let r = merge_with_server(
            &[
                kept.clone(),
                edited_local.clone(),
                made_offline.clone(),
                gone_elsewhere.clone(),
            ],
            &[kept.clone(), edited_base.clone()],
            &snap(&[kept.clone(), edited_base, gone_elsewhere]),
            "u",
            &[],
        );
        assert_eq!(r.merged, [kept, edited_local, made_offline]);
        let mut pending = r.pending.clone();
        pending.sort();
        assert_eq!(pending, ["2", "3"]);
        assert_eq!(r.outcomes["4"], Outcome::Removed);
        assert!(r.conflicts.is_empty());
    }

    #[test]
    fn puts_server_order_first_and_appends_local_only_rows() {
        let (s1, s2, m1) = (it("s1", "a"), it("s2", "b"), it("m1", "c"));
        let r = merge_with_server(
            &[m1, s2.clone(), s1.clone()],
            &[s1, s2],
            &TableSnapshot::new(),
            "u",
            &[],
        );
        let ids: Vec<_> = r.merged.iter().map(|i| i.id).collect();
        assert_eq!(ids, ["s1", "s2", "m1"]);
    }

    #[test]
    fn is_idempotent_once_both_sides_agree() {
        let rows = [it("a", "Essay")];
        let first = merge_with_server(&rows, &rows, &snap(&rows), "u", &[]);
        let second = merge_with_server(&first.merged, &rows, &snap(&rows), "u", &[]);
        assert_eq!(second.merged, first.merged);
        assert!(second.pending.is_empty() && second.conflicts.is_empty());
    }

    // ── a snapshot from before a column existed ──

    #[derive(Debug, Clone, PartialEq)]
    struct Task {
        id: &'static str,
        title: &'static str,
        estimate: Option<i64>,
    }

    impl Syncable for Task {
        fn sync_id(&self) -> &str {
            self.id
        }
        /// The "new" mapper: later-added columns always present, null when unset.
        fn to_row(&self, _user: &str) -> Row {
            Row::new()
                .col("id", self.id)
                .col("title", self.title)
                .col("estimate", self.estimate.map_or(Value::Null, Value::from))
                .col("reminder", Value::Null)
        }
    }

    const ADDITIVE: [&str; 2] = ["estimate", "reminder"];

    fn task(title: &'static str, estimate: Option<i64>) -> Task {
        Task {
            id: "a",
            title,
            estimate,
        }
    }

    /// What the old mappers wrote, before each column existed.
    fn before_both(t: &Task) -> String {
        hash_row(&Row::new().col("id", t.id).col("title", t.title).to_json())
    }

    fn before_reminder(t: &Task) -> String {
        let est = t.estimate.map_or(Value::Null, Value::from);
        hash_row(
            &Row::new()
                .col("id", t.id)
                .col("title", t.title)
                .col("estimate", est)
                .to_json(),
        )
    }

    #[test]
    fn matches_the_legacy_hash_when_the_new_columns_are_null() {
        let t = task("Essay", None);
        assert!(matches_base(&t.to_row("u"), Some(&before_both(&t)), &ADDITIVE));
        assert!(matches_base(
            &t.to_row("u"),
            Some(&before_reminder(&t)),
            &ADDITIVE
        ));
        assert!(matches_base(
            &t.to_row("u"),
            Some(&hash_row(&t.to_row("u").to_json())),
            &ADDITIVE
        ));
    }

    #[test]
    fn still_sees_a_real_change_including_a_value_in_a_new_column() {
        let old = task("Essay", None);
        let base = before_both(&old);
        assert!(!matches_base(
            &task("Edited", None).to_row("u"),
            Some(&base),
            &ADDITIVE
        ));
        assert!(!matches_base(
            &task("Essay", Some(45)).to_row("u"),
            Some(&base),
            &ADDITIVE
        ));
        // Without the registry the upgrade looks like an edit: the bug itself.
        assert!(!matches_base(&old.to_row("u"), Some(&base), &[]));
        assert!(!matches_base(&old.to_row("u"), None, &ADDITIVE));
    }

    #[test]
    fn upgraded_rows_merge_as_unmoved_server_edits_or_local_edits() {
        let t = task("Essay", None);
        let base = TableSnapshot::from([("a".into(), before_both(&t))]);
        let r = merge_with_server(
            std::slice::from_ref(&t),
            std::slice::from_ref(&t),
            &base,
            "u",
            &ADDITIVE,
        );
        assert_eq!((r.outcomes["a"], r.pending.len()), (Outcome::Server, 0));

        let elsewhere = task("Renamed elsewhere", None);
        let r = merge_with_server(
            std::slice::from_ref(&t),
            std::slice::from_ref(&elsewhere),
            &base,
            "u",
            &ADDITIVE,
        );
        assert_eq!(r.outcomes["a"], Outcome::Server);
        assert_eq!(r.merged[0].title, "Renamed elsewhere");
        assert!(r.conflicts.is_empty());

        let offline = task("Edited offline", None);
        let r = merge_with_server(
            std::slice::from_ref(&offline),
            std::slice::from_ref(&t),
            &base,
            "u",
            &ADDITIVE,
        );
        assert_eq!(r.outcomes["a"], Outcome::Local);
        assert_eq!(r.merged[0].title, "Edited offline");
        assert_eq!(r.pending, ["a"]);
    }

    // ── the push (the web's flush/syncTable) ──

    fn rows(items: &[Item]) -> Vec<(String, Row)> {
        rows_of(items, "u")
    }

    #[test]
    fn pushes_only_moved_rows_and_purges_what_is_gone() {
        let (a, b, c) = (it("a", "same"), it("b", "old"), it("c", "purged"));
        let mut s = snap(&[a.clone(), b, c]);
        let live = [a, it("b", "new"), it("d", "made here")];
        let plan = plan_push(&s, &rows(&live));
        let ids: Vec<_> = plan.upserts.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["b", "d"]);
        assert_eq!(plan.purges, ["c"]);
        assert_eq!(plan.len(), 3);
        acknowledge(&mut s, &plan);
        assert!(
            plan_push(&s, &rows(&live)).is_empty(),
            "acknowledged means agreed"
        );
    }

    #[test]
    fn a_singleton_is_pending_only_after_a_local_change() {
        let agreed = Row::new().col("user_id", "u").col("username", "kelvin");
        let base = hash_row(&agreed.to_json());
        assert!(!singleton_pending(&agreed, Some(&base), &[]));
        let edited = Row::new().col("user_id", "u").col("username", "kel");
        assert!(singleton_pending(&edited, Some(&base), &[]));
        assert!(
            !singleton_pending(&edited, None, &[]),
            "no server row yet: the push inserts it"
        );
    }
}
