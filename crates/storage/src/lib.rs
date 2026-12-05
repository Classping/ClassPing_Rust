//! The planner on this device: a single SQLite file.
//!
//! A write that returns `Ok` has been committed to disk, which is the only
//! thing that lets the UI say "Saved on this device" (the plan, Local data).
//! "Synced" is a different promise and belongs to the sync crate.
//!
//! Migrations are plain SQL files in `migrations/`, applied in order and
//! tracked with SQLite's built-in `user_version`, so there is no extra table to
//! keep in step. A migration runs inside a transaction: an interrupted upgrade
//! leaves the old schema, never half of the new one.

use std::path::Path;

use std::collections::BTreeMap;

use chrono::NaiveTime;
use classping_domain::deadline::{parse_date, parse_time};
use classping_domain::device_fields::iso_instant;
use classping_domain::gpa::normalize_grades;
use classping_domain::notes::Note;
use classping_domain::recovery::RETENTION_MS;
use classping_domain::study::{StudyMode, StudySession, normalize_study_sessions};
use classping_domain::{
    ClassItem, ClassMeeting, DayIndex, Extra, GradeItem, GradeKind, Profile, SubjectColor, Subtask, TaskItem,
    TaskKind,
};
use rusqlite::{Connection, OptionalExtension, Row, params};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("stored JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("database schema v{found} is newer than this app understands (v{supported}); update ClassPing")]
    FutureSchema { found: i64, supported: i64 },
    #[error("{0} is not a synced table")]
    UnknownSyncTable(String),
    #[error(
        "this account already has saved work on this device; open it without replacing it, then review an import"
    )]
    AccountCacheNotEmpty,
}

pub type Result<T> = std::result::Result<T, StorageError>;

/// Every migration, in order. Index + 1 is the schema version it produces.
const MIGRATIONS: &[&str] = &[
    include_str!("../migrations/0001_planner.sql"),
    include_str!("../migrations/0002_phase1.sql"),
    include_str!("../migrations/0003_notes.sql"),
    include_str!("../migrations/0004_grades.sql"),
    include_str!("../migrations/0005_study_sessions.sql"),
    include_str!("../migrations/0006_sync_snapshot.sql"),
    include_str!("../migrations/0007_device_settings.sql"),
    include_str!("../migrations/0008_planner_version.sql"),
    include_str!("../migrations/0009_grade_task_link.sql"),
];

/// The Supabase tables the sync snapshot covers, in push order after the
/// profile (every table's user_id references it).
pub const SYNC_TABLES: [&str; 6] = [
    "classes",
    "tasks",
    "grades",
    "notes",
    "task_plans",
    "study_sessions",
];

/// What the server last acknowledged for one account: the merge's common
/// ancestor. Plain maps, so storage needn't know the sync crate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSnapshot {
    /// Table → (row id → hash).
    pub tables: BTreeMap<String, BTreeMap<String, String>>,
    pub profile: Option<String>,
    pub game: Option<String>,
    /// Epoch ms of the last acknowledgement; `None` if never.
    pub last_synced_at: Option<i64>,
}

/// Backup collections kept whole until the desktop has screens for them.
pub type Kept = BTreeMap<String, serde_json::Value>;

/// Everything a restore writes, applied in one transaction.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub classes: Vec<ClassItem>,
    pub tasks: Vec<TaskItem>,
    pub profile: Option<Profile>,
    pub kept: Kept,
}

pub struct Database {
    conn: Connection,
}

impl Database {
    /// Open (or create) the database file and bring its schema up to date.
    pub fn open(path: &Path) -> Result<Self> {
        Self::prepare(Connection::open(path)?)
    }

