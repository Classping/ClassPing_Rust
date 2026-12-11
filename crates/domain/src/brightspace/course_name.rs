//! Reading a Brightspace course name. Schools pack a lot into it ("UMaine -
//! COS 125-0001: Intro to Problem Solving (Fall 2026)"), and a planner wants
//! the parts: the subject code for the badge, the title for the name, the
//! section, and the term for picking the semester.

use std::sync::LazyLock;

use regex::Regex;

use crate::class_form::default_short;

/// What a course name says, in parts. Missing parts are `None`; `title` is
/// always something a student would recognise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseTitle {
    /// Subject and number, spaced: "COS 125".
    pub code: Option<String>,
    pub section: Option<String>,
    /// Season and four-digit year: "Fall 2026".
    pub term: Option<String>,
    /// The name with the code, section, term and campus tags taken out.
    pub title: String,
}

// Written once; `LazyLock` builds each pattern the first time it's used.
static TERM_WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(fall|autumn|spring|summer|winter|j-?term)(?:\s+(?:term|semester|session))?\s*,?\s*'?((?:19|20)\d{2}|\d{2})\b")
        .expect("valid pattern")
});
/// Short term codes, only trusted inside a course *code* ("…-F26", "SP26").
static TERM_CODE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[^A-Za-z])(FA|SP|SU|WI|F|S)(\d{2})(?:$|[^0-9])").expect("valid pattern")
});
static COURSE_CODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b([A-Z]{2,5})[ \t\-_.]?(\d{3,4}[A-Z]?)\b").expect("valid pattern"));
static SECTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*[-_./\s]\s*(0\d{1,3}|[A-Z]{1,2}\d{1,3})\b").expect("valid pattern"));
/// Campus tags in front of UMS course names.
static CAMPUS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^\s*(?:umaine|umo|usm|umf|uma|umpi|umm|umfk|ums)\b\s*[-:|]?\s*").expect("valid pattern")
});

/// Four-letter words that look like a subject but aren't.
const NOT_SUBJECTS: [&str; 6] = ["FALL", "TERM", "YEAR", "WEEK", "UNIT", "PART"];

fn season(word: &str) -> &'static str {
    match word.to_ascii_lowercase().as_str() {
        "fall" | "autumn" | "fa" | "f" => "Fall",
        "spring" | "sp" | "s" => "Spring",
        "summer" | "su" => "Summer",
        "winter" | "wi" => "Winter",
        _ => "January",
    }
}

fn year(text: &str) -> String {
    if text.len() == 2 {
        format!("20{text}")
    } else {
        text.to_owned()
    }
}

fn term_in(text: &str, codes_too: bool) -> Option<(String, std::ops::Range<usize>)> {
    if let Some(c) = TERM_WORDS.captures(text) {
        let whole = c.get(0)?;
        return Some((format!("{} {}", season(&c[1]), year(&c[2])), whole.range()));
    }
    if codes_too && let Some(c) = TERM_CODE.captures(text) {
        let m1 = c.get(1)?;
        let m2 = c.get(2)?;
        return Some((
            format!("{} {}", season(m1.as_str()), year(m2.as_str())),
            m1.start()..m2.end(),
        ));
    }
    None
}

fn code_in(text: &str) -> Option<(String, std::ops::Range<usize>)> {
    COURSE_CODE
        .captures_iter(text)
        .find(|c| !NOT_SUBJECTS.contains(&&c[1]))
        .and_then(|c| Some((format!("{} {}", &c[1], &c[2]), c.get(0)?.range())))
}

/// Separators and brackets left at the edges once parts are cut out.
fn tidy(text: &str) -> String {
    let mut s = text.replace("()", "").replace("[]", "");
    loop {
        let before = s.clone();
        s = s
            .trim_matches(|c: char| c.is_whitespace() || "-–—:|/,._".contains(c))
            .to_owned();
        for (open, close) in [("(", ")"), ("[", "]")] {
            if s.starts_with(open) && s.ends_with(close) && s.matches(open).count() == 1 {
                s = s[1..s.len() - 1].to_owned();
            }
        }
        if s == before {
            break;
        }
    }
    // Inner runs of spaces and orphaned separators: "Intro  -  " → "Intro".
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.replace(" ( )", "").replace(" ()", "")
}

