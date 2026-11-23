//! Smart Capture V3: one sentence, read on this device, into a task.
//!
//! Port of iOS `Logic/Capture/*` (spec: `port/smart-capture-v3.md`), checked
//! against the fixture both phones share
//! (`tests/fixtures/smart-capture-v3.json`). The web's quick add asks an AI
//! server instead; this is the iOS feature, offline and deterministic.
//!
//! The rule it exists for: **never invent a deadline.** Exact words fill a
//! field; a weaker reading is offered to confirm; an unclear one is asked
//! about with the readings side by side, and nothing is written without a
//! pick.
//!
//! Pipeline: tokenise once → recognisers (course, date, time, kind,
//! reminder) → resolver → policy. Spans are byte offsets into the source.
//! The phones use UTF-16 offsets; the two agree on every ASCII sentence, and
//! nothing here compares spans across devices.

mod course;
mod date;
mod draft;
mod kind;
mod lexicon;
mod reminder;
mod resolver;
mod text;
mod time;

use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, NaiveTime, Timelike};

pub use draft::{DraftState, Edit, Event, Field};
pub use reminder::leads_for;

use crate::notes::truncate_js;

/// `[start, end)` byte offsets into the source.
pub type Span = std::ops::Range<usize>;

/// The longest sentence read, in UTF-16 units, as on the phones.
pub const MAX_LENGTH: usize = 2000;

/// What the parser knows about one field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Resolved,
    Missing,
    Vague,
    Conflicting,
    Ambiguous,
}

/// What the form does with a guess. Ordered: the least sure field of an item
/// is the `max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Action {
    /// Filled in without a tap. Only for exact phrases.
    Automatic,
    /// Shown as one outlined chip; a tap (or Add) accepts it.
    Confirm,
    /// Never written without a pick: the chips show the alternatives.
    Ask,
}

/// What a sentence describes. `Course` is only reported; the class form is
/// its own button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ItemKind {
    Assignment,
    Exam,
    Reminder,
    Note,
    Course,
}

impl ItemKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Assignment => "assignment",
            Self::Exam => "exam",
            Self::Reminder => "reminder",
            Self::Note => "note",
            Self::Course => "course",
        }
    }
}

/// A reminder the sentence asked for: a moment ("Thursday at 6"), only "on"
/// ("remind me"), or suppressed ("don't remind me").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ReminderSpec {
    pub day: Option<NaiveDate>,
    pub time: Option<NaiveTime>,
    pub suppressed: bool,
}

impl ReminderSpec {
    pub const ON: Self = Self {
        day: None,
        time: None,
        suppressed: false,
    };
    pub const OFF: Self = Self {
        day: None,
        time: None,
        suppressed: true,
    };

    /// True when the sentence named a moment rather than just "remind me".
    pub fn has_moment(&self) -> bool {
        self.day.is_some() || self.time.is_some()
    }
}

/// One field's guess, the same shape for every field so the form can draw
/// every chip the same way.
#[derive(Debug, Clone, PartialEq)]
pub struct Guess<V> {
    pub value: Option<V>,
    pub status: Status,
    pub action: Action,
    /// Which words produced it, if any.
    pub span: Option<Span>,
    /// Other readings, best first. Picking one resolves the field.
    pub alternatives: Vec<V>,
}

impl<V> Guess<V> {
    /// Nothing was found, so there's nothing to write or to ask.
    pub fn missing() -> Self {
        Self {
            value: None,
            status: Status::Missing,
            action: Action::Automatic,
            span: None,
            alternatives: Vec::new(),
        }
    }
}

/// Exact words (a date, a class code) or a weaker signal (a typo, a family
/// word, the class that just ended).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strength {
    Exact,
    Weak,
}

/// The whole "when do we ask?" rule (iOS `CapturePolicy`):
///
/// | found                        | does                       |
/// |------------------------------|----------------------------|
/// | exact words                  | fills it                   |
/// | a weaker signal              | one chip to confirm        |
/// | unsure, one reading          | that reading, to confirm   |
/// | unsure, several readings     | asks, with the readings    |
/// | unsure, no reading           | asks                       |
/// | nothing                      | nothing                    |
fn policy<V>(
    value: Option<V>,
    status: Status,
    mut alternatives: Vec<V>,
    strength: Strength,
    span: Option<Span>,
) -> Guess<V> {
    match status {
        Status::Missing => Guess {
            span,
            ..Guess::missing()
        },
        Status::Resolved => Guess {
            value,
            status,
            action: if strength == Strength::Exact {
                Action::Automatic
            } else {
                Action::Confirm
            },
            span,
            alternatives: Vec::new(),
        },
        _ if alternatives.len() == 1 => Guess {
            value: alternatives.pop(),
            status,
            action: Action::Confirm,
            span,
            alternatives: Vec::new(),
        },
        _ => Guess {
            value: None,
            status,
            action: Action::Ask,
            span,
            alternatives,
        },
    }
}