    /// A throwaway database, for tests and previews.
    pub fn open_in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(conn: Connection) -> Result<Self> {
        // WAL keeps reads fast while a write is in flight; foreign keys are off
        // by default in SQLite and we want them on for later tables.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        let mut db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    pub fn schema_version(&self) -> Result<i64> {
        Ok(self.conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
    }

    /// Monotonic across connections, including edits made while a pull is in flight.
    pub fn planner_version(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT value FROM planner_version WHERE id = 1", [], |row| {
                row.get(0)
            })?)
    }

    /// Include deleted rows, opaque web collections and prior sync state: all
    /// of them must survive a later sign-in to the same account.
    pub fn has_account_data(&self) -> Result<bool> {
        account_has_data(&self.conn)
    }

    /// First sign-in may copy anonymous rows only into an untouched account
    /// cache. A returning account must use the reviewed import path instead.
    pub fn adopt_into_empty_account(&mut self, snap: &Snapshot, now_ms: i64) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        if account_has_data(&tx)? {
            return Err(StorageError::AccountCacheNotEmpty);
        }
        write_planner_snapshot(&tx, snap, true, now_ms)?;
        tx.commit()?;
        Ok(())
    }

    fn migrate(&mut self) -> Result<()> {
        let supported = MIGRATIONS.len() as i64;
        let found = self.schema_version()?;
        if found > supported {
            // Opened by an older build after a newer one upgraded the file:
            // refuse rather than write rows the newer schema doesn't expect.
            return Err(StorageError::FutureSchema { found, supported });
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
            let tx = self.conn.transaction()?;
            tx.execute_batch(sql)?;
            if i == 2 {
                // Phase 1 kept web notes as opaque JSON. Move them into rows in
                // the same migration transaction, preserving every field.
                let legacy: Option<String> = tx
                    .query_row("SELECT data FROM kept WHERE key = 'notes'", [], |r| r.get(0))
                    .optional()?;
                if let Some(json) = legacy {
                    for note in serde_json::from_str::<Vec<Note>>(&json)? {
                        write_note(&tx, &note)?;
                    }
                    tx.execute("DELETE FROM kept WHERE key = 'notes'", [])?;
                }
            }
            if i == 3 {
                // The same move for grades, read forgivingly so one odd row in
                // an old backup can't block the upgrade.
                let legacy: Option<String> = tx
                    .query_row("SELECT data FROM kept WHERE key = 'grades'", [], |r| r.get(0))
                    .optional()?;
                if let Some(json) = legacy {
                    for g in normalize_grades(&serde_json::from_str(&json)?) {
                        write_grade_v4(&tx, &g)?;
                    }
                    tx.execute("DELETE FROM kept WHERE key = 'grades'", [])?;
                }
            }
            if i == 4 {
                // And for focus sessions, which phase 1 kept whole.
                let legacy: Option<String> = tx
                    .query_row("SELECT data FROM kept WHERE key = 'studySessions'", [], |r| {
                        r.get(0)
                    })
                    .optional()?;
                if let Some(json) = legacy {
                    for session in normalize_study_sessions(&serde_json::from_str(&json)?) {
                        write_study_session(&tx, &session)?;
                    }
                    tx.execute("DELETE FROM kept WHERE key = 'studySessions'", [])?;
                }
            }
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    // ── classes ────────────────────────────────────────────────────────────

    pub fn classes(&self) -> Result<Vec<ClassItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, short, color, days, additional_meetings, start_min, end_min,
                    remind_before, room, archived, meeting_url, async_online, deleted_at, extra
             FROM classes ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], class_from_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn upsert_class(&self, c: &ClassItem, now_ms: i64) -> Result<()> {
        write_class(&self.conn, c, now_ms)
    }

    // ── tasks ──────────────────────────────────────────────────────────────

    pub fn tasks(&self) -> Result<Vec<TaskItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, class_id, title, due, due_time, done, kind, estimate_minutes, deleted_at,
                    notes, subtasks, extra
             FROM tasks",
        )?;
        let rows = stmt.query_map([], task_from_row)?;
        rows.map(|r| r?).collect()
    }

    pub fn upsert_task(&self, t: &TaskItem, now_ms: i64) -> Result<()> {
        write_task(&self.conn, t, now_ms)
    }

    /// Tick a task done (or undo it). `false` when no such task exists.
    pub fn set_task_done(&self, id: &str, done: bool, now_ms: i64) -> Result<bool> {
        let changed = self.conn.execute(
            &format!("UPDATE tasks SET done = ?2, updated_at = ?3, extra = {COMPLETED_JSON} WHERE id = ?1"),
            params![id, done, now_ms, done.then(|| iso_instant(now_ms))],
        )?;
        Ok(changed == 1)
    }

    /// Tick a task done and, for a repeating one, add its next occurrence
    /// (built by `domain::recurrence::next_occurrence`). One transaction, so
    /// a crash can't leave the tick saved without the copy, or the reverse.
    pub fn complete_task(&mut self, id: &str, next: Option<&TaskItem>, now_ms: i64) -> Result<bool> {
        let tx = self.conn.transaction()?;
        let changed = tx.execute(
            &format!("UPDATE tasks SET done = ?2, updated_at = ?3, extra = {COMPLETED_JSON} WHERE id = ?1"),
            params![id, true, now_ms, iso_instant(now_ms)],
        )?;
        if changed == 1
            && let Some(t) = next
        {
            write_task(&tx, t, now_ms)?;
        }
        tx.commit()?;
        Ok(changed == 1)
    }

    // ── Recently Deleted (web lib/recovery.ts, store deleteClass) ──────────

    /// Move a task to Recently Deleted. An already-deleted task keeps its
    /// original stamp, so the 30 days are counted from the first delete.
    pub fn delete_task(&self, id: &str, at_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, at_ms],
        )?;
        Ok(())
    }

    /// Move a class and its live tasks to Recently Deleted with one stamp.
    /// The shared stamp is how restore knows which tasks went *with* it.
    pub fn delete_class(&mut self, id: &str, at_ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "UPDATE classes SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, at_ms],
        )?;
        tx.execute(
            "UPDATE tasks SET deleted_at = ?2, updated_at = ?2 WHERE class_id = ?1 AND deleted_at IS NULL",
            params![id, at_ms],
        )?;
        tx.execute(
            "UPDATE notes SET deleted_at = ?2, updated_at = ?2 WHERE class_id = ?1 AND deleted_at IS NULL",
            params![id, at_ms],
        )?;
        tx.execute(
            "UPDATE grades SET deleted_at = ?2, updated_at = ?2 WHERE class_id = ?1 AND deleted_at IS NULL",
            params![id, at_ms],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn restore_task(&self, id: &str, now_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE tasks SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now_ms],
        )?;
        Ok(())
    }

    /// Bring a class back with exactly the tasks deleted alongside it; a task
    /// deleted on its own earlier stays in Recently Deleted.
    pub fn restore_class(&mut self, id: &str, now_ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        let stamp: Option<i64> = tx
            .query_row("SELECT deleted_at FROM classes WHERE id = ?1", [id], |r| r.get(0))
            .optional()?
            .flatten();
        if let Some(stamp) = stamp {
            tx.execute(
                "UPDATE tasks SET deleted_at = NULL, updated_at = ?3
                 WHERE class_id = ?1 AND deleted_at = ?2",
                params![id, stamp, now_ms],
            )?;
            tx.execute(
                "UPDATE notes SET deleted_at = NULL, updated_at = ?3
                 WHERE class_id = ?1 AND deleted_at = ?2",
                params![id, stamp, now_ms],
            )?;
            tx.execute(
                "UPDATE grades SET deleted_at = NULL, updated_at = ?3
                 WHERE class_id = ?1 AND deleted_at = ?2",
                params![id, stamp, now_ms],
            )?;
        }
        tx.execute(
            "UPDATE classes SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now_ms],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn purge_task(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM tasks WHERE id = ?1", [id])?;
        Ok(())
    }

    /// A class can't outlive its tasks, so they go first, in the same commit.
    pub fn purge_class(&mut self, id: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM notes WHERE class_id = ?1", [id])?;
        tx.execute("DELETE FROM grades WHERE class_id = ?1", [id])?;
        tx.execute("DELETE FROM tasks WHERE class_id = ?1", [id])?;
        tx.execute("DELETE FROM classes WHERE id = ?1", [id])?;
        tx.commit()?;
        Ok(())
    }

    /// Destroy everything that has sat in Recently Deleted for 30 days.
    /// Returns how many rows went.
    pub fn purge_expired(&mut self, now_ms: i64) -> Result<usize> {
        let cutoff = now_ms - RETENTION_MS;
        let tx = self.conn.transaction()?;
        let mut gone = tx.execute(
            "DELETE FROM tasks WHERE class_id IN
                 (SELECT id FROM classes WHERE deleted_at IS NOT NULL AND deleted_at <= ?1)",
            [cutoff],
        )?;
        gone += tx.execute(
            "DELETE FROM notes WHERE class_id IN
                 (SELECT id FROM classes WHERE deleted_at IS NOT NULL AND deleted_at <= ?1)",
            [cutoff],
        )?;
        gone += tx.execute(
            "DELETE FROM grades WHERE class_id IN
                 (SELECT id FROM classes WHERE deleted_at IS NOT NULL AND deleted_at <= ?1)",
            [cutoff],
        )?;
        gone += tx.execute(
            "DELETE FROM classes WHERE deleted_at IS NOT NULL AND deleted_at <= ?1",
            [cutoff],
        )?;
        gone += tx.execute(
            "DELETE FROM tasks WHERE deleted_at IS NOT NULL AND deleted_at <= ?1",
            [cutoff],
        )?;
        gone += tx.execute(
            "DELETE FROM notes WHERE deleted_at IS NOT NULL AND deleted_at <= ?1",
            [cutoff],
        )?;
        gone += tx.execute(
            "DELETE FROM grades WHERE deleted_at IS NOT NULL AND deleted_at <= ?1",
            [cutoff],
        )?;
        tx.commit()?;
        Ok(gone)
    }

    // ── sync snapshot (per account) ─────────────────────────────────────

    /// The snapshot for `account`, empty if it has never synced.
    pub fn sync_snapshot(&self, account: &str) -> Result<SyncSnapshot> {
        let mut snap = SyncSnapshot::default();
        let mut stmt = self
            .conn
            .prepare("SELECT tbl, id, hash FROM sync_snapshot WHERE account = ?1")?;
        let rows = stmt.query_map([account], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (tbl, id, hash) = row?;
            snap.tables.entry(tbl).or_default().insert(id, hash);
        }
        if let Some((p, g, at)) = self
            .conn
            .query_row(
                "SELECT profile_hash, game_hash, last_synced_at FROM sync_state WHERE account = ?1",
                [account],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
        {
            (snap.profile, snap.game, snap.last_synced_at) = (p, g, at);
        }
        Ok(snap)
    }

    /// Replace `account`'s whole snapshot, in one transaction: after a pull,
    /// it is exactly what the server said it holds.
    pub fn save_sync_snapshot(&mut self, account: &str, snap: &SyncSnapshot) -> Result<()> {
        let tx = self.conn.transaction()?;
        write_sync_snapshot(&tx, account, snap)?;
        tx.commit()?;
        Ok(())
    }

    /// Commit a server pull and its merge baseline together. If this device
    /// changed since the pull's input was captured, leave both untouched so
    /// the caller can pull again against the newer local state.
    pub fn apply_pulled(
        &mut self,
        account: &str,
        expected_version: i64,
        planner: &Snapshot,
        server: &SyncSnapshot,
        now_ms: i64,
    ) -> Result<bool> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let current: i64 = tx.query_row("SELECT value FROM planner_version WHERE id = 1", [], |row| {
            row.get(0)
        })?;
        if current != expected_version {
            return Ok(false);
        }
        write_planner_snapshot(&tx, planner, true, now_ms)?;
        write_sync_snapshot(&tx, account, server)?;
        tx.commit()?;
        Ok(true)
    }

    /// Record one table's acknowledged push: new hashes for the rows sent,
    /// and the purged rows gone. Call only after the server said yes.
    pub fn acknowledge_push(
        &mut self,
        account: &str,
        tbl: &str,
        upserts: &[(String, String)],
        purges: &[String],
    ) -> Result<()> {
        check_sync_table(tbl)?;
        let tx = self.conn.transaction()?;
        for (id, hash) in upserts {
            tx.execute(
                "INSERT INTO sync_snapshot (account, tbl, id, hash) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (account, tbl, id) DO UPDATE SET hash = excluded.hash",
                params![account, tbl, id, hash],
            )?;
        }
        for id in purges {
            tx.execute(
                "DELETE FROM sync_snapshot WHERE account = ?1 AND tbl = ?2 AND id = ?3",
                params![account, tbl, id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Record the singletons and the acknowledgement time.
    pub fn save_sync_state(&self, account: &str, snap: &SyncSnapshot) -> Result<()> {
        write_sync_state(&self.conn, account, snap)
    }

    /// Forget everything this device agreed with `account` (sign-out, or a
    /// device handed to someone else). Planner rows are untouched.
    pub fn forget_sync(&mut self, account: &str) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM sync_snapshot WHERE account = ?1", [account])?;
        tx.execute("DELETE FROM sync_state WHERE account = ?1", [account])?;
        tx.commit()?;
        Ok(())
    }

    // ── kept backup collections ─────────────────────────────────────────

    pub fn kept(&self) -> Result<Kept> {
        let mut stmt = self.conn.prepare("SELECT key, data FROM kept")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = Kept::new();
        for row in rows {
            let (key, data) = row?;
            out.insert(key, serde_json::from_str(&data)?);
        }
        out.insert("notes".into(), serde_json::to_value(self.notes_all()?)?);
        out.insert("grades".into(), serde_json::to_value(self.grades_all()?)?);
        out.insert(
            "studySessions".into(),
            serde_json::to_value(self.study_sessions()?)?,
        );
        Ok(out)
    }

    /// Empty the planner and keep the preferences (web and iOS `clearData`):
    /// every class, task, grade and note, Recently Deleted too, work days,
    /// study sessions and blocks, trophies, XP and the boss. The pet stays:
    /// its best tier was earned for good. `profile` is the one without its
    /// term; `progress` is what's left of trophies, XP and the boss. One transaction, so it's all gone or all still here.
    pub fn clear_planner(
        &mut self,
        profile: &Profile,
        progress: &[(&str, serde_json::Value)],
        now_ms: i64,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute_batch(
            "DELETE FROM notes; DELETE FROM grades; DELETE FROM study_sessions;
             DELETE FROM tasks; DELETE FROM classes;
             DELETE FROM kept WHERE key <> 'pet';",
        )?;
        for (key, empty) in progress {
            write_kept(&tx, key, empty, now_ms)?;
        }
        write_profile(&tx, profile, now_ms)?;
        tx.commit()?;
        Ok(())
    }

    /// Replace one kept document (work days, study plans). The planner
    /// version moves with it, so a pull in flight can't undo the edit.
    pub fn save_kept(&self, key: &str, value: &serde_json::Value, now_ms: i64) -> Result<()> {
        write_kept(&self.conn, key, value, now_ms)
    }

    /// One kept document, or JSON null when it has never been written.
    pub fn kept_value(&self, key: &str) -> Result<serde_json::Value> {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT data FROM kept WHERE key = ?1", [key], |r| r.get(0))
            .optional()?;
        Ok(match raw {
            Some(json) => serde_json::from_str(&json)?,
            None => serde_json::Value::Null,
        })
    }

    // ── study sessions (web StudySession) ──────────────────────────────────

    /// Every finished focus block, oldest first.
    pub fn study_sessions(&self) -> Result<Vec<StudySession>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,task_id,class_id,minutes,completed_at,mode FROM study_sessions ORDER BY completed_at, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(StudySession {
                id: r.get(0)?,
                task_id: r.get(1)?,
                class_id: r.get(2)?,
                minutes: r.get(3)?,
                completed_at: r.get(4)?,
                mode: StudyMode::parse(&r.get::<_, String>(5)?),
            })
        })?;
        rows.map(|row| row.map_err(StorageError::from)).collect()
    }

    /// Record one finished focus block. Committed when this returns `Ok`.
    pub fn add_study_session(&self, session: &StudySession) -> Result<()> {
        write_study_session(&self.conn, session)
    }

    // ── grades (web GradeItem) ─────────────────────────────────────────────

    /// Every grade, deleted ones included (Recently Deleted needs them).
    pub fn grades_all(&self) -> Result<Vec<GradeItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,class_id,title,score,max,weight,date,kind,deleted_at,task_id FROM grades
             ORDER BY date DESC, title COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(GradeItem {
                id: r.get(0)?,
                class_id: r.get(1)?,
                title: r.get(2)?,
                score: r.get(3)?,
                max: r.get(4)?,
                weight: r.get(5)?,
                date: r.get(6)?,
                kind: r
                    .get::<_, Option<String>>(7)?
                    .as_deref()
                    .and_then(GradeKind::parse),
                deleted_at: r.get(8)?,
                task_id: r.get(9)?,
            })
        })?;
        rows.map(|row| row.map_err(StorageError::from)).collect()
    }

    pub fn save_grade(&self, g: &GradeItem, now_ms: i64) -> Result<()> {
        write_grade(&self.conn, g, now_ms)
    }

    pub fn delete_grade(&self, id: &str, at_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE grades SET deleted_at=?2, updated_at=?2 WHERE id=?1 AND deleted_at IS NULL",
            params![id, at_ms],
        )?;
        Ok(())
    }

    pub fn restore_grade(&self, id: &str, now_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE grades SET deleted_at=NULL, updated_at=?2 WHERE id=?1",
            params![id, now_ms],
        )?;
        Ok(())
    }

    pub fn purge_grade(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM grades WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn notes_all(&self) -> Result<Vec<Note>> {
        let mut stmt = self.conn.prepare(
            "SELECT id,class_id,task_id,date,title,body,updated_at,deleted_at FROM notes ORDER BY date DESC, updated_at DESC"
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Note {
                id: r.get(0)?,
                class_id: r.get(1)?,
                task_id: r.get(2)?,
                date: r.get(3)?,
                title: r.get(4)?,
                body: r.get(5)?,
                updated_at: r.get(6)?,
                deleted_at: r.get(7)?,
            })
        })?;
        rows.map(|row| row.map_err(StorageError::from)).collect()
    }

    pub fn save_note(&self, note: &Note) -> Result<()> {
        write_note(&self.conn, note)
    }

    pub fn delete_note(&self, id: &str, deleted_at: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE notes SET deleted_at=?2, updated_at=?2 WHERE id=?1 AND deleted_at IS NULL",
            params![id, deleted_at],
        )?;
        Ok(())
    }

    pub fn restore_note(&self, id: &str, now_ms: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE notes SET deleted_at=NULL, updated_at=?2 WHERE id=?1",
            params![id, now_ms],
        )?;
        Ok(())
    }

    pub fn purge_note(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM notes WHERE id=?1", [id])?;
        Ok(())
    }

    /// Apply a restore: every row lands, or none does. `replace` first clears
    /// what's here (the web's explicit "replace" mode); otherwise the file's
    /// rows win on a matching id and everything else stays.
    pub fn restore(&mut self, snap: &Snapshot, replace: bool, now_ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        write_planner_snapshot(&tx, snap, replace, now_ms)?;
        tx.commit()?;
        Ok(())
    }

    // ── profile ────────────────────────────────────────────────────────────

    /// The saved profile, or the default one on a fresh install.
    pub fn profile(&self) -> Result<Profile> {
        let data: Option<String> = self
            .conn
            .query_row("SELECT data FROM profile WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        Ok(match data {
            Some(json) => serde_json::from_str(&json)?,
            None => Profile::default(),
        })
    }

    pub fn save_profile(&self, p: &Profile, now_ms: i64) -> Result<()> {
        write_profile(&self.conn, p, now_ms)
    }

    /// A setting that belongs to this installation, not the synced profile.
    pub fn device_setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM device_settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?)
    }

    pub fn save_device_setting(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO device_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// Write many rows as one transaction: all of them land, or none do.
    pub fn import(&mut self, classes: &[ClassItem], tasks: &[TaskItem], now_ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        // A transaction derefs to a connection, so the same writers work here.
        for c in classes {
            write_class(&tx, c, now_ms)?;
        }
        for t in tasks {
            write_task(&tx, t, now_ms)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Write a reviewed import or feed refresh as one commit: the planner is
    /// never half-way through it. Removals are soft deletes sharing one stamp
    /// and take a class's own tasks, notes and grades along, exactly as
    /// `delete_class` does, so Recently Deleted restores the set as one piece
    /// (web: `applyFeedWrites` in `lib/store.tsx`).
    pub fn apply_import(&mut self, write: &ImportWrite<'_>, now_ms: i64) -> Result<()> {
        let tx = self.conn.transaction()?;
        for c in write.classes {
            write_class(&tx, c, now_ms)?;
        }
        for t in write.tasks {
            write_task(&tx, t, now_ms)?;
        }
        for n in write.notes {
            write_note(&tx, n)?;
        }
        for g in write.grades {
            write_grade(&tx, g, now_ms)?;
        }
        for id in write.remove_class_ids {
            for table in ["classes", "tasks", "notes", "grades"] {
                let column = if table == "classes" { "id" } else { "class_id" };
                tx.execute(
                    &format!(
                        "UPDATE {table} SET deleted_at = ?2, updated_at = ?2
                         WHERE {column} = ?1 AND deleted_at IS NULL"
                    ),
                    params![id, now_ms],
                )?;
            }
        }
        for id in write.remove_task_ids {
            tx.execute(
                "UPDATE tasks SET deleted_at = ?2, updated_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                params![id, now_ms],
            )?;
        }
        if let Some(p) = write.profile {
            write_profile(&tx, p, now_ms)?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// Everything one import commits together. Rows are upserts, so a feed's
/// accepted updates and its new rows travel the same way.
#[derive(Debug, Default, Clone, Copy)]
pub struct ImportWrite<'a> {
    pub classes: &'a [ClassItem],
    pub tasks: &'a [TaskItem],
    /// A handout's text, saved with its tasks.
    pub notes: &'a [Note],
    /// A Brightspace import's grades, saved with the tasks they finish.
    pub grades: &'a [GradeItem],
    pub remove_class_ids: &'a [String],
    pub remove_task_ids: &'a [String],
    pub profile: Option<&'a Profile>,
}

// The SQL for each write lives once, in free functions over any connection.

/// `completedAt` in step with `done` (?4 is the instant, or NULL to reopen).
/// It's what the five-day grade check-in counts from; kept in `extra` because
/// the server has no column for it (domain::device_fields).
const COMPLETED_JSON: &str = "CASE WHEN ?4 IS NULL THEN json_remove(extra, '$.completedAt')
     ELSE json_set(extra, '$.completedAt', ?4) END";

fn account_has_data(conn: &Connection) -> Result<bool> {
    let found: i64 = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM classes)
            OR EXISTS(SELECT 1 FROM tasks)
            OR EXISTS(SELECT 1 FROM grades)
            OR EXISTS(SELECT 1 FROM notes)
            OR EXISTS(SELECT 1 FROM study_sessions)
            OR EXISTS(SELECT 1 FROM profile)
            OR EXISTS(SELECT 1 FROM kept)
            OR EXISTS(SELECT 1 FROM sync_snapshot)
            OR EXISTS(SELECT 1 FROM sync_state)",
        [],
        |row| row.get(0),
    )?;
    Ok(found != 0)
}

fn write_sync_snapshot(conn: &Connection, account: &str, snap: &SyncSnapshot) -> Result<()> {
    conn.execute("DELETE FROM sync_snapshot WHERE account = ?1", [account])?;
    for (tbl, rows) in &snap.tables {
        check_sync_table(tbl)?;
        for (id, hash) in rows {
            conn.execute(
                "INSERT INTO sync_snapshot (account, tbl, id, hash) VALUES (?1, ?2, ?3, ?4)",
                params![account, tbl, id, hash],
            )?;
        }
    }
    write_sync_state(conn, account, snap)?;
    Ok(())
}

fn write_planner_snapshot(conn: &Connection, snap: &Snapshot, replace: bool, now_ms: i64) -> Result<()> {
    if replace {
        conn.execute_batch("DELETE FROM notes; DELETE FROM grades; DELETE FROM study_sessions; DELETE FROM tasks; DELETE FROM classes; DELETE FROM kept;")?;
    }
    for class in &snap.classes {
        write_class(conn, class, now_ms)?;
    }
    for task in &snap.tasks {
        write_task(conn, task, now_ms)?;
    }
    for (key, value) in &snap.kept {
        if key == "notes" {
            for note in serde_json::from_value::<Vec<Note>>(value.clone())? {
                write_note(conn, &note)?;
            }
            continue;
        }
        if key == "studySessions" {
            for session in normalize_study_sessions(value) {
                write_study_session(conn, &session)?;
            }
            continue;
        }
        if key == "grades" {
            for grade in normalize_grades(value) {
                write_grade(conn, &grade, now_ms)?;
            }
            continue;
        }
        write_kept(conn, key, value, now_ms)?;
    }
    if let Some(profile) = &snap.profile {
        write_profile(conn, profile, now_ms)?;
    }
    Ok(())
}

fn write_kept(conn: &Connection, key: &str, value: &serde_json::Value, now_ms: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO kept (key, data, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT (key) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        params![key, serde_json::to_string(value)?, now_ms],
    )?;
    Ok(())
}

fn write_note(conn: &Connection, note: &Note) -> Result<()> {
    conn.execute(
        "INSERT INTO notes (id,class_id,task_id,date,title,body,updated_at,deleted_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(id) DO UPDATE SET class_id=excluded.class_id,
         task_id=excluded.task_id,date=excluded.date,title=excluded.title,
         body=excluded.body,updated_at=excluded.updated_at,deleted_at=excluded.deleted_at",
        params![
            note.id,
            note.class_id,
            note.task_id,
            note.date,
            note.title,
            note.body,
            note.updated_at,
            note.deleted_at
        ],
    )?;
    Ok(())
}

fn write_grade(conn: &Connection, g: &GradeItem, now_ms: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO grades (id,class_id,title,score,max,weight,date,kind,updated_at,deleted_at,task_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
         ON CONFLICT(id) DO UPDATE SET class_id=excluded.class_id,title=excluded.title,
         score=excluded.score,max=excluded.max,weight=excluded.weight,date=excluded.date,
         kind=excluded.kind,updated_at=excluded.updated_at,deleted_at=excluded.deleted_at,
         task_id=excluded.task_id",
        params![
            g.id,
            g.class_id,
            g.title,
            g.score,
            g.max,
            g.weight,
            g.date,
            g.kind.map(GradeKind::as_str),
            now_ms,
            g.deleted_at,
            g.task_id
        ],
    )?;
    Ok(())
}

/// A grade as schema v4 held it. The upgrade from v3 runs before later
/// columns exist, so it can't use `write_grade`.
fn write_grade_v4(conn: &Connection, g: &GradeItem) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO grades (id,class_id,title,score,max,weight,date,kind,updated_at,deleted_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,0,?9)",
        params![
            g.id,
            g.class_id,
            g.title,
            g.score,
            g.max,
            g.weight,
            g.date,
            g.kind.map(GradeKind::as_str),
            g.deleted_at
        ],
    )?;
    Ok(())
}

