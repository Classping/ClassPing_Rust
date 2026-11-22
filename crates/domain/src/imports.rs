//! School calendar and schedule import.
//!
//! Web contract: `lib/ics-import.ts`, `lib/csv-import.ts`, and `lib/feeds.ts`
//! with their tests. Parsing is pure: callers provide `now`, review the
//! candidates, then decide what reaches storage.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::backup::{class_from_json, task_from_json};
use crate::{ClassItem, DayIndex, SubjectColor, TaskItem, TaskKind};

pub const MAX_IMPORT_ITEMS: usize = 200;
pub const FREE_CLASS_LIMIT: usize = 5;
pub const MAX_FEEDS: usize = 5;

const COLORS: [SubjectColor; 6] = [
    SubjectColor::Indigo,
    SubjectColor::Coral,
    SubjectColor::Teal,
    SubjectColor::Amber,
    SubjectColor::Violet,
    SubjectColor::Ocean,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TermDateSuggestion {
    pub start: String,
    pub end: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportResult {
    pub classes: Vec<ClassItem>,
    pub tasks: Vec<TaskItem>,
    pub skipped: usize,
    pub cancelled: Vec<String>,
    pub term: Option<TermDateSuggestion>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImportPlan {
    pub classes: Vec<ClassItem>,
    pub tasks: Vec<TaskItem>,
    pub held_back: usize,
    pub room: Option<usize>,
    pub total: usize,
}

pub fn plan_import(found: &ImportResult, existing_classes: usize, is_pro: bool) -> ImportPlan {
    let room = if is_pro {
        usize::MAX
    } else {
        FREE_CLASS_LIMIT.saturating_sub(existing_classes)
    };
    let classes = found.classes.iter().take(room).cloned().collect::<Vec<_>>();
    ImportPlan {
        held_back: found.classes.len().saturating_sub(classes.len()),
        total: classes.len() + found.tasks.len(),
        classes,
        tasks: found.tasks.clone(),
        room: (!is_pro).then_some(room),
    }
}

#[derive(Debug, Clone)]
struct RawProp {
    name: String,
    params: BTreeMap<String, String>,
    value: String,
}

#[derive(Debug, Clone, Copy)]
struct ParsedDate {
    date: NaiveDate,
    time: NaiveTime,
    all_day: bool,
}

impl ParsedDate {
    fn at(self) -> NaiveDateTime {
        self.date.and_time(self.time)
    }

    fn mins(self) -> u16 {
        (self.time.hour() * 60 + self.time.minute()) as u16
    }
}

fn unescape_ics(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push('\n'),
            Some(escaped @ (',' | ';' | '\\')) => out.push(escaped),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

fn unfold(ics: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in ics.replace("\r\n", "\n").split('\n') {
        if (line.starts_with(' ') || line.starts_with('\t')) && !out.is_empty() {
            out.last_mut().expect("checked above").push_str(&line[1..]);
        } else {
            out.push(line.trim_end_matches('\r').to_owned());
        }
    }
    out
}

fn parse_prop(line: &str) -> Option<RawProp> {
    let (head, value) = line.split_once(':')?;
    let mut parts = head.split(';');
    let name = parts.next()?.to_ascii_uppercase();
    let params = parts
        .filter_map(|part| part.split_once('='))
        .map(|(key, value)| (key.to_ascii_uppercase(), value.to_owned()))
        .collect();
    Some(RawProp {
        name,
        params,
        value: value.to_owned(),
    })
}

fn digits(value: &str, from: usize, to: usize) -> Option<u32> {
    value.get(from..to)?.parse().ok()
}

fn parse_ics_date(prop: &RawProp) -> Option<ParsedDate> {
    let value = prop.value.trim();
    let date = NaiveDate::from_ymd_opt(
        digits(value, 0, 4)? as i32,
        digits(value, 4, 6)?,
        digits(value, 6, 8)?,
    )?;
    let all_day = value.len() == 8 || prop.params.get("VALUE").is_some_and(|v| v == "DATE");
    let time = if all_day {
        NaiveTime::MIN
    } else {
        if value.get(8..9)? != "T" {
            return None;
        }
        NaiveTime::from_hms_opt(
            digits(value, 9, 11)?,
            digits(value, 11, 13)?,
            digits(value, 13, 15)?,
        )?
    };
    Some(ParsedDate { date, time, all_day })
}

fn prop<'a>(props: &'a [RawProp], name: &str) -> Option<&'a RawProp> {
    props.iter().find(|prop| prop.name == name)
}

fn recurrence_until(rule: &str) -> Option<NaiveDate> {
    let value = rule.split(';').find_map(|part| {
        part.strip_prefix("UNTIL=")
            .or_else(|| part.strip_prefix("until="))
    })?;
    parse_ics_date(&RawProp {
        name: "UNTIL".into(),
        params: BTreeMap::new(),
        value: value.into(),
    })
    .map(|parsed| parsed.date)
}

fn recurring_days(rule: &str, start: ParsedDate) -> Vec<DayIndex> {
    let byday = rule
        .split(';')
        .find_map(|part| {
            part.split_once('=')
                .filter(|(key, _)| key.eq_ignore_ascii_case("BYDAY"))
        })
        .map(|(_, value)| value);
    let mut days = BTreeSet::new();
    if let Some(byday) = byday {
        for token in byday.split(',') {
            let code = token
                .trim_start_matches(['+', '-'])
                .trim_start_matches(|c: char| c.is_ascii_digit());
            let value = match code.to_ascii_uppercase().as_str() {
                "MO" => Some(0),
                "TU" => Some(1),
                "WE" => Some(2),
                "TH" => Some(3),
                "FR" => Some(4),
                "SA" => Some(5),
                "SU" => Some(6),
                _ => None,
            };
            if let Some(day) = value.and_then(DayIndex::new) {
                days.insert(day);
            }
        }
    } else {
        days.insert(DayIndex::of(start.date));
    }
    days.into_iter().collect()
}

fn short_name(name: &str) -> String {
    name.split_whitespace()
        .next()
        .unwrap_or("Class")
        .chars()
        .take(5)
        .collect()
}

fn source_uid(extra: &mut BTreeMap<String, Value>, uid: &str) {
    if !uid.is_empty() {
        extra.insert("sourceUid".into(), json!(uid));
    }
}

fn is_exam(title: &str) -> bool {
    title.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(
            word.to_ascii_lowercase().as_str(),
            "exam" | "midterm" | "final" | "test" | "quiz"
        )
    })
}

