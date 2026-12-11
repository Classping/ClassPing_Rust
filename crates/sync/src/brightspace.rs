//! The UMS Brightspace client: read-only requests made in the student's own
//! signed-in session (iOS `Sync/BrightspaceClient.swift`, decision D-014).
//!
//! - Requests run *inside* the sign-in web view, as same-origin `fetch`
//!   calls from the Brightspace page, and only their JSON comes back
//!   (`bridge_script`, `read_bridge_reply`). The session cookies never leave
//!   the web view, so they can't be logged, synced or sent anywhere else.
//! - Only `/d2l/api/` paths are requested, and redirects are not followed:
//!   a redirect, or a login page where JSON was expected, means the session
//!   has ended.
//! - Courses are read a few at a time. One course that is refused or
//!   unreadable is skipped and counted; a problem that would hit every
//!   course (expired session, rate limit, no network) stops the whole read.
//!
//! Blocking, like the rest of this crate: call it off the UI thread.

use std::collections::{BTreeMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use chrono::{NaiveDate, NaiveDateTime};
use classping_domain::brightspace::{
    CourseInfo, Enrollment, HOST, SemesterData, Versions, group_semesters, parse_course_info, parse_dropbox,
    parse_enrollments, parse_events, parse_grades, parse_quizzes, parse_user_id, parse_versions,
    remote_course,
};
use serde_json::Value;

pub use classping_domain::brightspace::Semester;

/// The wall-clock conversion, shareable across the reading threads.
pub type ToLocal<'a> = &'a (dyn Fn(NaiveDateTime) -> NaiveDateTime + Sync);

/// How many courses are read at once: enough to cut the wait, few enough
/// that Brightspace doesn't start answering 429 (iOS `maxConcurrentFetches`).
pub const MAX_CONCURRENT: usize = 4;
/// Course records read to name semesters: the newest enrollments only.
pub const MAX_COURSE_RECORDS: usize = 60;
const MAX_ENROLLMENT_PAGES: usize = 20;
const MAX_LIST_PAGES: usize = 10;
/// The largest reply accepted from one request.
pub const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrightspaceError {
    SessionExpired,
    AccessDenied,
    NotFound,
    RateLimited,
    Unexpected,
    Network(String),
}

impl BrightspaceError {
    /// The line the student sees. Every failure leaves the planner as it was.
    pub fn message(&self) -> String {
        match self {
            Self::SessionExpired => "Your university session has ended. Connect again to continue.",
            Self::AccessDenied => {
                "Brightspace didn't let this account read that through its API. Your planner was not changed."
            }
            Self::RateLimited => "Brightspace is receiving too many requests. Try again in a few minutes.",
            Self::NotFound | Self::Unexpected => {
                "Brightspace returned a page or data ClassPing couldn't read. Your planner was not changed."
            }
            Self::Network(_) => "Couldn't reach Brightspace. Check your connection and try again.",
        }
        .into()
    }

    /// Problems that would hit every request, so reading stops.
    fn is_fatal(&self) -> bool {
        matches!(self, Self::SessionExpired | Self::RateLimited | Self::Network(_))
    }
}

/// One GET against the Brightspace host. The app's transport asks the
/// sign-in web view; tests use a fake that answers from a table.
pub trait Transport: Sync {
    /// `path` starts with `/d2l/api/` and may carry a query.
    fn get(&self, path: &str) -> Result<Value, BrightspaceError>;
}

/// The status and content type of a response, as the client judges them.
pub fn judge(status: u16, content_type: Option<&str>) -> Result<(), BrightspaceError> {
    match status {
        200 if content_type.is_some_and(|t| t.to_ascii_lowercase().contains("json")) => Ok(()),
        // A sign-in page where data was expected.
        200 | 300..=399 | 401 => Err(BrightspaceError::SessionExpired),
        403 => Err(BrightspaceError::AccessDenied),
        404 => Err(BrightspaceError::NotFound),
        429 => Err(BrightspaceError::RateLimited),
        _ => Err(BrightspaceError::Unexpected),
    }
}

/// Whether `path` may be requested: the Brightspace API only.
pub fn is_api_path(path: &str) -> bool {
    path.starts_with("/d2l/api/") && !path.contains("..") && !path.contains("//") && !path.contains('#')
}

/// The script the web view runs for request `id`: a same-origin GET that
/// doesn't follow redirects, whose status, content type and body are posted
/// back through wry's IPC channel. `None` for a path that isn't the API.
pub fn bridge_script(id: u64, path: &str) -> Option<String> {
    if !is_api_path(path) {
        return None;
    }
    // JSON-encoding the path makes it a safe JavaScript string literal.
    let path = serde_json::to_string(path).ok()?;
    Some(format!(
        r#"(async () => {{
  const reply = (status, type, body) => window.ipc.postMessage(JSON.stringify({{ id: {id}, status, type, body }}));
  try {{
    const r = await fetch({path}, {{ credentials: "same-origin", redirect: "manual", headers: {{ Accept: "application/json" }} }});
    const type = r.headers.get("content-type") || "";
    const body = r.status === 200 && type.toLowerCase().includes("json") ? await r.text() : "";
    reply(r.type === "opaqueredirect" ? 302 : r.status, type, body);
  }} catch (e) {{
    reply(-1, "", String(e));
  }}
}})();"#
    ))
}