fn check_sync_table(tbl: &str) -> Result<()> {
    if SYNC_TABLES.contains(&tbl) {
        Ok(())
    } else {
        Err(StorageError::UnknownSyncTable(tbl.to_owned()))
    }
}

fn write_sync_state(conn: &Connection, account: &str, s: &SyncSnapshot) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_state (account, profile_hash, game_hash, last_synced_at) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (account) DO UPDATE SET profile_hash = excluded.profile_hash,
           game_hash = excluded.game_hash, last_synced_at = excluded.last_synced_at",
        params![account, s.profile, s.game, s.last_synced_at],
    )?;
    Ok(())
}

fn write_study_session(conn: &Connection, s: &StudySession) -> Result<()> {
    conn.execute(
        "INSERT INTO study_sessions (id,task_id,class_id,minutes,completed_at,mode) VALUES (?1,?2,?3,?4,?5,?6)
         ON CONFLICT (id) DO UPDATE SET task_id=excluded.task_id, class_id=excluded.class_id,
           minutes=excluded.minutes, completed_at=excluded.completed_at, mode=excluded.mode",
        params![s.id, s.task_id, s.class_id, s.minutes, s.completed_at, s.mode.as_str()],
    )?;
    Ok(())
}

fn write_profile(conn: &Connection, p: &Profile, now_ms: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO profile (id, data, updated_at) VALUES (1, ?1, ?2)
         ON CONFLICT (id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
        params![serde_json::to_string(p)?, now_ms],
    )?;
    Ok(())
}