fn parse_event(
    props: &[RawProp],
    now: NaiveDateTime,
    result: &mut ImportResult,
    color_index: &mut usize,
    first_recurring: &mut Option<NaiveDate>,
    latest: &mut Option<NaiveDate>,
) {
    let uid = prop(props, "UID").map_or("", |p| p.value.trim());
    if prop(props, "STATUS").is_some_and(|p| p.value.trim().eq_ignore_ascii_case("CANCELLED")) {
        if !uid.is_empty() && !result.cancelled.iter().any(|seen| seen == uid) {
            result.cancelled.push(uid.into());
        }
        result.skipped += 1;
        return;
    }
    if prop(props, "RECURRENCE-ID").is_some() {
        result.skipped += 1;
        return;
    }
    let Some(summary) = prop(props, "SUMMARY") else {
        result.skipped += 1;
        return;
    };
    let Some(start) = prop(props, "DTSTART").and_then(parse_ics_date) else {
        result.skipped += 1;
        return;
    };
    let title = unescape_ics(&summary.value).trim().to_owned();
    if title.is_empty() {
        result.skipped += 1;
        return;
    }
    let rule = prop(props, "RRULE").map_or("", |p| p.value.as_str());
    let weekly = rule
        .split(';')
        .any(|part| part.eq_ignore_ascii_case("FREQ=WEEKLY"));
    if weekly && !start.all_day {
        let days = recurring_days(rule, start);
        if days.is_empty() {
            result.skipped += 1;
            return;
        }
        let end = prop(props, "DTEND").and_then(parse_ics_date);
        let end_mins = end
            .map(ParsedDate::mins)
            .filter(|end| *end > start.mins())
            .unwrap_or_else(|| start.mins() + 60);
        let mut class = ClassItem::new("", &title);
        class.short = short_name(&title);
        class.color = COLORS[*color_index % COLORS.len()];
        *color_index += 1;
        class.days = days;
        class.start = start.mins();
        class.end = end_mins;
        class.room = prop(props, "LOCATION")
            .map(|p| unescape_ics(&p.value).trim().to_owned())
            .filter(|value| !value.is_empty());
        class.remind_before = 15;
        class.extra.insert("alarm".into(), json!(true));
        source_uid(&mut class.extra, uid);
        result.classes.push(class);
        *first_recurring = Some(first_recurring.map_or(start.date, |date| date.min(start.date)));
        if let Some(until) = recurrence_until(rule) {
            *latest = Some(latest.map_or(until, |date| date.max(until)));
        }
        return;
    }
    if start.at() < now - Duration::days(1) {
        result.skipped += 1;
        return;
    }
    let mut task = TaskItem::new("", &title);
    task.due = Some(start.date);
    task.due_time = (!start.all_day).then_some(start.time);
    task.kind = if is_exam(&title) {
        TaskKind::Exam
    } else {
        TaskKind::Assignment
    };
    task.extra.insert("reminder".into(), json!(true));
    source_uid(&mut task.extra, uid);
    result.tasks.push(task);
    let event_end = prop(props, "DTEND")
        .and_then(parse_ics_date)
        .map(|value| value.date);
    for candidate in [Some(start.date), event_end].into_iter().flatten() {
        *latest = Some(latest.map_or(candidate, |date| date.max(candidate)));
    }
}

