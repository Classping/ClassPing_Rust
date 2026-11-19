//! The planner on this device: a single SQLite file.
//!
//! A write that returns `Ok` has been committed to disk, which is the only
//! thing that lets the UI say "Saved on this device" (RustPrep, Local data).
//! "Synced" is a different promise and belongs to the sync crate.
//!
//! Migrations are plain SQL files in `migrations/`, applied in order and
//! tracked with SQLite's built-in `user_version`, so there is no extra table to
//! keep in step. A migration runs inside a transaction: an interrupted upgrade
//! leaves the old schema, never half of the new one.

use std::path::Path;

use chrono::NaiveTime;
use classping_domain::deadline::{parse_date, parse_time};
use classping_domain::{ClassItem, ClassMeeting, DayIndex, Profile, SubjectColor, TaskItem, TaskKind};
use rusqlite::{Connection, OptionalExtension, Row, params};

#[derive(Debug, thiserror::Error)]
pub enum StorageError {
    #[error("database error: {0}")]
    Sql(#[from] rusqlite::Error),
    #[error("stored JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("database schema v{found} is newer than this app understands (v{supported}); update ClassPing")]
    FutureSchema { found: i64, supported: i64 },
}

pub type Result<T> = std::result::Result<T, StorageError>;

/// Every migration, in order. Index + 1 is the schema version it produces.
const MIGRATIONS: &[&str] = &[include_str!("../migrations/0001_planner.sql")];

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
            tx.pragma_update(None, "user_version", i as i64 + 1)?;
            tx.commit()?;
        }
        Ok(())
    }

    // ── classes ────────────────────────────────────────────────────────────

    pub fn classes(&self) -> Result<Vec<ClassItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, name, short, color, days, additional_meetings, start_min, end_min,
                    remind_before, room, archived, meeting_url, async_online, deleted_at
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
            "SELECT id, class_id, title, due, due_time, done, kind, estimate_minutes, deleted_at
             FROM tasks",
        )?;
        let rows = stmt.query_map([], task_from_row)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn upsert_task(&self, t: &TaskItem, now_ms: i64) -> Result<()> {
        write_task(&self.conn, t, now_ms)
    }

    /// Tick a task done (or undo it). `false` when no such task exists.
    pub fn set_task_done(&self, id: &str, done: bool, now_ms: i64) -> Result<bool> {
        let changed = self.conn.execute(
            "UPDATE tasks SET done = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, done, now_ms],
        )?;
        Ok(changed == 1)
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
        self.conn.execute(
            "INSERT INTO profile (id, data, updated_at) VALUES (1, ?1, ?2)
             ON CONFLICT (id) DO UPDATE SET data = excluded.data, updated_at = excluded.updated_at",
            params![serde_json::to_string(p)?, now_ms],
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
}

// The SQL for each write lives once, in free functions over any connection.

fn write_class(conn: &Connection, c: &ClassItem, now_ms: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO classes (id, name, short, color, days, additional_meetings, start_min,
             end_min, remind_before, room, archived, meeting_url, async_online, deleted_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT (id) DO UPDATE SET
             name = excluded.name, short = excluded.short, color = excluded.color,
             days = excluded.days, additional_meetings = excluded.additional_meetings,
             start_min = excluded.start_min, end_min = excluded.end_min,
             remind_before = excluded.remind_before, room = excluded.room,
             archived = excluded.archived, meeting_url = excluded.meeting_url,
             async_online = excluded.async_online, deleted_at = excluded.deleted_at,
             updated_at = excluded.updated_at",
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
        ],
    )?;
    Ok(())
}

fn write_task(conn: &Connection, t: &TaskItem, now_ms: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO tasks (id, class_id, title, due, due_time, done, kind,
             estimate_minutes, deleted_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (id) DO UPDATE SET
             class_id = excluded.class_id, title = excluded.title, due = excluded.due,
             due_time = excluded.due_time, done = excluded.done, kind = excluded.kind,
             estimate_minutes = excluded.estimate_minutes, deleted_at = excluded.deleted_at,
             updated_at = excluded.updated_at",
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
        })
    };
    Ok(build())
}

fn task_from_row(r: &Row<'_>) -> rusqlite::Result<TaskItem> {
    let due: Option<String> = r.get(3)?;
    let due_time: Option<String> = r.get(4)?;
    let kind: String = r.get(6)?;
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
    })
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
            }],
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
}