/// The parts of a course name, using the course code as a second source
/// for anything the name leaves out.
pub fn read_course_title(name: &str, code: Option<&str>) -> CourseTitle {
    let mut rest = CAMPUS.replace(name.trim(), "").into_owned();
    let term = match term_in(&rest, false) {
        Some((t, range)) => {
            rest.replace_range(range, " ");
            Some(t)
        }
        None => code.and_then(|c| term_in(c, true)).map(|(t, _)| t),
    };
    let mut section = None;
    let found = match code_in(&rest) {
        Some((c, range)) => {
            // A section right after the code: "COS 125-0001".
            let after = &rest[range.end..];
            let cut = SECTION.captures(after).and_then(|s| {
                section = Some(s[1].to_owned());
                s.get(0).map(|m| m.end())
            });
            rest.replace_range(range.start..range.end + cut.unwrap_or(0), " ");
            Some(c)
        }
        None => code.and_then(|c| {
            let (found, range) = code_in(c)?;
            section = SECTION.captures(&c[range.end..]).map(|s| s[1].to_owned());
            Some(found)
        }),
    };
    let cleaned = tidy(&rest);
    let title = if cleaned.chars().any(char::is_alphabetic) {
        cleaned
    } else {
        found.clone().unwrap_or_else(|| name.trim().to_owned())
    };
    CourseTitle {
        code: found,
        section,
        term,
        title,
    }
}

/// The class badge: the code without its space ("COS125"), else the first
/// word of the title as ClassPing always does.
pub fn short_code(title: &CourseTitle) -> String {
    match &title.code {
        Some(code) => code.replace(' ', "").chars().take(8).collect(),
        None => default_short(&title.title),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str) -> CourseTitle {
        read_course_title(name, None)
    }

    #[test]
    fn a_full_ums_name_comes_apart() {
        let t = read("UMaine - COS 125-0001: Intro to Problem Solving (Fall 2026)");
        assert_eq!(t.code.as_deref(), Some("COS 125"));
        assert_eq!(t.section.as_deref(), Some("0001"));
        assert_eq!(t.term.as_deref(), Some("Fall 2026"));
        assert_eq!(t.title, "Intro to Problem Solving");
        assert_eq!(short_code(&t), "COS125");
    }

    #[test]
    fn compact_codes_and_leading_terms() {
        let t = read("Spring 2027 - BIO100 Basic Biology");
        assert_eq!(t.code.as_deref(), Some("BIO 100"));
        assert_eq!(t.term.as_deref(), Some("Spring 2027"));
        assert_eq!(t.title, "Basic Biology");
    }

    #[test]
    fn the_course_code_fills_in_what_the_name_leaves_out() {
        let t = read_course_title("Principles of Microeconomics", Some("UMO-ECO120-0002-F26"));
        assert_eq!(t.code.as_deref(), Some("ECO 120"));
        assert_eq!(t.section.as_deref(), Some("0002"));
        assert_eq!(t.term.as_deref(), Some("Fall 2026"));
        assert_eq!(t.title, "Principles of Microeconomics");
    }

    #[test]
    fn a_name_that_is_only_a_code_keeps_the_code_as_title() {
        let t = read("MAT 126 - 0003 - FALL 2026");
        assert_eq!(t.code.as_deref(), Some("MAT 126"));
        assert_eq!(t.term.as_deref(), Some("Fall 2026"));
        assert_eq!(t.title, "MAT 126");
    }

    #[test]
    fn plain_names_are_left_alone() {
        let t = read("Writing Center Resources");
        assert_eq!(t.code, None);
        assert_eq!(t.term, None);
        assert_eq!(t.title, "Writing Center Resources");
        assert_eq!(short_code(&t), "Writi");
    }

    #[test]
    fn two_digit_years_and_term_words() {
        assert_eq!(
            read("CHY 121 Summer Session '26").term.as_deref(),
            Some("Summer 2026")
        );
        assert_eq!(read("Fall term 2026 PSY 100").term.as_deref(), Some("Fall 2026"));
    }

    #[test]
    fn short_term_codes_are_not_read_from_names() {
        // "S26" in a name could be anything; only a course code is trusted.
        assert_eq!(read("Room S26 orientation").term, None);
    }
}
