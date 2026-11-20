//! Safe refresh planning for saved calendar feeds.
//!
//! Web contract: `lib/ics-reconcile.ts` and its tests. A feed owns only its
//! schedule fields. Colours, completion, filing, notes, reminders, and every
//! other student edit remain local unless the student explicitly accepts a
//! reported conflict.

use std::collections::{BTreeMap, BTreeSet};

use classping_domain::imports::{ImportResult, extra_string};
use classping_domain::{ClassItem, TaskItem};

use crate::hash::hash_row;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FeedAction {
    Add,
    Adopt,
    Update,
    Conflict,
    Unchanged,
    Withdrawn,
    Missing,
}

impl FeedAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Adopt => "adopt",
            Self::Update => "update",
            Self::Conflict => "conflict",
            Self::Unchanged => "unchanged",
            Self::Withdrawn => "withdrawn",
            Self::Missing => "missing",
        }
    }

    pub fn checked(self) -> bool {
        matches!(self, Self::Add | Self::Adopt | Self::Update)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldChange {
    pub field: &'static str,
    pub label: &'static str,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FeedEntry<T> {
    pub action: FeedAction,
    pub uid: String,
    pub title: String,
    pub local_id: Option<String>,
    pub incoming: Option<T>,
    pub changes: Vec<FieldChange>,
    pub checked: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FeedPlan {
    pub feed_id: String,
    pub classes: Vec<FeedEntry<ClassItem>>,
    pub tasks: Vec<FeedEntry<TaskItem>>,
    pub totals: BTreeMap<FeedAction, usize>,
}

pub fn entry_key<T>(entry: &FeedEntry<T>) -> String {
    format!(
        "{}:{}:{}:{}",
        entry.action.as_str(),
        entry.uid,
        entry.local_id.as_deref().unwrap_or_default(),
        entry.title
    )
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".into())
}

fn class_owned_json(class: &ClassItem) -> String {
    let days: Vec<u8> = class.days.iter().map(|day| day.get()).collect();
    let mut fields = vec![
        format!("\"name\":{}", json_string(&class.name)),
        format!(
            "\"days\":{}",
            serde_json::to_string(&days).unwrap_or_else(|_| "[]".into())
        ),
        format!("\"start\":{}", class.start),
        format!("\"end\":{}", class.end),
    ];
    if let Some(room) = class.room.as_deref().filter(|room| !room.is_empty()) {
        fields.push(format!("\"room\":{}", json_string(room)));
    }
    if !class.additional_meetings.is_empty() {
        fields.push(format!(
            "\"additionalMeetings\":{}",
            serde_json::to_string(&class.additional_meetings).unwrap_or_else(|_| "[]".into())
        ));
    }
    format!("{{{}}}", fields.join(","))
}

fn task_owned_json(task: &TaskItem) -> String {
    let due = task.due.map(|date| json_string(&date.to_string()));
    let time = task
        .due_time
        .map(|time| json_string(&time.format("%H:%M").to_string()));
    format!(
        "{{\"title\":{},\"due\":{},\"dueTime\":{},\"kind\":{}}}",
        json_string(&task.title),
        due.as_deref().unwrap_or("null"),
        time.as_deref().unwrap_or("null"),
        json_string(task.kind.as_str())
    )
}

pub fn class_fingerprint(class: &ClassItem) -> String {
    hash_row(&class_owned_json(class))
}

pub fn task_fingerprint(task: &TaskItem) -> String {
    hash_row(&task_owned_json(task))
}

fn source<'a>(extra: &'a BTreeMap<String, serde_json::Value>, key: &str) -> Option<&'a str> {
    extra_string(extra, key)
}