pub fn parse_ics(ics: &str, now: NaiveDateTime, limit: usize) -> ImportResult {
    let mut result = ImportResult::default();
    let mut in_event = false;
    let mut props = Vec::new();
    let mut color_index = 0;
    let mut first_recurring = None;
    let mut latest = None;
    for line in unfold(ics) {
        match line.as_str() {
            "BEGIN:VEVENT" => {
                in_event = true;
                props.clear();
            }
            "END:VEVENT" => {
                in_event = false;
                if result.classes.len() + result.tasks.len() < limit {
                    parse_event(
                        &props,
                        now,
                        &mut result,
                        &mut color_index,
                        &mut first_recurring,
                        &mut latest,
                    );
                }
            }
            _ if in_event => {
                if let Some(parsed) = parse_prop(&line) {
                    props.push(parsed);
                }
            }
            _ => {}
        }
    }
    result.term = first_recurring.map(|start| TermDateSuggestion {
        start: start.to_string(),
        end: latest.filter(|end| *end >= start).map(|end| end.to_string()),
    });
    result
}

pub fn parse_ics_default(ics: &str, now: NaiveDateTime) -> ImportResult {
    parse_ics(ics, now, MAX_IMPORT_ITEMS)
}

/// Read the JSON shape returned by `app/api/import/*`. Unknown fields stay in
/// each item's `extra`, so the server can add fields without an app release.
pub fn import_result_from_json(value: &Value) -> Result<ImportResult, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "The import response isn't an object.".to_string())?;
    let classes = object
        .get("classes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(class_from_json)
        .collect::<Result<Vec<_>, _>>()?;
    let tasks = object
        .get("tasks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .map(task_from_json)
        .collect();
    let cancelled = object
        .get("cancelled")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let term = object.get("term").and_then(Value::as_object).and_then(|term| {
        Some(TermDateSuggestion {
            start: term.get("start")?.as_str()?.into(),
            end: term.get("end").and_then(Value::as_str).map(str::to_owned),
        })
    });
    Ok(ImportResult {
        classes,
        tasks,
        skipped: object.get("skipped").and_then(Value::as_u64).unwrap_or(0) as usize,
        cancelled,
        term,
    })
}

pub fn parse_rows(csv: &str, delimiter: char, strict: bool) -> Result<Vec<Vec<String>>, String> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut value = String::new();
    let mut quoted = false;
    let mut chars = csv.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if quoted && chars.peek() == Some(&'"') {
                value.push('"');
                chars.next();
            } else {
                quoted = !quoted;
            }
        } else if ch == delimiter && !quoted {
            row.push(value.trim().to_owned());
            value.clear();
        } else if matches!(ch, '\n' | '\r') && !quoted {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(value.trim().to_owned());
            value.clear();
            if row.iter().any(|value| !value.is_empty()) {
                rows.push(std::mem::take(&mut row));
            } else {
                row.clear();
            }
        } else {
            value.push(ch);
        }
    }
    if strict && quoted {
        return Err(
            "The table has an unfinished quoted cell. Close its quotation mark and try again.".into(),
        );
    }
    row.push(value.trim().to_owned());
    if row.iter().any(|value| !value.is_empty()) {
        rows.push(row);
    }
    Ok(rows)
}