/// A message from the web view: which request it answers, and the result.
/// `None` for anything that isn't a well-formed reply.
pub fn read_bridge_reply(message: &str) -> Option<(u64, Result<Value, BrightspaceError>)> {
    if message.len() > MAX_RESPONSE_BYTES * 2 {
        return None;
    }
    let v: Value = serde_json::from_str(message).ok()?;
    let id = v.get("id")?.as_u64()?;
    let status = v.get("status")?.as_i64()?;
    let body = v.get("body").and_then(Value::as_str).unwrap_or_default();
    if status < 0 {
        return Some((
            id,
            Err(BrightspaceError::Network(body.chars().take(200).collect())),
        ));
    }
    let status = u16::try_from(status).ok()?;
    let result = judge(status, v.get("type").and_then(Value::as_str)).and_then(|()| {
        if body.len() > MAX_RESPONSE_BYTES {
            return Err(BrightspaceError::Unexpected);
        }
        serde_json::from_str(body).map_err(|_| BrightspaceError::Unexpected)
    });
    Some((id, result))
}

/// A checked session: the site's API versions and who is signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub versions: Versions,
    pub user_id: String,
}

/// Checks the cookies work for the API before anything is kept: a browser
/// sign-in doesn't by itself mean API access (D-014).
pub fn connect(t: &dyn Transport) -> Result<Session, BrightspaceError> {
    let versions = parse_versions(&t.get("/d2l/api/versions/")?).ok_or(BrightspaceError::Unexpected)?;
    let who = t.get(&format!("/d2l/api/lp/{}/users/whoami", versions.lp))?;
    let user_id = parse_user_id(&who)
        .filter(|id| !id.is_empty())
        .ok_or(BrightspaceError::Unexpected)?;
    Ok(Session { versions, user_id })
}

/// Every course the student is enrolled in, sorted into semesters.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Catalog {
    pub enrollments: Vec<Enrollment>,
    pub infos: BTreeMap<i64, CourseInfo>,
    pub semesters: Vec<Semester>,
}

impl Catalog {
    pub fn courses_in(&self, semester: &Semester) -> Vec<Enrollment> {
        self.enrollments
            .iter()
            .filter(|e| semester.course_ids.contains(&e.id))
            .cloned()
            .collect()
    }
}

fn query_value(text: &str) -> String {
    url::form_urlencoded::byte_serialize(text.as_bytes()).collect()
}

/// A `Next` link as a path on the Brightspace host, or `None` for any other host.
fn next_path(next: &str) -> Option<String> {
    if next.starts_with("/d2l/api/") {
        return is_api_path(next).then(|| next.to_owned());
    }
    let url = url::Url::parse(next).ok()?;
    if url.scheme() != "https" || url.host_str() != Some(HOST) || url.port().is_some() {
        return None;
    }
    let path = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    is_api_path(&path).then_some(path)
}

