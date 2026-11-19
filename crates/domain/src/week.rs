//! The week planner: a Monday-to-Sunday grid of class blocks.
//!
//! Web contract: `app/(app)/week/page.tsx` (`WeekScreen`, `ClassBlock`,
//! `ClassSheet`). The page computes its grid inline; the same rules live here
//! as plain functions so they're tested without a window:
//!
//! - the grid hugs the timetable (8–5 by default, wider for a 7am lecture);
//! - each column only fills in on days inside the semester;
//! - the "now" line and the "starts soon" banner only exist on this week;
//! - classes without a timetable are listed under "Not yet scheduled".
//!
//! An online class in its join window (`lib/online-class.ts`) takes over the
//! banner with a Join button, gets a dot on its block, and its sheet offers
//! Join instead of the plain link.

use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, Timelike};
use serde_json::Value;

use crate::deadline::format_minutes;
use crate::meetings::{Meeting, expand, is_unscheduled};
use crate::model::{ClassItem, DayIndex, Profile, SubjectColor};
use crate::online::{is_join_open, join_label, joinable_now};
use crate::term::is_within_term;
use crate::today::{week_of, week_range_label};

pub const DEFAULT_START_HOUR: u16 = 8;
pub const DEFAULT_END_HOUR: u16 = 17;
/// Vertical scale of the grid. The desktop has room for more than the
/// phone's 62px, so the app may scale `top`/`height` uniformly.
pub const PX_PER_HOUR: f32 = 62.0;
/// A block never draws shorter than this, so a 15-minute slot stays tappable.
pub const MIN_BLOCK_PX: f32 = 34.0;
/// "Starts soon" shows for a class starting within this many minutes.
pub const BANNER_MINUTES: i32 = 60;

const DAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];
const DAY_FULL: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const DAY_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// "This Week", "Next Week", "Last Week", "In 3 Weeks", "2 Weeks Ago".
pub fn week_label(offset: i64) -> String {
    match offset {
        0 => "This Week".into(),
        1 => "Next Week".into(),
        -1 => "Last Week".into(),
        n if n > 0 => format!("In {n} Weeks"),
        n => format!("{} Weeks Ago", -n),
    }
}

