//! What the capture form will save, as a pure reducer (iOS
//! `CaptureDraftState.swift`). A field set by hand is never overwritten; an
//! `ask` field is never written without a pick.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{NaiveDate, NaiveTime};

use super::text::removing;
use super::{Action, CaptureResult, Guess, Item, ItemKind, ReminderSpec, Status};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Field {
    Title,
    Course,
    Date,
    Time,
    Kind,
    Reminder,
}

impl Field {
    pub const ALL: [Self; 6] = [
        Self::Title,
        Self::Course,
        Self::Date,
        Self::Time,
        Self::Kind,
        Self::Reminder,
    ];
}

/// A value the student set themselves, outside the chips.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    Title(String),
    Course(Option<String>),
    Date(Option<NaiveDate>),
    Time(Option<NaiveTime>),
    Kind(ItemKind),
    Reminder(Option<ReminderSpec>),
}

impl Edit {
    fn field(&self) -> Field {
        match self {
            Self::Title(_) => Field::Title,
            Self::Course(_) => Field::Course,
            Self::Date(_) => Field::Date,
            Self::Time(_) => Field::Time,
            Self::Kind(_) => Field::Kind,
            Self::Reminder(_) => Field::Reminder,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The sentence changed. Boxed: it's far bigger than the other events.
    TextChanged(Box<CaptureResult>),
    /// One of an `ask` field's readings was picked.
    Picked(Field, usize),
    /// A `confirm` chip was accepted as it is.
    Accepted(Field),
    /// Set with a picker. The parser never touches it again.
    EditedByHand(Edit),
    /// The student removed a guess. It stays gone until the guess changes.
    Dismissed(Field),
}

#[derive(Debug, Clone, PartialEq)]
pub struct DraftState {
    pub title: String,
    pub course: Option<String>,
    pub date: Option<NaiveDate>,
    pub time: Option<NaiveTime>,
    pub kind: ItemKind,
    /// `None` when the sentence didn't mention a reminder.
    pub reminder: Option<ReminderSpec>,
    pub result: Option<CaptureResult>,
    hand_set: BTreeSet<Field>,
    picked_course: Option<String>,
    picked_date: Option<NaiveDate>,
    picked_time: Option<NaiveTime>,
    picked_reminder: Option<ReminderSpec>,
    /// Dismissed guesses, by a fingerprint of the guess dismissed.
    dismissed: BTreeMap<Field, String>,
}

impl DraftState {
    /// `chosen`: the kind was picked before typing, so it's kept.
    pub fn new(kind: ItemKind, chosen: bool) -> Self {
        Self {
            title: String::new(),
            course: None,
            date: None,
            time: None,
            kind,
            reminder: None,
            result: None,
            hand_set: if chosen {
                BTreeSet::from([Field::Kind])
            } else {
                BTreeSet::new()
            },
            picked_course: None,
            picked_date: None,
            picked_time: None,
            picked_reminder: None,
            dismissed: BTreeMap::new(),
        }
    }

    pub fn item(&self) -> Option<&Item> {
        self.result.as_ref().and_then(|r| r.item.as_ref())
    }

    pub fn is_hand_set(&self, field: Field) -> bool {
        self.hand_set.contains(&field)
    }

    fn with_action(&self, action: Action) -> Vec<Field> {
        let Some(item) = self.item() else {
            return Vec::new();
        };
        Field::ALL
            .into_iter()
            .filter(|f| action_of(*f, item) == action && !self.is_settled(*f))
            .collect()
    }

    /// `ask` fields with no answer yet.
    pub fn unanswered(&self) -> Vec<Field> {
        self.with_action(Action::Ask)
    }

    /// `confirm` fields not yet accepted.
    pub fn unconfirmed(&self) -> Vec<Field> {
        self.with_action(Action::Confirm)
    }

    /// Return saves only when nothing needs a look.
    pub fn can_submit_with_return(&self) -> bool {
        self.item().is_some() && self.unanswered().is_empty() && self.unconfirmed().is_empty()
    }

    /// Several classes fit and none is chosen: Add asks first.
    pub fn needs_course_choice(&self) -> bool {
        self.unanswered().contains(&Field::Course)
    }

    /// A time is only ever saved with a date.
    pub fn saved_time(&self) -> Option<NaiveTime> {
        self.date.and(self.time)
    }

    pub fn reduce(&self, event: Event) -> Self {
        let mut next = self.clone();
        match event {
            Event::TextChanged(result) => {
                next.result = Some(*result);
                next.drop_stale();
            }
            Event::Picked(field, i) => next.pick(field, i),
            Event::Accepted(field) => next.accept(field),
            Event::EditedByHand(edit) => {
                next.hand_set.insert(edit.field());
                match edit {
                    Edit::Title(v) => next.title = v,
                    Edit::Course(v) => next.course = v,
                    Edit::Date(v) => next.date = v,
                    Edit::Time(v) => next.time = v,
                    Edit::Kind(v) => next.kind = v,
                    Edit::Reminder(v) => next.reminder = v,
                }
            }
            Event::Dismissed(field) => {
                if let Some(print) = next.item().map(|i| fingerprint(field, i)) {
                    next.dismissed.insert(field, print);
                }
            }
        }
        next.apply();
        next
    }

    fn is_settled(&self, field: Field) -> bool {
        if self.hand_set.contains(&field) || self.dismissed.contains_key(&field) {
            return true;
        }
        match field {
            Field::Course => self.picked_course.is_some(),
            Field::Date => self.picked_date.is_some(),
            Field::Time => self.picked_time.is_some(),
            Field::Reminder => self.picked_reminder.is_some(),
            Field::Title | Field::Kind => false,
        }
    }

    fn pick(&mut self, field: Field, i: usize) {
        let Some(item) = self.item().cloned() else { return };
        match field {
            Field::Course => pick_from(&mut self.picked_course, &item.course, i),
            Field::Date => pick_from(&mut self.picked_date, &item.due_date, i),
            Field::Time => pick_from(&mut self.picked_time, &item.due_time, i),
            Field::Reminder => {
                if let Some(r) = &item.reminder {
                    pick_from(&mut self.picked_reminder, r, i);
                }
            }
            Field::Title | Field::Kind => {}
        }
    }

    fn accept(&mut self, field: Field) {
        let Some(item) = self.item().cloned() else { return };
        match field {
            Field::Course => self.picked_course = item.course.value,
            Field::Date => self.picked_date = item.due_date.value,
            Field::Time => self.picked_time = item.due_time.value,
            Field::Reminder => self.picked_reminder = item.reminder.and_then(|r| r.value),
            Field::Title | Field::Kind => {}
        }
    }

    /// A pick survives typing while the new reading still offers it; a
    /// dismissal holds only for the guess that was dismissed.
    fn drop_stale(&mut self) {
        let Some(item) = self.item().cloned() else {
            self.picked_course = None;
            self.picked_date = None;
            self.picked_time = None;
            self.picked_reminder = None;
            self.dismissed.clear();
            return;
        };
        self.picked_course = self.picked_course.take().filter(|p| offers(&item.course, p));
        self.picked_date = self.picked_date.filter(|p| offers(&item.due_date, p));
        self.picked_time = self.picked_time.filter(|p| offers(&item.due_time, p));
        self.picked_reminder = self
            .picked_reminder
            .filter(|p| item.reminder.as_ref().is_some_and(|r| offers(r, p)));
        self.dismissed.retain(|f, print| fingerprint(*f, &item) == *print);
    }

    /// Write every field that isn't hand-set from its guess: the pick if
    /// there is one, else the guess's value unless it's an `ask`.
    fn apply(&mut self) {
        let hand = self.hand_set.clone();
        let free = |f: Field| !hand.contains(&f);
        let Some(item) = self.item().cloned() else {
            // An emptied box forgets its guesses but keeps hand-set fields.
            if free(Field::Title) {
                self.title.clear();
            }
            if free(Field::Course) {
                self.course = None;
            }
            if free(Field::Date) {
                self.date = None;
            }
            if free(Field::Time) {
                self.time = None;
            }
            if free(Field::Reminder) {
                self.reminder = None;
            }
            return;
        };
        let gone = self.dismissed.clone();
        if free(Field::Course) {
            self.course = value(
                &item.course,
                &self.picked_course,
                gone.contains_key(&Field::Course),
            );
        }
        if free(Field::Date) {
            self.date = value(&item.due_date, &self.picked_date, gone.contains_key(&Field::Date));
        }
        if free(Field::Time) {
            self.time = value(&item.due_time, &self.picked_time, gone.contains_key(&Field::Time));
        }
        if free(Field::Kind)
            && let Some(kind) = item.kind.value
        {
            self.kind = kind;
        }
        if free(Field::Reminder) {
            self.reminder = item
                .reminder
                .as_ref()
                .and_then(|r| value(r, &self.picked_reminder, gone.contains_key(&Field::Reminder)));
        }
        if free(Field::Title)
            && let Some(source) = self.result.as_ref().map(|r| r.source.clone())
        {
            // A picked reading takes its words out of the title too:
            // "essay next Friday" + Fri 13 Nov → "essay".
            let mut spans = item.consumed.clone();
            if self.picked_date.is_some() && item.due_date.status != Status::Resolved {
                spans.extend(item.due_date.span.clone());
            }
            if self.picked_time.is_some() && item.due_time.status != Status::Resolved {
                spans.extend(item.due_time.span.clone());
            }
            let cleaned = removing(&spans, &source);
            self.title = if cleaned.is_empty() { item.title } else { cleaned };
        }
    }
}

fn pick_from<V: Clone>(slot: &mut Option<V>, guess: &Guess<V>, i: usize) {
    if let Some(v) = guess.alternatives.get(i) {
        *slot = Some(v.clone());
    }
}

fn offers<V: PartialEq>(guess: &Guess<V>, v: &V) -> bool {
    guess.value.as_ref() == Some(v) || guess.alternatives.contains(v)
}

fn value<V: Clone>(guess: &Guess<V>, picked: &Option<V>, dismissed: bool) -> Option<V> {
    if dismissed {
        None
    } else if picked.is_some() {
        picked.clone()
    } else if guess.action == Action::Ask {
        None
    } else {
        guess.value.clone()
    }
}

fn action_of(field: Field, item: &Item) -> Action {
    match field {
        Field::Title => Action::Automatic,
        Field::Course => item.course.action,
        Field::Date => item.due_date.action,
        Field::Time => item.due_time.action,
        Field::Kind => item.kind.action,
        Field::Reminder => item.reminder.as_ref().map_or(Action::Automatic, |r| r.action),
    }
}

fn fingerprint(field: Field, item: &Item) -> String {
    fn print<V: std::fmt::Debug>(g: &Guess<V>) -> String {
        format!("{:?}|{:?}|{:?}", g.value, g.alternatives, g.span)
    }
    match field {
        Field::Title => item.title.clone(),
        Field::Course => print(&item.course),
        Field::Date => print(&item.due_date),
        Field::Time => print(&item.due_time),
        Field::Kind => print(&item.kind),
        Field::Reminder => item.reminder.as_ref().map_or("none".into(), print),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{CaptureCourse, Context, analyse, leads_for};
    use super::*;
    use crate::deadline::{parse_date, parse_time};
    use crate::local_time::zones::NEW_YORK;

    fn courses() -> Vec<CaptureCourse> {
        [
            "COS 360: Database Systems",
            "COS 420: Cybersecurity",
            "MAT 101: Calculus I",
            "MAT 202: Linear Algebra",
            "ENG 200: Creative Writing",
            "PHY 150: Physics I",
            "POLS 101: American Gov",
        ]
        .iter()
        .map(|n| CaptureCourse {
            id: (*n).into(),
            name: (*n).into(),
            short: String::new(),
        })
        .collect()
    }
    fn day(s: &str) -> Option<NaiveDate> {
        parse_date(s)
    }
    fn at(s: &str) -> Option<NaiveTime> {
        parse_time(s)
    }
    fn start() -> DraftState {
        DraftState::new(ItemKind::Assignment, false)
    }
    fn typed_in(text: &str, state: &DraftState, ctx: &Context) -> DraftState {
        let today = day("2026-10-28").unwrap();
        state.reduce(Event::TextChanged(Box::new(analyse(
            text,
            &courses(),
            ctx,
            today,
            true,
        ))))
    }
    fn typed(text: &str, state: &DraftState) -> DraftState {
        typed_in(text, state, &Context::default())
    }

    #[test]
    fn automatic_fields_are_written_and_return_may_save() {
        let s = typed("MAT 101 homework due Friday 5pm", &start());
        assert_eq!(s.course.as_deref(), Some("MAT 101: Calculus I"));
        assert_eq!((s.date, s.time), (day("2026-10-30"), at("17:00")));
        assert_eq!(s.title, "MAT 101 homework");
        assert!(s.can_submit_with_return());
    }

    #[test]
    fn an_ask_field_is_never_written_without_a_pick() {
        let s = typed("essay at 5", &start());
        assert_eq!(s.time, None);
        assert_eq!(s.unanswered(), [Field::Time]);
        assert!(!s.can_submit_with_return());
    }

    #[test]
    fn picking_writes_it_and_cleans_the_title() {
        let s = typed("essay next Friday at 5", &start());
        assert_eq!(s.unanswered(), [Field::Date, Field::Time]);
        let s = s
            .reduce(Event::Picked(Field::Date, 1))
            .reduce(Event::Picked(Field::Time, 0));
        assert_eq!((s.date, s.time), (day("2026-11-06"), at("17:00")));
        assert_eq!(s.title, "essay");
        assert!(s.unanswered().is_empty());
        let s = typed("ML essay due next Friday", &start()).reduce(Event::Picked(Field::Date, 0));
        assert_eq!(s.title, "ML essay", "its lead-in word goes too");
    }

    #[test]
    fn a_pick_survives_typing_while_still_offered() {
        let s = typed("essay at 5", &start()).reduce(Event::Picked(Field::Time, 1));
        assert_eq!(s.time, at("05:00"));
        let s = typed("essay at 5 for physics", &s);
        assert_eq!(s.time, at("05:00"));
        let s = typed("essay at 6", &s);
        assert_eq!(s.time, None);
        assert_eq!(s.unanswered(), [Field::Time]);
    }

    #[test]
    fn hand_set_fields_are_never_overwritten() {
        let s = typed("physics lab tomorrow at 5pm", &start())
            .reduce(Event::EditedByHand(Edit::Date(day("2026-11-10"))))
            .reduce(Event::EditedByHand(Edit::Course(None)));
        let s = typed("physics lab Friday at 6pm", &s);
        assert_eq!(
            (s.date, s.course.clone(), s.time),
            (day("2026-11-10"), None, at("18:00"))
        );
    }

    #[test]
    fn a_confirm_chip_is_prefilled_but_return_waits() {
        let s = typed("physics lab tomorrow", &start());
        assert_eq!(s.course.as_deref(), Some("PHY 150: Physics I"));
        assert_eq!(s.unconfirmed(), [Field::Course]);
        assert!(!s.can_submit_with_return());
        let s = s.reduce(Event::Accepted(Field::Course));
        assert!(s.can_submit_with_return());
    }

    #[test]
    fn several_classes_need_a_choice_before_adding() {
        let s = typed("math homework tomorrow", &start());
        assert!(s.needs_course_choice());
        assert_eq!(s.course, None);
        let s = s.reduce(Event::Picked(Field::Course, 1));
        assert_eq!(s.course.as_deref(), Some("MAT 202: Linear Algebra"));
        assert!(!s.needs_course_choice());
    }

    #[test]
    fn a_dismissed_guess_stays_gone_until_it_changes() {
        let s = typed("physics lab tomorrow", &start()).reduce(Event::Dismissed(Field::Date));
        assert_eq!(s.date, None);
        let s = typed("physics lab tomorrow ", &s);
        assert_eq!(s.date, None, "the same guess");
        let s = typed("physics lab Friday", &s);
        assert_eq!(s.date, day("2026-10-30"), "a new one");
    }

    #[test]
    fn clearing_the_text_keeps_only_hand_set_fields() {
        let s = typed("physics lab tomorrow at 5pm", &start())
            .reduce(Event::EditedByHand(Edit::Time(at("09:00"))));
        let s = typed("", &s);
        assert_eq!((s.date, s.course.clone(), s.time), (None, None, at("09:00")));
        assert!(s.title.is_empty());
    }

    #[test]
    fn a_time_is_never_saved_without_a_date_and_a_chosen_kind_stays() {
        let s = typed("submit essay by 5pm", &start());
        assert_eq!((s.time, s.saved_time()), (at("17:00"), None));
        let s = typed("essay due Friday", &DraftState::new(ItemKind::Exam, true));
        assert_eq!(s.kind, ItemKind::Exam);
    }

    #[test]
    fn reminder_readings_are_asked_then_picked() {
        let s = typed("essay due Friday 5pm, remind me Thursday at 6", &start());
        assert_eq!(s.reminder, None);
        assert_eq!(s.unanswered(), [Field::Reminder]);
        let s = s.reduce(Event::Picked(Field::Reminder, 0));
        let r = s.reminder.unwrap();
        assert_eq!((r.day, r.time), (day("2026-10-29"), at("18:00")));
        assert_eq!(leads_for(r, s.date, s.saved_time(), NEW_YORK), Some(1380));
    }

    #[test]
    fn the_class_that_just_ended_fills_an_empty_class_to_confirm() {
        let ctx = Context {
            just_ended_course: Some("PHY 150: Physics I".into()),
            ..Context::default()
        };
        let s = typed_in("worksheet for Friday", &start(), &ctx);
        assert_eq!(s.course.as_deref(), Some("PHY 150: Physics I"));
        assert_eq!(s.unconfirmed(), [Field::Course]);
        assert_eq!(s.title, "worksheet");
    }
}