fn write_class(conn: &Connection, c: &ClassItem, now_ms: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO classes (id, name, short, color, days, additional_meetings, start_min,
             end_min, remind_before, room, archived, meeting_url, async_online, deleted_at, updated_at,
             extra)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
         ON CONFLICT (id) DO UPDATE SET
             name = excluded.name, short = excluded.short, color = excluded.color,
             days = excluded.days, additional_meetings = excluded.additional_meetings,
             start_min = excluded.start_min, end_min = excluded.end_min,
             remind_before = excluded.remind_before, room = excluded.room,
             archived = excluded.archived, meeting_url = excluded.meeting_url,
             async_online = excluded.async_online, deleted_at = excluded.deleted_at,
             updated_at = excluded.updated_at, extra = excluded.extra",
        params![
            c.id,
            c.name,
            c.short,
            c.color.as_str(),
            serde_json::to_string(&c.days)?,
            serde_json::to_string(&c.additional_meetings)?,
            c.start,
            c.end,
            c.remind_before,
            c.room,
            c.archived,
            c.meeting_url,
            c.async_online,
            c.deleted_at,
            now_ms,
            serde_json::to_string(&c.extra)?,
        ],
    )?;
    Ok(())
}

fn write_task(conn: &Connection, t: &TaskItem, now_ms: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO tasks (id, class_id, title, due, due_time, done, kind,
             estimate_minutes, deleted_at, updated_at, notes, subtasks, extra)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT (id) DO UPDATE SET
             class_id = excluded.class_id, title = excluded.title, due = excluded.due,
             due_time = excluded.due_time, done = excluded.done, kind = excluded.kind,
             estimate_minutes = excluded.estimate_minutes, deleted_at = excluded.deleted_at,
             updated_at = excluded.updated_at, notes = excluded.notes,
             subtasks = excluded.subtasks, extra = excluded.extra",
        params![
            t.id,
            t.class_id,
            t.title,
            t.due.map(|d| d.format("%Y-%m-%d").to_string()),
            t.due_time.map(format_hm),
            t.done,
            t.kind.as_str(),
            t.estimate_minutes,
            t.deleted_at,
            now_ms,
            t.notes,
            serde_json::to_string(&t.subtasks)?,
            serde_json::to_string(&t.extra)?,
        ],
    )?;
    Ok(())
}

