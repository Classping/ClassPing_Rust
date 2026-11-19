//! A believable sample week, placed around today, for the first-run button.
//!
//! It goes through the normal database writes, so it is the student's data
//! from then on (they can tick it off, and later edit or delete it). Dates are
//! relative to `today` so the sample always looks current.

use chrono::{Days, NaiveDate, NaiveTime};
use classping_domain::{ClassItem, DayIndex, SubjectColor, TaskItem, TaskKind};

fn days(list: &[u8]) -> Vec<DayIndex> {
    list.iter().filter_map(|d| DayIndex::new(*d)).collect()
}

// One line per sample class reads better than a builder for fixed demo data.
#[allow(clippy::too_many_arguments)]
fn class(
    id: &str,
    name: &str,
    short: &str,
    color: SubjectColor,
    on: &[u8],
    start: u16,
    end: u16,
    room: &str,
) -> ClassItem {
    ClassItem {
        short: short.into(),
        color,
        days: days(on),
        start,
        end,
        room: Some(room.into()),
        ..ClassItem::new(id, name)
    }
}

pub fn classes() -> Vec<ClassItem> {
    vec![
        class(
            "sample-bio",
            "Cell Biology",
            "BIO 110",
            SubjectColor::Teal,
            &[0, 2, 4],
            9 * 60,
            10 * 60 + 15,
            "Sci 204",
        ),
        class(
            "sample-calc",
            "Calculus II",
            "MAT 126",
            SubjectColor::Indigo,
            &[0, 1, 3],
            11 * 60,
            12 * 60 + 15,
            "Neville 101",
        ),
        class(
            "sample-hist",
            "History of Modern Art",
            "ART 240",
            SubjectColor::Coral,
            &[1, 3],
            14 * 60,
            15 * 60 + 20,
            "Lord 3",
        ),
        class(
            "sample-cos",
            "Intro to Programming",
            "COS 125",
            SubjectColor::Violet,
            &[2],
            13 * 60,
            15 * 60,
            "Barrows 136",
        ),
    ]
}

pub fn tasks(today: NaiveDate) -> Vec<TaskItem> {
    let on = |n: u64| today.checked_add_days(Days::new(n));
    let time = |h, m| NaiveTime::from_hms_opt(h, m, 0);
    let task = |id: &str, title: &str, class: &str, due, due_time, kind, est| TaskItem {
        class_id: class.into(),
        due,
        due_time,
        kind,
        estimate_minutes: est,
        ..TaskItem::new(id, title)
    };
    vec![
        task(
            "sample-t1",
            "Midterm: cell membranes",
            "sample-bio",
            on(1),
            time(9, 0),
            TaskKind::Exam,
            Some(120),
        ),
        task(
            "sample-t2",
            "Problem set 7",
            "sample-calc",
            on(2),
            time(23, 30),
            TaskKind::Assignment,
            Some(90),
        ),
        task(
            "sample-t3",
            "Gallery visit reflection",
            "sample-hist",
            on(3),
            None,
            TaskKind::Assignment,
            Some(45),
        ),
        task(
            "sample-t4",
            "Lab 4: loops",
            "sample-cos",
            on(6),
            time(17, 0),
            TaskKind::Assignment,
            None,
        ),
        task(
            "sample-t5",
            "Quiz on integration by parts",
            "sample-calc",
            on(9),
            None,
            TaskKind::Quiz,
            Some(30),
        ),
        task(
            "sample-t6",
            "Bring lab goggles",
            "sample-bio",
            on(2),
            None,
            TaskKind::Reminder,
            None,
        ),
    ]
}
