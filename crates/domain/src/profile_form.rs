//! Settings: you and the term.
//!
//! Ports the save rules of the web's `app/(app)/settings/page.tsx` (name, the
//! current term, semester dates) and `finalsDateAfterTermChange` from
//! `lib/semester.ts`: finals follow the semester's end until the student picks
//! a finals date of their own.

use chrono::NaiveDate;

use crate::attention::normalize_attention_days;
use crate::model::Profile;
use crate::typed::{day_text, parse_day};

pub const MAX_TERM_NAME: usize = 64;

/// What the Settings fields hold, as typed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProfileDraft {
    pub username: String,
    pub term_name: String,
    pub term_start: String,
    pub term_end: String,
    pub finals: String,
}

impl ProfileDraft {
    pub fn from_profile(p: &Profile) -> Self {
        Self {
            username: p.username.clone(),
            term_name: term_name(p),
            term_start: p.term_start.map(day_text).unwrap_or_default(),
            term_end: p.term_end.map(day_text).unwrap_or_default(),
            finals: p.finals_date.map(day_text).unwrap_or_default(),
        }
    }
}

/// The web keeps the term's name in the profile as `termName`.
pub fn term_name(p: &Profile) -> String {
    p.extra
        .get("termName")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

/// `finalsDateAfterTermChange`: finals that were unset or still equal to the
/// old end follow the new end; a date the student chose stays.
pub fn finals_after_term_change(
    finals: Option<NaiveDate>,
    old_end: Option<NaiveDate>,
    new_end: Option<NaiveDate>,
) -> Option<NaiveDate> {
    if finals.is_none() || finals == old_end {
        new_end
    } else {
        finals
    }
}

fn read_day(text: &str, what: &str, today: NaiveDate) -> Result<Option<NaiveDate>, String> {
    match text.trim() {
        "" => Ok(None),
        t => parse_day(t, today)
            .map(Some)
            .ok_or_else(|| format!("Enter the {what} like 2026-12-18.")),
    }
}

/// Save the form onto `p`: the new profile, or the first thing to fix.
pub fn apply(p: &Profile, d: &ProfileDraft, today: NaiveDate) -> Result<Profile, String> {
    let start = read_day(&d.term_start, "semester start", today)?;
    let end = read_day(&d.term_end, "semester end", today)?;
    let typed_finals = read_day(&d.finals, "finals date", today)?;
    if let (Some(s), Some(e)) = (start, end)
        && e < s
    {
        return Err("The semester can't end before it starts.".into());
    }
    if d.term_name.trim().chars().count() > MAX_TERM_NAME {
        return Err(format!("Keep the term name under {MAX_TERM_NAME} characters."));
    }
    let mut out = p.clone();
    // An empty name keeps the old one, as on the web.
    if !d.username.trim().is_empty() {
        out.username = d.username.trim().to_string();
    }
    match d.term_name.trim() {
        "" => {
            out.extra.remove("termName");
        }
        name => {
            out.extra
                .insert("termName".into(), serde_json::Value::String(name.into()));
        }
    }
    // A finals date typed in this same save wins; otherwise finals may
    // follow the semester's end.
    let finals_changed = typed_finals != p.finals_date;
    out.finals_date = if finals_changed {
        typed_finals
    } else {
        finals_after_term_change(p.finals_date, p.term_end, end)
    };
    out.term_start = start;
    out.term_end = end;
    Ok(out)
}

/// The attention window is 3 or 4 days; anything else normalises.
pub fn set_attention(p: &mut Profile, days: u8) {
    p.attention_days = normalize_attention_days(days);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> Option<NaiveDate> {
        crate::deadline::parse_date(s)
    }

    fn today() -> NaiveDate {
        day("2026-11-19").unwrap()
    }

    // lib/finals-follow-term.test.ts
    #[test]
    fn finals_follow_the_term_until_chosen() {
        assert_eq!(
            finals_after_term_change(None, None, day("2026-12-18")),
            day("2026-12-18")
        );
        assert_eq!(
            finals_after_term_change(day("2026-12-18"), day("2026-12-18"), day("2026-12-20")),
            day("2026-12-20")
        );
        assert_eq!(
            finals_after_term_change(day("2026-12-15"), day("2026-12-20"), day("2026-12-22")),
            day("2026-12-15")
        );
        assert_eq!(
            finals_after_term_change(day("2026-12-18"), day("2026-12-18"), None),
            None
        );
    }

    #[test]
    fn saving_the_form_applies_the_finals_rule() {
        let mut p = Profile::default();
        let mut d = ProfileDraft::from_profile(&p);
        d.term_end = "2026-12-18".into();
        p = apply(&p, &d, today()).unwrap();
        assert_eq!(p.finals_date, day("2026-12-18"));

        let mut d = ProfileDraft::from_profile(&p);
        d.term_end = "2026-12-20".into();
        p = apply(&p, &d, today()).unwrap();
        assert_eq!(p.finals_date, day("2026-12-20"));

        let mut d = ProfileDraft::from_profile(&p);
        d.finals = "2026-12-15".into();
        d.term_end = "2026-12-22".into();
        p = apply(&p, &d, today()).unwrap();
        assert_eq!(
            p.finals_date,
            day("2026-12-15"),
            "a chosen date in the same save wins"
        );

        let mut d = ProfileDraft::from_profile(&p);
        d.term_end = "2026-12-30".into();
        assert_eq!(apply(&p, &d, today()).unwrap().finals_date, day("2026-12-15"));
    }

    #[test]
    fn checks_dates_and_keeps_the_name() {
        let p = Profile {
            username: "kelvin".into(),
            ..Profile::default()
        };
        let mut d = ProfileDraft::from_profile(&p);
        d.username = "   ".into();
        d.term_name = " Fall 2026 ".into();
        let saved = apply(&p, &d, today()).unwrap();
        assert_eq!(saved.username, "kelvin");
        assert_eq!(term_name(&saved), "Fall 2026");
        assert_eq!(ProfileDraft::from_profile(&saved).term_name, "Fall 2026");

        d.term_start = "2026-12-01".into();
        d.term_end = "2026-09-01".into();
        assert_eq!(
            apply(&p, &d, today()).unwrap_err(),
            "The semester can't end before it starts."
        );
        d.term_end = "soon".into();
        assert_eq!(
            apply(&p, &d, today()).unwrap_err(),
            "Enter the semester end like 2026-12-18."
        );
    }

    #[test]
    fn attention_is_three_or_four() {
        let mut p = Profile::default();
        set_attention(&mut p, 4);
        assert_eq!(p.attention_days, 4);
        set_attention(&mut p, 9);
        assert_eq!(p.attention_days, normalize_attention_days(9));
    }
}
