//! The iOS app's home cards: Today's status card, Up first and Exams ahead,
//! and the Notes home's Up next notebook and Recently edited.
//!
//! The web has none of these, so the named source is the iOS app:
//! `Screens/Today/TodayView.swift` (`status(_:_:)`, `meetingLine`),
//! `Screens/Today/HomeSections.swift` (`UpFirstCard`, `ExamsAhead.makeTiles`),
//! `Screens/NotesView.swift` (up next, recent) and `Logic/Week.swift`
//! (`termRangeLabel`). The term, meeting and deadline
//! rules underneath are the web's, through this crate's existing modules.
//!
//! Pure: every function takes `now`, so tests can pin any moment.

use std::collections::BTreeSet;

use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};

use crate::deadline::{Deadline, compare_tasks, days_until, format_minutes, month_short};
use crate::meetings::{self, Meeting};
use crate::model::{ClassItem, DayIndex, Profile, TaskItem, TaskKind};
use crate::notes::Note;
use crate::term::is_within_term;
use crate::today::{finals_progress, week_of};

/// How the day feels, which tints the status card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    /// No classes (left): sage.
    Free,
    /// Classes on: the accent wash.
    Busy,
    /// Outside the semester: plain.
    Outside,
}

/// The status card: what the picked day looks like, in one glance.
#[derive(Debug, Clone, PartialEq)]
pub struct DayStatus {
    pub mood: Mood,
    /// "TODAY", or "SATURDAY, NOV 21" for another day.
    pub caps: String,
    /// "In class: Biology", "3 classes today", "No classes, you’re free".
    pub title: String,
    /// "Until 11:15 AM · Science Hall 104", or nothing.
    pub line: String,
}

/// "Sep 1 – Dec 19", "from Sep 1", "until Dec 19", or `None`.
pub fn term_range_label(start: Option<NaiveDate>, end: Option<NaiveDate>) -> Option<String> {
    let md = |d: NaiveDate| format!("{} {}", month_short(d), d.day());
    match (start, end) {
        (Some(s), Some(e)) => Some(format!("{} \u{2013} {}", md(s), md(e))),
        (Some(s), None) => Some(format!("from {}", md(s))),
        (None, Some(e)) => Some(format!("until {}", md(e))),
        (None, None) => None,
    }
}

fn plural_classes(n: usize) -> String {
    format!("{n} class{}", if n == 1 { "" } else { "es" })
}

/// "Next: Tomorrow 9:30 AM · Biology, Science Hall 104". The day is named
/// only when the meeting isn't on the day already being talked about.
fn meeting_line(prefix: &str, date: Option<NaiveDate>, m: &Meeting<'_>, today: NaiveDate) -> String {
    let mut when = format_minutes(u32::from(m.start));
    if let Some(date) = date {
        let day = if date == today {
            "Today"
        } else if Some(date) == today.succ_opt() {
            "Tomorrow"
        } else {
            DayIndex::of(date).short_name()
        };
        when = format!("{day} {when}");
    }
    let place = match m.room {
        Some(room) if !room.is_empty() => format!("{}, {room}", m.class.name),
        _ => m.class.name.clone(),
    };
    format!("{prefix}: {when} \u{00B7} {place}")
}

