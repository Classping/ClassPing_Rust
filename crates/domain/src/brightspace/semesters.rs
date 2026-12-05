//! Sorting a student's courses into semesters, so they pick one term rather
//! than wading through every course they ever took.
//!
//! The semester's name comes from the best source available: the semester
//! Brightspace files the offering under, then a term in the course's name or
//! code ("Fall 2026", "-F26"), then the season its dates fall in.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};

use super::{CourseInfo, Enrollment, read_course_title};

/// One term's courses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Semester {
    pub name: String,
    /// The earliest start and latest end of its courses, when known.
    pub start: Option<NaiveDate>,
    pub end: Option<NaiveDate>,
    pub course_ids: Vec<i64>,
}

/// Courses that belong to no term at all (a writing centre, an orientation).
pub const OTHER: &str = "Other courses";

fn season_of(date: NaiveDate) -> String {
    let season = match date.month() {
        1..=4 => "Spring",
        5..=7 => "Summer",
        _ => "Fall",
    };
    format!("{season} {}", date.year())
}

fn name_for(e: &Enrollment, info: Option<&CourseInfo>) -> String {
    if let Some((_, name)) = info.and_then(|i| i.semester.as_ref()) {
        return name.clone();
    }
    if let Some(term) = read_course_title(&e.name, e.code.as_deref()).term {
        return term;
    }
    let start = info.and_then(|i| i.start).or(e.start);
    start.map_or_else(|| OTHER.to_owned(), |s| season_of(s.date()))
}

/// Every course under its semester, newest semester first and "Other
/// courses" last.
pub fn group_semesters(enrollments: &[Enrollment], infos: &BTreeMap<i64, CourseInfo>) -> Vec<Semester> {
    let mut by_key: BTreeMap<String, Semester> = BTreeMap::new();
    for e in enrollments {
        let info = infos.get(&e.id);
        let name = name_for(e, info);
        let start = info.and_then(|i| i.start).or(e.start).map(|t| t.date());
        let end = info.and_then(|i| i.end).or(e.end).map(|t| t.date());
        let s = by_key.entry(name.to_lowercase()).or_insert_with(|| Semester {
            name: name.clone(),
            start: None,
            end: None,
            course_ids: Vec::new(),
        });
        if !s.course_ids.contains(&e.id) {
            s.course_ids.push(e.id);
        }
        s.start = match (s.start, start) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        s.end = match (s.end, end) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
    }
    let mut out: Vec<Semester> = by_key.into_values().collect();
    out.sort_by(|a, b| {
        (a.name == OTHER)
            .cmp(&(b.name == OTHER))
            .then(b.start.cmp(&a.start))
            .then(a.name.cmp(&b.name))
    });
    out
}

/// The semester to open on: the one running today, else the next to start,
/// else the most recent. Never "Other courses" while a real term exists.
pub fn default_semester(semesters: &[Semester], today: NaiveDate) -> Option<usize> {
    let terms = || semesters.iter().enumerate().filter(|(_, s)| s.name != OTHER);
    terms()
        .find(|(_, s)| s.start.is_some_and(|a| a <= today) && s.end.is_some_and(|b| today <= b))
        .or_else(|| {
            terms()
                .filter(|(_, s)| s.start.is_some_and(|a| a > today))
                .min_by_key(|(_, s)| s.start)
        })
        .or_else(|| terms().next())
        .map(|(i, _)| i)
        .or_else(|| (!semesters.is_empty()).then_some(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn course(id: i64, name: &str, start: Option<&str>, end: Option<&str>) -> Enrollment {
        Enrollment {
            id,
            name: name.into(),
            code: None,
            start: start.map(|s| d(s).and_hms_opt(0, 0, 0).unwrap()),
            end: end.map(|s| d(s).and_hms_opt(0, 0, 0).unwrap()),
            active: true,
        }
    }

    #[test]
    fn courses_group_by_brightspace_semester_then_name_then_dates() {
        let enrollments = vec![
            course(1, "COS 125 Intro", Some("2026-09-02"), Some("2026-12-18")),
            course(2, "MAT 126 Calculus II (Fall 2026)", None, None),
            course(3, "BIO 100", Some("2026-01-20"), Some("2026-05-08")),
            course(4, "Writing Center", None, None),
        ];
        let mut infos = BTreeMap::new();
        infos.insert(
            1,
            CourseInfo {
                id: 1,
                semester: Some((9, "Fall 2026".into())),
                ..CourseInfo::default()
            },
        );
        let s = group_semesters(&enrollments, &infos);
        let names: Vec<&str> = s.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Fall 2026", "Spring 2026", OTHER]);
        assert_eq!(s[0].course_ids, [1, 2]);
        assert_eq!(s[0].start, Some(d("2026-09-02")));
        assert_eq!(s[0].end, Some(d("2026-12-18")));
    }

    #[test]
    fn the_running_semester_is_picked_first() {
        let s = vec![
            Semester {
                name: "Spring 2027".into(),
                start: Some(d("2027-01-19")),
                end: Some(d("2027-05-07")),
                course_ids: vec![],
            },
            Semester {
                name: "Fall 2026".into(),
                start: Some(d("2026-09-02")),
                end: Some(d("2026-12-18")),
                course_ids: vec![],
            },
        ];
        assert_eq!(default_semester(&s, d("2026-12-05")), Some(1));
        // Over the winter break, the next term.
        assert_eq!(default_semester(&s, d("2026-12-28")), Some(0));
        // After everything, the most recent.
        assert_eq!(default_semester(&s, d("2027-08-01")), Some(0));
        assert_eq!(default_semester(&[], d("2027-08-01")), None);
    }
}
