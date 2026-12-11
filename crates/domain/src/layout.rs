//! Whether a screen draws its things as cards or the plainer way, remembered
//! on this device (iOS `@AppStorage("notes.layout")`). Tasks keeps its own
//! choice with its filters (`task_view::ListChoices`).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotesLayout {
    /// Big covers, the desktop's first look.
    #[default]
    Covers,
    /// Cards: the class's book, when it meets and its note count.
    Widgets,
}

impl NotesLayout {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Covers => "covers",
            Self::Widgets => "widgets",
        }
    }

    /// Anything unreadable is the covers.
    pub fn parse(s: &str) -> Self {
        if s == "widgets" {
            Self::Widgets
        } else {
            Self::Covers
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_survives_being_saved_and_junk_is_the_covers() {
        for l in [NotesLayout::Covers, NotesLayout::Widgets] {
            assert_eq!(NotesLayout::parse(l.as_str()), l);
        }
        assert_eq!(NotesLayout::parse(""), NotesLayout::Covers);
        assert_eq!(NotesLayout::parse("list"), NotesLayout::Covers);
    }
}
