//! One pull and one push, over every synced table. The web's `hydrate` and
//! `flush` in `lib/store.tsx`, without React: pure orchestration over a
//! [`Remote`] (the real [`Client`](crate::client::Client), or an in-memory
//! server in the tests), an in-memory [`Planner`] and its [`Snapshot`].
//!
//! The caller owns the rest of the rules: only push after a successful pull
//! for this account (`can_push`), save the snapshot the pull returns (storage
//! `save_sync_snapshot`), and record each acknowledgement the push returns.
//!
//! Order matters the way it does on the web: **push after every local
//! change, pull on start and on reconnect.** A pull can't tell "purged here
//! and not pushed yet" from "made on another device", so it takes the
//! server's row (`merge` case: on server, not on device). A purge made
//! offline therefore comes back on the next connect; since the server row is
//! soft-deleted, it reappears in Recently Deleted, not in the live planner,
//! exactly as the web behaves.

use std::collections::BTreeMap;

use classping_domain::backup::profile_with;
use classping_domain::device_fields::{keep_grade_link, keep_task_fields};
use classping_domain::notes::Note;
use classping_domain::pings::merge_pings_read_at;
use classping_domain::study::StudySession;
use classping_domain::{ClassItem, GradeItem, Profile, TaskItem};
use serde_json::{Value, json};

use crate::client::{Client, SyncError};
use crate::columns::additive_columns;
use crate::hash::hash_row;
use crate::map::{self, Obj};
use crate::merge::{
    PushPlan, Syncable, TableSnapshot, merge_with_server, plan_push, rows_of, singleton_pending, snapshot_of,
};
use crate::notes::conflict_copies;
use crate::planner::{self, WebItem};
use crate::row::Row;

/// What a server offers, table by table.
pub trait Remote {
    fn select_all(&self, table: &str) -> Result<Vec<Obj>, SyncError>;
    fn upsert(&self, table: &str, rows: &[Row]) -> Result<(), SyncError>;
    fn purge(&self, table: &str, ids: &[String]) -> Result<(), SyncError>;
}

/// The real client with the signed-in user's token.
pub struct Signed<'a> {
    pub client: &'a Client,
    pub token: &'a str,
}

impl Remote for Signed<'_> {
    fn select_all(&self, table: &str) -> Result<Vec<Obj>, SyncError> {
        self.client.select_all(table, self.token)
    }
    fn upsert(&self, table: &str, rows: &[Row]) -> Result<(), SyncError> {
        self.client.upsert(table, rows, self.token)
    }
    fn purge(&self, table: &str, ids: &[String]) -> Result<(), SyncError> {
        self.client.purge(table, ids, self.token)
    }
}

/// Everything that syncs, in memory.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Planner {
    pub classes: Vec<ClassItem>,
    pub tasks: Vec<TaskItem>,
    pub grades: Vec<GradeItem>,
    pub notes: Vec<Note>,
    pub plans: Vec<WebItem>,
    pub sessions: Vec<StudySession>,
    pub profile: Profile,
    /// Progress documents (trophies, xp, pet, boss) kept without a screen.
    pub progress: BTreeMap<String, Value>,
}

/// The common ancestor: per-table hashes plus the two singletons.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub tables: BTreeMap<String, TableSnapshot>,
    pub profile: Option<String>,
    pub game: Option<String>,
}