/// An enrolled class, as the parser sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureCourse {
    pub id: String,
    pub name: String,
    pub short: String,
}

/// What the screen knows. Context never outranks the student's words: it
/// only fills an empty class, and only to confirm.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub learned_aliases: BTreeMap<String, BTreeSet<String>>,
    pub recent_course: Option<String>,
    pub next_course: Option<String>,
    pub open_course: Option<String>,
    pub just_ended_course: Option<String>,
}

/// One task (or note) found in the sentence.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub title: String,
    pub course: Guess<String>,
    pub due_date: Guess<NaiveDate>,
    pub due_time: Guess<NaiveTime>,
    pub kind: Guess<ItemKind>,
    /// `None` when the sentence never mentioned a reminder.
    pub reminder: Option<Guess<ReminderSpec>>,
    /// Approximate words ("tonight", "3-4pm").
    pub notes: Option<String>,
    /// Spans already out of the title, so a pick can take its words out too.
    consumed: Vec<Span>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaptureResult {
    /// The text the spans refer to.
    pub source: String,
    pub item: Option<Item>,
}

/// The one way in: the text and what the screen knows, read against `today`.
/// `month_first` trusts slash dates (en-US); elsewhere they're asked about.
pub fn analyse(
    input: &str,
    courses: &[CaptureCourse],
    context: &Context,
    today: NaiveDate,
    month_first: bool,
) -> CaptureResult {
    let source = truncate_js(input, MAX_LENGTH).to_owned();
    if source.trim().is_empty() {
        return CaptureResult { source, item: None };
    }
    let item = resolver::item(&source, courses, context, today, month_first);
    CaptureResult {
        source,
        item: Some(item),
    }
}

