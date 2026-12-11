//! Importing a semester from UMS Brightspace: sign in, pick the semester,
//! check its classes (and the meeting times ClassPing recognised), choose
//! its work and grades, then save it all in one transaction.
//!
//! iOS `BrightspaceImportView` (D-014), extended from grades to whole
//! semesters. The rules are in `domain::brightspace`, the requests in
//! `sync::brightspace`, the sign-in web view in `brightspace_web`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chrono::{Duration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use classping_domain::brightspace::{
    ClassReview, CoursePlan, Destination, HOST, ImportChoice, PlannerNow, RemoteCourse, RemoteEvent,
    RemoteGrade, RemoteWork, ReviewRow, RowOutcome, SemesterData, WorkSource, apply_pasted_schedule,
    course_rows, default_semester, exam_events, infer_meetings, meetings_in_text, plan_import,
    read_course_title, review_tables, suggested_destination, tick_graded_work, untimed,
};
use classping_domain::imports::{TermDateSuggestion, apply_term};
use classping_domain::model::TaskKind;
use classping_domain::paste_schedule::{Column, PasteRow, parse_row};
use classping_storage::ImportWrite;
use classping_sync::brightspace::{self as client, BrightspaceError, Catalog, Session};
use md5::{Digest, Md5};
use slint::ComponentHandle;

use crate::brightspace_web::{self as web, Bridge};
use crate::{
    AppWindow, Brightspace, BrightspaceData, BsClassRow, BsCourse, BsMeeting, BsRow, BsSemester, BsTable,
    Choice, State, active_classes, model, nav, new_id, now, now_ms, refresh, report, rows, show_place,
    when_free,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Step {
    #[default]
    Start,
    SignIn,
    Working,
    Semesters,
    Classes,
    Items,
    Done,
}

impl Step {
    fn key(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::SignIn => "signin",
            Self::Working => "working",
            Self::Semesters => "semesters",
            Self::Classes => "classes",
            Self::Items => "items",
            Self::Done => "done",
        }
    }
}

/// What a worker thread brings back.
enum Job {
    Connected(Result<(Session, Catalog), BrightspaceError>),
    Loaded(Result<SemesterData, BrightspaceError>),
}

/// Results waiting for the UI thread, tagged with the turn that asked.
type Inbox = Arc<Mutex<Vec<(u64, Job)>>>;

#[derive(Default)]
pub struct Open {
    step: Step,
    /// Bumped by every request; an answer for an older turn is dropped.
    turn: u64,
    /// A sign-in check is running, so a second page load doesn't start another.
    checking: bool,
    signin_note: String,
    working: String,
    notice: String,
    error: String,
    session: Option<Session>,
    catalog: Option<Catalog>,
    semester: usize,
    courses: Vec<CoursePlan>,
    times_notes: Vec<String>,
    paste: String,
    paste_note: String,
    /// The semester's dates, and its name, when Brightspace knows them.
    term: Option<(NaiveDate, NaiveDate, String)>,
    use_term: bool,
    work: Vec<(RemoteWork, bool)>,
    grades: Vec<(RemoteGrade, bool)>,
    result: String,
}

/// Brightspace's UTC instants on this machine's wall clock.
fn to_local(utc: NaiveDateTime) -> NaiveDateTime {
    Utc.from_utc_datetime(&utc).with_timezone(&Local).naive_local()
}

/// The deterministic grade id iOS uses: `UUID.nameUUIDFromBytes`, a
/// version-3 UUID of the source key, lowercase. The same grade imported on
/// a phone and here is one row, not two.
pub fn grade_id(source_key: &str) -> String {
    let mut b: [u8; 16] = Md5::digest(source_key.as_bytes()).into();
    b[6] = (b[6] & 0x0f) | 0x30;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

fn date_label(d: NaiveDate) -> String {
    d.format("%b %-d, %Y").to_string()
}

fn kind_label(kind: TaskKind) -> &'static str {
    match kind {
        TaskKind::Exam => "Exam",
        TaskKind::Quiz => "Quiz",
        _ => "Assignment",
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

// ── showing ─────────────────────────────────────────────────────────────

/// The class a course's items land in, as the student will see it.
fn class_label(s: &State, o: &Open, org_unit: i64) -> String {
    let Some(plan) = o.courses.iter().find(|p| p.course.id == org_unit) else {
        return String::new();
    };
    match &plan.destination {
        Destination::Existing(id) => s
            .classes
            .iter()
            .find(|c| c.id == *id)
            .map(|c| c.name.clone())
            .unwrap_or_default(),
        _ => {
            let name = plan
                .rows
                .first()
                .map(|r| r.get(Column::Name).trim().to_owned())
                .unwrap_or_default();
            if name.is_empty() {
                plan.title.title.clone()
            } else {
                name
            }
        }
    }
}

/// The work-and-grades tables, one per class, exactly as importing now
/// would treat each row (`domain::brightspace::review`).
fn tables(s: &State, o: &Open) -> Vec<ClassReview> {
    let user_id = o.session.as_ref().map(|x| x.user_id.as_str()).unwrap_or_default();
    let planner = PlannerNow {
        classes: &s.classes,
        tasks: &s.tasks,
        grades: &s.grades,
        completed_at: "",
    };
    review_tables(&o.courses, &o.work, &o.grades, &planner, user_id, &grade_id)
}

/// "Add 4 classes, 12 tasks and 9 grades": only what's new, as the tables say.
fn import_counts(s: &State, o: &Open) -> (usize, usize, usize) {
    let made = |p: &CoursePlan| {
        let key = p.course.source_key();
        s.classes.iter().any(|c| {
            c.deleted_at.is_none() && c.extra.get("sourceUid").and_then(|v| v.as_str()) == Some(key.as_str())
        })
    };
    let classes = o
        .courses
        .iter()
        .filter(|p| p.destination == Destination::New && !made(p))
        .count();
    let reviewed = tables(s, o);
    let tasks = reviewed.iter().map(|t| t.tasks_added).sum();
    let grades = reviewed.iter().map(|t| t.grades_added).sum();
    (classes, tasks, grades)
}

fn import_label(counts: (usize, usize, usize), term: bool) -> String {
    let parts: Vec<String> = [
        (counts.0, "class", "classes"),
        (counts.1, "task", "tasks"),
        (counts.2, "grade", "grades"),
    ]
    .iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| plural(*n, one, many))
    .collect();
    match parts.len() {
        0 if term => "Save semester dates".into(),
        0 => "Nothing selected".into(),
        1 => format!("Add {}", parts[0]),
        n => format!("Add {} and {}", parts[..n - 1].join(", "), parts[n - 1]),
    }
}

fn meeting_problem(row: &PasteRow) -> String {
    if !row.selected || untimed(row) {
        return String::new();
    }
    parse_row(row).err().unwrap_or_default()
}

fn course_detail(o: &Open, p: &CoursePlan) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(code) = &p.title.code {
        parts.push(code.clone());
    }
    if let Some(section) = &p.title.section {
        parts.push(format!("Section {section}"));
    }
    if let Some(pct) = p.course.final_percent {
        parts.push(format!("{pct:.1}% in Brightspace"));
    }
    let work = o.work.iter().filter(|(w, _)| w.org_unit == p.course.id).count();
    let grades = o.grades.iter().filter(|(g, _)| g.org_unit == p.course.id).count();
    if work > 0 {
        parts.push(plural(work, "item to do", "items to do"));
    }
    if grades > 0 {
        parts.push(plural(grades, "grade", "grades"));
    }
    parts.join(" · ")
}

