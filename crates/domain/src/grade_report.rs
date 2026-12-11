//! The term's grades as a spreadsheet (`classping-grades.csv`).
//!
//! Port of the CSV half of the web's `lib/report.ts` (tests from
//! `lib/report.test.ts`); iOS `Logic/GradeReport.swift` is the same file.

use chrono::NaiveDate;

use crate::gpa::{ScaleBand, class_average, credits_for, letter_for, overall_gpa, points_for};
use crate::grade_view::{js_string, js_to_fixed};
use crate::model::{ClassItem, GradeItem, GradeKind};

/// Quote a field, and defuse spreadsheet formula injection: a class named
/// `=HYPERLINK(…)` would otherwise become a live link in a file the student
/// may forward. The apostrophe makes it inert text.
pub fn csv_field(value: &str) -> String {
    let mut s = value.to_owned();
    if s.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        s.insert(0, '\'');
    }
    if s.contains(['"', ',', '\r', '\n']) {
        s = format!("\"{}\"", s.replace('"', "\"\""));
    }
    s
}

fn row<S: AsRef<str>>(cells: &[S]) -> String {
    cells
        .iter()
        .map(|c| csv_field(c.as_ref()))
        .collect::<Vec<_>>()
        .join(",")
}

/// `classes` are this term's and `grades` the live ones.
pub fn build_grade_report(
    classes: &[ClassItem],
    grades: &[GradeItem],
    scale: &[ScaleBand],
    term_name: &str,
    today: NaiveDate,
) -> String {
    let mine =
        |c: &ClassItem| -> Vec<GradeItem> { grades.iter().filter(|g| g.class_id == c.id).cloned().collect() };
    let mut lines = vec![row(&["ClassPing grade report"])];
    if !term_name.trim().is_empty() {
        lines.push(row(&["Term", term_name.trim()]));
    }
    lines.push(row(&["Generated", &today.to_string()]));
    lines.push(String::new());
    lines.push(row(&[
        "Class", "Credits", "Item", "Type", "Date", "Score", "Out of", "Percent", "Weight %",
    ]));
    for c in classes {
        // Oldest first; a stable sort keeps same-day items as they were added.
        let mut items = mine(c);
        items.sort_by(|a, b| a.date.cmp(&b.date));
        for g in items {
            let pct = if g.max > 0.0 { g.score / g.max * 100.0 } else { 0.0 };
            lines.push(row(&[
                c.name.clone(),
                js_string(credits_for(c)),
                g.title.clone(),
                g.kind.map_or("", GradeKind::as_str).to_owned(),
                g.date.clone(),
                js_string(g.score),
                js_string(g.max),
                js_to_fixed(pct, 1),
                js_string(g.weight),
            ]));
        }
    }
    lines.push(String::new());
    lines.push(row(&["Class summary"]));
    lines.push(row(&["Class", "Credits", "Average %", "Letter", "Points"]));
    for c in classes {
        if let Some(avg) = class_average(&mine(c)) {
            lines.push(row(&[
                c.name.clone(),
                js_string(credits_for(c)),
                js_to_fixed(avg, 1),
                letter_for(avg, scale),
                js_to_fixed(points_for(avg, scale), 1),
            ]));
        }
    }
    let gpa = overall_gpa(classes, grades, scale).map_or_else(|| "n/a".into(), |g| js_to_fixed(g, 2));
    lines.push(String::new());
    lines.push(row(&["Overall GPA".to_owned(), gpa]));
    lines.join("\r\n") + "\r\n"
}

/// The file's bytes, with a byte-order mark first: Excel on Windows reads a
/// CSV without one in the old local code page and garbles accented names.
pub fn file_bytes(csv: &str) -> Vec<u8> {
    format!("\u{FEFF}{csv}").into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpa::{default_scale, simple_scale};
    use serde_json::json;

    fn class(id: &str, name: &str) -> ClassItem {
        ClassItem::new(id, name)
    }
    fn grade(id: &str, title: &str, score: f64, weight: f64, date: &str) -> GradeItem {
        GradeItem {
            score,
            weight,
            date: date.into(),
            ..GradeItem::new(id, "c1", title)
        }
    }
    fn build(classes: &[ClassItem], grades: &[GradeItem], term: &str) -> String {
        build_grade_report(
            classes,
            grades,
            &default_scale(),
            term,
            NaiveDate::from_ymd_opt(2026, 8, 10).unwrap(),
        )
    }

    #[test]
    fn fields_are_quoted_and_formulas_made_inert() {
        assert_eq!(csv_field("Chemistry"), "Chemistry");
        assert_eq!(csv_field("He said \"hi\""), "\"He said \"\"hi\"\"\"");
        assert_eq!(csv_field("Maths, Adv"), "\"Maths, Adv\"");
        assert_eq!(csv_field("a\nb"), "\"a\nb\"");
        assert_eq!(
            csv_field("=HYPERLINK(\"http://evil\",\"x\")"),
            "\"'=HYPERLINK(\"\"http://evil\"\",\"\"x\"\")\""
        );
        for (raw, safe) in [("+1", "'+1"), ("-2", "'-2"), ("@cmd", "'@cmd")] {
            assert_eq!(csv_field(raw), safe);
        }
    }

    #[test]
    fn has_a_heading_a_row_per_item_and_a_summary() {
        let grades = [
            grade("b", "Quiz 2", 9.0, 20.0, "2026-08-02"),
            GradeItem {
                max: 10.0,
                kind: Some(GradeKind::Quiz),
                ..grade("a", "Quiz 1", 8.0, 20.0, "2026-08-01")
            },
        ];
        let csv = build(&[class("c1", "Chemistry")], &grades, " Fall 2026 ");
        let lines: Vec<&str> = csv.split("\r\n").collect();
        assert_eq!(lines[0], "ClassPing grade report");
        assert_eq!(lines[1], "Term,Fall 2026");
        assert_eq!(lines[2], "Generated,2026-08-10");
        assert_eq!(lines[5], "Chemistry,1,Quiz 1,quiz,2026-08-01,8,10,80.0,20");
        assert_eq!(lines[6], "Chemistry,1,Quiz 2,,2026-08-02,9,100,9.0,20");
        assert!(csv.contains("Class summary\r\nClass,Credits,Average %,Letter,Points\r\nChemistry,1,44.5,"));
        assert!(csv.ends_with("\r\n"));
        assert!(!csv.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn credits_weigh_the_gpa_and_the_scale_is_honoured() {
        let mut a = class("c1", "A");
        a.extra.insert("credits".into(), json!(3));
        let csv = build_grade_report(
            &[a],
            &[grade("g", "Final", 91.0, 100.0, "2026-08-01")],
            &simple_scale(),
            "",
            NaiveDate::from_ymd_opt(2026, 8, 10).unwrap(),
        );
        assert!(csv.contains("A,3,91.0,A,4.0"));
        assert!(csv.contains("Overall GPA,4.00"));
        assert!(!csv.contains("Term,"));
    }

    #[test]
    fn ungraded_classes_are_skipped_and_no_grades_say_so() {
        let csv = build(&[class("c9", "Empty")], &[], "");
        assert!(!csv.contains("Empty"));
        assert!(csv.contains("Overall GPA,n/a"));
        assert_eq!(&file_bytes("x")[..3], b"\xEF\xBB\xBF");
    }
}
