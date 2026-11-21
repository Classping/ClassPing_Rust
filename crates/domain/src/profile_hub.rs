//! What the Profile hub says at a glance: the hero card's term line and bar,
//! and the values on the four pastel tiles.
//!
//! The web app has no hero, so the named source is the iOS app's
//! `Screens/Profile/ProfileHero.swift` (`weekText`, the title fallback) and
//! `ProfileHub.swift` (the tiles), as the wiki's Mobile UI Diff describes them.
//! The term maths itself is the web's, through `term::term_progress`.
//!
//! Pure: every function takes `today`, so the tests can pin any day of term.

use chrono::NaiveDate;

use crate::deadline::month_short;
use crate::term::{Phase, term_progress};
use chrono::Datelike;

/// The term part of the hero card.
#[derive(Debug, Clone, PartialEq)]
pub struct HeroTerm {
    /// "Fall 2026", "This term", or "Set your term dates".
    pub title: String,
    /// "Week 10 of 15", "Starts in 3 days", "Term ended", or "".
    pub week: String,
    /// 0..=1 for the bar; `None` hides it (no usable dates).
    pub fraction: Option<f64>,
}

fn days(n: i64) -> String {
    if n == 1 {
        "1 day".into()
    } else {
        format!("{n} days")
    }
}

/// The hero's term line. A half-set or inverted term has no bar, the same
/// rule `term_progress` uses, so the hero never shows a made-up week.
pub fn hero_term(
    term_name: &str,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    today: NaiveDate,
) -> HeroTerm {
    let progress = term_progress(start, end, today);
    let name = term_name.trim();
    let title = if !name.is_empty() {
        name.to_owned()
    } else if progress.is_some() {
        "This term".into()
    } else {
        "Set your term dates".into()
    };
    let week = match progress {
        None => String::new(),
        Some(p) => match p.phase {
            Phase::Before => format!("Starts in {}", days((start.unwrap_or(today) - today).num_days())),
            Phase::During => format!("Week {} of {}", p.week, p.total_weeks),
            Phase::After => "Term ended".into(),
        },
    };
    HeroTerm {
        title,
        week,
        fraction: progress.map(|p| p.fraction),
    }
}

/// "Synced · 5 classes", "Saved on this device · 1 class".
pub fn hero_line(sync_label: &str, class_count: usize) -> String {
    let classes = match class_count {
        0 => "No classes yet".to_owned(),
        1 => "1 class".to_owned(),
        n => format!("{n} classes"),
    };
    let label = sync_label.trim();
    if label.is_empty() {
        classes
    } else {
        format!("{label} · {classes}")
    }
}

/// A tile's big value and the quiet line under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TileText {
    pub value: String,
    pub caption: String,
}

/// The Term & finals tile: a countdown to the student's finals date.
/// Same rule as Today's finals card: no date asks for one, a past date says
/// they're done.
pub fn finals_tile(finals: Option<NaiveDate>, today: NaiveDate) -> TileText {
    let Some(date) = finals else {
        return TileText {
            value: "\u{2014}".into(),
            caption: "Pick a date".into(),
        };
    };
    let n = (date - today).num_days();
    let caption = format!("Finals {} {}", month_short(date), date.day());
    match n {
        n if n < 0 => TileText {
            value: "Done".into(),
            caption: "Finals are over".into(),
        },
        0 => TileText {
            value: "Today".into(),
            caption,
        },
        n => TileText {
            value: days(n),
            caption,
        },
    }
}

/// The Reminders tile: whether task nudges hold overnight.
pub fn reminders_tile(quiet_hours: bool) -> TileText {
    if quiet_hours {
        TileText {
            value: "Quiet".into(),
            caption: "10 PM \u{2013} 7 AM".into(),
        }
    } else {
        TileText {
            value: "Always".into(),
            caption: "No quiet hours".into(),
        }
    }
}

/// The Grades tile, from the Grades screen's own GPA text ("3.52" or "–").
pub fn gpa_tile(gpa: Option<&str>) -> TileText {
    match gpa {
        Some(g) => TileText {
            value: g.into(),
            caption: "This term's GPA".into(),
        },
        None => TileText {
            value: "\u{2014}".into(),
            caption: "No grades yet".into(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::parse_date;

    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    #[test]
    fn hero_term_follows_the_semester() {
        let (s, e) = (Some(d("2026-09-01")), Some(d("2026-12-14")));
        let during = hero_term("Fall 2026", s, e, d("2026-11-05"));
        assert_eq!(during.title, "Fall 2026");
        assert_eq!(during.week, "Week 10 of 15");
        assert!(during.fraction.is_some_and(|f| f > 0.6 && f < 0.7));

        let before = hero_term("", s, e, d("2026-08-29"));
        assert_eq!(before.title, "This term");
        assert_eq!(before.week, "Starts in 3 days");
        assert_eq!(before.fraction, Some(0.0));
        assert_eq!(hero_term("", s, e, d("2026-08-31")).week, "Starts in 1 day");

        let after = hero_term("Fall 2026", s, e, d("2027-01-02"));
        assert_eq!(after.week, "Term ended");
        assert_eq!(after.fraction, Some(1.0));
    }

    #[test]
    fn hero_term_without_usable_dates_asks_for_them() {
        let unset = hero_term("  ", None, None, d("2026-11-05"));
        assert_eq!(unset.title, "Set your term dates");
        assert_eq!(unset.week, "");
        assert_eq!(unset.fraction, None);
        // Inverted dates are a typo: no bar, but a typed name still shows.
        let inverted = hero_term(
            "Fall 2026",
            Some(d("2026-12-14")),
            Some(d("2026-09-01")),
            d("2026-11-05"),
        );
        assert_eq!(inverted.title, "Fall 2026");
        assert_eq!(inverted.fraction, None);
    }

    #[test]
    fn hero_line_counts_classes() {
        assert_eq!(hero_line("Synced", 5), "Synced · 5 classes");
        assert_eq!(
            hero_line("Saved on this device", 1),
            "Saved on this device · 1 class"
        );
        assert_eq!(hero_line("", 0), "No classes yet");
    }

    #[test]
    fn finals_tile_counts_down() {
        let today = d("2026-11-21");
        assert_eq!(
            finals_tile(None, today),
            TileText {
                value: "\u{2014}".into(),
                caption: "Pick a date".into()
            }
        );
        let soon = finals_tile(Some(d("2026-12-14")), today);
        assert_eq!(soon.value, "23 days");
        assert_eq!(soon.caption, "Finals Dec 14");
        assert_eq!(finals_tile(Some(d("2026-11-22")), today).value, "1 day");
        assert_eq!(finals_tile(Some(today), today).value, "Today");
        assert_eq!(finals_tile(Some(d("2026-11-01")), today).value, "Done");
    }

    #[test]
    fn reminder_and_gpa_tiles() {
        assert_eq!(reminders_tile(true).value, "Quiet");
        assert_eq!(reminders_tile(false).caption, "No quiet hours");
        assert_eq!(gpa_tile(Some("3.62")).value, "3.62");
        assert_eq!(gpa_tile(None).caption, "No grades yet");
    }
}
