//! Portable document output for a note. Both exports read the stored Markdown,
//! so the printout and Word file contain the same words as the editor.

use std::io::{Cursor, Write};

use super::markdown::{Block, Inline, Style, parse_blocks, parse_inline};
use super::{Note, NoteColor, note_title};

fn xml(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#39;".into(),
            c if c.is_control() && c != '\n' && c != '\t' => String::new(),
            c => c.to_string(),
        })
        .collect()
}

fn color(c: NoteColor) -> &'static str {
    match c {
        NoteColor::Red => "B5382F",
        NoteColor::Orange => "A2621F",
        NoteColor::Green => "456F3D",
        NoteColor::Blue => "365D7D",
        NoteColor::Purple => "6D4E8C",
    }
}

fn runs(items: &[Inline], props: &str, out: &mut String) {
    for item in items {
        match item {
            Inline::Text(s) | Inline::Code(s) => {
                let code = if matches!(item, Inline::Code(_)) {
                    "<w:rFonts w:ascii=\"Consolas\" w:hAnsi=\"Consolas\"/>"
                } else {
                    ""
                };
                out.push_str(&format!(
                    "<w:r><w:rPr>{props}{code}</w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r>",
                    xml(s)
                ));
            }
            Inline::Styled(style, children) => {
                let extra = match style {
                    Style::Bold => "<w:b/>",
                    Style::Italic => "<w:i/>",
                    Style::Underline => "<w:u w:val=\"single\"/>",
                    Style::Highlight => "<w:shd w:fill=\"FFF1A8\"/>",
                };
                runs(children, &format!("{props}{extra}"), out);
            }
            Inline::Color(c, children) => runs(
                children,
                &format!("{props}<w:color w:val=\"{}\"/>", color(*c)),
                out,
            ),
            Inline::Link { children, .. } => runs(
                children,
                &format!("{props}<w:color w:val=\"245E94\"/><w:u w:val=\"single\"/>"),
                out,
            ),
        }
    }
}

fn paragraph(style: &str, text: &str, prefix: &str) -> String {
    let mut out = format!("<w:p><w:pPr><w:pStyle w:val=\"{style}\"/></w:pPr>");
    if !prefix.is_empty() {
        runs(&[Inline::Text(prefix.into())], "", &mut out);
    }
    runs(&parse_inline(text), "", &mut out);
    out.push_str("</w:p>");
    out
}

fn blocks_xml(blocks: &[Block], out: &mut String) {
    let mut number = 0;
    for block in blocks {
        match block {
            Block::Heading { level, text } => {
                out.push_str(&paragraph(&format!("Heading{}", level.clamp(&1, &3)), text, ""))
            }
            Block::Paragraph(text) => out.push_str(&paragraph("Normal", text, "")),
            Block::Quote(text) => out.push_str(&paragraph("Quote", text, "")),
            Block::Code(text) => {
                for line in text.lines() {
                    out.push_str(&paragraph("Code", line, ""));
                }
            }
            Block::Bullet(text) => out.push_str(&paragraph("Normal", text, "•  ")),
            Block::Numbered(text) => {
                number += 1;
                out.push_str(&paragraph("Normal", text, &format!("{number}.  ")));
            }
            Block::Check { checked, text, .. } => {
                out.push_str(&paragraph("Normal", text, if *checked { "☑  " } else { "☐  " }))
            }
            Block::Columns(columns) => {
                out.push_str("<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr><w:tr>");
                for col in columns {
                    out.push_str("<w:tc>");
                    blocks_xml(col, out);
                    out.push_str("</w:tc>");
                }
                out.push_str("</w:tr></w:tbl>");
            }
            Block::Table(rows) => {
                out.push_str("<w:tbl><w:tblPr><w:tblW w:w=\"0\" w:type=\"auto\"/></w:tblPr>");
                for row in rows {
                    out.push_str("<w:tr>");
                    for cell in row {
                        out.push_str("<w:tc>");
                        out.push_str(&paragraph("Normal", cell, ""));
                        out.push_str("</w:tc>");
                    }
                    out.push_str("</w:tr>");
                }
                out.push_str("</w:tbl>");
            }
        }
    }
}

