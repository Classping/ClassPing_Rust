//! What the note reader draws: parsed blocks shaped for a flat UI list.
//!
//! The web renders a note to HTML (`renderBlocks` in `lib/notes.ts`) and
//! `components/NoteReader.tsx` shows that HTML read-only. Slint has no HTML,
//! so this module does the layout half of `renderBlocks` (list numbering,
//! table padding, columns) as data, and [`styled_markup`] spells each inline
//! run in the markup Slint's `StyledText` element reads.
//!
//! `StyledText` knows bold, italic, code, links, `<u>` and `<font color>`,
//! but has no background colour, so a `==highlight==` is drawn in the
//! highlighter's own ink instead of on a yellow field. That is the one visible
//! difference from the web reader.

use super::NoteColor;
use super::markdown::{Block, Inline, Style, line_block, parse_inline};

/// What a reader row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeafKind {
    Heading1,
    Heading2,
    Heading3,
    Paragraph,
    /// An empty line: the web's `<p><br></p>`, a gap in the page.
    Blank,
    Quote,
    Code,
    Bullet,
    Numbered,
    Check,
    Table,
    Columns,
}

impl LeafKind {
    /// The name the Slint view switches on.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Heading1 => "h1",
            Self::Heading2 => "h2",
            Self::Heading3 => "h3",
            Self::Paragraph => "p",
            Self::Blank => "blank",
            Self::Quote => "quote",
            Self::Code => "code",
            Self::Bullet => "ul",
            Self::Numbered => "ol",
            Self::Check => "check",
            Self::Table => "table",
            Self::Columns => "cols",
        }
    }
}

/// One row the reader draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderLeaf {
    pub kind: LeafKind,
    /// The line's inline runs. Headings come wrapped in bold, because
    /// `StyledText` has no font-weight property of its own.
    pub inlines: Vec<Inline>,
    /// A code block's literal text.
    pub code: String,
    pub checked: bool,
    /// An ordered item's number: consecutive items count from 1, as an HTML
    /// `<ol>` does, whatever numbers were typed.
    pub number: usize,
    /// A checklist item's 0-based source line, for [`toggle_check`].
    pub line: usize,
    /// A table's rows, header first, every row padded to the widest.
    pub rows: Vec<Vec<Vec<Inline>>>,
}

impl ReaderLeaf {
    fn new(kind: LeafKind) -> Self {
        Self {
            kind,
            inlines: Vec::new(),
            code: String::new(),
            checked: false,
            number: 0,
            line: 0,
            rows: Vec::new(),
        }
    }

    fn text(kind: LeafKind, text: &str) -> Self {
        // Leading and trailing space would mean something to the markup
        // `StyledText` reads (four spaces start a code block); HTML collapses
        // it anyway, so the web reader never shows it either.
        Self {
            inlines: parse_inline(text.trim()),
            ..Self::new(kind)
        }
    }
}

/// A top-level reader row: a leaf, or a column block holding leaves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReaderItem {
    pub leaf: ReaderLeaf,
    /// Only for [`LeafKind::Columns`]: each column's leaves.
    pub columns: Vec<Vec<ReaderLeaf>>,
}

fn leaf(block: &Block, number: &mut usize) -> Option<ReaderLeaf> {
    if !matches!(block, Block::Numbered(_)) {
        *number = 0;
    }
    Some(match block {
        Block::Heading { level, text } => {
            let kind = match level {
                1 => LeafKind::Heading1,
                2 => LeafKind::Heading2,
                _ => LeafKind::Heading3,
            };
            let mut l = ReaderLeaf::text(kind, text);
            l.inlines = vec![Inline::Styled(Style::Bold, l.inlines)];
            l
        }
        Block::Paragraph(text) if text.trim().is_empty() => ReaderLeaf::new(LeafKind::Blank),
        Block::Paragraph(text) => ReaderLeaf::text(LeafKind::Paragraph, text),
        Block::Quote(text) => ReaderLeaf::text(LeafKind::Quote, text),
        Block::Code(code) => ReaderLeaf {
            code: code.clone(),
            ..ReaderLeaf::new(LeafKind::Code)
        },
        Block::Bullet(text) => ReaderLeaf::text(LeafKind::Bullet, text),
        Block::Numbered(text) => {
            *number += 1;
            ReaderLeaf {
                number: *number,
                ..ReaderLeaf::text(LeafKind::Numbered, text)
            }
        }
        Block::Check { checked, text, line } => ReaderLeaf {
            checked: *checked,
            line: *line,
            ..ReaderLeaf::text(LeafKind::Check, text)
        },
        Block::Table(rows) => {
            let width = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
            let rows = rows
                .iter()
                .map(|r| {
                    (0..width)
                        .map(|i| parse_inline(r.get(i).map_or("", |c| c.trim())))
                        .collect()
                })
                .collect();
            ReaderLeaf {
                rows,
                ..ReaderLeaf::new(LeafKind::Table)
            }
        }
        Block::Columns(_) => return None,
    })
}