/// Runs `f` over `items`, `MAX_CONCURRENT` at a time, keeping their order.
/// The first fatal error stops the rest and is returned.
fn each<T: Sync, R: Send>(
    items: &[T],
    f: impl Fn(&T) -> Result<R, BrightspaceError> + Sync,
) -> Result<Vec<Result<R, BrightspaceError>>, BrightspaceError> {
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let fatal: Mutex<Option<BrightspaceError>> = Mutex::new(None);
    let results: Mutex<Vec<Option<Result<R, BrightspaceError>>>> =
        Mutex::new((0..items.len()).map(|_| None).collect());
    // Scoped threads may borrow `items` and `f`: they all end before this returns.
    std::thread::scope(|scope| {
        for _ in 0..MAX_CONCURRENT.min(items.len()) {
            scope.spawn(|| {
                loop {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let out = f(item);
                    if let Err(e) = &out
                        && e.is_fatal()
                    {
                        stop.store(true, Ordering::Relaxed);
                        fatal
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .get_or_insert(e.clone());
                    }
                    results.lock().unwrap_or_else(|p| p.into_inner())[i] = Some(out);
                }
            });
        }
    });
    if let Some(e) = fatal.into_inner().unwrap_or_else(|p| p.into_inner()) {
        return Err(e);
    }
    Ok(results
        .into_inner()
        .unwrap_or_else(|p| p.into_inner())
        .into_iter()
        .map(|r| r.unwrap_or(Err(BrightspaceError::Unexpected)))
        .collect())
}

/// Enrollments (every page) and the newest courses' own records.
pub fn catalog(t: &dyn Transport, session: &Session, to_local: ToLocal) -> Result<Catalog, BrightspaceError> {
    let lp = &session.versions.lp;
    let mut enrollments: Vec<Enrollment> = Vec::new();
    let mut bookmark: Option<String> = None;
    for page in 0..MAX_ENROLLMENT_PAGES {
        let mut path = format!("/d2l/api/lp/{lp}/enrollments/myenrollments/");
        if let Some(b) = &bookmark {
            path.push_str(&format!("?bookmark={}", query_value(b)));
        }
        let read = parse_enrollments(&t.get(&path)?, to_local).ok_or(BrightspaceError::Unexpected)?;
        for e in read.courses {
            if !enrollments.iter().any(|x| x.id == e.id) {
                enrollments.push(e);
            }
        }
        if !read.more {
            break;
        }
        // A page that doesn't move on would loop forever.
        if page + 1 == MAX_ENROLLMENT_PAGES || read.bookmark.is_none() || read.bookmark == bookmark {
            return Err(BrightspaceError::Unexpected);
        }
        bookmark = read.bookmark;
    }
    // Newest first: later terms have later ends (or none yet), then higher ids.
    enrollments.sort_by(|a, b| b.end.cmp(&a.end).then(b.id.cmp(&a.id)));
    let wanted: Vec<i64> = enrollments
        .iter()
        .take(MAX_COURSE_RECORDS)
        .map(|e| e.id)
        .collect();
    let read = each(&wanted, |id| t.get(&format!("/d2l/api/lp/{lp}/courses/{id}")))?;
    let infos: BTreeMap<i64, CourseInfo> = read
        .into_iter()
        // A record we can't read just means the semester is named another way.
        .filter_map(|r| r.ok().and_then(|v| parse_course_info(&v, to_local)))
        .map(|i| (i.id, i))
        .collect();
    let semesters = group_semesters(&enrollments, &infos);
    Ok(Catalog {
        enrollments,
        infos,
        semesters,
    })
}

/// Every page of a list route, following `Next` on this host only.
fn pages(
    t: &dyn Transport,
    first: String,
    mut read: impl FnMut(&Value) -> Option<Option<String>>,
) -> Result<(), BrightspaceError> {
    let mut path = first;
    let mut seen = HashSet::new();
    for page in 0..MAX_LIST_PAGES {
        if !seen.insert(path.clone()) {
            return Err(BrightspaceError::Unexpected);
        }
        let Some(next) = read(&t.get(&path)?) else {
            return Err(BrightspaceError::Unexpected);
        };
        let Some(next) = next else { return Ok(()) };
        path = next_path(&next).ok_or(BrightspaceError::Unexpected)?;
        if page + 1 == MAX_LIST_PAGES {
            return Err(BrightspaceError::Unexpected);
        }
    }
    Err(BrightspaceError::Unexpected)
}

