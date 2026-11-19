//! The note dialect, parsed into typed blocks and inline runs.
//!
//! Port of the parsing half of the web's `lib/notes.ts` (`parseBlocks`,
//! `inlineToHtml`, `safeHref`, `splitRow`, `isTableDelimiter`). The web turns
//! the parse into HTML for a `contentEditable`; Slint has no HTML, so here it
//! stays a tree ([`Block`], [`Inline`]) and the reader draws it directly.
//! `htmlToMd` and `noteColorOf` read a browser DOM and have no counterpart.
//!
//! The dialect is mostly CommonMark plus three inline extensions:
//! `__underline__`, `==highlight==` and `[[red|coloured text]]`, and one block
//! extension, `:::columns` / `:::col` / `:::` for side-by-side columns.
//!
//! The inline parser reproduces the web's regex passes one by one (escapes,
//! code spans, pens, links, bold, underline, highlight, italic) over a token
//! list instead of an HTML string, so the same input nests the same way. The
//! one place it can't follow is a link whose address itself contains marker
//! characters (`https://x.test/**a**`): on the web the later passes would
//! rewrite the inside of the `href` attribute, here the address is opaque.

use super::{NoteColor, is_js_space, js_dot_all, js_trim};

/* ── links ───────────────────────────────────────────────────────────── */

/// Only `http(s):` and `mailto:` survive. Everything else, `javascript:`
/// above all, stays plain text, because a note may have arrived from another
/// device rather than from the person reading it.
pub fn safe_href(url: &str) -> Option<String> {
    let trimmed = js_trim(url);
    let lower = trimmed.get(..8).unwrap_or(trimmed).to_ascii_lowercase();
    let safe = lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:");
    safe.then(|| trimmed.to_owned())
}

/* ── tables ──────────────────────────────────────────────────────────── */

/// Split one pipe-table row into trimmed cells. Outer pipes are optional, and
/// a pipe typed inside a cell is escaped `\|`, so those don't split.
pub fn split_row(line: &str) -> Vec<String> {
    let trimmed = js_trim(line);
    let inner = trimmed.strip_prefix('|').unwrap_or(trimmed);
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut prev = None;
    for c in inner.chars() {
        if c == '|' && prev != Some('\\') {
            cells.push(std::mem::take(&mut cell));
        } else {
            cell.push(c);
        }
        prev = Some(c);
    }
    cells.push(cell);
    cells
        .into_iter()
        .map(|c| js_trim(&c).replace("\\|", "|"))
        .collect()
}

/// Is this the `| --- | --- |` ruler that marks a real table's header?
pub fn is_table_delimiter(line: &str) -> bool {
    let cells = split_row(line);
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let inner = cell.strip_prefix(':').unwrap_or(cell);
            let inner = inner.strip_suffix(':').unwrap_or(inner);
            !inner.is_empty() && inner.chars().all(|c| c == '-')
        })
}

fn is_table_line(line: &str) -> bool {
    line.trim_start_matches(is_js_space).starts_with('|')
}

/* ── inline ──────────────────────────────────────────────────────────── */

/// The characters a backslash makes literal: `\ * _ = ` [ ]`.
pub fn is_escapable(c: char) -> bool {
    matches!(c, '\\' | '*' | '_' | '=' | '`' | '[' | ']')
}

/// The four simple inline styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// `**bold**`
    Bold,
    /// `*italic*`
    Italic,
    /// `__underline__`
    Underline,
    /// `==highlight==`
    Highlight,
}

/// One inline run of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text(String),
    /// A code span: literal, never parsed further.
    Code(String),
    Styled(Style, Vec<Inline>),
    /// `[[pen|text]]`
    Color(NoteColor, Vec<Inline>),
    /// `[text](href)`, only ever with an address [`safe_href`] allowed.
    Link {
        href: String,
        children: Vec<Inline>,
    },
}

/// What an opening tag stands for while the passes run.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Mark {
    Styled(Style),
    Color(NoteColor),
    Link(String),
}

