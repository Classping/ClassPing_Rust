//! Both names for every field: a planner item as the web shapes it
//! (camelCase, `ClassItem`) and as Supabase stores it (snake_case rows).
//! Port of the web's `lib/supabase/map.ts`.
//!
//! The functions here work on the web's item shape (a JSON object), the same
//! shape backups use, so they can follow `map.ts` line by line; the desktop's
//! typed items get there through `classping_domain::backup`'s converters
//! (`class_to_json`, `class_from_json`, …). The golden test feeds the same
//! items through the web's own mapper (`tests/fixtures/sync-rows.json`).
//!
//! JavaScript details kept on purpose, because the rows are hashed:
//! - `x ?? d` treats a missing key and `null` alike; `x || d` treats every
//!   falsy value alike; a key set to `undefined` is left out of the JSON.
//! - Instants travel as `toISOString()` text (`2026-11-19T12:00:00.000Z`).

use chrono::{DateTime, NaiveDate, SecondsFormat, Utc};
use classping_domain::gpa::normalize_scale;
use classping_domain::online::normalize_meeting_url;
use serde_json::{Map, Value, json};

use crate::columns;
use crate::row::Row;

pub type Obj = Map<String, Value>;

/* ── JavaScript semantics ────────────────────────────────────────────── */

/// `o.k` when it is neither missing nor null (what `??` keeps).
fn present<'a>(o: &'a Obj, k: &str) -> Option<&'a Value> {
    o.get(k).filter(|v| !v.is_null())
}

/// `o.k ?? null`.
fn or_null(o: &Obj, k: &str) -> Value {
    present(o, k).cloned().unwrap_or(Value::Null)
}

/// JavaScript truthiness.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0 && !f.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// `o.k || null`.
fn or_null_falsy(o: &Obj, k: &str) -> Value {
    let v = o.get(k);
    if truthy(v) {
        v.cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    }
}

/// `Math.round(Number(v))` for the values JSON can hold, NaN when it isn't one.
fn js_round_number(v: Option<&Value>) -> f64 {
    let n = match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() {
                0.0
            } else {
                t.parse().unwrap_or(f64::NAN)
            }
        }
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Null) => 0.0,
        _ => f64::NAN,
    };
    (n + 0.5).floor()
}

/// `new Date(ms).toISOString()`.
pub fn iso_of_ms(ms: i64) -> Option<String> {
    DateTime::<Utc>::from_timestamp_millis(ms).map(|d| d.to_rfc3339_opts(SecondsFormat::Millis, true))
}

/// `Date.parse` of what Postgres returns for a timestamptz
/// (`2026-11-19T12:00:00+00:00`, with or without fractions, `T` or space).
pub fn ms_of_iso(s: &str) -> Option<i64> {
    let t = s.trim();
    DateTime::parse_from_rfc3339(t)
        .or_else(|_| DateTime::parse_from_str(t, "%Y-%m-%d %H:%M:%S%.f%#z"))
        .ok()
        .map(|d| d.timestamp_millis())
}

/// `deletedAtToRow`: truthy epoch ms → ISO, otherwise an explicit null (a
/// present null is what clears the column when an item is restored).
fn deleted_at_to_row(o: &Obj) -> Value {
    let ms = o.get("deletedAt").and_then(Value::as_f64).filter(|f| *f != 0.0);
    ms.and_then(|m| iso_of_ms(m as i64))
        .map_or(Value::Null, Value::from)
}

fn deleted_at_from_row(r: &Obj) -> Option<Value> {
    r.get("deleted_at")
        .and_then(Value::as_str)
        .and_then(ms_of_iso)
        .map(Value::from)
}

/// `isValidDate`: `YYYY-MM-DD` and a real day.
fn is_valid_date(v: Option<&Value>) -> bool {
    v.and_then(Value::as_str)
        .is_some_and(|s| s.len() == 10 && NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok())
}

/// `isValidTime`: 24-hour `HH:mm`.
fn is_valid_time(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 5
        && b[2] == b':'
        && b.iter().enumerate().all(|(i, c)| i == 2 || c.is_ascii_digit())
        && s[..2].parse::<u8>().is_ok_and(|h| h < 24)
        && s[3..].parse::<u8>().is_ok_and(|m| m < 60)
}

