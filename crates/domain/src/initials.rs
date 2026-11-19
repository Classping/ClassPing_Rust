//! The two letters on a class's badge. Port of the web's `lib/initials.ts`.
//!
//! "Introduction to Cell Biology II" is "CB": filler words ("intro", "to") and
//! level markers ("II", "101", "2b") say nothing about which class it is.

const FILLER: [&str; 18] = [
    "a",
    "an",
    "and",
    "the",
    "of",
    "to",
    "in",
    "for",
    "on",
    "with",
    "&",
    "intro",
    "introduction",
    "foundations",
    "fundamentals",
    "principles",
    "advanced",
    "applied",
];

fn is_filler(word: &str) -> bool {
    let w = word.to_lowercase();
    FILLER.contains(&w.as_str()) || w == "topics"
}

/// Roman numerals (`ii`, `XIV`) or digits with an optional letter (`101`, `2b`).
fn is_level(word: &str) -> bool {
    let roman = !word.is_empty()
        && word
            .chars()
            .all(|c| matches!(c.to_ascii_lowercase(), 'i' | 'v' | 'x'));
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let numbered =
        !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) && word.len() - digits.len() <= 1;
    roman || numbered
}

pub fn class_initials(name: &str) -> String {
    let separators = |c: char| c.is_whitespace() || ",/:;()-–—".contains(c);
    let words: Vec<String> = name
        .split(separators)
        .map(|w| {
            w.chars()
                .filter(|c| c.is_alphanumeric() || *c == '&')
                .collect::<String>()
        })
        .filter(|w| !w.is_empty())
        .collect();
    let meaningful: Vec<&String> = words.iter().filter(|w| !is_filler(w) && !is_level(w)).collect();
    let pool: Vec<&String> = if meaningful.is_empty() {
        words.iter().collect()
    } else {
        meaningful
    };
    let letters: String = match pool.as_slice() {
        [] => return "?".into(),
        [only] => only.chars().take(2).collect(),
        [first, second, ..] => first.chars().take(1).chain(second.chars().take(1)).collect(),
    };
    letters.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_filler_and_levels() {
        assert_eq!(class_initials("Introduction to Cell Biology II"), "CB");
        assert_eq!(class_initials("Calculus 101"), "CA");
        assert_eq!(class_initials("Organic Chemistry"), "OC");
        assert_eq!(class_initials("History of Art 2b"), "HA");
    }

    #[test]
    fn falls_back_when_everything_is_filler() {
        assert_eq!(class_initials("Intro"), "IN");
        assert_eq!(class_initials(""), "?");
        assert_eq!(class_initials("  --  "), "?");
    }
}