/// What the status card says about `day` (the day picked on the week strip).
pub fn day_status(classes: &[ClassItem], profile: &Profile, day: NaiveDate, now: NaiveDateTime) -> DayStatus {
    let today = now.date();
    let is_today = day == today;
    let caps = if is_today {
        "TODAY".to_owned()
    } else {
        format!(
            "{}, {} {}",
            DayIndex::of(day).long_name(),
            month_short(day),
            day.day()
        )
        .to_uppercase()
    };
    let in_term = |d: NaiveDate| is_within_term(profile.term_start, profile.term_end, d);
    if !in_term(day) {
        return DayStatus {
            mood: Mood::Outside,
            caps,
            title: "Outside your semester".into(),
            line: term_range_label(profile.term_start, profile.term_end)
                .map(|r| format!("Your term runs {r}."))
                .unwrap_or_default(),
        };
    }

    let all = meetings::expand(classes.iter().filter(|c| c.is_active()));
    let on = |d: NaiveDate| {
        if in_term(d) {
            meetings::meetings_on(&all, d)
        } else {
            Vec::new()
        }
    };
    let day_classes = on(day);
    let now_min = (now.hour() * 60 + now.minute()) as u16;
    // Looking ahead from the picked day: from now on today, from its start
    // otherwise.
    let from = if is_today {
        now
    } else {
        day.and_hms_opt(0, 0, 0).unwrap_or(now)
    };
    let next_line = |from: NaiveDateTime| {
        meetings::next_meeting(&all, from, in_term)
            .map(|(m, date)| meeting_line("Next", Some(date), &m, today))
            .unwrap_or_default()
    };

    if day_classes.is_empty() {
        let free_week = week_of(day).iter().all(|d| on(*d).is_empty());
        return DayStatus {
            mood: Mood::Free,
            caps,
            title: if free_week {
                "You’re all free this week!".into()
            } else {
                "No classes, you’re free".into()
            },
            line: next_line(from),
        };
    }

    let count = plural_classes(day_classes.len());
    if !is_today {
        return DayStatus {
            mood: Mood::Busy,
            caps,
            title: count,
            line: meeting_line("First", None, &day_classes[0], today),
        };
    }
    if let Some(m) = day_classes.iter().find(|m| m.start <= now_min && now_min < m.end) {
        let room = m
            .room
            .filter(|r| !r.is_empty())
            .map(|r| format!(" \u{00B7} {r}"))
            .unwrap_or_default();
        return DayStatus {
            mood: Mood::Busy,
            caps,
            title: format!("In class: {}", m.class.name),
            line: format!("Until {}{room}", format_minutes(u32::from(m.end))),
        };
    }
    if let Some(m) = day_classes.iter().find(|m| m.start > now_min) {
        return DayStatus {
            mood: Mood::Busy,
            caps,
            title: format!("{count} today"),
            line: meeting_line("Next", None, m, today),
        };
    }
    DayStatus {
        mood: Mood::Free,
        caps,
        title: "Done for today".into(),
        line: next_line(now),
    }
}

/// The one task Up first puts forward.
#[derive(Debug, Clone, PartialEq)]
pub struct UpFirst<'a> {
    pub task: &'a TaskItem,
    /// More than one task is open, so "Later" can move on to the next.
    pub can_put_off: bool,
    /// An exam before its day: there's nothing to tick off yet, so the card
    /// offers to open it instead of Done.
    pub exam_ahead: bool,
}

/// The soonest open task by deadline, skipping the ones put off with Later
/// this session. Once every task has been put off, it starts again from the
/// top (the iOS rule).
pub fn up_first<'a>(
    tasks: &'a [TaskItem],
    later: &BTreeSet<String>,
    now: NaiveDateTime,
) -> Option<UpFirst<'a>> {
    let mut open: Vec<&TaskItem> = tasks.iter().filter(|t| t.is_live() && !t.done).collect();
    open.sort_by(|a, b| compare_tasks(a, b));
    let task = open
        .iter()
        .find(|t| !later.contains(&t.id))
        .or(open.first())
        .copied()?;
    Some(UpFirst {
        task,
        can_put_off: open.len() > 1,
        exam_ahead: task.kind == TaskKind::Exam && task.due.is_some_and(|d| d > now.date()),
    })
}

/// One tile in Exams ahead.
#[derive(Debug, Clone, PartialEq)]
pub struct ExamTile {
    /// The exam's task id; `None` for the finals tile.
    pub task_id: Option<String>,
    /// Days to go; 0 shows as "Today".
    pub days: i64,
    pub title: String,
    /// The class's name ("Inbox" without one), or the finals date.
    pub detail: String,
    /// The class colour; `None` for finals, which wears the accent.
    pub color: Option<usize>,
    /// Finals only: how far the term has come towards them.
    pub progress: Option<f64>,
}