/// `toDate`: the first ten characters of a truthy string, else null.
fn to_date(v: Option<&Value>) -> Value {
    match v {
        Some(Value::String(s)) if !s.is_empty() => json!(s.chars().take(10).collect::<String>()),
        _ => Value::Null,
    }
}

/* ── the normalizers the mappers call ────────────────────────────────── */

/// `normalizeLeads` (lib/reminders.ts): whole minutes in 1..=20160, no
/// repeats, longest first; `None` when nothing survives.
fn normalize_leads(raw: Option<&Value>) -> Option<Vec<i64>> {
    let items = raw?.as_array()?;
    let mut out: Vec<i64> = items
        .iter()
        .map(|v| js_round_number(Some(v)))
        .filter(|m| m.is_finite() && *m > 0.0 && *m <= 20_160.0)
        .map(|m| m as i64)
        .collect();
    out.sort_unstable_by(|a, b| b.cmp(a));
    out.dedup();
    (!out.is_empty()).then_some(out)
}

/// `normalizeQuietHours`: a non-empty window inside a day, or `None`.
fn normalize_quiet_hours(raw: Option<&Value>) -> Option<(i64, i64)> {
    let q = raw?.as_object()?;
    let (start, end) = (js_round_number(q.get("start")), js_round_number(q.get("end")));
    let ok = |n: f64| n.is_finite() && (0.0..=1439.0).contains(&n);
    (ok(start) && ok(end) && start != end).then_some((start as i64, end as i64))
}

/// `feedLabelFromUrl`: the host without `www.`.
fn feed_label(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str()
                .map(|h| h.strip_prefix("www.").unwrap_or(h).to_owned())
        })
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "Calendar feed".into())
}

/// `normalizeFeeds` (lib/feeds.ts): at most five http(s) feeds, unique ids.
fn normalize_feeds(raw: Option<&Value>) -> Value {
    let mut out = Vec::new();
    let mut seen = Vec::new();
    for f in raw
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        let Some(id) = f.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(url) = f.get("url").and_then(Value::as_str) else {
            continue;
        };
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("http://") || lower.starts_with("https://")) || seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let label = f
            .get("label")
            .and_then(Value::as_str)
            .map(classping_domain::notes::js_trim)
            .filter(|l| !l.is_empty())
            .map_or_else(|| feed_label(url), |l| utf16_prefix(l, 60));
        let last = f
            .get("lastSyncedAt")
            .filter(|v| v.is_number())
            .cloned()
            .unwrap_or(json!(0));
        out.push(json!({"id": id, "url": url, "label": label, "lastSyncedAt": last}));
        if out.len() >= 5 {
            break;
        }
    }
    Value::Array(out)
}

/// The first `n` UTF-16 units of `s` (JavaScript's `slice(0, n)`), never
/// splitting a character the way JS might split a surrogate pair.
fn utf16_prefix(s: &str, n: usize) -> String {
    let mut units = 0;
    s.chars()
        .take_while(|c| {
            units += c.len_utf16();
            units <= n
        })
        .collect()
}

/// `normalizeQuotes` (lib/quotes.ts): up to 30 trimmed, non-empty strings of
/// at most 200 characters.
fn normalize_quotes(raw: Option<&Value>) -> Value {
    let quotes: Vec<Value> = raw
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|q| utf16_prefix(classping_domain::notes::js_trim(q), 200))
        .filter(|q| !q.is_empty())
        .take(30)
        .map(Value::from)
        .collect();
    Value::Array(quotes)
}

/// `normalizeOnlineFields` (lib/online-class.ts), in the web's key order.
fn normalize_online(c: &Obj) -> Obj {
    let mut out = Obj::new();
    if let Some(m) = c.get("modality").and_then(Value::as_str)
        && ["inPerson", "online", "hybrid"].contains(&m)
    {
        out.insert("modality".into(), json!(m));
    }
    if let Some(url) = c
        .get("meetingUrl")
        .and_then(Value::as_str)
        .and_then(normalize_meeting_url)
    {
        out.insert("meetingUrl".into(), json!(url));
    }
    if c.get("asyncOnline") == Some(&Value::Bool(true)) {
        out.insert("asyncOnline".into(), json!(true));
        let anchor = c
            .get("checkinAnchor")
            .and_then(Value::as_str)
            .filter(|a| is_valid_iso_day(a));
        if let Some(a) = anchor {
            out.insert("checkinAnchor".into(), json!(a));
        }
        // normalizeCheckin: every 1, 2 or 3 days, else off.
        if let Some(every) = c
            .get("checkinEvery")
            .and_then(Value::as_i64)
            .filter(|e| (1..=3).contains(e))
            && c.get("checkinEvery")
                .and_then(Value::as_f64)
                .is_some_and(|f| f.fract() == 0.0)
        {
            let time = c
                .get("checkinTime")
                .and_then(Value::as_f64)
                .filter(|t| t.fract() == 0.0 && (0.0..1440.0).contains(t))
                .map_or(18 * 60, |t| t as i64);
            out.insert("checkinEvery".into(), json!(every));
            out.insert("checkinTime".into(), json!(time));
            out.insert("checkinAnchor".into(), json!(anchor.unwrap_or("1970-01-01")));
        }
    }
    out
}

