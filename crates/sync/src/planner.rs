//! The desktop's own planner types as sync rows, and back.
//!
//! Each type goes through the web's item shape (the backup converters in
//! `classping_domain::backup`), then the ported mapper in `map.rs`, so a
//! row written by the desktop is the row the web would write for the same
//! item. Task plans have no desktop type yet; they travel as the web's JSON
//! ([`WebItem`]), the way backups keep them.

use classping_domain::backup::{
    class_from_json, class_to_json, profile_to_json, task_from_json, task_to_json,
};
use classping_domain::notes::Note;
use classping_domain::study::{StudySession, normalize_study_sessions};
use classping_domain::{ClassItem, GradeItem, Profile, TaskItem};
use serde_json::{Value, json};

use crate::map::{self, Obj};
use crate::merge::Syncable;
use crate::row::Row;

fn obj(v: Value) -> Obj {
    match v {
        Value::Object(o) => o,
        _ => Obj::new(),
    }
}

impl Syncable for ClassItem {
    fn sync_id(&self) -> &str {
        &self.id
    }
    fn to_row(&self, user_id: &str) -> Row {
        map::class_to_row(&obj(class_to_json(self)), user_id)
    }
}

impl Syncable for TaskItem {
    fn sync_id(&self) -> &str {
        &self.id
    }
    fn to_row(&self, user_id: &str) -> Row {
        map::task_to_row(&obj(task_to_json(self)), user_id)
    }
}

impl Syncable for GradeItem {
    fn sync_id(&self) -> &str {
        &self.id
    }
    fn to_row(&self, user_id: &str) -> Row {
        map::grade_to_row(&obj(serde_json::to_value(self).unwrap_or_default()), user_id)
    }
}

impl Syncable for Note {
    fn sync_id(&self) -> &str {
        &self.id
    }
    fn to_row(&self, user_id: &str) -> Row {
        map::note_to_row(&obj(serde_json::to_value(self).unwrap_or_default()), user_id)
    }
}

impl Syncable for StudySession {
    fn sync_id(&self) -> &str {
        &self.id
    }
    fn to_row(&self, user_id: &str) -> Row {
        map::study_session_to_row(&obj(serde_json::to_value(self).unwrap_or_default()), user_id)
    }
}

/// A web item the desktop keeps as JSON (task plans), with its id.
#[derive(Debug, Clone, PartialEq)]
pub struct WebItem {
    pub id: String,
    pub data: Obj,
}

impl WebItem {
    /// `None` for an entry without a string id.
    pub fn from_value(v: &Value) -> Option<Self> {
        let data = v.as_object()?.clone();
        let id = data.get("id")?.as_str()?.to_owned();
        Some(Self { id, data })
    }
}

impl Syncable for WebItem {
    fn sync_id(&self) -> &str {
        &self.id
    }
    fn to_row(&self, user_id: &str) -> Row {
        map::task_plan_to_row(&self.data, user_id)
    }
}

/* ── server rows → desktop items ──────────────────────────────────────── */

/// A class row as the desktop's type. `Err` names a row the desktop can't
/// hold (bad meeting times), which the caller leaves on the server.
pub fn class_from_row(row: &Obj) -> Result<ClassItem, String> {
    class_from_json(&map::row_to_class(row))
}

pub fn task_from_row(row: &Obj) -> TaskItem {
    task_from_json(&map::row_to_task(row))
}

/// `None` for a row that isn't a usable grade.
pub fn grade_from_row(row: &Obj) -> Option<GradeItem> {
    classping_domain::gpa::normalize_grades(&json!([map::row_to_grade(row)])).pop()
}

pub fn note_from_row(row: &Obj) -> Option<Note> {
    serde_json::from_value(Value::Object(map::row_to_note(row))).ok()
}

pub fn study_session_from_row(row: &Obj) -> Option<StudySession> {
    normalize_study_sessions(&json!([map::row_to_study_session(row)])).pop()
}

pub fn task_plan_from_row(row: &Obj) -> Option<WebItem> {
    WebItem::from_value(&Value::Object(map::row_to_task_plan(row)))
}

/* ── the singletons ───────────────────────────────────────────────────── */

/// The profile's web shape: the portable keys backups carry, plus every
/// web key the desktop keeps in `extra` and the attention window.
fn profile_web(p: &Profile) -> Obj {
    let mut o = profile_to_json(p);
    for (k, v) in &p.extra {
        o.entry(k.clone()).or_insert_with(|| v.clone());
    }
    o.insert("attentionDays".into(), json!(p.attention_days));
    o
}

pub fn profile_row(p: &Profile, user_id: &str) -> Row {
    map::profile_to_row(&profile_web(p), user_id)
}

