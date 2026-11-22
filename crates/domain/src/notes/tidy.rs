//! "Tidy note": the same words with clearer layout, on this device.
//!
//! Port of the web's `lib/tidy-note.ts` and `lib/line-diff.ts` (with their
//! tests); iOS `Logic/NoteTidy.swift` is the same. Lossless by design: it only
//! adds structure (`## ` before a heading-like line, `- ` before loose lines)
//! and normalises whitespace. Code, columns and tables stay exactly as they
//! were. Nothing is applied until the student has seen the comparison.

use super::{MAX_NOTE_CHARS, js_len, js_trim};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tidy {
    /// The rearranged note, or the original when nothing changed.
    pub body: String,
    pub changed: bool,
    /// One short line on what was done.
    pub summary: String,
}

/// Longest line folded into a bullet: a wrapped sentence is longer, so prose
/// is never turned into a list.
const SHORT_LINE: usize = 90;

fn is_fence(t: &str) -> bool {
    t.starts_with("```")
}

/// `marker` then whitespace.
fn followed_by_space(t: &str, marker: usize) -> bool {
    t[marker..].starts_with(char::is_whitespace)
}

fn is_heading(t: &str) -> bool {
    let hashes = t.bytes().take_while(|b| *b == b'#').count();
    (1..=3).contains(&hashes) && followed_by_space(t, hashes)
}

fn is_structured(t: &str) -> bool {
    let bullet = t.starts_with(['-', '*']) && followed_by_space(t, 1);
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let numbered = digits > 0 && t[digits..].starts_with('.') && followed_by_space(t, digits + 1);
    is_heading(t) || bullet || numbered || t.starts_with('>')
}

fn is_table_line(line: &str) -> bool {
    line.trim_start().starts_with('|')
}

#[derive(Default)]
struct Flags {
    headings: usize,
    bullets: usize,
    spacing: bool,
}

/// Trailing whitespace off, and any bullet glyph as `- `.
fn normalize_line(line: &str) -> String {
    let line = line.trim_end();
    let body = line.trim_start();
    let indent = &line[..line.len() - body.len()];
    let mut chars = body.chars();
    match chars.next() {
        Some('*' | '\u{2022}' | '\u{B7}' | '\u{2023}' | '\u{25AA}' | '\u{25E6}')
            if chars.as_str().starts_with(char::is_whitespace) =>
        {
            format!("{indent}- {}", chars.as_str().trim_start())
        }
        _ => line.to_owned(),
    }
}

/// An ALL-CAPS label with no sentence punctuation reads as a heading.
fn caps_heading(t: &str) -> bool {
    if js_len(t) > 60 || t.ends_with(['.', '?', '!']) {
        return false;
    }
    let letters: Vec<char> = t.chars().filter(char::is_ascii_alphabetic).collect();
    letters.len() >= 3 && letters.iter().all(char::is_ascii_uppercase)
}

/// A short label ending in a colon, with content beneath it, reads as one too.
fn colon_heading(t: &str) -> bool {
    let Some(label) = t.strip_suffix(':').map(str::trim_end) else {
        return false;
    };
    !label.is_empty()
        && js_len(label) <= 60
        && !label.contains(['.', '?', '!'])
        && label.split_whitespace().count() <= 8
}

fn heading_text(t: &str) -> &str {
    t.strip_suffix(':').map_or(t, str::trim_end)
}

/// One run of ordinary lines: headings first, so a promoted one breaks the
/// list below it, then loose lines grouped. Blank lines break runs, which is
/// what keeps real paragraphs from becoming lists.
fn tidy_plain(input: &[&str], flags: &mut Flags) -> Vec<String> {
    let lines: Vec<String> = input.iter().map(|l| normalize_line(l)).collect();
    let mut headed: Vec<String> = Vec::with_capacity(lines.len());
    for (i, line) in lines.iter().enumerate() {
        let t = js_trim(line);
        let promote = !t.is_empty()
            && !is_structured(t)
            && (caps_heading(t)
                || (lines[i + 1..].iter().any(|l| !js_trim(l).is_empty()) && colon_heading(t)));
        if promote {
            flags.headings += 1;
            headed.push(format!("## {}", heading_text(t)));
        } else {
            headed.push(line.clone());
        }
    }
    let bulletable = |line: &str| {
        let t = js_trim(line);
        !t.is_empty() && !is_structured(t) && js_len(t) <= SHORT_LINE && !t.ends_with(',')
    };
    let mut out = Vec::with_capacity(headed.len());
    let mut i = 0;
    while i < headed.len() {
        let run = headed[i..].iter().take_while(|l| bulletable(l)).count();
        // Two or more loose lines in a row are a list; one stays a line.
        if run >= 2 {
            out.extend(headed[i..i + run].iter().map(|l| format!("- {}", js_trim(l))));
            flags.bullets += 1;
        } else {
            out.push(headed[i].clone());
        }
        i += run.max(1);
    }
    out
}

