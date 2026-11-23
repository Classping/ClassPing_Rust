//! Tokens and the small text helpers every recogniser shares (iOS
//! `CaptureTokeniser.swift`). Word boundaries are ASCII and spelled out, so
//! the phones and the desktop cut the same sentence at the same places.

use std::cell::RefCell;
use std::collections::HashMap;

use regex::Regex;

use super::Span;

pub const SP: &str = r"[ \t\r\n]";

thread_local! {
    /// Compiled patterns, by their text. There are a few dozen, all built
    /// from this module's own word lists, and they run on every keystroke.
    static CACHE: RefCell<HashMap<String, Regex>> = RefCell::new(HashMap::new());
}

/// A pattern this module wrote itself, so it always compiles (the fixture
/// test runs every one of them).
pub fn regex(pattern: &str) -> Regex {
    CACHE.with_borrow_mut(|cache| {
        if let Some(r) = cache.get(pattern) {
            return r.clone();
        }
        let r = Regex::new(pattern).unwrap_or_else(|e| unreachable!("capture pattern: {e}"));
        cache.insert(pattern.to_owned(), r.clone());
        r
    })
}

/// Not preceded / not followed by a letter, digit or underscore.
pub const LEFT: &str = r"(?-u:\b{start-half})";
pub const RIGHT: &str = r"(?-u:\b{end-half})";

pub fn word(pattern: &str) -> Regex {
    regex(&format!("{LEFT}(?:{pattern}){RIGHT}"))
}

pub fn has(r: &Regex, text: &str) -> bool {
    r.is_match(text)
}

/// Only A–Z lowered, so offsets line up with the source.
pub fn ascii_lower(text: &str) -> String {
    text.to_ascii_lowercase()
}

/// Runs of whitespace as one space, trimmed.
pub fn collapse_spaces(text: &str) -> String {
    regex(&format!("{SP}+")).replace_all(text, " ").trim().to_owned()
}

/// `text` with every byte outside `keep` turned into a space. Offsets don't
/// move, so a recogniser can read one clause and still report positions in
/// the whole sentence.
pub fn mask(text: &str, keep: &[Span]) -> String {
    blank(text, |i| keep.iter().any(|r| r.contains(&i)))
}

/// `text` with `ranges` turned into spaces.
pub fn blank_ranges(text: &str, ranges: &[Span]) -> String {
    blank(text, |i| !ranges.iter().any(|r| r.contains(&i)))
}

fn blank(text: &str, keep: impl Fn(usize) -> bool) -> String {
    let mut out = String::with_capacity(text.len());
    for (i, c) in text.char_indices() {
        if keep(i) {
            out.push(c);
        } else {
            // As many spaces as the character had bytes.
            for _ in 0..c.len_utf8() {
                out.push(' ');
            }
        }
    }
    out
}

/// The title rule: `ranges` blanked, spaces collapsed, trailing commas and
/// semicolons dropped.
pub fn removing(ranges: &[Span], source: &str) -> String {
    collapse_spaces(&blank_ranges(source, ranges))
        .trim_end_matches([',', ';'])
        .trim()
        .to_owned()
}

pub fn overlaps(a: &Span, b: &Span) -> bool {
    a.start < b.end && b.start < a.end
}

/// A word or number: a run of ASCII letters and digits, lowercased.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub lower: String,
    pub span: Span,
}

/// Only ASCII letters and digits join into words: "café" is "caf", and
/// "machine-learning" is two words.
pub fn words(text: &str) -> Vec<Word> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
            i += 1;
        }
        if i > start {
            out.push(Word {
                lower: text[start..i].to_ascii_lowercase(),
                span: start..i,
            });
        } else {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_ascii_runs_lowercased() {
        let lower: Vec<String> = words("COS360 café machine-learning 40")
            .into_iter()
            .map(|w| w.lower)
            .collect();
        assert_eq!(lower, ["cos360", "caf", "machine", "learning", "40"]);
    }

    #[test]
    fn masking_keeps_offsets_and_characters_whole() {
        let text = "é a, b";
        let masked = mask(text, std::slice::from_ref(&(6..7)));
        assert_eq!(masked.len(), text.len());
        assert_eq!(masked.trim(), "b");
        assert_eq!(removing(std::slice::from_ref(&(0..3)), "ab c, "), "c");
    }

    #[test]
    fn word_boundaries_are_ascii() {
        assert!(has(&word("due"), "essay due,"));
        assert!(!has(&word("due"), "overdue"));
        assert!(!has(&word("due"), "due_date"));
        assert!(has(&word(r"p\.?m\.?"), "p.m. sharp"));
    }
}
