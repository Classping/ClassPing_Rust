//! Scores every enrolled class against the sentence (iOS
//! `CourseRecogniser.swift`): code 120, name 100, short name 90, learned
//! alias 88, family word 70, name word 65, broad subject 40, typo 30, plus
//! small nudges for the recent and next class.

use super::text::{Word, words};
use super::{CaptureCourse, Context, Span, lexicon as l};

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub id: String,
    /// Before the context nudges; the tie rule and the strength use this.
    pub base: i64,
    pub score: i64,
    pub span: Option<Span>,
}

/// Scores of 90 and up (code, full name, short name) are exact.
pub const EXACT: i64 = 90;

/// Every class that scored, best first (ties in enrolment order).
pub fn candidates(text: &str, courses: &[CaptureCourse], context: &Context) -> Vec<Candidate> {
    let input = words(text);
    let mut out: Vec<Candidate> = courses
        .iter()
        .filter_map(|c| {
            let (base, span) = score(&input, c, context)?;
            let mut score = base;
            if context.recent_course.as_deref() == Some(&c.id) {
                score += 3;
            }
            if context.next_course.as_deref() == Some(&c.id) {
                score += 2;
            }
            Some(Candidate {
                id: c.id.clone(),
                base,
                score,
                span: Some(span),
            })
        })
        .collect();
    // A stable sort keeps enrolment order among equal scores.
    out.sort_by_key(|c| std::cmp::Reverse(c.score));
    out
}

/// Every class tied at the best base score, in enrolment order.
pub fn legacy_matches(found: &[Candidate], courses: &[CaptureCourse]) -> Vec<String> {
    let Some(best) = found.iter().map(|c| c.base).max().filter(|b| *b > 0) else {
        return Vec::new();
    };
    courses
        .iter()
        .filter(|c| found.iter().any(|f| f.id == c.id && f.base == best))
        .map(|c| c.id.clone())
        .collect()
}

/// The classes close enough to the best to be a real choice, best first.
pub fn contenders(found: &[Candidate]) -> Vec<&Candidate> {
    match found.first() {
        Some(first) if first.score >= 30 => found.iter().filter(|c| first.score - c.score < 10).collect(),
        _ => Vec::new(),
    }
}

fn phrase(text: &str) -> Vec<String> {
    words(text).into_iter().map(|w| w.lower).collect()
}

/// Where `phrase` appears as consecutive words.
fn find(phrase: &[String], input: &[Word]) -> Option<Span> {
    if phrase.is_empty() || phrase.len() > input.len() {
        return None;
    }
    (0..=input.len() - phrase.len())
        .find(|s| phrase.iter().zip(&input[*s..]).all(|(p, w)| *p == w.lower))
        .map(|s| input[s].span.start..input[s + phrase.len() - 1].span.end)
}

fn has_any(options: &[&str], name: &[String]) -> bool {
    options.iter().any(|o| {
        let parts = phrase(o);
        !parts.is_empty() && name.windows(parts.len()).any(|w| w == parts.as_slice())
    })
}

fn score(input: &[Word], c: &CaptureCourse, context: &Context) -> Option<(i64, Span)> {
    let name = phrase(&c.name);
    let short = phrase(&c.short);
    if let Some(s) = code_match(&name, input) {
        return Some((120, s));
    }
    if let Some(s) = find(&name, input) {
        return Some((100, s));
    }
    if short.concat().len() >= 2
        && short != name
        && let Some(s) = find(&short, input)
    {
        return Some((90, s));
    }
    for alias in context.learned_aliases.get(&c.id).into_iter().flatten() {
        if let Some(s) = find(&phrase(alias), input) {
            return Some((88, s));
        }
    }
    for (aliases, evidence) in l::SUBJECT_FAMILIES {
        if has_any(evidence, &name)
            && let Some(s) = aliases.iter().find_map(|a| find(&phrase(a), input))
        {
            return Some((70, s));
        }
    }
    let long: Vec<&String> = name
        .iter()
        .filter(|t| t.len() >= 4 && t.bytes().any(|b| b.is_ascii_alphabetic()))
        .collect();
    for token in &long {
        if let Some(s) = find(std::slice::from_ref(*token), input) {
            return Some((65, s));
        }
    }
    for (broad, course_words) in l::BROAD_SUBJECTS {
        if has_any(course_words, &name)
            && let Some(s) = broad.iter().find_map(|w| find(&phrase(w), input))
        {
            return Some((40, s));
        }
    }
    // Typos only for long subject words, never numbers or codes.
    for w in input.iter().filter(|w| w.lower.len() >= 7) {
        for token in long.iter().filter(|t| t.len() >= 7) {
            let limit = if w.lower.len().max(token.len()) >= 12 {
                3
            } else {
                2
            };
            if distance(w.lower.as_bytes(), token.as_bytes()) <= limit {
                return Some((30, w.span.clone()));
            }
        }
    }
    None
}

fn is_letters(w: &str) -> bool {
    (2..=6).contains(&w.len()) && w.bytes().all(|b| b.is_ascii_lowercase())
}

/// `[0-9]{2,4}[a-z]?`
fn is_number(w: &str) -> bool {
    let digits = w.trim_end_matches(|c: char| c.is_ascii_lowercase());
    (2..=4).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit())
        && w.len() - digits.len() <= 1
}

/// "COS 360" in a class name matches "cos 360" or "cos360" typed.
fn code_match(name: &[String], input: &[Word]) -> Option<Span> {
    for (i, w) in name.iter().enumerate() {
        let split = w.find(|c: char| c.is_ascii_digit()).unwrap_or(w.len());
        let (letters, digits) = if split < w.len() && is_letters(&w[..split]) && is_number(&w[split..]) {
            (w[..split].to_owned(), w[split..].to_owned())
        } else if is_letters(w) && name.get(i + 1).is_some_and(|n| is_number(n)) {
            (w.clone(), name[i + 1].clone())
        } else {
            continue;
        };
        let joined = format!("{letters}{digits}");
        if let Some(s) = find(&[letters, digits], input).or_else(|| find(&[joined], input)) {
            return Some(s);
        }
    }
    None
}

fn distance(left: &[u8], right: &[u8]) -> usize {
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (i, a) in left.iter().enumerate() {
        let mut row = vec![i + 1];
        for (j, b) in right.iter().enumerate() {
            row.push(
                (row[j] + 1)
                    .min(previous[j + 1] + 1)
                    .min(previous[j] + usize::from(a != b)),
            );
        }
        previous = row;
    }
    previous[right.len()]
}