/// A blank line before every heading, collapsed blank runs, trimmed ends.
fn finalize(lines: &[String], flags: &mut Flags) -> String {
    let mut spaced: Vec<&str> = Vec::with_capacity(lines.len());
    for line in lines {
        if is_heading(js_trim(line)) && spaced.last().is_some_and(|l| !js_trim(l).is_empty()) {
            spaced.push("");
            flags.spacing = true;
        }
        spaced.push(line);
    }
    let joined = spaced.join("\n");
    let mut cleaned = String::with_capacity(joined.len());
    let mut blanks = 0;
    for line in joined.split('\n') {
        let line = line.trim_end_matches([' ', '\t']);
        if line.is_empty() {
            blanks += 1;
            continue;
        }
        if !cleaned.is_empty() {
            cleaned.push_str(if blanks > 0 { "\n\n" } else { "\n" });
        }
        blanks = 0;
        cleaned.push_str(line);
    }
    let cleaned = js_trim(&cleaned).to_owned();
    if cleaned != joined {
        flags.spacing = true;
    }
    cleaned
}

fn summarize(flags: &Flags) -> String {
    let mut parts: Vec<String> = Vec::new();
    match flags.headings {
        0 => {}
        1 => parts.push("added a heading".into()),
        n => parts.push(format!("added {n} headings")),
    }
    if flags.bullets > 0 {
        parts.push("grouped loose lines into lists".into());
    }
    if parts.is_empty() && flags.spacing {
        parts.push("tidied the spacing".into());
    }
    let Some(last) = parts.pop() else {
        return "Tidied the layout.".into();
    };
    let phrase = if parts.is_empty() {
        last
    } else {
        format!("{} and {last}", parts.join(", "))
    };
    let mut chars = phrase.chars();
    let first = chars
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    format!("{first}{}.", chars.as_str())
}