/// `dayNumber(iso) !== null`: the shape, and `Date.parse` accepting it.
fn is_valid_iso_day(s: &str) -> bool {
    s.len() == 10 && NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

/* ── classes ─────────────────────────────────────────────────────────── */

/// `classToRow`, from the web item shape.
pub fn class_to_row(c: &Obj, user_id: &str) -> Row {
    let online = normalize_online(c);
    let o = |k: &str| online.get(k).cloned().unwrap_or(Value::Null);
    let mut row = Row::new().opt("id", c.get("id").cloned()).col("user_id", user_id);
    for (col, key) in [
        ("name", "name"),
        ("short", "short"),
        ("color", "color"),
        ("days", "days"),
    ] {
        row = row.opt(col, c.get(key).cloned());
    }
    row = row.col(
        "additional_meetings",
        present(c, "additionalMeetings").cloned().unwrap_or(json!([])),
    );
    for (col, key) in [
        ("start_min", "start"),
        ("end_min", "end"),
        ("remind_before", "remindBefore"),
        ("alarm", "alarm"),
    ] {
        row = row.opt(col, c.get(key).cloned());
    }
    row.col(
        "extra_reminders",
        present(c, "reminders").cloned().unwrap_or(json!([])),
    )
    .col("credits", or_null(c, "credits"))
    .col("room", or_null(c, "room"))
    .col("instructor", or_null(c, "instructor"))
    .col("notes", or_null(c, "notes"))
    .col("term", or_null(c, "term"))
    .col(
        "archived",
        present(c, "archived").cloned().unwrap_or(json!(false)),
    )
    .col("goal", or_null(c, "goal"))
    .col("source_feed", or_null(c, "sourceFeed"))
    .col("source_uid", or_null(c, "sourceUid"))
    .col("source_hash", or_null(c, "sourceHash"))
    // Null (never false/0) when unset: these are additive columns.
    .col("meeting_url", o("meetingUrl"))
    .col(
        "async_online",
        if online.contains_key("asyncOnline") {
            json!(true)
        } else {
            Value::Null
        },
    )
    .col("checkin_every_days", o("checkinEvery"))
    .col("checkin_time", o("checkinTime"))
    .col("checkin_anchor", o("checkinAnchor"))
    .col("modality", o("modality"))
    .col("deleted_at", deleted_at_to_row(c))
}

/// `rowToClass`, to the web item shape (keys the web leaves undefined are
/// left out).
pub fn row_to_class(r: &Obj) -> Obj {
    let mut o = Obj::new();
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v {
            o.insert(k.into(), v);
        }
    };
    put("id", r.get("id").cloned());
    put("name", r.get("name").cloned());
    put("short", r.get("short").cloned());
    put("color", r.get("color").cloned());
    put("days", r.get("days").cloned());
    put(
        "additionalMeetings",
        r.get("additional_meetings")
            .filter(|m| m.as_array().is_some_and(|a| !a.is_empty()))
            .cloned(),
    );
    put("start", r.get("start_min").cloned());
    put("end", r.get("end_min").cloned());
    put("remindBefore", r.get("remind_before").cloned());
    put("alarm", r.get("alarm").cloned());
    put(
        "reminders",
        r.get("extra_reminders")
            .filter(|m| m.as_array().is_some_and(|a| !a.is_empty()))
            .cloned(),
    );
    for (key, col) in [
        ("credits", "credits"),
        ("room", "room"),
        ("instructor", "instructor"),
        ("notes", "notes"),
        ("term", "term"),
    ] {
        put(key, present(r, col).cloned());
    }
    put(
        "archived",
        (r.get("archived") == Some(&Value::Bool(true))).then_some(json!(true)),
    );
    put("goal", present(r, "goal").cloned());
    put("sourceFeed", present(r, "source_feed").cloned());
    put("sourceUid", present(r, "source_uid").cloned());
    put("sourceHash", present(r, "source_hash").cloned());
    let mut online_in = Obj::new();
    for (key, col) in [
        ("meetingUrl", "meeting_url"),
        ("asyncOnline", "async_online"),
        ("checkinEvery", "checkin_every_days"),
        ("checkinTime", "checkin_time"),
        ("checkinAnchor", "checkin_anchor"),
        ("modality", "modality"),
    ] {
        if let Some(v) = r.get(col) {
            online_in.insert(key.into(), v.clone());
        }
    }
    for (k, v) in normalize_online(&online_in) {
        put(&k, Some(v));
    }
    put("deletedAt", deleted_at_from_row(r));
    o
}

