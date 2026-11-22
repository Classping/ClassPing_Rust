//! Today, as plain data: every string and flag the screen shows, worked out
//! from the planner and the current moment.
//!
//! The web computes these inline in `app/(app)/home/page.tsx`. Here they live
//! in one pure function so they can be tested without a window, and the Slint
//! files stay layout only. `main.rs` copies this into Slint's generated types.

use std::collections::BTreeSet;

use chrono::{Days, NaiveDate, NaiveDateTime, Timelike};
use classping_domain::attention::{normalize_attention_days, split_attention};
use classping_domain::deadline::{Deadline, due_label, format_minutes, short_due};
use classping_domain::estimate::format_estimate;
use classping_domain::home::{DayStatus, ExamTile, day_status, exams_ahead, up_first};
use classping_domain::initials::class_initials;
use classping_domain::meetings::{self, Meeting};
use classping_domain::online::{join_label, joinable_now};
use classping_domain::term::is_within_term;
use classping_domain::today::{
    countdown, day_caption, greeting, long_today, plan_heading, tonight_picks, week_chip, week_of,
    week_range_label,
};
use classping_domain::{ClassItem, DayIndex, Profile, TaskItem};

#[derive(Debug, Clone, PartialEq)]
pub struct DayCell {
    pub weekday: String,
    pub date: u32,
    pub caption: String,
    pub has_classes: bool,
    pub has_due: bool,
    /// The colours of the day's first three classes, in order (iOS's dots).
    pub dots: Vec<usize>,
    pub selected: bool,
    pub is_today: bool,
    /// Days from today, what selecting this cell sets the offset to.
    pub offset: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassState {
    Upcoming,
    Now,
    Done,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClassRow {
    pub key: String,
    pub class_id: String,
    /// "11:00", the big number.
    pub start: String,
    /// "12:40 PM", under it.
    pub end: String,
    pub name: String,
    /// Room and course code.
    pub detail: String,
    pub initials: String,
    pub color: usize,
    pub state: ClassState,
    pub bell: String,
    // What the card shows once it's opened (iOS `ClassCard.details`).
    /// "Mon · Wed · Fri".
    pub days: String,
    /// "9:00 – 10:15 AM".
    pub time: String,
    pub room: String,
    pub teacher: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TaskRow {
    pub id: String,
    pub title: String,
    pub due_text: String,
    pub urgent: bool,
    /// "BIO · ~45 min" or "Exam · Wed, Dec 16".
    pub meta: String,
    pub color: usize,
    pub show_start: bool,
}

/// The Up first card (iOS `UpFirstCard`): the soonest open task.
#[derive(Debug, Clone, PartialEq)]
pub struct UpFirstView {
    pub id: String,
    pub title: String,
    /// The class's name, or "Inbox".
    pub place: String,
    /// "Due tomorrow", drawn in the danger ink when `urgent`.
    pub due_text: String,
    pub urgent: bool,
    pub color: usize,
    pub exam: bool,
    /// An exam before its day: Open instead of Done.
    pub exam_ahead: bool,
    /// More than one task is open, so Later can show the next.
    pub can_put_off: bool,
}

/// One chip under "My classes".
#[derive(Debug, Clone, PartialEq)]
pub struct ClassChip {
    pub id: String,
    pub name: String,
    pub color: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NextClass {
    pub name: String,
    pub slot: String,
    /// "2h 05m", or `None` for "Now".
    pub countdown: Option<String>,
    /// The meeting link, while an online class is in its join window.
    pub join_url: Option<String>,
    /// "Join on Zoom".
    pub join_label: String,
}

/// What sits under the week strip when there are no class cards.
#[derive(Debug, Clone, PartialEq)]
pub enum DayNote {
    /// Classes to show; no note.
    None,
    OutsideTerm,
    /// "Saturday is free".
    Free(String),
    /// Today with nothing on: Tonight's subtitle already says so.
    Quiet,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TodayView {
    pub first_run: bool,
    pub greeting: String,
    pub today_line: String,
    pub week_label: String,
    pub week_chip: String,
    pub days: Vec<DayCell>,
    pub schedule_title: String,
    pub schedule_aside: String,
    pub classes: Vec<ClassRow>,
    pub day_note: DayNote,
    pub plan_heading: String,
    pub plan_subtitle: String,
    pub tonight: Vec<TaskRow>,
    pub next_class: Option<NextClass>,
    /// The status card for the picked day.
    pub status: DayStatus,
    pub up_first: Option<UpFirstView>,
    pub exams: Vec<ExamTile>,
    pub class_chips: Vec<ClassChip>,
    pub coming_up: Vec<TaskRow>,
    pub open_tasks: usize,
}

/// "Sunday, November 22", for Notes' header too.
pub fn long_today_text(day: NaiveDate) -> String {
    long_today(day)
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "es" })
}

/// "11:00": the 12-hour clock without AM/PM, for the class card's big number.
fn clock(mins: u16) -> String {
    let h = mins / 60;
    let h12 = if h.is_multiple_of(12) { 12 } else { h % 12 };
    format!("{h12}:{:02}", mins % 60)
}

fn minutes_of(now: NaiveDateTime) -> u16 {
    (now.hour() * 60 + now.minute()) as u16
}

/// Build the whole screen. `offset` is the selected day, in days from today;
/// `later` holds the tasks put off with Up first's Later this session.
pub fn build(
    classes: &[ClassItem],
    tasks: &[TaskItem],
    profile: &Profile,
    now: NaiveDateTime,
    offset: i64,
    later: &BTreeSet<String>,
) -> TodayView {
    let active: Vec<&ClassItem> = classes.iter().filter(|c| c.is_active()).collect();
    let live: Vec<TaskItem> = tasks.iter().filter(|t| t.is_live()).cloned().collect();
    let all_meetings = meetings::expand(active.iter().copied());
    let today = now.date();
    let selected = shift(today, offset);
    let in_term = |d: NaiveDate| is_within_term(profile.term_start, profile.term_end, d);
    let meetings_on = |d: NaiveDate| {
        if in_term(d) {
            meetings::meetings_on(&all_meetings, d)
        } else {
            Vec::new()
        }
    };
    let now_min = minutes_of(now);
    let todays = meetings_on(today);
    let left_today = todays.iter().filter(|m| m.end > now_min).count();

    let attention_days = normalize_attention_days(profile.attention_days);
    let split = split_attention(&live, now, attention_days);
    let first = up_first(&live, later, now);
    let first_id = first.as_ref().map(|f| f.task.id.clone());
    let class_of = |id: &str| active.iter().find(|c| c.id == id).copied();

    let first_name = profile.first_name();
    let greet = if first_name.is_empty() {
        greeting(now.hour()).to_string()
    } else {
        format!("{}, {first_name}", greeting(now.hour()))
    };

    let today_line = if active.is_empty() {
        long_today(today)
    } else if todays.is_empty() {
        format!("{} · No classes today", long_today(today))
    } else {
        format!("{} · {} today", long_today(today), plural(todays.len(), "class"))
    };

    let week = week_of(selected);
    let days = week
        .iter()
        .map(|&d| DayCell {
            weekday: DayIndex::of(d).short_name().into(),
            date: chrono::Datelike::day(&d),
            caption: day_caption(meetings_on(d).len(), d, in_term(d)),
            has_classes: !meetings_on(d).is_empty(),
            has_due: live.iter().any(|t| !t.done && t.due == Some(d)),
            dots: meetings_on(d)
                .iter()
                .take(3)
                .map(|m| m.class.color.index())
                .collect(),
            selected: d == selected,
            is_today: d == today,
            offset: (d - today).num_days(),
        })
        .collect();

    let day_classes = meetings_on(selected);
    let class_rows: Vec<ClassRow> = day_classes
        .iter()
        .map(|m| class_row(m, if offset == 0 { Some(now_min) } else { None }, offset < 0))
        .collect();
    let day_note = if !in_term(selected) {
        DayNote::OutsideTerm
    } else if !class_rows.is_empty() {
        DayNote::None
    } else if offset != 0 {
        DayNote::Free(format!("{} is free", DayIndex::of(selected).long_name()))
    } else {
        DayNote::Quiet
    };

    let picks = tonight_picks(
        live.iter().filter(|t| Some(&t.id) != first_id.as_ref()),
        now,
        3,
        7,
    );
    let tonight = picks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let due = due_label(Deadline::of(t), now);
            let cls = class_of(&t.class_id);
            let tag = cls
                .map(|c| {
                    if c.short.is_empty() {
                        c.name.clone()
                    } else {
                        c.short.clone()
                    }
                })
                .unwrap_or_else(|| t.kind.label().into());
            let meta = match t.estimate_minutes.and_then(format_estimate) {
                Some(e) => format!("{tag} · {e}"),
                None => tag,
            };
            TaskRow {
                id: t.id.clone(),
                title: t.title.clone(),
                show_start: i == 0 && due.urgent,
                due_text: due.text,
                urgent: due.urgent,
                meta,
                color: cls.map_or(1, |c| c.color.index()),
            }
        })
        .collect();

    // An online meeting that's on now, or starts within 10 minutes, takes over
    // the Next class card with a Join button: the one moment the link matters.
    let now_min = i32::try_from(now.hour() * 60 + now.minute()).unwrap_or(0);
    let joinable = in_term(today)
        .then(|| joinable_now(&all_meetings, DayIndex::of(today), now_min))
        .flatten();
    let slot = |m: &Meeting<'_>, date: NaiveDate| {
        let room = m.room.map(|r| format!(" · {r}")).unwrap_or_default();
        format!(
            "{} {} – {}{room}",
            DayIndex::of(date).short_name(),
            format_minutes(u32::from(m.start)),
            format_minutes(u32::from(m.end))
        )
    };
    let next = if let Some(m) = &joinable {
        let url = m.class.meeting_url.clone();
        Some(NextClass {
            name: m.class.name.clone(),
            slot: slot(m, today),
            countdown: (now_min < i32::from(m.start)).then(|| format!("{}m", i32::from(m.start) - now_min)),
            join_label: url.as_deref().map(join_label).unwrap_or_default(),
            join_url: url,
        })
    } else {
        meetings::next_meeting(&all_meetings, now, in_term).map(|(m, date)| {
            let start = date
                .and_hms_opt(u32::from(m.start / 60), u32::from(m.start % 60), 0)
                .unwrap_or(now);
            NextClass {
                name: m.class.name.clone(),
                slot: slot(&m, date),
                countdown: countdown(now, start),
                join_url: None,
                join_label: String::new(),
            }
        })
    };