/// The game-state row from the kept progress documents (trophies, xp, pet,
/// boss), which the desktop carries without a screen.
pub fn game_state_row(kept: &std::collections::BTreeMap<String, Value>, user_id: &str) -> Row {
    let progress: Obj = ["trophies", "xp", "pet", "boss"]
        .iter()
        .filter_map(|k| kept.get(*k).map(|v| ((*k).to_owned(), v.clone())))
        .collect();
    map::game_state_to_row(&progress, user_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::hash_row;
    use classping_domain::deadline::{parse_date, parse_time};
    use classping_domain::{DayIndex, GradeKind, TaskKind};

    fn parsed(row: &Row) -> Obj {
        serde_json::from_str(&row.to_json()).unwrap()
    }

    /// A row the server echoes back must read as the same item, and hash
    /// the same, or every pull would look like an edit.
    fn same_hash<T: Syncable>(a: &T, b: &T) {
        assert_eq!(
            hash_row(&a.to_row("u").to_json()),
            hash_row(&b.to_row("u").to_json())
        );
    }

    #[test]
    fn a_class_survives_the_round_trip() {
        let mut c = ClassItem {
            short: "BIO 110".into(),
            days: vec![DayIndex::MONDAY, DayIndex::new(2).unwrap()],
            start: 540,
            end: 615,
            room: Some("Sci 204".into()),
            meeting_url: Some("https://zoom.us/j/1".into()),
            deleted_at: Some(1_763_553_600_000),
            ..ClassItem::new("c1", "Cell Biology")
        };
        c.extra.insert("instructor".into(), json!("Dr. Okafor"));
        c.extra.insert("alarm".into(), json!(false));
        let back = class_from_row(&parsed(&c.to_row("u"))).unwrap();
        assert_eq!(back, c);
        same_hash(&back, &c);
    }

    #[test]
    fn a_task_survives_the_round_trip() {
        let mut t = TaskItem {
            class_id: "c1".into(),
            due: parse_date("2026-11-20"),
            due_time: parse_time("23:30"),
            kind: TaskKind::Exam,
            estimate_minutes: Some(45),
            notes: Some("Bring goggles".into()),
            ..TaskItem::new("t1", "Lab")
        };
        t.extra.insert("reminder".into(), json!(true));
        t.extra.insert("repeat".into(), json!("weekly"));
        t.extra.insert("remindLeads".into(), json!([1440, 60]));
        let row = parsed(&t.to_row("u"));
        assert_eq!(row["user_id"], "u");
        assert_eq!(row["repeat_rule"], "weekly");
        let back = task_from_row(&row);
        assert_eq!(back, t);
        same_hash(&back, &t);
    }

    #[test]
    fn grades_notes_and_sessions_survive_the_round_trip() {
        let g = GradeItem {
            score: 17.5,
            max: 20.0,
            weight: 12.5,
            date: "2026-10-20".into(),
            kind: Some(GradeKind::Exam),
            ..GradeItem::new("g1", "c1", "Lab")
        };
        let back = grade_from_row(&parsed(&g.to_row("u"))).unwrap();
        assert_eq!(back, g);
        same_hash(&back, &g);

        let n = Note {
            id: "n1".into(),
            class_id: "c1".into(),
            task_id: Some("t1".into()),
            date: "2026-11-19".into(),
            title: "Lecture 4".into(),
            body: "**Ionic**".into(),
            updated_at: 5,
            deleted_at: None,
        };
        let mut row = parsed(&n.to_row("u"));
        assert!(!row.contains_key("updated_at"), "the server owns updated_at");
        row.insert("updated_at".into(), json!("1970-01-01T00:00:00.005+00:00"));
        assert_eq!(note_from_row(&row).unwrap(), n);

        let s = normalize_study_sessions(&json!([
            {"id": "s1", "taskId": "t1", "classId": null, "minutes": 25, "completedAt": 1_763_553_600_000_i64, "mode": "pomodoro"}
        ]))
        .pop()
        .unwrap();
        let back = study_session_from_row(&parsed(&s.to_row("u"))).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn task_plans_travel_as_web_json() {
        let plan =
            WebItem::from_value(&json!({"id": "p1", "taskId": "t1", "date": "2026-11-20", "priority": 2}))
                .unwrap();
        let row = parsed(&plan.to_row("u"));
        assert_eq!(row["task_id"], "t1");
        let back = task_plan_from_row(&row).unwrap();
        assert_eq!(back.data["priority"], 2);
        assert!(WebItem::from_value(&json!({"taskId": "t1"})).is_none());
    }

    #[test]
    fn the_profile_row_carries_extra_keys_and_the_attention_window() {
        let mut p = Profile {
            username: "kelvin".into(),
            attention_days: 4,
            term_start: parse_date("2026-09-01"),
            ..Profile::default()
        };
        p.extra.insert("pingsReadAt".into(), json!(1_763_553_600_000_i64));
        p.extra.insert("quotes".into(), json!(["Keep going"]));
        let row = parsed(&profile_row(&p, "u"));
        assert_eq!(row["attention_days"], 4);
        assert_eq!(row["term_start"], "2026-09-01");
        assert_eq!(row["pings_read_at"], "2025-11-19T12:00:00.000Z");
        assert_eq!(row["quotes"], json!(["Keep going"]));
        assert_eq!(row["accent"], "babypink");

        let kept = std::collections::BTreeMap::from([("xp".to_string(), json!({"total": 5}))]);
        assert_eq!(
            parsed(&game_state_row(&kept, "u"))["data"],
            json!({"xp": {"total": 5}})
        );
    }
}