/* ── tasks ───────────────────────────────────────────────────────────── */

/// `taskToRow`. The deadline is two columns and neither is a timestamp:
/// the day passes through as text, the time beside it, no zone conversion.
pub fn task_to_row(t: &Obj, user_id: &str) -> Row {
    let valid_due = is_valid_date(t.get("due"));
    let due_time = t
        .get("dueTime")
        .and_then(Value::as_str)
        .filter(|s| valid_due && is_valid_time(s))
        .map_or(Value::Null, Value::from);
    let estimate = t
        .get("estimateMinutes")
        .and_then(Value::as_f64)
        .filter(|f| f.is_finite())
        .and_then(|f| classping_domain::estimate::normalize_estimate((f + 0.5).floor()))
        .map_or(Value::Null, Value::from);
    let snoozed = t
        .get("snoozedUntil")
        .filter(|v| truthy(Some(v)))
        .and_then(Value::as_f64)
        .and_then(|ms| iso_of_ms(ms as i64))
        .map_or(Value::Null, Value::from);
    Row::new()
        .opt("id", t.get("id").cloned())
        .col("user_id", user_id)
        // "" (an imported orphan) isn't a uuid: an unlinked task.
        .col("class_id", or_null_falsy(t, "classId"))
        .opt("title", t.get("title").cloned())
        .col("due", if valid_due { t["due"].clone() } else { Value::Null })
        .col("due_time", due_time)
        .opt("reminder", t.get("reminder").cloned())
        .opt("done", t.get("done").cloned())
        .col("kind", or_null(t, "kind"))
        .col("notes", or_null(t, "notes"))
        .col("subtasks", present(t, "subtasks").cloned().unwrap_or(json!([])))
        .col("estimate_minutes", estimate)
        .col(
            "remind_leads",
            json!(normalize_leads(t.get("remindLeads")).unwrap_or_default()),
        )
        .col("snoozed_until", snoozed)
        .col("repeat_rule", or_null(t, "repeat"))
        .col("repeat_until", or_null(t, "repeatUntil"))
        .col("recurrence_parent_id", or_null(t, "recurrenceParentId"))
        .col("source_feed", or_null(t, "sourceFeed"))
        .col("source_uid", or_null(t, "sourceUid"))
        .col("source_hash", or_null(t, "sourceHash"))
        .col("deleted_at", deleted_at_to_row(t))
}