pub fn normalized_header(value: &str) -> String {
    value
        .trim_start_matches('\u{feff}')
        .trim()
        .to_ascii_lowercase()
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_days(value: &str) -> Vec<DayIndex> {
    fn direct(token: &str) -> Option<u8> {
        match token {
            "m" | "mo" | "mon" | "monday" => Some(0),
            "t" | "tu" | "tue" | "tues" | "tuesday" => Some(1),
            "w" | "we" | "wed" | "wednesday" => Some(2),
            "r" | "th" | "thu" | "thur" | "thurs" | "thursday" => Some(3),
            "f" | "fr" | "fri" | "friday" => Some(4),
            "sa" | "sat" | "saturday" => Some(5),
            "su" | "sun" | "sunday" => Some(6),
            _ => None,
        }
    }
    let mut days = BTreeSet::new();
    for token in value
        .to_ascii_lowercase()
        .replace('.', "")
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '/' | '&'))
        .filter(|token| !token.is_empty())
    {
        if let Some(day) = direct(token).and_then(DayIndex::new) {
            days.insert(day);
            continue;
        }
        let compact = token.replace("th", "r");
        if compact
            .chars()
            .all(|ch| matches!(ch, 'm' | 't' | 'w' | 'r' | 'f'))
        {
            for ch in compact.chars() {
                if let Some(day) = direct(&ch.to_string()).and_then(DayIndex::new) {
                    days.insert(day);
                }
            }
        }
    }
    days.into_iter().collect()
}

pub fn parse_time(value: &str) -> Option<u16> {
    let compact = value.trim().to_ascii_lowercase().replace('.', "");
    let (clock, suffix) = if let Some(clock) = compact.strip_suffix("am") {
        (clock.trim(), Some('a'))
    } else if let Some(clock) = compact.strip_suffix("pm") {
        (clock.trim(), Some('p'))
    } else if let Some(clock) = compact.strip_suffix('a') {
        (clock.trim(), Some('a'))
    } else if let Some(clock) = compact.strip_suffix('p') {
        (clock.trim(), Some('p'))
    } else {
        (compact.as_str(), None)
    };
    let mut parts = clock.split(':');
    let mut hour: u16 = parts.next()?.parse().ok()?;
    let minute: u16 = parts.next().unwrap_or("0").parse().ok()?;
    if parts.next().is_some() || minute > 59 {
        return None;
    }
    match suffix {
        Some(_) if !(1..=12).contains(&hour) => return None,
        Some('p') if hour != 12 => hour += 12,
        Some('a') if hour == 12 => hour = 0,
        None if hour > 23 => return None,
        _ => {}
    }
    Some(hour * 60 + minute)
}

fn parse_csv_date(value: &str) -> Option<NaiveDate> {
    let value = value.trim();
    if let Ok(date) = NaiveDate::parse_from_str(value, "%Y-%m-%d") {
        return Some(date);
    }
    NaiveDate::parse_from_str(value, "%m/%d/%Y").ok()
}

pub(crate) fn aliases(field: &str) -> &'static [&'static str] {
    match field {
        "name" => &[
            "course",
            "course name",
            "course title",
            "class",
            "class name",
            "title",
        ],
        "days" => &["days", "meeting days", "meeting day", "day"],
        "start" => &["start", "start time", "meeting start", "class start"],
        "end" => &["end", "end time", "meeting end", "class end"],
        "room" => &["room", "location", "meeting location"],
        "instructor" => &["instructor", "teacher", "professor", "faculty"],
        "credits" => &["credits", "credit", "credit hours", "units"],
        "termStart" => &["semester start", "term start", "semester begins", "term begins"],
        "termEnd" => &["semester end", "term end", "semester ends", "term ends"],
        _ => &[],
    }
}

fn csv_value<'a>(row: &'a [String], columns: &BTreeMap<String, usize>, field: &str) -> &'a str {
    aliases(field)
        .iter()
        .find_map(|alias| columns.get(*alias).and_then(|index| row.get(*index)))
        .map_or("", String::as_str)
        .trim()
}

