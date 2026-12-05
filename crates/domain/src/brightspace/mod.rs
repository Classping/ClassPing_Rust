//! UMS Brightspace: classes, work, grades and the semester, read from the
//! student's own signed-in session and imported only after a review.
//!
//! Port of iOS `Logic/BrightspaceImport.swift` (decision D-014, tests from
//! `BrightspaceImportTests.swift`) and the web's `lib/brightspace.ts` (which
//! leaves calculated totals out). The desktop goes further than both: it
//! reads a whole semester (its classes, meeting times, assignments, quizzes
//! and exams, as well as grades) so a new student can set up a term from one
//! sign-in.
//!
//! The student signs in inside a web view that ClassPing never reads
//! cookies from: the signed-in page itself makes the read-only API calls and
//! hands back their JSON (the same rule as the web's browser extension,
//! "only accepts data, never cookies or access tokens").
//!
//! Everything here is pure. Times arrive from Brightspace as UTC instants;
//! the caller passes `to_local`, the one conversion that needs the machine's
//! time zone, so nothing here reads a clock or a zone.
//!
//! Brightspace rarely knows when a class meets, so meeting times are
//! *recognised* rather than read: from repeating calendar events, from the
//! course description, or from schedule text the student pastes. The rows
//! that come out are the paste-timetable rows (`paste_schedule`), checked by
//! the same parser, so the student fills in what's missing in a familiar
//! grid.

mod course_name;
mod meetings;
mod parse;
mod plan;
mod review;
mod semesters;

pub use course_name::{CourseTitle, read_course_title, short_code};
pub use meetings::{Meeting, apply_pasted_schedule, infer_meetings, meetings_in_text};
pub use parse::{
    CourseInfo, Enrollment, EnrollmentPage, ParsedGrades, RemoteEvent, ToLocal, Versions, parse_course_info,
    parse_dropbox, parse_enrollments, parse_events, parse_grades, parse_quizzes, parse_user_id,
    parse_versions, remote_course, utc_instant,
};
pub use plan::{
    CoursePlan, Destination, ImportChoice, ImportOutcome, ImportSummary, PlannerNow, course_rows,
    plan_import, suggested_destination, untimed,
};
pub use review::{ClassReview, ReviewRow, RowOutcome, review_tables, tick_graded_work};
pub use semesters::{OTHER, Semester, default_semester, group_semesters};

use chrono::{NaiveDate, NaiveDateTime};

use crate::model::{GradeKind, TaskKind};

/// The UMS Brightspace site. Requests only ever go here.
pub const HOST: &str = "courses.maine.edu";
pub const LOGIN_URL: &str = "https://courses.maine.edu/d2l/home";

/// Sites the UMS sign-in may pass through: the university, Brightspace, Duo
/// for two-factor, and Microsoft for the campus account (iOS
/// `trustedSignInDomains`).
pub const TRUSTED_SIGN_IN_DOMAINS: [&str; 6] = [
    "maine.edu",
    "brightspace.com",
    "duosecurity.com",
    "microsoftonline.com",
    "microsoft.com",
    "live.com",
];

/// True for a trusted domain or one of its subdomains, never a lookalike
/// such as `evilmaine.edu`.
pub fn is_trusted_sign_in_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    TRUSTED_SIGN_IN_DOMAINS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// Whether the sign-in window may load `url`: HTTPS on a trusted host, or a
/// blank page. Anything else is refused and named on screen.
pub fn may_open_in_sign_in(url: &str) -> bool {
    if url == "about:blank" {
        return true;
    }
    url::Url::parse(url)
        .is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some_and(is_trusted_sign_in_host))
}

/// One Brightspace course offering the student is enrolled in.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteCourse {
    pub id: i64,
    pub name: String,
    pub code: Option<String>,
    /// The course's description, as plain text, when Brightspace gave one.
    pub description: Option<String>,
    /// Brightspace's own final grade for the course, as a percentage, when
    /// it's released. Shown, never imported (it isn't an assessment).
    pub final_percent: Option<f64>,
}

impl RemoteCourse {
    /// Marks a ClassPing class made from this course, so later imports file
    /// into it again instead of making another (iOS `sourceKey`).
    pub fn source_key(&self) -> String {
        format!("brightspace:ums:course:{}", self.id)
    }
}

/// One released, numeric grade (iOS `BrightspaceGrade`).
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteGrade {
    pub user_id: String,
    pub org_unit: i64,
    pub object_id: i64,
    pub title: String,
    pub points: f64,
    pub possible: f64,
    pub weight: Option<f64>,
    pub date: Option<NaiveDate>,
}

impl RemoteGrade {
    pub fn key(&self) -> String {
        format!("{}:{}", self.org_unit, self.object_id)
    }

    /// The same text as iOS, so the deterministic grade id (a version-3 UUID
    /// of this key) is the same on every device.
    pub fn source_key(&self) -> String {
        format!("brightspace:ums:user:{}:grade:{}", self.user_id, self.key())
    }
}

/// Where a piece of work came from in Brightspace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum WorkSource {
    Dropbox,
    Quiz,
    Event,
}

impl WorkSource {
    fn tag(self) -> &'static str {
        match self {
            Self::Dropbox => "dropbox",
            Self::Quiz => "quiz",
            Self::Event => "event",
        }
    }
}

/// An assignment folder, a quiz or a dated calendar event: something to do.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteWork {
    pub org_unit: i64,
    pub source: WorkSource,
    pub id: i64,
    pub title: String,
    /// Local wall-clock due time. `None` when Brightspace gives no date.
    pub due: Option<NaiveDateTime>,
    pub kind: TaskKind,
    /// The grade item this work is marked in, when Brightspace links them
    /// (assignment folders do). Lets an imported grade tick the right task.
    pub grade_object: Option<i64>,
}

