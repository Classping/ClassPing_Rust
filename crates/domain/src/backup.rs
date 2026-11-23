//! Export and restore: the copy of a semester the student owns.
//!
//! Port of the web's `lib/backup.ts`, file format v4, read and written
//! exactly. The rules it exists for:
//!
//! - **Everything, or say so.** Collections the desktop has no screen for yet
//!   (grades, notes, plans, study sessions, progress) travel through
//!   untouched, and every web field on a class or task the desktop doesn't
//!   model rides along in `extra`. Import then export loses nothing.
//! - **Versioned.** A file from a newer app is refused, never guessed at.
//! - **Nothing lands unseen.** [`plan_restore`] says what would change before
//!   anything moves; the storage layer applies a restore in one transaction.
//! - **Merge by default.** The file wins on a matching id, everything else
//!   stays. Replace is a separate, explicit choice.
//!
//! Tests run against golden files written by the web's own code
//! (`tests/fixtures/`).

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::deadline::{parse_date, parse_time};
use crate::estimate::normalize_estimate;
use crate::meetings::valid_extras;
use crate::model::{
    Accent, ClassItem, ClassMeeting, DayIndex, Extra, Profile, SubjectColor, Subtask, TaskItem, TaskKind,
    Theme,
};
use crate::typed::day_text;

/// The schema version of files this build writes.
pub const BACKUP_VERSION: i64 = 4;
/// The oldest file this build can still read.
pub const MIN_SUPPORTED_VERSION: i64 = 1;

/// Profile fields a backup carries: an allowlist, so a field added later
/// doesn't travel until someone decides it's safe to.
pub const PORTABLE_PROFILE_KEYS: [&str; 13] = [
    "username",
    "avatarUrl",
    "theme",
    "accent",
    "postClassNudge",
    "quietHours",
    "finalsDate",
    "gradeScale",
    "customScale",
    "termStart",
    "termEnd",
    "termName",
    "pingsReadAt",
];

/// Collections kept whole until the desktop has screens for them.
pub const KEPT_COLLECTIONS: [&str; 4] = ["grades", "notes", "taskPlans", "studySessions"];
/// Personal planning (iOS `Logic/Backup.swift`), with the key each entry is
/// matched by. Not in the web's file format; the web ignores them and iOS
/// reads them, so they're written only when there's something to carry.
pub const PLANNING_COLLECTIONS: [(&str, &str); 2] = [
    ("planningTrainingExamples", "assignmentId"),
    ("plannedStudyBlocks", "id"),
];
/// Progress, opaque here, restored at the value it was saved at.
pub const KEPT_PROGRESS: [&str; 4] = ["trophies", "xp", "pet", "boss"];

/// The kept collections and progress, by their backup key.
pub type Kept = BTreeMap<String, Value>;

const CLASS_KEYS: [&str; 14] = [
    "id",
    "name",
    "short",
    "color",
    "days",
    "start",
    "end",
    "remindBefore",
    "room",
    "archived",
    "meetingUrl",
    "asyncOnline",
    "additionalMeetings",
    "deletedAt",
];

const TASK_KEYS: [&str; 11] = [
    "id",
    "title",
    "classId",
    "due",
    "dueTime",
    "done",
    "kind",
    "estimateMinutes",
    "notes",
    "subtasks",
    "deletedAt",
];

const BAD_MEETINGS: &str =
    "This backup contains invalid class meeting times. Correct the file before restoring.";

// ── classes and tasks, to and from the web's JSON ───────────────────────