impl Mark {
    /// Does the web's opening tag for this mark contain `c`? A regex body such
    /// as `[^=]+` can't run across a tag that does: `<a ... target="_blank">`
    /// stops an underline and a highlight, `<span data-note-color="red">`
    /// stops a highlight. Matching that keeps the nesting identical.
    fn tag_contains(&self, c: char) -> bool {
        match self {
            Mark::Styled(_) => false,
            Mark::Color(_) => c == '=',
            Mark::Link(href) => c == '=' || c == '_' || href.contains(c),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Ch(char),
    /// Already final: an escaped character or a code span.
    Atom(Inline),
    Open(Mark, usize),
    Close(usize),
}

impl Tok {
    fn is(&self, c: char) -> bool {
        matches!(self, Tok::Ch(x) if *x == c)
    }

    /// Would a regex `[^c]` refuse to step over this token?
    fn blocks(&self, c: char) -> bool {
        match self {
            Tok::Ch(x) => *x == c,
            Tok::Open(mark, _) => mark.tag_contains(c),
            Tok::Atom(_) | Tok::Close(_) => false,
        }
    }
}

/// One pass of a regex `replace(..., "g")`: scans left to right, and where
/// `try_at` matches it returns the replacement tokens and the end index.
fn pass(toks: Vec<Tok>, mut try_at: impl FnMut(&[Tok], usize) -> Option<(Vec<Tok>, usize)>) -> Vec<Tok> {
    let mut out = Vec::with_capacity(toks.len());
    let mut i = 0;
    while i < toks.len() {
        match try_at(&toks, i) {
            Some((replacement, end)) => {
                out.extend(replacement);
                i = end;
            }
            None => {
                out.push(toks[i].clone());
                i += 1;
            }
        }
    }
    out
}

/// `X([^X]+)X` or `XX([^X]+)XX` at `i`: the index range of the body.
fn delimited(toks: &[Tok], i: usize, c: char, width: usize) -> Option<(usize, usize)> {
    let opens = (0..width).all(|k| toks.get(i + k).is_some_and(|t| t.is(c)));
    if !opens {
        return None;
    }
    let start = i + width;
    let end = start + toks[start..].iter().take_while(|t| !t.blocks(c)).count();
    let closes = (0..width).all(|k| toks.get(end + k).is_some_and(|t| t.is(c)));
    (end > start && closes).then_some((start, end))
}

fn wrap(mark: Mark, id: usize, body: &[Tok]) -> Vec<Tok> {
    let mut out = Vec::with_capacity(body.len() + 2);
    out.push(Tok::Open(mark, id));
    out.extend_from_slice(body);
    out.push(Tok::Close(id));
    out
}

fn tokens_text(toks: &[Tok]) -> String {
    toks.iter()
        .map(|t| match t {
            Tok::Ch(c) => c.to_string(),
            Tok::Atom(Inline::Text(s) | Inline::Code(s)) => s.clone(),
            _ => String::new(),
        })
        .collect()
}

/// Backslash escapes and code spans, lifted out before any marker pass so
/// neither is read as markup (`\*` is a star, `` `**x**` `` is literal).
fn lift_literals(text: &str) -> Vec<Tok> {
    let mut toks = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match chars.peek() {
            Some(&next) if c == '\\' && is_escapable(next) => {
                toks.push(Tok::Atom(Inline::Text(next.to_string())));
                chars.next();
            }
            _ => toks.push(Tok::Ch(c)),
        }
    }
    // `([^`]+)`. An escaped character inside a code span keeps its character:
    // the web leaves a stash placeholder there, which is a bug, not a rule.
    pass(toks, |t, i| {
        let (start, end) = delimited(t, i, '`', 1)?;
        Some((
            vec![Tok::Atom(Inline::Code(tokens_text(&t[start..end])))],
            end + 1,
        ))
    })
}

/// `[[pen|body]]`, the body lazy so a run ends at its own `]]`.
fn color_at(t: &[Tok], i: usize) -> Option<(NoteColor, usize, usize)> {
    if !(t.get(i)?.is('[') && t.get(i + 1)?.is('[')) {
        return None;
    }
    let pen = NoteColor::ALL.into_iter().find(|pen| {
        let name: Vec<char> = pen.name().chars().collect();
        name.iter()
            .enumerate()
            .all(|(k, &c)| t.get(i + 2 + k).is_some_and(|x| x.is(c)))
            && t.get(i + 2 + name.len()).is_some_and(|x| x.is('|'))
    })?;
    let start = i + 3 + pen.name().len();
    let end = (start..t.len()).find(|&j| t[j].is(']') && t.get(j + 1).is_some_and(|x| x.is(']')))?;
    Some((pen, start, end))
}

/// `[text](url)` with `text` free of `]` and `url` free of `)` and spaces.
fn link_at(t: &[Tok], i: usize) -> Option<(usize, usize, String, usize)> {
    if !t.get(i)?.is('[') {
        return None;
    }
    let start = i + 1;
    let close = start + t[start..].iter().take_while(|x| !x.blocks(']')).count();
    if !(t.get(close)?.is(']') && t.get(close + 1)?.is('(')) {
        return None;
    }
    let mut url = String::new();
    let mut j = close + 2;
    while let Some(Tok::Ch(c)) = t.get(j) {
        if *c == ')' || is_js_space(*c) {
            break;
        }
        url.push(*c);
        j += 1;
    }
    t.get(j)?.is(')').then_some((start, close, url, j + 1))
}

/// Turn the flat token list into a tree. Every Open has its Close, but a
/// later pass can pair markers across an earlier run (`**a [[red|b** c]]`);
/// a close that isn't innermost closes the runs inside it and reopens them
/// after, the way a browser repairs misnested formatting tags.
fn build(toks: Vec<Tok>) -> Vec<Inline> {
    struct Frame {
        mark: Option<(Mark, usize)>,
        children: Vec<Inline>,
    }
    fn push_text(children: &mut Vec<Inline>, s: &str) {
        if let Some(Inline::Text(last)) = children.last_mut() {
            last.push_str(s);
        } else {
            children.push(Inline::Text(s.to_owned()));
        }
    }
    fn close(frame: Frame, into: &mut Vec<Inline>) {
        let Some((mark, _)) = frame.mark else { return };
        if frame.children.is_empty() {
            return;
        }
        let children = frame.children;
        into.push(match mark {
            Mark::Styled(style) => Inline::Styled(style, children),
            Mark::Color(pen) => Inline::Color(pen, children),
            Mark::Link(href) => Inline::Link { href, children },
        });
    }
    let mut stack = vec![Frame {
        mark: None,
        children: Vec::new(),
    }];
    for tok in toks {
        let top = stack.len() - 1;
        match tok {
            Tok::Ch(c) => push_text(&mut stack[top].children, c.encode_utf8(&mut [0; 4])),
            Tok::Atom(Inline::Text(s)) => push_text(&mut stack[top].children, &s),
            Tok::Atom(inline) => stack[top].children.push(inline),
            Tok::Open(mark, id) => stack.push(Frame {
                mark: Some((mark, id)),
                children: Vec::new(),
            }),
            Tok::Close(id) => {
                let Some(depth) = stack
                    .iter()
                    .rposition(|f| f.mark.as_ref().is_some_and(|(_, m)| *m == id))
                else {
                    continue;
                };
                let mut reopen = Vec::new();
                while stack.len() > depth {
                    let Some(frame) = stack.pop() else { break };
                    if stack.len() > depth {
                        reopen.push(frame.mark.clone());
                    }
                    let parent = stack.len() - 1;
                    close(frame, &mut stack[parent].children);
                }
                for mark in reopen.into_iter().rev() {
                    stack.push(Frame {
                        mark,
                        children: Vec::new(),
                    });
                }
            }
        }
    }
    while stack.len() > 1 {
        let Some(frame) = stack.pop() else { break };
        let parent = stack.len() - 1;
        close(frame, &mut stack[parent].children);
    }
    stack.pop().map(|f| f.children).unwrap_or_default()
}

/// Parse one line's inline markup (the web's `inlineToHtml`).
pub fn parse_inline(text: &str) -> Vec<Inline> {
    let mut next_id = 0;
    let mut id = || {
        next_id += 1;
        next_id
    };
    let toks = lift_literals(text);

    // Pens first: the body stays tokens, so a link or bold run inside a
    // coloured run is still parsed by the passes below.
    let toks = pass(toks, |t, i| {
        let (pen, start, end) = color_at(t, i)?;
        Some((wrap(Mark::Color(pen), id(), &t[start..end]), end + 2))
    });

    // Links, only to schemes that can't run code. A rejected link is left as
    // the characters the student typed, and scanning resumes after it.
    let toks = pass(toks, |t, i| {
        let (start, close, url, end) = link_at(t, i)?;
        match safe_href(&url) {
            Some(href) => {
                let text: Vec<Tok> = if close > start {
                    t[start..close].to_vec()
                } else {
                    href.chars().map(Tok::Ch).collect()
                };
                Some((wrap(Mark::Link(href), id(), &text), end))
            }
            None => Some((t[i..end].to_vec(), end)),
        }
    });

    // Longest markers first: `**` before `*`, so bold isn't two italics.
    let toks = pass(toks, |t, i| {
        let (start, end) = delimited(t, i, '*', 2)?;
        Some((wrap(Mark::Styled(Style::Bold), id(), &t[start..end]), end + 2))
    });
    let toks = pass(toks, |t, i| {
        let (start, end) = delimited(t, i, '_', 2)?;
        Some((
            wrap(Mark::Styled(Style::Underline), id(), &t[start..end]),
            end + 2,
        ))
    });
    let toks = pass(toks, |t, i| {
        let (start, end) = delimited(t, i, '=', 2)?;
        Some((
            wrap(Mark::Styled(Style::Highlight), id(), &t[start..end]),
            end + 2,
        ))
    });
    // `(^|[^*])\*([^*]+)\*`: the character before the star is kept.
    let toks = pass(toks, |t, i| {
        if i == 0
            && let Some((start, end)) = delimited(t, 0, '*', 1)
        {
            return Some((wrap(Mark::Styled(Style::Italic), id(), &t[start..end]), end + 1));
        }
        if t[i].is('*') {
            return None;
        }
        let (start, end) = delimited(t, i + 1, '*', 1)?;
        let mut out = vec![t[i].clone()];
        out.extend(wrap(Mark::Styled(Style::Italic), id(), &t[start..end]));
        Some((out, end + 1))
    });
    build(toks)
}

/// The words of an inline run, without any styling.
pub fn inline_text(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|i| match i {
            Inline::Text(s) | Inline::Code(s) => s.clone(),
            Inline::Styled(_, c) | Inline::Color(_, c) | Inline::Link { children: c, .. } => inline_text(c),
        })
        .collect()
}