/// Reformat a note. The original comes back untouched when it's already tidy,
/// when the result would be too long, or when it would come back empty, so
/// Apply can never make a note worse.
pub fn tidy_note(input: &str) -> Tidy {
    let text = input.replace("\r\n", "\n").replace('\r', "\n");
    let src: Vec<&str> = text.split('\n').collect();
    let mut flags = Flags::default();
    let mut out: Vec<String> = Vec::new();
    let mut plain: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < src.len() {
        let t = js_trim(src[i]);
        let closes: Option<fn(&str) -> bool> = if is_fence(t) {
            Some(is_fence)
        } else if t == ":::columns" {
            Some(|t| t == ":::")
        } else {
            None
        };
        let table = is_table_line(src[i]);
        if closes.is_some() || table {
            out.extend(tidy_plain(&plain, &mut flags));
            plain.clear();
        }
        if let Some(closes) = closes {
            // Kept exactly, up to and including its closing line.
            out.push(src[i].to_owned());
            i += 1;
            while i < src.len() {
                out.push(src[i].to_owned());
                i += 1;
                if closes(js_trim(src[i - 1])) {
                    break;
                }
            }
        } else if table {
            while i < src.len() && is_table_line(src[i]) {
                out.push(src[i].trim_end().to_owned());
                i += 1;
            }
        } else {
            plain.push(src[i]);
            i += 1;
        }
    }
    out.extend(tidy_plain(&plain, &mut flags));

    let body = finalize(&out, &mut flags);
    if body == input || js_trim(&body).is_empty() || js_len(&body) > MAX_NOTE_CHARS {
        return Tidy {
            body: input.to_owned(),
            changed: false,
            summary: "This note already looks tidy.".into(),
        };
    }
    Tidy {
        body,
        changed: true,
        summary: summarize(&flags),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Same,
    Add,
    Del,
}

/// The line-by-line comparison, so a student can check no word went missing:
/// a longest common subsequence, ties preferring the deletion.
pub fn line_diff(before: &str, after: &str) -> Vec<(LineKind, String)> {
    let a: Vec<&str> = before.split('\n').collect();
    let b: Vec<&str> = after.split('\n').collect();
    if before == after {
        return a.iter().map(|l| (LineKind::Same, (*l).to_owned())).collect();
    }
    // lcs[i][j]: the longest common subsequence of a[i..] and b[j..].
    let mut lcs = vec![vec![0_usize; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i][j] = if a[i] == b[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            out.push((LineKind::Same, a[i].to_owned()));
            (i, j) = (i + 1, j + 1);
        } else if lcs[i + 1][j] >= lcs[i][j + 1] {
            out.push((LineKind::Del, a[i].to_owned()));
            i += 1;
        } else {
            out.push((LineKind::Add, b[j].to_owned()));
            j += 1;
        }
    }
    out.extend(a[i..].iter().map(|l| (LineKind::Del, (*l).to_owned())));
    out.extend(b[j..].iter().map(|l| (LineKind::Add, (*l).to_owned())));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn body(s: &str) -> String {
        tidy_note(s).body
    }
    fn changed(s: &str) -> bool {
        tidy_note(s).changed
    }

    #[test]
    fn promotes_caps_and_groups_loose_lines() {
        let t = tidy_note("NOTES\nfirst point\nsecond point");
        assert!(t.changed);
        assert_eq!(t.body, "## NOTES\n- first point\n- second point");
        assert_eq!(t.summary, "Added a heading and grouped loose lines into lists.");
    }

    #[test]
    fn promotes_a_colon_label_only_with_something_beneath() {
        assert_eq!(body("Topic:\nsome detail here"), "## Topic\nsome detail here");
        assert!(!changed("Topic:"));
    }

    #[test]
    fn bullets_become_dashes_and_blank_runs_collapse() {
        assert_eq!(body("* one\n* two"), "- one\n- two");
        assert_eq!(body("\u{2022} alpha\n\u{2022} beta"), "- alpha\n- beta");
        let t = tidy_note("a\n\n\n\nb\n");
        assert_eq!(
            (t.body.as_str(), t.summary.as_str()),
            ("a\n\nb", "Tidied the spacing.")
        );
    }

    #[test]
    fn prose_code_tables_and_columns_are_left_alone() {
        assert!(!changed(
            "This sentence wraps across a line break,\nand finishes on the next line."
        ));
        assert!(!changed("```\nSHOULD NOT BECOME A HEADING\nx = 1\n```"));
        assert!(!changed("| a | b |\n| --- | --- |\n| 1 | 2 |"));
        assert!(!changed(":::columns\n:::col\nLEFT\n:::col\nright\n:::"));
    }

    #[test]
    fn it_is_idempotent_and_leaves_a_tidy_note_alone() {
        let once = body("NOTES\nfirst point\nsecond point");
        assert!(!changed(&once));
        let t = tidy_note("## Heading\n\n- a\n- b");
        assert!(!t.changed);
        assert_eq!(t.body, "## Heading\n\n- a\n- b");
        assert!(!changed("   "));
    }

    #[test]
    fn no_word_goes_missing() {
        let before = "CELLS:\r\n* Mitochondria \n\nATP is made here,\nin the matrix.\n1. one\n> quote";
        let words = |s: &str| -> Vec<String> {
            s.split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_owned)
                .collect()
        };
        assert_eq!(words(&body(before)), words(before));
    }

    #[test]
    fn the_diff_keeps_context_and_rebuilds_both_sides() {
        let compact = |a: &str, b: &str| -> Vec<String> {
            line_diff(a, b)
                .into_iter()
                .map(|(k, t)| {
                    let mark = match k {
                        LineKind::Same => "s",
                        LineKind::Add => "a",
                        LineKind::Del => "d",
                    };
                    format!("{mark}:{t}")
                })
                .collect()
        };
        assert_eq!(compact("a\nb", "a\nb"), ["s:a", "s:b"]);
        assert_eq!(
            compact("Cells\nMitochondria", "# Cells\n\nMitochondria"),
            ["d:Cells", "a:# Cells", "a:", "s:Mitochondria"]
        );
        assert_eq!(
            compact("keep\ndropped\ntail", "keep\ntail"),
            ["s:keep", "d:dropped", "s:tail"]
        );
        let (before, after) = ("one\ntwo\nthree", "# one\ntwo\nfour");
        let side = |skip: LineKind| -> String {
            line_diff(before, after)
                .into_iter()
                .filter(|(k, _)| *k != skip)
                .map(|(_, t)| t)
                .collect::<Vec<_>>()
                .join("\n")
        };
        assert_eq!(side(LineKind::Add), before);
        assert_eq!(side(LineKind::Del), after);
    }
}
