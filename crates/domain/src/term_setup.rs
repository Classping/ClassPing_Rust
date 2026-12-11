//! The one-time "When does your semester run?" question, and starting a new
//! term.
//!
//! Port of `shouldOfferTerm` in the web's `components/ClassForm.tsx`,
//! `components/TermSetupSheet.tsx` and `archiveTerm` in `lib/store.tsx`; iOS
//! `Store+Import.finishTermSetup` and `Store+Profile.archiveTerm`.

use chrono::NaiveDate;
use serde_json::{Value, json};

use crate::model::{ClassItem, Profile};
use crate::profile_form::{MAX_TERM_NAME, finals_after_term_change};
use crate::typed::parse_day;

const PROMPTED: &str = "termSetupPrompted";

/// Ask after the first class or import: no live classes yet, never asked, no
/// dates set. Read it *before* adding, which is what makes the planner
/// non-empty.
pub fn should_ask(classes: &[ClassItem], profile: &Profile) -> bool {
    !classes.iter().any(|c| c.deleted_at.is_none())
        && profile.extra.get(PROMPTED).and_then(Value::as_bool) != Some(true)
        && profile.term_start.is_none()
        && profile.term_end.is_none()
}

/// "Not now", or closing the sheet: asked, and never again.
pub fn declined(profile: &Profile) -> Profile {
    let mut next = profile.clone();
    next.extra.insert(PROMPTED.into(), json!(true));
    next
}

/// Save both days, in the sheet's words when they can't be.
pub fn accept(profile: &Profile, start: &str, end: &str, today: NaiveDate) -> Result<Profile, String> {
    if start.trim().is_empty() || end.trim().is_empty() {
        return Err("Add both dates, or choose Not now.".into());
    }
    let read = |text: &str| parse_day(text, today).ok_or_else(|| "Enter dates like 2026-08-31.".to_string());
    let (start, end) = (read(start)?, read(end)?);
    if end < start {
        return Err("Your semester end date needs to be after its start date.".into());
    }
    let mut next = declined(profile);
    next.finals_date = finals_after_term_change(profile.finals_date, profile.term_end, Some(end));
    next.term_start = Some(start);
    next.term_end = Some(end);
    Ok(next)
}

/// "Start a new term": every class still on the timetable is archived under
/// `name`, and the term's name and dates are cleared so the next semester
/// doesn't inherit them. Deleted classes too: one restored later belongs to
/// the term it was part of. Grades stay, under that past term.
pub fn archive_term(
    classes: &[ClassItem],
    profile: &Profile,
    name: &str,
) -> Option<(Vec<ClassItem>, Profile)> {
    let name: String = name.trim().chars().take(MAX_TERM_NAME).collect();
    if name.is_empty() {
        return None;
    }
    let archived = classes
        .iter()
        .filter(|c| !c.archived)
        .map(|c| {
            let mut c = c.clone();
            c.archived = true;
            c.extra.insert("term".into(), json!(name));
            c
        })
        .collect();
    let mut next = profile.clone();
    next.extra.remove("termName");
    next.term_start = None;
    next.term_end = None;
    Some((archived, next))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deadline::parse_date;

    fn today() -> NaiveDate {
        parse_date("2026-08-20").unwrap()
    }

    #[test]
    fn asks_once_on_an_empty_undated_planner() {
        let p = Profile::default();
        assert!(should_ask(&[], &p));
        assert!(!should_ask(&[ClassItem::new("c", "Bio")], &p));
        let mut gone = ClassItem::new("c", "Bio");
        gone.deleted_at = Some(1);
        assert!(should_ask(&[gone], &p), "a deleted class doesn't count");
        assert!(!should_ask(&[], &declined(&p)));
        let dated = Profile {
            term_end: Some(today()),
            ..Profile::default()
        };
        assert!(!should_ask(&[], &dated));
    }

    #[test]
    fn accepting_sets_both_days_and_finals_follow_the_end() {
        let p = accept(&Profile::default(), "2026-08-31", "2026-12-18", today()).unwrap();
        assert_eq!(p.term_start, parse_date("2026-08-31"));
        assert_eq!(p.finals_date, finals_after_term_change(None, None, p.term_end));
        assert_eq!(p.extra[PROMPTED], true);
    }

    #[test]
    fn says_what_to_fix() {
        let p = Profile::default();
        assert_eq!(
            accept(&p, "", "2026-12-18", today()).unwrap_err(),
            "Add both dates, or choose Not now."
        );
        assert!(accept(&p, "soon", "2026-12-18", today()).is_err());
        assert!(
            accept(&p, "2026-12-18", "2026-08-31", today())
                .unwrap_err()
                .contains("after its start")
        );
    }

    #[test]
    fn a_new_term_archives_the_classes_and_clears_the_dates() {
        let mut p = accept(&Profile::default(), "2026-08-31", "2026-12-18", today()).unwrap();
        p.extra.insert("termName".into(), json!("Fall 2026"));
        let mut old = ClassItem::new("old", "Art");
        old.archived = true;
        let classes = [ClassItem::new("bio", "Bio"), old];
        assert!(archive_term(&classes, &p, "  ").is_none());
        let (archived, next) = archive_term(&classes, &p, " Fall 2026 ").unwrap();
        assert_eq!(archived.len(), 1, "already archived classes keep their own term");
        assert!(archived[0].archived);
        assert_eq!(archived[0].extra["term"], "Fall 2026");
        assert_eq!((next.term_start, next.term_end), (None, None));
        assert!(!next.extra.contains_key("termName"));
    }
}
