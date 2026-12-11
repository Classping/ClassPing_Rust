//! Work days: an assignment deliberately placed on a day.
//!
//! Port of the web's `lib/planning.ts` (tests from `lib/planning.test.ts`) and
//! `planTask` / `removeTaskPlan` in `lib/store.tsx`, which iOS
//! `Store+Planning.swift` follows. Planning never touches the deadline: this
//! is when you'll work on it, not by when it's due.

use std::collections::BTreeSet;

use chrono::NaiveDate;
use serde_json::{Value, json};

use crate::deadline::parse_date;
use crate::typed::day_text;

/// One task's work day (a `task_plans` row). `priority` is 1–3 when another
/// client made it one of that day's top three; the desktop only carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskPlan {
    pub id: String,
    pub task_id: String,
    pub date: NaiveDate,
    pub priority: Option<u8>,
    pub updated_at: i64,
}

pub const MAX_DAILY_PRIORITIES: usize = 3;

/// Anything stored or synced, as usable plans: one per task, real days only.
///
/// Two offline devices can both choose a third priority before either sees
/// the other. Keep the earliest three in the asked-for order and leave the
/// overflow planned, not lost.
pub fn normalize_task_plans(raw: &Value) -> Vec<TaskPlan> {
    let mut seen = BTreeSet::new();
    let mut out: Vec<TaskPlan> = Vec::new();
    for v in raw.as_array().into_iter().flatten() {
        let text = |k: &str| v.get(k).and_then(Value::as_str);
        let (Some(id), Some(task_id), Some(date)) =
            (text("id"), text("taskId"), text("date").and_then(parse_date))
        else {
            continue;
        };
        if !seen.insert(task_id.to_owned()) {
            continue;
        }
        out.push(TaskPlan {
            id: id.into(),
            task_id: task_id.into(),
            date,
            priority: v
                .get("priority")
                .and_then(Value::as_u64)
                .filter(|p| (1..=3).contains(p))
                .map(|p| p as u8),
            updated_at: v.get("updatedAt").and_then(Value::as_i64).unwrap_or(0),
        });
    }
    let days: BTreeSet<NaiveDate> = out
        .iter()
        .filter(|p| p.priority.is_some())
        .map(|p| p.date)
        .collect();
    for day in days {
        let mut at: Vec<usize> = (0..out.len())
            .filter(|i| out[*i].date == day && out[*i].priority.is_some())
            .collect();
        at.sort_by(|a, b| {
            (out[*a].priority, out[*a].updated_at, &out[*a].id).cmp(&(
                out[*b].priority,
                out[*b].updated_at,
                &out[*b].id,
            ))
        });
        for (rank, i) in at.into_iter().enumerate() {
            out[i].priority = (rank < MAX_DAILY_PRIORITIES).then_some(rank as u8 + 1);
        }
    }
    out
}

/// The day a task is planned for. A task has at most one.
pub fn plan_for<'a>(plans: &'a [TaskPlan], task_id: &str) -> Option<&'a TaskPlan> {
    plans.iter().find(|p| p.task_id == task_id)
}

/// Plans one day's work in its order: top three first, then oldest first.
pub fn plans_for_date(plans: &[TaskPlan], date: NaiveDate) -> Vec<&TaskPlan> {
    let mut out: Vec<&TaskPlan> = plans.iter().filter(|p| p.date == date).collect();
    out.sort_by_key(|p| (p.priority.unwrap_or(99), p.updated_at));
    out
}

/// Put a task on `date`, or move its plan there; moving clears any priority.
/// Returns the plan list to save, in the web's JSON so the rows of plans this
/// call doesn't touch stay exactly as they were.
pub fn plan_task(raw: &Value, task_id: &str, date: NaiveDate, new_id: String, now_ms: i64) -> Value {
    let mut list = raw.as_array().cloned().unwrap_or_default();
    let found = list
        .iter_mut()
        .find(|v| v.get("taskId").and_then(Value::as_str) == Some(task_id));
    match found.and_then(Value::as_object_mut) {
        Some(plan) => {
            plan.insert("date".into(), json!(day_text(date)));
            plan.insert("priority".into(), Value::Null);
            plan.insert("updatedAt".into(), json!(now_ms));
        }
        None => list.push(json!({
            "id": new_id,
            "taskId": task_id,
            "date": day_text(date),
            "priority": null,
            "updatedAt": now_ms,
        })),
    }
    Value::Array(list)
}

