//! Puts the findings together into one item (iOS `CaptureResolver.swift`):
//! which date is the deadline and which the reminder, what's left as the
//! title, and which class wins.

use chrono::{NaiveDate, NaiveTime};

use super::course::{self, Candidate};
use super::date::{self, DateFinding};
use super::reminder::{Clause, Role, clauses};
use super::text::{SP, ascii_lower, blank_ranges, collapse_spaces, has, mask, regex, removing, word};
use super::time;
use super::{
    Action, CaptureCourse, Context, Guess, Item, ItemKind, ReminderSpec, Span, Status, Strength, kind,
    lexicon as l, policy,
};

pub fn item(
    source: &str,
    courses: &[CaptureCourse],
    context: &Context,
    today: NaiveDate,
    month_first: bool,
) -> Item {
    let lower = ascii_lower(source);
    let all = clauses(&lower);
    let of = |f: &dyn Fn(Role) -> bool| -> Vec<&Clause> { all.iter().filter(|c| f(c.role)).collect() };
    let reminders = of(&|r| r == Role::Reminder);
    let negated = of(&|r| r == Role::Negated);
    let others = of(&|r| !matches!(r, Role::Reminder | Role::Negated));
    let quiet = reminders.is_empty() && negated.is_empty();
    let split = !quiet && !others.is_empty();
    let ranges = |list: &[&Clause]| -> Vec<Span> { list.iter().map(|c| c.range.clone()).collect() };

    // Which words the deadline is read from. A sentence that's only a
    // reminder makes the reminder's moment the deadline.
    let due_text = if quiet {
        lower.clone()
    } else if !others.is_empty() {
        mask(&lower, &ranges(&others))
    } else {
        mask(&lower, &ranges(&reminders))
    };

    let mut dates = date::find(&due_text, today, month_first);
    let times = time::find(&due_text);
    if dates.status == Status::Missing && date::by_midnight(&due_text) {
        dates = DateFinding {
            value: Some(today),
            status: Status::Resolved,
            ..dates
        };
    }

    // Title: the sentence minus everything understood.
    let mut consumed: Vec<Span> = Vec::new();
    if dates.status == Status::Resolved {
        consumed.extend(dates.parts.iter().cloned());
    }
    consumed.extend(times.parts.iter().cloned());
    if split {
        consumed.extend(reminders.iter().chain(&negated).map(|c| c.removal.clone()));
    } else if !reminders.is_empty()
        && let Some(lead) = regex(l::REMINDER_LEAD).find(&lower)
    {
        consumed.push(lead.range());
    }
    let found = course::candidates(source, courses, context);
    let matches = course::legacy_matches(&found, courses);
    if let Some(span) = attachment(source, &consumed, &lower, &matches, courses) {
        consumed.push(span);
    }
    let mut title = removing(&consumed, source);
    if !reminders.is_empty() && others.is_empty() {
        // "remind me Thursday at 6 to email Dr Lee" → "email Dr Lee".
        title = regex(&format!("(?i)^(?:to|about|that|of){SP}+"))
            .replace(&title, "")
            .into_owned();
    }
    if title.is_empty() {
        title = collapse_spaces(source);
    }

    let mut kind = kind::find(&lower);
    // Only a reminder, with no kind word, is a reminder.
    if !reminders.is_empty() && others.is_empty() && kind.status == Status::Missing {
        kind = Guess {
            value: Some(ItemKind::Reminder),
            status: Status::Resolved,
            action: Action::Automatic,
            span: reminders[0].cue.clone(),
            alternatives: Vec::new(),
        };
    }
    Item {
        title,
        course: course_guess(&found, courses, context),
        due_date: policy(
            dates.value,
            dates.status,
            dates.alternatives,
            Strength::Exact,
            dates.span,
        ),
        due_time: policy(
            times.value,
            times.status,
            times.alternatives,
            Strength::Exact,
            times.span,
        ),
        kind,
        reminder: reminder_guess(
            &reminders,
            &negated,
            !others.is_empty(),
            &lower,
            today,
            month_first,
        ),
        notes: times.note,
        consumed,
    }
}