/// What one course's requests came to.
#[derive(Default)]
struct CourseRead {
    info: Option<CourseInfo>,
    grades: Option<classping_domain::brightspace::ParsedGrades>,
    grades_refused: bool,
    incomplete: bool,
    work: Vec<classping_domain::brightspace::RemoteWork>,
    events: Vec<classping_domain::brightspace::RemoteEvent>,
}

/// A missing tool (404) can be an empty list. A denied or malformed read
/// leaves the other course data in place, with an incomplete-preview warning.
fn optional<T: Default>(
    r: Result<T, BrightspaceError>,
    incomplete: &mut bool,
) -> Result<T, BrightspaceError> {
    match r {
        Err(e) if e.is_fatal() => Err(e),
        // A course may simply not have this tool.
        Err(BrightspaceError::NotFound) => Ok(T::default()),
        Err(_) => {
            *incomplete = true;
            Ok(T::default())
        }
        ok => ok,
    }
}

fn read_course(
    t: &dyn Transport,
    session: &Session,
    id: i64,
    needs_info: bool,
    window: (NaiveDate, NaiveDate),
    to_local: ToLocal,
) -> Result<CourseRead, BrightspaceError> {
    let le = &session.versions.le;
    let mut out = CourseRead::default();
    // The catalog caps course-detail requests to keep semester discovery
    // quick. Read an older selected course now so its description can still
    // supply a meeting time.
    if needs_info {
        let lp = &session.versions.lp;
        match t.get(&format!("/d2l/api/lp/{lp}/courses/{id}")) {
            Ok(v) => out.info = parse_course_info(&v, to_local),
            Err(e) if e.is_fatal() => return Err(e),
            Err(_) => {}
        }
    }
    match t.get(&format!("/d2l/api/le/{le}/{id}/grades/values/myGradeValues/")) {
        Ok(v) => match parse_grades(&v, &session.user_id, id, to_local) {
            Some(g) => out.grades = Some(g),
            None => out.grades_refused = true,
        },
        Err(BrightspaceError::NotFound) => {}
        Err(e) if e.is_fatal() => return Err(e),
        Err(_) => out.grades_refused = true,
    }
    out.work = optional(
        t.get(&format!("/d2l/api/le/{le}/{id}/dropbox/folders/"))
            .and_then(|v| parse_dropbox(&v, id, to_local).ok_or(BrightspaceError::Unexpected)),
        &mut out.incomplete,
    )?;
    let mut quizzes = Vec::new();
    optional(
        pages(t, format!("/d2l/api/le/{le}/{id}/quizzes/"), |v| {
            let (list, next) = parse_quizzes(v, id, to_local)?;
            quizzes.extend(list);
            Some(next)
        }),
        &mut out.incomplete,
    )?;
    out.work.extend(quizzes);
    let stamp = |d: NaiveDate| query_value(&format!("{}T00:00:00.000Z", d.format("%Y-%m-%d")));
    let mut events = Vec::new();
    optional(
        pages(
            t,
            format!(
                "/d2l/api/le/{le}/{id}/calendar/events/myEvents/?startDateTime={}&endDateTime={}",
                stamp(window.0),
                stamp(window.1)
            ),
            |v| {
                let (list, next) = parse_events(v, to_local)?;
                events.extend(list.into_iter().filter(|e| e.org_unit == id));
                Some(next)
            },
        ),
        &mut out.incomplete,
    )?;
    out.events = events;
    Ok(out)
}