fn extra_of(obj: &Map<String, Value>, modelled: &[&str]) -> Extra {
    obj.iter()
        .filter(|(k, _)| !modelled.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn str_of(obj: &Map<String, Value>, key: &str) -> Option<String> {
    obj.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn int_of(obj: &Map<String, Value>, key: &str) -> Option<i64> {
    obj.get(key)
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .map(|n| n.round() as i64)
}

fn bool_of(obj: &Map<String, Value>, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn minute(v: Option<i64>) -> Option<u16> {
    v.filter(|m| (0..1440).contains(m)).map(|m| m as u16)
}

/// A web class object as the desktop's model. Errors only for times the
/// database can't hold; everything unknown goes to `extra`.
pub fn class_from_json(obj: &Map<String, Value>) -> Result<ClassItem, String> {
    let mut days: Vec<DayIndex> = obj
        .get("days")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .filter_map(|d| u8::try_from(d).ok().and_then(DayIndex::new))
        .collect();
    days.sort_unstable();
    days.dedup();
    let additional_meetings: Vec<ClassMeeting> = match obj.get("additionalMeetings") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => serde_json::from_value(v.clone()).map_err(|_| BAD_MEETINGS.to_string())?,
    };
    let (Some(start), Some(end)) = (minute(int_of(obj, "start")), minute(int_of(obj, "end"))) else {
        return Err(BAD_MEETINGS.into());
    };
    Ok(ClassItem {
        id: str_of(obj, "id").unwrap_or_default(),
        name: str_of(obj, "name").unwrap_or_default(),
        short: str_of(obj, "short").unwrap_or_default(),
        color: SubjectColor::parse(&str_of(obj, "color").unwrap_or_default()),
        days,
        start,
        end,
        room: str_of(obj, "room"),
        additional_meetings,
        remind_before: int_of(obj, "remindBefore")
            .and_then(|n| u16::try_from(n).ok())
            .unwrap_or(10),
        archived: bool_of(obj, "archived"),
        meeting_url: str_of(obj, "meetingUrl"),
        async_online: bool_of(obj, "asyncOnline"),
        deleted_at: int_of(obj, "deletedAt"),
        extra: extra_of(obj, &CLASS_KEYS),
    })
}

pub fn class_to_json(c: &ClassItem) -> Value {
    let mut o: Map<String, Value> = c.extra.clone().into_iter().collect();
    o.insert("id".into(), json!(c.id));
    o.insert("name".into(), json!(c.name));
    o.insert("short".into(), json!(c.short));
    o.insert("color".into(), json!(c.color.as_str()));
    o.insert("days".into(), json!(c.days));
    o.insert("start".into(), json!(c.start));
    o.insert("end".into(), json!(c.end));
    o.insert("remindBefore".into(), json!(c.remind_before));
    // Required on the web; a class made on the desktop has the reminder on.
    o.entry("alarm").or_insert(json!(true));
    let optional = [
        ("room", c.room.as_ref().map(|r| json!(r))),
        ("archived", c.archived.then_some(json!(true))),
        ("meetingUrl", c.meeting_url.as_ref().map(|u| json!(u))),
        ("asyncOnline", c.async_online.then_some(json!(true))),
        (
            "additionalMeetings",
            (!c.additional_meetings.is_empty()).then(|| json!(c.additional_meetings)),
        ),
        ("deletedAt", c.deleted_at.map(|d| json!(d))),
    ];
    for (k, v) in optional {
        match v {
            Some(v) => o.insert(k.into(), v),
            None => o.remove(k),
        };
    }
    Value::Object(o)
}

/// `due` as v2+ files hold it (`YYYY-MM-DD`), or a v1 file's full ISO
/// timestamp. The v1 time is read as written, without its zone: those files
/// came from the student's own device clock (`parseLegacyDue`).
fn due_of(obj: &Map<String, Value>) -> (Option<chrono::NaiveDate>, Option<chrono::NaiveTime>) {
    let Some(raw) = obj.get("due").and_then(Value::as_str).map(str::trim) else {
        return (None, None);
    };
    if let Some(d) = parse_date(raw) {
        let time = obj.get("dueTime").and_then(Value::as_str).and_then(parse_time);
        return (Some(d), time);
    }
    let date = raw.get(..10).and_then(parse_date);
    let time = date.and(raw.get(11..16)).and_then(parse_time);
    (date, time)
}

pub fn task_from_json(obj: &Map<String, Value>) -> TaskItem {
    let (due, due_time) = due_of(obj);
    let subtasks = obj
        .get("subtasks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| serde_json::from_value::<Subtask>(s.clone()).ok())
        .collect();
    TaskItem {
        id: str_of(obj, "id").unwrap_or_default(),
        title: str_of(obj, "title").unwrap_or_default(),
        class_id: str_of(obj, "classId").unwrap_or_default(),
        due,
        due_time,
        done: bool_of(obj, "done"),
        kind: TaskKind::parse(&str_of(obj, "kind").unwrap_or_default()),
        estimate_minutes: obj
            .get("estimateMinutes")
            .and_then(Value::as_f64)
            .and_then(normalize_estimate),
        notes: str_of(obj, "notes").filter(|n| !n.trim().is_empty()),
        subtasks,
        deleted_at: int_of(obj, "deletedAt"),
        extra: extra_of(obj, &TASK_KEYS),
    }
}

pub fn task_to_json(t: &TaskItem) -> Value {
    let mut o: Map<String, Value> = t.extra.clone().into_iter().collect();
    o.insert("id".into(), json!(t.id));
    o.insert("title".into(), json!(t.title));
    o.insert("classId".into(), json!(t.class_id));
    o.insert("due".into(), json!(t.due.map(day_text)));
    o.insert("done".into(), json!(t.done));
    o.insert("kind".into(), json!(t.kind.as_str()));
    // Required on the web: the daily nag, on unless the file said otherwise.
    o.entry("reminder").or_insert(json!(true));
    let optional = [
        (
            "dueTime",
            t.due_time.map(|x| json!(x.format("%H:%M").to_string())),
        ),
        ("estimateMinutes", t.estimate_minutes.map(|m| json!(m))),
        ("notes", t.notes.as_ref().map(|n| json!(n))),
        ("subtasks", (!t.subtasks.is_empty()).then(|| json!(t.subtasks))),
        ("deletedAt", t.deleted_at.map(|d| json!(d))),
    ];
    for (k, v) in optional {
        match v {
            Some(v) => o.insert(k.into(), v),
            None => o.remove(k),
        };
    }
    Value::Object(o)
}

// ── the profile ─────────────────────────────────────────────────────────

/// The portable part of the profile, in the web's names (`pickProfile`).
pub fn profile_to_json(p: &Profile) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("username".into(), json!(p.username));
    o.insert(
        "theme".into(),
        json!(match p.theme {
            Theme::Light => "light",
            Theme::Dark => "dark",
        }),
    );
    o.insert(
        "accent".into(),
        json!(match p.accent {
            Accent::Pink => "pink",
            Accent::Ocean => "ocean",
        }),
    );
    for (key, day) in [
        ("finalsDate", p.finals_date),
        ("termStart", p.term_start),
        ("termEnd", p.term_end),
    ] {
        if let Some(d) = day {
            o.insert(key.into(), json!(day_text(d)));
        }
    }
    for key in PORTABLE_PROFILE_KEYS {
        if let Some(v) = p.extra.get(key) {
            o.insert(key.into(), v.clone());
        }
    }
    o
}

/// `current` with a file's portable profile keys applied, and only those.
pub fn profile_with(current: &Profile, portable: &Map<String, Value>) -> Profile {
    let mut p = current.clone();
    for key in PORTABLE_PROFILE_KEYS {
        let Some(v) = portable.get(key) else { continue };
        let day = || v.as_str().and_then(parse_date);
        match key {
            "username" => {
                if let Some(s) = v.as_str() {
                    p.username = s.into();
                }
            }
            "theme" => p.theme = if v == "dark" { Theme::Dark } else { Theme::Light },
            "accent" => p.accent = if v == "ocean" { Accent::Ocean } else { Accent::Pink },
            "finalsDate" => p.finals_date = day(),
            "termStart" => p.term_start = day(),
            "termEnd" => p.term_end = day(),
            _ => {
                p.extra.insert(key.into(), v.clone());
            }
        }
    }
    p
}

// ── export ──────────────────────────────────────────────────────────────

/// The file (`buildBackup`). Deleted items travel too, so Recently Deleted
/// comes back as it was instead of everything thrown away resurrecting.
/// `exported_at` is an ISO 8601 instant; the caller reads the clock.
pub fn build_backup(
    classes: &[ClassItem],
    tasks: &[TaskItem],
    profile: &Profile,
    kept: &Kept,
    exported_at: &str,
    app_version: &str,
) -> Value {
    let mut data = Map::new();
    data.insert(
        "classes".into(),
        Value::Array(classes.iter().map(class_to_json).collect()),
    );
    data.insert(
        "tasks".into(),
        Value::Array(tasks.iter().map(task_to_json).collect()),
    );
    for key in KEPT_COLLECTIONS {
        data.insert(key.into(), kept.get(key).cloned().unwrap_or_else(|| json!([])));
    }
    for (key, _) in PLANNING_COLLECTIONS {
        let list = kept_list(kept, key);
        if !list.is_empty() {
            data.insert(key.into(), Value::Array(list));
        }
    }
    data.insert("profile".into(), Value::Object(profile_to_json(profile)));
    for key in KEPT_PROGRESS {
        if let Some(v) = kept.get(key) {
            data.insert(key.into(), v.clone());
        }
    }
    json!({
        "app": "ClassPing",
        "schemaVersion": BACKUP_VERSION,
        "exportedAt": exported_at,
        "appVersion": app_version,
        "data": data,
    })
}

/// `classping-backup-2026-11-19.json`.
pub fn backup_filename(today: chrono::NaiveDate) -> String {
    format!("classping-backup-{}.json", day_text(today))
}

// ── validation ──────────────────────────────────────────────────────────

/// A file that can be trusted, read into the desktop's model.
#[derive(Debug, Clone, PartialEq)]
pub struct Validated {
    pub version: i64,
    pub exported_at: String,
    pub classes: Vec<ClassItem>,
    pub tasks: Vec<TaskItem>,
    pub profile: Map<String, Value>,
    /// Collections and progress the file carries, by key.
    pub kept: Kept,
    pub warnings: Vec<String>,
}

fn objects(v: Option<&Value>) -> Vec<&Map<String, Value>> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_object).collect())
        .unwrap_or_default()
}