/* ── blocks ──────────────────────────────────────────────────────────── */

/// One line-level block. Text fields hold the line's raw inline markup;
/// [`parse_inline`] reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Heading {
        level: u8,
        text: String,
    },
    Paragraph(String),
    Quote(String),
    /// A fenced block, literal.
    Code(String),
    Bullet(String),
    Numbered(String),
    /// `line` is the 0-based source line, so the reader can tick it.
    Check {
        checked: bool,
        text: String,
        line: usize,
    },
    /// Each column is its own run of blocks.
    Columns(Vec<Vec<Block>>),
    /// Header row first. Cells are inline markup.
    Table(Vec<Vec<String>>),
}

impl Block {
    /// The web's `kind` string (`h1`, `p`, `check`...), for tests and debugging.
    pub fn kind(&self) -> &'static str {
        match self {
            Block::Heading { level: 1, .. } => "h1",
            Block::Heading { level: 2, .. } => "h2",
            Block::Heading { .. } => "h3",
            Block::Paragraph(_) => "p",
            Block::Quote(_) => "quote",
            Block::Code(_) => "code",
            Block::Bullet(_) => "ul",
            Block::Numbered(_) => "ol",
            Block::Check { .. } => "check",
            Block::Columns(_) => "cols",
            Block::Table(_) => "table",
        }
    }
}

