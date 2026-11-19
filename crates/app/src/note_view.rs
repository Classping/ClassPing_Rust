//! The note reader's rows, as the Slint structs `ui/notes.slint` draws.
//!
//! What a note *means* (blocks, numbering, styled markup) is decided in
//! `classping_domain::notes::reader`; this file only reads the pen inks from
//! `ui/theme.slint` and converts the domain rows into Slint values.

use classping_domain::notes::markdown::{Inline, inline_text, parse_blocks};
use classping_domain::notes::reader::{Inks, ReaderLeaf, reader_view, styled_markup};
use slint::{Color, ComponentHandle, ModelRc, StyledText, VecModel};

use crate::{AppWindow, NoteBlock, NoteColumn, NoteLeaf, NoteTableRow, Theme};

fn hex(c: Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}

/// The current theme's inks, so a note re-reads in the right shades when the
/// student flips between light and dark.
pub fn inks(w: &AppWindow) -> Inks {
    let t = w.global::<Theme>();
    Inks {
        red: hex(t.get_note_pen_red()),
        orange: hex(t.get_note_pen_orange()),
        green: hex(t.get_note_pen_green()),
        blue: hex(t.get_note_pen_blue()),
        purple: hex(t.get_note_pen_purple()),
        mark: hex(t.get_note_mark_ink()),
    }
}

/// Styled text for one inline run. Should the markup ever be refused, the
/// words still show, unstyled, rather than the line going blank.
pub fn styled(inlines: &[Inline], inks: &Inks) -> StyledText {
    StyledText::from_markdown(&styled_markup(inlines, inks))
        .unwrap_or_else(|_| StyledText::from_plain_text(&inline_text(inlines)))
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn leaf(l: &ReaderLeaf, inks: &Inks) -> NoteLeaf {
    let rows = l
        .rows
        .iter()
        .enumerate()
        .map(|(i, row)| NoteTableRow {
            cells: model(row.iter().map(|cell| styled(cell, inks)).collect()),
            header: i == 0,
        })
        .collect();
    NoteLeaf {
        kind: l.kind.as_str().into(),
        text: styled(&l.inlines, inks),
        code: l.code.clone().into(),
        checked: l.checked,
        number: i32::try_from(l.number).unwrap_or(i32::MAX),
        line: i32::try_from(l.line).unwrap_or(i32::MAX),
        rows: model(rows),
    }
}

/// The reader rows for a note body.
pub fn blocks(body: &str, inks: &Inks) -> Vec<NoteBlock> {
    reader_view(&parse_blocks(body))
        .iter()
        .map(|item| NoteBlock {
            leaf: leaf(&item.leaf, inks),
            columns: model(
                item.columns
                    .iter()
                    .map(|col| NoteColumn {
                        leaves: model(col.iter().map(|l| leaf(l, inks)).collect()),
                    })
                    .collect(),
            ),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use classping_domain::notes::markdown::parse_inline;

    use super::*;

    fn inks() -> Inks {
        Inks {
            red: "#b5382f".into(),
            orange: "#a2621f".into(),
            green: "#456f3d".into(),
            blue: "#365d7d".into(),
            purple: "#6d4e8c".into(),
            mark: "#806300".into(),
        }
    }

    /// Every line here must reach Slint's own parser without being refused,
    /// so the reader never falls back to plain text for ordinary notes.
    #[test]
    fn slint_accepts_the_markup_for_every_style() {
        let lines = [
            "plain words",
            "**bold** and *italic* and __underline__",
            "==highlighted== text",
            "[[red|late]] and [[green|**due** friday]]",
            "a `code` span with `**stars**`",
            "[slides](https://example.test/a?b=1&c=2) and [](mailto:x@y.test)",
            "<font color=\"red\">not markup</font> <u>nor this</u>",
            "# not a heading, 1. not a list, > not a quote",
            "    leading spaces and trailing  ",
            "**a [[red|b** c]] __[[blue|==mixed==]]__",
            "symbols: \\ ` * _ { } [ ] ( ) # + - . ! | ~ < > & ' \" = ; :",
            "** spaced bold ** and *(punctuated)*",
        ];
        for line in lines {
            let markup = styled_markup(&parse_inline(line.trim()), &inks());
            assert!(StyledText::from_markdown(&markup).is_ok(), "{line} -> {markup}");
        }
    }

    #[test]
    fn a_whole_note_becomes_rows() {
        let rows = blocks(
            "# Week 3\n- [ ] read\n1. a\n2. b\n:::columns\n:::col\nleft\n:::col\nright\n:::\n| a | b |\n| --- | --- |\n| 1 |",
            &inks(),
        );
        let kinds: Vec<String> = rows.iter().map(|b| b.leaf.kind.to_string()).collect();
        assert_eq!(kinds, ["h1", "check", "ol", "ol", "cols", "table"]);
        assert_eq!(rows[3].leaf.number, 2);
    }
}