/// "COS 125 · Section 0001", or "" when Brightspace gave neither.
fn code_label(p: &CoursePlan) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(code) = &p.title.code {
        parts.push(code.clone());
    }
    if let Some(section) = &p.title.section {
        parts.push(format!("Section {section}"));
    }
    parts.join(" · ")
}

/// Where a course goes, in the words of the classes table.
fn goes_label(s: &State, o: &Open, p: &CoursePlan) -> String {
    match &p.destination {
        Destination::New => "New class".into(),
        Destination::Skip => "Skipped".into(),
        Destination::Existing(_) => class_label(s, o, p.course.id),
    }
}

/// The ticked meeting rows of a new class, "MoWeFr 10:00AM–10:50AM".
fn times_label(p: &CoursePlan) -> String {
    match p.destination {
        Destination::Skip => return "—".into(),
        Destination::Existing(_) => return "Keeps its own times".into(),
        Destination::New => {}
    }
    let times: Vec<String> = p
        .rows
        .iter()
        .filter(|r| r.selected && !untimed(r))
        .map(|r| {
            let span = [r.get(Column::Start).trim(), r.get(Column::End).trim()]
                .iter()
                .filter(|t| !t.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join("–");
            format!("{} {span}", r.get(Column::Days).trim()).trim().to_owned()
        })
        .collect();
    if times.is_empty() {
        "No times yet".into()
    } else {
        times.join("\n")
    }
}

fn class_rows(s: &State, o: &Open) -> Vec<BsClassRow> {
    o.courses
        .iter()
        .map(|p| {
            let id = p.course.id;
            let work = o.work.iter().filter(|(w, _)| w.org_unit == id).count();
            let grades = o.grades.iter().filter(|(g, _)| g.org_unit == id).count();
            BsClassRow {
                course: p.course.name.clone().into(),
                code: code_label(p).into(),
                goes: goes_label(s, o, p).into(),
                times: times_label(p).into(),
                work: work.to_string().into(),
                grades: grades.to_string().into(),
                skip: p.destination == Destination::Skip,
            }
        })
        .collect()
}

/// "Sep 10", with the time on a second line when there is one.
fn short_due(due: Option<NaiveDateTime>) -> String {
    match due {
        None => "No date".into(),
        Some(d) if d.time() == chrono::NaiveTime::MIN => d.format("%a, %b %-d").to_string(),
        Some(d) => format!("{}\n{}", d.format("%a, %b %-d"), d.format("%-I:%M %p")),
    }
}

fn outcome_tone(outcome: RowOutcome) -> &'static str {
    match outcome {
        RowOutcome::NewTask => "add",
        RowOutcome::NewTaskWithGrade | RowOutcome::GradeForExistingTask => "grade",
        RowOutcome::AlreadyThere => "same",
        RowOutcome::LeftOut => "off",
        RowOutcome::NoDate => "warn",
    }
}