    let up_first_view = first.map(|f| {
        let t = f.task;
        let cls = class_of(&t.class_id);
        let due = due_label(Deadline::of(t), now);
        UpFirstView {
            id: t.id.clone(),
            title: t.title.clone(),
            place: cls.map_or_else(|| "Inbox".into(), |c| c.name.clone()),
            due_text: up_first_due(t, due.text),
            urgent: due.urgent,
            color: cls.map_or(1, |c| c.color.index()),
            exam: t.kind == classping_domain::TaskKind::Exam,
            exam_ahead: f.exam_ahead,
            can_put_off: f.can_put_off,
        }
    });

    let coming_up = split
        .attention
        .iter()
        .chain(split.upcoming.iter())
        .filter(|t| Some(&t.id) != first_id.as_ref())
        .take(5)
        .map(|t| {
            let due = due_label(Deadline::of(t), now);
            TaskRow {
                id: t.id.clone(),
                title: t.title.clone(),
                meta: format!("{} · {}", t.kind.label(), short_due(Deadline::of(t))),
                due_text: due.text,
                urgent: due.urgent,
                color: class_of(&t.class_id).map_or(1, |c| c.color.index()),
                show_start: false,
            }
        })
        .collect();

    TodayView {
        first_run: active.is_empty(),
        greeting: greet,
        today_line,
        week_label: week_range_label(&week),
        week_chip: week_chip(selected, today),
        days,
        schedule_title: if offset == 0 {
            "Today’s classes".into()
        } else {
            format!("{}’s classes", DayIndex::of(selected).long_name())
        },
        schedule_aside: plural(class_rows.len(), "class"),
        classes: class_rows,
        day_note,
        plan_heading: plan_heading(now.hour()).into(),
        plan_subtitle: if left_today == 0 {
            "You’re free, here’s what’s worth an hour".into()
        } else {
            format!("{} left, then this", plural(left_today, "class"))
        },
        tonight,
        next_class: next,
        status: day_status(classes, profile, selected, now),
        up_first: up_first_view,
        exams: exams_ahead(&live, classes, profile, now),
        class_chips: active
            .iter()
            .map(|c| ClassChip {
                id: c.id.clone(),
                name: c.name.clone(),
                color: c.color.index(),
            })
            .collect(),
        coming_up,
        open_tasks: live.iter().filter(|t| !t.done).count(),
    }
}