fn fmt_days(class: &ClassItem) -> String {
    if class.days.is_empty() {
        "-".into()
    } else {
        class
            .days
            .iter()
            .map(|day| day.short_name())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn fmt_mins(mins: u16) -> String {
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

fn class_changes(before: &ClassItem, after: &ClassItem) -> Vec<FieldChange> {
    let mut changes = Vec::new();
    if before.name != after.name {
        changes.push(FieldChange {
            field: "name",
            label: "Name",
            from: before.name.clone(),
            to: after.name.clone(),
        });
    }
    let a = fmt_days(before);
    let b = fmt_days(after);
    if a != b {
        changes.push(FieldChange {
            field: "days",
            label: "Days",
            from: a,
            to: b,
        });
    }
    if before.start != after.start || before.end != after.end {
        changes.push(FieldChange {
            field: "time",
            label: "Time",
            from: format!("{}–{}", fmt_mins(before.start), fmt_mins(before.end)),
            to: format!("{}–{}", fmt_mins(after.start), fmt_mins(after.end)),
        });
    }
    if before.room.as_deref().unwrap_or_default() != after.room.as_deref().unwrap_or_default() {
        changes.push(FieldChange {
            field: "room",
            label: "Room",
            from: before.room.clone().unwrap_or_else(|| "-".into()),
            to: after.room.clone().unwrap_or_else(|| "-".into()),
        });
    }
    changes
}

fn due_label(task: &TaskItem) -> String {
    task.due.map_or_else(
        || "No deadline".into(),
        |date| {
            task.due_time.map_or_else(
                || date.to_string(),
                |time| format!("{} {}", date, time.format("%H:%M")),
            )
        },
    )
}

fn task_changes(before: &TaskItem, after: &TaskItem) -> Vec<FieldChange> {
    let mut changes = Vec::new();
    if before.title != after.title {
        changes.push(FieldChange {
            field: "title",
            label: "Title",
            from: before.title.clone(),
            to: after.title.clone(),
        });
    }
    let (from, to) = (due_label(before), due_label(after));
    if from != to {
        changes.push(FieldChange {
            field: "due",
            label: "Due",
            from,
            to,
        });
    }
    if before.kind != after.kind {
        changes.push(FieldChange {
            field: "kind",
            label: "Type",
            from: before.kind.as_str().into(),
            to: after.kind.as_str().into(),
        });
    }
    changes
}

trait FeedItem: Clone {
    fn id(&self) -> &str;
    fn title(&self) -> &str;
    fn extra(&self) -> &BTreeMap<String, serde_json::Value>;
    fn deleted(&self) -> bool;
    fn fingerprint(&self) -> String;
    fn identity(&self) -> String;
    fn changes(before: &Self, after: &Self) -> Vec<FieldChange>;
}

impl FeedItem for ClassItem {
    fn id(&self) -> &str {
        &self.id
    }
    fn title(&self) -> &str {
        &self.name
    }
    fn extra(&self) -> &BTreeMap<String, serde_json::Value> {
        &self.extra
    }
    fn deleted(&self) -> bool {
        self.deleted_at.is_some()
    }
    fn fingerprint(&self) -> String {
        class_fingerprint(self)
    }
    fn identity(&self) -> String {
        let mut days = self
            .days
            .iter()
            .map(|day| day.get().to_string())
            .collect::<Vec<_>>();
        days.sort();
        format!(
            "{}|{}|{}",
            self.name.trim().to_lowercase(),
            days.join(","),
            self.start
        )
    }
    fn changes(before: &Self, after: &Self) -> Vec<FieldChange> {
        class_changes(before, after)
    }
}

impl FeedItem for TaskItem {
    fn id(&self) -> &str {
        &self.id
    }
    fn title(&self) -> &str {
        &self.title
    }
    fn extra(&self) -> &BTreeMap<String, serde_json::Value> {
        &self.extra
    }
    fn deleted(&self) -> bool {
        self.deleted_at.is_some()
    }
    fn fingerprint(&self) -> String {
        task_fingerprint(self)
    }
    fn identity(&self) -> String {
        format!(
            "{}|{}",
            self.title.trim().to_lowercase(),
            self.due.map(|date| date.to_string()).unwrap_or_default()
        )
    }
    fn changes(before: &Self, after: &Self) -> Vec<FieldChange> {
        task_changes(before, after)
    }
}

fn reconcile_kind<T: FeedItem>(
    feed_id: &str,
    cancelled: &BTreeSet<String>,
    incoming: &[T],
    local: &[T],
) -> Vec<FeedEntry<T>> {
    let from_feed: Vec<&T> = local
        .iter()
        .filter(|row| source(row.extra(), "sourceFeed") == Some(feed_id))
        .collect();
    let by_uid = from_feed
        .iter()
        .filter_map(|row| source(row.extra(), "sourceUid").map(|uid| (uid.to_owned(), *row)))
        .collect::<BTreeMap<_, _>>();
    let mut adoptable = BTreeMap::new();
    for row in local {
        let feed = source(row.extra(), "sourceFeed");
        if source(row.extra(), "sourceUid").is_some() && feed == Some(feed_id) {
            continue;
        }
        if feed.is_some_and(|feed| feed != feed_id) {
            continue;
        }
        adoptable.entry(row.identity()).or_insert(row);
    }
    let mut out = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut seen_uids = BTreeSet::new();
    for item in incoming {
        let uid = source(item.extra(), "sourceUid").unwrap_or_default();
        if !uid.is_empty() {
            seen_uids.insert(uid.to_owned());
        }
        let matched = (!uid.is_empty()).then(|| by_uid.get(uid).copied()).flatten();
        let adopted = matched.or_else(|| adoptable.get(&item.identity()).copied());
        let Some(local) = adopted else {
            out.push(FeedEntry {
                action: FeedAction::Add,
                uid: uid.into(),
                title: item.title().into(),
                local_id: None,
                incoming: Some(item.clone()),
                changes: Vec::new(),
                checked: true,
            });
            continue;
        };
        seen_ids.insert(local.id().to_owned());
        if local.deleted() {
            out.push(FeedEntry {
                action: FeedAction::Unchanged,
                uid: uid.into(),
                title: item.title().into(),
                local_id: Some(local.id().into()),
                incoming: None,
                changes: Vec::new(),
                checked: false,
            });
            continue;
        }
        let changes = T::changes(local, item);
        let action = if changes.is_empty() {
            if matched.is_some() {
                FeedAction::Unchanged
            } else {
                FeedAction::Adopt
            }
        } else if source(local.extra(), "sourceHash") == Some(local.fingerprint().as_str()) {
            FeedAction::Update
        } else {
            FeedAction::Conflict
        };
        out.push(FeedEntry {
            action,
            uid: uid.into(),
            title: item.title().into(),
            local_id: Some(local.id().into()),
            incoming: (!matches!(action, FeedAction::Unchanged)).then(|| item.clone()),
            changes,
            checked: action.checked(),
        });
    }
    for row in from_feed {
        if seen_ids.contains(row.id()) || row.deleted() {
            continue;
        }
        let uid = source(row.extra(), "sourceUid").unwrap_or_default();
        if !uid.is_empty() && seen_uids.contains(uid) {
            continue;
        }
        let action = if !uid.is_empty() && cancelled.contains(uid) {
            FeedAction::Withdrawn
        } else {
            FeedAction::Missing
        };
        out.push(FeedEntry {
            action,
            uid: uid.into(),
            title: row.title().into(),
            local_id: Some(row.id().into()),
            incoming: None,
            changes: Vec::new(),
            checked: false,
        });
    }
    out
}

pub fn reconcile_feed(
    feed_id: &str,
    found: &ImportResult,
    classes: &[ClassItem],
    tasks: &[TaskItem],
) -> FeedPlan {
    let cancelled = found.cancelled.iter().cloned().collect::<BTreeSet<_>>();
    let class_entries = reconcile_kind(feed_id, &cancelled, &found.classes, classes);
    let task_entries = reconcile_kind(feed_id, &cancelled, &found.tasks, tasks);
    let mut totals = [
        FeedAction::Add,
        FeedAction::Adopt,
        FeedAction::Update,
        FeedAction::Conflict,
        FeedAction::Unchanged,
        FeedAction::Withdrawn,
        FeedAction::Missing,
    ]
    .into_iter()
    .map(|action| (action, 0))
    .collect::<BTreeMap<_, _>>();
    for entry in class_entries
        .iter()
        .map(|entry| entry.action)
        .chain(task_entries.iter().map(|entry| entry.action))
    {
        *totals.entry(entry).or_default() += 1;
    }
    FeedPlan {
        feed_id: feed_id.into(),
        classes: class_entries,
        tasks: task_entries,
        totals,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassUpdate {
    pub id: String,
    pub incoming: ClassItem,
    pub feed_id: String,
    pub uid: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskUpdate {
    pub id: String,
    pub incoming: TaskItem,
    pub feed_id: String,
    pub uid: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeedWrite {
    pub add_classes: Vec<ClassItem>,
    pub add_tasks: Vec<TaskItem>,
    pub update_classes: Vec<ClassUpdate>,
    pub update_tasks: Vec<TaskUpdate>,
    pub remove_class_ids: Vec<String>,
    pub remove_task_ids: Vec<String>,
}

fn stamped_class(mut incoming: ClassItem, feed_id: &str, uid: &str) -> ClassItem {
    incoming
        .extra
        .insert("sourceFeed".into(), serde_json::json!(feed_id));
    if uid.is_empty() {
        incoming.extra.remove("sourceUid");
    } else {
        incoming.extra.insert("sourceUid".into(), serde_json::json!(uid));
    }
    incoming.extra.insert(
        "sourceHash".into(),
        serde_json::json!(class_fingerprint(&incoming)),
    );
    incoming
}

fn stamped_task(mut incoming: TaskItem, feed_id: &str, uid: &str) -> TaskItem {
    incoming
        .extra
        .insert("sourceFeed".into(), serde_json::json!(feed_id));
    if uid.is_empty() {
        incoming.extra.remove("sourceUid");
    } else {
        incoming.extra.insert("sourceUid".into(), serde_json::json!(uid));
    }
    incoming.extra.insert(
        "sourceHash".into(),
        serde_json::json!(task_fingerprint(&incoming)),
    );
    incoming
}

pub fn plan_writes(plan: &FeedPlan, accepted: &BTreeSet<String>) -> FeedWrite {
    let mut write = FeedWrite::default();
    for entry in &plan.classes {
        if !accepted.contains(&entry_key(entry)) {
            continue;
        }
        if entry.action == FeedAction::Add {
            if let Some(incoming) = entry.incoming.clone() {
                write
                    .add_classes
                    .push(stamped_class(incoming, &plan.feed_id, &entry.uid));
            }
        } else if matches!(
            entry.action,
            FeedAction::Update | FeedAction::Conflict | FeedAction::Adopt
        ) {
            if let (Some(id), Some(incoming)) = (entry.local_id.clone(), entry.incoming.clone()) {
                write.update_classes.push(ClassUpdate {
                    id,
                    incoming: stamped_class(incoming, &plan.feed_id, &entry.uid),
                    feed_id: plan.feed_id.clone(),
                    uid: entry.uid.clone(),
                });
            }
        } else if matches!(entry.action, FeedAction::Withdrawn | FeedAction::Missing)
            && let Some(id) = &entry.local_id
        {
            write.remove_class_ids.push(id.clone());
        }
    }
    for entry in &plan.tasks {
        if !accepted.contains(&entry_key(entry)) {
            continue;
        }
        if entry.action == FeedAction::Add {
            if let Some(incoming) = entry.incoming.clone() {
                write
                    .add_tasks
                    .push(stamped_task(incoming, &plan.feed_id, &entry.uid));
            }
        } else if matches!(
            entry.action,
            FeedAction::Update | FeedAction::Conflict | FeedAction::Adopt
        ) {
            if let (Some(id), Some(incoming)) = (entry.local_id.clone(), entry.incoming.clone()) {
                write.update_tasks.push(TaskUpdate {
                    id,
                    incoming: stamped_task(incoming, &plan.feed_id, &entry.uid),
                    feed_id: plan.feed_id.clone(),
                    uid: entry.uid.clone(),
                });
            }
        } else if matches!(entry.action, FeedAction::Withdrawn | FeedAction::Missing)
            && let Some(id) = &entry.local_id
        {
            write.remove_task_ids.push(id.clone());
        }
    }
    write
}

pub fn apply_class_update(local: &ClassItem, update: &ClassUpdate) -> ClassItem {
    let mut next = local.clone();
    next.name = update.incoming.name.clone();
    next.days = update.incoming.days.clone();
    next.start = update.incoming.start;
    next.end = update.incoming.end;
    next.room = update.incoming.room.clone();
    for key in ["sourceFeed", "sourceUid", "sourceHash"] {
        match update.incoming.extra.get(key) {
            Some(value) => {
                next.extra.insert(key.into(), value.clone());
            }
            None => {
                next.extra.remove(key);
            }
        }
    }
    next
}

pub fn apply_task_update(local: &TaskItem, update: &TaskUpdate) -> TaskItem {
    let mut next = local.clone();
    next.title = update.incoming.title.clone();
    next.due = update.incoming.due;
    next.due_time = update.incoming.due_time;
    next.kind = update.incoming.kind;
    for key in ["sourceFeed", "sourceUid", "sourceHash"] {
        match update.incoming.extra.get(key) {
            Some(value) => {
                next.extra.insert(key.into(), value.clone());
            }
            None => {
                next.extra.remove(key);
            }
        }
    }
    next
}

/// The rows a reviewed feed write upserts: new rows with fresh ids, and each
/// accepted update applied over the student's own copy. A local row that has
/// gone missing since the preview is skipped rather than recreated.
pub fn feed_rows(
    write: &FeedWrite,
    classes: &[ClassItem],
    tasks: &[TaskItem],
    mut new_id: impl FnMut() -> String,
) -> (Vec<ClassItem>, Vec<TaskItem>) {
    let mut out_classes: Vec<ClassItem> = write
        .update_classes
        .iter()
        .filter_map(|update| {
            let local = classes.iter().find(|class| class.id == update.id)?;
            Some(apply_class_update(local, update))
        })
        .collect();
    out_classes.extend(write.add_classes.iter().cloned().map(|mut class| {
        class.id = new_id();
        class
    }));
    let mut out_tasks: Vec<TaskItem> = write
        .update_tasks
        .iter()
        .filter_map(|update| {
            let local = tasks.iter().find(|task| task.id == update.id)?;
            Some(apply_task_update(local, update))
        })
        .collect();
    out_tasks.extend(write.add_tasks.iter().cloned().map(|mut task| {
        task.id = new_id();
        task
    }));
    (out_classes, out_tasks)
}

pub fn default_accepts(plan: &FeedPlan) -> BTreeSet<String> {
    plan.classes
        .iter()
        .filter(|entry| entry.checked)
        .map(entry_key)
        .chain(plan.tasks.iter().filter(|entry| entry.checked).map(entry_key))
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, NaiveTime};
    use serde_json::json;

    use super::*;
    use classping_domain::{DayIndex, SubjectColor};

    const FEED: &str = "feed-1";

    fn incoming_class() -> ClassItem {
        let mut class = ClassItem::new("", "Physics 101");
        class.short = "Physi".into();
        class.color = SubjectColor::Indigo;
        class.days = vec![DayIndex::new(0).unwrap(), DayIndex::new(2).unwrap()];
        class.start = 540;
        class.end = 600;
        class.remind_before = 15;
        class.extra.insert("sourceUid".into(), json!("uid-physics"));
        class
    }

    fn local_class() -> ClassItem {
        let mut class = incoming_class();
        class.id = "c1".into();
        class.extra.insert("sourceFeed".into(), json!(FEED));
        class
            .extra
            .insert("sourceHash".into(), json!(class_fingerprint(&class)));
        class
    }

    fn incoming_task() -> TaskItem {
        let mut task = TaskItem::new("", "Lab report 3");
        task.due = NaiveDate::from_ymd_opt(2026, 10, 1);
        task.due_time = NaiveTime::from_hms_opt(23, 59, 0);
        task.extra.insert("sourceUid".into(), json!("uid-lab3"));
        task
    }

    fn local_task() -> TaskItem {
        let mut task = incoming_task();
        task.id = "t1".into();
        task.class_id = "c1".into();
        task.extra.insert("sourceFeed".into(), json!(FEED));
        task.extra
            .insert("sourceHash".into(), json!(task_fingerprint(&task)));
        task
    }

    fn found(classes: Vec<ClassItem>, tasks: Vec<TaskItem>) -> ImportResult {
        ImportResult {
            classes,
            tasks,
            ..ImportResult::default()
        }
    }

    #[test]
    fn new_identical_and_legacy_items_add_stay_quiet_or_adopt() {
        let add = reconcile_feed(FEED, &found(vec![incoming_class()], vec![]), &[], &[]);
        assert_eq!(add.classes[0].action, FeedAction::Add);
        assert!(add.classes[0].checked);
        let same = reconcile_feed(
            FEED,
            &found(vec![incoming_class()], vec![]),
            &[local_class()],
            &[],
        );
        assert_eq!(same.classes[0].action, FeedAction::Unchanged);
        let mut legacy = local_class();
        legacy.extra.clear();
        let adopt = reconcile_feed(FEED, &found(vec![incoming_class()], vec![]), &[legacy], &[]);
        assert_eq!(adopt.classes[0].action, FeedAction::Adopt);
        assert_eq!(plan_writes(&adopt, &default_accepts(&adopt)).add_classes, []);
    }

    #[test]
    fn updates_untouched_rows_but_conflicts_default_to_student_work() {
        let mut moved = incoming_class();
        moved.days = vec![DayIndex::new(1).unwrap(), DayIndex::new(3).unwrap()];
        moved.start = 600;
        moved.end = 660;
        let update = reconcile_feed(FEED, &found(vec![moved.clone()], vec![]), &[local_class()], &[]);
        assert_eq!(update.classes[0].action, FeedAction::Update);
        assert_eq!(
            update.classes[0]
                .changes
                .iter()
                .map(|change| change.label)
                .collect::<Vec<_>>(),
            ["Days", "Time"]
        );
        let mut edited = local_class();
        edited.name = "Physics, Dr Ade".into();
        let conflict = reconcile_feed(FEED, &found(vec![moved], vec![]), &[edited], &[]);
        assert_eq!(conflict.classes[0].action, FeedAction::Conflict);
        assert!(!conflict.classes[0].checked);
    }

    #[test]
    fn task_refresh_never_unticks_or_refiles_the_students_work() {
        let mut local = local_task();
        local.done = true;
        local.class_id = "c9".into();
        let mut moved = incoming_task();
        moved.due_time = NaiveTime::from_hms_opt(17, 0, 0);
        let plan = reconcile_feed(
            FEED,
            &found(vec![], vec![moved]),
            &[],
            std::slice::from_ref(&local),
        );
        let write = plan_writes(&plan, &default_accepts(&plan));
        let updated = apply_task_update(&local, &write.update_tasks[0]);
        assert!(updated.done);
        assert_eq!(updated.class_id, "c9");
        assert_eq!(updated.due_time, NaiveTime::from_hms_opt(17, 0, 0));
    }

    #[test]
    fn cancellation_and_absence_are_separate_and_never_preselected() {
        let first = local_class();
        let mut second = local_class();
        second.id = "c2".into();
        second.extra.insert("sourceUid".into(), json!("uid-maths"));
        let result = ImportResult {
            cancelled: vec!["uid-physics".into()],
            ..ImportResult::default()
        };
        let plan = reconcile_feed(FEED, &result, &[first, second], &[]);
        assert_eq!(
            plan.classes.iter().map(|entry| entry.action).collect::<Vec<_>>(),
            [FeedAction::Withdrawn, FeedAction::Missing]
        );
        assert!(default_accepts(&plan).is_empty());
        let all = plan.classes.iter().map(entry_key).collect();
        assert_eq!(plan_writes(&plan, &all).remove_class_ids, ["c1", "c2"]);
    }

    #[test]
    fn deleted_and_other_feed_rows_are_never_resurrected_or_adopted() {
        let mut deleted = local_class();
        deleted.deleted_at = Some(1);
        let plan = reconcile_feed(FEED, &found(vec![incoming_class()], vec![]), &[deleted], &[]);
        assert_eq!(plan.classes[0].action, FeedAction::Unchanged);
        let mut other = local_class();
        other.extra.insert("sourceFeed".into(), json!("feed-2"));
        let other_plan = reconcile_feed(FEED, &found(vec![incoming_class()], vec![]), &[other], &[]);
        assert_eq!(other_plan.classes[0].action, FeedAction::Add);
    }

    #[test]
    fn accepted_conflict_updates_only_feed_owned_class_fields() {
        let mut local = local_class();
        local.color = SubjectColor::Coral;
        local.remind_before = 60;
        let mut incoming = incoming_class();
        incoming.start = 600;
        incoming.end = 660;
        incoming.color = SubjectColor::Violet;
        let plan = reconcile_feed(
            FEED,
            &found(vec![incoming], vec![]),
            std::slice::from_ref(&local),
            &[],
        );
        let accepted = plan.classes.iter().map(entry_key).collect();
        let write = plan_writes(&plan, &accepted);
        let updated = apply_class_update(&local, &write.update_classes[0]);
        assert_eq!(updated.start, 600);
        assert_eq!(updated.color, SubjectColor::Coral);
        assert_eq!(updated.remind_before, 60);
    }

    #[test]
    fn feed_rows_add_with_fresh_ids_and_update_the_local_copy() {
        let mut local = local_class();
        local.color = SubjectColor::Coral;
        let mut renamed = incoming_class();
        renamed.name = "Physics 102".into();
        let update = ClassUpdate {
            id: "c1".into(),
            incoming: renamed,
            feed_id: FEED.into(),
            uid: "uid-physics".into(),
        };
        let gone = ClassUpdate {
            id: "missing".into(),
            ..update.clone()
        };
        let write = FeedWrite {
            add_tasks: vec![incoming_task()],
            update_classes: vec![update, gone],
            ..FeedWrite::default()
        };
        let (classes, tasks) = feed_rows(&write, &[local], &[], || "new-1".into());
        assert_eq!(classes.len(), 1, "a vanished local row is not recreated");
        assert_eq!(classes[0].name, "Physics 102");
        assert_eq!(
            classes[0].color,
            SubjectColor::Coral,
            "the student's colour stays"
        );
        assert_eq!(tasks[0].id, "new-1");
    }
}