pub fn parse_csv_schedule(csv: &str, limit: usize) -> ImportResult {
    let Ok(rows) = parse_rows(csv, ',', false) else {
        return ImportResult::default();
    };
    if rows.len() < 2 {
        return ImportResult::default();
    }
    let columns = rows[0]
        .iter()
        .enumerate()
        .map(|(index, header)| (normalized_header(header), index))
        .collect::<BTreeMap<_, _>>();
    let mut result = ImportResult::default();
    for row in &rows[1..] {
        if result.classes.len() >= limit {
            break;
        }
        let name = csv_value(row, &columns, "name");
        let days = parse_days(csv_value(row, &columns, "days"));
        let start = parse_time(csv_value(row, &columns, "start"));
        let end = parse_time(csv_value(row, &columns, "end"));
        let (Some(start), Some(end)) = (start, end) else {
            result.skipped += 1;
            continue;
        };
        if name.is_empty() || days.is_empty() || end <= start {
            result.skipped += 1;
            continue;
        }
        let mut class = ClassItem::new("", name);
        class.short = short_name(name);
        class.color = COLORS[result.classes.len() % COLORS.len()];
        class.days = days;
        class.start = start;
        class.end = end;
        class.remind_before = 15;
        class.room = (!csv_value(row, &columns, "room").is_empty())
            .then(|| csv_value(row, &columns, "room").to_owned());
        class.extra.insert("alarm".into(), json!(true));
        let instructor = csv_value(row, &columns, "instructor");
        if !instructor.is_empty() {
            class.extra.insert("instructor".into(), json!(instructor));
        }
        if let Ok(credits) = csv_value(row, &columns, "credits").parse::<f64>()
            && credits.is_finite()
            && credits > 0.0
        {
            class.extra.insert("credits".into(), json!(credits));
        }
        result.classes.push(class);
    }
    let start = parse_csv_date(csv_value(&rows[1], &columns, "termStart"));
    result.term = start.map(|start| TermDateSuggestion {
        start: start.to_string(),
        end: parse_csv_date(csv_value(&rows[1], &columns, "termEnd")).map(|date| date.to_string()),
    });
    result
}

pub fn parse_csv_default(csv: &str) -> ImportResult {
    parse_csv_schedule(csv, MAX_IMPORT_ITEMS)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedFeed {
    pub id: String,
    pub url: String,
    pub label: String,
    pub last_synced_at: i64,
}

pub fn feed_label_from_url(raw: &str) -> String {
    url::Url::parse(raw)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_start_matches("www.").to_owned())
        })
        .filter(|host| !host.is_empty())
        .unwrap_or_else(|| "Calendar feed".into())
}

pub fn normalize_feeds(raw: &Value) -> Vec<SavedFeed> {
    let Some(values) = raw.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for value in values {
        let Some(obj) = value.as_object() else { continue };
        let Some(id) = obj.get("id").and_then(Value::as_str).filter(|id| !id.is_empty()) else {
            continue;
        };
        let Some(url) = obj.get("url").and_then(Value::as_str).filter(|url| {
            url.to_ascii_lowercase().starts_with("http://")
                || url.to_ascii_lowercase().starts_with("https://")
        }) else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        let label = obj
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(|label| label.chars().take(60).collect())
            .unwrap_or_else(|| feed_label_from_url(url));
        out.push(SavedFeed {
            id: id.into(),
            url: url.into(),
            label,
            last_synced_at: obj.get("lastSyncedAt").and_then(Value::as_i64).unwrap_or(0),
        });
        if out.len() >= MAX_FEEDS {
            break;
        }
    }
    out
}

pub fn feeds_value(feeds: &[SavedFeed]) -> Value {
    serde_json::to_value(feeds).unwrap_or_else(|_| Value::Array(Vec::new()))
}

pub fn upsert_feed(feeds: &[SavedFeed], feed: SavedFeed) -> Vec<SavedFeed> {
    if let Some(index) = feeds
        .iter()
        .position(|item| item.url == feed.url || item.id == feed.id)
    {
        let mut next = feeds.to_vec();
        let id = next[index].id.clone();
        next[index] = SavedFeed { id, ..feed };
        next
    } else if feeds.len() < MAX_FEEDS {
        feeds.iter().cloned().chain([feed]).collect()
    } else {
        feeds.to_vec()
    }
}

