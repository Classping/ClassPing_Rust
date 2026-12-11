//! Reading Brightspace's JSON. Only values ClassPing can show honestly are
//! kept: a grade with no points, a hidden folder or an inactive quiz is left
//! out, never guessed at (iOS `BrightspaceParser`, web `parseBrightspaceGrades`).

use chrono::{DateTime, NaiveDate, NaiveDateTime};
use serde_json::Value;

use super::{RemoteCourse, RemoteGrade, RemoteWork, WorkSource, kinds};

/// Converts a UTC instant to the student's wall clock. Passed in, because
/// only the app may know the machine's time zone.
pub type ToLocal<'a> = &'a dyn Fn(NaiveDateTime) -> NaiveDateTime;

/// The API versions this site speaks, per product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Versions {
    /// Learning Platform: users, enrollments, courses.
    pub lp: String,
    /// Learning Environment: grades, assignments, quizzes, calendar.
    pub le: String,
}

/// An ISO instant as Brightspace writes it (`2026-12-05T04:59:00.000Z`), in
/// UTC. A value with no zone is read as UTC, which is what Brightspace means.
pub fn utc_instant(text: &str) -> Option<NaiveDateTime> {
    let text = text.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(text) {
        return Some(t.naive_utc());
    }
    ["%Y-%m-%dT%H:%M:%S%.f", "%Y-%m-%dT%H:%M:%S"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(text, f).ok())
}

fn text(v: &Value) -> Option<&str> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty())
}