/// "HH:mm".
pub fn hhmm(t: NaiveTime) -> String {
    format!("{:02}:{:02}", t.hour(), t.minute())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const FIXTURE: &str = include_str!("../../tests/fixtures/smart-capture-v3.json");

    fn reminder_key(r: &ReminderSpec) -> String {
        format!(
            "{}|{}|{}",
            r.day.map_or("-".into(), |d| d.to_string()),
            r.time.map_or("-".into(), hhmm),
            r.suppressed
        )
    }

    fn reminder_json(v: &Value) -> String {
        format!(
            "{}|{}|{}",
            v["day"].as_str().unwrap_or("-"),
            v["time"].as_str().unwrap_or("-"),
            v["suppressed"].as_bool().unwrap_or(false)
        )
    }

    fn status(s: Status) -> &'static str {
        match s {
            Status::Resolved => "resolved",
            Status::Missing => "missing",
            Status::Vague => "vague",
            Status::Conflicting => "conflicting",
            Status::Ambiguous => "ambiguous",
        }
    }
    fn action(a: Action) -> &'static str {
        match a {
            Action::Automatic => "automatic",
            Action::Confirm => "confirm",
            Action::Ask => "ask",
        }
    }

    /// Only the keys a case lists under "expect" are checked, as on iOS.
    fn check<V>(
        id: &str,
        field: &str,
        g: &Guess<V>,
        e: &Value,
        enc: impl Fn(&V) -> String,
        dec: impl Fn(&Value) -> String,
    ) {
        if let Some(v) = e.get("value") {
            let want = (!v.is_null()).then(|| dec(v));
            assert_eq!(g.value.as_ref().map(&enc), want, "{id}: {field}.value");
        }
        if let Some(s) = e["status"].as_str() {
            assert_eq!(status(g.status), s, "{id}: {field}.status");
        }
        if let Some(a) = e["action"].as_str() {
            assert_eq!(action(g.action), a, "{id}: {field}.action");
        }
        if let Some(list) = e["alternatives"].as_array() {
            let want: Vec<String> = list.iter().map(&dec).collect();
            let got: Vec<String> = g.alternatives.iter().map(&enc).collect();
            assert_eq!(got, want, "{id}: {field}.alternatives");
        }
        if let Some(span) = e["span"].as_array() {
            let want = span[0].as_u64().unwrap() as usize..span[1].as_u64().unwrap() as usize;
            assert_eq!(g.span, Some(want), "{id}: {field}.span");
        }
    }

    /// Every case both phones check, against this engine.
    #[test]
    fn the_shared_v3_fixture_passes() {
        let root: Value = serde_json::from_str(FIXTURE).unwrap();
        // 2026-10-28T16:00Z in New York.
        let today = NaiveDate::from_ymd_opt(2026, 10, 28).unwrap();
        let courses: Vec<CaptureCourse> = root["courses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| CaptureCourse {
                id: c["id"].as_str().unwrap().into(),
                name: c["name"].as_str().unwrap().into(),
                short: c["short"].as_str().unwrap_or_default().into(),
            })
            .collect();
        let cases = root["cases"].as_array().unwrap();
        assert!(cases.len() >= 45);
        for c in cases {
            let id = c["id"].as_str().unwrap();
            let mut ctx = Context::default();
            if let Some(aliases) = c["context"]["learnedAliases"].as_object() {
                for (k, v) in aliases {
                    let set = v
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|a| a.as_str().unwrap().into())
                        .collect();
                    ctx.learned_aliases.insert(k.clone(), set);
                }
            }
            ctx.open_course = c["context"]["openCourseID"].as_str().map(str::to_owned);
            ctx.just_ended_course = c["context"]["justEndedCourseID"].as_str().map(str::to_owned);
            let item = analyse(c["input"].as_str().unwrap(), &courses, &ctx, today, true)
                .item
                .unwrap();
            let e = &c["expect"];
            let text = |v: &Value| v.as_str().unwrap().to_owned();
            if let Some(t) = e["title"].as_str() {
                assert_eq!(item.title, t, "{id}: title");
            }
            if let Some(k) = e["kind"].as_str() {
                assert_eq!(item.kind.value.map(ItemKind::as_str), Some(k), "{id}: kind");
            }
            if let Some(n) = e.get("notes") {
                assert_eq!(item.notes.as_deref(), n.as_str(), "{id}: notes");
            }
            check(id, "course", &item.course, &e["course"], String::clone, text);
            check(
                id,
                "dueDate",
                &item.due_date,
                &e["dueDate"],
                ToString::to_string,
                text,
            );
            check(id, "dueTime", &item.due_time, &e["dueTime"], |t| hhmm(*t), text);
            match e.get("reminder") {
                None => {}
                Some(Value::Null) => assert!(item.reminder.is_none(), "{id}: no reminder"),
                Some(r) => {
                    let g = item.reminder.as_ref().unwrap_or_else(|| panic!("{id}: reminder"));
                    check(id, "reminder", g, r, reminder_key, reminder_json);
                }
            }
        }
    }

    #[test]
    fn empty_text_has_no_item_and_long_text_is_cut() {
        let none = analyse("   ", &[], &Context::default(), NaiveDate::MIN, true);
        assert!(none.item.is_none());
        let long = analyse(&"a".repeat(2500), &[], &Context::default(), NaiveDate::MIN, true);
        assert_eq!(long.source.len(), 2000);
    }

    #[test]
    fn spans_point_at_the_words_in_the_original_text() {
        let text = "Physics  lab   due Friday 5pm";
        let today = NaiveDate::from_ymd_opt(2026, 10, 28).unwrap();
        let item = analyse(text, &[], &Context::default(), today, true).item.unwrap();
        assert_eq!(&text[item.due_time.span.unwrap()], "5pm");
        assert_eq!(item.title, "Physics lab");
        // Accents and emoji never split: spans stay on character boundaries.
        let text = "café 😀 notes tomorrow";
        let item = analyse(text, &[], &Context::default(), today, true).item.unwrap();
        assert_eq!(&text[item.due_date.span.unwrap()], "tomorrow");
        assert_eq!(item.title, "café 😀 notes");
    }

    #[test]
    fn slash_dates_are_only_trusted_where_the_month_comes_first() {
        let today = NaiveDate::from_ymd_opt(2026, 10, 28).unwrap();
        let of = |us| {
            analyse("essay 1/5", &[], &Context::default(), today, us)
                .item
                .unwrap()
        };
        assert_eq!(of(true).due_date.value.unwrap().to_string(), "2027-01-05");
        assert_eq!(of(false).due_date.value, None);
        assert_eq!(of(false).due_date.action, Action::Ask);
    }
}