impl RemoteWork {
    /// Stored as the task's `sourceUid`, so a second import never adds it
    /// twice. The shape is the one the UMS sync plan fixes for every
    /// platform (`brightspace:ums:user:{user}:course:{ou}:dropbox:{folder}`),
    /// so the same assignment imported on a phone later is the same task.
    pub fn source_key(&self, user_id: &str) -> String {
        format!(
            "brightspace:ums:user:{user_id}:course:{}:{}:{}",
            self.org_unit,
            self.source.tag(),
            self.id
        )
    }
}

/// The task and grade kinds a title suggests, matched on whole words so
/// "Quizlet notes" stays an assignment. Anything unclear is an assignment,
/// which is safe to assume and easy to change (iOS `BrightspaceParser.kinds`).
pub fn kinds(title: &str) -> (TaskKind, GradeKind) {
    let lower = title.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphabetic()).collect();
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    if has(&["exam", "exams", "midterm", "midterms", "final", "finals"]) {
        (TaskKind::Exam, GradeKind::Exam)
    } else if has(&["quiz", "quizzes"]) {
        (TaskKind::Quiz, GradeKind::Quiz)
    } else if has(&["project", "projects"]) {
        (TaskKind::Assignment, GradeKind::Project)
    } else {
        (TaskKind::Assignment, GradeKind::Assignment)
    }
}

/// Exams the course calendar announces ("Midterm Exam" on Oct 15), as work
/// to import. Assignment and quiz due dates are read from the assignments
/// and quizzes themselves, so events that only mirror them are left out.
pub fn exam_events(events: &[RemoteEvent]) -> Vec<RemoteWork> {
    let mut out: Vec<RemoteWork> = Vec::new();
    for e in events.iter().filter(|e| !e.associated) {
        if kinds(&e.title).0 != TaskKind::Exam {
            continue;
        }
        // A repeating calendar entry is listed once per day; keep each day once.
        let same = out.iter().any(|w| {
            w.org_unit == e.org_unit && w.title == e.title && w.due.map(|d| d.date()) == Some(e.start.date())
        });
        if same {
            continue;
        }
        out.push(RemoteWork {
            org_unit: e.org_unit,
            source: WorkSource::Event,
            id: e.id,
            title: e.title.clone(),
            // An all-day exam has a day, not a time.
            due: Some(if e.all_day {
                e.start.date().and_time(chrono::NaiveTime::MIN)
            } else {
                e.start
            }),
            kind: TaskKind::Exam,
            grade_object: None,
        });
    }
    out
}

/// Everything one semester's preview holds, before the student chooses.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SemesterData {
    pub courses: Vec<RemoteCourse>,
    pub grades: Vec<RemoteGrade>,
    pub work: Vec<RemoteWork>,
    pub events: Vec<RemoteEvent>,
    /// Grade values that couldn't be shown as numbers.
    pub skipped_grades: usize,
    /// Courses Brightspace refused, or answered in a form we couldn't read.
    pub unreadable_courses: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trusted_hosts_include_subdomains_but_not_lookalikes() {
        assert!(is_trusted_sign_in_host("courses.maine.edu"));
        assert!(is_trusted_sign_in_host("login.microsoftonline.com"));
        assert!(is_trusted_sign_in_host("api-1234.duosecurity.com"));
        assert!(is_trusted_sign_in_host("MAINE.EDU."));
        assert!(!is_trusted_sign_in_host("evilmaine.edu"));
        assert!(!is_trusted_sign_in_host("maine.edu.evil.com"));
    }

    #[test]
    fn sign_in_window_only_opens_https_on_trusted_hosts() {
        assert!(may_open_in_sign_in("https://courses.maine.edu/d2l/home"));
        assert!(may_open_in_sign_in("about:blank"));
        assert!(!may_open_in_sign_in("http://courses.maine.edu/"));
        assert!(!may_open_in_sign_in("https://example.com/"));
        assert!(!may_open_in_sign_in("javascript:alert(1)"));
    }

    #[test]
    fn exams_come_from_the_calendar_once_a_day() {
        let at = |d: &str, h: u32| {
            NaiveDate::parse_from_str(d, "%Y-%m-%d")
                .unwrap()
                .and_hms_opt(h, 0, 0)
                .unwrap()
        };
        let event =
            |id: i64, title: &str, start: NaiveDateTime, all_day: bool, associated: bool| RemoteEvent {
                org_unit: 7,
                id,
                title: title.into(),
                start,
                end: start,
                all_day,
                associated,
                location: None,
            };
        let found = exam_events(&[
            event(1, "Midterm Exam", at("2026-10-15", 10), false, false),
            event(2, "Midterm Exam", at("2026-10-15", 10), false, false),
            event(3, "Final exam", at("2026-12-14", 0), true, false),
            event(4, "Lecture", at("2026-10-16", 10), false, false),
            event(5, "Exam 2 - Due", at("2026-11-01", 23), false, true),
        ]);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].source, WorkSource::Event);
        assert_eq!(found[0].due.unwrap().time().to_string(), "10:00:00");
        assert_eq!(found[1].due.unwrap().time(), chrono::NaiveTime::MIN);
    }

    #[test]
    fn kinds_match_whole_words() {
        assert_eq!(kinds("Midterm Exam 1").0, TaskKind::Exam);
        assert_eq!(kinds("Quiz 3").1, GradeKind::Quiz);
        assert_eq!(kinds("Final Project").0, TaskKind::Exam);
        assert_eq!(kinds("Group project").1, GradeKind::Project);
        assert_eq!(kinds("Quizlet notes").0, TaskKind::Assignment);
    }
}