/// Ids come as numbers or as digit strings depending on the route.
fn number(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn decimal(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
        .filter(|n: &f64| n.is_finite())
}

fn instant(v: &Value, to_local: ToLocal) -> Option<NaiveDateTime> {
    text(v).and_then(utc_instant).map(to_local)
}

/// A route may answer with a bare array or an `ObjectListPage`.
fn objects(v: &Value) -> Option<(&Vec<Value>, Option<String>)> {
    if let Some(list) = v.as_array() {
        return Some((list, None));
    }
    let list = v.get("Objects")?.as_array()?;
    let next = match v.get("Next") {
        None | Some(Value::Null) => None,
        Some(Value::String(next)) if !next.trim().is_empty() => Some(next.trim().to_owned()),
        // An unknown paging value cannot mean that the list is complete.
        _ => return None,
    };
    Some((list, next))
}

pub fn parse_versions(v: &Value) -> Option<Versions> {
    let find = |product: &str| {
        v.as_array()?
            .iter()
            .find(|e| text(&e["ProductCode"]).is_some_and(|c| c.eq_ignore_ascii_case(product)))
            .and_then(|e| text(&e["LatestVersion"]))
            .map(str::to_owned)
    };
    Some(Versions {
        lp: find("lp")?,
        le: find("le")?,
    })
}

pub fn parse_user_id(v: &Value) -> Option<String> {
    text(&v["Identifier"])
        .map(str::to_owned)
        .or_else(|| v["Identifier"].as_i64().map(|n| n.to_string()))
}

/// One course from the student's enrollments, any term.
#[derive(Debug, Clone, PartialEq)]
pub struct Enrollment {
    pub id: i64,
    pub name: String,
    pub code: Option<String>,
    /// Access window, local wall clock, when the site sends one.
    pub start: Option<NaiveDateTime>,
    pub end: Option<NaiveDateTime>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnrollmentPage {
    pub courses: Vec<Enrollment>,
    pub bookmark: Option<String>,
    pub more: bool,
}

/// One page of `myenrollments`. Every course offering is kept, past terms
/// too: picking the semester is the student's choice, not a cut-off date.
pub fn parse_enrollments(v: &Value, to_local: ToLocal) -> Option<EnrollmentPage> {
    let items = v.get("Items")?.as_array()?;
    let courses = items
        .iter()
        .filter_map(|item| {
            let unit = &item["OrgUnit"];
            let kind = &unit["Type"];
            let is = |field: &str, wanted: &str| {
                text(&kind[field]).is_some_and(|t| t.eq_ignore_ascii_case(wanted))
            };
            // "Course" covers tenants that label offerings by code only.
            let course =
                is("Name", "course offering") || is("Code", "course offering") || is("Code", "course");
            let access = &item["Access"];
            if !course || access["CanAccess"].as_bool() == Some(false) {
                return None;
            }
            Some(Enrollment {
                id: number(&unit["Id"])?,
                name: text(&unit["Name"])?.to_owned(),
                code: text(&unit["Code"]).map(str::to_owned),
                start: instant(&access["StartDate"], to_local),
                end: instant(&access["EndDate"], to_local),
                active: access["IsActive"].as_bool() != Some(false),
            })
        })
        .collect();
    let paging = &v["PagingInfo"];
    let bookmark = text(&paging["Bookmark"]).map(str::to_owned).or_else(|| {
        items
            .last()
            .and_then(|i| number(&i["OrgUnit"]["Id"]))
            .map(|n| n.to_string())
    });
    Some(EnrollmentPage {
        courses,
        bookmark,
        more: paging["HasMoreItems"].as_bool().unwrap_or(false),
    })
}

/// A course offering's own record: its semester, dates and description.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CourseInfo {
    pub id: i64,
    /// (id, name) of the semester org unit, when the offering belongs to one.
    pub semester: Option<(i64, String)>,
    pub start: Option<NaiveDateTime>,
    pub end: Option<NaiveDateTime>,
    pub description: Option<String>,
}

pub fn parse_course_info(v: &Value, to_local: ToLocal) -> Option<CourseInfo> {
    let semester = &v["Semester"];
    Some(CourseInfo {
        id: number(&v["Identifier"])?,
        semester: number(&semester["Identifier"]).zip(text(&semester["Name"]).map(str::to_owned)),
        start: instant(&v["StartDate"], to_local),
        end: instant(&v["EndDate"], to_local),
        description: text(&v["Description"]["Text"]).map(str::to_owned),
    })
}

/// Calculated, formula and final totals, and categories: importing these as
/// assessments would count the same work twice (web `lib/brightspace.ts`).
const TOTAL_TYPES: [i64; 5] = [5, 6, 7, 8, 9];
/// Final calculated and final adjusted grades: shown as the course's grade.
const FINAL_TYPES: [i64; 2] = [7, 8];

/// What one course's `myGradeValues` holds: numeric grades, how many values
/// were left out, and the released final grade.
pub struct ParsedGrades {
    pub values: Vec<RemoteGrade>,
    pub skipped: usize,
    pub final_percent: Option<f64>,
}

pub fn parse_grades(v: &Value, user_id: &str, org_unit: i64, to_local: ToLocal) -> Option<ParsedGrades> {
    let (rows, _) = objects(v)?;
    let mut out = ParsedGrades {
        values: Vec::new(),
        skipped: 0,
        final_percent: None,
    };
    for row in rows {
        let kind = row["GradeObjectType"].as_i64();
        let points = decimal(&row["PointsNumerator"]);
        let possible = decimal(&row["PointsDenominator"]);
        if let Some(k) = kind
            && TOTAL_TYPES.contains(&k)
        {
            if FINAL_TYPES.contains(&k)
                && let (Some(p), Some(m)) = (points, possible)
                && m > 0.0
            {
                out.final_percent = Some(p / m * 100.0);
            }
            continue;
        }
        let (Some(object_id), Some(title), Some(points), Some(possible)) = (
            number(&row["GradeObjectIdentifier"]),
            text(&row["GradeObjectName"]),
            points.filter(|p| *p >= 0.0),
            possible.filter(|m| *m > 0.0),
        ) else {
            out.skipped += 1;
            continue;
        };
        // The release date is when the result reached the student. Many UMS
        // grades have none, so the last edit stands in (iOS does the same).
        let when =
            instant(&row["ReleasedDate"], to_local).or_else(|| instant(&row["LastModified"], to_local));
        out.values.push(RemoteGrade {
            user_id: user_id.to_owned(),
            org_unit,
            object_id,
            title: title.chars().take(200).collect(),
            points,
            possible,
            // A weighted course's share (10 means 10%), the same budget
            // ClassPing's weights use. Otherwise the default applies.
            weight: decimal(&row["WeightedDenominator"]).filter(|w| *w > 0.0 && *w <= 100.0),
            date: when.map(|t| t.date()),
        });
    }
    Some(out)
}

/// Assignment folders. Hidden ones are left out.
pub fn parse_dropbox(v: &Value, org_unit: i64, to_local: ToLocal) -> Option<Vec<RemoteWork>> {
    let (rows, _) = objects(v)?;
    Some(
        rows.iter()
            .filter(|r| r["IsHidden"].as_bool() != Some(true))
            .filter_map(|r| {
                let title = text(&r["Name"])?;
                Some(RemoteWork {
                    org_unit,
                    source: WorkSource::Dropbox,
                    id: number(&r["Id"])?,
                    title: title.chars().take(200).collect(),
                    due: instant(&r["DueDate"], to_local),
                    kind: kinds(title).0,
                    grade_object: number(&r["GradeItemId"]),
                })
            })
            .collect(),
    )
}

/// One page of quizzes, and the next page's address. Inactive ones are left out.
pub fn parse_quizzes(
    v: &Value,
    org_unit: i64,
    to_local: ToLocal,
) -> Option<(Vec<RemoteWork>, Option<String>)> {
    let (rows, next) = objects(v)?;
    let work = rows
        .iter()
        .filter(|r| r["IsActive"].as_bool() != Some(false))
        .filter_map(|r| {
            let title = text(&r["Name"])?;
            let (task, _) = kinds(title);
            Some(RemoteWork {
                org_unit,
                source: WorkSource::Quiz,
                id: number(&r["QuizId"])?,
                title: title.chars().take(200).collect(),
                // A quiz with no due date closes at its end date.
                due: instant(&r["DueDate"], to_local).or_else(|| instant(&r["EndDate"], to_local)),
                // "Midterm" stays an exam; anything else here is a quiz.
                kind: if task == crate::model::TaskKind::Exam {
                    task
                } else {
                    crate::model::TaskKind::Quiz
                },
                grade_object: number(&r["GradeItemId"]),
            })
        })
        .collect();
    Some((work, next))
}

/// A calendar entry, already on the student's wall clock.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteEvent {
    pub org_unit: i64,
    pub id: i64,
    pub title: String,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub all_day: bool,
    /// Set when the event only mirrors an assignment or quiz due date, which
    /// is read from the assignment or quiz itself.
    pub associated: bool,
    pub location: Option<String>,
}