pub fn remove_feed(feeds: &[SavedFeed], id: &str) -> Vec<SavedFeed> {
    feeds.iter().filter(|feed| feed.id != id).cloned().collect()
}

pub fn mark_synced(feeds: &[SavedFeed], id: &str, at: i64) -> Vec<SavedFeed> {
    feeds
        .iter()
        .cloned()
        .map(|mut feed| {
            if feed.id == id {
                feed.last_synced_at = at;
            }
            feed
        })
        .collect()
}

pub fn last_synced_label(feed: &SavedFeed, now_ms: i64) -> String {
    if feed.last_synced_at == 0 {
        return "Never refreshed".into();
    }
    let days = (now_ms - feed.last_synced_at).div_euclid(86_400_000);
    match days {
        ..=0 => "Refreshed today".into(),
        1 => "Refreshed yesterday".into(),
        2..=29 => format!("Refreshed {days} days ago"),
        _ => "Refreshed over a month ago".into(),
    }
}

/// Give every imported row a fresh id, like the web's `importItems`.
///
/// Parsed ids are only placeholders, so two imports of the same file never
/// collide. An imported assignment usually names no class (LMS feeds keep
/// them in separate calendars), so it falls back to the first imported class
/// and still gets a colour and a home.
pub fn with_fresh_ids(
    classes: &[ClassItem],
    tasks: &[TaskItem],
    mut new_id: impl FnMut() -> String,
) -> (Vec<ClassItem>, Vec<TaskItem>) {
    let classes: Vec<ClassItem> = classes
        .iter()
        .cloned()
        .map(|mut class| {
            class.id = new_id();
            class
        })
        .collect();
    let fallback = classes.first().map(|class| class.id.clone()).unwrap_or_default();
    let tasks = tasks
        .iter()
        .cloned()
        .map(|mut task| {
            task.id = new_id();
            if task.class_id.is_empty() {
                task.class_id.clone_from(&fallback);
            }
            task
        })
        .collect();
    (classes, tasks)
}

/// Whether to offer the calendar's semester dates. The web only asks a
/// student who has set no term yet, so an import never overwrites one.
pub fn should_offer_term(profile: &crate::Profile, suggestion: Option<&TermDateSuggestion>) -> bool {
    suggestion.is_some_and(|term| NaiveDate::parse_from_str(&term.start, "%Y-%m-%d").is_ok())
        && profile.term_start.is_none()
        && profile.term_end.is_none()
}

/// The profile with the suggested term dates filled in. An unreadable or
/// backwards end date is dropped rather than saved.
pub fn apply_term(profile: &crate::Profile, term: &TermDateSuggestion) -> crate::Profile {
    let mut next = profile.clone();
    let parse = |value: &str| NaiveDate::parse_from_str(value, "%Y-%m-%d").ok();
    if let Some(start) = parse(&term.start) {
        next.term_start = Some(start);
        next.term_end = term.end.as_deref().and_then(parse).filter(|end| *end >= start);
    }
    next
}

/// The profile's saved feeds, read from its portable `feeds` key.
pub fn profile_feeds(profile: &crate::Profile) -> Vec<SavedFeed> {
    profile
        .extra
        .get("feeds")
        .map(normalize_feeds)
        .unwrap_or_default()
}

/// The profile with `feeds` replaced.
pub fn with_feeds(profile: &crate::Profile, feeds: &[SavedFeed]) -> crate::Profile {
    let mut next = profile.clone();
    next.extra.insert("feeds".into(), feeds_value(feeds));
    next
}

pub fn extra_string<'a>(extra: &'a BTreeMap<String, Value>, key: &str) -> Option<&'a str> {
    extra.get(key).and_then(Value::as_str)
}