fn table_row(o: &Open, row: &ReviewRow) -> BsRow {
    let work = row.work.map(|i| &o.work[i].0);
    let grade = row.grade.map(|i| &o.grades[i].0);
    let title = work
        .map(|w| w.title.clone())
        .or_else(|| grade.map(|g| g.title.clone()))
        .unwrap_or_default();
    let kind = work
        .map(|w| w.kind)
        .unwrap_or_else(|| classping_domain::brightspace::kinds(&title).0);
    let due = match work {
        Some(w) => short_due(w.due),
        None => short_due(
            grade
                .and_then(|g| g.date)
                .map(|d| d.and_time(chrono::NaiveTime::MIN)),
        ),
    };
    BsRow {
        title: title.into(),
        kind: kind_label(kind).into(),
        due: due.into(),
        grade: grade
            .map(|g| format!("{} / {}", trim_number(g.points), trim_number(g.possible)))
            .unwrap_or_default()
            .into(),
        percent: grade
            .filter(|g| g.possible > 0.0)
            .map(|g| format!("{:.0}%", g.points / g.possible * 100.0))
            .unwrap_or_default()
            .into(),
        weight: grade
            .map(|g| trim_number(g.weight.unwrap_or(1.0)))
            .unwrap_or_default()
            .into(),
        outcome: row.outcome.label().into(),
        tone: outcome_tone(row.outcome).into(),
        on: row.on,
    }
}

/// "Adds 3 tasks and 2 grades", or that nothing in it is new.
fn table_counts(t: &ClassReview) -> String {
    let parts: Vec<String> = [
        (t.tasks_added, "task", "tasks"),
        (t.grades_added, "grade", "grades"),
    ]
    .iter()
    .filter(|(n, ..)| *n > 0)
    .map(|(n, one, many)| plural(*n, one, many))
    .collect();
    if parts.is_empty() {
        "Nothing new to add from this class".into()
    } else {
        format!("Adds {}", parts.join(" and "))
    }
}

fn work_tables(s: &State, o: &Open) -> Vec<BsTable> {
    tables(s, o)
        .iter()
        .filter_map(|t| {
            let plan = o.courses.iter().find(|p| p.course.id == t.org_unit)?;
            let mut detail = vec![plan.course.name.clone()];
            let code = code_label(plan);
            if !code.is_empty() {
                detail.push(code);
            }
            detail.push(match plan.destination {
                Destination::New => "new class".into(),
                _ => "into your existing class".into(),
            });
            Some(BsTable {
                key: t.org_unit.to_string().into(),
                title: class_label(s, o, t.org_unit).into(),
                detail: detail.join(" · ").into(),
                counts: table_counts(t).into(),
                rows: model(t.rows.iter().map(|r| table_row(o, r)).collect()),
            })
        })
        .collect()
}

/// Tick or untick one table row: its work and its grade together. An
/// undated grade can't be imported, so it never turns on.
fn set_row(o: &mut Open, row: &ReviewRow, on: bool) {
    if let Some(i) = row.work {
        o.work[i].1 = on;
    }
    if let Some(i) = row.grade {
        o.grades[i].1 = on && o.grades[i].0.date.is_some();
    }
}

pub fn show(w: &AppWindow, s: &State) {
    let Some(o) = &s.brightspace else { return };
    let old = w.global::<Brightspace>().get_data();
    let semesters = o
        .catalog
        .as_ref()
        .map(|c| {
            c.semesters
                .iter()
                .map(|sem| BsSemester {
                    name: sem.name.clone().into(),
                    detail: {
                        let courses = plural(sem.course_ids.len(), "course", "courses");
                        match (sem.start, sem.end) {
                            (Some(a), Some(b)) => {
                                format!("{courses} · {} – {}", a.format("%b %-d"), date_label(b))
                            }
                            _ => courses,
                        }
                    }
                    .into(),
                })
                .collect()
        })
        .unwrap_or_default();
    let courses = o
        .courses
        .iter()
        .enumerate()
        .map(|(i, p)| BsCourse {
            name: p
                .rows
                .first()
                .map(|r| r.get(Column::Name).to_owned())
                .unwrap_or_default()
                .into(),
            source: p.course.name.clone().into(),
            detail: course_detail(o, p).into(),
            destination: match &p.destination {
                Destination::New => "new".into(),
                Destination::Skip => "skip".into(),
                Destination::Existing(id) => id.clone().into(),
            },
            times_note: o.times_notes.get(i).cloned().unwrap_or_default().into(),
            meetings: model(
                p.rows
                    .iter()
                    .map(|r| BsMeeting {
                        days: r.get(Column::Days).into(),
                        start: r.get(Column::Start).into(),
                        end: r.get(Column::End).into(),
                        room: r.get(Column::Room).into(),
                        on: r.selected,
                        problem: meeting_problem(r).into(),
                    })
                    .collect(),
            ),
        })
        .collect();
    let tables = work_tables(s, o);
    let class_rows = class_rows(s, o);
    let counts = import_counts(s, o);
    let classes = active_classes(s)
        .into_iter()
        .map(|c| Choice {
            id: c.id.into(),
            label: c.name.into(),
        })
        .collect();
    w.global::<Brightspace>().set_data(BrightspaceData {
        step: o.step.key().into(),
        working: o.working.clone().into(),
        signin_note: o.signin_note.clone().into(),
        semesters: rows::keep(&old.semesters, semesters),
        semester: i32::try_from(o.semester).unwrap_or(0),
        courses: rows::keep(&old.courses, courses),
        classes: rows::keep(&old.classes, classes),
        paste: o.paste.clone().into(),
        paste_note: o.paste_note.clone().into(),
        term: o
            .term
            .as_ref()
            .map(|(a, b, name)| format!("Use {name}'s dates: {} to {}", a.format("%b %-d"), date_label(*b)))
            .unwrap_or_default()
            .into(),
        use_term: o.use_term,
        class_rows: rows::keep(&old.class_rows, class_rows),
        tables: rows::keep(&old.tables, tables),
        import_label: import_label(counts, o.use_term && o.term.is_some()).into(),
        can_import: counts != (0, 0, 0) || (o.use_term && o.term.is_some()),
        result: o.result.clone().into(),
        notice: o.notice.clone().into(),
        error: o.error.clone().into(),
    });
    web::set_visible(o.step == Step::SignIn);
}

