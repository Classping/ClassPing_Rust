//! Studying a handout's text: search inside it, and a review outline made only
//! of sentences copied out of it.
//!
//! Port of the text half of iOS `HandoutText.swift`, `HandoutSearch.swift`,
//! `HandoutOutline.swift` and `HandoutCitation.swift` (tests from
//! `HandoutTests.swift`); the web has no such screen, so iOS is the reference.
//! iOS works on saved blocks with positions on a page image. The desktop has
//! the note's text, so there are no highlights on a scan, no corrections and
//! no scan confidence; the blocks come from the paragraphs, as iOS's own
//! `handoutBlocks(fromNoteText:)` does.

use std::collections::BTreeMap;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    /// The handout's page, or 1 when the note has no "Page 2" headings.
    pub page: usize,
    pub text: String,
}

/// One block per paragraph. The import heads each page "Page 2"; that sets the
/// page and isn't a paragraph itself.
pub fn blocks(body: &str) -> Vec<Block> {
    let mut out: Vec<Block> = Vec::new();
    let mut lines: Vec<&str> = Vec::new();
    let mut page = 1;
    let flush = |lines: &mut Vec<&str>, page: &mut usize, out: &mut Vec<Block>| {
        if let [only] = lines.as_slice()
            && let Some(n) = only.strip_prefix("Page ").and_then(|n| n.parse().ok())
        {
            *page = n;
        } else if !lines.is_empty() {
            out.push(Block {
                page: *page,
                text: lines.join("\n"),
            });
        }
        lines.clear();
    };
    for line in body.lines() {
        // A note is Markdown: the heading, quote and bullet marks aren't words.
        let line = line
            .trim()
            .trim_start_matches(|c: char| matches!(c, '#' | '>' | '-' | '*' | '•') || c.is_whitespace());
        if line.is_empty() {
            flush(&mut lines, &mut page, &mut out);
        } else {
            lines.push(line);
        }
    }
    flush(&mut lines, &mut page, &mut out);
    out
}

// ── normalizing ──────────────────────────────────────────────────────────

/// NFKC, lower case, plain quotes and dashes, single spaces, and a hyphen at
/// the end of a line joined to the next ("de-" + "pendency").
pub fn normalize(text: &str) -> String {
    let mut out = String::new();
    let lines: Vec<&str> = text.lines().collect();
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim_end();
        let next = lines.get(i + 1).and_then(|l| l.trim_start().chars().next());
        let joins = line.ends_with('-')
            && line.chars().rev().nth(1).is_some_and(char::is_alphanumeric)
            && next.is_some_and(char::is_alphanumeric);
        let usable = if joins { line.trim_end_matches('-') } else { line };
        for c in usable.nfkc().flat_map(char::to_lowercase) {
            match c {
                '\u{2018}'..='\u{201B}' => out.push('\''),
                '\u{201C}'..='\u{201F}' => out.push('"'),
                '\u{2010}'..='\u{2015}' | '\u{2212}' => out.push('-'),
                c if c.is_whitespace() => {
                    if !out.is_empty() && !out.ends_with(' ') {
                        out.push(' ');
                    }
                }
                c => out.push(c),
            }
        }
        if !joins && i + 1 < lines.len() && !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.truncate(out.trim_end().len());
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Token {
    value: String,
    start: usize,
    end: usize,
}

/// Word tokens with light plural folding. Digits stay inside, so 3NF and 2nd
/// remain whole.
fn tokens(normalized: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in normalized.char_indices().chain([(normalized.len(), ' ')]) {
        match (start, c.is_alphanumeric()) {
            (None, true) => start = Some(i),
            (Some(s), false) => {
                out.push(Token {
                    value: fold_suffix(&normalized[s..i]),
                    start: s,
                    end: i,
                });
                start = None;
            }
            _ => {}
        }
    }
    out
}

fn fold_suffix(token: &str) -> String {
    let n = token.chars().count();
    if n > 4
        && let Some(stem) = token.strip_suffix("ies")
    {
        return format!("{stem}y");
    }
    if n > 4
        && let Some(stem) = token.strip_suffix("es")
    {
        return stem.to_owned();
    }
    match token.strip_suffix('s') {
        Some(stem) if n > 3 && !token.ends_with("ss") => stem.to_owned(),
        _ => token.to_owned(),
    }
}

fn values(text: &str) -> Vec<String> {
    tokens(&normalize(text)).into_iter().map(|t| t.value).collect()
}

// ── search ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub page: usize,
    /// Where the block comes in the handout.
    pub order: usize,
    pub excerpt: String,
    /// 0 an exact phrase, 1 within five extra words, 2 scattered.
    pub rank: u8,
}