/// One page of calendar events, and the next page's address.
pub fn parse_events(v: &Value, to_local: ToLocal) -> Option<(Vec<RemoteEvent>, Option<String>)> {
    let (rows, next) = objects(v)?;
    let events = rows
        .iter()
        .filter_map(|r| {
            let all_day = r["IsAllDayEvent"].as_bool().unwrap_or(false);
            let day = |key: &str| {
                text(&r[key])
                    .and_then(|d| NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok())
                    .and_then(|d| d.and_hms_opt(0, 0, 0))
            };
            // All-day events are calendar days, not instants: no zone shift.
            let (start, end) = if all_day {
                let start = day("StartDay").or_else(|| instant(&r["StartDateTime"], to_local))?;
                (start, day("EndDay").unwrap_or(start))
            } else {
                let start = instant(&r["StartDateTime"], to_local)?;
                (start, instant(&r["EndDateTime"], to_local).unwrap_or(start))
            };
            Some(RemoteEvent {
                org_unit: number(&r["OrgUnitId"])?,
                id: number(&r["CalendarEventId"])?,
                title: text(&r["Title"])?.chars().take(200).collect(),
                start,
                end,
                all_day,
                associated: r["AssociatedEntity"].is_object(),
                location: text(&r["LocationName"]).map(str::to_owned),
            })
        })
        .collect();
    Some((events, next))
}