fn has_id(o: &Map<String, Value>) -> bool {
    o.get("id").and_then(Value::as_str).is_some_and(|s| !s.is_empty())
}

/// Read a file and decide whether it can be trusted (`validateBackup`). Every
/// failure is a message for a student trying to get a semester back.
pub fn validate_backup(raw: &str) -> Result<Validated, String> {
    let parsed: Value = serde_json::from_str(raw)
        .map_err(|_| "That file isn't valid JSON, it may be damaged.".to_string())?;
    let Some(root) = parsed.as_object() else {
        return Err("That file doesn't look like a ClassPing backup.".into());
    };
    if root.get("app").and_then(Value::as_str) != Some("ClassPing") {
        return Err("That file wasn't exported from ClassPing.".into());
    }
    let version = match root.get("schemaVersion") {
        None | Some(Value::Null) => Some(1),
        Some(v) => v.as_f64().filter(|n| n.is_finite()).map(|n| n as i64),
    };
    let version = match version {
        Some(v) if v >= MIN_SUPPORTED_VERSION => v,
        _ => return Err("That backup is too old for this version of ClassPing.".into()),
    };
    if version > BACKUP_VERSION {
        return Err(
            "That backup was made by a newer version of ClassPing. Update the app, then try again.".into(),
        );
    }

    let mut warnings = Vec::new();
    // A v1 file is the old export: the collections at the top level.
    let data = root.get("data").and_then(Value::as_object).unwrap_or(root);
    if version < 2 {
        warnings.push(
            "This is an older backup. It doesn't contain lecture notes or progress, those were added to backups later."
                .to_string(),
        );
    }

    let classes = objects(data.get("classes"));
    let bad_extras = classes.iter().any(|c| match c.get("additionalMeetings") {
        None => false,
        Some(v) => serde_json::from_value::<Vec<ClassMeeting>>(v.clone())
            .map(|m| !valid_extras(&m))
            .unwrap_or(true),
    });
    if bad_extras {
        return Err(BAD_MEETINGS.into());
    }
    let tasks = objects(data.get("tasks"));
    let grades = objects(data.get("grades"));
    let notes = objects(data.get("notes"));
    if classes.is_empty() && tasks.is_empty() && grades.is_empty() && notes.is_empty() {
        return Err("That backup is empty, there's nothing to restore.".into());
    }
    let without_ids = [&classes, &tasks, &grades]
        .iter()
        .map(|list| list.iter().filter(|o| !has_id(o)).count())
        .sum::<usize>();
    if without_ids > 0 {
        let s = if without_ids == 1 { "" } else { "s" };
        warnings.push(format!(
            "{without_ids} item{s} in this file have no identifier and will be skipped."
        ));
    }

    let classes = classes
        .into_iter()
        .filter(|o| has_id(o))
        .map(class_from_json)
        .collect::<Result<Vec<_>, _>>()?;
    let tasks = tasks
        .into_iter()
        .filter(|o| has_id(o))
        .map(task_from_json)
        .collect();
    let mut kept = Kept::new();
    for key in KEPT_COLLECTIONS {
        let items: Vec<Value> = objects(data.get(key))
            .into_iter()
            .filter(|o| has_id(o))
            .map(|o| Value::Object(o.clone()))
            .collect();
        kept.insert(key.into(), Value::Array(items));
    }
    for (key, id) in PLANNING_COLLECTIONS {
        let items: Vec<Value> = objects(data.get(key))
            .into_iter()
            .filter(|o| o.get(id).is_some_and(Value::is_string))
            .map(|o| Value::Object(o.clone()))
            .collect();
        if !items.is_empty() {
            kept.insert(key.into(), Value::Array(items));
        }
    }
    for key in KEPT_PROGRESS {
        if let Some(v) = data.get(key).filter(|v| !v.is_null()) {
            kept.insert(key.into(), v.clone());
        }
    }
    Ok(Validated {
        version,
        exported_at: root
            .get("exportedAt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        classes,
        tasks,
        profile: data
            .get("profile")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
        kept,
        warnings,
    })
}

// ── planning ────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Merge,
    Replace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EntityPlan {
    /// Not on this device: will be added.
    pub added: usize,
    /// Here and the same: nothing to do.
    pub identical: usize,
    /// Here but different: the file's version would win.
    pub conflicting: usize,
    /// Only on this device: removed only by Replace.
    pub only_here: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RestorePlan {
    pub mode: Mode,
    pub class: EntityPlan,
    pub task: EntityPlan,
    pub grade: EntityPlan,
    pub note: EntityPlan,
    pub task_plans: EntityPlan,
    pub study_sessions: EntityPlan,
    pub restores_preferences: bool,
    pub restores_progress: bool,
    pub total_changes: usize,
}

fn plan_by<T>(
    incoming: &[T],
    current: &[T],
    id: impl Fn(&T) -> &str,
    same: impl Fn(&T, &T) -> bool,
) -> EntityPlan {
    let mut p = EntityPlan::default();
    for item in incoming {
        match current.iter().find(|c| id(c) == id(item)) {
            None => p.added += 1,
            Some(c) if same(c, item) => p.identical += 1,
            Some(_) => p.conflicting += 1,
        }
    }
    p.only_here = current
        .iter()
        .filter(|c| !incoming.iter().any(|i| id(i) == id(c)))
        .count();
    p
}

fn json_id(v: &Value) -> &str {
    v.get("id").and_then(Value::as_str).unwrap_or_default()
}

fn kept_list(kept: &Kept, key: &str) -> Vec<Value> {
    kept.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// Say exactly what a restore would do, without doing any of it.
pub fn plan_restore(
    file: &Validated,
    classes: &[ClassItem],
    tasks: &[TaskItem],
    kept: &Kept,
    mode: Mode,
) -> RestorePlan {
    let json_plan = |key: &str| {
        plan_by(
            &kept_list(&file.kept, key),
            &kept_list(kept, key),
            json_id,
            |a, b| a == b,
        )
    };
    let class = plan_by(&file.classes, classes, |c| c.id.as_str(), |a, b| a == b);
    let task = plan_by(&file.tasks, tasks, |t| t.id.as_str(), |a, b| a == b);
    let (grade, note) = (json_plan("grades"), json_plan("notes"));
    let (task_plans, study_sessions) = (json_plan("taskPlans"), json_plan("studySessions"));
    let changes =
        |e: &EntityPlan| e.added + e.conflicting + if mode == Mode::Replace { e.only_here } else { 0 };
    let total_changes = [&class, &task, &grade, &note, &task_plans, &study_sessions]
        .into_iter()
        .map(changes)
        .sum();
    RestorePlan {
        mode,
        class,
        task,
        grade,
        note,
        task_plans,
        study_sessions,
        restores_preferences: !file.profile.is_empty(),
        restores_progress: KEPT_PROGRESS.iter().any(|k| file.kept.contains_key(*k))
            || !kept_list(&file.kept, "studySessions").is_empty(),
        total_changes,
    }
}

/// The confirmation screen's summary (`describePlan`).
pub fn describe_plan(plan: &RestorePlan) -> Vec<String> {
    let rows = [
        (&plan.class, "class", "classes"),
        (&plan.task, "assignment", "assignments"),
        (&plan.grade, "grade", "grades"),
        (&plan.note, "note", "notes"),
        (&plan.task_plans, "planned task", "planned tasks"),
        (&plan.study_sessions, "focus session", "focus sessions"),
    ];
    let mut lines: Vec<String> = rows
        .into_iter()
        .filter_map(|(e, one, many)| {
            let mut bits = Vec::new();
            if e.added > 0 {
                bits.push(format!("{} new", e.added));
            }
            if e.conflicting > 0 {
                bits.push(format!("{} updated", e.conflicting));
            }
            if e.identical > 0 {
                bits.push(format!("{} already here", e.identical));
            }
            if plan.mode == Mode::Replace && e.only_here > 0 {
                bits.push(format!("{} removed", e.only_here));
            }
            if bits.is_empty() {
                return None;
            }
            let total = e.added + e.conflicting + e.identical;
            Some(format!(
                "{}: {}",
                if total == 1 { one } else { many },
                bits.join(", ")
            ))
        })
        .collect();
    if lines.is_empty() {
        lines.push("Nothing in this file differs from what's here.".into());
    }
    lines
}

// ── applying ────────────────────────────────────────────────────────────

/// What a restore writes: the file's classes and tasks (storage merges or
/// replaces them), the kept collections as they should end up, and the
/// profile with the file's portable keys applied.
#[derive(Debug, Clone, PartialEq)]
pub struct Restore {
    pub classes: Vec<ClassItem>,
    pub tasks: Vec<TaskItem>,
    pub profile: Profile,
    pub kept: Kept,
}

/// The file wins on a matching id; what only this device has stays, in its
/// place (`mergeEntity`).
fn merge_by_id(incoming: Vec<Value>, current: Vec<Value>) -> Vec<Value> {
    let mut out = current;
    for item in incoming {
        match out.iter().position(|c| json_id(c) == json_id(&item)) {
            Some(i) => out[i] = item,
            None => out.push(item),
        }
    }
    out
}

pub fn apply_restore(file: &Validated, profile: &Profile, kept: &Kept, mode: Mode) -> Restore {
    let mut out_kept = match mode {
        Mode::Replace => Kept::new(),
        Mode::Merge => kept.clone(),
    };
    for key in KEPT_COLLECTIONS {
        let incoming = kept_list(&file.kept, key);
        let merged = match mode {
            Mode::Replace => incoming,
            Mode::Merge => merge_by_id(incoming, kept_list(kept, key)),
        };
        out_kept.insert(key.into(), Value::Array(merged));
    }
    for (key, id) in PLANNING_COLLECTIONS {
        // A merge keeps this device's planning history first (iOS restore).
        let mut seen = std::collections::BTreeSet::new();
        let list: Vec<Value> = match mode {
            Mode::Replace => Vec::new(),
            Mode::Merge => kept_list(kept, key),
        }
        .into_iter()
        .chain(kept_list(&file.kept, key))
        .filter(|v| seen.insert(v.get(id).and_then(Value::as_str).unwrap_or_default().to_owned()))
        .collect();
        if !list.is_empty() {
            out_kept.insert(key.into(), Value::Array(list));
        }
    }
    for key in KEPT_PROGRESS {
        if let Some(v) = file.kept.get(key) {
            out_kept.insert(key.into(), v.clone());
        }
    }
    Restore {
        classes: file.classes.clone(),
        tasks: file.tasks.clone(),
        profile: profile_with(profile, &file.profile),
        kept: out_kept,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = include_str!("../../../tests/fixtures/backup-v4.json");
    const EXPECTED: &str = include_str!("../../../tests/fixtures/backup-v4.expected.json");
    const ERRORS: &str = include_str!("../../../tests/fixtures/backup-errors.expected.json");

    fn expected() -> Value {
        serde_json::from_str(EXPECTED).unwrap()
    }

    /// The device state the web's fixture planned against: c1 renamed, t1
    /// unchanged, plus a task only this device has.
    fn device(file: &Validated) -> (Vec<ClassItem>, Vec<TaskItem>) {
        let mut c1 = file.classes[0].clone();
        c1.name = "Chem (old)".into();
        let mine = task_from_json(
            json!({"id": "t9", "title": "Mine", "classId": "", "due": null, "reminder": true, "done": false})
                .as_object()
                .unwrap(),
        );
        (vec![c1], vec![file.tasks[0].clone(), mine])
    }

    #[test]
    fn reads_the_web_file_into_the_model() {
        let v = validate_backup(FILE).unwrap();
        assert_eq!(v.version, 4);
        assert!(v.warnings.is_empty());
        let chem = &v.classes[0];
        assert_eq!(chem.color, SubjectColor::Teal);
        assert_eq!(chem.additional_meetings[0].label.as_deref(), Some("Lab"));
        assert_eq!(chem.extra["instructor"], "Dr. Okafor");
        assert_eq!(chem.extra["credits"], 4);
        assert!(v.classes[1].archived && v.classes[1].deleted_at.is_some());
        let essay = &v.tasks[0];
        assert_eq!(essay.kind, TaskKind::Exam);
        assert_eq!(essay.due_time, parse_time("23:30"));
        assert_eq!(essay.subtasks[0].title, "Outline");
        assert_eq!(essay.extra["repeat"], "weekly");
        assert_eq!(v.kept["grades"][0]["id"], "g1");
        assert_eq!(v.kept["xp"]["total"], 120);
    }

    #[test]
    fn plans_and_describes_exactly_as_the_web_does() {
        let v = validate_backup(FILE).unwrap();
        let (classes, tasks) = device(&v);
        let exp = expected();
        let plan = plan_restore(&v, &classes, &tasks, &Kept::new(), Mode::Merge);
        let web = &exp["merge"]["plan"];
        let check = |e: &EntityPlan, key: &str| {
            let w = &web["entities"][key];
            assert_eq!(
                (e.added, e.identical, e.conflicting, e.only_here),
                (
                    w["added"].as_u64().unwrap() as usize,
                    w["identical"].as_u64().unwrap() as usize,
                    w["conflicting"].as_u64().unwrap() as usize,
                    w["onlyHere"].as_u64().unwrap() as usize,
                ),
                "{key}"
            );
        };
        check(&plan.class, "class");
        check(&plan.task, "task");
        check(&plan.grade, "grade");
        check(&plan.note, "note");
        assert_eq!(plan.total_changes as u64, web["totalChanges"].as_u64().unwrap());
        assert_eq!(
            plan.restores_preferences,
            web["restoresPreferences"].as_bool().unwrap()
        );
        assert_eq!(plan.restores_progress, web["restoresProgress"].as_bool().unwrap());
        let lines: Vec<String> = serde_json::from_value(exp["merge"]["lines"].clone()).unwrap();
        assert_eq!(describe_plan(&plan), lines);
        let replace = plan_restore(&v, &classes, &tasks, &Kept::new(), Mode::Replace);
        let lines: Vec<String> = serde_json::from_value(exp["replace"]["lines"].clone()).unwrap();
        assert_eq!(describe_plan(&replace), lines);
    }

    #[test]
    fn restores_only_portable_profile_keys_like_the_web() {
        let v = validate_backup(FILE).unwrap();
        let current = Profile {
            attention_days: 3,
            ..Profile::default()
        };
        let r = apply_restore(&v, &current, &Kept::new(), Mode::Merge);
        let web = &expected()["merge"]["restoredProfile"];
        assert_eq!(r.profile.username, web["username"]);
        assert_eq!(r.profile.theme, Theme::Dark);
        assert_eq!(r.profile.accent, Accent::Ocean);
        assert_eq!(r.profile.finals_date, parse_date("2026-12-10"));
        assert_eq!(r.profile.extra["termName"], web["termName"]);
        assert_eq!(r.profile.extra["gradeScale"], web["gradeScale"]);
        // attentionDays isn't portable: the file's 4 must not land.
        assert_eq!(r.profile.attention_days, 3);
        assert_eq!(profile_to_json(&r.profile), *web.as_object().unwrap());
    }

    #[test]
    fn errors_and_warnings_match_the_web_word_for_word() {
        let exp: Value = serde_json::from_str(ERRORS).unwrap();
        let chem = json!({"id": "c1", "name": "Chemistry", "short": "CHEM", "color": "teal", "days": [0, 2],
            "start": 540, "end": 615, "remindBefore": 15, "alarm": true});
        let mut bad = chem.clone();
        bad["additionalMeetings"] = json!([{"id": "lab", "days": [3], "start": 900, "end": 800}]);
        let cases = [
            ("notJson", "{oops".to_string()),
            ("notObject", "[]".to_string()),
            ("otherApp", json!({"app": "Other"}).to_string()),
            (
                "future",
                json!({"app": "ClassPing", "schemaVersion": 99, "data": {"classes": [chem]}}).to_string(),
            ),
            (
                "empty",
                json!({"app": "ClassPing", "schemaVersion": 4, "data": {}}).to_string(),
            ),
            (
                "badMeeting",
                json!({"app": "ClassPing", "schemaVersion": 4, "data": {"classes": [bad]}}).to_string(),
            ),
        ];
        for (name, raw) in cases {
            assert_eq!(validate_backup(&raw).unwrap_err(), exp[name], "{name}");
        }
        let v1 = json!({"app": "ClassPing", "classes": [chem], "tasks": [{"id": "x", "title": "No id ok"}, {"title": "no id"}]});
        let v = validate_backup(&v1.to_string()).unwrap();
        let warnings: Vec<String> = serde_json::from_value(exp["v1Warnings"].clone()).unwrap();
        assert_eq!(v.warnings, warnings);
        assert_eq!(v.tasks.len(), 1);
    }

    #[test]
    fn import_then_export_loses_nothing() {
        let v = validate_backup(FILE).unwrap();
        let r = apply_restore(&v, &Profile::default(), &Kept::new(), Mode::Replace);
        let out = build_backup(&r.classes, &r.tasks, &r.profile, &r.kept, &v.exported_at, "0.1.0");
        let original: Value = serde_json::from_str(FILE).unwrap();
        // Every class and task object comes back key for key.
        assert_eq!(out["data"]["classes"], original["data"]["classes"]);
        assert_eq!(out["data"]["tasks"][0], original["data"]["tasks"][0]);
        for key in ["grades", "notes", "xp"] {
            assert_eq!(out["data"][key], original["data"][key], "{key}");
        }
        assert_eq!(out["schemaVersion"], 4);
        // And reading it again gives the same model.
        let again = validate_backup(&out.to_string()).unwrap();
        assert_eq!((again.classes, again.tasks), (v.classes, v.tasks));
    }

    #[test]
    fn merge_keeps_what_only_this_device_has() {
        let v = validate_backup(FILE).unwrap();
        let mine = Kept::from([
            (
                "grades".to_string(),
                json!([{"id": "g1", "score": 1}, {"id": "g2"}]),
            ),
            ("pet".to_string(), json!({"name": "Mochi"})),
        ]);
        let r = apply_restore(&v, &Profile::default(), &mine, Mode::Merge);
        let ids: Vec<&str> = r.kept["grades"].as_array().unwrap().iter().map(json_id).collect();
        assert_eq!(ids, ["g1", "g2"]);
        assert_eq!(r.kept["grades"][0]["score"], 82, "the file wins on a matching id");
        assert_eq!(r.kept["pet"]["name"], "Mochi", "progress the file lacks stays");
        let r = apply_restore(&v, &Profile::default(), &mine, Mode::Replace);
        assert_eq!(r.kept["grades"].as_array().unwrap().len(), 1);
        assert!(!r.kept.contains_key("pet"));
    }

    #[test]
    fn legacy_iso_deadlines_keep_their_day_and_time() {
        let t = task_from_json(
            json!({"id": "a", "due": "2025-03-07T23:30:00.000Z"})
                .as_object()
                .unwrap(),
        );
        assert_eq!(t.due, parse_date("2025-03-07"));
        assert_eq!(t.due_time, parse_time("23:30"));
        assert_eq!(
            backup_filename(parse_date("2026-11-19").unwrap()),
            "classping-backup-2026-11-19.json"
        );
    }

    #[test]
    fn planning_and_device_only_details_travel_like_ios_writes_them() {
        let mut t = TaskItem::new("t1", "Essay");
        crate::device_fields::set_done(&mut t, true, 1_793_188_800_000);
        let kept = Kept::from([
            (
                "grades".into(),
                json!([{"id": "g1", "classId": "c", "title": "Quiz", "score": 8, "max": 10, "weight": 5, "date": "2026-11-02", "taskId": "t1"}]),
            ),
            (
                "plannedStudyBlocks".into(),
                json!([{"id": "b1", "assignmentId": "t1"}]),
            ),
        ]);
        let file = build_backup(
            &[],
            &[t],
            &Profile::default(),
            &kept,
            "2026-11-22T00:00:00.000Z",
            "0",
        );
        let v = validate_backup(&file.to_string()).unwrap();
        assert_eq!(v.tasks[0].extra["completedAt"], "2026-10-28T12:00:00Z");
        assert_eq!(v.kept["grades"][0]["taskId"], "t1");
        assert_eq!(v.kept["plannedStudyBlocks"][0]["id"], "b1");
        // Merge: this device's block wins on a shared id; Replace takes the file's.
        let here = Kept::from([(
            "plannedStudyBlocks".into(),
            json!([{"id": "b1", "assignmentId": "mine"}, {"id": "b2", "assignmentId": "t2"}]),
        )]);
        let merged = apply_restore(&v, &Profile::default(), &here, Mode::Merge).kept;
        assert_eq!(merged["plannedStudyBlocks"].as_array().unwrap().len(), 2);
        assert_eq!(merged["plannedStudyBlocks"][0]["assignmentId"], "mine");
        let replaced = apply_restore(&v, &Profile::default(), &here, Mode::Replace).kept;
        assert_eq!(replaced["plannedStudyBlocks"].as_array().unwrap().len(), 1);
    }
}