/// A column's leaves. A column block typed inside a column (the web parses
/// one, though its editor never makes one) is drawn inline, one level deep.
fn column_leaves(blocks: &[Block]) -> Vec<ReaderLeaf> {
    let mut number = 0;
    let mut out = Vec::new();
    for block in blocks {
        match block {
            Block::Columns(cols) => out.extend(cols.iter().flat_map(|c| column_leaves(c))),
            other => out.extend(leaf(other, &mut number)),
        }
    }
    out
}

/// The reader's rows for a parsed note.
pub fn reader_view(blocks: &[Block]) -> Vec<ReaderItem> {
    let mut number = 0;
    blocks
        .iter()
        .map(|block| match block {
            Block::Columns(cols) => {
                number = 0;
                ReaderItem {
                    leaf: ReaderLeaf::new(LeafKind::Columns),
                    columns: cols.iter().map(|c| column_leaves(c)).collect(),
                }
            }
            other => ReaderItem {
                leaf: leaf(other, &mut number).unwrap_or_else(|| ReaderLeaf::new(LeafKind::Blank)),
                columns: Vec::new(),
            },
        })
        .collect()
}

/// Tick or untick the checklist item on source line `line`, the reader's
/// version of clicking the box in `NoteEditor.tsx`. None when that line isn't
/// a checklist item (the note changed underneath the click).
pub fn toggle_check(body: &str, line: usize) -> Option<String> {
    let mut lines: Vec<String> = body.split('\n').map(str::to_owned).collect();
    let target = lines.get(line)?;
    if !matches!(line_block(target, line), Block::Check { .. }) {
        return None;
    }
    // `[-*]\s+\[` then the mark: the first `[` is the box.
    let open = target.find('[')?;
    let mark = open + 1;
    let flipped = if target.as_bytes().get(mark) == Some(&b' ') {
        "x"
    } else {
        " "
    };
    let mut next = target.clone();
    next.replace_range(mark..mark + 1, flipped);
    lines[line] = next;
    Some(lines.join("\n"))
}

/* ── StyledText markup ───────────────────────────────────────────────── */

/// The inks a reader draws coloured runs in, as `#rrggbb`. The app reads them
/// from `ui/theme.slint`, so each theme keeps its own shades.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inks {
    pub red: String,
    pub orange: String,
    pub green: String,
    pub blue: String,
    pub purple: String,
    /// Stands in for the highlighter's yellow field.
    pub mark: String,
}

impl Inks {
    fn pen(&self, color: NoteColor) -> &str {
        match color {
            NoteColor::Red => &self.red,
            NoteColor::Orange => &self.orange,
            NoteColor::Green => &self.green,
            NoteColor::Blue => &self.blue,
            NoteColor::Purple => &self.purple,
        }
    }
}

/// Note text as literal markup: every ASCII punctuation mark backslashed, so
/// nothing a student typed (or a synced note carried) is read as markup.
fn escape_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for c in s.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Wrap `inner` in a pair of delimiters, leaving its edge spaces outside so
/// CommonMark still reads the delimiters as emphasis.
fn delimit(inner: &str, open: &str, close: &str) -> String {
    let core = inner.trim();
    if core.is_empty() {
        return inner.to_owned();
    }
    let lead = &inner[..inner.len() - inner.trim_start().len()];
    let trail = &inner[inner.trim_end().len()..];
    format!("{lead}{open}{core}{close}{trail}")
}

/// A code span with a fence longer than any backtick run inside it.
fn code_span(code: &str) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest + 1);
    let pad = if code.starts_with('`') || code.ends_with('`') {
        " "
    } else {
        ""
    };
    format!("{fence}{pad}{code}{pad}{fence}")
}