/// `rowToTask`.
pub fn row_to_task(r: &Obj) -> Obj {
    let mut o = Obj::new();
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v {
            o.insert(k.into(), v);
        }
    };
    let due = r.get("due").filter(|d| is_valid_date(Some(d))).cloned();
    put("id", r.get("id").cloned());
    put(
        "classId",
        Some(present(r, "class_id").cloned().unwrap_or(json!(""))),
    );
    put("title", r.get("title").cloned());
    // A time without a day is meaningless: dropped rather than carried.
    let time = due.as_ref().and_then(|_| {
        r.get("due_time")
            .and_then(Value::as_str)
            .map(|s| s.chars().take(5).collect::<String>())
            .filter(|s| is_valid_time(s))
    });
    put("dueTime", Some(time.map_or(Value::Null, Value::from)));
    put("due", Some(due.unwrap_or(Value::Null)));
    put("reminder", r.get("reminder").cloned());
    put("done", r.get("done").cloned());
    put("kind", present(r, "kind").cloned());
    put("notes", present(r, "notes").cloned());
    put("subtasks", r.get("subtasks").filter(|s| s.is_array()).cloned());
    put(
        "estimateMinutes",
        r.get("estimate_minutes")
            .and_then(Value::as_f64)
            .and_then(|f| classping_domain::estimate::normalize_estimate((f + 0.5).floor()))
            .map(Value::from),
    );
    put(
        "remindLeads",
        normalize_leads(r.get("remind_leads")).map(|l| json!(l)),
    );
    put(
        "snoozedUntil",
        r.get("snoozed_until")
            .and_then(Value::as_str)
            .and_then(ms_of_iso)
            .filter(|ms| *ms != 0)
            .map(Value::from),
    );
    put(
        "repeat",
        r.get("repeat_rule")
            .and_then(Value::as_str)
            .filter(|s| *s == "weekly" || *s == "monthly")
            .map(Value::from),
    );
    put("repeatUntil", present(r, "repeat_until").cloned());
    put("recurrenceParentId", present(r, "recurrence_parent_id").cloned());
    put("sourceFeed", present(r, "source_feed").cloned());
    put("sourceUid", present(r, "source_uid").cloned());
    put("sourceHash", present(r, "source_hash").cloned());
    put("deletedAt", deleted_at_from_row(r));
    o
}

/* ── grades, notes, plans, study sessions ────────────────────────────── */

/// `gradeToRow`.
pub fn grade_to_row(g: &Obj, user_id: &str) -> Row {
    let date = match to_date(g.get("date")) {
        Value::Null => g.get("date").cloned(),
        d => Some(d),
    };
    Row::new()
        .opt("id", g.get("id").cloned())
        .col("user_id", user_id)
        .col("class_id", or_null_falsy(g, "classId"))
        .opt("title", g.get("title").cloned())
        .opt("score", g.get("score").cloned())
        .opt("max", g.get("max").cloned())
        .opt("weight", g.get("weight").cloned())
        .opt("date", date)
        .col("kind", or_null(g, "kind"))
        .col("deleted_at", deleted_at_to_row(g))
}

/// `rowToGrade`. Postgres `numeric` may arrive as text: `Number()` it.
pub fn row_to_grade(r: &Obj) -> Obj {
    let num = |k: &str| {
        let n = match r.get(k) {
            Some(Value::String(s)) => s.trim().parse().unwrap_or(f64::NAN),
            Some(v) => v.as_f64().unwrap_or(f64::NAN),
            None => f64::NAN,
        };
        serde_json::Number::from_f64(n).map_or(Value::Null, Value::Number)
    };
    let mut o = Obj::new();
    o.insert("id".into(), or_null(r, "id"));
    o.insert(
        "classId".into(),
        present(r, "class_id").cloned().unwrap_or(json!("")),
    );
    o.insert("title".into(), or_null(r, "title"));
    o.insert("score".into(), num("score"));
    o.insert("max".into(), num("max"));
    o.insert("weight".into(), num("weight"));
    o.insert("date".into(), or_null(r, "date"));
    if let Some(k) = present(r, "kind") {
        o.insert("kind".into(), k.clone());
    }
    if let Some(d) = deleted_at_from_row(r) {
        o.insert("deletedAt".into(), d);
    }
    o
}

/// `noteToRow`. `updatedAt` is deliberately absent: the server owns it.
pub fn note_to_row(n: &Obj, user_id: &str) -> Row {
    let date = match to_date(n.get("date")) {
        Value::Null => n.get("date").cloned(),
        d => Some(d),
    };
    Row::new()
        .opt("id", n.get("id").cloned())
        .col("user_id", user_id)
        .col("class_id", or_null_falsy(n, "classId"))
        .opt("date", date)
        .opt("title", n.get("title").cloned())
        .opt("body", n.get("body").cloned())
        .col("task_id", or_null_falsy(n, "taskId"))
        .col("deleted_at", deleted_at_to_row(n))
}

