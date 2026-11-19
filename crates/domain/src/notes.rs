//! Lecture notes (web contract: `lib/notes.ts`, `lib/notes.test.ts`).
use serde::{Deserialize, Serialize};

pub const MAX_NOTE_CHARS: usize = 20_000;
pub const MAX_NOTES: usize = 400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    #[serde(default)]
    pub class_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    pub date: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
}

pub fn fits_budget(next_body: &str) -> bool {
    next_body.chars().count() <= MAX_NOTE_CHARS
}

pub fn matches_search(note: &Note, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty()
        || note.title.to_lowercase().contains(&query)
        || note_text(&note.body).to_lowercase().contains(&query)
}

/// Text used by search and list previews. Markup stays intact in storage.
pub fn note_text(body: &str) -> String {
    body.lines().map(strip_markers).collect::<Vec<_>>().join("\n")
}

fn strip_markers(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.starts_with(":::") || trimmed.starts_with("```") {
        return String::new();
    }
    let mut text = trimmed.trim_start_matches('#').trim_start();
    if let Some(rest) = text.strip_prefix("> ") {
        text = rest;
    }
    for prefix in ["- [ ] ", "- [x] ", "- [X] ", "- ", "* "] {
        if let Some(rest) = text.strip_prefix(prefix) {
            text = rest;
            break;
        }
    }
    text.replace("**", "")
        .replace("__", "")
        .replace("==", "")
        .replace('`', "")
}

pub fn note_title(note: &Note) -> String {
    let title = note.title.trim();
    if !title.is_empty() {
        return title.to_owned();
    }
    note_text(&note.body)
        .lines()
        .find(|line| !line.trim().is_empty())
        .map(|line| line.chars().take(80).collect())
        .unwrap_or_else(|| "Untitled note".into())
}

pub fn note_preview(note: &Note) -> String {
    note_text(&note.body)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .skip(1)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn note(title: &str, body: &str) -> Note {
        Note {
            id: "n".into(),
            class_id: String::new(),
            task_id: None,
            date: "2026-09-08".into(),
            title: title.into(),
            body: body.into(),
            updated_at: 1,
            deleted_at: None,
        }
    }
    #[test]
    fn title_and_preview_follow_web_cases() {
        assert_eq!(note_title(&note("Week 3", "# Something else")), "Week 3");
        assert_eq!(note_title(&note("", "# Photosynthesis\nmore")), "Photosynthesis");
        assert_eq!(note_title(&note("", "")), "Untitled note");
        assert_eq!(
            note_preview(&note("", "# Title\nfirst body line\nsecond")),
            "first body line second"
        );
    }
    #[test]
    fn search_reads_body_and_respects_cap() {
        assert!(matches_search(&note("", "# Photosynthesis"), "photo"));
        assert!(fits_budget(&"x".repeat(MAX_NOTE_CHARS)));
        assert!(!fits_budget(&"x".repeat(MAX_NOTE_CHARS + 1)));
    }
}
