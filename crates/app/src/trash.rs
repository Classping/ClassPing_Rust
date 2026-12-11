//! Recently Deleted, as rows the screen draws.
//!
//! Which items are in it, and for how long, comes from
//! `classping_domain::recovery`; this only phrases each row.

use classping_domain::recovery::{EntityKind, TrashEntry, build_trash, days_until_purge};
use classping_domain::{ClassItem, GradeItem, TaskItem};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// "class:bio" or "task:t1", what Restore and Delete now send back.
    pub key: String,
    pub title: String,
    /// "Task · Biology · 29 days left".
    pub detail: String,
    /// A task that went with its class can only come back with it.
    pub can_restore: bool,
}

pub fn key(kind: EntityKind, id: &str) -> String {
    match kind {
        EntityKind::Class => format!("class:{id}"),
        EntityKind::Task => format!("task:{id}"),
        EntityKind::Note => format!("note:{id}"),
        EntityKind::Grade => format!("grade:{id}"),
    }
}

/// The other way: "task:t1" to (Task, "t1").
pub fn parse_key(key: &str) -> Option<(EntityKind, &str)> {
    match key.split_once(':')? {
        ("class", id) => Some((EntityKind::Class, id)),
        ("task", id) => Some((EntityKind::Task, id)),
        ("note", id) => Some((EntityKind::Note, id)),
        ("grade", id) => Some((EntityKind::Grade, id)),
        _ => None,
    }
}

fn days_left(days: i64) -> String {
    match days {
        0 => "deleted for good today".into(),
        1 => "1 day left".into(),
        n => format!("{n} days left"),
    }
}

pub fn rows(classes: &[ClassItem], tasks: &[TaskItem], grades: &[GradeItem], now_ms: i64) -> Vec<Row> {
    build_trash(classes, tasks, grades)
        .into_iter()
        .map(|e: TrashEntry| {
            let kind = match e.kind {
                EntityKind::Class => "Class",
                EntityKind::Task => "Task",
                EntityKind::Note => "Note",
                EntityKind::Grade => "Grade",
            };
            let mut bits = vec![kind.to_string()];
            bits.extend(e.detail.clone());
            // A child of a deleted class has no time of its own: the row says
            // under it that it comes back with its class.
            if !e.via_class {
                bits.push(days_left(days_until_purge(e.deleted_at, now_ms)));
            }
            Row {
                key: key(e.kind, &e.id),
                title: e.title,
                detail: bits.join(" · "),
                can_restore: !e.via_class,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;

    #[test]
    fn rows_say_how_long_is_left_and_who_restores_children() {
        let mut bio = ClassItem::new("bio", "Biology");
        bio.deleted_at = Some(10 * DAY);
        let mut child = TaskItem::new("t1", "Lab report");
        child.class_id = "bio".into();
        child.deleted_at = Some(10 * DAY);
        let mut alone = TaskItem::new("t2", "Essay");
        alone.deleted_at = Some(11 * DAY);
        let rows = rows(&[bio], &[child, alone], &[], 12 * DAY);
        assert_eq!(rows[0].key, "task:t2");
        assert_eq!(rows[0].detail, "Task · 29 days left");
        assert_eq!(rows[1].detail, "Class · 28 days left");
        assert_eq!(rows[2].detail, "Task · Biology");
        assert!(!rows[2].can_restore);
    }

    #[test]
    fn keys_round_trip() {
        assert_eq!(
            parse_key(&key(EntityKind::Task, "a:b")),
            Some((EntityKind::Task, "a:b"))
        );
        assert_eq!(
            parse_key(&key(EntityKind::Grade, "g1")),
            Some((EntityKind::Grade, "g1"))
        );
        assert_eq!(parse_key("plan:1"), None);
        assert_eq!(days_left(1), "1 day left");
        assert_eq!(days_left(0), "deleted for good today");
    }
}