/// Up to three open exams that haven't passed, soonest first, then finals
/// when they're still ahead.
pub fn exams_ahead(
    tasks: &[TaskItem],
    classes: &[ClassItem],
    profile: &Profile,
    now: NaiveDateTime,
) -> Vec<ExamTile> {
    let mut exams: Vec<&TaskItem> = tasks
        .iter()
        .filter(|t| {
            t.is_live()
                && !t.done
                && t.kind == TaskKind::Exam
                && days_until(Deadline::of(t), now).is_some_and(|d| d >= 0)
        })
        .collect();
    exams.sort_by(|a, b| compare_tasks(a, b));
    let class_of = |id: &str| classes.iter().find(|c| c.id == id && c.is_active());
    let mut tiles: Vec<ExamTile> = exams
        .into_iter()
        .take(3)
        .map(|t| {
            let class = class_of(&t.class_id);
            ExamTile {
                task_id: Some(t.id.clone()),
                days: days_until(Deadline::of(t), now).unwrap_or(0),
                title: t.title.clone(),
                detail: class.map_or_else(|| "Inbox".into(), |c| c.name.clone()),
                // Indigo, as iOS falls back to, when the class is gone.
                color: Some(class.map_or(1, |c| c.color.index())),
                progress: None,
            }
        })
        .collect();
    if let Some(date) = profile.finals_date {
        let days = (date - now.date()).num_days();
        if days >= 0 {
            tiles.push(ExamTile {
                task_id: None,
                days,
                title: "Finals".into(),
                detail: format!("{} {}", month_short(date), date.day()),
                color: None,
                progress: finals_progress(profile.term_start, Some(date), now),
            });
        }
    }
    tiles
}

/// The Notes home's lead notebook: the class on now, or the next to meet.
#[derive(Debug, Clone, PartialEq)]
pub struct ClassUpNext<'a> {
    pub class: &'a ClassItem,
    /// In session right now.
    pub live: bool,
    /// "ON NOW · UNTIL 11:15 AM", "UP NEXT · TOMORROW 9:30 AM".
    pub caps: String,
    /// The meeting's room, when it has one.
    pub room: Option<&'a str>,
}

/// The class in session now, else the next one to meet (up to a week out).
pub fn class_up_next<'a>(
    classes: &'a [ClassItem],
    profile: &Profile,
    now: NaiveDateTime,
) -> Option<ClassUpNext<'a>> {
    let in_term = |d: NaiveDate| is_within_term(profile.term_start, profile.term_end, d);
    let all = meetings::expand(classes.iter().filter(|c| c.is_active()));
    let now_min = (now.hour() * 60 + now.minute()) as u16;
    let room = |m: &Meeting<'a>| m.room.filter(|r| !r.is_empty());
    if in_term(now.date())
        && let Some(m) = meetings::meetings_on(&all, now.date())
            .into_iter()
            .find(|m| m.start <= now_min && now_min < m.end)
    {
        return Some(ClassUpNext {
            class: m.class,
            live: true,
            caps: format!("ON NOW \u{00B7} UNTIL {}", format_minutes(u32::from(m.end))),
            room: room(&m),
        });
    }
    let (m, date) = meetings::next_meeting(&all, now, in_term)?;
    let today = now.date();
    let day = if date == today {
        "TODAY".to_owned()
    } else if Some(date) == today.succ_opt() {
        "TOMORROW".to_owned()
    } else {
        DayIndex::of(date).short_name().to_uppercase()
    };
    Some(ClassUpNext {
        class: m.class,
        live: false,
        caps: format!("UP NEXT \u{00B7} {day} {}", format_minutes(u32::from(m.start))),
        room: room(&m),
    })
}

/// Whether the class is in session right now (Notes' "On now" pill).
pub fn is_live(class: &ClassItem, profile: &Profile, now: NaiveDateTime) -> bool {
    let all = meetings::expand(std::iter::once(class).filter(|c| c.is_active()));
    let mins = (now.hour() * 60 + now.minute()) as u16;
    is_within_term(profile.term_start, profile.term_end, now.date())
        && meetings::meetings_on(&all, now.date())
            .iter()
            .any(|m| m.start <= mins && mins < m.end)
}

/// Today's note for a class, so "Start note" during class reopens it rather
/// than filing a blank twin (iOS NotesView).
pub fn todays_note<'a>(notes: &'a [Note], class_id: &str, today: NaiveDate) -> Option<&'a Note> {
    let day = today.to_string();
    notes
        .iter()
        .filter(|n| n.deleted_at.is_none() && n.class_id == class_id && n.date == day)
        .max_by_key(|n| n.updated_at)
}