/// Spell inline runs in the markup Slint's `StyledText` reads: CommonMark
/// emphasis, code and links, plus `<u>` and `<font color>`.
pub fn styled_markup(inlines: &[Inline], inks: &Inks) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text(s) => escape_text(s),
            Inline::Code(s) => code_span(s),
            Inline::Styled(style, children) => {
                let inner = styled_markup(children, inks);
                match style {
                    Style::Bold => delimit(&inner, "**", "**"),
                    Style::Italic => delimit(&inner, "*", "*"),
                    Style::Underline => delimit(&inner, "<u>", "</u>"),
                    Style::Highlight => {
                        delimit(&inner, &format!("<font color=\"{}\">", inks.mark), "</font>")
                    }
                }
            }
            Inline::Color(pen, children) => delimit(
                &styled_markup(children, inks),
                &format!("<font color=\"{}\">", inks.pen(*pen)),
                "</font>",
            ),
            Inline::Link { href, children } => {
                let mut dest = String::with_capacity(href.len());
                for c in href.chars() {
                    if matches!(c, '<' | '>' | '\\') {
                        dest.push('\\');
                    }
                    dest.push(c);
                }
                format!("[{}](<{dest}>)", styled_markup(children, inks))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::markdown::parse_blocks;
    use super::*;

    fn inks() -> Inks {
        Inks {
            red: "#aa0000".into(),
            orange: "#bb5500".into(),
            green: "#007700".into(),
            blue: "#0000aa".into(),
            purple: "#550088".into(),
            mark: "#806300".into(),
        }
    }

    fn markup(s: &str) -> String {
        styled_markup(&parse_inline(s), &inks())
    }

    fn kinds(items: &[ReaderItem]) -> Vec<&'static str> {
        items.iter().map(|i| i.leaf.kind.as_str()).collect()
    }

    #[test]
    fn every_block_becomes_a_row() {
        let view = reader_view(&parse_blocks(
            "# T\n## S\n### D\nplain\n\n- b\n1. o\n- [x] c\n> q\n```\ncode\n```\n| a |\n| - |",
        ));
        assert_eq!(
            kinds(&view),
            [
                "h1", "h2", "h3", "p", "blank", "ul", "ol", "check", "quote", "code", "table"
            ]
        );
        assert_eq!(view[9].leaf.code, "code");
        assert!(view[7].leaf.checked);
        assert_eq!(view[7].leaf.line, 7);
    }

    #[test]
    fn numbers_ordered_items_from_one_like_an_html_list() {
        let view = reader_view(&parse_blocks("5. a\n9. b\n- x\n3. c"));
        let numbers: Vec<usize> = view.iter().map(|i| i.leaf.number).collect();
        assert_eq!(numbers, [1, 2, 0, 1]);
    }

    #[test]
    fn headings_draw_bold() {
        let view = reader_view(&parse_blocks("# Cells"));
        assert_eq!(styled_markup(&view[0].leaf.inlines, &inks()), "**Cells**");
    }

    #[test]
    fn pads_table_rows_to_the_widest() {
        let view = reader_view(&parse_blocks("| a | b |\n| --- | --- |\n| x |"));
        let rows = &view[0].leaf.rows;
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.len() == 2));
        assert!(rows[1][1].is_empty());
    }

    #[test]
    fn columns_hold_their_own_rows() {
        let view = reader_view(&parse_blocks(":::columns\n:::col\n1. a\n:::col\n- [ ] b\n:::"));
        assert_eq!(kinds(&view), ["cols"]);
        let cols = &view[0].columns;
        assert_eq!(cols.len(), 2);
        assert_eq!(cols[0][0].number, 1);
        assert_eq!(cols[1][0].line, 4);
    }

    #[test]
    fn toggles_a_checkbox_on_its_line_only() {
        let body = "intro\n- [ ] read ch. 4\n* [X] done";
        assert_eq!(
            toggle_check(body, 1).as_deref(),
            Some("intro\n- [x] read ch. 4\n* [X] done")
        );
        assert_eq!(
            toggle_check(body, 2).as_deref(),
            Some("intro\n- [ ] read ch. 4\n* [ ] done")
        );
        assert_eq!(toggle_check(body, 0), None);
        assert_eq!(toggle_check(body, 9), None);
    }

    #[test]
    fn markup_escapes_everything_the_student_typed() {
        assert_eq!(
            markup("<font color=\"red\">x</font>"),
            r#"\<font color\=\"red\"\>x\<\/font\>"#
        );
        assert_eq!(markup("# not a heading"), "\\# not a heading");
        assert_eq!(markup("a & b"), "a \\& b");
    }

    #[test]
    fn markup_spells_each_style() {
        assert_eq!(markup("**b** *i* __u__"), "**b** *i* <u>u</u>");
        assert_eq!(markup("==h=="), "<font color=\"#806300\">h</font>");
        assert_eq!(markup("[[red|late]]"), "<font color=\"#aa0000\">late</font>");
        assert_eq!(markup("`a*b`"), "`a*b`");
        assert_eq!(
            markup("[slides](https://x.test/a_(b))"),
            "[slides](<https://x.test/a_(b>)\\)"
        );
    }

    #[test]
    fn markup_keeps_edge_spaces_outside_emphasis() {
        assert_eq!(markup("** a **"), " **a** ");
    }

    #[test]
    fn markup_never_links_an_unsafe_address() {
        assert_eq!(
            markup("[a](javascript:alert(1))"),
            r"\[a\]\(javascript\:alert\(1\)\)"
        );
    }

    #[test]
    fn code_spans_survive_backticks() {
        assert_eq!(code_span("a`b"), "``a`b``");
        assert_eq!(code_span("`x"), "`` `x ``");
    }
}