/// A real OOXML .docx archive, readable by Microsoft Word and LibreOffice.
pub fn word_bytes(note: &Note) -> Result<Vec<u8>, zip::result::ZipError> {
    let mut body = paragraph("Title", &note_title(note), "");
    blocks_xml(&parse_blocks(&note.body), &mut body);
    let document = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body>{body}<w:sectPr/></w:body></w:document>"
    );
    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:rPr><w:b/><w:sz w:val="36"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading2"><w:name w:val="heading 2"/><w:rPr><w:b/><w:sz w:val="26"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="heading 3"/><w:rPr><w:b/><w:sz w:val="22"/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:pPr><w:ind w:left="480"/></w:pPr></w:style><w:style w:type="paragraph" w:styleId="Code"><w:name w:val="Code"/><w:rPr><w:rFonts w:ascii="Consolas" w:hAnsi="Consolas"/></w:rPr></w:style></w:styles>"#;
    let files = [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        ),
        ("word/styles.xml", styles),
        ("word/document.xml", &document),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, contents) in files {
        zip.start_file(path, zip::write::SimpleFileOptions::default())?;
        zip.write_all(contents.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}

/// A printable page that asks the system browser to show its print dialog.
pub fn print_html(note: &Note) -> String {
    let body = html_blocks(&parse_blocks(&note.body));
    format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{}</title><style>body{{font:12pt Arial,sans-serif;max-width:720px;margin:48px auto;color:#222;line-height:1.5}}h1{{font-size:22pt}}h2{{font-size:18pt}}h3{{font-size:14pt}}blockquote{{border-left:3px solid #777;padding-left:16px}}pre{{white-space:pre-wrap}}table{{border-collapse:collapse;width:100%}}td{{border:1px solid #bbb;padding:6px}}.columns{{display:flex;gap:24px}}.columns>div{{flex:1}}@media print{{body{{margin:0;max-width:none}}}}</style></head><body><h1>{}</h1>{body}<script>window.addEventListener('load',()=>window.print())</script></body></html>",
        xml(&note_title(note)),
        xml(&note_title(note))
    )
}

fn html_inline(items: &[Inline]) -> String {
    let mut out = String::new();
    for item in items {
        match item {
            Inline::Text(s) => out.push_str(&xml(s)),
            Inline::Code(s) => out.push_str(&format!("<code>{}</code>", xml(s))),
            Inline::Styled(style, children) => {
                let tag = match style {
                    Style::Bold => "strong",
                    Style::Italic => "em",
                    Style::Underline => "u",
                    Style::Highlight => "mark",
                };
                out.push_str(&format!("<{tag}>{}</{tag}>", html_inline(children)));
            }
            Inline::Color(c, children) => out.push_str(&format!(
                "<span style=\"color:#{}\">{}</span>",
                color(*c),
                html_inline(children)
            )),
            Inline::Link { href, children } => out.push_str(&format!(
                "<a href=\"{}\">{}</a>",
                xml(href),
                html_inline(children)
            )),
        }
    }
    out
}

fn html_blocks(blocks: &[Block]) -> String {
    let mut body = String::new();
    for block in blocks {
        let (tag, text) = match block {
            Block::Heading { level, text } => (format!("h{}", level.clamp(&1, &3)), text.as_str()),
            Block::Paragraph(text) => ("p".into(), text.as_str()),
            Block::Quote(text) => ("blockquote".into(), text.as_str()),
            Block::Code(text) => {
                body.push_str(&format!("<pre>{}</pre>", xml(text)));
                continue;
            }
            Block::Bullet(text) => {
                body.push_str(&format!("<p>• {}</p>", html_inline(&parse_inline(text))));
                continue;
            }
            Block::Numbered(text) => {
                body.push_str(&format!("<p>1. {}</p>", html_inline(&parse_inline(text))));
                continue;
            }
            Block::Check { checked, text, .. } => {
                body.push_str(&format!(
                    "<p>{} {}</p>",
                    if *checked { "☑" } else { "☐" },
                    html_inline(&parse_inline(text))
                ));
                continue;
            }
            Block::Columns(columns) => {
                body.push_str("<div class=\"columns\">");
                for column in columns {
                    body.push_str("<div>");
                    body.push_str(&html_blocks(column));
                    body.push_str("</div>");
                }
                body.push_str("</div>");
                continue;
            }
            Block::Table(rows) => {
                body.push_str("<table>");
                for row in rows {
                    body.push_str("<tr>");
                    for cell in row {
                        body.push_str(&format!("<td>{}</td>", html_inline(&parse_inline(cell))));
                    }
                    body.push_str("</tr>");
                }
                body.push_str("</table>");
                continue;
            }
        };
        body.push_str(&format!("<{tag}>{}</{tag}>", html_inline(&parse_inline(text))));
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn word_file_contains_title_and_formatted_note() {
        let note = Note {
            id: "x".into(),
            class_id: "".into(),
            task_id: None,
            date: "2026-11-20".into(),
            title: "Lab & notes".into(),
            body: "## Results\n**Strong** and *soft*\n| A | B |\n| --- | --- |\n| 1 | 2 |".into(),
            updated_at: 0,
            deleted_at: None,
        };
        let bytes = word_bytes(&note).unwrap();
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut document = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("word/document.xml").unwrap(), &mut document)
            .unwrap();
        assert!(document.contains("Lab &amp; notes"));
        assert!(document.contains("<w:b/>"));
        assert!(document.contains("<w:tbl>"));
    }

    #[test]
    fn print_page_escapes_note_text_and_keeps_inline_formatting() {
        let note = Note {
            id: "x".into(),
            class_id: "".into(),
            task_id: None,
            date: "2026-11-20".into(),
            title: "<Lab>".into(),
            body: "**Important** <script>alert(1)</script>".into(),
            updated_at: 0,
            deleted_at: None,
        };
        let page = print_html(&note);
        assert!(page.contains("<strong>Important</strong>"));
        assert!(page.contains("&lt;script&gt;"));
        assert!(!page.contains("<script>alert(1)</script>"));
    }
}