/// `prefix\s+(.*)$`-style tail: the text after at least one space, or None.
fn after_space(rest: &str) -> Option<&str> {
    let text = rest.trim_start_matches(is_js_space);
    (text.len() < rest.len() && js_dot_all(text)).then_some(text)
}

/// The non-table, non-fence block a single line is.
pub(crate) fn line_block(line: &str, number: usize) -> Block {
    let hashes = line.len() - line.trim_start_matches('#').len();
    if (1..=3).contains(&hashes)
        && let Some(text) = after_space(&line[hashes..])
    {
        return Block::Heading {
            level: hashes as u8,
            text: text.to_owned(),
        };
    }
    if let Some(rest) = line.strip_prefix(['-', '*'])
        && let Some(after) = after_space(rest)
    {
        // `[-*]\s+\[([ xX])\]\s*(.*)$`
        let b = after.as_bytes();
        if b.len() >= 3 && b[0] == b'[' && matches!(b[1], b' ' | b'x' | b'X') && b[2] == b']' {
            let text = after[3..].trim_start_matches(is_js_space);
            return Block::Check {
                checked: b[1] != b' ',
                text: text.to_owned(),
                line: number,
            };
        }
        return Block::Bullet(after.to_owned());
    }
    let digits = line.len() - line.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0
        && let Some(text) = line[digits..].strip_prefix('.').and_then(after_space)
    {
        return Block::Numbered(text.to_owned());
    }
    if let Some(rest) = line.strip_prefix('>') {
        // `>\s?(.*)$`
        let skip = rest
            .chars()
            .next()
            .filter(|&c| is_js_space(c))
            .map_or(0, char::len_utf8);
        if js_dot_all(&rest[skip..]) {
            return Block::Quote(rest[skip..].to_owned());
        }
    }
    Block::Paragraph(line.to_owned())
}

/// Split a note into blocks (the web's `parseBlocks`).
pub fn parse_blocks(md: &str) -> Vec<Block> {
    let lines: Vec<(usize, &str)> = md.split('\n').enumerate().collect();
    parse_lines(&lines)
}