/// A course from its enrollment and (when readable) its own record.
pub fn remote_course(e: &Enrollment, info: Option<&CourseInfo>) -> RemoteCourse {
    RemoteCourse {
        id: e.id,
        name: e.name.clone(),
        code: e.code.clone(),
        description: info.and_then(|i| i.description.clone()),
        final_percent: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn same(t: NaiveDateTime) -> NaiveDateTime {
        t
    }

    /// New York in December, for the zone tests: five hours behind UTC.
    fn eastern(t: NaiveDateTime) -> NaiveDateTime {
        t - chrono::Duration::hours(5)
    }

    #[test]
    fn versions_pick_lp_and_le() {
        let v = json!([
            {"ProductCode": "lp", "LatestVersion": "1.46"},
            {"ProductCode": "le", "LatestVersion": "1.75"},
            {"ProductCode": "ep", "LatestVersion": "2.5"}
        ]);
        assert_eq!(
            parse_versions(&v),
            Some(Versions {
                lp: "1.46".into(),
                le: "1.75".into()
            })
        );
        assert_eq!(
            parse_versions(&json!([{"ProductCode": "lp", "LatestVersion": "1"}])),
            None
        );
    }

    #[test]
    fn user_id_reads_strings_and_numbers() {
        assert_eq!(parse_user_id(&json!({"Identifier": "42"})).as_deref(), Some("42"));
        assert_eq!(parse_user_id(&json!({"Identifier": 42})).as_deref(), Some("42"));
        assert_eq!(parse_user_id(&json!({})), None);
    }

    #[test]
    fn instants_read_with_or_without_zone() {
        let t = utc_instant("2026-12-05T04:59:00.000Z").unwrap();
        assert_eq!(t.to_string(), "2026-12-05 04:59:00");
        assert_eq!(utc_instant("2026-12-05T04:59:00").unwrap(), t);
        assert_eq!(utc_instant("soon"), None);
    }

    #[test]
    fn enrollments_keep_course_offerings_only() {
        let v = json!({
            "PagingInfo": {"Bookmark": "77", "HasMoreItems": true},
            "Items": [
                {"OrgUnit": {"Id": 77, "Name": "COS 125 Intro", "Code": "COS125-0001-F26",
                             "Type": {"Code": "Course Offering", "Name": "Course Offering"}},
                 "Access": {"IsActive": true, "CanAccess": true, "EndDate": "2026-12-20T05:00:00.000Z"}},
                {"OrgUnit": {"Id": 5, "Name": "Fall 2026", "Type": {"Code": "Semester", "Name": "Semester"}},
                 "Access": {"CanAccess": true}},
                {"OrgUnit": {"Id": "78", "Name": "Hidden", "Type": {"Code": "Course"}},
                 "Access": {"CanAccess": false}},
                {"OrgUnit": {"Id": "79", "Name": "Old", "Type": {"Code": "Course"}},
                 "Access": {"IsActive": false}}
            ]
        });
        let page = parse_enrollments(&v, &same).unwrap();
        assert_eq!(page.courses.len(), 2);
        assert_eq!(page.courses[0].id, 77);
        assert_eq!(page.courses[0].code.as_deref(), Some("COS125-0001-F26"));
        assert!(page.courses[0].end.is_some());
        assert!(!page.courses[1].active, "past offerings stay, marked inactive");
        assert_eq!(page.bookmark.as_deref(), Some("77"));
        assert!(page.more);
        assert!(parse_enrollments(&json!({"nope": 1}), &same).is_none());
    }

    #[test]
    fn course_info_reads_semester_and_description() {
        let v = json!({
            "Identifier": "77",
            "Semester": {"Identifier": "9", "Name": "Fall 2026", "Code": "F26"},
            "StartDate": "2026-09-02T04:00:00.000Z",
            "EndDate": null,
            "Description": {"Text": "Meets MWF 10:00-10:50 AM in Neville 101", "Html": "<p>…</p>"}
        });
        let info = parse_course_info(&v, &same).unwrap();
        assert_eq!(info.semester, Some((9, "Fall 2026".into())));
        assert!(info.start.is_some() && info.end.is_none());
        assert!(info.description.unwrap().contains("MWF"));
    }

    #[test]
    fn grades_skip_totals_and_non_numeric_values() {
        let v = json!([
            {"GradeObjectIdentifier": "1", "GradeObjectName": "Lab 1", "GradeObjectType": 1,
             "PointsNumerator": 9, "PointsDenominator": 10, "WeightedDenominator": 5,
             "LastModified": "2026-10-01T03:00:00.000Z"},
            {"GradeObjectIdentifier": "2", "GradeObjectName": "Participation", "GradeObjectType": 4,
             "PointsNumerator": null, "PointsDenominator": 10},
            {"GradeObjectIdentifier": "3", "GradeObjectName": "Final Calculated Grade", "GradeObjectType": 7,
             "PointsNumerator": 87, "PointsDenominator": 100},
            {"GradeObjectIdentifier": "4", "GradeObjectName": "Category", "GradeObjectType": 9,
             "PointsNumerator": 10, "PointsDenominator": 10}
        ]);
        let g = parse_grades(&v, "42", 77, &eastern).unwrap();
        assert_eq!(g.values.len(), 1);
        assert_eq!(g.skipped, 1);
        assert_eq!(g.final_percent, Some(87.0));
        let lab = &g.values[0];
        assert_eq!(lab.weight, Some(5.0));
        // 03:00 UTC on Oct 1 is still Sept 30 in New York.
        assert_eq!(lab.date.unwrap().to_string(), "2026-09-30");
        assert_eq!(lab.source_key(), "brightspace:ums:user:42:grade:77:1");
    }

    #[test]
    fn grades_accept_an_object_list_page() {
        let v = json!({"Objects": [{"GradeObjectIdentifier": 5, "GradeObjectName": "Quiz",
            "PointsNumerator": "4", "PointsDenominator": "5"}]});
        assert_eq!(parse_grades(&v, "1", 2, &same).unwrap().values[0].points, 4.0);
    }

    #[test]
    fn dropbox_folders_keep_visible_ones_with_due_times() {
        let v = json!([
            {"Id": 11, "Name": "Essay 1", "DueDate": "2026-10-11T03:59:00.000Z", "IsHidden": false, "GradeItemId": 1},
            {"Id": 12, "Name": "Secret", "IsHidden": true},
            {"Id": 13, "Name": "Practice", "DueDate": null}
        ]);
        let w = parse_dropbox(&v, 77, &eastern).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].due.unwrap().to_string(), "2026-10-10 22:59:00");
        assert_eq!(w[0].grade_object, Some(1));
        assert_eq!(w[1].due, None);
        assert_eq!(
            w[0].source_key("42"),
            "brightspace:ums:user:42:course:77:dropbox:11"
        );
    }

    #[test]
    fn quizzes_are_quizzes_unless_they_are_exams() {
        let v = json!({"Next": "https://x/next", "Objects": [
            {"QuizId": 1, "Name": "Quiz 1", "IsActive": true, "DueDate": "2026-10-01T16:00:00Z"},
            {"QuizId": 2, "Name": "Midterm Exam", "IsActive": true, "EndDate": "2026-10-15T16:00:00Z"},
            {"QuizId": 3, "Name": "Draft", "IsActive": false}
        ]});
        let (w, next) = parse_quizzes(&v, 77, &same).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!(w[0].kind, crate::model::TaskKind::Quiz);
        assert_eq!(w[1].kind, crate::model::TaskKind::Exam);
        assert!(
            w[1].due.is_some(),
            "the end date stands in for a missing due date"
        );
        assert_eq!(next.as_deref(), Some("https://x/next"));
    }

    #[test]
    fn events_read_timed_and_all_day_entries() {
        let v = json!({"Objects": [
            {"CalendarEventId": 1, "OrgUnitId": 77, "Title": "Lecture",
             "StartDateTime": "2026-09-07T14:00:00.000Z", "EndDateTime": "2026-09-07T14:50:00.000Z",
             "IsAllDayEvent": false, "AssociatedEntity": null, "LocationName": "Neville 101"},
            {"CalendarEventId": 2, "OrgUnitId": 77, "Title": "Midterm",
             "StartDay": "2026-10-15T00:00:00", "IsAllDayEvent": true},
            {"CalendarEventId": 3, "OrgUnitId": 77, "Title": "Essay 1 - Due",
             "StartDateTime": "2026-10-11T03:59:00.000Z", "IsAllDayEvent": false,
             "AssociatedEntity": {"AssociatedEntityType": "D2L.LE.Dropbox.Dropbox", "AssociatedEntityId": 11}}
        ]});
        let (e, next) = parse_events(&v, &eastern).unwrap();
        assert_eq!(next, None);
        assert_eq!(e.len(), 3);
        assert_eq!(e[0].start.to_string(), "2026-09-07 09:00:00");
        assert_eq!(e[0].location.as_deref(), Some("Neville 101"));
        assert_eq!(
            e[1].start.to_string(),
            "2026-10-15 00:00:00",
            "all-day events don't shift"
        );
        assert!(e[2].associated);
    }
}