/// `rowToNote`.
pub fn row_to_note(r: &Obj) -> Obj {
    let mut o = Obj::new();
    o.insert("id".into(), or_null(r, "id"));
    o.insert(
        "classId".into(),
        present(r, "class_id").cloned().unwrap_or(json!("")),
    );
    o.insert("date".into(), or_null(r, "date"));
    o.insert("title".into(), present(r, "title").cloned().unwrap_or(json!("")));
    o.insert("body".into(), present(r, "body").cloned().unwrap_or(json!("")));
    if let Some(t) = present(r, "task_id") {
        o.insert("taskId".into(), t.clone());
    }
    let updated = r
        .get("updated_at")
        .and_then(Value::as_str)
        .and_then(ms_of_iso)
        .unwrap_or(0);
    o.insert("updatedAt".into(), json!(updated));
    if let Some(d) = deleted_at_from_row(r) {
        o.insert("deletedAt".into(), d);
    }
    o
}

/// `taskPlanToRow`.
pub fn task_plan_to_row(p: &Obj, user_id: &str) -> Row {
    Row::new()
        .opt("id", p.get("id").cloned())
        .col("user_id", user_id)
        .opt("task_id", p.get("taskId").cloned())
        .opt("date", p.get("date").cloned())
        .opt("priority", p.get("priority").cloned())
}

/// `rowToTaskPlan`.
pub fn row_to_task_plan(r: &Obj) -> Obj {
    let priority = r
        .get("priority")
        .filter(|p| [json!(1), json!(2), json!(3)].contains(p));
    let updated = r
        .get("updated_at")
        .and_then(Value::as_str)
        .and_then(ms_of_iso)
        .unwrap_or(0);
    let mut o = Obj::new();
    o.insert("id".into(), or_null(r, "id"));
    o.insert("taskId".into(), or_null(r, "task_id"));
    o.insert("date".into(), or_null(r, "date"));
    o.insert("priority".into(), priority.cloned().unwrap_or(Value::Null));
    o.insert("updatedAt".into(), json!(updated));
    o
}

/// `studySessionToRow`.
pub fn study_session_to_row(s: &Obj, user_id: &str) -> Row {
    let completed = s
        .get("completedAt")
        .and_then(Value::as_f64)
        .and_then(|ms| iso_of_ms(ms as i64))
        .map_or(Value::Null, Value::from);
    Row::new()
        .opt("id", s.get("id").cloned())
        .col("user_id", user_id)
        .opt("task_id", s.get("taskId").cloned())
        .opt("class_id", s.get("classId").cloned())
        .opt("minutes", s.get("minutes").cloned())
        .col("completed_at", completed)
        .opt("mode", s.get("mode").cloned())
}

/// `rowToStudySession`.
pub fn row_to_study_session(r: &Obj) -> Obj {
    let completed = r
        .get("completed_at")
        .and_then(Value::as_str)
        .and_then(ms_of_iso)
        .unwrap_or(0);
    let mode = if r.get("mode") == Some(&json!("pomodoro")) {
        "pomodoro"
    } else {
        "timer"
    };
    // `Number(r.minutes)`: numeric text becomes a number, no rounding.
    let minutes = match r.get("minutes") {
        Some(Value::Number(n)) => Value::Number(n.clone()),
        Some(Value::String(t)) => t
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map_or(Value::Null, Value::Number),
        _ => Value::Null,
    };
    let mut o = Obj::new();
    o.insert("id".into(), or_null(r, "id"));
    o.insert("taskId".into(), or_null(r, "task_id"));
    o.insert("classId".into(), or_null(r, "class_id"));
    o.insert("minutes".into(), minutes);
    o.insert("completedAt".into(), json!(completed));
    o.insert("mode".into(), json!(mode));
    o
}

/* ── profile and game state ──────────────────────────────────────────── */