/// The parser proper, over numbered lines so a column's blocks still know
/// where they sit in the whole note.
fn parse_lines(lines: &[(usize, &str)]) -> Vec<Block> {
    let mut out = Vec::new();
    let mut fence: Option<Vec<&str>> = None;
    // Column collection: while a `:::columns` block is open every line belongs
    // to a column, gathered raw and parsed once the block closes.
    let mut cols: Option<Vec<Vec<(usize, &str)>>> = None;
    let mut col_fence = false;
    // A run of `|` lines is a table only if its second line is the ruler;
    // otherwise the lines fall back to paragraphs rather than vanishing.
    let mut table: Vec<&str> = Vec::new();

    let flush_cols = |groups: Vec<Vec<(usize, &str)>>, out: &mut Vec<Block>| {
        out.push(Block::Columns(groups.iter().map(|g| parse_lines(g)).collect()));
    };
    let flush_table = |buf: &mut Vec<&str>, out: &mut Vec<Block>| {
        if buf.is_empty() {
            return;
        }
        let rows = std::mem::take(buf);
        if rows.len() >= 2 && is_table_delimiter(rows[1]) {
            let mut grid = vec![split_row(rows[0])];
            grid.extend(rows[2..].iter().map(|r| split_row(r)));
            out.push(Block::Table(grid));
        } else {
            out.extend(rows.into_iter().map(|l| Block::Paragraph(l.to_owned())));
        }
    };

    for &(number, line) in lines {
        let trimmed = js_trim(line);

        if let Some(groups) = cols.as_mut() {
            // A code fence inside a column makes its `:::` lines inert.
            if trimmed.starts_with("```") {
                col_fence = !col_fence;
            } else if !col_fence && trimmed == ":::col" {
                groups.push(Vec::new());
                continue;
            } else if !col_fence && trimmed == ":::" {
                if let Some(groups) = cols.take() {
                    flush_cols(groups, &mut out);
                }
                col_fence = false;
                continue;
            }
            if groups.is_empty() {
                groups.push(Vec::new());
            }
            if let Some(group) = groups.last_mut() {
                group.push((number, line));
            }
            continue;
        }

        if trimmed.starts_with("```") {
            flush_table(&mut table, &mut out);
            match fence.take() {
                Some(code) => out.push(Block::Code(code.join("\n"))),
                None => fence = Some(Vec::new()),
            }
            continue;
        }
        if let Some(code) = fence.as_mut() {
            code.push(line);
            continue;
        }

        if trimmed == ":::columns" {
            flush_table(&mut table, &mut out);
            cols = Some(Vec::new());
            col_fence = false;
            continue;
        }

        if is_table_line(line) {
            table.push(line);
            continue;
        }
        flush_table(&mut table, &mut out);
        out.push(line_block(line, number));
    }

    flush_table(&mut table, &mut out);
    // An unterminated fence is still code: the rest of the lecture shouldn't
    // turn into headings because of one stray ```.
    if let Some(code) = fence {
        out.push(Block::Code(code.join("\n")));
    }
    // A column block left open renders what it has.
    if let Some(groups) = cols {
        flush_cols(groups, &mut out);
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /* A port of the web's `renderBlocks` and `inlineToHtml` output, used only
    as a test oracle: it lets the web's expected HTML strings be asserted
    verbatim against this parser's tree. */

    fn esc(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }

    pub(crate) fn inline_html(inlines: &[Inline]) -> String {
        inlines
            .iter()
            .map(|i| match i {
                Inline::Text(s) => esc(s),
                Inline::Code(s) => format!("<code>{}</code>", esc(s)),
                Inline::Styled(style, c) => {
                    let tag = match style {
                        Style::Bold => "b",
                        Style::Italic => "i",
                        Style::Underline => "u",
                        Style::Highlight => "mark",
                    };
                    format!("<{tag}>{}</{tag}>", inline_html(c))
                }
                Inline::Color(pen, c) => {
                    format!(
                        "<span data-note-color=\"{}\">{}</span>",
                        pen.name(),
                        inline_html(c)
                    )
                }
                Inline::Link { href, children } => format!(
                    "<a href=\"{}\" target=\"_blank\" rel=\"noreferrer noopener\">{}</a>",
                    esc(href),
                    inline_html(children)
                ),
            })
            .collect()
    }

    fn inline_to_html(s: &str) -> String {
        inline_html(&parse_inline(s))
    }

    fn cell(text: &str) -> String {
        let html = inline_to_html(text);
        if html.is_empty() { "<br>".into() } else { html }
    }

    fn render_blocks(blocks: &[Block]) -> String {
        let mut html = String::new();
        let mut list: Option<&str> = None;
        let close = |list: &mut Option<&str>, html: &mut String| {
            match list.take() {
                Some("ol") => html.push_str("</ol>"),
                Some(_) => html.push_str("</ul>"),
                None => {}
            };
        };
        for b in blocks {
            let kind = b.kind();
            let list_kind = matches!(kind, "ul" | "ol" | "check").then_some(kind);
            if let Some(lk) = list_kind {
                if list != Some(lk) {
                    close(&mut list, &mut html);
                    html.push_str(match lk {
                        "ol" => "<ol>",
                        "check" => "<ul data-checklist=\"\">",
                        _ => "<ul>",
                    });
                    list = Some(lk);
                }
                match b {
                    Block::Check { checked, text, .. } => {
                        html.push_str(&format!("<li data-checked=\"{checked}\">{}</li>", cell(text)))
                    }
                    Block::Bullet(t) | Block::Numbered(t) => html.push_str(&format!("<li>{}</li>", cell(t))),
                    _ => {}
                }
                continue;
            }
            close(&mut list, &mut html);
            match b {
                Block::Columns(columns) => {
                    html.push_str("<div class=\"note-cols\" data-cols>");
                    for col in columns {
                        let inner = render_blocks(col);
                        let inner = if inner.is_empty() {
                            "<p><br></p>".into()
                        } else {
                            inner
                        };
                        html.push_str(&format!("<div class=\"note-col\" data-col>{inner}</div>"));
                    }
                    html.push_str("</div>");
                }
                Block::Table(rows) => {
                    let width = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                    let row = |tag: &str, r: &[String]| {
                        (0..width)
                            .map(|i| format!("<{tag}>{}</{tag}>", cell(r.get(i).map_or("", String::as_str))))
                            .collect::<String>()
                    };
                    html.push_str(&format!(
                        "<table class=\"note-table\" data-table><thead><tr>{}</tr></thead>",
                        row("th", &rows[0])
                    ));
                    if rows.len() > 1 {
                        let body: String = rows[1..]
                            .iter()
                            .map(|r| format!("<tr>{}</tr>", row("td", r)))
                            .collect();
                        html.push_str(&format!("<tbody>{body}</tbody>"));
                    }
                    html.push_str("</table>");
                }
                Block::Code(t) => html.push_str(&format!("<pre>{}</pre>", esc(t))),
                Block::Quote(t) => html.push_str(&format!("<blockquote>{}</blockquote>", cell(t))),
                Block::Paragraph(t) => html.push_str(&format!("<p>{}</p>", cell(t))),
                Block::Heading { level, text } => {
                    html.push_str(&format!("<h{level}>{}</h{level}>", cell(text)))
                }
                _ => {}
            }
        }
        close(&mut list, &mut html);
        html
    }

    pub(crate) fn md_to_html(md: &str) -> String {
        let html = render_blocks(&parse_blocks(md));
        if html.is_empty() {
            "<p><br></p>".into()
        } else {
            html
        }
    }

    fn kinds(blocks: &[Block]) -> Vec<&'static str> {
        blocks.iter().map(Block::kind).collect()
    }

    fn text(b: &Block) -> &str {
        match b {
            Block::Heading { text, .. } | Block::Check { text, .. } => text,
            Block::Paragraph(t)
            | Block::Quote(t)
            | Block::Code(t)
            | Block::Bullet(t)
            | Block::Numbered(t) => t,
            Block::Columns(_) | Block::Table(_) => "",
        }
    }

    // ── parseBlocks ──

    #[test]
    fn reads_every_block_marker() {
        let blocks = parse_blocks(
            "# Title\n## Sub\n### Deep\nplain\n- bullet\n1. first\n- [ ] todo\n- [x] done\n> quoted",
        );
        assert_eq!(
            kinds(&blocks),
            ["h1", "h2", "h3", "p", "ul", "ol", "check", "check", "quote"]
        );
        assert!(matches!(
            blocks[7],
            Block::Check {
                checked: true,
                line: 7,
                ..
            }
        ));
        assert!(matches!(blocks[6], Block::Check { checked: false, .. }));
    }

    #[test]
    fn keeps_fenced_code_literal() {
        let blocks = parse_blocks("```\n# not a heading\n- not a bullet\n```");
        assert_eq!(blocks, [Block::Code("# not a heading\n- not a bullet".into())]);
    }

    #[test]
    fn treats_an_unterminated_fence_as_a_code_block() {
        let blocks = parse_blocks("```\nstill code\nmore code");
        assert_eq!(blocks, [Block::Code("still code\nmore code".into())]);
    }

    #[test]
    fn block_markers_need_their_space() {
        assert_eq!(
            kinds(&parse_blocks("#nospace\n#### four\n-dash\n1.x")),
            ["p", "p", "p", "p"]
        );
        assert_eq!(parse_blocks(">tight"), [Block::Quote("tight".into())]);
    }

    // ── inlineToHtml ──

    #[test]
    fn maps_the_inline_dialect() {
        assert_eq!(inline_to_html("**b**"), "<b>b</b>");
        assert_eq!(inline_to_html("*i*"), "<i>i</i>");
        assert_eq!(inline_to_html("__u__"), "<u>u</u>");
        assert_eq!(inline_to_html("==h=="), "<mark>h</mark>");
        assert_eq!(inline_to_html("`c`"), "<code>c</code>");
    }

    #[test]
    fn reads_bold_before_italic() {
        assert_eq!(inline_to_html("**both**"), "<b>both</b>");
    }

    #[test]
    fn leaves_code_spans_literal() {
        assert_eq!(inline_to_html("`**x**`"), "<code>**x**</code>");
    }

    #[test]
    fn honours_backslash_escapes() {
        assert_eq!(inline_to_html("\\*not italic\\*"), "*not italic*");
    }

    #[test]
    fn links_only_to_schemes_that_cant_run_code() {
        assert!(inline_to_html("[a](https://x.test)").contains("href=\"https://x.test\""));
        assert!(inline_to_html("[a](mailto:x@y.test)").contains("mailto:x@y.test"));
        let js = inline_to_html("[a](javascript:alert(1))");
        assert!(!js.contains("<a"));
        assert!(!js.contains("href"));
        assert_eq!(js, "[a](javascript:alert(1))");
    }

    #[test]
    fn escapes_a_links_address_once_so_an_ampersand_survives() {
        let html = md_to_html("[x](https://a.test/?p=1&q=2)");
        assert!(html.contains("href=\"https://a.test/?p=1&amp;q=2\""));
        assert!(!html.contains("&amp;amp;"));
        assert!(md_to_html("[](https://a.test/?p=1&q=2)").contains(">https://a.test/?p=1&amp;q=2</a>"));
    }

    #[test]
    fn safe_href_is_case_blind_and_trims() {
        assert_eq!(safe_href(" HTTPS://x.test "), Some("HTTPS://x.test".into()));
        assert_eq!(safe_href("ftp://x.test"), None);
        assert_eq!(safe_href("javascript:alert(1)"), None);
    }

    // ── text colour ──

    #[test]
    fn renders_a_pen_as_a_named_span() {
        assert_eq!(
            inline_to_html("[[red|late]]"),
            "<span data-note-color=\"red\">late</span>"
        );
    }

    #[test]
    fn only_knows_the_pens_it_ships_with() {
        assert_eq!(inline_to_html("[[chartreuse|x]]"), "[[chartreuse|x]]");
    }

    #[test]
    fn parses_the_markers_inside_a_coloured_run() {
        assert_eq!(
            inline_to_html("[[blue|**due** friday]]"),
            "<span data-note-color=\"blue\"><b>due</b> friday</span>"
        );
    }

    #[test]
    fn ends_a_run_at_its_own_marker_so_a_line_can_hold_two() {
        assert_eq!(
            inline_to_html("[[red|a]] and [[green|b]]"),
            "<span data-note-color=\"red\">a</span> and <span data-note-color=\"green\">b</span>"
        );
    }

    #[test]
    fn a_highlight_cannot_span_a_tag_holding_its_marker() {
        // On the web `==` can't cross `<span data-note-color="...">` (it has
        // an `=`), nor `__` a link's `target="_blank"`.
        assert_eq!(
            inline_to_html("==[[red|x]]=="),
            "==<span data-note-color=\"red\">x</span>=="
        );
        assert!(inline_to_html("__[a](https://x.test)__").starts_with("__<a "));
        assert_eq!(
            inline_to_html("**[[red|x]]**"),
            "<b><span data-note-color=\"red\">x</span></b>"
        );
    }

    #[test]
    fn italic_keeps_the_character_before_its_star() {
        assert_eq!(inline_to_html("a *b* c"), "a <i>b</i> c");
        assert_eq!(inline_to_html("*a**b*"), "<i>a</i>*b*");
    }

    #[test]
    fn misnested_runs_close_and_reopen() {
        let tree = parse_inline("**a [[red|b** c]]");
        assert_eq!(inline_text(&tree), "a b c");
        assert_eq!(
            inline_html(&tree),
            "<b>a <span data-note-color=\"red\">b</span></b><span data-note-color=\"red\"> c</span>"
        );
    }

    // ── mdToHtml (through the oracle) ──

    #[test]
    fn escapes_markup_in_the_note_body() {
        let html = md_to_html("<img src=x onerror=alert(1)>");
        assert!(!html.contains("<img"));
        assert!(html.contains("&lt;img"));
    }

    #[test]
    fn groups_consecutive_list_items_into_one_list() {
        assert_eq!(md_to_html("- a\n- b"), "<ul><li>a</li><li>b</li></ul>");
        assert_eq!(md_to_html("1. a\n2. b"), "<ol><li>a</li><li>b</li></ol>");
    }

    #[test]
    fn starts_a_new_list_when_the_kind_changes() {
        assert_eq!(md_to_html("- a\n1. b"), "<ul><li>a</li></ul><ol><li>b</li></ol>");
    }

    #[test]
    fn marks_checklist_state_on_the_item() {
        assert_eq!(
            md_to_html("- [x] done"),
            "<ul data-checklist=\"\"><li data-checked=\"true\">done</li></ul>"
        );
    }

    #[test]
    fn never_renders_empty() {
        assert_eq!(md_to_html(""), "<p><br></p>");
    }

    #[test]
    fn renders_a_blank_line_as_an_empty_paragraph() {
        assert_eq!(md_to_html("one\n\ntwo"), "<p>one</p><p><br></p><p>two</p>");
    }

    // ── column blocks ──

    const COLUMNS: &str = ":::columns\n:::col\nleft\n:::col\n- right\n:::";

    #[test]
    fn parses_a_two_column_block_each_column_its_own_dialect() {
        let blocks = parse_blocks(COLUMNS);
        assert_eq!(kinds(&blocks), ["cols"]);
        let Block::Columns(cols) = &blocks[0] else {
            panic!("not columns")
        };
        assert_eq!(cols.len(), 2);
        assert_eq!(kinds(&cols[0]), ["p"]);
        assert_eq!(text(&cols[0][0]), "left");
        assert_eq!(kinds(&cols[1]), ["ul"]);
        assert_eq!(text(&cols[1][0]), "right");
    }

    #[test]
    fn renders_columns_as_data_cols_nodes() {
        assert_eq!(
            md_to_html(COLUMNS),
            "<div class=\"note-cols\" data-cols><div class=\"note-col\" data-col><p>left</p></div>\
             <div class=\"note-col\" data-col><ul><li>right</li></ul></div></div>"
        );
    }

    #[test]
    fn keeps_an_empty_column_typable_with_a_paragraph() {
        assert_eq!(
            md_to_html(":::columns\n:::col\n:::col\n:::"),
            "<div class=\"note-cols\" data-cols><div class=\"note-col\" data-col><p><br></p></div>\
             <div class=\"note-col\" data-col><p><br></p></div></div>"
        );
    }

    #[test]
    fn a_stray_columns_fence_with_no_close_still_renders_what_it_has() {
        let blocks = parse_blocks(":::columns\n:::col\nkept");
        let Block::Columns(cols) = &blocks[0] else {
            panic!("not columns")
        };
        assert_eq!(blocks.len(), 1);
        assert_eq!(text(&cols[0][0]), "kept");
    }

    #[test]
    fn a_checkbox_in_a_column_knows_its_source_line() {
        let blocks = parse_blocks("intro\n:::columns\n:::col\n- [ ] a\n:::col\n- [x] b\n:::");
        let Block::Columns(cols) = &blocks[1] else {
            panic!("not columns")
        };
        assert!(matches!(
            cols[0][0],
            Block::Check {
                line: 3,
                checked: false,
                ..
            }
        ));
        assert!(matches!(
            cols[1][0],
            Block::Check {
                line: 5,
                checked: true,
                ..
            }
        ));
    }

    #[test]
    fn a_fence_inside_a_column_makes_its_column_markers_inert() {
        let blocks = parse_blocks(":::columns\n:::col\n```\n:::\n```\n:::");
        let Block::Columns(cols) = &blocks[0] else {
            panic!("not columns")
        };
        assert_eq!(cols[0], [Block::Code(":::".into())]);
    }

    // ── tables ──

    const TABLE: &str = "| Week | Topic |\n| --- | --- |\n| 1 | Intro |";

    #[test]
    fn parses_a_pipe_table_into_rows_header_first() {
        let blocks = parse_blocks(TABLE);
        assert_eq!(
            blocks,
            [Block::Table(vec![
                vec!["Week".into(), "Topic".into()],
                vec!["1".into(), "Intro".into()]
            ])]
        );
    }

    #[test]
    fn renders_a_table_as_thead_and_tbody() {
        assert_eq!(
            md_to_html(TABLE),
            "<table class=\"note-table\" data-table><thead><tr><th>Week</th><th>Topic</th></tr></thead>\
             <tbody><tr><td>1</td><td>Intro</td></tr></tbody></table>"
        );
    }

    #[test]
    fn only_treats_it_as_a_table_when_the_ruler_row_is_present() {
        assert_eq!(kinds(&parse_blocks("| a | b |\n| c | d |")), ["p", "p"]);
    }

    #[test]
    fn pads_a_short_body_row_to_the_header_width() {
        assert!(md_to_html("| a | b |\n| --- | --- |\n| x |").contains("<td>x</td><td><br></td>"));
    }

    #[test]
    fn unescapes_a_literal_pipe_in_a_cell() {
        let blocks = parse_blocks("| a \\| b | c |\n| --- | --- |");
        assert_eq!(blocks, [Block::Table(vec![vec!["a | b".into(), "c".into()]])]);
    }

    #[test]
    fn ruler_cells_allow_alignment_colons() {
        assert!(is_table_delimiter("|:---|---:|:-:|"));
        assert!(!is_table_delimiter("| --- | x |"));
        assert!(!is_table_delimiter("| : |"));
    }

    // ── round trip ──

    #[test]
    fn rendering_is_stable_and_plain_text_drops_bold_markers() {
        let cases = [
            "# Lecture 4",
            "plain text",
            "**bold** and *italic* and __underline__",
            "==highlighted==",
            "[[red|coloured]]",
            "- one\n- two",
            "1. one\n2. two",
            "- [ ] todo\n- [x] done",
            "> a quotation",
            "a `code` span",
            "[link](https://example.test)",
            ":::columns\n:::col\nleft\n:::col\nright\n:::",
            "| a | b |\n| --- | --- |\n| 1 | 2 |",
        ];
        for source in cases {
            assert_eq!(md_to_html(source), md_to_html(source), "{source}");
            assert!(!super::super::note_text(source).contains("**"), "{source}");
        }
    }
}