impl Snapshot {
    fn table(&self, name: &str) -> TableSnapshot {
        self.tables.get(name).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pulled {
    pub planner: Planner,
    /// What the server now holds: save it as the new snapshot.
    pub snapshot: Snapshot,
    /// Rows both sides changed (notes among them became conflicted copies).
    pub conflicts: usize,
    /// Server rows the desktop couldn't read (kept on the server untouched).
    pub unreadable: usize,
}

/// Merge one table and note its new snapshot.
fn merge_table<T: Syncable>(
    table: &str,
    local: &[T],
    server: Vec<T>,
    snap: &Snapshot,
    user: &str,
    next: &mut Snapshot,
    conflicts: &mut usize,
) -> (Vec<T>, Vec<crate::merge::Conflict<T>>) {
    let r = merge_with_server(local, &server, &snap.table(table), user, additive_columns(table));
    next.tables.insert(table.into(), snapshot_of(&server, user));
    *conflicts += r.conflicts.len();
    (r.merged, r.conflicts)
}

/// Only notes have a conflict-copy flow today. Keep both sides untouched for
/// every other table until a reviewed resolution can be shown to the student.
fn merged_or_conflict<T>(
    table: &'static str,
    (merged, conflicts): (Vec<T>, Vec<crate::merge::Conflict<T>>),
) -> Result<Vec<T>, SyncError> {
    if conflicts.is_empty() {
        Ok(merged)
    } else {
        Err(SyncError::Conflict {
            table,
            count: conflicts.len(),
        })
    }
}

/// Put back the details the server has no column for, so taking its copy of a
/// row never wipes them (iOS `fc011cd`). They aren't in any row, so this can't
/// change what the merge decided or what a push would send.
fn keep_device_fields<T: Syncable>(merged: &mut [T], local: &[T], keep: fn(&mut T, &T)) {
    let mine: BTreeMap<&str, &T> = local.iter().map(|t| (t.sync_id(), t)).collect();
    for item in merged {
        if let Some(l) = mine.get(item.sync_id()) {
            keep(item, l);
        }
    }
}

/// Read a table and keep the rows the desktop can hold.
fn read<T>(
    remote: &dyn Remote,
    table: &str,
    parse: impl Fn(&Obj) -> Option<T>,
    bad: &mut usize,
) -> Result<Vec<T>, SyncError> {
    let rows = remote.select_all(table)?;
    let total = rows.len();
    let items: Vec<T> = rows.iter().filter_map(parse).collect();
    *bad += total - items.len();
    Ok(items)
}

/// The profile as the server holds it, laid over this device's.
fn profile_from_row(current: &Profile, row: &Obj) -> Profile {
    let web = map::row_to_profile(row);
    let mut p = profile_with(current, &web);
    for key in [
        "postClassNudge",
        "termSetupPrompted",
        "feeds",
        "quotes",
        "pingsReadAt",
    ] {
        match web.get(key) {
            Some(v) => p.extra.insert(key.into(), v.clone()),
            None => p.extra.remove(key),
        };
    }
    p.attention_days = if web.get("attentionDays") == Some(&json!(4)) {
        4
    } else {
        3
    };
    p
}

/// Pull every table and merge it into `local` (the web's `hydrate`).
/// Any read failing fails the whole pull, so a half-pulled planner is never
/// mistaken for agreement.
pub fn pull(
    remote: &dyn Remote,
    user: &str,
    local: &Planner,
    snap: &Snapshot,
    new_id: impl FnMut() -> String,
    now_ms: i64,
) -> Result<Pulled, SyncError> {
    pull_scoped(remote, user, local, snap, true, new_id, now_ms)
}

/// Pull with C-8's per-device planner switch. Profile and progress always
/// travel; while planner sync is paused, list rows and their snapshot are
/// carried over untouched so resuming is an ordinary three-way merge.
pub fn pull_scoped(
    remote: &dyn Remote,
    user: &str,
    local: &Planner,
    snap: &Snapshot,
    include_lists: bool,
    mut new_id: impl FnMut() -> String,
    now_ms: i64,
) -> Result<Pulled, SyncError> {
    let mut bad = 0;
    let profile_rows = remote.select_all("profiles")?;
    let game_rows = remote.select_all("game_state")?;

    let mut next = if include_lists {
        Snapshot::default()
    } else {
        snap.clone()
    };
    let mut conflicts = 0;
    let mut out = local.clone();
    if include_lists {
        let classes = read(remote, "classes", |r| planner::class_from_row(r).ok(), &mut bad)?;
        let tasks = read(remote, "tasks", |r| Some(planner::task_from_row(r)), &mut bad)?;
        let grades = read(remote, "grades", planner::grade_from_row, &mut bad)?;
        let notes = read(remote, "notes", planner::note_from_row, &mut bad)?;
        let plans = read(remote, "task_plans", planner::task_plan_from_row, &mut bad)?;
        let sessions = read(
            remote,
            "study_sessions",
            planner::study_session_from_row,
            &mut bad,
        )?;
        if bad > 0 {
            return Err(SyncError::UnreadableRows { count: bad });
        }
        out.classes = merged_or_conflict(
            "classes",
            merge_table(
                "classes",
                &local.classes,
                classes,
                snap,
                user,
                &mut next,
                &mut conflicts,
            ),
        )?;
        out.tasks = merged_or_conflict(
            "tasks",
            merge_table(
                "tasks",
                &local.tasks,
                tasks,
                snap,
                user,
                &mut next,
                &mut conflicts,
            ),
        )?;
        keep_device_fields(&mut out.tasks, &local.tasks, keep_task_fields);
        out.grades = merged_or_conflict(
            "grades",
            merge_table(
                "grades",
                &local.grades,
                grades,
                snap,
                user,
                &mut next,
                &mut conflicts,
            ),
        )?;
        keep_device_fields(&mut out.grades, &local.grades, keep_grade_link);
        let (merged_notes, note_conflicts) = merge_table(
            "notes",
            &local.notes,
            notes,
            snap,
            user,
            &mut next,
            &mut conflicts,
        );
        out.notes = merged_notes;
        out.notes
            .extend(conflict_copies(&note_conflicts, &mut new_id, now_ms));
        out.plans = merged_or_conflict(
            "task_plans",
            merge_table(
                "task_plans",
                &local.plans,
                plans,
                snap,
                user,
                &mut next,
                &mut conflicts,
            ),
        )?;
        out.sessions = merged_or_conflict(
            "study_sessions",
            merge_table(
                "study_sessions",
                &local.sessions,
                sessions,
                snap,
                user,
                &mut next,
                &mut conflicts,
            ),
        )?;
    }

    // The profile: a preference changed here since the last agreement
    // outranks the server's copy; otherwise the server's is taken. The
    // pings read marker only moves forward, so the later one is kept.
    if let Some(row) = profile_rows.first() {
        let from_server = profile_from_row(&local.profile, row);
        let local_row = planner::profile_row(&local.profile, user);
        let pending = singleton_pending(&local_row, snap.profile.as_deref(), additive_columns("profiles"));
        let read_at = merge_pings_read_at(&[
            from_server.extra.get("pingsReadAt"),
            local.profile.extra.get("pingsReadAt"),
        ]);
        out.profile = if pending {
            local.profile.clone()
        } else {
            from_server.clone()
        };
        if let Some(at) = read_at {
            out.profile.extra.insert("pingsReadAt".into(), json!(at));
        }
        next.profile = Some(hash_row(&planner::profile_row(&from_server, user).to_json()));
    }

    // Progress: the server's documents are taken as they are (the web does
    // the same); the desktop never edits them.
    if let Some(row) = game_rows.first() {
        let data = row
            .get("data")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for key in ["trophies", "xp", "pet", "boss"] {
            match data.get(key) {
                Some(v) => out.progress.insert(key.into(), v.clone()),
                None => out.progress.remove(key),
            };
        }
        next.game = Some(hash_row(&planner::game_state_row(&out.progress, user).to_json()));
    }

    Ok(Pulled {
        planner: out,
        snapshot: next,
        conflicts,
        unreadable: bad,
    })
}

/// Changes waiting for the server, counted against the snapshot (the
/// status chip's number). Derived, never a running total, so it can't drift.
pub fn pending_count(planner: &Planner, snap: &Snapshot, user: &str) -> usize {
    pending_count_scoped(planner, snap, user, true)
}

pub fn pending_count_scoped(planner: &Planner, snap: &Snapshot, user: &str, include_lists: bool) -> usize {
    let tables = if include_lists {
        push_plans(planner, snap, user)
            .iter()
            .map(|(_, p, _)| p.len())
            .sum()
    } else {
        0
    };
    let profile = usize::from(
        snap.profile.as_deref() != Some(&hash_row(&planner::profile_row(&planner.profile, user).to_json())),
    );
    let game = usize::from(
        snap.game.as_deref()
            != Some(&hash_row(
                &planner::game_state_row(&planner.progress, user).to_json(),
            )),
    );
    tables + profile + game
}

/// Whether something was deleted for good here that the server still has.
/// A pull can't tell that from a row another device just made, and would
/// bring it back, so the app pushes these before its next refresh.
pub fn has_purges(planner: &Planner, snap: &Snapshot, user: &str) -> bool {
    push_plans(planner, snap, user)
        .iter()
        .any(|(_, plan, _)| !plan.purges.is_empty())
}

type TablePlan = (&'static str, PushPlan, Vec<(String, Row)>);

fn push_plans(planner: &Planner, snap: &Snapshot, user: &str) -> Vec<TablePlan> {
    let tables: [(&'static str, Vec<(String, Row)>); 6] = [
        ("classes", rows_of(&planner.classes, user)),
        ("tasks", rows_of(&planner.tasks, user)),
        ("grades", rows_of(&planner.grades, user)),
        ("notes", rows_of(&planner.notes, user)),
        ("task_plans", rows_of(&planner.plans, user)),
        ("study_sessions", rows_of(&planner.sessions, user)),
    ];
    tables
        .into_iter()
        .map(|(name, rows)| {
            let plan = plan_push(&snap.table(name), &rows);
            (name, plan, rows)
        })
        .collect()
}

/// One acknowledged step of a push, for the caller to persist as it lands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ack {
    Profile(String),
    Table { table: &'static str, plan: PushPlan },
    Game(String),
}

/// Send everything that differs from the snapshot (the web's `flush`).
/// Profile first: every other table's `user_id` references it. Each step
/// is acknowledged into `snap` (and handed to `on_ack`) only after the
/// server said yes, so a failure part way loses nothing: the rest stays
/// pending for the retry.
pub fn push(
    remote: &dyn Remote,
    user: &str,
    planner: &Planner,
    snap: &mut Snapshot,
    on_ack: impl FnMut(&Ack, &Snapshot) -> Result<(), SyncError>,
) -> Result<usize, SyncError> {
    push_scoped(remote, user, planner, snap, true, on_ack)
}

pub fn push_scoped(
    remote: &dyn Remote,
    user: &str,
    planner: &Planner,
    snap: &mut Snapshot,
    include_lists: bool,
    mut on_ack: impl FnMut(&Ack, &Snapshot) -> Result<(), SyncError>,
) -> Result<usize, SyncError> {
    let mut sent = 0;
    let profile_row = planner::profile_row(&planner.profile, user);
    let profile_hash = hash_row(&profile_row.to_json());
    if snap.profile.as_deref() != Some(&profile_hash) {
        remote.upsert("profiles", std::slice::from_ref(&profile_row))?;
        snap.profile = Some(profile_hash.clone());
        on_ack(&Ack::Profile(profile_hash), snap)?;
        sent += 1;
    }
    for (table, plan, rows) in push_plans(planner, snap, user)
        .into_iter()
        .filter(|_| include_lists)
    {
        if plan.is_empty() {
            continue;
        }
        let changed: Vec<Row> = rows
            .iter()
            .filter(|(id, _)| plan.upserts.iter().any(|(u, _)| u == id))
            .map(|(_, r)| r.clone())
            .collect();
        remote.upsert(table, &changed)?;
        // A purge is for good: only rows Recently Deleted has let go of.
        if !plan.purges.is_empty() {
            remote.purge(table, &plan.purges)?;
        }
        let entry = snap.tables.entry(table.into()).or_default();
        crate::merge::acknowledge(entry, &plan);
        sent += plan.len();
        on_ack(&Ack::Table { table, plan }, snap)?;
    }
    let game_row = planner::game_state_row(&planner.progress, user);
    let game_hash = hash_row(&game_row.to_json());
    if snap.game.as_deref() != Some(&game_hash) {
        remote.upsert("game_state", std::slice::from_ref(&game_row))?;
        snap.game = Some(game_hash.clone());
        on_ack(&Ack::Game(game_hash), snap)?;
        sent += 1;
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use classping_domain::deadline::parse_date;
    use std::cell::RefCell;

    /// A server in memory: tables of rows keyed by their conflict column,
    /// upserts merging columns like PostgREST's merge-duplicates.
    #[derive(Default)]
    struct Fake {
        tables: RefCell<BTreeMap<String, BTreeMap<String, Obj>>>,
        fail: RefCell<Option<String>>,
        writes: RefCell<usize>,
        reads: RefCell<Vec<String>>,
    }

    impl Remote for Fake {
        fn select_all(&self, table: &str) -> Result<Vec<Obj>, SyncError> {
            self.reads.borrow_mut().push(table.into());
            if let Some(t) = self.fail.borrow().as_deref().filter(|t| *t == table) {
                return Err(SyncError::Network(format!("{t} unreachable")));
            }
            Ok(self
                .tables
                .borrow()
                .get(table)
                .map(|t| t.values().cloned().collect())
                .unwrap_or_default())
        }
        fn upsert(&self, table: &str, rows: &[Row]) -> Result<(), SyncError> {
            let scoped = crate::columns::scope_rows(table, rows)?;
            let key = if matches!(table, "profiles" | "game_state") {
                "user_id"
            } else {
                "id"
            };
            let mut tables = self.tables.borrow_mut();
            let t = tables.entry(table.into()).or_default();
            for r in scoped {
                let v: Obj = serde_json::from_str(&r.to_json()).unwrap();
                let id = v[key].as_str().unwrap().to_owned();
                let slot = t.entry(id).or_default();
                for (k, val) in v {
                    slot.insert(k, val);
                }
            }
            *self.writes.borrow_mut() += 1;
            Ok(())
        }
        fn purge(&self, table: &str, ids: &[String]) -> Result<(), SyncError> {
            if let Some(t) = self.tables.borrow_mut().get_mut(table) {
                for id in ids {
                    t.remove(id);
                }
            }
            Ok(())
        }
    }

    /// One device: its planner and its snapshot.
    struct Device {
        planner: Planner,
        snap: Snapshot,
    }

    impl Device {
        fn new() -> Self {
            Self {
                planner: Planner::default(),
                snap: Snapshot::default(),
            }
        }
        /// After a local change: send it (the web's debounced flush).
        fn push(&mut self, server: &Fake) {
            push(server, "u", &self.planner, &mut self.snap, |_, _| Ok(())).unwrap();
        }

        /// On start or reconnect: pull, merge, then send what's left.
        fn sync(&mut self, server: &Fake) {
            let mut n = 0;
            let pulled = pull(
                server,
                "u",
                &self.planner,
                &self.snap,
                || {
                    n += 1;
                    format!("copy{n}")
                },
                5,
            )
            .unwrap();
            self.planner = pulled.planner;
            self.snap = pulled.snapshot;
            push(server, "u", &self.planner, &mut self.snap, |_, _| Ok(())).unwrap();
            assert_eq!(
                pending_count(&self.planner, &self.snap, "u"),
                0,
                "synced means nothing waiting"
            );
        }
    }

    /// A task as the editor saves it: the web's `reminder` flag on.
    fn task(id: &str, title: &str) -> TaskItem {
        let mut t = TaskItem {
            due: parse_date("2026-11-20"),
            ..TaskItem::new(id, title)
        };
        t.extra.insert("reminder".into(), json!(true));
        t
    }

    fn note(id: &str, body: &str) -> Note {
        Note {
            id: id.into(),
            class_id: String::new(),
            task_id: None,
            date: "2026-11-19".into(),
            title: "Lecture 4".into(),
            body: body.into(),
            updated_at: 0,
            deleted_at: None,
        }
    }

    #[test]
    fn two_devices_converge_without_losing_offline_work() {
        let server = Fake::default();
        let (mut laptop, mut desktop) = (Device::new(), Device::new());

        // The laptop makes a task and syncs; the desktop picks it up.
        laptop.planner.tasks.push(task("t1", "Essay"));
        laptop.sync(&server);
        desktop.sync(&server);
        assert_eq!(desktop.planner.tasks, laptop.planner.tasks);

        // Offline on both: the desktop adds one and renames t1; the laptop
        // makes another. Nothing is lost when both come back.
        desktop.planner.tasks.push(task("t2", "Lab prep"));
        desktop.planner.tasks[0].title = "Essay, final".into();
        laptop.planner.tasks.push(task("t3", "Reading"));
        desktop.sync(&server);
        laptop.sync(&server);
        desktop.sync(&server);
        let titles = |d: &Device| {
            let mut t: Vec<_> = d.planner.tasks.iter().map(|t| t.title.clone()).collect();
            t.sort();
            t
        };
        assert_eq!(titles(&laptop), ["Essay, final", "Lab prep", "Reading"]);
        assert_eq!(titles(&desktop), titles(&laptop));
    }

    #[test]
    fn a_pull_keeps_the_details_the_server_has_no_column_for() {
        use classping_domain::device_fields::{COMPLETED_AT, PLANNING_OVERRIDE, TASK_DEVICE_KEYS, set_done};
        let server = Fake::default();
        let (mut phone, mut desktop) = (Device::new(), Device::new());
        let mut t = task("t1", "Essay");
        set_done(&mut t, true, 1_793_188_800_000);
        t.extra.insert(PLANNING_OVERRIDE.into(), json!(90));
        desktop.planner.tasks.push(t);
        let mut g = GradeItem::new("g1", "c1", "Quiz");
        (g.score, g.weight, g.date) = (8.0, 5.0, "2026-11-02".into());
        g.task_id = Some("t1".into());
        desktop.planner.grades.push(g);
        desktop.sync(&server);
        // None of it is on the server: the web's schema has no such columns.
        for (table, id, keys) in [
            ("tasks", "t1", &TASK_DEVICE_KEYS[..]),
            ("grades", "g1", &["taskId", "task_id"][..]),
        ] {
            let row = server.tables.borrow()[table][id].clone();
            for key in keys {
                assert!(!row.contains_key(*key), "{table}.{key} was pushed");
            }
        }
        // Another device renames both, so this one takes the server's rows.
        phone.sync(&server);
        assert!(!phone.planner.tasks[0].extra.contains_key(COMPLETED_AT));
        phone.planner.tasks[0].title = "Essay, renamed".into();
        phone.planner.grades[0].title = "Quiz 1".into();
        phone.sync(&server);
        desktop.sync(&server);
        let t = &desktop.planner.tasks[0];
        assert_eq!(t.title, "Essay, renamed");
        assert_eq!(t.extra[COMPLETED_AT], json!("2026-10-28T12:00:00Z"));
        assert_eq!(t.extra[PLANNING_OVERRIDE], json!(90));
        assert_eq!(desktop.planner.grades[0].title, "Quiz 1");
        assert_eq!(desktop.planner.grades[0].task_id.as_deref(), Some("t1"));
    }

    #[test]
    fn a_concurrent_task_edit_stops_the_pull_before_either_copy_is_discarded() {
        let server = Fake::default();
        let mut device = Device::new();
        device.planner.tasks.push(task("t1", "Original"));
        device.sync(&server);
        let remote = task("t1", "From another device");
        server.upsert("tasks", &[remote.to_row("u")]).unwrap();
        device.planner.tasks[0].title = "My offline edit".into();

        assert_eq!(
            pull(&server, "u", &device.planner, &device.snap, || "copy".into(), 5).unwrap_err(),
            SyncError::Conflict {
                table: "tasks",
                count: 1
            }
        );
        assert_eq!(device.planner.tasks[0].title, "My offline edit");
        assert_eq!(
            server.select_all("tasks").unwrap()[0]["title"],
            "From another device"
        );
    }

    #[test]
    fn an_unreadable_server_row_stops_the_pull() {
        let server = Fake::default();
        server
            .tables
            .borrow_mut()
            .entry("classes".into())
            .or_default()
            .insert("bad".into(), Obj::new());
        assert_eq!(
            pull(
                &server,
                "u",
                &Planner::default(),
                &Snapshot::default(),
                || "copy".into(),
                5
            )
            .unwrap_err(),
            SyncError::UnreadableRows { count: 1 }
        );
    }

    #[test]
    fn device_only_carries_list_rows_and_snapshot_while_profile_still_syncs() {
        let server = Fake::default();
        let mut local = Planner::default();
        local.tasks.push(task("local", "Private draft"));
        let mut snap = Snapshot::default();
        snap.tables
            .insert("tasks".into(), BTreeMap::from([("old".into(), "hash".into())]));
        let pulled = pull_scoped(&server, "u", &local, &snap, false, || "copy".into(), 5).unwrap();
        assert_eq!(pulled.planner.tasks, local.tasks);
        assert_eq!(pulled.snapshot.tables, snap.tables);
        assert_eq!(&*server.reads.borrow(), &["profiles", "game_state"]);

        let mut pushed = pulled.snapshot;
        push_scoped(&server, "u", &pulled.planner, &mut pushed, false, |_, _| Ok(())).unwrap();
        assert_eq!(pending_count_scoped(&pulled.planner, &pushed, "u", false), 0);
        assert!(server.tables.borrow().get("tasks").is_none());
    }

    #[test]
    fn a_purge_on_one_device_is_not_resurrected_by_the_other() {
        let server = Fake::default();
        let (mut a, mut b) = (Device::new(), Device::new());
        a.planner.tasks = vec![task("t1", "Old quiz"), task("t2", "Keep")];
        a.sync(&server);
        b.sync(&server);
        // Emptied from Recently Deleted on A, which pushes straight away.
        assert!(!has_purges(&a.planner, &a.snap, "u"));
        a.planner.tasks.retain(|t| t.id != "t1");
        assert!(
            has_purges(&a.planner, &a.snap, "u"),
            "pushed before the next pull"
        );
        a.push(&server);
        b.sync(&server);
        assert_eq!(
            b.planner.tasks.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["t2"]
        );
        assert!(!server.tables.borrow()["tasks"].contains_key("t1"));
    }

    #[test]
    fn clearing_one_account_reaches_the_server_and_its_other_devices() {
        use classping_domain::web_account::{cleared_profile, cleared_progress};
        let server = Fake::default();
        let (mut a, mut b) = (Device::new(), Device::new());
        a.planner.tasks = vec![task("t1", "Old quiz")];
        a.planner.notes.push(note("n1", "lecture"));
        a.planner.progress.insert("xp".into(), json!({"xp": 900}));
        a.planner.progress.insert("pet".into(), json!({"bestTier": 3}));
        a.sync(&server);
        b.sync(&server);
        // What Clear all data leaves, pushed before the next pull.
        a.planner.tasks.clear();
        a.planner.notes.clear();
        a.planner.profile = cleared_profile(&a.planner.profile);
        for (key, empty) in cleared_progress() {
            a.planner.progress.insert(key.into(), empty);
        }
        a.push(&server);
        assert!(server.tables.borrow()["tasks"].is_empty() && server.tables.borrow()["notes"].is_empty());
        b.sync(&server);
        assert!(b.planner.tasks.is_empty() && b.planner.notes.is_empty());
        assert_eq!(b.planner.progress["xp"]["xp"], json!(0));
        assert_eq!(b.planner.progress["pet"], json!({"bestTier": 3}));
        // And the device that cleared it doesn't get it back.
        a.sync(&server);
        assert!(a.planner.tasks.is_empty() && a.planner.notes.is_empty());
    }

    #[test]
    fn a_purge_made_offline_comes_back_on_connect_as_the_web_does() {
        let server = Fake::default();
        let mut a = Device::new();
        let mut gone = task("t1", "Old quiz");
        gone.deleted_at = Some(1);
        a.planner.tasks = vec![gone];
        a.sync(&server);
        // Purged while offline, then the app restarts online: pull first.
        a.planner.tasks.clear();
        a.sync(&server);
        assert_eq!(a.planner.tasks.len(), 1);
        assert!(
            a.planner.tasks[0].deleted_at.is_some(),
            "back in Recently Deleted, not live"
        );
    }

    #[test]
    fn a_note_edited_on_both_devices_keeps_both_bodies() {
        let server = Fake::default();
        let (mut a, mut b) = (Device::new(), Device::new());
        a.planner.notes.push(note("n1", "start"));
        a.sync(&server);
        b.sync(&server);
        a.planner.notes[0].body = "laptop notes".into();
        b.planner.notes[0].body = "my notes".into();
        a.sync(&server);
        b.sync(&server);
        let bodies: Vec<_> = b
            .planner
            .notes
            .iter()
            .map(|n| (n.id.as_str(), n.body.as_str(), n.title.as_str()))
            .collect();
        assert_eq!(bodies.len(), 2);
        assert!(bodies.contains(&("n1", "laptop notes", "Lecture 4")));
        let copy = bodies.iter().find(|(id, ..)| *id == "copy1").unwrap();
        assert_eq!(copy.1, "my notes");
        assert!(copy.2.starts_with(classping_domain::notes::CONFLICT_TITLE_PREFIX));
        a.sync(&server);
        assert_eq!(a.planner.notes.len(), 2, "the copy reaches the other device too");
    }

    #[test]
    fn the_profile_keeps_a_local_change_and_the_later_read_marker() {
        let server = Fake::default();
        let (mut a, mut b) = (Device::new(), Device::new());
        a.planner.profile.username = "kelvin".into();
        a.sync(&server);
        b.sync(&server);
        assert_eq!(b.planner.profile.username, "kelvin");
        // B changes a preference offline; A only reads pings.
        b.planner.profile.attention_days = 4;
        a.planner
            .profile
            .extra
            .insert("pingsReadAt".into(), json!(1_800_000_000_000_i64));
        a.sync(&server);
        b.sync(&server);
        assert_eq!(b.planner.profile.attention_days, 4, "the local change wins");
        assert_eq!(
            b.planner.profile.extra["pingsReadAt"],
            json!(1_800_000_000_000_i64)
        );
        a.sync(&server);
        assert_eq!(a.planner.profile.attention_days, 4);
    }

    #[test]
    fn profile_photo_reaches_another_device_and_can_be_removed() {
        let server = Fake::default();
        let (mut laptop, mut desktop) = (Device::new(), Device::new());
        laptop
            .planner
            .profile
            .extra
            .insert("avatarUrl".into(), json!("data:image/jpeg;base64,/9j/4AAQ"));
        laptop.sync(&server);
        desktop.sync(&server);
        assert_eq!(
            desktop.planner.profile.extra["avatarUrl"],
            json!("data:image/jpeg;base64,/9j/4AAQ")
        );
        laptop.planner.profile.extra.remove("avatarUrl");
        laptop.sync(&server);
        desktop.sync(&server);
        assert!(desktop.planner.profile.extra["avatarUrl"].is_null());
    }

    #[test]
    fn a_failed_read_fails_the_whole_pull_and_a_quiet_device_sends_nothing() {
        let server = Fake::default();
        let mut a = Device::new();
        a.planner.tasks.push(task("t1", "Essay"));
        a.sync(&server);
        let writes = *server.writes.borrow();
        a.sync(&server);
        assert_eq!(*server.writes.borrow(), writes, "nothing changed, nothing sent");

        *server.fail.borrow_mut() = Some("notes".into());
        let e = pull(&server, "u", &a.planner, &a.snap, String::new, 0).unwrap_err();
        assert!(matches!(e, SyncError::Network(_)));
    }

    #[test]
    fn counts_what_is_waiting_and_acknowledges_step_by_step() {
        let server = Fake::default();
        let mut a = Device::new();
        a.sync(&server);
        a.planner.tasks.push(task("t1", "Essay"));
        a.planner.notes.push(note("n1", "x"));
        assert_eq!(pending_count(&a.planner, &a.snap, "u"), 2);
        let mut acks = Vec::new();
        let sent = push(&server, "u", &a.planner, &mut a.snap, |ack, _| {
            acks.push(ack.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(sent, 2);
        let tables: Vec<_> = acks
            .iter()
            .filter_map(|a| match a {
                Ack::Table { table, .. } => Some(*table),
                _ => None,
            })
            .collect();
        assert_eq!(tables, ["tasks", "notes"]);
        assert_eq!(pending_count(&a.planner, &a.snap, "u"), 0);
    }
}
