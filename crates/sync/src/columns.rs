//! The columns this client owns, per Supabase table. Port of the web's
//! `lib/supabase/columns.ts`.
//!
//! PostgREST upserts one `INSERT … ON CONFLICT DO UPDATE` naming the union of
//! the keys in the batch. A column no row names is left alone on the server
//! (good: an old client can't wipe a field a newer one set); a column only
//! *some* rows name is written as NULL for the rest (data loss). So every
//! batch is projected onto one explicit list ([`scope_rows`]): every row has
//! the same keys, only columns this client owns, and a declared column a row
//! lacks is dropped from the whole batch rather than sent as null.

use std::collections::BTreeSet;

use crate::row::Row;

/// Client-owned columns, in mapper order. `rev` and `updated_at` are absent:
/// the database owns them (the `touch_row` trigger), and a value the server
/// rewrites on every write could never match the sync snapshot.
pub const CLASSES: &[&str] = &[
    "id",
    "user_id",
    "name",
    "short",
    "color",
    "days",
    "additional_meetings",
    "start_min",
    "end_min",
    "remind_before",
    "alarm",
    "extra_reminders",
    "credits",
    "room",
    "instructor",
    "notes",
    "term",
    "archived",
    "goal",
    "source_feed",
    "source_uid",
    "source_hash",
    "meeting_url",
    "async_online",
    "checkin_every_days",
    "checkin_time",
    "checkin_anchor",
    "modality",
    "deleted_at",
];

pub const TASKS: &[&str] = &[
    "id",
    "user_id",
    "class_id",
    "title",
    "due",
    "due_time",
    "reminder",
    "done",
    "kind",
    "notes",
    "subtasks",
    "estimate_minutes",
    "remind_leads",
    "snoozed_until",
    "repeat_rule",
    "repeat_until",
    "recurrence_parent_id",
    "source_feed",
    "source_uid",
    "source_hash",
    "deleted_at",
];

pub const GRADES: &[&str] = &[
    "id",
    "user_id",
    "class_id",
    "title",
    "score",
    "max",
    "weight",
    "date",
    "kind",
    "deleted_at",
];

pub const NOTES: &[&str] = &[
    "id",
    "user_id",
    "class_id",
    "date",
    "title",
    "body",
    "task_id",
    "deleted_at",
];

pub const TASK_PLANS: &[&str] = &["id", "user_id", "task_id", "date", "priority"];

pub const STUDY_SESSIONS: &[&str] = &[
    "id",
    "user_id",
    "task_id",
    "class_id",
    "minutes",
    "completed_at",
    "mode",
];

pub const PROFILES: &[&str] = &[
    "user_id",
    "username",
    "avatar_url",
    "theme",
    "accent",
    "style",
    "post_class_nudge",
    "quiet_start",
    "quiet_end",
    "finals_date",
    "grade_scale",
    "term_start",
    "term_end",
    "term_name",
    "term_setup_prompted",
    "import_feeds",
    "custom_scale",
    "quotes",
    "attention_days",
    "pings_read_at",
];

pub const GAME_STATE: &[&str] = &["user_id", "data"];

/// The device-timezone write: two columns, every other one untouched.
pub const TZ: &[&str] = &["user_id", "tz"];

/// A table's declared columns, or `None` for a table this client doesn't own.
pub fn table_columns(table: &str) -> Option<&'static [&'static str]> {
    Some(match table {
        "classes" => CLASSES,
        "tasks" => TASKS,
        "grades" => GRADES,
        "notes" => NOTES,
        "task_plans" => TASK_PLANS,
        "study_sessions" => STUDY_SESSIONS,
        "profiles" => PROFILES,
        "game_state" => GAME_STATE,
        _ => return None,
    })
}