/// Every query word must be in a block; exact phrases come first, then words
/// close together, then the rest.
pub fn search(blocks: &[Block], query: &str) -> Vec<Hit> {
    let wanted = values(query);
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Hit> = blocks
        .iter()
        .enumerate()
        .filter_map(|(order, b)| hit(order, b, &wanted))
        .collect();
    out.sort_by_key(|h| (h.rank, h.page, h.order));
    out
}

fn counts(values: &[String]) -> BTreeMap<&str, usize> {
    let mut out = BTreeMap::new();
    for v in values {
        *out.entry(v.as_str()).or_insert(0) += 1;
    }
    out
}

fn hit(order: usize, block: &Block, wanted: &[String]) -> Option<Hit> {
    let text = normalize(&block.text);
    let tokens = tokens(&text);
    let have: Vec<String> = tokens.iter().map(|t| t.value.clone()).collect();
    let (needed, actual) = (counts(wanted), counts(&have));
    if needed
        .iter()
        .any(|(w, n)| actual.get(w).copied().unwrap_or(0) < *n)
    {
        return None;
    }
    let phrase = have.windows(wanted.len()).position(|w| w == wanted);
    let window = match phrase {
        Some(at) => at..at + wanted.len(),
        None => smallest_window(&have, &needed),
    };
    let rank = match phrase {
        Some(_) => 0,
        None if window.len() - wanted.len() <= 5 => 1,
        None => 2,
    };
    let matched: Vec<&Token> = tokens[window]
        .iter()
        .filter(|t| wanted.contains(&t.value))
        .collect();
    let (start, end) = (matched.first()?.start, matched.last()?.end);
    let before: String = {
        let head: Vec<char> = text[..start].chars().collect();
        head[head.len().saturating_sub(60)..].iter().collect()
    };
    let after: String = text[end..].chars().take(60).collect();
    Some(Hit {
        page: block.page,
        order,
        excerpt: format!("{before}{}{after}", &text[start..end]),
        rank,
    })
}

/// The shortest run holding every wanted word as often as asked.
fn smallest_window(have: &[String], needed: &BTreeMap<&str, usize>) -> std::ops::Range<usize> {
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut satisfied, mut left) = (0, 0);
    let mut best = 0..have.len();
    for (right, word) in have.iter().enumerate() {
        if let Some(want) = needed.get(word.as_str()) {
            let n = seen.entry(word.as_str()).or_insert(0);
            *n += 1;
            satisfied += usize::from(n == want);
        }
        while satisfied == needed.len() && left <= right {
            if right + 1 - left < best.len() {
                best = left..right + 1;
            }
            if let Some(want) = needed.get(have[left].as_str()) {
                let n = seen.entry(have[left].as_str()).or_insert(0);
                satisfied -= usize::from(n == want);
                *n -= 1;
            }
            left += 1;
        }
    }
    best
}

// ── the outline ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Definition,
    Example,
    Question,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub kind: Kind,
    pub body: String,
    /// A question's answer: the word or words left out.
    pub answer: Option<String>,
    /// The sentence it was copied from.
    pub evidence: String,
    pub page: usize,
    /// The citation rules passed. Anything they can't confirm says so.
    pub verified: bool,
}

/// Definitions, examples and fill-in-the-blank questions, in reading order.
/// Never an explanation: that would need a model.
pub fn outline(blocks: &[Block]) -> Vec<Section> {
    let mut definitions = Vec::new();
    for b in blocks {
        for s in sentences(&b.text) {
            if let Some(term) = definition_term(&s) {
                definitions.push((b, term, s));
            }
        }
    }
    let section = |kind, body: String, answer, evidence: String, page| Section {
        kind,
        body,
        answer,
        evidence,
        page,
        verified: false,
    };
    let mut out: Vec<(Section, &Block)> = definitions
        .iter()
        .map(|(b, _, s)| (section(Kind::Definition, s.clone(), None, s.clone(), b.page), *b))
        .collect();
    for b in blocks {
        if let Some(s) = sentences(&b.text).into_iter().find(|s| is_example(s)) {
            out.push((section(Kind::Example, s.clone(), None, s, b.page), b));
        }
    }
    for (b, term, s) in definitions.iter().take(5) {
        let question = blank_out(s, term);
        out.push((
            section(Kind::Question, question, Some(term.clone()), s.clone(), b.page),
            b,
        ));
    }
    out.into_iter()
        .map(|(mut s, b)| {
            s.verified = cited(&s, &b.text);
            s
        })
        .collect()
}