fn course_guess(found: &[Candidate], courses: &[CaptureCourse], context: &Context) -> Guess<String> {
    let close = course::contenders(found);
    match close.as_slice() {
        [only] => {
            let strength = if only.base >= course::EXACT {
                Strength::Exact
            } else {
                Strength::Weak
            };
            policy(
                Some(only.id.clone()),
                Status::Resolved,
                Vec::new(),
                strength,
                only.span.clone(),
            )
        }
        [] => {
            // The class that just ended, or the one that's open, fills an
            // empty class. Only ever to confirm.
            let hit = [&context.just_ended_course, &context.open_course]
                .into_iter()
                .flatten()
                .find(|id| courses.iter().any(|c| c.id == **id));
            match hit {
                Some(id) => Guess {
                    value: Some(id.clone()),
                    status: Status::Resolved,
                    action: Action::Confirm,
                    span: None,
                    alternatives: Vec::new(),
                },
                None => Guess::missing(),
            }
        }
        many => policy(
            None,
            Status::Ambiguous,
            many.iter().map(|c| c.id.clone()).collect(),
            Strength::Weak,
            many[0].span.clone(),
        ),
    }
}

fn reminder_guess(
    reminders: &[&Clause],
    negated: &[&Clause],
    has_due: bool,
    lower: &str,
    today: NaiveDate,
    month_first: bool,
) -> Option<Guess<ReminderSpec>> {
    let settled = |spec: ReminderSpec, span: Span| Guess {
        value: Some(spec),
        status: Status::Resolved,
        action: Action::Automatic,
        span: Some(span),
        alternatives: Vec::new(),
    };
    let Some(first) = reminders.first() else {
        let n = negated.first()?;
        return Some(settled(
            ReminderSpec::OFF,
            n.cue.clone().unwrap_or(n.range.clone()),
        ));
    };
    let cue = first.cue.clone().unwrap_or(first.range.clone());
    // A reminder-only sentence: its moment became the deadline.
    if !has_due {
        return Some(settled(ReminderSpec::ON, cue));
    }
    let keep: Vec<Span> = reminders.iter().map(|c| c.range.clone()).collect();
    let text = mask(lower, &keep);
    let d = date::find(&text, today, month_first);
    let t = time::find(&text);
    if d.status == Status::Missing && t.status == Status::Missing {
        return Some(settled(ReminderSpec::ON, cue));
    }
    let time_known = t.status == Status::Resolved;
    let date_unsure = matches!(d.status, Status::Vague | Status::Conflicting);
    let time_unsure = matches!(t.status, Status::Ambiguous | Status::Vague);
    let span = first.range.clone();
    if !date_unsure && !time_unsure {
        return Some(settled(
            ReminderSpec {
                day: d.value,
                time: if time_known { t.value } else { None },
                suppressed: false,
            },
            span,
        ));
    }
    // Every reading of the two, at most four.
    let days: Vec<Option<NaiveDate>> = match d.status {
        Status::Resolved => vec![d.value],
        _ if d.alternatives.is_empty() => vec![None],
        _ => d.alternatives.iter().copied().map(Some).collect(),
    };
    let clocks: Vec<Option<NaiveTime>> = if time_known {
        vec![t.value]
    } else if t.alternatives.is_empty() {
        vec![None]
    } else {
        t.alternatives.iter().copied().map(Some).collect()
    };
    let mut options: Vec<ReminderSpec> = Vec::new();
    for day in &days {
        for clock in &clocks {
            let spec = ReminderSpec {
                day: *day,
                time: *clock,
                suppressed: false,
            };
            if spec.has_moment() && !options.contains(&spec) && options.len() < 4 {
                options.push(spec);
            }
        }
    }
    let status = if date_unsure {
        Status::Vague
    } else {
        Status::Ambiguous
    };
    Some(policy(None, status, options, Strength::Exact, Some(span)))
}

/// A trailing "for [class]" names the class and isn't part of the title,
/// unlike "study for [exam]".
fn attachment(
    source: &str,
    consumed: &[Span],
    lower: &str,
    matches: &[String],
    courses: &[CaptureCourse],
) -> Option<Span> {
    if matches.len() != 1 || has(&word(&l::alternation(&[l::STUDY_FOR])), lower) {
        return None;
    }
    // Blank (don't delete) what's already consumed, so offsets stay put.
    let blanked = blank_ranges(source, consumed);
    let pattern = regex(&format!(
        "(?i){SP}+for{SP}+(?:the{SP}+)?(.+?)(?:{SP}+class)?[ \\t\\r\\n,;]*$"
    ));
    let m = pattern.captures(&blanked)?;
    let named = course::candidates(&m[1], courses, &Context::default());
    (course::legacy_matches(&named, courses) == matches)
        .then(|| m.get(0).map(|g| g.range()))
        .flatten()
}
