//! Every English word the engine reacts to, in one table (iOS
//! `CaptureLexicon.swift`). The recognisers hold the rules; this holds the
//! words, so another language would be another table.

/// Monday first.
pub const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
/// The full name or its first three letters ("tues" and "thurs" aren't).
pub const WEEKDAY: &str =
    "(?:mon(?:day)?|tue(?:sday)?|wed(?:nesday)?|thu(?:rsday)?|fri(?:day)?|sat(?:urday)?|sun(?:day)?)";
/// Words that may lead into a date and leave the title with it.
pub const DATE_LEAD_INS: &[&str] = &["due", "by", "on", "for"];
pub const RELATIVE_DAYS: &[(&str, i64)] = &[("tomorrow", 1), ("tmrw", 1), ("today", 0), ("tonight", 0)];
/// Dates too loose to compute at all.
pub const VAGUE_DATES: &[&str] = &["next week", "later this week", "sometime", "soon"];
/// Words that make a found date or time a guess, not a fact.
pub const UNCERTAINTY: &[&str] = &["maybe", "perhaps", "or"];

pub const AMPM: &str = r"(?:a\.?m\.?|p\.?m\.?)";
/// Parts of the day: kept as a note, never turned into a clock time.
pub const DAY_PARTS: &[&str] = &["morning", "morn", "afternoon", "evening", "tonight"];

pub const STUDY_WORDS: &[&str] = &["study", "prep", "revise", "revision", "practice", "grind"];
pub const PERSONAL_WORDS: &[&str] = &[
    "call",
    "meeting",
    "appointment",
    "bring",
    "buy",
    "pick up",
    "birthday",
];
pub const EXAM_WORDS: &[&str] = &["exam", "midterm", "final", "quiz", "test"];
pub const ASSIGNMENT_WORDS: &[&str] = &[
    "assignment",
    "homework",
    "paper",
    "essay",
    "worksheet",
    "problem set",
    "pset",
    "lab",
    "project",
    "reading",
];
pub const ADD_COURSE: &str = r"(?:add|create|new)[ \t\r\n]+(?:a[ \t\r\n]+)?(?:class|course)";
/// "study for the final on Monday": the date is the exam's, not the task's.
pub const STUDY_FOR: &str = "study for";
pub const STUDY_FOR_EXAMS: &[&str] = &["exam", "midterm", "final", "test"];

pub const DUE_CUES: &[&str] = &[
    "due", "due on", "due by", "submit", "turn in", "hand in", "deadline",
];
pub const REMINDER_CUES: &[&str] = &[
    "remind",
    "remind me",
    "reminder",
    "notify",
    "alert",
    "ping me",
    "nudge me",
];
pub const EVENT_CUES: &[&str] = &[
    "exam on",
    "test on",
    "class at",
    "meeting on",
    "meeting at",
    "presentation on",
    "presentation at",
];
/// Straight and curly apostrophes.
pub const NEGATIONS: &[&str] = &["don't", "don\u{2019}t", "do not", "dont", "never", "no"];
pub const CLAUSE_JOINERS: &[&str] = &["but", "then"];
/// What a reminder sentence starts with, taken out of the title.
pub const REMINDER_LEAD: &str = r"^[ \t\r\n]*(?:please[ \t\r\n]+)?(?:remind me|ping me|nudge me|notify me|alert me|reminder)(?:[ \t\r\n]+(?:to|about|that|of))?(?:[ \t\r\n]*[:,-])?[ \t\r\n]*";

/// If the class name contains `.1`, any alias in `.0` points at it.
pub const SUBJECT_FAMILIES: &[(&[&str], &[&str])] = &[
    (&["machine learning", "ml"], &["machine learning"]),
    (
        &["database", "databases", "sql", "db", "db systems"],
        &["database", "databases"],
    ),
    (
        &["cybersecurity", "cyber", "security"],
        &["cybersecurity", "security"],
    ),
    (&["calculus", "calc", "derivatives"], &["calculus"]),
    (&["linear algebra", "linear"], &["linear"]),
    (
        &["creative writing", "cw", "english", "writing", "poetry"],
        &["writing", "english"],
    ),
    (&["physics", "phys", "kinematics"], &["physics"]),
    (
        &[
            "government",
            "gov",
            "pols",
            "politics",
            "poli sci",
            "american gov",
        ],
        &["government", "gov", "political", "pols"],
    ),
];
/// Broad words that fit several classes at once: always a choice.
pub const BROAD_SUBJECTS: &[(&[&str], &[&str])] = &[
    (
        &["math", "mathematics"],
        &["calculus", "algebra", "mathematics", "math"],
    ),
    (
        &["cs", "comp sci", "computer science"],
        &["cos", "cs", "csci", "computer", "computing"],
    ),
];

/// One alternation of whole phrases; any space matches any run of whitespace.
pub fn alternation(phrases: &[&str]) -> String {
    phrases
        .iter()
        .map(|p| {
            p.split(' ')
                .map(regex::escape)
                .collect::<Vec<_>>()
                .join(r"[ \t\r\n]+")
        })
        .collect::<Vec<_>>()
        .join("|")
}
