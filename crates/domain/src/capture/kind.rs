//! What the sentence describes (iOS `KindRecogniser.swift`): a class to add,
//! then study words (they win over exam words, so "midterm prep" is a
//! reminder, not the exam), exam words, work words, personal errands.

use super::text::word;
use super::{Action, Guess, ItemKind, Status, lexicon as l};

pub fn find(lower: &str) -> Guess<ItemKind> {
    let first = |pattern: &str| word(pattern).find(lower).map(|m| m.range());
    let order = [
        (first(l::ADD_COURSE), ItemKind::Course),
        (first(&l::alternation(l::STUDY_WORDS)), ItemKind::Reminder),
        (first(&l::alternation(l::EXAM_WORDS)), ItemKind::Exam),
        (first(&l::alternation(l::ASSIGNMENT_WORDS)), ItemKind::Assignment),
        (first(&l::alternation(l::PERSONAL_WORDS)), ItemKind::Reminder),
    ];
    for (span, kind) in order {
        if span.is_some() {
            return Guess {
                value: Some(kind),
                status: Status::Resolved,
                action: Action::Automatic,
                span,
                alternatives: Vec::new(),
            };
        }
    }
    // No kind word: an assignment, which is safe to assume and easy to change.
    Guess {
        value: Some(ItemKind::Assignment),
        ..Guess::missing()
    }
}