/// `profileToRow`.
pub fn profile_to_row(p: &Obj, user_id: &str) -> Row {
    let quiet = normalize_quiet_hours(p.get("quietHours"));
    let scale = p
        .get("customScale")
        .and_then(normalize_scale)
        .map(|bands| {
            json!(
                bands
                    .iter()
                    .map(|b| json!({"letter": b.letter, "min": b.min, "points": b.points}))
                    .collect::<Vec<_>>()
            )
        })
        .unwrap_or(json!([]));
    let read_at = classping_domain::pings::normalize_pings_read_at(p.get("pingsReadAt"))
        .and_then(iso_of_ms)
        .map_or(Value::Null, Value::from);
    Row::new()
        .col("user_id", user_id)
        .opt("username", p.get("username").cloned())
        .col("avatar_url", or_null(p, "avatarUrl"))
        .opt("theme", p.get("theme").cloned())
        .col(
            "accent",
            if p.get("accent") == Some(&json!("ocean")) {
                "ocean"
            } else {
                "babypink"
            },
        )
        // A legacy column kept compatible; surfaces no longer vary.
        .col("style", "soft")
        .col("post_class_nudge", p.get("postClassNudge") != Some(&json!(false)))
        .col("quiet_start", quiet.map_or(Value::Null, |q| json!(q.0)))
        .col("quiet_end", quiet.map_or(Value::Null, |q| json!(q.1)))
        .col("finals_date", to_date(p.get("finalsDate")))
        .col("grade_scale", or_null(p, "gradeScale"))
        .col("term_start", to_date(p.get("termStart")))
        .col("term_end", to_date(p.get("termEnd")))
        .col("term_name", or_null(p, "termName"))
        .col("term_setup_prompted", truthy(p.get("termSetupPrompted")))
        .col("import_feeds", normalize_feeds(p.get("feeds")))
        .col("custom_scale", scale)
        .col("quotes", normalize_quotes(p.get("quotes")))
        .col(
            "attention_days",
            if p.get("attentionDays") == Some(&json!(4)) {
                4
            } else {
                3
            },
        )
        .col("pings_read_at", read_at)
}

/// `rowToProfile`: a partial profile in the web's shape (keys the web
/// leaves undefined are left out), to lay over the current one.
pub fn row_to_profile(r: &Obj) -> Obj {
    let mut o = Obj::new();
    let mut put = |k: &str, v: Option<Value>| {
        if let Some(v) = v {
            o.insert(k.into(), v);
        }
    };
    put("username", r.get("username").cloned());
    put("avatarUrl", r.get("avatar_url").cloned());
    put(
        "theme",
        Some(json!(if r.get("theme") == Some(&json!("dark")) {
            "dark"
        } else {
            "light"
        })),
    );
    put(
        "accent",
        Some(json!(if r.get("accent") == Some(&json!("ocean")) {
            "ocean"
        } else {
            "babypink"
        })),
    );
    put("postClassNudge", r.get("post_class_nudge").cloned());
    let quiet_in = json!({"start": r.get("quiet_start"), "end": r.get("quiet_end")});
    put(
        "quietHours",
        Some(
            normalize_quiet_hours(Some(&quiet_in))
                .map_or(Value::Null, |(s, e)| json!({"start": s, "end": e})),
        ),
    );
    put("finalsDate", r.get("finals_date").cloned());
    put("gradeScale", present(r, "grade_scale").cloned());
    put("termStart", r.get("term_start").cloned());
    put("termEnd", r.get("term_end").cloned());
    put("termName", present(r, "term_name").cloned());
    put("termSetupPrompted", r.get("term_setup_prompted").cloned());
    put("feeds", Some(normalize_feeds(r.get("import_feeds"))));
    put(
        "customScale",
        r.get("custom_scale").and_then(normalize_scale).map(|bands| {
            json!(
                bands
                    .iter()
                    .map(|b| json!({"letter": b.letter, "min": b.min, "points": b.points}))
                    .collect::<Vec<_>>()
            )
        }),
    );
    put("quotes", Some(normalize_quotes(r.get("quotes"))));
    put(
        "attentionDays",
        Some(json!(if r.get("attention_days") == Some(&json!(4)) {
            4
        } else {
            3
        })),
    );
    put(
        "pingsReadAt",
        r.get("pings_read_at")
            .and_then(Value::as_str)
            .and_then(ms_of_iso)
            .filter(|ms| *ms > 0)
            .map(Value::from),
    );
    o
}

/// `gameStateToRow`.
pub fn game_state_to_row(progress: &Obj, user_id: &str) -> Row {
    let pick = |k: &str| progress.get(k).cloned();
    let mut data = Obj::new();
    for k in ["trophies", "xp", "pet", "boss"] {
        if let Some(v) = pick(k) {
            data.insert(k.into(), v);
        }
    }
    Row::new()
        .col("user_id", user_id)
        .col("data", Value::Object(data))
}

/// Which mapper writes a table's rows, for the column-contract test.
pub fn columns_of(table: &str) -> &'static [&'static str] {
    columns::table_columns(table).unwrap_or(&[])
}