/// The most recently edited notes, newest first.
pub fn recently_edited(notes: &[Note], limit: usize) -> Vec<&Note> {
    let mut live: Vec<&Note> = notes.iter().filter(|n| n.deleted_at.is_none()).collect();
    live.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
    live.truncate(limit);
    live
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::parse_date;

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    /// Biology, Mon/Wed 9:30–11:15 in Science Hall 104.
    fn bio() -> ClassItem {
        ClassItem {
            days: vec![DayIndex::new(0).unwrap(), DayIndex::new(2).unwrap()],
            start: 9 * 60 + 30,
            end: 11 * 60 + 15,
            room: Some("Science Hall 104".into()),
            ..ClassItem::new("bio", "Biology")
        }
    }

    fn term() -> Profile {
        Profile {
            term_start: parse_date("2026-09-01"),
            term_end: parse_date("2026-12-19"),
            ..Profile::default()
        }
    }

    fn task(id: &str, due: &str, kind: TaskKind) -> TaskItem {
        TaskItem {
            due: parse_date(due),
            kind,
            class_id: "bio".into(),
            ..TaskItem::new(id, id)
        }
    }

    // 2026-11-16 is a Monday.

    #[test]
    fn status_in_class_then_next_then_done() {
        let during = day_status(&[bio()], &term(), d("2026-11-16"), at("2026-11-16 10:00"));
        assert_eq!(during.mood, Mood::Busy);
        assert_eq!(during.caps, "TODAY");
        assert_eq!(during.title, "In class: Biology");
        assert_eq!(during.line, "Until 11:15 AM · Science Hall 104");

        let before = day_status(&[bio()], &term(), d("2026-11-16"), at("2026-11-16 08:00"));
        assert_eq!(before.title, "1 class today");
        assert_eq!(before.line, "Next: 9:30 AM · Biology, Science Hall 104");

        let after = day_status(&[bio()], &term(), d("2026-11-16"), at("2026-11-16 12:00"));
        assert_eq!(after.mood, Mood::Free);
        assert_eq!(after.title, "Done for today");
        assert_eq!(after.line, "Next: Wed 9:30 AM · Biology, Science Hall 104");
    }

    #[test]
    fn status_for_other_days_free_days_and_outside_the_term() {
        let wed = day_status(&[bio()], &term(), d("2026-11-18"), at("2026-11-16 12:00"));
        assert_eq!(wed.caps, "WEDNESDAY, NOV 18");
        assert_eq!(wed.title, "1 class");
        assert_eq!(wed.line, "First: 9:30 AM · Biology, Science Hall 104");

        let tue = day_status(&[bio()], &term(), d("2026-11-17"), at("2026-11-16 12:00"));
        assert_eq!(tue.mood, Mood::Free);
        assert_eq!(tue.title, "No classes, you’re free");
        assert_eq!(tue.line, "Next: Wed 9:30 AM · Biology, Science Hall 104");

        let empty = day_status(&[], &term(), d("2026-11-17"), at("2026-11-16 12:00"));
        assert_eq!(empty.title, "You’re all free this week!");
        assert_eq!(empty.line, "");

        let outside = day_status(&[bio()], &term(), d("2027-01-04"), at("2026-11-16 12:00"));
        assert_eq!(outside.mood, Mood::Outside);
        assert_eq!(outside.line, "Your term runs Sep 1 – Dec 19.");
    }

    #[test]
    fn term_range_handles_half_set_terms() {
        assert_eq!(
            term_range_label(parse_date("2026-09-01"), None).as_deref(),
            Some("from Sep 1")
        );
        assert_eq!(
            term_range_label(None, parse_date("2026-12-19")).as_deref(),
            Some("until Dec 19")
        );
        assert_eq!(term_range_label(None, None), None);
    }

    #[test]
    fn up_first_takes_the_soonest_and_later_moves_on() {
        let tasks = vec![
            task("essay", "2026-11-20", TaskKind::Assignment),
            task("lab", "2026-11-17", TaskKind::Assignment),
            TaskItem {
                done: true,
                ..task("old", "2026-11-10", TaskKind::Assignment)
            },
        ];
        let now = at("2026-11-16 12:00");
        let none = BTreeSet::new();
        let first = up_first(&tasks, &none, now).unwrap();
        assert_eq!(first.task.id, "lab");
        assert!(first.can_put_off);

        let later: BTreeSet<String> = ["lab".to_owned()].into();
        assert_eq!(up_first(&tasks, &later, now).unwrap().task.id, "essay");
        // Everything put off: back to the top.
        let all: BTreeSet<String> = ["lab".to_owned(), "essay".to_owned()].into();
        assert_eq!(up_first(&tasks, &all, now).unwrap().task.id, "lab");
        assert!(up_first(&[], &none, now).is_none());
    }

    #[test]
    fn an_exam_before_its_day_is_opened_not_ticked() {
        let now = at("2026-11-16 12:00");
        let none = BTreeSet::new();
        let ahead = [task("mid", "2026-11-20", TaskKind::Exam)];
        let pick = up_first(&ahead, &none, now).unwrap();
        assert!(pick.exam_ahead);
        assert!(!pick.can_put_off);
        let today = [task("mid", "2026-11-16", TaskKind::Exam)];
        assert!(!up_first(&today, &none, now).unwrap().exam_ahead);
    }

    fn note(id: &str, class: &str, date: &str, updated: i64) -> Note {
        Note {
            id: id.into(),
            class_id: class.into(),
            task_id: None,
            date: date.into(),
            title: id.into(),
            body: String::new(),
            updated_at: updated,
            deleted_at: None,
        }
    }

    #[test]
    fn up_next_is_the_live_class_or_the_next_one() {
        let classes = [bio()];
        let live = class_up_next(&classes, &term(), at("2026-11-16 10:00")).unwrap();
        assert!(live.live);
        assert_eq!(live.caps, "ON NOW · UNTIL 11:15 AM");
        assert_eq!(live.room, Some("Science Hall 104"));

        let tomorrow = class_up_next(&classes, &term(), at("2026-11-17 12:00")).unwrap();
        assert!(!tomorrow.live);
        assert_eq!(tomorrow.caps, "UP NEXT · TOMORROW 9:30 AM");
        assert_eq!(
            class_up_next(&classes, &term(), at("2026-11-16 12:00"))
                .unwrap()
                .caps,
            "UP NEXT · WED 9:30 AM"
        );
        assert!(class_up_next(&classes, &term(), at("2027-02-01 09:00")).is_none());
    }

    #[test]
    fn todays_note_and_recent_notes() {
        let mut gone = note("gone", "bio", "2026-11-16", 9);
        gone.deleted_at = Some(1);
        let notes = [
            note("old", "bio", "2026-11-09", 5),
            note("today", "bio", "2026-11-16", 3),
            note("other", "chem", "2026-11-16", 7),
            gone,
        ];
        assert_eq!(
            todays_note(&notes, "bio", d("2026-11-16")).map(|n| n.id.as_str()),
            Some("today")
        );
        assert!(todays_note(&notes, "bio", d("2026-11-17")).is_none());
        let recent: Vec<&str> = recently_edited(&notes, 2).iter().map(|n| n.id.as_str()).collect();
        assert_eq!(recent, ["other", "old"]);
    }

    #[test]
    fn exams_ahead_lists_three_then_finals() {
        let now = at("2026-11-16 12:00");
        let tasks = vec![
            task("e1", "2026-11-18", TaskKind::Exam),
            task("e2", "2026-11-25", TaskKind::Exam),
            task("e3", "2026-11-30", TaskKind::Exam),
            task("e4", "2026-12-02", TaskKind::Exam),
            task("past", "2026-11-10", TaskKind::Exam),
            task("hw", "2026-11-17", TaskKind::Assignment),
        ];
        let p = Profile {
            finals_date: parse_date("2026-12-14"),
            ..term()
        };
        let tiles = exams_ahead(&tasks, &[bio()], &p, now);
        let ids: Vec<Option<&str>> = tiles.iter().map(|t| t.task_id.as_deref()).collect();
        assert_eq!(ids, [Some("e1"), Some("e2"), Some("e3"), None]);
        assert_eq!(tiles[0].days, 2);
        assert_eq!(tiles[0].detail, "Biology");
        let finals = &tiles[3];
        assert_eq!((finals.days, finals.detail.as_str()), (28, "Dec 14"));
        assert!(finals.progress.is_some());

        let done = Profile {
            finals_date: parse_date("2026-11-01"),
            ..term()
        };
        assert!(exams_ahead(&[], &[], &done, now).is_empty());
    }

    #[test]
    fn a_class_is_live_only_while_it_meets_in_term() {
        let mut c = ClassItem::new("bio", "Biology");
        c.days = vec![DayIndex::MONDAY];
        c.start = 540;
        c.end = 600;
        let mut p = Profile::default();
        assert!(is_live(&c, &p, at("2026-11-16 09:00")));
        assert!(!is_live(&c, &p, at("2026-11-16 10:00")));
        assert!(!is_live(&c, &p, at("2026-11-17 09:30")));
        p.term_end = NaiveDate::from_ymd_opt(2026, 11, 1);
        assert!(!is_live(&c, &p, at("2026-11-16 09:30")), "after the term");
        p.term_end = None;
        c.archived = true;
        assert!(!is_live(&c, &p, at("2026-11-16 09:30")), "archived");
    }
}