/// The sentence with its term replaced, whatever its case.
fn blank_out(sentence: &str, term: &str) -> String {
    Regex::new(&format!("(?i){}", regex::escape(term)))
        .map(|r| r.replace(sentence, "______").into_owned())
        .unwrap_or_else(|_| sentence.to_owned())
}

fn sentences(text: &str) -> Vec<String> {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = Vec::new();
    let mut current = String::new();
    for word in flat.split(' ').filter(|w| !w.is_empty()) {
        if !current.is_empty() {
            current.push(' ');
        }
        current.push_str(word);
        if word.ends_with(['.', '!', '?']) {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

const PROSE: [&str; 6] = ["is", "are", "means", "refers to", "occurs when", "exists when"];

/// The term a sentence defines, if it does and the term is at most six words.
fn definition_term(sentence: &str) -> Option<String> {
    let short = |term: &str| {
        let term = term.trim();
        let n = term.chars().count();
        (n > 0 && n <= 80 && term.split_whitespace().count() <= 6).then(|| term.to_owned())
    };
    if let Some((term, rest)) = sentence.split_once(':')
        && rest.starts_with(' ')
        && !rest.trim().is_empty()
        && let Some(term) = short(term)
    {
        return Some(term);
    }
    let lower = sentence.to_lowercase();
    // Offsets in `lower` are only good in `sentence` when nothing changed size.
    if lower.len() != sentence.len() {
        return None;
    }
    let at = PROSE
        .iter()
        .filter_map(|verb| {
            let i = lower.find(&format!(" {verb} "))?;
            (i + verb.len() + 2 < lower.len()).then_some(i)
        })
        .min()?;
    short(sentence.get(..at)?)
}

fn is_example(sentence: &str) -> bool {
    let n = normalize(sentence);
    ["example", "e.g.", "for instance", "consider"]
        .iter()
        .any(|cue| n.contains(cue))
        || ["→", "->", "=>"].iter().any(|a| sentence.contains(a))
}

/// iOS's citation rules for copied text: a useful quote length (C-2), the
/// quote really in the source (C-3), no invented number or notation (C-4),
/// and an answer found in what's quoted (C-6). Fails closed. iOS quotes a
/// question's whole paragraph, so a long one can never be verified there; here
/// it quotes the sentence the question was made from.
fn cited(s: &Section, source: &str) -> bool {
    let source = normalize(source);
    let evidence = normalize(&s.evidence);
    let words = tokens(&evidence).len();
    if !(6..=40).contains(&words) || !source.contains(&evidence) {
        return false;
    }
    let claims = [Some(&s.body), s.answer.as_ref()];
    if claims
        .into_iter()
        .flatten()
        .flat_map(|t| protected_claims(t))
        .any(|c| !source.contains(&normalize(&c)))
    {
        return false;
    }
    match (s.kind, &s.answer) {
        (Kind::Question, Some(a)) => {
            let a = normalize(a);
            !a.is_empty() && evidence.contains(&a)
        }
        (Kind::Question, None) => false,
        _ => true,
    }
}

/// Numbers and notation, which a summary must never make up: "3NF", "A -> B".
fn protected_claims(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| w.chars().any(|c| c.is_ascii_digit()))
        .map(str::to_owned)
        .collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    for w in words.windows(3) {
        if matches!(w[1], "→" | "->" | "=>") {
            out.push(w.join(" "));
        }
    }
    out
}

/// What "Copy" puts on the clipboard.
pub fn citation(text: &str, title: &str, page: Option<usize>) -> String {
    match page {
        Some(p) => format!("“{text}” — {title}, page {p}"),
        None => format!("“{text}” — {title}"),
    }
}

/// Whether the pages mean anything: the note was made from several.
pub fn has_pages(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| b.page > 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b(page: usize, text: &str) -> Block {
        Block {
            page,
            text: text.into(),
        }
    }

    #[test]
    fn normalizes_typography_compatibility_and_line_break_hyphens() {
        assert_eq!(
            normalize("Ｐａｒｔｉａｌ de-\npendency — ‘3NF’"),
            "partial dependency - '3nf'"
        );
    }

    #[test]
    fn tokens_keep_terms_and_fold_light_suffixes() {
        assert_eq!(
            values("dependencies 3NF BCNF 2nd classes"),
            ["dependency", "3nf", "bcnf", "2nd", "class"]
        );
    }

    #[test]
    fn exact_phrases_rank_before_near_and_scattered_words() {
        let blocks = [
            b(3, "A partial dependency exists here."),
            b(1, "Partial functional dependency is discussed."),
            b(
                2,
                "Partial words sit across many unrelated database normalization tokens before dependency.",
            ),
        ];
        let got: Vec<(usize, u8)> = search(&blocks, "partial dependency")
            .iter()
            .map(|h| (h.order, h.rank))
            .collect();
        assert_eq!(got, vec![(0, 0), (1, 1), (2, 2)]);
    }

    #[test]
    fn excerpts_stay_within_the_block() {
        let text = format!("dependency {}", "x".repeat(300));
        let hits = search(&[b(1, &text)], "dependency");
        assert!(hits[0].excerpt.chars().count() <= 130);
        assert!(hits[0].excerpt.starts_with("dependency"));
    }

    #[test]
    fn a_repeated_word_must_be_there_twice() {
        let blocks = [
            b(1, "dependency only once"),
            b(2, "dependency and another dependency"),
        ];
        let hits = search(&blocks, "dependency dependency");
        assert_eq!(hits.iter().map(|h| h.page).collect::<Vec<_>>(), [2]);
        assert!(search(&blocks, " ").is_empty());
    }

    #[test]
    fn a_note_becomes_one_block_per_paragraph_with_its_page() {
        let got = blocks("Page 1\n\n# Keys\nA key is unique.\n\n- one\n- two\n\nPage 2\n\nLast.");
        assert_eq!(
            got,
            vec![b(1, "Keys\nA key is unique."), b(1, "one\ntwo"), b(2, "Last.")]
        );
        assert!(has_pages(&got));
        assert!(!has_pages(&blocks("Just text.")));
    }

    #[test]
    fn builds_definitions_examples_and_questions_without_explanations() {
        let text = "Partial dependency occurs when a non-key attribute depends on part of a composite key. \
                    For example, room number depends on part of the registration key.";
        let got = outline(&[b(1, text)]);
        assert_eq!(
            got.iter().map(|s| s.kind).collect::<Vec<_>>(),
            [Kind::Definition, Kind::Example, Kind::Question]
        );
        assert!(got.iter().all(|s| s.verified), "{got:?}");
        let q = &got[2];
        assert_eq!(q.answer.as_deref(), Some("Partial dependency"));
        assert!(q.body.starts_with("______ occurs when"));
    }

    #[test]
    fn a_definition_too_short_to_check_says_so() {
        let got = outline(&[b(1, "Key: an id.")]);
        assert_eq!(got[0].kind, Kind::Definition);
        assert!(!got[0].verified);
    }

    #[test]
    fn numbers_and_notation_must_appear_in_the_source() {
        let source = "A partial dependency occurs when an attribute depends on part of a composite key in 3NF examples.";
        let with = |body: &str| Section {
            kind: Kind::Definition,
            body: body.into(),
            answer: None,
            evidence: source.into(),
            page: 1,
            verified: false,
        };
        assert!(cited(&with("This is a 3NF example."), source));
        assert!(!cited(&with("This is a 4NF rule."), source));
        let mut q = with("A ______ dependency uses part of a key.");
        q.kind = Kind::Question;
        q.answer = Some("partial".into());
        assert!(cited(&q, source));
        q.answer = Some("transitive".into());
        assert!(!cited(&q, source));
        q.answer = None;
        assert!(!cited(&q, source));
    }

    #[test]
    fn copying_names_the_page_only_when_there_are_pages() {
        assert_eq!(
            citation("A key.", "Syllabus", Some(2)),
            "“A key.” — Syllabus, page 2"
        );
        assert_eq!(citation("A key.", "Syllabus", None), "“A key.” — Syllabus");
    }
}