/// Optional columns added after devices already held snapshots, **oldest
/// first**: the merge's `additive` list (see `merge::matches_base`). A new
/// optional column must be declared above, emitted as null when unset, and
/// appended here.
pub fn additive_columns(table: &str) -> &'static [&'static str] {
    match table {
        "classes" => &[
            "meeting_url",
            "async_online",
            "checkin_every_days",
            "checkin_time",
            "checkin_anchor",
            "modality",
        ],
        "tasks" => &["estimate_minutes"],
        "profiles" => &["pings_read_at"],
        _ => &[],
    }
}

/// Columns without which a write is meaningless: no `id` can't match on
/// conflict, and no `user_id` would be refused by RLS anyway.
fn required(table: &str) -> &'static [&'static str] {
    match table {
        "profiles" | "game_state" => &["user_id"],
        _ => &["id", "user_id"],
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ColumnError {
    #[error("{0} is not a table this client writes")]
    UnknownTable(String),
    #[error("{table}: a row is missing {column}, which is not safe to omit")]
    MissingRequired { table: String, column: String },
}

/// Project a batch onto the columns this client owns (`scopeRows`). Every
/// returned row carries exactly the same keys, in declared order.
pub fn scope_rows(table: &str, rows: &[Row]) -> Result<Vec<Row>, ColumnError> {
    let declared = table_columns(table).ok_or_else(|| ColumnError::UnknownTable(table.into()))?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    for col in required(table) {
        if rows
            .iter()
            .any(|r| r.get(col).is_none_or(serde_json::Value::is_null))
        {
            return Err(ColumnError::MissingRequired {
                table: table.into(),
                column: (*col).into(),
            });
        }
    }
    let effective: Vec<&str> = declared
        .iter()
        .copied()
        .filter(|c| rows.iter().all(|r| r.get(c).is_some()))
        .collect();
    Ok(rows
        .iter()
        .map(|r| {
            Row(effective
                .iter()
                .filter_map(|c| r.get(c).map(|v| ((*c).to_owned(), v.clone())))
                .collect())
        })
        .collect())
}

/// The union of a batch's column names, the `?columns=` PostgREST needs.
pub fn column_list(rows: &[Row]) -> String {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for (k, _) in rows.iter().flat_map(|r| r.0.iter()) {
        if seen.insert(k.as_str()) {
            out.push(k.as_str());
        }
    }
    out.join(",")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn scopes_a_batch_to_one_key_set_in_declared_order() {
        let a = Row::new()
            .col("user_id", "u")
            .col("id", "1")
            .col("title", "A")
            .col("rev", 7);
        let b = Row::new()
            .col("id", "2")
            .col("user_id", "u")
            .col("title", "B")
            .col("kind", "exam");
        let out = scope_rows("tasks", &[a, b]).unwrap();
        // `kind` is missing from one row, so it's left alone on the server
        // for both; `rev` isn't ours, so it's never sent.
        for r in &out {
            let keys: Vec<_> = r.0.iter().map(|(k, _)| k.as_str()).collect();
            assert_eq!(keys, ["id", "user_id", "title"]);
        }
        assert_eq!(column_list(&out), "id,user_id,title");
    }

    #[test]
    fn refuses_a_row_without_its_id_or_owner() {
        let no_owner = Row::new().col("id", "1").col("user_id", json!(null));
        assert_eq!(
            scope_rows("tasks", &[no_owner]),
            Err(ColumnError::MissingRequired {
                table: "tasks".into(),
                column: "user_id".into()
            })
        );
        let profile = Row::new().col("user_id", "u").col("username", "k");
        assert_eq!(scope_rows("profiles", &[profile]).unwrap().len(), 1);
        assert!(scope_rows("users", &[]).is_err());
        assert!(scope_rows("tasks", &[]).unwrap().is_empty());
    }

    #[test]
    fn additive_columns_are_declared_and_in_order() {
        for table in ["classes", "tasks", "profiles"] {
            let declared = table_columns(table).unwrap();
            let positions: Vec<_> = additive_columns(table)
                .iter()
                .map(|c| declared.iter().position(|d| d == c).expect("declared"))
                .collect();
            assert!(positions.windows(2).all(|w| w[0] < w[1]), "{table}");
        }
    }
}
