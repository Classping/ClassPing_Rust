//! Quick add: one sentence, read on this device, with chips that ask rather
//! than guess.
//!
//! The desktop of iOS `Screens/Add/QuickCaptureSheet.swift` and
//! `CapturePrompts.swift`, over `classping_domain::capture`. The sentence is
//! read on every keystroke; the draft's reducer decides what that means.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};
use classping_domain::capture::{
    CaptureCourse, Context, DraftState, Edit, Event, Field, ItemKind, ReminderSpec, Status, analyse,
    leads_for,
};
use classping_domain::deadline::{format_minutes, month_short};
use classping_domain::notes::Note;
use classping_domain::typed::{clock_text, day_text, minutes_of, parse_clock, parse_day, time_of};
use classping_domain::{DayIndex, TaskItem, TaskKind, device_fields, task_reminders};
use slint::{ComponentHandle, SharedString};

use crate::{
    AppWindow, AskRow, Capture, CaptureData, ConfirmRow, State, choices, clock, model, nav, new_id, now,
    now_ms, refresh, report, show_place, task_detail, today_extras,
};

pub struct Open {
    text: String,
    draft: DraftState,
    context: Context,
    /// Typed into the date and time boxes but not readable yet.
    date_text: Option<String>,
    time_text: Option<String>,
    error: String,
}

const KINDS: [(ItemKind, &str); 4] = [
    (ItemKind::Assignment, "Assignment"),
    (ItemKind::Exam, "Exam"),
    (ItemKind::Reminder, "Reminder"),
    (ItemKind::Note, "Note"),
];

/// Slash dates are month first only where that's how they're written. The
/// phones trust en-US; the desktop reads the same from `LANG`-style locales
/// when it can, and asks otherwise.
fn month_first() -> bool {
    month_first_for(
        std::env::var("LC_ALL")
            .or_else(|_| std::env::var("LANG"))
            .ok()
            .as_deref(),
    )
}

fn month_first_for(locale: Option<&str>) -> bool {
    // A windowed app on macOS or Windows usually has no LANG at all. en-US is
    // the app's own language and the phones' default, so that's the fallback.
    match locale
        .map(str::trim)
        .filter(|l| !l.is_empty() && *l != "C" && !l.starts_with("C."))
    {
        None => true,
        Some(l) => l.replace('-', "_").starts_with("en_US"),
    }
}

/// "Fri 13 Nov".
fn day_label(d: NaiveDate) -> String {
    format!("{} {} {}", DayIndex::of(d).short_name(), d.day(), month_short(d))
}

fn time_label(t: NaiveTime) -> String {
    format_minutes(t.hour() * 60 + t.minute())
}