fn format_hm(t: NaiveTime) -> String {
    t.format("%H:%M").to_string()
}

fn class_from_row(r: &Row<'_>) -> rusqlite::Result<Result<ClassItem>> {
    let days: String = r.get(4)?;
    let extras: String = r.get(5)?;
    let color: String = r.get(3)?;
    let extra: String = r.get(14)?;
    let build = || -> Result<ClassItem> {
        Ok(ClassItem {
            id: r.get(0)?,
            name: r.get(1)?,
            short: r.get(2)?,
            color: SubjectColor::parse(&color),
            days: serde_json::from_str::<Vec<DayIndex>>(&days)?,
            additional_meetings: serde_json::from_str::<Vec<ClassMeeting>>(&extras)?,
            start: r.get(6)?,
            end: r.get(7)?,
            remind_before: r.get(8)?,
            room: r.get(9)?,
            archived: r.get(10)?,
            meeting_url: r.get(11)?,
            async_online: r.get(12)?,
            deleted_at: r.get(13)?,
            extra: serde_json::from_str::<Extra>(&extra)?,
        })
    };
    Ok(build())
}

fn task_from_row(r: &Row<'_>) -> rusqlite::Result<Result<TaskItem>> {
    let due: Option<String> = r.get(3)?;
    let due_time: Option<String> = r.get(4)?;
    let kind: String = r.get(6)?;
    let subtasks: String = r.get(10)?;
    let extra: String = r.get(11)?;
    let build = || -> Result<TaskItem> {
        Ok(TaskItem {
            id: r.get(0)?,
            class_id: r.get(1)?,
            title: r.get(2)?,
            // Re-validated on the way out: a malformed day reads as undated
            // rather than as a wrong date, the same rule as the web.
            due: due.as_deref().and_then(parse_date),
            due_time: due_time.as_deref().and_then(parse_time),
            done: r.get(5)?,
            kind: TaskKind::parse(&kind),
            estimate_minutes: r.get(7)?,
            deleted_at: r.get(8)?,
            notes: r.get(9)?,
            subtasks: serde_json::from_str::<Vec<Subtask>>(&subtasks)?,
            extra: serde_json::from_str::<Extra>(&extra)?,
        })
    };
    Ok(build())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(id: &str) -> ClassItem {
        ClassItem {
            short: "BIO".into(),
            color: SubjectColor::Teal,
            days: vec![DayIndex::MONDAY, DayIndex::new(2).unwrap()],
            start: 540,
            end: 615,
            room: Some("Sci 204".into()),
            additional_meetings: vec![ClassMeeting {
                id: "lab".into(),
                days: vec![DayIndex::new(3).unwrap()],
                start: 780,
                end: 900,
                room: None,
                label: Some("Lab".into()),
            }],
            extra: Extra::from([("instructor".to_string(), serde_json::json!("Dr. Okafor"))]),
            ..ClassItem::new(id, "Biology")
        }
    }

    fn task(id: &str) -> TaskItem {
        TaskItem {
            class_id: "bio".into(),
            due: parse_date("2026-11-20"),
            due_time: parse_time("23:30"),
            kind: TaskKind::Exam,
            estimate_minutes: Some(45),
            notes: Some("Chapters 1-4".into()),
            subtasks: vec![Subtask {
                id: "s1".into(),
                title: "Flashcards".into(),
                done: true,
            }],
            ..TaskItem::new(id, "Midterm")
        }
    }

    #[test]
    fn fresh_database_is_on_the_latest_schema() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        assert!(db.classes().unwrap().is_empty());
        assert_eq!(db.profile().unwrap(), Profile::default());
    }

    #[test]
    fn v6_database_adds_device_settings_without_touching_the_planner() {
        let conn = Connection::open_in_memory().unwrap();
        for (index, sql) in MIGRATIONS.iter().take(6).enumerate() {
            conn.execute_batch(sql).unwrap();
            conn.pragma_update(None, "user_version", index as i64 + 1)
                .unwrap();
        }
        let mut db = Database { conn };
        db.upsert_class(&class("bio"), 1).unwrap();
        db.migrate().unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        db.save_device_setting("sync.plannerOnDevice", "true").unwrap();
        assert_eq!(
            db.device_setting("sync.plannerOnDevice").unwrap().as_deref(),
            Some("true")
        );
        assert_eq!(db.classes().unwrap(), vec![class("bio")]);
    }

    #[test]
    fn classes_and_tasks_round_trip_exactly() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_class(&class("bio"), 1).unwrap();
        db.upsert_task(&task("t1"), 1).unwrap();
        assert_eq!(db.classes().unwrap(), vec![class("bio")]);
        assert_eq!(db.tasks().unwrap(), vec![task("t1")]);

        // Upsert replaces rather than duplicating.
        let mut renamed = class("bio");
        renamed.name = "Cell Biology".into();
        db.upsert_class(&renamed, 2).unwrap();
        assert_eq!(db.classes().unwrap(), vec![renamed]);
    }

    #[test]
    fn ticking_a_task_persists() {
        let db = Database::open_in_memory().unwrap();
        db.upsert_task(&task("t1"), 1).unwrap();
        assert!(db.set_task_done("t1", true, 2).unwrap());
        assert!(db.tasks().unwrap()[0].done);
        assert!(!db.set_task_done("missing", true, 2).unwrap());
    }

    #[test]
    fn completing_a_repeating_task_saves_the_tick_and_its_copy_together() {
        use classping_domain::recurrence::{Repeat, next_occurrence, parent_of, set_repeat};
        let mut db = Database::open_in_memory().unwrap();
        let mut t = task("t1");
        set_repeat(&mut t, Some(Repeat::Weekly), None);
        db.upsert_task(&t, 1).unwrap();
        let next = next_occurrence(&t, &db.tasks().unwrap(), "t2".into());
        assert!(db.complete_task("t1", next.as_ref(), 2).unwrap());
        let tasks = db.tasks().unwrap();
        let copy = tasks.iter().find(|x| x.id == "t2").unwrap();
        assert!(tasks.iter().find(|x| x.id == "t1").unwrap().done);
        assert_eq!(copy.due, parse_date("2026-11-27"));
        assert_eq!(parent_of(copy), Some("t1"));

        // A task that isn't there spawns nothing.
        let stray = next_occurrence(&t, &[], "t9".into());
        assert!(!db.complete_task("missing", stray.as_ref(), 3).unwrap());
        assert_eq!(db.tasks().unwrap().len(), 2);
    }

    #[test]
    fn profile_round_trips() {
        let db = Database::open_in_memory().unwrap();
        let p = Profile {
            username: "kelvin".into(),
            finals_date: parse_date("2026-12-10"),
            ..Profile::default()
        };
        db.save_profile(&p, 1).unwrap();
        assert_eq!(db.profile().unwrap(), p);
    }

    #[test]
    fn a_failed_import_writes_nothing() {
        let mut db = Database::open_in_memory().unwrap();
        let mut bad = task("t2");
        // Breaks the CHECK constraint, so the second row fails mid-import.
        bad.estimate_minutes = Some(5000);
        let err = db.import(&[class("bio")], &[task("t1"), bad], 1);
        assert!(err.is_err());
        assert!(db.classes().unwrap().is_empty());
        assert!(db.tasks().unwrap().is_empty());
    }

    #[test]
    fn deleting_a_class_takes_its_tasks_and_restore_brings_back_only_those() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_class(&class("bio"), 1).unwrap();
        db.upsert_task(&task("own"), 1).unwrap();
        db.upsert_task(&task("with"), 1).unwrap();
        // Deleted on its own first, so it must stay deleted after the restore.
        db.delete_task("own", 50).unwrap();
        db.delete_class("bio", 100).unwrap();

        let tasks = db.tasks().unwrap();
        let stamp = |id: &str| tasks.iter().find(|t| t.id == id).unwrap().deleted_at;
        assert_eq!(stamp("own"), Some(50));
        assert_eq!(stamp("with"), Some(100));

        db.restore_class("bio", 200).unwrap();
        let tasks = db.tasks().unwrap();
        let stamp = |id: &str| tasks.iter().find(|t| t.id == id).unwrap().deleted_at;
        assert_eq!(stamp("with"), None);
        assert_eq!(stamp("own"), Some(50));
        assert_eq!(db.classes().unwrap()[0].deleted_at, None);
    }

    #[test]
    fn purge_waits_thirty_days_and_takes_children_first() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_class(&class("bio"), 1).unwrap();
        db.upsert_task(&task("t1"), 1).unwrap();
        db.delete_class("bio", 0).unwrap();
        assert_eq!(db.purge_expired(RETENTION_MS - 1).unwrap(), 0);
        assert_eq!(db.purge_expired(RETENTION_MS).unwrap(), 2);
        assert!(db.classes().unwrap().is_empty());
        assert!(db.tasks().unwrap().is_empty());
    }

    #[test]
    fn restore_is_all_or_nothing_and_replace_clears_first() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_task(&task("here"), 1).unwrap();
        let mut bad = task("bad");
        bad.estimate_minutes = Some(5000);
        let snap = Snapshot {
            classes: vec![class("bio")],
            tasks: vec![task("t1"), bad],
            ..Snapshot::default()
        };
        assert!(db.restore(&snap, true, 2).is_err());
        assert_eq!(db.tasks().unwrap().len(), 1, "a failed restore changes nothing");

        let snap = Snapshot {
            classes: vec![class("bio")],
            tasks: vec![task("t1")],
            profile: None,
            kept: Kept::from([("grades".to_string(), serde_json::json!([{"id": "g1"}]))]),
        };
        db.restore(&snap, false, 3).unwrap();
        assert_eq!(db.tasks().unwrap().len(), 2, "merge keeps what was here");
        assert_eq!(db.kept().unwrap()["grades"][0]["id"], "g1");
        db.restore(&snap, true, 4).unwrap();
        assert_eq!(db.tasks().unwrap().len(), 1, "replace keeps only the file");
    }

    #[test]
    fn a_v1_database_upgrades_and_keeps_its_rows() {
        let dir = std::env::temp_dir().join(format!("classping-v1-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("v1.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.pragma_update(None, "user_version", 1).unwrap();
            conn.execute(
                "INSERT INTO tasks (id, title, updated_at) VALUES ('old', 'Essay', 1)",
                [],
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), MIGRATIONS.len() as i64);
        let t = &db.tasks().unwrap()[0];
        assert_eq!(t.title, "Essay");
        assert!(t.subtasks.is_empty() && t.extra.is_empty() && t.notes.is_none());
        drop(db);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 1f end to end: the web's own backup file, restored into SQLite and
    /// exported again, comes back class for class and task for task.
    #[test]
    fn a_web_backup_survives_the_database() {
        use classping_domain::backup::{Mode, apply_restore, build_backup, validate_backup};
        let raw = include_str!("../../../tests/fixtures/backup-v4.json");
        let file = validate_backup(raw).unwrap();
        let mut db = Database::open_in_memory().unwrap();
        let r = apply_restore(&file, &db.profile().unwrap(), &db.kept().unwrap(), Mode::Merge);
        let snap = Snapshot {
            classes: r.classes,
            tasks: r.tasks,
            profile: Some(r.profile),
            kept: r.kept,
        };
        db.restore(&snap, false, 1).unwrap();

        let out = build_backup(
            &db.classes().unwrap(),
            &db.tasks().unwrap(),
            &db.profile().unwrap(),
            &db.kept().unwrap(),
            "2026-11-19T12:00:00.000Z",
            "test",
        );
        let again = validate_backup(&out.to_string()).unwrap();
        let by_id = |mut v: Vec<ClassItem>| {
            v.sort_by(|a, b| a.id.cmp(&b.id));
            v
        };
        assert_eq!(by_id(again.classes), by_id(file.classes));
        let mut tasks = again.tasks;
        tasks.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(tasks, file.tasks);
        assert_eq!(again.kept, file.kept);
        assert_eq!(db.profile().unwrap().username, "kel");
    }

    #[test]
    fn notes_round_trip_through_backup_and_recovery() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_class(&class("bio"), 1).unwrap();
        let note = Note {
            id: "n1".into(),
            class_id: "bio".into(),
            task_id: None,
            date: "2026-09-01".into(),
            title: "Lecture".into(),
            body: "**Ionic** bonds".into(),
            updated_at: 10,
            deleted_at: None,
        };
        db.save_note(&note).unwrap();
        assert_eq!(db.kept().unwrap()["notes"][0]["body"], "**Ionic** bonds");
        db.delete_class("bio", 20).unwrap();
        assert_eq!(db.notes_all().unwrap()[0].deleted_at, Some(20));
        db.restore_class("bio", 30).unwrap();
        assert_eq!(db.notes_all().unwrap()[0].deleted_at, None);
        let snap = Snapshot {
            classes: vec![class("bio")],
            kept: Kept::from([("notes".into(), serde_json::json!([note]))]),
            ..Snapshot::default()
        };
        db.restore(&snap, true, 40).unwrap();
        assert_eq!(db.notes_all().unwrap().len(), 1);
        assert_eq!(db.kept().unwrap()["notes"][0]["title"], "Lecture");
        db.delete_note("n1", 50).unwrap();
        assert_eq!(db.purge_expired(50 + RETENTION_MS - 1).unwrap(), 0);
        assert_eq!(db.purge_expired(50 + RETENTION_MS).unwrap(), 1);
        assert!(db.notes_all().unwrap().is_empty());
    }

    #[test]
    fn v2_kept_notes_move_into_rows_in_the_migration() {
        let path = std::env::temp_dir().join(format!("classping-notes-{}.sqlite", std::process::id()));
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.execute_batch(MIGRATIONS[1]).unwrap();
            conn.pragma_update(None, "user_version", 2).unwrap();
            conn.execute(
                "INSERT INTO kept (key,data,updated_at) VALUES ('notes',?1,1)",
                [r#"[{"id":"n1","classId":"","date":"2026-09-01","title":"","body":"hello","updatedAt":1}]"#],
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        assert_eq!(db.notes_all().unwrap()[0].body, "hello");
        assert_eq!(db.kept().unwrap()["notes"][0]["id"], "n1");
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn v3_kept_grades_move_into_rows_in_the_migration() {
        let path = std::env::temp_dir().join(format!("classping-grades-{}.sqlite", std::process::id()));
        let web = r#"[{"id":"g1","classId":"bio","title":"Midterm","score":82,"max":100,"weight":25,"date":"2026-10-14","kind":"exam"},{"id":"g2","classId":"bio","title":"Lab","score":17.5,"max":20,"weight":12.5,"date":"2026-10-20"},{"title":"no id"}]"#;
        {
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..3] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 3).unwrap();
            conn.execute(
                "INSERT INTO kept (key,data,updated_at) VALUES ('grades',?1,1)",
                [web],
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        let grades = db.grades_all().unwrap();
        assert_eq!(grades.len(), 2, "the row with no id is dropped");
        assert_eq!(
            grades.iter().find(|g| g.id == "g1").unwrap().kind,
            Some(GradeKind::Exam)
        );
        // The backup view is rebuilt from rows, in the web's exact shape.
        let kept = db.kept().unwrap();
        let g2 = kept["grades"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["id"] == "g2")
            .unwrap();
        assert_eq!(
            g2,
            &serde_json::json!({"id":"g2","classId":"bio","title":"Lab","score":17.5,"max":20,"weight":12.5,"date":"2026-10-20"})
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn v4_kept_study_sessions_move_into_rows_in_the_migration() {
        let path = std::env::temp_dir().join(format!("classping-study-{}.sqlite", std::process::id()));
        let web = r#"[{"id":"s1","taskId":"t1","classId":null,"minutes":25,"completedAt":1700000000000,"mode":"pomodoro"},{"id":"s2","minutes":0,"completedAt":1}]"#;
        {
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..4] {
                conn.execute_batch(sql).unwrap();
            }
            conn.pragma_update(None, "user_version", 4).unwrap();
            conn.execute(
                "INSERT INTO kept (key,data,updated_at) VALUES ('studySessions',?1,1)",
                [web],
            )
            .unwrap();
        }
        let db = Database::open(&path).unwrap();
        let sessions = db.study_sessions().unwrap();
        assert_eq!(sessions.len(), 1, "the zero-minute row is dropped");
        assert_eq!(sessions[0].mode, StudyMode::Pomodoro);
        assert_eq!(
            db.kept().unwrap()["studySessions"],
            serde_json::json!([{"id":"s1","taskId":"t1","classId":null,"minutes":25,"completedAt":1700000000000_i64,"mode":"pomodoro"}])
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn study_sessions_are_recorded_and_restored() {
        let mut db = Database::open_in_memory().unwrap();
        let s = StudySession {
            id: "s1".into(),
            task_id: Some("t1".into()),
            class_id: Some("bio".into()),
            minutes: 45,
            completed_at: 10,
            mode: StudyMode::Timer,
        };
        db.add_study_session(&s).unwrap();
        assert_eq!(db.study_sessions().unwrap(), vec![s.clone()]);
        // A restore in replace mode clears them; the file's own come back.
        let snap = Snapshot {
            kept: Kept::from([(
                "studySessions".to_string(),
                serde_json::json!([{"id":"s9","minutes":15,"completedAt":3,"mode":"timer"}]),
            )]),
            ..Snapshot::default()
        };
        db.restore(&snap, true, 1).unwrap();
        let ids: Vec<_> = db.study_sessions().unwrap().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, vec!["s9"]);
        // Merge keeps what's here and adds the file's.
        db.add_study_session(&s).unwrap();
        db.restore(&snap, false, 2).unwrap();
        assert_eq!(db.study_sessions().unwrap().len(), 2);
    }

    #[test]
    fn the_sync_snapshot_is_per_account_and_survives_a_reopen() {
        let path = std::env::temp_dir().join(format!("classping-snap-{}.sqlite", std::process::id()));
        {
            let mut db = Database::open(&path).unwrap();
            let mut snap = SyncSnapshot {
                profile: Some("p1".into()),
                last_synced_at: Some(42),
                ..SyncSnapshot::default()
            };
            snap.tables
                .entry("tasks".into())
                .or_default()
                .insert("t1".into(), "h1".into());
            db.save_sync_snapshot("user_a", &snap).unwrap();
            db.save_sync_snapshot("user_b", &SyncSnapshot::default()).unwrap();
        }
        let mut db = Database::open(&path).unwrap();
        let a = db.sync_snapshot("user_a").unwrap();
        assert_eq!(a.tables["tasks"]["t1"], "h1");
        assert_eq!((a.profile.as_deref(), a.last_synced_at), (Some("p1"), Some(42)));
        assert!(
            db.sync_snapshot("user_b").unwrap().tables.is_empty(),
            "accounts never share"
        );
        assert_eq!(db.sync_snapshot("nobody").unwrap(), SyncSnapshot::default());

        // A push acknowledges some rows and purges others.
        db.acknowledge_push(
            "user_a",
            "tasks",
            &[("t2".into(), "h2".into()), ("t1".into(), "h1b".into())],
            &[],
        )
        .unwrap();
        db.acknowledge_push("user_a", "tasks", &[], &["t2".into()])
            .unwrap();
        let a = db.sync_snapshot("user_a").unwrap();
        assert_eq!(a.tables["tasks"].len(), 1);
        assert_eq!(a.tables["tasks"]["t1"], "h1b");
        assert!(matches!(
            db.acknowledge_push("user_a", "users; DROP", &[], &[]),
            Err(StorageError::UnknownSyncTable(_))
        ));

        // Saving replaces the whole snapshot; forgetting clears only sync state.
        db.upsert_task(&TaskItem::new("t1", "Essay"), 1).unwrap();
        db.save_sync_snapshot("user_a", &SyncSnapshot::default()).unwrap();
        assert!(db.sync_snapshot("user_a").unwrap().tables.is_empty());
        db.forget_sync("user_a").unwrap();
        assert_eq!(db.tasks().unwrap().len(), 1, "planner rows are untouched");
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn pulled_rows_cannot_replace_an_edit_made_during_network_work() {
        let dir = std::env::temp_dir().join(format!(
            "classping-pull-race-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("planner.sqlite");
        let mut worker = Database::open(&path).unwrap();
        let editor = Database::open(&path).unwrap();
        editor.upsert_task(&task("local"), 1).unwrap();
        let expected = worker.planner_version().unwrap();

        // Another connection commits while the simulated server request runs.
        editor.upsert_task(&task("newer"), 2).unwrap();
        let remote = Snapshot {
            tasks: vec![task("server")],
            ..Snapshot::default()
        };
        let server = SyncSnapshot {
            profile: Some("server-profile".into()),
            ..SyncSnapshot::default()
        };
        assert!(
            !worker
                .apply_pulled("account", expected, &remote, &server, 3)
                .unwrap()
        );
        assert_eq!(worker.tasks().unwrap().len(), 2);
        assert_eq!(worker.sync_snapshot("account").unwrap(), SyncSnapshot::default());
        drop(editor);
        drop(worker);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pulled_rows_and_their_sync_baseline_commit_together() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_task(&task("local"), 1).unwrap();
        let expected = db.planner_version().unwrap();
        let remote = Snapshot {
            tasks: vec![task("server")],
            ..Snapshot::default()
        };
        let mut invalid = SyncSnapshot::default();
        invalid.tables.insert("not_a_table".into(), BTreeMap::new());
        assert!(
            db.apply_pulled("account", expected, &remote, &invalid, 2)
                .is_err()
        );
        assert_eq!(db.tasks().unwrap()[0].id, "local");
        assert_eq!(db.planner_version().unwrap(), expected);
        assert_eq!(db.sync_snapshot("account").unwrap(), SyncSnapshot::default());

        let server = SyncSnapshot {
            profile: Some("server-profile".into()),
            ..SyncSnapshot::default()
        };
        assert!(db.apply_pulled("account", expected, &remote, &server, 2).unwrap());
        assert_eq!(db.tasks().unwrap()[0].id, "server");
        assert_eq!(db.sync_snapshot("account").unwrap().profile, server.profile);
    }

    #[test]
    fn anonymous_adoption_cannot_replace_a_returning_accounts_work() {
        let mut account = Database::open_in_memory().unwrap();
        let anonymous = Snapshot {
            tasks: vec![task("guest")],
            ..Snapshot::default()
        };
        assert!(!account.has_account_data().unwrap());
        account.adopt_into_empty_account(&anonymous, 1).unwrap();
        assert_eq!(account.tasks().unwrap()[0].id, "guest");

        let another_guest = Snapshot {
            tasks: vec![task("other-guest")],
            ..Snapshot::default()
        };
        assert!(matches!(
            account.adopt_into_empty_account(&another_guest, 2),
            Err(StorageError::AccountCacheNotEmpty)
        ));
        assert_eq!(account.tasks().unwrap()[0].id, "guest");

        let mut synced = Database::open_in_memory().unwrap();
        synced
            .save_sync_snapshot("account", &SyncSnapshot::default())
            .unwrap();
        assert!(matches!(
            synced.adopt_into_empty_account(&anonymous, 2),
            Err(StorageError::AccountCacheNotEmpty)
        ));
    }

    #[test]
    fn grades_follow_their_class_into_and_out_of_recently_deleted() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_class(&class("bio"), 1).unwrap();
        let g = |id: &str| GradeItem {
            score: 9.0,
            max: 10.0,
            weight: 20.0,
            ..GradeItem::new(id, "bio", "Quiz")
        };
        db.save_grade(&g("alone"), 1).unwrap();
        db.save_grade(&g("with"), 1).unwrap();
        // One deleted on its own first stays deleted when the class comes back.
        db.delete_grade("alone", 5).unwrap();
        db.delete_class("bio", 10).unwrap();
        assert!(db.grades_all().unwrap().iter().all(|g| g.deleted_at.is_some()));
        db.restore_class("bio", 20).unwrap();
        let live: Vec<_> = db
            .grades_all()
            .unwrap()
            .into_iter()
            .filter(GradeItem::is_live)
            .map(|g| g.id)
            .collect();
        assert_eq!(live, ["with"]);
        db.restore_grade("alone", 21).unwrap();
        assert_eq!(db.grades_all().unwrap().iter().filter(|g| g.is_live()).count(), 2);

        // Thirty days on, a deleted grade is gone for good.
        db.delete_grade("alone", 100).unwrap();
        db.purge_expired(100 + RETENTION_MS).unwrap();
        assert_eq!(db.grades_all().unwrap().len(), 1);
        db.purge_class("bio").unwrap();
        assert!(db.grades_all().unwrap().is_empty());
    }

    #[test]
    fn a_restore_writes_grades_as_rows_and_replace_clears_them() {
        let mut db = Database::open_in_memory().unwrap();
        db.save_grade(&GradeItem::new("old", "bio", "Old"), 1).unwrap();
        let snap = Snapshot {
            kept: Kept::from([(
                "grades".into(),
                serde_json::json!([{"id":"g1","classId":"bio","title":"Quiz","score":8,"max":10,"weight":10,"date":"2026-10-01"}]),
            )]),
            ..Snapshot::default()
        };
        db.restore(&snap, false, 2).unwrap();
        assert_eq!(db.grades_all().unwrap().len(), 2);
        db.restore(&snap, true, 3).unwrap();
        let ids: Vec<_> = db.grades_all().unwrap().into_iter().map(|g| g.id).collect();
        assert_eq!(ids, ["g1"]);
    }

    #[test]
    fn refuses_a_database_from_a_newer_app() {
        let dir = std::env::temp_dir().join(format!("classping-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("future.sqlite");
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", 99).unwrap();
        }
        assert!(matches!(
            Database::open(&path),
            Err(StorageError::FutureSchema { found: 99, .. })
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_import_lands_whole_and_removals_share_one_stamp() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_class(&class("bio"), 1).unwrap();
        db.upsert_task(&task("t1"), 1).unwrap();
        let mut lone = task("t2");
        lone.class_id = "art".into();
        db.upsert_task(&lone, 1).unwrap();

        let mut bad = task("bad");
        bad.estimate_minutes = Some(5000);
        let profile = Profile {
            username: "Sam".into(),
            ..Profile::default()
        };
        let failed = ImportWrite {
            tasks: std::slice::from_ref(&bad),
            remove_class_ids: &["bio".to_string()],
            profile: Some(&profile),
            ..ImportWrite::default()
        };
        assert!(db.apply_import(&failed, 2).is_err());
        assert!(
            db.classes().unwrap()[0].deleted_at.is_none(),
            "a failed import changes nothing"
        );
        assert_eq!(db.profile().unwrap().username, "");

        let added = class("chem");
        let write = ImportWrite {
            classes: std::slice::from_ref(&added),
            remove_class_ids: &["bio".to_string()],
            remove_task_ids: &["t2".to_string()],
            profile: Some(&profile),
            ..ImportWrite::default()
        };
        db.apply_import(&write, 7).unwrap();
        let classes = db.classes().unwrap();
        let bio = classes.iter().find(|c| c.id == "bio").unwrap();
        assert_eq!(bio.deleted_at, Some(7));
        assert!(classes.iter().any(|c| c.id == "chem" && c.deleted_at.is_none()));
        assert!(db.tasks().unwrap().iter().all(|t| t.deleted_at == Some(7)));
        assert_eq!(db.profile().unwrap().username, "Sam");
        // One stamp means restoring the class brings its own task back.
        db.restore_class("bio", 8).unwrap();
        let tasks = db.tasks().unwrap();
        assert!(tasks.iter().find(|t| t.id == "t1").unwrap().deleted_at.is_none());
        assert_eq!(tasks.iter().find(|t| t.id == "t2").unwrap().deleted_at, Some(7));
    }

    #[test]
    fn done_and_its_completion_time_move_together() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_task(&task("t1"), 1).unwrap();
        assert!(db.complete_task("t1", None, 1_793_188_800_000).unwrap());
        let stamp = |db: &Database| db.tasks().unwrap()[0].extra.get("completedAt").cloned();
        assert_eq!(stamp(&db), Some(serde_json::json!("2026-10-28T12:00:00Z")));
        db.set_task_done("t1", false, 2).unwrap();
        assert_eq!(stamp(&db), None);
        db.set_task_done("t1", true, 1_793_188_800_000).unwrap();
        assert!(stamp(&db).is_some());
        // The rest of `extra` is untouched.
        let mut t = db.tasks().unwrap().remove(0);
        t.extra.insert("repeat".into(), serde_json::json!("weekly"));
        db.upsert_task(&t, 3).unwrap();
        db.set_task_done("t1", false, 4).unwrap();
        assert_eq!(db.tasks().unwrap()[0].extra["repeat"], "weekly");
    }

    #[test]
    fn v8_grades_gain_a_task_link_that_round_trips() {
        let conn = Connection::open_in_memory().unwrap();
        for sql in &MIGRATIONS[..8] {
            conn.execute_batch(sql).unwrap();
        }
        conn.pragma_update(None, "user_version", 8).unwrap();
        conn.execute(
            "INSERT INTO grades (id,class_id,title,score,max,weight,date,updated_at) VALUES ('g1','c','Quiz',8,10,5,'2026-11-02',1)",
            [],
        )
        .unwrap();
        let mut db = Database { conn };
        db.migrate().unwrap();
        let mut g = db.grades_all().unwrap().remove(0);
        assert_eq!((g.title.as_str(), g.task_id.as_deref()), ("Quiz", None));
        g.task_id = Some("t1".into());
        db.save_grade(&g, 2).unwrap();
        assert_eq!(db.grades_all().unwrap()[0], g);
        // And it survives a pull's replace, through the kept map.
        let snap = Snapshot {
            kept: db.kept().unwrap(),
            ..Snapshot::default()
        };
        let version = db.planner_version().unwrap();
        assert!(
            db.apply_pulled("u", version, &snap, &SyncSnapshot::default(), 3)
                .unwrap()
        );
        assert_eq!(db.grades_all().unwrap()[0].task_id.as_deref(), Some("t1"));
    }

    #[test]
    fn a_handout_saves_its_tasks_note_and_class_together() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_class(&class("bio"), 1).unwrap();
        let mut changed = class("bio");
        changed
            .extra
            .insert("modality".into(), serde_json::json!("online"));
        let note = Note {
            id: "n1".into(),
            class_id: "bio".into(),
            task_id: None,
            date: "2026-10-15".into(),
            title: "Syllabus".into(),
            body: "Essay due Oct 20".into(),
            updated_at: 2,
            deleted_at: None,
        };
        db.apply_import(
            &ImportWrite {
                classes: &[changed],
                tasks: &[task("t1")],
                notes: std::slice::from_ref(&note),
                ..ImportWrite::default()
            },
            2,
        )
        .unwrap();
        assert_eq!(db.notes_all().unwrap(), vec![note]);
        assert_eq!(db.tasks().unwrap().len(), 1);
        assert_eq!(db.classes().unwrap()[0].extra["modality"], "online");
    }

    #[test]
    fn a_brightspace_import_saves_grades_with_their_tasks_or_nothing() {
        let mut db = Database::open_in_memory().unwrap();
        let grade = GradeItem {
            id: "g1".into(),
            class_id: "bio".into(),
            title: "Lab".into(),
            score: 9.0,
            max: 10.0,
            weight: 1.0,
            date: "2026-10-01".into(),
            kind: None,
            deleted_at: None,
            task_id: Some("t1".into()),
        };
        // A task the schema refuses fails the whole import: no grade lands.
        let mut bad = task("t1");
        bad.estimate_minutes = Some(5000);
        let failed = db.apply_import(
            &ImportWrite {
                classes: &[class("bio")],
                tasks: std::slice::from_ref(&bad),
                grades: std::slice::from_ref(&grade),
                ..ImportWrite::default()
            },
            1,
        );
        assert!(failed.is_err());
        assert!(db.grades_all().unwrap().is_empty());
        assert!(db.classes().unwrap().is_empty());
        db.apply_import(
            &ImportWrite {
                classes: &[class("bio")],
                tasks: &[task("t1")],
                grades: std::slice::from_ref(&grade),
                ..ImportWrite::default()
            },
            2,
        )
        .unwrap();
        assert_eq!(db.grades_all().unwrap(), vec![grade]);
        assert_eq!(db.tasks().unwrap().len(), 1);
    }

    #[test]
    fn clearing_empties_the_planner_but_keeps_preferences_and_the_pet() {
        let mut db = Database::open_in_memory().unwrap();
        db.upsert_class(&class("bio"), 1).unwrap();
        db.upsert_task(&task("t1"), 1).unwrap();
        db.save_kept("pet", &serde_json::json!({"best": 3}), 1).unwrap();
        db.save_kept("xp", &serde_json::json!({"total": 5}), 1).unwrap();
        let before = db.planner_version().unwrap();
        let p = Profile {
            username: "Sam".into(),
            ..Profile::default()
        };
        db.clear_planner(&p, &[("xp", serde_json::json!({"xp": 0}))], 2)
            .unwrap();
        assert!(db.classes().unwrap().is_empty() && db.tasks().unwrap().is_empty());
        let kept = db.kept().unwrap();
        assert!(kept.contains_key("pet"));
        assert_eq!(kept["xp"], serde_json::json!({"xp": 0}));
        assert_eq!(db.profile().unwrap().username, "Sam");
        assert_ne!(
            db.planner_version().unwrap(),
            before,
            "a pull in flight can't undo it"
        );
    }

    #[test]
    fn saving_a_kept_document_counts_as_a_planner_edit() {
        let mut db = Database::open_in_memory().unwrap();
        assert_eq!(db.kept_value("taskPlans").unwrap(), serde_json::Value::Null);
        let before = db.planner_version().unwrap();
        db.save_kept("plannedStudyBlocks", &serde_json::json!([{"id": "b1"}]), 1)
            .unwrap();
        assert_ne!(db.planner_version().unwrap(), before);
        // A pull computed before that edit must not be applied over it.
        assert!(
            !db.apply_pulled("u", before, &Snapshot::default(), &SyncSnapshot::default(), 2)
                .unwrap()
        );
        assert_eq!(db.kept().unwrap()["plannedStudyBlocks"][0]["id"], "b1");
    }
}