fn shift(day: NaiveDate, offset: i64) -> NaiveDate {
    let n = Days::new(offset.unsigned_abs());
    if offset >= 0 { day + n } else { day - n }
}

fn class_row(m: &Meeting<'_>, now_min: Option<u16>, past_day: bool) -> ClassRow {
    let c = m.class;
    let state = match now_min {
        _ if past_day => ClassState::Done,
        Some(n) if n >= m.start && n <= m.end => ClassState::Now,
        Some(n) if n > m.end => ClassState::Done,
        _ => ClassState::Upcoming,
    };
    let detail = [m.room.unwrap_or_default(), c.short.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    ClassRow {
        key: m.key(),
        class_id: c.id.clone(),
        start: clock(m.start),
        end: format_minutes(u32::from(m.end)),
        name: c.name.clone(),
        detail,
        initials: class_initials(&c.name),
        color: c.color.index(),
        state,
        bell: format_minutes(u32::from(m.start)),
        days: meeting_days(m),
        time: format!("{} – {}", clock(m.start), format_minutes(u32::from(m.end))),
        room: m.room.unwrap_or_default().into(),
        teacher: extra_text(c, "instructor"),
        note: extra_text(c, "notes"),
    }
}

/// The meeting's own days, Monday first: "Mon · Wed · Fri".
fn meeting_days(m: &Meeting<'_>) -> String {
    let mut days = m.days.to_vec();
    days.sort();
    let names: Vec<&str> = days.iter().map(|d| d.short_name()).collect();
    names.join(" · ")
}

/// A class detail the desktop keeps in `extra` (teacher, note).
fn extra_text(c: &ClassItem, key: &str) -> String {
    let text = c.extra.get(key).and_then(|v| v.as_str());
    text.unwrap_or_default().trim().into()
}

/// "Overdue · was due Fri, Nov 20": how late, not only that it is (iOS
/// `UpFirstCard.dueText`).
fn up_first_due(t: &TaskItem, text: String) -> String {
    let Some(date) = t.due.filter(|_| text == "Overdue") else {
        return text;
    };
    let day = Deadline {
        date: Some(date),
        time: None,
    };
    format!("Overdue · was due {}", short_due(day))
}

#[cfg(test)]
mod tests {
    use super::*;
    use classping_domain::deadline::{parse_date, parse_time};
    use classping_domain::{SubjectColor, TaskKind};

    fn at(s: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()
    }

    fn day(i: u8) -> DayIndex {
        DayIndex::new(i).unwrap()
    }

    fn bio() -> ClassItem {
        ClassItem {
            short: "BIO 110".into(),
            color: SubjectColor::Teal,
            days: vec![day(0), day(2)],
            start: 9 * 60,
            end: 10 * 60 + 15,
            room: Some("Sci 204".into()),
            ..ClassItem::new("bio", "Cell Biology")
        }
    }

    fn task(id: &str, due: &str, time: Option<&str>) -> TaskItem {
        TaskItem {
            class_id: "bio".into(),
            due: parse_date(due),
            due_time: time.and_then(parse_time),
            ..TaskItem::new(id, id)
        }
    }

    /// Nothing put off with Later.
    fn none() -> BTreeSet<String> {
        BTreeSet::new()
    }

    fn profile() -> Profile {
        Profile {
            username: "kelvin.wilch".into(),
            ..Profile::default()
        }
    }

    #[test]
    fn the_week_shows_each_days_class_colours() {
        // 2026-11-16 is a Monday.
        let v = build(&[bio()], &[], &profile(), at("2026-11-16 08:00"), 0, &none());
        let teal = SubjectColor::Teal.index();
        let dots: Vec<&[usize]> = v.days.iter().map(|d| d.dots.as_slice()).collect();
        assert_eq!(dots[0], [teal]);
        assert!(dots[1].is_empty());
        assert_eq!(dots[2], [teal]);
    }

    #[test]
    fn an_opened_class_card_says_when_where_and_who() {
        let mut c = bio();
        c.extra.insert("instructor".into(), " Dr. Okafor ".into());
        let v = build(&[c], &[], &profile(), at("2026-11-16 08:00"), 0, &none());
        let row = &v.classes[0];
        assert_eq!(row.days, "Mon · Wed");
        assert_eq!(row.time, "9:00 – 10:15 AM");
        assert_eq!(row.room, "Sci 204");
        assert_eq!(row.teacher, "Dr. Okafor");
        assert_eq!(row.note, "");
    }

    #[test]
    fn overdue_work_up_first_says_when_it_was_due() {
        let late = [task("t", "2026-11-13", Some("09:00"))];
        let v = build(&[bio()], &late, &profile(), at("2026-11-16 08:00"), 0, &none());
        assert_eq!(v.up_first.unwrap().due_text, "Overdue · was due Fri, Nov 13");
        let soon = [task("t", "2026-11-17", None)];
        let v = build(&[bio()], &soon, &profile(), at("2026-11-16 08:00"), 0, &none());
        assert_eq!(v.up_first.unwrap().due_text, "Due tomorrow");
    }

    #[test]
    fn first_run_has_no_classes() {
        let v = build(&[], &[], &Profile::default(), at("2026-11-16 09:30"), 0, &none());
        assert!(v.first_run);
        assert_eq!(v.greeting, "Good morning");
        assert_eq!(v.today_line, "Monday, November 16");
    }

    #[test]
    fn today_shows_the_class_in_progress() {
        // Monday 09:30: Biology is on now.
        let v = build(&[bio()], &[], &profile(), at("2026-11-16 09:30"), 0, &none());
        assert_eq!(v.greeting, "Good morning, kelvin");
        assert_eq!(v.today_line, "Monday, November 16 · 1 class today");
        assert_eq!(v.classes.len(), 1);
        let row = &v.classes[0];
        assert_eq!(row.state, ClassState::Now);
        assert_eq!(row.start, "9:00");
        assert_eq!(row.end, "10:15 AM");
        assert_eq!(row.detail, "Sci 204 · BIO 110");
        assert_eq!(row.initials, "CB");
        assert_eq!(v.plan_subtitle, "1 class left, then this");
        // The next meeting is Wednesday's.
        let next = v.next_class.unwrap();
        assert_eq!(next.slot, "Wed 9:00 AM – 10:15 AM · Sci 204");
        assert_eq!(next.countdown.as_deref(), Some("1d 23h"));
    }

    #[test]
    fn week_strip_marks_classes_and_due_days() {
        let tasks = [task("essay", "2026-11-18", None)];
        let v = build(&[bio()], &tasks, &profile(), at("2026-11-16 12:00"), 0, &none());
        assert_eq!(v.week_label, "NOV 16 – 22");
        assert_eq!(v.week_chip, "This week");
        assert_eq!(v.days[0].caption, "1 class");
        assert!(v.days[0].selected && v.days[0].is_today);
        assert_eq!(v.days[1].caption, "Free");
        assert!(v.days[2].has_due);
        assert_eq!(v.days[5].caption, "–");
        assert_eq!(v.days[6].offset, 6);
    }

    #[test]
    fn up_first_takes_the_soonest_and_tonight_skips_it() {
        let mut exam = task("Midterm", "2026-11-17", Some("09:00"));
        exam.kind = TaskKind::Exam;
        let mut essay = task("Essay", "2026-11-19", None);
        essay.estimate_minutes = Some(90);
        let lab = task("Lab report", "2026-11-30", None);
        let tasks = [exam, essay, lab];
        let v = build(&[bio()], &tasks, &profile(), at("2026-11-16 18:00"), 0, &none());

        let first = v.up_first.unwrap();
        assert_eq!(first.title, "Midterm");
        assert_eq!(first.place, "Cell Biology");
        assert!(first.exam && first.exam_ahead && first.can_put_off);

        assert_eq!(v.plan_heading, "Tonight");
        let titles: Vec<&str> = v.tonight.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, ["Essay"]);
        assert_eq!(v.tonight[0].meta, "BIO 110 · ~1 h 30");

        let coming: Vec<&str> = v.coming_up.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(coming, ["Essay", "Lab report"]);
        assert_eq!(v.open_tasks, 3);

        // Later puts the exam off: the essay comes up and the exam returns to
        // the lists.
        let later: BTreeSet<String> = ["Midterm".to_owned()].into();
        let v = build(&[bio()], &tasks, &profile(), at("2026-11-16 18:00"), 0, &later);
        assert_eq!(v.up_first.unwrap().title, "Essay");
        assert_eq!(v.exams.len(), 1);
    }

    #[test]
    fn another_day_says_when_it_is_free() {
        let v = build(&[bio()], &[], &profile(), at("2026-11-16 12:00"), 1, &none());
        assert_eq!(v.day_note, DayNote::Free("Tuesday is free".into()));
        let v = build(&[bio()], &[], &profile(), at("2026-11-16 12:00"), 2, &none());
        assert_eq!(v.schedule_title, "Wednesday’s classes");
        assert_eq!(v.classes[0].state, ClassState::Upcoming);
        let v = build(&[bio()], &[], &profile(), at("2026-11-16 12:00"), -7, &none());
        assert_eq!(v.classes[0].state, ClassState::Done);
    }

    #[test]
    fn outside_the_term_nothing_is_plotted() {
        let p = Profile {
            term_end: parse_date("2026-11-01"),
            ..profile()
        };
        let v = build(&[bio()], &[], &p, at("2026-11-16 08:00"), 0, &none());
        assert_eq!(v.day_note, DayNote::OutsideTerm);
        assert!(v.classes.is_empty());
        assert!(v.next_class.is_none());
    }

    #[test]
    fn exams_ahead_ends_with_finals_and_chips_list_classes() {
        let v = build(&[bio()], &[], &profile(), at("2026-11-16 08:00"), 0, &none());
        assert!(v.exams.is_empty());
        assert_eq!(v.class_chips.len(), 1);
        assert_eq!(v.class_chips[0].name, "Cell Biology");

        let p = Profile {
            finals_date: parse_date("2026-12-10"),
            term_start: parse_date("2026-09-01"),
            ..profile()
        };
        let v = build(&[], &[], &p, at("2026-11-16 08:00"), 0, &none());
        assert_eq!(v.exams.len(), 1);
        assert_eq!((v.exams[0].days, v.exams[0].detail.as_str()), (24, "Dec 10"));
        assert!(v.exams[0].progress.unwrap() > 0.7);
    }
}