/// 9.0 → "9", 8.5 → "8.5".
fn trim_number(n: f64) -> String {
    if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        format!("{n}")
    }
}

// ── the flow ────────────────────────────────────────────────────────────

pub fn open(w: &AppWindow, s: &mut State) {
    s.brightspace = Some(Open::default());
    s.sheet = nav::Sheet::Brightspace;
    show(w, s);
    show_place(w, s);
}

/// Closing the sheet drops the web view; its stored sign-in stays.
pub fn close(s: &mut State) {
    s.brightspace = None;
    web::close();
}

fn start(w: &AppWindow, s: &mut State) {
    let Some(o) = s.brightspace.as_mut() else { return };
    o.error.clear();
    o.notice.clear();
    o.checking = false;
    match web::load_login(w) {
        Ok(()) => {
            // Hidden until the first page shows whether a sign-in is needed.
            o.step = Step::Working;
            o.working = "Checking for a UMS sign-in on this device…".into();
        }
        Err(e) => {
            o.step = Step::Start;
            o.error = e;
        }
    }
}

const SIGN_IN_NOTE: &str =
    "Sign in with your University of Maine System account. Two-step verification happens here too.";

/// A page in the sign-in finished loading. Brightspace's own pages mean the
/// student may be signed in, which an API read then checks (D-014: a
/// browser sign-in doesn't by itself mean API access).
fn page_loaded(w: &AppWindow, s: &mut State, url: &str) {
    let Some(o) = s.brightspace.as_mut() else { return };
    // Loads after sign-in (the hidden page) aren't sign-in steps.
    if !matches!(o.step, Step::SignIn | Step::Working) || (o.session.is_some() && o.step != Step::SignIn) {
        return;
    }
    let parsed = url::Url::parse(url).ok();
    let on_brightspace = parsed.as_ref().is_some_and(|u| {
        u.host_str() == Some(HOST) && u.path().starts_with("/d2l/") && !u.path().starts_with("/d2l/login")
    });
    if on_brightspace {
        if !o.checking {
            connect(w, o, "Signed in. Reading your courses…");
        }
    } else {
        // Left Brightspace for the sign-in: a check still in flight is
        // stale, so its answer is dropped.
        o.turn += 1;
        o.step = Step::SignIn;
        o.checking = false;
        o.signin_note = SIGN_IN_NOTE.into();
    }
}

fn spawn(w: &AppWindow, inbox: &Inbox, turn: u64, job: impl FnOnce() -> Job + Send + 'static) {
    let (inbox, weak) = (Arc::clone(inbox), w.as_weak());
    std::thread::spawn(move || {
        let done = job();
        inbox.lock().unwrap_or_else(|p| p.into_inner()).push((turn, done));
        let _ = weak.upgrade_in_event_loop(|w| w.global::<Brightspace>().invoke_arrived());
    });
}

fn connect(w: &AppWindow, o: &mut Open, working: &str) {
    o.checking = true;
    o.turn += 1;
    o.step = Step::Working;
    o.working = working.into();
    let inbox = INBOX.with(Arc::clone);
    spawn(w, &inbox, o.turn, || {
        let t = Bridge;
        Job::Connected(client::connect(&t).and_then(|session| {
            let catalog = client::catalog(&t, &session, &to_local)?;
            Ok((session, catalog))
        }))
    });
}

thread_local! {
    // One inbox for the window's lifetime; `turn` tells answers apart.
    static INBOX: Inbox = Arc::new(Mutex::new(Vec::new()));
}

fn load(w: &AppWindow, s: &mut State) {
    let today = now().date();
    let Some(o) = s.brightspace.as_mut() else { return };
    let (Some(session), Some(catalog)) = (o.session.clone(), o.catalog.clone()) else {
        return;
    };
    let Some(semester) = catalog.semesters.get(o.semester).cloned() else {
        return;
    };
    // The term with a margin, for the calendar: classes start before the
    // official date sometimes, and finals run past it.
    let window = match (semester.start, semester.end) {
        (Some(a), Some(b)) => (a - Duration::days(7), b + Duration::days(14)),
        _ => (today - Duration::days(150), today + Duration::days(150)),
    };
    o.error.clear();
    o.notice.clear();
    o.turn += 1;
    o.step = Step::Working;
    o.working = format!("Reading {} from Brightspace…", semester.name);
    o.term = semester
        .start
        .zip(semester.end)
        .map(|(a, b)| (a, b, semester.name.clone()));
    let inbox = INBOX.with(Arc::clone);
    spawn(w, &inbox, o.turn, move || {
        Job::Loaded(client::load_semester(
            &Bridge, &session, &catalog, &semester, window, &to_local,
        ))
    });
}