/// One semester's classes, work, calendar and grades. `window` bounds the
/// calendar read (the term, with a little either side).
pub fn load_semester(
    t: &dyn Transport,
    session: &Session,
    catalog: &Catalog,
    semester: &Semester,
    window: (NaiveDate, NaiveDate),
    to_local: ToLocal,
) -> Result<SemesterData, BrightspaceError> {
    let courses = catalog.courses_in(semester);
    let read = each(&courses, |e| {
        read_course(
            t,
            session,
            e.id,
            !catalog.infos.contains_key(&e.id),
            window,
            to_local,
        )
    })?;
    let mut data = SemesterData::default();
    let mut refused = 0;
    for (e, r) in courses.iter().zip(read) {
        let mut course = remote_course(e, catalog.infos.get(&e.id));
        match r {
            Ok(r) => {
                if course.description.is_none() {
                    course.description = r.info.and_then(|i| i.description);
                }
                if r.grades_refused || r.incomplete {
                    refused += 1;
                }
                if let Some(g) = r.grades {
                    course.final_percent = g.final_percent;
                    data.skipped_grades += g.skipped;
                    data.grades.extend(g.values);
                }
                data.work.extend(r.work);
                data.events.extend(r.events);
            }
            Err(_) => refused += 1,
        }
        data.courses.push(course);
    }
    data.unreadable_courses = refused;
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Answers from a table keyed by path (query ignored unless listed in full).
    #[derive(Default)]
    struct Fake {
        routes: BTreeMap<String, Result<Value, BrightspaceError>>,
        seen: Mutex<Vec<String>>,
    }

    impl Fake {
        fn on(mut self, path: &str, answer: Result<Value, BrightspaceError>) -> Self {
            self.routes.insert(path.into(), answer);
            self
        }
    }

    impl Transport for Fake {
        fn get(&self, path: &str) -> Result<Value, BrightspaceError> {
            self.seen.lock().unwrap().push(path.into());
            let bare = path.split('?').next().unwrap_or(path);
            self.routes
                .get(path)
                .or_else(|| self.routes.get(bare))
                .cloned()
                .unwrap_or(Err(BrightspaceError::NotFound))
        }
    }

    fn same(t: NaiveDateTime) -> NaiveDateTime {
        t
    }

    fn session() -> Session {
        Session {
            versions: Versions {
                lp: "1.46".into(),
                le: "1.75".into(),
            },
            user_id: "42".into(),
        }
    }

    fn signed_in() -> Fake {
        Fake::default()
            .on(
                "/d2l/api/versions/",
                Ok(json!([{"ProductCode": "lp", "LatestVersion": "1.46"},
                          {"ProductCode": "le", "LatestVersion": "1.75"}])),
            )
            .on("/d2l/api/lp/1.46/users/whoami", Ok(json!({"Identifier": "42"})))
    }

    fn enrollment(id: i64, name: &str) -> Value {
        json!({"OrgUnit": {"Id": id, "Name": name, "Type": {"Code": "Course Offering"}},
               "Access": {"CanAccess": true, "IsActive": true}})
    }

    #[test]
    fn statuses_are_judged_like_ios() {
        assert_eq!(judge(200, Some("application/json; charset=utf-8")), Ok(()));
        assert_eq!(
            judge(200, Some("text/html")),
            Err(BrightspaceError::SessionExpired)
        );
        assert_eq!(judge(302, None), Err(BrightspaceError::SessionExpired));
        assert_eq!(judge(401, None), Err(BrightspaceError::SessionExpired));
        assert_eq!(judge(403, None), Err(BrightspaceError::AccessDenied));
        assert_eq!(judge(404, None), Err(BrightspaceError::NotFound));
        assert_eq!(judge(429, None), Err(BrightspaceError::RateLimited));
        assert_eq!(judge(500, None), Err(BrightspaceError::Unexpected));
    }

    #[test]
    fn next_links_stay_on_the_brightspace_host() {
        assert_eq!(
            next_path("https://courses.maine.edu/d2l/api/le/1.75/7/quizzes/?bookmark=2").as_deref(),
            Some("/d2l/api/le/1.75/7/quizzes/?bookmark=2")
        );
        assert_eq!(next_path("https://evil.com/d2l/api/x"), None);
        assert_eq!(next_path("http://courses.maine.edu/d2l/api/x"), None);
        assert_eq!(next_path("https://courses.maine.edu/other/path"), None);
        assert_eq!(next_path("/d2l/api/../logout"), None);
    }

    #[test]
    fn connect_checks_versions_and_identity() {
        assert_eq!(connect(&signed_in()), Ok(session()));
        let expired = Fake::default().on("/d2l/api/versions/", Err(BrightspaceError::SessionExpired));
        assert_eq!(connect(&expired), Err(BrightspaceError::SessionExpired));
    }

    #[test]
    fn the_catalog_pages_through_enrollments_and_names_semesters() {
        let t = signed_in()
            .on(
                "/d2l/api/lp/1.46/enrollments/myenrollments/",
                Ok(json!({"PagingInfo": {"Bookmark": "1", "HasMoreItems": true},
                          "Items": [enrollment(1, "COS 125 Intro")]})),
            )
            .on(
                "/d2l/api/lp/1.46/enrollments/myenrollments/?bookmark=1",
                Ok(json!({"PagingInfo": {"Bookmark": "2", "HasMoreItems": false},
                          "Items": [enrollment(2, "BIO 100 (Spring 2026)")]})),
            )
            .on(
                "/d2l/api/lp/1.46/courses/1",
                Ok(json!({"Identifier": "1", "Semester": {"Identifier": 9, "Name": "Fall 2026"}})),
            )
            .on("/d2l/api/lp/1.46/courses/2", Err(BrightspaceError::AccessDenied));
        let c = catalog(&t, &session(), &same).unwrap();
        assert_eq!(c.enrollments.len(), 2);
        let names: Vec<&str> = c.semesters.iter().map(|s| s.name.as_str()).collect();
        assert!(
            names.contains(&"Fall 2026") && names.contains(&"Spring 2026"),
            "{names:?}"
        );
    }

    #[test]
    fn a_bookmark_that_never_moves_is_an_error_not_a_loop() {
        let page =
            json!({"PagingInfo": {"Bookmark": "1", "HasMoreItems": true}, "Items": [enrollment(1, "A")]});
        let t = signed_in()
            .on("/d2l/api/lp/1.46/enrollments/myenrollments/", Ok(page.clone()))
            .on("/d2l/api/lp/1.46/enrollments/myenrollments/?bookmark=1", Ok(page));
        assert_eq!(catalog(&t, &session(), &same), Err(BrightspaceError::Unexpected));
    }

    fn one_course_catalog(ids: &[i64]) -> (Catalog, Semester) {
        let enrollments: Vec<Enrollment> = ids
            .iter()
            .map(|id| Enrollment {
                id: *id,
                name: format!("Course {id}"),
                code: None,
                start: None,
                end: None,
                active: true,
            })
            .collect();
        let semester = Semester {
            name: "Fall 2026".into(),
            start: None,
            end: None,
            course_ids: ids.to_vec(),
        };
        (
            Catalog {
                enrollments,
                infos: BTreeMap::new(),
                semesters: vec![semester.clone()],
            },
            semester,
        )
    }

    fn window() -> (NaiveDate, NaiveDate) {
        (
            NaiveDate::from_ymd_opt(2026, 8, 25).unwrap(),
            NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(),
        )
    }

    #[test]
    fn a_semester_reads_grades_work_quizzes_and_events() {
        let t = Fake::default()
            .on(
                "/d2l/api/le/1.75/7/grades/values/myGradeValues/",
                Ok(json!([{"GradeObjectIdentifier": "1", "GradeObjectName": "Lab 1",
                           "PointsNumerator": 9, "PointsDenominator": 10,
                           "LastModified": "2026-10-01T15:00:00Z"},
                          {"GradeObjectIdentifier": "2", "GradeObjectName": "Final", "GradeObjectType": 7,
                           "PointsNumerator": 91, "PointsDenominator": 100}])),
            )
            .on(
                "/d2l/api/le/1.75/7/dropbox/folders/",
                Ok(json!([{"Id": 3, "Name": "Essay", "DueDate": "2026-12-10T23:59:00Z"}])),
            )
            .on(
                "/d2l/api/le/1.75/7/quizzes/",
                Ok(
                    json!({"Next": "https://courses.maine.edu/d2l/api/le/1.75/7/quizzes/?bookmark=p2",
                          "Objects": [{"QuizId": 4, "Name": "Quiz 1", "DueDate": "2026-10-01T16:00:00Z"}]}),
                ),
            )
            .on(
                "/d2l/api/le/1.75/7/quizzes/?bookmark=p2",
                Ok(json!({"Next": null, "Objects": [{"QuizId": 5, "Name": "Quiz 2"}]})),
            )
            .on(
                "/d2l/api/le/1.75/7/calendar/events/myEvents/",
                Ok(
                    json!({"Objects": [{"CalendarEventId": 6, "OrgUnitId": 7, "Title": "Lecture",
                    "StartDateTime": "2026-09-07T14:00:00Z", "EndDateTime": "2026-09-07T14:50:00Z"},
                    {"CalendarEventId": 8, "OrgUnitId": 99, "Title": "Not this course",
                    "StartDateTime": "2026-09-07T14:00:00Z"}]}),
                ),
            );
        let (cat, sem) = one_course_catalog(&[7]);
        let data = load_semester(&t, &session(), &cat, &sem, window(), &same).unwrap();
        assert_eq!(data.courses[0].final_percent, Some(91.0));
        assert_eq!(data.grades.len(), 1);
        assert_eq!(data.work.len(), 3, "a folder and two pages of quizzes");
        assert_eq!(data.events.len(), 1);
        assert_eq!(data.unreadable_courses, 0);
        let seen = t.seen.lock().unwrap();
        assert!(
            seen.iter()
                .any(|p| p.contains("startDateTime=2026-08-25T00%3A00%3A00.000Z"))
        );
    }

    #[test]
    fn a_bad_next_page_is_reported_without_losing_grades_or_first_page_work() {
        let t = Fake::default()
            .on(
                "/d2l/api/le/1.75/7/grades/values/myGradeValues/",
                Ok(json!([{"GradeObjectIdentifier": "1", "GradeObjectName": "Lab",
                           "PointsNumerator": 9, "PointsDenominator": 10}])),
            )
            .on(
                "/d2l/api/le/1.75/7/quizzes/",
                Ok(json!({"Next": "https://other.example/d2l/api/le/1.75/7/quizzes/",
                           "Objects": [{"QuizId": 4, "Name": "Quiz 1"}]})),
            );
        let (cat, sem) = one_course_catalog(&[7]);
        let data = load_semester(&t, &session(), &cat, &sem, window(), &same).unwrap();
        assert_eq!(data.grades.len(), 1);
        assert_eq!(data.work.len(), 1);
        assert_eq!(data.unreadable_courses, 1);
        assert!(!t.seen.lock().unwrap().iter().any(|p| p.contains("other.example")));
    }

    #[test]
    fn a_selected_course_beyond_catalog_limit_still_gets_its_meeting_description() {
        let t = Fake::default().on(
            "/d2l/api/lp/1.46/courses/7",
            Ok(json!({"Identifier": 7, "Description": {"Text": "Meets MWF 10:00-10:50 AM"}})),
        );
        let (cat, sem) = one_course_catalog(&[7]);
        let data = load_semester(&t, &session(), &cat, &sem, window(), &same).unwrap();
        assert_eq!(
            data.courses[0].description.as_deref(),
            Some("Meets MWF 10:00-10:50 AM")
        );
    }

    #[test]
    fn a_repeated_next_page_does_not_loop_or_claim_a_complete_read() {
        let t = Fake::default().on(
            "/d2l/api/le/1.75/7/quizzes/",
            Ok(json!({"Next": "/d2l/api/le/1.75/7/quizzes/",
                       "Objects": [{"QuizId": 4, "Name": "Quiz 1"}]})),
        );
        let (cat, sem) = one_course_catalog(&[7]);
        let data = load_semester(&t, &session(), &cat, &sem, window(), &same).unwrap();
        assert_eq!(data.unreadable_courses, 1);
        assert_eq!(
            t.seen
                .lock()
                .unwrap()
                .iter()
                .filter(|p| p.contains("quizzes"))
                .count(),
            1
        );
    }

    #[test]
    fn a_denied_or_malformed_quiz_list_is_visible_as_incomplete() {
        for answer in [
            Err(BrightspaceError::AccessDenied),
            Ok(json!({"Next": 42, "Objects": [{"QuizId": 4, "Name": "Quiz 1"}]})),
        ] {
            let t = Fake::default().on("/d2l/api/le/1.75/7/quizzes/", answer);
            let (cat, sem) = one_course_catalog(&[7]);
            let data = load_semester(&t, &session(), &cat, &sem, window(), &same).unwrap();
            assert_eq!(data.courses.len(), 1);
            assert_eq!(data.unreadable_courses, 1);
        }
    }

    #[test]
    fn a_refused_course_is_counted_and_the_rest_still_load() {
        let t = Fake::default()
            .on(
                "/d2l/api/le/1.75/1/grades/values/myGradeValues/",
                Err(BrightspaceError::AccessDenied),
            )
            .on(
                "/d2l/api/le/1.75/2/grades/values/myGradeValues/",
                Ok(json!([{"GradeObjectIdentifier": "1", "GradeObjectName": "Lab",
                           "PointsNumerator": 1, "PointsDenominator": 2}])),
            );
        let (cat, sem) = one_course_catalog(&[1, 2]);
        let data = load_semester(&t, &session(), &cat, &sem, window(), &same).unwrap();
        assert_eq!(data.courses.len(), 2);
        assert_eq!(data.unreadable_courses, 1);
        assert_eq!(data.grades.len(), 1);
    }

    #[test]
    fn an_expired_session_stops_the_whole_read() {
        let t = Fake::default().on(
            "/d2l/api/le/1.75/3/grades/values/myGradeValues/",
            Err(BrightspaceError::SessionExpired),
        );
        let (cat, sem) = one_course_catalog(&[1, 2, 3, 4, 5, 6]);
        assert_eq!(
            load_semester(&t, &session(), &cat, &sem, window(), &same),
            Err(BrightspaceError::SessionExpired)
        );
    }

    #[test]
    fn only_api_paths_get_a_script() {
        assert!(bridge_script(1, "/d2l/api/versions/").is_some());
        assert!(bridge_script(1, "https://evil.com/").is_none());
        assert!(bridge_script(1, "/d2l/api/../../logout").is_none());
        assert!(bridge_script(1, "//evil.com/d2l/api/").is_none());
        // The path is a JSON string literal, so a quote can't break out.
        let s = bridge_script(7, "/d2l/api/x?q=\"});alert(1);").unwrap();
        assert!(s.contains(r#"fetch("/d2l/api/x?q=\"});alert(1);""#), "{s}");
        assert!(s.contains("id: 7"));
    }

    #[test]
    fn bridge_replies_are_judged_like_responses() {
        let ok = r#"{"id": 3, "status": 200, "type": "application/json", "body": "{\"a\": 1}"}"#;
        assert_eq!(read_bridge_reply(ok), Some((3, Ok(json!({"a": 1})))));
        let login = r#"{"id": 4, "status": 200, "type": "text/html", "body": ""}"#;
        assert_eq!(
            read_bridge_reply(login),
            Some((4, Err(BrightspaceError::SessionExpired)))
        );
        let redirect = r#"{"id": 5, "status": 302, "type": "", "body": ""}"#;
        assert_eq!(
            read_bridge_reply(redirect),
            Some((5, Err(BrightspaceError::SessionExpired)))
        );
        let offline = r#"{"id": 6, "status": -1, "type": "", "body": "TypeError: Load failed"}"#;
        assert!(matches!(
            read_bridge_reply(offline),
            Some((6, Err(BrightspaceError::Network(_))))
        ));
        let garbled = r#"{"id": 8, "status": 200, "type": "application/json", "body": "{"}"#;
        assert_eq!(
            read_bridge_reply(garbled),
            Some((8, Err(BrightspaceError::Unexpected)))
        );
        assert_eq!(read_bridge_reply("not json"), None);
        assert_eq!(read_bridge_reply(r#"{"status": 200}"#), None);
    }
}