/// Take a task off its work day.
pub fn remove_task_plan(raw: &Value, task_id: &str) -> Value {
    Value::Array(
        raw.as_array()
            .into_iter()
            .flatten()
            .filter(|v| v.get("taskId").and_then(Value::as_str) != Some(task_id))
            .cloned()
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw() -> Value {
        json!([
            {"id": "a", "taskId": "t1", "date": "2026-09-08", "priority": null, "updatedAt": 1},
            {"id": "b", "taskId": "t2", "date": "2026-09-08", "priority": 2, "updatedAt": 2},
            {"id": "c", "taskId": "t3", "date": "2026-09-08", "priority": 1, "updatedAt": 3},
            {"id": "d", "taskId": "t4", "date": "2026-09-09", "priority": 1, "updatedAt": 4},
        ])
    }

    fn day(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    #[test]
    fn priorities_come_first_in_their_chosen_order() {
        let plans = normalize_task_plans(&raw());
        let ids: Vec<&str> = plans_for_date(&plans, day("2026-09-08"))
            .iter()
            .map(|p| p.task_id.as_str())
            .collect();
        assert_eq!(ids, ["t3", "t2", "t1"]);
    }

    #[test]
    fn malformed_and_repeated_plans_are_dropped() {
        let plans = normalize_task_plans(&json!([
            {"id": "a", "taskId": "t1", "date": "2026-09-08"},
            {"id": "duplicate", "taskId": "t1", "date": "2026-09-08"},
            {"id": "bad", "taskId": "x", "date": "tomorrow"},
        ]));
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].id, "a");
    }

    #[test]
    fn conflicting_offline_priorities_are_repaired_without_losing_work() {
        let mut list = raw().as_array().cloned().unwrap();
        list.push(json!({"id": "e", "taskId": "t5", "date": "2026-09-08", "priority": 3, "updatedAt": 5}));
        list.push(json!({"id": "f", "taskId": "t6", "date": "2026-09-08", "priority": 3, "updatedAt": 6}));
        let plans = normalize_task_plans(&Value::Array(list));
        let top: Vec<&str> = plans_for_date(&plans, day("2026-09-08"))
            .iter()
            .filter(|p| p.priority.is_some())
            .map(|p| p.task_id.as_str())
            .collect();
        assert_eq!(top, ["t3", "t2", "t5"]);
        assert_eq!(plan_for(&plans, "t6").unwrap().priority, None);
    }

    #[test]
    fn a_task_has_one_plan_and_moving_it_clears_the_priority() {
        let added = plan_task(&raw(), "t9", day("2026-09-10"), "new".into(), 50);
        assert_eq!(added.as_array().unwrap().len(), 5);
        let moved = plan_task(&added, "t3", day("2026-09-11"), "unused".into(), 60);
        assert_eq!(moved.as_array().unwrap().len(), 5, "moved, not added");
        let plans = normalize_task_plans(&moved);
        let p = plan_for(&plans, "t3").unwrap();
        assert_eq!(
            (p.id.as_str(), p.date, p.priority, p.updated_at),
            ("c", day("2026-09-11"), None, 60)
        );
        // Untouched plans are kept byte for byte.
        assert_eq!(moved[1], raw()[1]);
        let gone = remove_task_plan(&moved, "t3");
        assert_eq!(gone.as_array().unwrap().len(), 4);
        assert!(plan_for(&normalize_task_plans(&gone), "t3").is_none());
        assert_eq!(remove_task_plan(&Value::Null, "t1"), json!([]));
    }
}