fn arrived(w: &AppWindow, s: &mut State) {
    let jobs: Vec<(u64, Job)> =
        INBOX.with(|i| std::mem::take(&mut *i.lock().unwrap_or_else(|p| p.into_inner())));
    for (turn, job) in jobs {
        let today = now().date();
        let Some(o) = s.brightspace.as_mut() else { return };
        if turn != o.turn {
            continue;
        }
        o.checking = false;
        match job {
            Job::Connected(Ok((session, catalog))) => {
                o.semester = default_semester(&catalog.semesters, today).unwrap_or(0);
                if catalog.semesters.is_empty() {
                    o.error = "Brightspace lists no courses for this account.".into();
                }
                o.session = Some(session);
                o.catalog = Some(catalog);
                o.step = Step::Semesters;
            }
            Job::Connected(Err(BrightspaceError::SessionExpired)) => {
                o.step = Step::SignIn;
                o.signin_note = "Sign in with your University of Maine System account to continue.".into();
            }
            // Brightspace's home page sends a signed-out visitor on to the
            // sign-in, and that navigation cancels the check in flight. So
            // before the first connection a failed read means "not signed in
            // yet": keep the sign-in open, and the next Brightspace page
            // checks again.
            Job::Connected(Err(BrightspaceError::Network(_))) if o.catalog.is_none() => {
                o.step = Step::SignIn;
                o.signin_note =
                    format!("{SIGN_IN_NOTE} Already signed in? Give it a moment, or close and try again.");
            }
            Job::Connected(Err(e)) | Job::Loaded(Err(e)) if e != BrightspaceError::SessionExpired => {
                o.error = e.message();
                o.step = if o.catalog.is_some() {
                    Step::Semesters
                } else {
                    Step::Start
                };
                if o.step == Step::Start {
                    web::close();
                }
            }
            Job::Loaded(Ok(data)) => review(s, data, today),
            Job::Connected(Err(_)) | Job::Loaded(Err(_)) => {
                // The session ended between steps: sign in again, then pick up.
                o.session = None;
                o.error = "Your university session ended. Sign in again to continue.".into();
                start(w, s);
            }
        }
    }
}

/// The preview, as review rows with sensible ticks.
fn review(s: &mut State, data: SemesterData, today: NaiveDate) {
    let live_grade = |id: &str| s.grades.iter().any(|g| g.id == id && g.deleted_at.is_none());
    let grades: Vec<(RemoteGrade, bool)> = {
        let mut g: Vec<(RemoteGrade, bool)> = data
            .grades
            .iter()
            .map(|g| {
                // Already imported (here or on a phone): shown, not ticked.
                let fresh = !live_grade(&grade_id(&g.source_key()));
                (g.clone(), fresh && g.date.is_some())
            })
            .collect();
        g.sort_by_key(|x| std::cmp::Reverse(x.0.date));
        g
    };
    let mut work: Vec<(RemoteWork, bool)> = data
        .work
        .iter()
        .cloned()
        .chain(exam_events(&data.events))
        .map(|w| {
            // Upcoming work is ticked; past and undated work isn't.
            let on = w.due.is_some_and(|d| d.date() >= today);
            (w, on)
        })
        .collect();
    work.sort_by(|a, b| match (a.0.due, b.0.due) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.0.title.cmp(&b.0.title),
    });
    let mut plans = Vec::new();
    let mut notes = Vec::new();
    for course in &data.courses {
        let (plan, note) = plan_for(course, &data.events, s);
        plans.push(plan);
        notes.push(note);
    }
    let use_term = s.profile.term_start.is_none() || s.profile.term_end.is_some_and(|end| end < today);
    let mut notice = Vec::new();
    if data.unreadable_courses > 0 {
        notice.push(format!(
            "Brightspace couldn't share all grades or work for {}; review what's available before adding.",
            plural(data.unreadable_courses, "course", "courses")
        ));
    }
    if data.skipped_grades > 0 {
        notice.push(format!(
            "{} pass/fail, text or ungraded, so left out.",
            plural(data.skipped_grades, "grade value is", "grade values are")
        ));
    }
    let Some(o) = s.brightspace.as_mut() else { return };
    o.courses = plans;
    o.times_notes = notes;
    // A ticked grade turns its row on, so its work is ticked with it.
    tick_graded_work(&mut work, &grades);
    o.work = work;
    o.grades = grades;
    o.use_term = use_term && o.term.is_some();
    o.notice = notice.join(" ");
    o.paste_note.clear();
    o.step = Step::Classes;
}

/// One course's review: where it goes, and the times recognised for it.
fn plan_for(course: &RemoteCourse, events: &[RemoteEvent], s: &State) -> (CoursePlan, String) {
    let title = read_course_title(&course.name, course.code.as_deref());
    let own: Vec<RemoteEvent> = events
        .iter()
        .filter(|e| e.org_unit == course.id)
        .cloned()
        .collect();
    let mut meetings = infer_meetings(&own);
    let mut note = "Times recognised from the course calendar. Check them before adding.";
    if meetings.is_empty()
        && let Some(text) = &course.description
    {
        meetings = meetings_in_text(text);
        note = "Times recognised from the course description. Check them before adding.";
    }
    if meetings.is_empty() {
        note = "Brightspace doesn't say when this class meets. Add its times, paste your schedule above, or leave them blank and add them later.";
    }
    let plan = CoursePlan {
        course: course.clone(),
        destination: suggested_destination(course, &title, &s.classes),
        rows: course_rows(&title, &meetings),
        title,
    };
    (plan, note.into())
}

fn read_paste(s: &mut State) {
    let Some(o) = s.brightspace.as_mut() else { return };
    let titles: Vec<(i64, classping_domain::brightspace::CourseTitle)> =
        o.courses.iter().map(|p| (p.course.id, p.title.clone())).collect();
    let found = apply_pasted_schedule(&o.paste, &titles);
    let mut filled = 0;
    for (i, plan) in o.courses.iter_mut().enumerate() {
        let Some(meetings) = found.get(&plan.course.id).filter(|m| !m.is_empty()) else {
            continue;
        };
        let name = plan
            .rows
            .first()
            .map(|r| r.get(Column::Name).to_owned())
            .unwrap_or_default();
        let mut rows = course_rows(&plan.title, meetings);
        for r in &mut rows {
            r.set(Column::Name, &name);
        }
        plan.rows = rows;
        if let Some(n) = o.times_notes.get_mut(i) {
            *n = "Times from your pasted schedule. Check them before adding.".into();
        }
        filled += 1;
    }
    o.paste_note = if filled == 0 {
        "No class times matched. Each course's code (like COS 125) or name should appear in the text.".into()
    } else {
        format!("Filled times for {}.", plural(filled, "class", "classes"))
    };
}