fn reminder_label(r: &ReminderSpec) -> String {
    [r.day.map(day_label), r.time.map(time_label)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

fn question(field: Field, d: &DraftState) -> String {
    let Some(item) = d.item() else {
        return String::new();
    };
    match field {
        Field::Course => "Which class?".into(),
        Field::Date if item.due_date.alternatives.is_empty() => {
            "That date is a little vague. Type the day below.".into()
        }
        Field::Date if item.due_date.status == Status::Conflicting => "Which day?".into(),
        Field::Date => "Which one did you mean?".into(),
        Field::Time if item.due_time.alternatives.is_empty() => match &item.notes {
            Some(n) if item.due_time.status == Status::Vague => {
                format!("Type a time below for \u{201C}{n}\u{201D}.")
            }
            _ => "That time didn't read right. Type it below.".into(),
        },
        Field::Time => "Morning or afternoon?".into(),
        Field::Reminder => "When should it remind you?".into(),
        Field::Title | Field::Kind => String::new(),
    }
}

/// What's offered for an `ask` field.
fn options(field: Field, d: &DraftState, name: &dyn Fn(&str) -> String) -> Vec<String> {
    let Some(item) = d.item() else { return Vec::new() };
    match field {
        Field::Course => item.course.alternatives.iter().map(|id| name(id)).collect(),
        Field::Date => item
            .due_date
            .alternatives
            .iter()
            .copied()
            .map(day_label)
            .collect(),
        Field::Time => item
            .due_time
            .alternatives
            .iter()
            .copied()
            .map(time_label)
            .collect(),
        Field::Reminder => item
            .reminder
            .iter()
            .flat_map(|r| &r.alternatives)
            .map(reminder_label)
            .collect(),
        Field::Title | Field::Kind => Vec::new(),
    }
}

/// The one suggestion a `confirm` chip carries.
fn suggestion(field: Field, d: &DraftState, name: &dyn Fn(&str) -> String) -> String {
    let Some(item) = d.item() else {
        return String::new();
    };
    match field {
        Field::Course => item.course.value.as_deref().map(name),
        Field::Date => item.due_date.value.map(day_label),
        Field::Time => item.due_time.value.map(time_label),
        Field::Reminder => item
            .reminder
            .as_ref()
            .and_then(|r| r.value.as_ref())
            .map(reminder_label),
        Field::Title | Field::Kind => None,
    }
    .unwrap_or_default()
}

fn field_name(field: Field) -> &'static str {
    match field {
        Field::Course => "Class",
        Field::Date => "Date",
        Field::Time => "Time",
        Field::Reminder => "Reminder",
        Field::Title => "Title",
        Field::Kind => "Type",
    }
}

/// What will happen about a reminder, or why it can't be set yet. Never
/// moved silently.
fn reminder_line(d: &DraftState) -> String {
    let Some(r) = d.reminder else { return String::new() };
    if r.suppressed {
        return "No reminder for this one.".into();
    }
    if !r.has_moment() {
        return "Reminder on.".into();
    }
    let moment = [r.day.map(day_label), r.time.map(time_label)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" at ");
    match leads_for(r, d.date, d.saved_time(), clock::LOCAL) {
        Some(_) => format!("Reminder {moment}."),
        None => format!("Reminder {moment} needs a due date and time after it."),
    }
}

fn field_at(i: i32) -> Option<Field> {
    usize::try_from(i).ok().and_then(|i| Field::ALL.get(i).copied())
}

fn index_of(field: Field) -> i32 {
    Field::ALL.iter().position(|f| *f == field).unwrap_or(0) as i32
}

fn active(s: &State) -> impl Iterator<Item = &classping_domain::ClassItem> {
    s.classes.iter().filter(|c| c.is_active())
}

pub fn show(w: &AppWindow, s: &State) {
    let Some(o) = &s.capture else { return };
    let d = &o.draft;
    let name = |id: &str| -> String {
        s.classes
            .iter()
            .find(|c| c.id == id)
            .map_or_else(|| id.to_owned(), |c| c.name.clone())
    };
    let mut classes = vec![(String::new(), "Inbox".to_owned())];
    classes.extend(active(s).map(|c| (c.id.clone(), c.name.clone())));
    let kind = KINDS
        .iter()
        .find(|(k, _)| *k == d.kind)
        .map_or("Task", |(_, l)| l);
    let blank = o.text.trim().is_empty();
    let choose = d.needs_course_choice();
    w.global::<Capture>().set_data(CaptureData {
        text: o.text.clone().into(),
        kinds: choices(
            KINDS
                .iter()
                .map(|(k, l)| (k.as_str().to_owned(), (*l).to_owned()))
                .collect(),
        ),
        kind: d.kind.as_str().into(),
        classes: choices(classes),
        class_id: d.course.clone().unwrap_or_default().into(),
        date: o
            .date_text
            .clone()
            .unwrap_or_else(|| d.date.map(day_text).unwrap_or_default())
            .into(),
        time: o
            .time_text
            .clone()
            .unwrap_or_else(|| {
                d.saved_time()
                    .map(|t| clock_text(minutes_of(t)))
                    .unwrap_or_default()
            })
            .into(),
        title: if blank { String::new() } else { d.title.clone() }.into(),
        asks: model(
            d.unanswered()
                .into_iter()
                .map(|f| AskRow {
                    field: index_of(f),
                    question: question(f, d).into(),
                    options: model(options(f, d, &name).into_iter().map(SharedString::from).collect()),
                    name: field_name(f).into(),
                })
                .collect(),
        ),
        confirms: model(
            d.unconfirmed()
                .into_iter()
                .map(|f| ConfirmRow {
                    field: index_of(f),
                    label: suggestion(f, d, &name).into(),
                    name: field_name(f).into(),
                })
                .collect(),
        ),
        reminder: reminder_line(d).into(),
        add_label: if choose {
            "Choose a class".into()
        } else {
            format!("Add {}", kind.to_lowercase())
        }
        .into(),
        can_add: !blank && !choose,
        is_note: d.kind == ItemKind::Note,
        error: o.error.clone().into(),
    });
}

/// Open the sheet. `kind` is one picked from a menu, which the parser keeps.
pub fn open(w: &AppWindow, s: &mut State, kind: Option<ItemKind>) {
    let known = |id: &String| active(s).any(|c| c.id == *id);
    let context = Context {
        just_ended_course: today_extras::ended(&s.classes, &s.profile, now()).map(|c| c.id.clone()),
        open_course: (s.screen == nav::Screen::Notes)
            .then(|| s.note_filter.clone())
            .filter(known),
        ..Context::default()
    };
    s.capture = Some(Open {
        text: String::new(),
        draft: DraftState::new(kind.unwrap_or(ItemKind::Assignment), kind.is_some()),
        context,
        date_text: None,
        time_text: None,
        error: String::new(),
    });
    s.sheet = nav::Sheet::Capture;
    show(w, s);
    show_place(w, s);
}

fn read(s: &mut State, text: &str) {
    let courses: Vec<CaptureCourse> = active(s)
        .map(|c| CaptureCourse {
            id: c.id.clone(),
            name: c.name.clone(),
            short: c.short.clone(),
        })
        .collect();
    let today = now().date();
    let Some(o) = s.capture.as_mut() else { return };
    o.text = text.to_owned();
    o.error.clear();
    let result = analyse(text, &courses, &o.context, today, month_first());
    // The engine only *reports* "add a class"; the form's kinds have none.
    let keep = o.draft.kind;
    o.draft = o.draft.reduce(Event::TextChanged(Box::new(result)));
    if o.draft.kind == ItemKind::Course {
        o.draft.kind = keep;
    }
}

fn send(s: &mut State, event: Event) {
    if let Some(o) = s.capture.as_mut() {
        o.draft = o.draft.reduce(event);
        o.error.clear();
    }
}

/// The task the draft becomes (iOS `addV3`): a real reminder time becomes a
/// lead before the due time, and "don't remind me" turns the reminder off.
fn task_of(o: &Open, id: String, at: i64) -> TaskItem {
    let d = &o.draft;
    let source = o.text.trim();
    let title = if d.title.is_empty() { source } else { &d.title };
    let mut t = TaskItem::new(id, title);
    t.class_id = d.course.clone().unwrap_or_default();
    t.due = d.date;
    t.due_time = d.saved_time();
    t.kind = match d.kind {
        ItemKind::Exam => TaskKind::Exam,
        ItemKind::Reminder => TaskKind::Reminder,
        _ => TaskKind::Assignment,
    };
    task_reminders::set_reminder(&mut t, d.reminder.is_none_or(|r| !r.suppressed));
    if let Some(lead) = d
        .reminder
        .and_then(|r| leads_for(r, d.date, d.saved_time(), clock::LOCAL))
    {
        t.extra.insert("remindLeads".into(), serde_json::json!([lead]));
    }
    t.notes = Some(format!("Captured from: {source}"));
    device_fields::stamp_created(&mut t, at);
    t
}

fn add(w: &AppWindow, s: &mut State) {
    let Some(o) = s.capture.as_ref() else { return };
    let source = o.text.trim().to_owned();
    if source.is_empty() || o.draft.needs_course_choice() {
        return;
    }
    if o.date_text.is_some() || o.time_text.is_some() {
        let problem = if o.date_text.is_some() {
            "Enter the date like 2026-11-24, today or tomorrow, or clear it."
        } else {
            "Enter the time like 17:00 or 5 pm, or clear it."
        };
        if let Some(o) = s.capture.as_mut() {
            o.error = problem.into();
        }
        show(w, s);
        return;
    }
    if o.draft.kind == ItemKind::Note {
        let note = Note {
            id: new_id(),
            class_id: o.draft.course.clone().unwrap_or_default(),
            task_id: None,
            date: now().date().to_string(),
            title: String::new(),
            body: source,
            updated_at: now_ms(),
            deleted_at: None,
        };
        s.capture = None;
        report(s.db.save_note(&note));
        report(s.reload());
        refresh(w, s);
        task_detail::open_note(w, s, Some(note));
        return;
    }
    let task = task_of(o, new_id(), now_ms());
    match s.db.upsert_task(&task, now_ms()) {
        Err(e) => {
            if let Some(o) = s.capture.as_mut() {
                o.error = format!("Could not save on this device: {e}");
            }
            show(w, s);
        }
        Ok(()) => {
            report(s.reload());
            s.capture = None;
            s.sheet = nav::Sheet::None;
            show_place(w, s);
            refresh(w, s);
        }
    }
}

pub fn wire(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let api = window.global::<Capture>();
    let act = |f: fn(&AppWindow, &mut State)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            if let Some(w) = weak.upgrade() {
                f(&w, &mut st.borrow_mut());
            }
        }
    };
    let act_text = |f: fn(&mut State, &str)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |text: SharedString| {
            if let Some(w) = weak.upgrade() {
                let mut s = st.borrow_mut();
                f(&mut s, &text);
                show(&w, &s);
            }
        }
    };
    api.on_typed(act_text(read));
    api.on_submit(act(|w, s| {
        // Return saves only when nothing needs a look; otherwise the
        // questions below are the next step.
        if s.capture
            .as_ref()
            .is_some_and(|o| o.draft.can_submit_with_return())
        {
            add(w, s);
        }
    }));
    api.on_add(act(add));
    api.on_pick_kind(act_text(|s, id| {
        if let Some((k, _)) = KINDS.iter().find(|(k, _)| k.as_str() == id) {
            send(s, Event::EditedByHand(Edit::Kind(*k)));
        }
    }));
    api.on_pick_class(act_text(|s, id| {
        let id = (!id.is_empty()).then(|| id.to_owned());
        send(s, Event::EditedByHand(Edit::Course(id)));
    }));
    api.on_date_field(act_text(|s, text| {
        let parsed = parse_day(text, now().date());
        if let Some(o) = s.capture.as_mut() {
            o.date_text = (!text.trim().is_empty() && parsed.is_none()).then(|| text.to_owned());
        }
        if text.trim().is_empty() || parsed.is_some() {
            send(s, Event::EditedByHand(Edit::Date(parsed)));
        }
    }));
    api.on_time_field(act_text(|s, text| {
        let parsed = parse_clock(text).and_then(time_of);
        if let Some(o) = s.capture.as_mut() {
            o.time_text = (!text.trim().is_empty() && parsed.is_none()).then(|| text.to_owned());
        }
        if text.trim().is_empty() || parsed.is_some() {
            send(s, Event::EditedByHand(Edit::Time(parsed)));
        }
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        api.on_pick(move |field, i| {
            let (Some(w), Some(f), Ok(i)) = (weak.upgrade(), field_at(field), usize::try_from(i)) else {
                return;
            };
            let mut s = st.borrow_mut();
            send(&mut s, Event::Picked(f, i));
            show(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        api.on_accept(move |field| {
            let (Some(w), Some(f)) = (weak.upgrade(), field_at(field)) else {
                return;
            };
            let mut s = st.borrow_mut();
            send(&mut s, Event::Accepted(f));
            show(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        api.on_dismiss_guess(move |field| {
            let (Some(w), Some(f)) = (weak.upgrade(), field_at(field)) else {
                return;
            };
            let mut s = st.borrow_mut();
            send(&mut s, Event::Dismissed(f));
            show(&w, &s);
        });
    }
}

/// Dev-only: type a sentence into the open sheet, for snapshots.
pub fn type_text(w: &AppWindow, s: &mut State, text: &str) {
    read(s, text);
    show(w, s);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> NaiveDate {
        classping_domain::deadline::parse_date(s).unwrap()
    }

    fn draft(text: &str) -> Open {
        let course = CaptureCourse {
            id: "phy".into(),
            name: "PHY 150: Physics I".into(),
            short: "PHY 150".into(),
        };
        let result = analyse(text, &[course], &Context::default(), day("2026-10-28"), true);
        Open {
            text: text.into(),
            draft: DraftState::new(ItemKind::Assignment, false).reduce(Event::TextChanged(Box::new(result))),
            context: Context::default(),
            date_text: None,
            time_text: None,
            error: String::new(),
        }
    }

    #[test]
    fn a_sentence_becomes_a_task_with_a_real_reminder_time() {
        let o = draft("PHY 150 lab due Friday 5pm, remind me Thursday 6pm");
        let t = task_of(&o, "id".into(), 1_793_188_800_000);
        assert_eq!((t.title.as_str(), t.class_id.as_str()), ("PHY 150 lab", "phy"));
        assert_eq!(t.due, Some(day("2026-10-30")));
        assert_eq!(t.extra["remindLeads"], serde_json::json!([1380]));
        assert_eq!(t.extra["reminder"], true);
        assert!(t.extra.contains_key("createdAt"));
        assert!(t.notes.unwrap().starts_with("Captured from: PHY 150 lab due"));
        let o = draft("physics exam Friday, don't remind me");
        let t = task_of(&o, "id".into(), 0);
        assert_eq!(
            (t.kind, t.extra["reminder"].as_bool()),
            (TaskKind::Exam, Some(false))
        );
    }

    #[test]
    fn reminder_lines_say_what_will_really_happen() {
        assert_eq!(reminder_line(&draft("physics lab").draft), "");
        assert_eq!(
            reminder_line(&draft("lab Friday, don't remind me").draft),
            "No reminder for this one."
        );
        assert_eq!(
            reminder_line(&draft("lab due Friday, remind me Thursday 6pm").draft),
            "Reminder Thu 29 Oct at 6:00 PM needs a due date and time after it."
        );
    }

    #[test]
    fn slash_dates_follow_the_locale_when_there_is_one() {
        assert!(month_first_for(None));
        assert!(month_first_for(Some("en_US.UTF-8")));
        assert!(month_first_for(Some("C.UTF-8")));
        assert!(!month_first_for(Some("en_GB.UTF-8")));
    }
}