/// The hours the grid spans: never less than 8–5, stretched to fit every
/// meeting so nothing renders off the plot.
pub fn grid_hours(meetings: &[Meeting<'_>]) -> (u16, u16) {
    let start = meetings
        .iter()
        .map(|m| m.start / 60)
        .fold(DEFAULT_START_HOUR, u16::min);
    let end = meetings
        .iter()
        .map(|m| m.end.div_ceil(60))
        .fold(DEFAULT_END_HOUR, u16::max);
    (start, end)
}

/// Minutes from midnight → pixels from the top of the grid.
pub fn y_of(minutes: i32, start_hour: u16) -> f32 {
    (minutes - i32::from(start_hour) * 60) as f32 / 60.0 * PX_PER_HOUR
}

/// "1:05 PM" → "1:05": the block's time without AM/PM.
fn bare_time(minutes: u16) -> String {
    let t = format_minutes(u32::from(minutes));
    t.trim_end_matches(" AM").trim_end_matches(" PM").to_owned()
}

/// The hour gutter's label: 12-hour, no suffix (13 → "1").
fn hour_label(h: u16) -> String {
    (if h > 12 { h - 12 } else { h }).to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct DayHead {
    /// "MON".
    pub name: &'static str,
    /// Day of the month.
    pub date: u32,
    pub today: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HourLine {
    pub label: String,
    pub y: f32,
}

/// One class meeting drawn in one column.
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    /// The web's `meetingKey`.
    pub key: String,
    pub column: usize,
    pub short: String,
    /// "9:00".
    pub time: String,
    pub top: f32,
    pub height: f32,
    pub color: SubjectColor,
    /// Screen readers: "Cell Biology, 9:00 AM".
    pub label: String,
    /// Online and in its join window: a dot says "joinable".
    pub live: bool,
}

/// The Join banner: an online class on today's column that's on now or
/// starts within ten minutes.
#[derive(Debug, Clone, PartialEq)]
pub struct JoinBanner {
    pub name: String,
    /// "Live now · online" or "Starts in 6 min · online".
    pub status: String,
    pub url: String,
    /// "Join on Zoom".
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Banner {
    /// "Cell Biology starts soon".
    pub title: String,
    /// "9:00 AM · that's in 25 minutes".
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WeekGrid {
    pub label: String,
    /// "NOV 16 – 22".
    pub range: String,
    pub dates: [NaiveDate; 7],
    pub heads: Vec<DayHead>,
    pub hours: Vec<HourLine>,
    pub height: f32,
    pub blocks: Vec<Block>,
    /// Where the coral "now" line sits, while today is on screen and inside
    /// the plotted hours.
    pub now_y: Option<f32>,
    /// The column of today, on this week only.
    pub today_col: Option<usize>,
    /// Shown when every day of the week is outside the semester.
    pub out_of_term: Option<String>,
    /// (class id, name) of subjects added before their timetable.
    pub unscheduled: Vec<(String, String)>,
    pub banner: Option<Banner>,
    /// Replaces `banner` when present.
    pub join: Option<JoinBanner>,
}

/// "Nov 20 – Mar 14", "from Nov 20", "until Mar 14", or nothing
/// (`termRangeLabel` in the web's `lib/time.ts`).
pub fn term_range_label(start: Option<NaiveDate>, end: Option<NaiveDate>) -> Option<String> {
    let fmt = |d: NaiveDate| d.format("%b %-d").to_string();
    match (start, end) {
        (Some(s), Some(e)) => Some(format!("{} – {}", fmt(s), fmt(e))),
        (Some(s), None) => Some(format!("from {}", fmt(s))),
        (None, Some(e)) => Some(format!("until {}", fmt(e))),
        (None, None) => None,
    }
}

/// Everything the week screen shows for the week `offset` weeks from the one
/// holding `now`. `classes` are the active ones (not archived or deleted).
pub fn build(classes: &[ClassItem], profile: &Profile, now: NaiveDateTime, offset: i64) -> WeekGrid {
    let today = now.date();
    let base = week_of(today);
    let shift = |d: NaiveDate| {
        let days = Days::new(offset.unsigned_abs() * 7);
        if offset >= 0 { d + days } else { d - days }
    };
    let dates: [NaiveDate; 7] = std::array::from_fn(|i| shift(base[i]));
    let today_col = (offset == 0).then(|| usize::from(DayIndex::of(today).get()));
    let now_min = i32::try_from(now.hour() * 60 + now.minute()).unwrap_or(0);

    let meetings = expand(classes);
    let in_term: Vec<bool> = dates
        .iter()
        .map(|d| is_within_term(profile.term_start, profile.term_end, *d))
        .collect();
    let out_of_term = (in_term.iter().all(|v| !v) && !meetings.is_empty()).then(|| {
        let range = term_range_label(profile.term_start, profile.term_end)
            .map(|r| format!(" ({r})"))
            .unwrap_or_default();
        format!("This week is outside your semester{range}, nothing is timetabled.")
    });

    let (start_hour, end_hour) = grid_hours(&meetings);
    let y = |m: i32| y_of(m, start_hour);

    // The joinable online meeting on today's column, if any.
    let joinable = today_col
        .filter(|c| in_term[*c])
        .and_then(|c| DayIndex::new(u8::try_from(c).ok()?))
        .and_then(|day| joinable_now(&meetings, day, now_min));
    let join = joinable.as_ref().and_then(|m| {
        let url = m.class.meeting_url.clone()?;
        let start = i32::from(m.start);
        Some(JoinBanner {
            name: m.class.name.clone(),
            status: if now_min >= start {
                "Live now · online".into()
            } else {
                format!("Starts in {} min · online", start - now_min)
            },
            label: join_label(&url),
            url,
        })
    });
    let live_key = joinable.as_ref().map(Meeting::key);

    let mut blocks = Vec::new();
    // Columns are 0..7, so every one is a valid day.
    let columns = (0u8..7)
        .filter_map(DayIndex::new)
        .map(|d| (usize::from(d.get()), d));
    for (col, day) in columns.filter(|(i, _)| in_term[*i]) {
        for m in meetings.iter().filter(|m| m.meets_on(day)) {
            let (top, bottom) = (y(i32::from(m.start)), y(i32::from(m.end)));
            blocks.push(Block {
                key: m.key(),
                column: col,
                short: m.class.short.clone(),
                time: bare_time(m.start),
                top,
                height: (bottom - top).max(MIN_BLOCK_PX),
                color: m.class.color,
                live: Some(col) == today_col && live_key.as_deref() == Some(m.key().as_str()),
                label: format!("{}, {}", m.class.name, format_minutes(u32::from(m.start))),
            });
        }
    }

    let now_y = today_col
        .filter(|_| (i32::from(start_hour) * 60..=i32::from(end_hour) * 60).contains(&now_min))
        .map(|_| y(now_min));

    // The next class today starting within the hour.
    let banner = today_col
        .filter(|c| in_term[*c])
        .and_then(|col| {
            let day = DayIndex::new(u8::try_from(col).ok()?)?;
            meetings
                .iter()
                .filter(|m| m.meets_on(day) && i32::from(m.start) > now_min)
                .min_by_key(|m| m.start)
        })
        .filter(|m| i32::from(m.start) - now_min <= BANNER_MINUTES)
        .map(|m| Banner {
            title: format!("{} starts soon", m.class.name),
            detail: format!(
                "{} · that's in {} minutes",
                format_minutes(u32::from(m.start)),
                i32::from(m.start) - now_min
            ),
        });

    WeekGrid {
        label: week_label(offset),
        range: week_range_label(&dates),
        dates,
        heads: dates
            .iter()
            .enumerate()
            .map(|(i, d)| DayHead {
                name: DAYS[i],
                date: d.day(),
                today: Some(i) == today_col,
            })
            .collect(),
        hours: (start_hour..=end_hour)
            .map(|h| HourLine {
                label: hour_label(h),
                y: y(i32::from(h) * 60),
            })
            .collect(),
        height: f32::from(end_hour - start_hour) * PX_PER_HOUR,
        blocks,
        now_y,
        today_col,
        out_of_term,
        // Fully online classes have no meetings by design; they aren't
        // waiting for a timetable.
        unscheduled: classes
            .iter()
            .filter(|c| is_unscheduled(c) && !c.async_online)
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect(),
        banner,
        join,
    }
}

/// One line of the class sheet: label, value, and whether the value is a
/// "Not set" placeholder.
#[derive(Debug, Clone, PartialEq)]
pub struct DetailRow {
    pub label: &'static str,
    pub value: String,
    pub hint: String,
    pub muted: bool,
}

/// The sheet that opens from a block (`ClassSheet`).
#[derive(Debug, Clone, PartialEq)]
pub struct ClassDetail {
    pub class_id: String,
    pub name: String,
    pub short: String,
    pub color: SubjectColor,
    /// "Thursday, Nov 19".
    pub day_line: String,
    pub rows: Vec<DetailRow>,
    /// The note the student left on the class, if any.
    pub note: Option<String>,
    pub meeting_url: Option<String>,
    /// The meeting is in its join window right now (today's column only).
    pub join_open: bool,
    /// "Join on Zoom".
    pub join_label: String,
}

fn extra_text<'a>(c: &'a ClassItem, key: &str) -> Option<&'a str> {
    c.extra
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

/// The class sheet for the meeting with `key`, opened from column `col` of a
/// week whose dates are `dates`. `now` decides whether Join is open.
pub fn class_detail(
    classes: &[ClassItem],
    key: &str,
    col: usize,
    dates: &[NaiveDate; 7],
    now: NaiveDateTime,
) -> Option<ClassDetail> {
    let meetings = expand(classes);
    let m = meetings.iter().find(|m| m.key() == key)?;
    let c = m.class;
    let day = DayIndex::new(u8::try_from(col).ok()?)?;
    let row = |label, value: String, muted| DetailRow {
        label,
        value,
        hint: String::new(),
        muted,
    };
    let mut rows = vec![DetailRow {
        label: "Time",
        value: format!(
            "{} – {}",
            format_minutes(u32::from(m.start)),
            format_minutes(u32::from(m.end))
        ),
        hint: format!("{} min", m.end.saturating_sub(m.start)),
        muted: false,
    }];
    let room = m.room.filter(|r| !r.trim().is_empty());
    rows.push(row("Room", room.unwrap_or("Not set").to_owned(), room.is_none()));
    let teacher = extra_text(c, "instructor");
    rows.push(row(
        "Teacher",
        teacher.unwrap_or("Not set").to_owned(),
        teacher.is_none(),
    ));
    let mut other: Vec<DayIndex> = m.days.iter().copied().filter(|d| *d != day).collect();
    other.sort_unstable();
    other.dedup();
    if !other.is_empty() {
        let names: Vec<_> = other.iter().map(|d| DAY_SHORT[usize::from(d.get())]).collect();
        rows.push(row("Also on", names.join(" · "), false));
    }
    if let Some(credits) = c.extra.get("credits").and_then(Value::as_f64) {
        rows.push(row("Credits", credits.to_string(), false));
    }
    // `alarm` is on unless the class turned it off (the web's default).
    let alarm = c.extra.get("alarm").and_then(Value::as_bool).unwrap_or(true);
    rows.push(row(
        "Reminder",
        if alarm {
            format!("{} min before", c.remind_before)
        } else {
            "Off".into()
        },
        !alarm,
    ));
    let date = dates.get(col)?;
    Some(ClassDetail {
        class_id: c.id.clone(),
        name: c.name.clone(),
        short: c.short.clone(),
        color: c.color,
        day_line: format!("{}, {}", DAY_FULL[col], date.format("%b %-d")),
        rows,
        note: extra_text(c, "notes").map(str::to_owned),
        join_open: c.meeting_url.is_some()
            && *date == now.date()
            && is_join_open(m, day, i32::try_from(now.hour() * 60 + now.minute()).unwrap_or(0)),
        join_label: c.meeting_url.as_deref().map(join_label).unwrap_or_default(),
        meeting_url: c.meeting_url.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::{parse_date, parse_time};

    fn at(day: &str, time: &str) -> NaiveDateTime {
        parse_date(day).unwrap().and_time(parse_time(time).unwrap())
    }

    fn class(id: &str, days: &[u8], start: u16, end: u16) -> ClassItem {
        ClassItem {
            short: id.to_uppercase(),
            days: days.iter().map(|d| DayIndex::new(*d).unwrap()).collect(),
            start,
            end,
            ..ClassItem::new(id, format!("{id} class"))
        }
    }

    #[test]
    fn labels_weeks_like_the_web() {
        assert_eq!(week_label(0), "This Week");
        assert_eq!(week_label(1), "Next Week");
        assert_eq!(week_label(-1), "Last Week");
        assert_eq!(week_label(3), "In 3 Weeks");
        assert_eq!(week_label(-2), "2 Weeks Ago");
    }

    #[test]
    fn the_grid_hugs_the_timetable() {
        let early = class("early", &[0], 7 * 60 + 30, 9 * 60);
        let late = class("late", &[1], 17 * 60 + 15, 18 * 60 + 5);
        let normal = class("n", &[2], 9 * 60, 10 * 60);
        assert_eq!(grid_hours(&expand([&normal])), (8, 17));
        assert_eq!(grid_hours(&expand([&early, &late])), (7, 19));
        assert_eq!(grid_hours(&[]), (8, 17));
    }

    #[test]
    fn blocks_land_in_their_columns_at_their_times() {
        let bio = class("bio", &[0, 2], 9 * 60, 10 * 60 + 15);
        let quick = class("q", &[4], 12 * 60, 12 * 60 + 15);
        // Thursday Nov 19 2026, 08:30.
        let g = build(&[bio, quick], &Profile::default(), at("2026-11-19", "08:30"), 0);
        assert_eq!(g.range, "NOV 16 – 22");
        assert_eq!(g.today_col, Some(3));
        assert!(g.heads[3].today);
        assert_eq!(g.heads[0].date, 16);
        let cols: Vec<_> = g.blocks.iter().map(|b| (b.key.as_str(), b.column)).collect();
        assert_eq!(cols, vec![("bio", 0), ("bio", 2), ("q", 4)]);
        assert_eq!(g.blocks[0].top, 62.0);
        assert_eq!(g.blocks[0].height, 62.0 * 1.25);
        assert_eq!(g.blocks[0].time, "9:00");
        assert_eq!(g.blocks[0].label, "bio class, 9:00 AM");
        // A 15-minute slot is drawn at the minimum height.
        assert_eq!(g.blocks[2].height, MIN_BLOCK_PX);
        assert_eq!(g.now_y, Some(31.0));
        assert_eq!(g.hours.first().map(|h| h.label.as_str()), Some("8"));
        assert_eq!(g.hours.last().map(|h| h.label.as_str()), Some("5"));
        assert_eq!(g.height, 9.0 * 62.0);
    }

    #[test]
    fn other_weeks_have_no_today_now_line_or_banner() {
        let bio = class("bio", &[3], 9 * 60, 10 * 60);
        let g = build(&[bio], &Profile::default(), at("2026-11-19", "08:30"), -1);
        assert_eq!(g.label, "Last Week");
        assert_eq!(g.range, "NOV 9 – 15");
        assert_eq!((g.today_col, g.now_y, g.banner), (None, None, None));
        assert!(g.heads.iter().all(|h| !h.today));
    }

    #[test]
    fn the_banner_names_a_class_starting_within_the_hour() {
        let bio = class("bio", &[3], 9 * 60, 10 * 60);
        let later = class("late", &[3], 14 * 60, 15 * 60);
        let classes = [bio, later];
        let g = build(&classes, &Profile::default(), at("2026-11-19", "08:35"), 0);
        let b = g.banner.unwrap();
        assert_eq!(b.title, "bio class starts soon");
        assert_eq!(b.detail, "9:00 AM · that's in 25 minutes");
        assert_eq!(
            build(&classes, &Profile::default(), at("2026-11-19", "07:30"), 0).banner,
            None
        );
        // Once it has started, the banner is gone (the web's `start > nowMin`).
        assert_eq!(
            build(&classes, &Profile::default(), at("2026-11-19", "09:00"), 0).banner,
            None
        );
    }

    #[test]
    fn days_outside_the_semester_stay_empty() {
        let bio = class("bio", &[0, 3, 4], 9 * 60, 10 * 60);
        let p = Profile {
            term_start: parse_date("2026-11-19"),
            term_end: parse_date("2027-03-14"),
            ..Profile::default()
        };
        let g = build(std::slice::from_ref(&bio), &p, at("2026-11-19", "08:00"), 0);
        let cols: Vec<_> = g.blocks.iter().map(|b| b.column).collect();
        assert_eq!(cols, vec![3, 4], "Monday is before term starts");
        assert_eq!(g.out_of_term, None);
        let before = build(std::slice::from_ref(&bio), &p, at("2026-11-19", "08:00"), -1);
        assert!(before.blocks.is_empty());
        assert_eq!(
            before.out_of_term.as_deref(),
            Some("This week is outside your semester (Nov 19 – Mar 14), nothing is timetabled.")
        );
    }

    #[test]
    fn unscheduled_classes_are_listed_but_async_online_ones_are_not() {
        let tba = class("tba", &[], 9 * 60, 10 * 60);
        let online = ClassItem {
            async_online: true,
            ..class("web", &[], 9 * 60, 10 * 60)
        };
        let g = build(&[tba, online], &Profile::default(), at("2026-11-19", "08:00"), 0);
        assert_eq!(g.unscheduled, vec![("tba".into(), "tba class".into())]);
        assert!(g.blocks.is_empty());
    }

    #[test]
    fn an_online_class_in_its_window_takes_over_the_banner() {
        let live = ClassItem {
            meeting_url: Some("https://zoom.us/j/1".into()),
            ..class("live", &[3], 9 * 60, 10 * 60)
        };
        let soon = build(
            std::slice::from_ref(&live),
            &Profile::default(),
            at("2026-11-19", "08:54"),
            0,
        );
        let j = soon.join.unwrap();
        assert_eq!(
            (j.status.as_str(), j.label.as_str()),
            ("Starts in 6 min · online", "Join on Zoom")
        );
        assert!(soon.blocks[0].live);
        let on = build(
            std::slice::from_ref(&live),
            &Profile::default(),
            at("2026-11-19", "09:30"),
            0,
        );
        assert_eq!(on.join.unwrap().status, "Live now · online");
        let early = build(
            std::slice::from_ref(&live),
            &Profile::default(),
            at("2026-11-19", "08:30"),
            0,
        );
        assert_eq!(early.join, None);
        assert!(!early.blocks[0].live);
        assert!(early.banner.is_some(), "the plain banner still names it");

        let dates = week_of(parse_date("2026-11-19").unwrap());
        let d = class_detail(
            std::slice::from_ref(&live),
            "live",
            3,
            &dates,
            at("2026-11-19", "09:30"),
        )
        .unwrap();
        assert!(d.join_open);
        assert_eq!(d.join_label, "Join on Zoom");
        // The same class opened from next week's Thursday isn't joinable now.
        let next = std::array::from_fn(|i| dates[i] + Days::new(7));
        assert!(
            !class_detail(&[live], "live", 3, &next, at("2026-11-19", "09:30"))
                .unwrap()
                .join_open
        );
    }

    #[test]
    fn term_range_reads_like_the_web() {
        let d = parse_date;
        assert_eq!(
            term_range_label(d("2026-11-20"), d("2027-03-14")).as_deref(),
            Some("Nov 20 – Mar 14")
        );
        assert_eq!(
            term_range_label(d("2026-11-20"), None).as_deref(),
            Some("from Nov 20")
        );
        assert_eq!(
            term_range_label(None, d("2027-03-14")).as_deref(),
            Some("until Mar 14")
        );
        assert_eq!(term_range_label(None, None), None);
    }

    #[test]
    fn the_class_sheet_has_the_full_picture() {
        let mut bio = class("bio", &[2, 0, 3], 9 * 60, 10 * 60 + 15);
        bio.name = "Cell Biology".into();
        bio.room = Some("Sci 204".into());
        bio.remind_before = 10;
        bio.extra
            .insert("instructor".into(), serde_json::json!("Dr. Okafor"));
        bio.extra.insert("credits".into(), serde_json::json!(4));
        bio.extra
            .insert("notes".into(), serde_json::json!("Office hours Tue 2pm"));
        let dates = week_of(parse_date("2026-11-19").unwrap());
        let d = class_detail(
            std::slice::from_ref(&bio),
            "bio",
            3,
            &dates,
            at("2026-11-19", "08:00"),
        )
        .unwrap();
        assert_eq!(d.day_line, "Thursday, Nov 19");
        let rows: Vec<_> = d
            .rows
            .iter()
            .map(|r| (r.label, r.value.as_str(), r.muted))
            .collect();
        assert_eq!(
            rows,
            vec![
                ("Time", "9:00 AM – 10:15 AM", false),
                ("Room", "Sci 204", false),
                ("Teacher", "Dr. Okafor", false),
                ("Also on", "Mon · Wed", false),
                ("Credits", "4", false),
                ("Reminder", "10 min before", false),
            ]
        );
        assert_eq!(d.rows[0].hint, "75 min");
        assert_eq!(d.note.as_deref(), Some("Office hours Tue 2pm"));

        bio.extra.insert("alarm".into(), serde_json::json!(false));
        bio.room = None;
        bio.extra.remove("instructor");
        let d = class_detail(
            std::slice::from_ref(&bio),
            "bio",
            0,
            &dates,
            at("2026-11-19", "08:00"),
        )
        .unwrap();
        let find = |l: &str| d.rows.iter().find(|r| r.label == l).unwrap().clone();
        assert_eq!(
            (find("Room").value.as_str(), find("Room").muted),
            ("Not set", true)
        );
        assert_eq!(find("Teacher").value, "Not set");
        assert_eq!(
            (find("Reminder").value.as_str(), find("Reminder").muted),
            ("Off", true)
        );
        assert_eq!(find("Also on").value, "Wed · Thu");
        assert!(class_detail(&[bio], "nope", 0, &dates, at("2026-11-19", "08:00")).is_none());
    }
}