impl Row {
    /// Append a column only when the value exists: a JavaScript property
    /// set to `undefined` is left out of the JSON entirely.
    pub fn opt(self, name: &str, value: Option<Value>) -> Self {
        match value {
            Some(v) => self.col(name, v),
            None => self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Golden rows from the web's own mapper (`lib/supabase/map.ts`, built
    /// and run by Node): the same items must give the same row text.
    #[test]
    fn rows_match_the_web_mapper_byte_for_byte() {
        let raw = include_str!("../../../tests/fixtures/sync-rows.json");
        let cases: Value = serde_json::from_str(raw).unwrap();
        let mut checked = 0;
        for case in cases.as_array().unwrap() {
            let kind = case["kind"].as_str().unwrap();
            let item = case["item"].as_object().unwrap();
            let row = match kind {
                "class" => class_to_row(item, "user_1"),
                "task" => task_to_row(item, "user_1"),
                "grade" => grade_to_row(item, "user_1"),
                "note" => note_to_row(item, "user_1"),
                "plan" => task_plan_to_row(item, "user_1"),
                "session" => study_session_to_row(item, "user_1"),
                "profile" => profile_to_row(item, "user_1"),
                other => panic!("unknown kind {other}"),
            };
            // Same columns in the same order, and the same values. Nested
            // objects (subtasks, meetings) are compared by value: the desktop
            // writes their keys sorted, and only compares its own hashes.
            let web: Value = serde_json::from_str(case["rowJson"].as_str().unwrap()).unwrap();
            let web_keys: Vec<_> = case["keys"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let keys: Vec<_> = row.0.iter().map(|(k, _)| k.as_str()).collect();
            assert_eq!(keys, web_keys, "{kind} {}: columns", case["name"]);
            // Parsed back from the written text, so 90.0 and 90 compare equal
            // the way they hash equal.
            let ours: Value = serde_json::from_str(&row.to_json()).unwrap();
            assert_eq!(ours, web, "{kind} {}: values", case["name"]);
            checked += 1;
        }
        assert!(checked >= 10);
    }

    /// And back: what the web's `rowTo*` makes of the same rows.
    #[test]
    fn items_match_the_web_reader() {
        let raw = include_str!("../../../tests/fixtures/sync-rows.json");
        let cases: Value = serde_json::from_str(raw).unwrap();
        for case in cases.as_array().unwrap() {
            let Some(expected) = case.get("back") else {
                continue;
            };
            // Rows read back carry the server's `updated_at` when the web case
            // gave one (`backRow`); otherwise the row the mapper wrote.
            let row: Obj = match case.get("backRow") {
                Some(r) => r.as_object().unwrap().clone(),
                None => serde_json::from_str(case["rowJson"].as_str().unwrap()).unwrap(),
            };
            let item = match case["kind"].as_str().unwrap() {
                "class" => row_to_class(&row),
                "task" => row_to_task(&row),
                "grade" => row_to_grade(&row),
                "note" => row_to_note(&row),
                "plan" => row_to_task_plan(&row),
                "session" => row_to_study_session(&row),
                _ => continue,
            };
            assert_eq!(&Value::Object(item), expected, "{}", case["name"]);
        }
    }

    #[test]
    fn every_mapper_writes_exactly_its_declared_columns() {
        let empty = Obj::from_iter([("id".to_string(), json!("x"))]);
        for (table, row) in [
            ("classes", class_to_row(&empty, "u")),
            ("tasks", task_to_row(&empty, "u")),
            ("grades", grade_to_row(&empty, "u")),
            ("notes", note_to_row(&empty, "u")),
            ("profiles", profile_to_row(&empty, "u")),
            ("game_state", game_state_to_row(&empty, "u")),
        ] {
            let keys: Vec<_> = row.0.iter().map(|(k, _)| k.as_str()).collect();
            let declared: Vec<_> = columns_of(table)
                .iter()
                .copied()
                .filter(|c| keys.contains(c))
                .collect();
            assert_eq!(keys, declared, "{table}: undeclared or out-of-order column");
        }
    }

    #[test]
    fn instants_round_trip_through_postgres_text() {
        assert_eq!(
            iso_of_ms(1_763_553_600_000).as_deref(),
            Some("2025-11-19T12:00:00.000Z")
        );
        for text in [
            "2025-11-19T12:00:00+00:00",
            "2025-11-19 12:00:00.000+00",
            "2025-11-19T12:00:00.000Z",
        ] {
            assert_eq!(ms_of_iso(text), Some(1_763_553_600_000), "{text}");
        }
        assert_eq!(ms_of_iso("nope"), None);
    }
}
