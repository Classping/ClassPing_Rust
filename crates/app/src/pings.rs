//! Recent pings as rows: the subject tag, the line, unread, and the age.
//!
//! Web: `PingList` in `app/(app)/home/page.tsx`. The rules (which pings, the
//! read marker) are in `classping_domain::pings`; this module only turns
//! them into what the sheet shows, so it's tested without a window.

use chrono::NaiveDateTime;
use classping_domain::meetings::expand;
use classping_domain::pings::{LOOKBACK_HOURS, PING_LIMIT, Ping, is_unread, ping_age, recent_pings};
use classping_domain::term::is_within_term;
use classping_domain::{ClassItem, Profile, TaskItem};

#[derive(Debug, Clone, PartialEq)]
pub struct PingRow {
    pub id: String,
    /// "BIO 1", or "INBOX": the class's short code, five characters at most.
    pub tag: String,
    /// The class's colour index, or `None` for Inbox work.
    pub color: Option<usize>,
    pub title: String,
    pub detail: String,
    pub age: String,
    pub unread: bool,
    /// Where a click goes: the task, or (for a class that ended) the class
    /// to capture homework for.
    pub task_id: Option<String>,
    pub class_id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PingsView {
    pub rows: Vec<PingRow>,
    pub unread: usize,
    /// The bell's accessible name.
    pub bell_label: String,
}

/// The tag: the short code, else the name, else "Inbox"; first five
/// characters, in capitals (the web's `.slice(0, 5).toUpperCase()`).
fn tag_of(class: Option<&ClassItem>) -> String {
    let text = class
        .map(|c| {
            if c.short.is_empty() {
                c.name.as_str()
            } else {
                c.short.as_str()
            }
        })
        .filter(|t| !t.is_empty())
        .unwrap_or("Inbox");
    text.chars().take(5).collect::<String>().to_uppercase()
}

fn row(p: &Ping, classes: &[ClassItem], now: NaiveDateTime, read_at: Option<NaiveDateTime>) -> PingRow {
    let class = classes.iter().find(|c| c.id == p.class_id);
    PingRow {
        id: p.id.clone(),
        tag: tag_of(class),
        color: class.map(|c| c.color.index()),
        title: p.title.clone(),
        detail: p.detail.clone(),
        age: ping_age(p.at, now),
        unread: is_unread(p, read_at),
        task_id: p.task_id.clone(),
        class_id: p.class_id.clone(),
    }
}

/// Everything the bell and the pings sheet show. `read_at` is the effective
/// read marker already in local time (`None` = never read).
pub fn build(
    classes: &[ClassItem],
    tasks: &[TaskItem],
    profile: &Profile,
    now: NaiveDateTime,
    read_at: Option<NaiveDateTime>,
) -> PingsView {
    let active: Vec<&ClassItem> = classes.iter().filter(|c| c.is_active()).collect();
    let live: Vec<TaskItem> = tasks.iter().filter(|t| t.is_live()).cloned().collect();
    let pings = recent_pings(
        &expand(active.iter().copied()),
        &live,
        now,
        LOOKBACK_HOURS,
        PING_LIMIT,
        |d| is_within_term(profile.term_start, profile.term_end, d),
    );
    let rows: Vec<PingRow> = pings.iter().map(|p| row(p, classes, now, read_at)).collect();
    let unread = rows.iter().filter(|r| r.unread).count();
    PingsView {
        bell_label: if unread > 0 {
            format!("Recent pings, {unread} unread")
        } else {
            "Recent pings".into()
        },
        rows,
        unread,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use classping_domain::DayIndex;
    use classping_domain::deadline::{parse_date, parse_time};

    fn at(day: &str, time: &str) -> NaiveDateTime {
        parse_date(day).unwrap().and_time(parse_time(time).unwrap())
    }

    #[test]
    fn rows_carry_the_tag_age_and_unread_state() {
        let bio = ClassItem {
            short: "BIO 110".into(),
            days: vec![DayIndex::new(3).unwrap()],
            start: 9 * 60,
            end: 10 * 60,
            ..ClassItem::new("bio", "Cell Biology")
        };
        let essay = TaskItem {
            due: parse_date("2026-11-19"),
            due_time: parse_time("17:00"),
            ..TaskItem::new("e", "Essay")
        };
        let now = at("2026-11-19", "18:00");
        let v = build(
            std::slice::from_ref(&bio),
            std::slice::from_ref(&essay),
            &Profile::default(),
            now,
            None,
        );
        let lines: Vec<_> = v
            .rows
            .iter()
            .map(|r| (r.tag.as_str(), r.title.as_str(), r.age.as_str(), r.unread))
            .collect();
        assert_eq!(
            lines,
            vec![
                ("INBOX", "Essay", "1h", true),
                ("BIO 1", "Cell Biology ended", "8h", true),
            ]
        );
        assert_eq!(v.rows[0].task_id.as_deref(), Some("e"));
        assert_eq!(v.rows[1].color, Some(bio.color.index()));
        assert_eq!(v.bell_label, "Recent pings, 2 unread");

        let read = build(
            &[bio],
            &[essay],
            &Profile::default(),
            now,
            Some(at("2026-11-19", "12:00")),
        );
        assert_eq!(read.unread, 1, "only the overdue essay is newer than the marker");
    }

    #[test]
    fn archived_classes_and_deleted_tasks_ring_no_bells() {
        let old = ClassItem {
            archived: true,
            days: vec![DayIndex::new(3).unwrap()],
            ..ClassItem::new("old", "Old")
        };
        let gone = TaskItem {
            due: parse_date("2026-11-19"),
            deleted_at: Some(1),
            ..TaskItem::new("g", "Gone")
        };
        let v = build(
            &[old],
            &[gone],
            &Profile::default(),
            at("2026-11-20", "08:00"),
            None,
        );
        assert!(v.rows.is_empty());
        assert_eq!(v.bell_label, "Recent pings");
    }
}