pub fn set_extra(obj: &mut BTreeMap<String, Value>, values: Map<String, Value>) {
    obj.extend(values);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(value: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S").unwrap()
    }

    fn calendar(events: &[&str]) -> String {
        format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{}\r\nEND:VCALENDAR",
            events.join("\r\n")
        )
    }

    fn event(lines: &[&str]) -> String {
        format!("BEGIN:VEVENT\r\n{}\r\nEND:VEVENT", lines.join("\r\n"))
    }

    #[test]
    fn weekly_ics_becomes_a_class_and_one_off_becomes_a_task() {
        let recurring = event(&[
            "UID:chem@school",
            "SUMMARY:Organic Chemistry",
            "DTSTART:20260810T100000",
            "DTEND:20260810T112000",
            "RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR;UNTIL=20261218T235959",
            "LOCATION:Science\\, 204",
        ]);
        let task = event(&["SUMMARY:Final Exam", "DTSTART:20260812T235900"]);
        let result = parse_ics_default(&calendar(&[&recurring, &task]), at("2026-08-10T08:00:00"));
        assert_eq!(
            result.classes[0]
                .days
                .iter()
                .map(|day| day.get())
                .collect::<Vec<_>>(),
            [0, 2, 4]
        );
        assert_eq!((result.classes[0].start, result.classes[0].end), (600, 680));
        assert_eq!(result.classes[0].room.as_deref(), Some("Science, 204"));
        assert_eq!(
            extra_string(&result.classes[0].extra, "sourceUid"),
            Some("chem@school")
        );
        assert_eq!(result.tasks[0].kind, TaskKind::Exam);
        assert_eq!(result.tasks[0].due_time, NaiveTime::from_hms_opt(23, 59, 0));
        assert_eq!(
            result.term,
            Some(TermDateSuggestion {
                start: "2026-08-10".into(),
                end: Some("2026-12-18".into())
            })
        );
    }

    #[test]
    fn ics_ports_robustness_cancellation_override_and_limit_cases() {
        let moved = event(&[
            "UID:lecture",
            "RECURRENCE-ID:20260817T090000",
            "SUMMARY:Physics",
            "DTSTART:20260817T110000",
        ]);
        let cancelled = event(&[
            "UID:gone",
            "STATUS:CANCELLED",
            "SUMMARY:Gone",
            "DTSTART:20260901T090000",
        ]);
        let all_day = event(&["SUMMARY:Reading due", "DTSTART;VALUE=DATE:20260812"]);
        let folded = "BEGIN:VEVENT\r\nSUMMARY:A very long name\r\n across lines\r\nDTSTART:20260810T090000\r\nRRULE:FREQ=WEEKLY;BYDAY=2MO,3WE\r\nEND:VEVENT";
        let result = parse_ics(
            &calendar(&[&moved, &cancelled, &all_day, folded]),
            at("2026-08-10T08:00:00"),
            2,
        );
        assert_eq!(result.tasks[0].due_time, None);
        assert_eq!(result.classes[0].name, "A very long nameacross lines");
        assert_eq!(
            result.classes[0]
                .days
                .iter()
                .map(|day| day.get())
                .collect::<Vec<_>>(),
            [0, 2]
        );
        assert_eq!(result.cancelled, ["gone"]);
        assert_eq!(result.skipped, 2);
    }

    #[test]
    fn csv_handles_quotes_compact_days_and_term_dates() {
        let csv = "Course,Days,Start,End,Room,Instructor,Credits,Semester Start,Semester End\nOrganic Chemistry,\"Mon, Wed, Fri\",9:00 AM,10:15 AM,\"Science, 204\",Dr. Awuor,4,08/31/2026,12/18/2026";
        let result = parse_csv_default(csv);
        let class = &result.classes[0];
        assert_eq!(
            class.days.iter().map(|day| day.get()).collect::<Vec<_>>(),
            [0, 2, 4]
        );
        assert_eq!((class.start, class.end), (540, 615));
        assert_eq!(class.room.as_deref(), Some("Science, 204"));
        assert_eq!(class.extra["instructor"], json!("Dr. Awuor"));
        assert_eq!(class.extra["credits"], json!(4.0));
        assert_eq!(result.term.unwrap().end.as_deref(), Some("2026-12-18"));
        let compact = parse_csv_default(
            "Class,Days,Start Time,End Time\nProgramming Languages,TR,13:45,15:00\nMissing,MWF,,11:00",
        );
        assert_eq!(
            compact.classes[0]
                .days
                .iter()
                .map(|day| day.get())
                .collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(compact.skipped, 1);
    }

    #[test]
    fn feed_helpers_match_the_web() {
        assert_eq!(
            feed_label_from_url("https://www.moodle.ac.uk/cal.ics"),
            "moodle.ac.uk"
        );
        let raw = json!([
            {"id":"f1","url":"https://x.edu/a.ics","lastSyncedAt":5},
            {"id":"f1","url":"https://duplicate.edu/a.ics"},
            {"id":"bad","url":"javascript:alert(1)"}
        ]);
        let feeds = normalize_feeds(&raw);
        assert_eq!(feeds.len(), 1);
        assert_eq!(feeds[0].label, "x.edu");
        assert_eq!(
            last_synced_label(&feeds[0], 5 + 86_400_000),
            "Refreshed yesterday"
        );
        assert_eq!(
            upsert_feed(
                &feeds,
                SavedFeed {
                    id: "new".into(),
                    url: feeds[0].url.clone(),
                    label: "New".into(),
                    last_synced_at: 9
                }
            )[0]
            .id,
            "f1"
        );
        assert!(remove_feed(&feeds, "f1").is_empty());
    }

    #[test]
    fn free_import_plan_caps_classes_but_never_tasks() {
        let found = ImportResult {
            classes: (0..8).map(|i| ClassItem::new("", format!("Class {i}"))).collect(),
            tasks: (0..3).map(|i| TaskItem::new("", format!("Task {i}"))).collect(),
            ..ImportResult::default()
        };
        let plan = plan_import(&found, 3, false);
        assert_eq!(plan.classes.len(), 2);
        assert_eq!(plan.tasks.len(), 3);
        assert_eq!(plan.held_back, 6);
        assert_eq!(plan.total, 5);
    }

    #[test]
    fn imported_rows_get_fresh_ids_and_tasks_a_home() {
        let classes = vec![
            ClassItem::new("parsed-1", "Biology"),
            ClassItem::new("parsed-2", "Art"),
        ];
        let mut filed = TaskItem::new("t", "Essay");
        filed.class_id = "elsewhere".into();
        let tasks = vec![TaskItem::new("t", "Quiz"), filed];
        let mut n = 0;
        let (classes, tasks) = with_fresh_ids(&classes, &tasks, || {
            n += 1;
            format!("id-{n}")
        });
        assert_eq!(classes[0].id, "id-1");
        assert_eq!(classes[1].id, "id-2");
        assert_eq!(
            (tasks[0].id.as_str(), tasks[0].class_id.as_str()),
            ("id-3", "id-1")
        );
        assert_eq!(tasks[1].class_id, "elsewhere");
        // No classes at all: the task stays unfiled rather than dangling.
        let (_, lone) = with_fresh_ids(&[], &[TaskItem::new("t", "Quiz")], || "x".into());
        assert_eq!(lone[0].class_id, "");
    }

    #[test]
    fn term_suggestion_only_fills_an_empty_term() {
        let term = TermDateSuggestion {
            start: "2026-08-24".into(),
            end: Some("2026-12-11".into()),
        };
        let empty = crate::Profile::default();
        assert!(should_offer_term(&empty, Some(&term)));
        assert!(!should_offer_term(&empty, None));
        let bad = TermDateSuggestion {
            start: "soon".into(),
            end: None,
        };
        assert!(!should_offer_term(&empty, Some(&bad)));
        let set = apply_term(&empty, &term);
        assert_eq!(set.term_start, NaiveDate::from_ymd_opt(2026, 8, 24));
        assert_eq!(set.term_end, NaiveDate::from_ymd_opt(2026, 12, 11));
        assert!(!should_offer_term(&set, Some(&term)));
        let backwards = TermDateSuggestion {
            start: "2026-08-24".into(),
            end: Some("2026-01-01".into()),
        };
        assert_eq!(apply_term(&empty, &backwards).term_end, None);
    }

    #[test]
    fn feeds_round_trip_through_the_profile() {
        let feed = SavedFeed {
            id: "f1".into(),
            url: "https://canvas.example.edu/feed.ics".into(),
            label: "canvas.example.edu".into(),
            last_synced_at: 0,
        };
        let profile = with_feeds(&crate::Profile::default(), std::slice::from_ref(&feed));
        assert_eq!(profile.extra["feeds"][0]["lastSyncedAt"], 0);
        assert_eq!(profile_feeds(&profile), vec![feed]);
        assert!(profile_feeds(&crate::Profile::default()).is_empty());
    }
}