/// Every ticked, timed row of every new class must read, before moving on.
fn rows_ready(o: &Open) -> bool {
    o.courses
        .iter()
        .filter(|p| p.destination == Destination::New)
        .flat_map(|p| &p.rows)
        .all(|r| meeting_problem(r).is_empty())
}

fn import(w: &AppWindow, s: &mut State) {
    let Some(o) = s.brightspace.as_ref() else { return };
    let Some(session) = &o.session else { return };
    let completed_at = chrono::DateTime::from_timestamp_millis(now_ms())
        .map(|t| t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
        .unwrap_or_default();
    // Skipped courses take their items with them; the planner does the rest.
    let choice = ImportChoice {
        user_id: &session.user_id,
        courses: &o.courses,
        work: &o.work,
        grades: &o.grades,
        default_weight: 1.0,
    };
    let planner = PlannerNow {
        classes: &s.classes,
        tasks: &s.tasks,
        grades: &s.grades,
        completed_at: &completed_at,
    };
    let planned = plan_import(&choice, &planner, &mut new_id, &grade_id);
    let profile = o.term.as_ref().filter(|_| o.use_term).map(|(a, b, _)| {
        apply_term(
            &s.profile,
            &TermDateSuggestion {
                start: a.format("%Y-%m-%d").to_string(),
                end: Some(b.format("%Y-%m-%d").to_string()),
            },
        )
    });
    let outcome = match planned {
        Err(e) => Err(e),
        Ok(out) => {
            let write = ImportWrite {
                classes: &out.classes,
                tasks: &out.tasks,
                grades: &out.grades,
                profile: profile.as_ref(),
                ..ImportWrite::default()
            };
            s.db.apply_import(&write, now_ms())
                .map(|()| out.summary)
                .map_err(|e| format!("Couldn't save on this device, so nothing was added: {e}"))
        }
    };
    let Some(o) = s.brightspace.as_mut() else { return };
    match outcome {
        Err(e) => o.error = e,
        Ok(summary) => {
            o.error.clear();
            o.result = summary.sentence();
            if profile.is_some() {
                o.result.push_str(" Semester dates saved.");
            }
            o.step = Step::Done;
            report(s.reload());
            refresh(w, s);
        }
    }
}

// ── wiring ──────────────────────────────────────────────────────────────

fn course(s: &mut State, i: i32) -> Option<&mut CoursePlan> {
    let i = usize::try_from(i).ok()?;
    s.brightspace.as_mut()?.courses.get_mut(i)
}

pub fn wire(window: &AppWindow, state: &Rc<RefCell<State>>) {
    // A callback that needs the window and the state, redrawn after.
    let act = |f: fn(&AppWindow, &mut State)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            if let Some(w) = weak.upgrade() {
                let mut s = st.borrow_mut();
                f(&w, &mut s);
                show(&w, &s);
            }
        }
    };
    let g = window.global::<Brightspace>();
    g.on_open(act(open));
    g.on_start(act(start));
    g.on_disconnect(act(|w, s| {
        let cleared = web::forget(w);
        if let Some(o) = s.brightspace.as_mut() {
            *o = Open::default();
            match cleared {
                Ok(()) => o.notice = "Your UMS sign-in was cleared from this device.".into(),
                Err(e) => o.error = e,
            }
        }
    }));
    g.on_web_area(web::set_area);
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_pick_semester(move |i| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let (Some(o), Ok(i)) = (s.brightspace.as_mut(), usize::try_from(i)) {
                o.semester = i;
            }
            show(&w, &s);
        });
    }
    g.on_load(act(load));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_destination(move |i, id| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(p) = course(&mut s, i) {
                p.destination = match id.as_str() {
                    "new" => Destination::New,
                    "skip" => Destination::Skip,
                    other => Destination::Existing(other.to_owned()),
                };
            }
            show(&w, &s);
        });
    }
    {
        let st = Rc::clone(state);
        g.on_name(move |i, text| {
            // Every row carries the name, so the class takes it whichever is first.
            if let Some(p) = course(&mut st.borrow_mut(), i) {
                for r in &mut p.rows {
                    r.set(Column::Name, &text);
                }
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_cell(move |i, j, field, text| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let column = match field.as_str() {
                "days" => Column::Days,
                "start" => Column::Start,
                "end" => Column::End,
                _ => Column::Room,
            };
            let changed = course(&mut s, i)
                .and_then(|p| p.rows.get_mut(usize::try_from(j).ok()?))
                .map(|r| {
                    let before = meeting_problem(r);
                    r.set(column, &text);
                    before != meeting_problem(r)
                });
            // Redrawing rebuilds the row and drops the caret, so only when
            // the row's verdict changes (as the paste sheet does).
            if changed == Some(true) {
                show(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_toggle_meeting(move |i, j| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(r) = course(&mut s, i).and_then(|p| p.rows.get_mut(usize::try_from(j).ok()?)) {
                r.selected = !r.selected;
            }
            show(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_add_meeting(move |i| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(p) = course(&mut s, i)
                && p.rows.len() < classping_domain::meetings::MAX_MEETINGS
            {
                let mut row = PasteRow::default();
                row.selected = true;
                let name = p
                    .rows
                    .first()
                    .map(|r| r.get(Column::Name).to_owned())
                    .unwrap_or_default();
                row.set(Column::Name, &name);
                p.rows.push(row);
            }
            show(&w, &s);
        });
    }
    {
        let st = Rc::clone(state);
        g.on_paste(move |text| {
            if let Some(o) = st.borrow_mut().brightspace.as_mut() {
                o.paste = text.into();
            }
        });
    }
    g.on_read_paste(act(|_, s| read_paste(s)));
    g.on_toggle_term(act(|_, s| {
        if let Some(o) = s.brightspace.as_mut() {
            o.use_term = !o.use_term;
        }
    }));
    g.on_next(act(|_, s| {
        let Some(o) = s.brightspace.as_mut() else { return };
        if rows_ready(o) {
            o.error.clear();
            o.step = Step::Items;
        } else {
            o.error = "A ticked meeting time can't be read yet. Fix it, clear it, or untick it.".into();
        }
    }));
    g.on_back(act(|_, s| {
        let Some(o) = s.brightspace.as_mut() else { return };
        o.error.clear();
        o.step = match o.step {
            Step::Items => Step::Classes,
            _ => Step::Semesters,
        };
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_toggle_item(move |key, i| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let reviewed = s.brightspace.as_ref().map(|o| tables(&s, o)).unwrap_or_default();
            let row = key
                .parse::<i64>()
                .ok()
                .and_then(|org_unit| reviewed.into_iter().find(|t| t.org_unit == org_unit))
                .zip(usize::try_from(i).ok())
                .and_then(|(t, i)| t.rows.get(i).cloned());
            if let (Some(o), Some(row)) = (s.brightspace.as_mut(), row) {
                set_row(o, &row, !row.on);
            }
            show(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_all_items(move |key, on| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let reviewed = s.brightspace.as_ref().map(|o| tables(&s, o)).unwrap_or_default();
            let table = key
                .parse::<i64>()
                .ok()
                .and_then(|org_unit| reviewed.into_iter().find(|t| t.org_unit == org_unit));
            if let (Some(o), Some(table)) = (s.brightspace.as_mut(), table) {
                for row in &table.rows {
                    set_row(o, row, on);
                }
            }
            show(&w, &s);
        });
    }
    g.on_import(act(import));
    g.on_another(act(|_, s| {
        if let Some(o) = s.brightspace.as_mut() {
            o.step = Step::Semesters;
            o.result.clear();
            o.notice.clear();
        }
    }));
    // Events from worker threads and the web view wait until no dialog
    // holds the state, like the handout's file read.
    let deferred = |f: fn(&AppWindow, &mut State, &str)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |text: slint::SharedString| {
            let weak = weak.clone();
            let inner = Rc::clone(&st);
            when_free(&st, move || {
                if let Some(w) = weak.upgrade() {
                    let mut s = inner.borrow_mut();
                    f(&w, &mut s, &text);
                    show(&w, &s);
                }
            });
        }
    };
    let on_arrived = deferred(|w, s, _| arrived(w, s));
    g.on_arrived(move || on_arrived(slint::SharedString::new()));
    g.on_page_loaded(deferred(page_loaded));
    g.on_blocked(deferred(|_, s, host| {
        if let Some(o) = s.brightspace.as_mut() {
            o.step = Step::SignIn;
            o.signin_note = format!(
                "ClassPing stopped a page on {host}: it isn't a UMS, Microsoft or Duo sign-in page. If your sign-in needs it, please tell us."
            );
        }
    }));
}

// ── dev-only ────────────────────────────────────────────────────────────

/// Dev-only: the sheet with the sign-in already started
/// (`CLASSPING_SHEET=brightspace-signin`), to try the web view by hand.
pub fn demo_sign_in(w: &AppWindow, s: &mut State) {
    open(w, s);
    // The web view attaches to the native window, which exists only once
    // the window is on screen: press Start a moment later, as a click would.
    let weak = w.as_weak();
    slint::Timer::single_shot(std::time::Duration::from_millis(600), move || {
        if let Some(w) = weak.upgrade() {
            w.global::<Brightspace>().invoke_start();
        }
    });
}

/// Dev-only: the review with a made-up semester, for snapshots
/// (`CLASSPING_SHEET=brightspace` or `brightspace-items`).
pub fn demo(w: &AppWindow, s: &mut State, items: bool) {
    open(w, s);
    let today = now().date();
    let at = |days: i64, h: u32, m: u32| {
        (today + Duration::days(days))
            .and_hms_opt(h, m, 0)
            .unwrap_or_default()
    };
    let course = |id: i64, name: &str, description: Option<&str>| RemoteCourse {
        id,
        name: name.into(),
        code: None,
        description: description.map(str::to_owned),
        final_percent: (id == 2).then_some(91.4),
    };
    let lecture = |id: i64, days: i64| RemoteEvent {
        org_unit: 1,
        id,
        title: "Lecture".into(),
        start: at(days, 10, 0),
        end: at(days, 10, 50),
        all_day: false,
        associated: false,
        location: Some("Neville Hall 101".into()),
    };
    let work = |org: i64, id: i64, title: &str, due: Option<NaiveDateTime>, kind: TaskKind| RemoteWork {
        org_unit: org,
        source: WorkSource::Dropbox,
        id,
        title: title.into(),
        due,
        kind,
        // Lab 5 is linked to its grade item, as Brightspace links folders.
        grade_object: (id == 4).then_some(4),
    };
    let grade = |org: i64, id: i64, title: &str, p: f64| RemoteGrade {
        user_id: "demo".into(),
        org_unit: org,
        object_id: id,
        title: title.into(),
        points: p,
        possible: 10.0,
        weight: None,
        date: Some(today - Duration::days(id)),
    };
    let data = SemesterData {
        courses: vec![
            course(
                1,
                "UMaine - COS 125-0001: Intro to Problem Solving (Fall 2026)",
                None,
            ),
            course(
                2,
                "MAT 126 Calculus II",
                Some("Lectures meet TuTh 11:00-12:15 PM in Little Hall 140."),
            ),
            course(3, "BIO 100 Basic Biology", None),
        ],
        events: vec![lecture(1, -14), lecture(2, -12), lecture(3, -7), lecture(4, -5)],
        work: vec![
            work(1, 1, "Lab 6: Loops", Some(at(3, 23, 59)), TaskKind::Assignment),
            work(2, 2, "Quiz 4", Some(at(6, 9, 0)), TaskKind::Quiz),
            work(3, 3, "Midterm Exam", Some(at(9, 0, 0)), TaskKind::Exam),
            work(1, 4, "Lab 5: Strings", Some(at(-4, 23, 59)), TaskKind::Assignment),
        ],
        grades: vec![
            grade(1, 4, "Lab 5 (graded)", 9.0),
            grade(2, 5, "Quiz 3", 8.5),
            // No work of its own: a row by itself.
            grade(3, 6, "Participation", 10.0),
        ],
        skipped_grades: 1,
        unreadable_courses: 0,
    };
    if let Some(o) = s.brightspace.as_mut() {
        o.session = Some(Session {
            versions: classping_domain::brightspace::Versions {
                lp: "1.46".into(),
                le: "1.75".into(),
            },
            user_id: "demo".into(),
        });
        o.term = Some((
            today - Duration::days(90),
            today + Duration::days(20),
            "Fall 2026".into(),
        ));
    }
    review(s, data, today);
    if items && let Some(o) = s.brightspace.as_mut() {
        o.step = Step::Items;
    }
    show(w, s);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grade_ids_match_java_name_uuid_from_bytes() {
        // UUID.nameUUIDFromBytes("hello".getBytes()) in Java and Kotlin.
        assert_eq!(grade_id("hello"), "5d41402a-bc4b-3a76-b971-9d911017c592");
    }

    #[test]
    fn import_labels_count_what_is_ticked() {
        assert_eq!(
            import_label((4, 12, 9), false),
            "Add 4 classes, 12 tasks and 9 grades"
        );
        assert_eq!(import_label((0, 1, 0), false), "Add 1 task");
        assert_eq!(import_label((0, 0, 0), true), "Save semester dates");
        assert_eq!(import_label((0, 0, 0), false), "Nothing selected");
    }

    #[test]
    fn due_cells_show_time_only_when_there_is_one() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 10).unwrap();
        assert_eq!(short_due(d.and_hms_opt(23, 59, 0)), "Thu, Dec 10\n11:59 PM");
        assert_eq!(short_due(d.and_hms_opt(0, 0, 0)), "Thu, Dec 10");
        assert_eq!(short_due(None), "No date");
    }

    fn review(tasks: usize, grades: usize) -> ClassReview {
        ClassReview {
            org_unit: 1,
            rows: vec![],
            tasks_added: tasks,
            grades_added: grades,
        }
    }

    #[test]
    fn table_counts_say_what_is_new() {
        assert_eq!(table_counts(&review(3, 2)), "Adds 3 tasks and 2 grades");
        assert_eq!(table_counts(&review(1, 0)), "Adds 1 task");
        assert_eq!(table_counts(&review(0, 0)), "Nothing new to add from this class");
    }

    #[test]
    fn a_row_ticks_its_work_and_grade_together_but_never_an_undated_grade() {
        let work = RemoteWork {
            org_unit: 1,
            source: WorkSource::Dropbox,
            id: 10,
            title: "Lab".into(),
            due: None,
            kind: TaskKind::Assignment,
            grade_object: Some(5),
        };
        let grade = |date: Option<NaiveDate>| RemoteGrade {
            user_id: "u".into(),
            org_unit: 1,
            object_id: 5,
            title: "Lab".into(),
            points: 9.0,
            possible: 10.0,
            weight: None,
            date,
        };
        let mut o = Open {
            work: vec![(work, false)],
            grades: vec![
                (grade(NaiveDate::from_ymd_opt(2026, 9, 1)), false),
                (grade(None), false),
            ],
            ..Open::default()
        };
        let row = |g| ReviewRow {
            work: Some(0),
            grade: Some(g),
            on: false,
            outcome: RowOutcome::LeftOut,
        };
        set_row(&mut o, &row(0), true);
        assert!(o.work[0].1 && o.grades[0].1);
        set_row(&mut o, &row(1), true);
        assert!(!o.grades[1].1, "an undated grade stays off");
        set_row(&mut o, &row(0), false);
        assert!(!o.work[0].1 && !o.grades[0].1);
    }

    #[test]
    fn outcomes_have_their_own_colours() {
        assert_eq!(outcome_tone(RowOutcome::NewTask), "add");
        assert_eq!(outcome_tone(RowOutcome::GradeForExistingTask), "grade");
        assert_eq!(outcome_tone(RowOutcome::NoDate), "warn");
        assert_eq!(outcome_tone(RowOutcome::LeftOut), "off");
    }
}
