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
    plan_import, suggested_destination,
};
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

/// The two D2L session cookies. Browser credentials: never part of the
/// planner, backups, logs or cloud sync.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionCookies {
    pub session: String,
    pub secure_session: String,
}

impl SessionCookies {
    pub const SESSION: &str = "d2lSessionVal";
    pub const SECURE: &str = "d2lSecureSessionVal";

    pub fn header(&self) -> String {
        format!(
            "{}={}; {}={}",
            Self::SESSION,
            self.session,
            Self::SECURE,
            self.secure_session
        )
    }

    /// Both cookies, from `(name, value, domain)` triples as a web view lists
    /// them. Only cookies scoped to the Brightspace host (or a parent of it)
    /// count; `None` until the sign-in has set both.
    pub fn pick<'a>(cookies: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>) -> Option<Self> {
        let mut session = None;
        let mut secure = None;
        for (name, value, domain) in cookies {
            let domain = domain.trim_start_matches('.').to_ascii_lowercase();
            let scoped = domain.is_empty() || HOST == domain || HOST.ends_with(&format!(".{domain}"));
            if !scoped || value.is_empty() {
                continue;
            }
            match name {
                Self::SESSION => session = Some(value.to_owned()),
                Self::SECURE => secure = Some(value.to_owned()),
                _ => {}
            }
        }
        Some(Self {
            session: session?,
            secure_session: secure?,
        })
    }

    /// The keychain form: one line, so one vault entry.
    pub fn to_secret(&self) -> String {
        format!("{}\n{}", self.session, self.secure_session)
    }

    pub fn from_secret(secret: &str) -> Option<Self> {
        let (session, secure) = secret.split_once('\n')?;
        (!session.is_empty() && !secure.is_empty()).then(|| Self {
            session: session.to_owned(),
            secure_session: secure.to_owned(),
        })
    }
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
    pub fn key(&self) -> String {
        format!("{}:{}:{}", self.source.tag(), self.org_unit, self.id)
    }

    /// Stored as the task's `sourceUid`, so a second import never adds it twice.
    pub fn source_key(&self, user_id: &str) -> String {
        format!("brightspace:ums:user:{user_id}:{}", self.key())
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
    fn cookies_need_both_values_on_the_brightspace_host() {
        let picked = SessionCookies::pick([
            ("d2lSessionVal", "a", "courses.maine.edu"),
            ("d2lSecureSessionVal", "b", ".courses.maine.edu"),
            ("other", "c", "courses.maine.edu"),
        ]);
        assert_eq!(
            picked,
            Some(SessionCookies {
                session: "a".into(),
                secure_session: "b".into()
            })
        );
        assert_eq!(picked.unwrap().header(), "d2lSessionVal=a; d2lSecureSessionVal=b");
        assert!(SessionCookies::pick([("d2lSessionVal", "a", "courses.maine.edu")]).is_none());
        // A cookie for some other site with the same name is not ours.
        assert!(
            SessionCookies::pick([
                ("d2lSessionVal", "a", "evil.com"),
                ("d2lSecureSessionVal", "b", "evil.com"),
            ])
            .is_none()
        );
    }

    #[test]
    fn cookies_round_trip_through_the_vault_form() {
        let c = SessionCookies {
            session: "s".into(),
            secure_session: "t".into(),
        };
        assert_eq!(SessionCookies::from_secret(&c.to_secret()), Some(c));
        assert_eq!(SessionCookies::from_secret("only-one"), None);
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
