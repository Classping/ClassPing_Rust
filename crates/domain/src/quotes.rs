//! The motivational line on Today, and how it rotates.
//!
//! Port of the web's `lib/quotes.ts` (tests from `lib/quotes.test.ts`); iOS
//! `Logic/Quotes.swift` is the same. The rotation is a pure function of the
//! clock, so two devices opened together show the same quote without syncing
//! a cursor. Only the student's own list is stored, on the synced profile.

use serde_json::{Value, json};

use crate::model::Profile;
use crate::notes::{js_trim, truncate_js};

pub const DEFAULT_QUOTES: [&str; 10] = [
    "Small steps every day add up to big results.",
    "You don't have to be perfect, you just have to start.",
    "Focus on progress, not perfection.",
    "The work you do today is a gift to the you of next week.",
    "One page, one problem, one push at a time.",
    "Discipline is choosing what you want most over what you want now.",
    "Done is better than perfect.",
    "Your future self is watching you right now through memories.",
    "A little progress each day beats a burst once a week.",
    "Show up, even when it's just for ten minutes.",
];

/// Ceilings so a pasted essay can't become the banner, or fill the row.
pub const MAX_QUOTES: usize = 30;
pub const MAX_QUOTE_CHARS: usize = 200;

const ROTATE_MS: i64 = 2 * 60 * 60 * 1000;

fn tidy<'a>(items: impl Iterator<Item = &'a str>) -> Vec<String> {
    items
        .map(|q| truncate_js(js_trim(q), MAX_QUOTE_CHARS).to_owned())
        .filter(|q| !q.is_empty())
        .take(MAX_QUOTES)
        .collect()
}

/// A stored or synced list, read defensively.
pub fn normalize_quotes(raw: Option<&Value>) -> Vec<String> {
    tidy(
        raw.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str),
    )
}

/// The quote for this moment: the student's list, or the built-in one.
pub fn quote_for(quotes: &[String], now_ms: i64) -> String {
    let slot = now_ms.div_euclid(ROTATE_MS);
    let pick = |n: usize| slot.rem_euclid(n as i64) as usize;
    if quotes.is_empty() {
        DEFAULT_QUOTES[pick(DEFAULT_QUOTES.len())].into()
    } else {
        quotes[pick(quotes.len())].clone()
    }
}

/// The editor's text, one quote per line.
pub fn quotes_text(quotes: &[String]) -> String {
    quotes.join("\n")
}

/// The profile with the edited list; an empty list is the built-in rotation.
pub fn with_quotes(profile: &Profile, text: &str) -> Profile {
    let mut next = profile.clone();
    next.extra.insert("quotes".into(), json!(tidy(text.lines())));
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_HOURS: i64 = 2 * 60 * 60 * 1000;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn keeps_trimmed_strings_and_drops_the_rest() {
        assert_eq!(
            normalize_quotes(Some(&json!(["  keep me  ", "", "   ", 7, null, "and me"]))),
            ["keep me", "and me"]
        );
        let many: Vec<String> = (0..MAX_QUOTES + 10).map(|i| format!("q{i}")).collect();
        assert_eq!(normalize_quotes(Some(&json!(many))).len(), MAX_QUOTES);
        assert!(normalize_quotes(Some(&json!("nope"))).is_empty());
        assert!(normalize_quotes(None).is_empty());
        assert_eq!(
            normalize_quotes(Some(&json!(["x".repeat(300)])))[0].len(),
            MAX_QUOTE_CHARS
        );
    }

    #[test]
    fn falls_back_to_the_built_in_rotation() {
        assert!(DEFAULT_QUOTES.contains(&quote_for(&[], 0).as_str()));
        assert_eq!(quote_for(&list(&["only mine"]), 12_345), "only mine");
    }

    #[test]
    fn advances_every_two_hours_and_wraps() {
        let q = list(&["A", "B"]);
        assert_eq!(quote_for(&q, 0), "A");
        assert_eq!(quote_for(&q, TWO_HOURS), "B");
        assert_eq!(quote_for(&q, TWO_HOURS * 2), "A");
        assert_eq!(quote_for(&q, -1), "B", "before 1970 still indexes in range");
        let q = list(&["A", "B", "C"]);
        assert_eq!(quote_for(&q, 100), quote_for(&q, TWO_HOURS - 1));
    }

    #[test]
    fn edited_text_round_trips_one_quote_per_line() {
        let p = with_quotes(&Profile::default(), " First \n\nSecond\n");
        let q = normalize_quotes(p.extra.get("quotes"));
        assert_eq!(q, ["First", "Second"]);
        assert_eq!(quotes_text(&q), "First\nSecond");
        let cleared = with_quotes(&p, "  \n");
        assert!(normalize_quotes(cleared.extra.get("quotes")).is_empty());
    }
}
