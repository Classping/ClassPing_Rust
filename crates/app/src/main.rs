//! ClassPing for macOS and Windows.
//!
//! Startup is local only: open the SQLite file in the OS's app-data folder,
//! read the planner, draw Today. The window is Slint, compiled from `ui/`;
//! Notes embeds a local OS text view for visual formatting.

// Release builds on Windows shouldn't open a console window next to the app.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod auth;
mod avatar;
mod brightspace;
mod brightspace_web;
mod capture;
mod classes;
mod clock;
mod dev;
mod grades;
mod handout;
mod imports;
mod nav;
mod note_tools;
mod note_view;
mod pdf;
mod pings;
mod profile_more;
mod rows;
mod sample;
mod settings;
mod setup;
mod snapshot;
mod sound;
mod study;
mod sync_driver;
mod task_detail;
mod tasks;
mod today;
mod today_extras;
mod trash;
mod tray;
mod update;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Local, NaiveDateTime};
use classping_domain::notes::editor::{self as note_editor, Format};
use classping_domain::notes::markdown::safe_href;
use classping_domain::notes::reader::toggle_check;
use classping_domain::notes::{
    MAX_NOTES, Note, PREVIEW_CHARS, day_label, fits_budget, js_len, matches_search, note_preview, note_title,
};
use classping_domain::recovery::{EntityKind, PendingUndo, UNDO_WINDOW_MS, UndoAction};
use classping_domain::recurrence;
use classping_domain::{Accent, ClassItem, GradeItem, Profile, TaskItem, Theme as ThemeMode};
use classping_integrations::instance::{self, Claim, Message};
use classping_integrations::login::{HIDDEN_ARG, LoginItem, MemoryLoginItem, SystemLoginItem};
use classping_integrations::{
    LinkOpener, MemorySecretStore, Notifier, RecordingNotifier, SecretStore, SystemLinkOpener,
    SystemNotifier, SystemSecretStore,
};
use classping_storage::Database;
use classping_sync::{SyncStatus, Tone};
use slint::{ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode, VecModel};

slint::include_modules!();

/// Everything the window shows, owned in one place on the UI thread.
struct State {
    db: Database,
    db_path: PathBuf,
    base_db_path: PathBuf,
    /// `anonymous` or the Clerk user id that owns the open planner file.
    scope: String,
    /// C-8's device choice. Profile/progress still sync when this is true.
    planner_on_device: bool,
    sync: Arc<sync_driver::Runtime>,
    classes: Vec<ClassItem>,
    tasks: Vec<TaskItem>,
    notes: Vec<Note>,
    /// Every grade, deleted ones too (Recently Deleted lists them).
    grades: Vec<GradeItem>,
    note_query: String,
    note_filter: String,
    note_draft: Option<Note>,
    /// Tidy, New page and the bell and plus on the open note.
    note_tools: note_tools::Tools,
    note_error: String,
    /// Whether the open note shows the reader (true) or visual editor.
    note_reading: bool,
    profile: Profile,
    /// The day the week strip has selected, in days from today.
    offset: i64,
    /// Tasks put off with Up first's Later. Session only, like iOS: never
    /// saved, so a relaunch starts from the soonest again.
    later: std::collections::BTreeSet<String>,
    screen: nav::Screen,
    sheet: nav::Sheet,
    /// True while a keyboard shortcut is being handled, so the screen it
    /// leads to appears at once instead of sliding in (nav::entrance).
    nav_by_key: bool,
    /// Whether the New menu's "More" has been opened.
    menu_more: bool,
    class_editor: classes::Editor,
    task_editor: tasks::Editor,
    /// The task open in the detail sheet, if any.
    task_detail: Option<task_detail::Open>,
    /// Today's banner, grade check-in, quote editor and post-class prompt.
    extras: today_extras::Open,
    /// The one-time term question and the timetable paste, while open.
    term_setup: Option<setup::TermOpen>,
    paste: Option<setup::PasteOpen>,
    /// The handout import, while it's open, and a PDF being read for it.
    handout: Option<handout::Open>,
    handout_inbox: handout::Inbox,
    handout_turn: u64,
    /// The UMS Brightspace import, while its sheet is open.
    brightspace: Option<brightspace::Open>,
    /// The quick-add sheet, while it's open.
    capture: Option<capture::Open>,
    /// What the Undo bar can reverse, while it shows.
    undo: Option<PendingUndo>,
    /// The Tasks screen's tab, filters and grouping, remembered on this device.
    task_choices: classping_domain::task_view::ListChoices,
    /// Notes' covers or cards, remembered on this device.
    notes_layout: classping_domain::layout::NotesLayout,
    settings: settings::Form,
    /// Profile's extra cards: clearing, email, the review, the account.
    more: profile_more::More,
    restore: Option<settings::PendingRestore>,
    /// The class last picked on the Grades screen, kept while the app is open.
    grade_pick: Option<String>,
    grade_editor: grades::Editor,
    /// Every finished focus block (the task sheet's "Focused" line).
    study_sessions: Vec<classping_domain::study::StudySession>,
    /// The study timer, while its sheet is open.
    study: Option<study::Run>,
    /// The sound playing under the timer.
    sound: sound::Sound,
    /// Ticks twice a second, only while a study block is running.
    study_clock: Timer,
    /// The week planner: weeks from this one, and whether "starts soon" was
    /// dismissed (kept while the app is open, like the web's page state).
    week_offset: i64,
    week_banner_dismissed: bool,
    /// The block whose class sheet is open: (meeting key, column).
    class_detail: Option<(String, usize)>,
    /// Auth is independently locked so a network worker can finish without
    /// moving SQLite or Slint state off the UI thread.
    auth: Arc<Mutex<auth::State>>,
    secrets: Arc<dyn SecretStore>,
    /// Settings' schedule import: the open preview and any feed request.
    imports: imports::State,
    /// Where reminders go: the OS, or a recorder for snapshots.
    notifier: Arc<dyn Notifier>,
    /// "Open at login" (opt-in): the OS's login items, or a fake in scripted runs.
    login: Box<dyn LoginItem>,
    /// The About screen's update check and download.
    update: update::State,
    /// The menu-bar / tray icon. `None` when the OS has none, and then
    /// closing the window quits as it always did.
    tray: Option<tray::Tray>,
}

impl State {
    fn reload(&mut self) -> Result<(), classping_storage::StorageError> {
        self.classes = self.db.classes()?;
        self.tasks = self.db.tasks()?;
        self.notes = self.db.notes_all()?;
        self.grades = self.db.grades_all()?;
        self.study_sessions = self.db.study_sessions()?;
        self.profile = self.db.profile()?;
        Ok(())
    }
}

fn now() -> NaiveDateTime {
    Local::now().naive_local()
}

fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

/// A new row id, the same shape as the web's `crypto.randomUUID()`.
fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// `~/Library/Application Support/space.classping.ClassPing` on macOS,
/// `%APPDATA%\classping\ClassPing\data` on Windows. `CLASSPING_DB` points
/// it elsewhere, so a test run never touches the real planner.
fn database_path() -> PathBuf {
    if let Some(path) = std::env::var_os("CLASSPING_DB") {
        return PathBuf::from(path);
    }
    let dir = directories::ProjectDirs::from("space", "classping", "ClassPing")
        .map(|d| d.data_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("could not create {}: {e}", dir.display());
    }
    dir.join("classping.sqlite")
}

const PLANNER_ON_DEVICE: &str = "sync.plannerOnDevice";
/// Reminder dedupe keys already shown from this planner on this computer.
/// Per installation like the web's localStorage map, so two computers each
/// show a reminder once rather than one silencing the other.
const FIRED_REMINDERS: &str = "reminders.fired";
/// The macOS bundle id and the Windows AppUserModelID set by the installer.
const NOTICE_APP_ID: &str = "space.classping.native";
/// How often a running ClassPing looks for a new release.
const UPDATE_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// The newest version a "new update" notification was shown for.
const UPDATE_NOTIFIED: &str = "update.notified";
/// The login entry's name: the LaunchAgent label on macOS, the `Run` value
/// on Windows (where it is what Task Manager's Startup tab shows).
const LOGIN_LABEL: &str = if cfg!(target_os = "windows") {
    "ClassPing"
} else {
    NOTICE_APP_ID
};

/// Account ids never become directories; each account receives one sibling
/// database so a stale worker cannot upload another account's planner rows.
fn account_database_path(base: &std::path::Path, account: &str) -> PathBuf {
    let safe: String = account
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = base.file_stem().and_then(|s| s.to_str()).unwrap_or("classping");
    let extension = base.extension().and_then(|s| s.to_str()).unwrap_or("sqlite");
    base.with_file_name(format!("{stem}-account-{safe}.{extension}"))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Not the app at all: a helper reading one PDF for the app.
    if pdf::ran_as_reader() {
        return Ok(());
    }
    let base_db_path = database_path();
    let scripted = std::env::var_os("CLASSPING_SNAPSHOT").is_some();
    // One running copy per planner folder. A second launch hands its message
    // to the first and exits; a scratch CLASSPING_DB gets its own folder, so
    // test runs never meet the real app.
    let primary = if scripted {
        None
    } else {
        let dir = base_db_path.parent().unwrap_or(std::path::Path::new("."));
        match instance::claim(dir, &launch_message()) {
            Ok(Claim::Forwarded) => return Ok(()),
            Ok(Claim::Primary(primary)) => Some(primary),
            Err(error) => {
                // Better two copies than none: carry on without the guard.
                eprintln!("could not check for a running ClassPing: {error}");
                None
            }
        }
    };
    let login: Box<dyn LoginItem> = match std::env::current_exe() {
        Ok(exe) if !scripted && std::env::var_os("CLASSPING_NO_NOTICES").is_none() => {
            match SystemLoginItem::new(LOGIN_LABEL, &exe) {
                Ok(item) => Box::new(item),
                Err(error) => {
                    eprintln!("open at login unavailable: {error}");
                    Box::new(MemoryLoginItem::default())
                }
            }
        }
        _ => Box::new(MemoryLoginItem::default()),
    };
    // Snapshot automation must never open a real credential vault. Production
    // has no such environment value and always uses the OS-backed adapter.
    let secrets: Arc<dyn SecretStore> = if std::env::var_os("CLASSPING_MEMORY_SECRETS").is_some() {
        Arc::new(MemorySecretStore::default())
    } else {
        Arc::new(SystemSecretStore::new("space.classping.ClassPing"))
    };
    // Snapshots and scripted runs must not ring real notifications.
    let notifier: Arc<dyn Notifier> = if std::env::var_os("CLASSPING_SNAPSHOT").is_some()
        || std::env::var_os("CLASSPING_NO_NOTICES").is_some()
    {
        Arc::new(RecordingNotifier::default())
    } else {
        Arc::new(SystemNotifier::new(NOTICE_APP_ID))
    };
    let mut auth_state = auth::State::default();
    match secrets.get(auth::SECRET_KEY) {
        Ok(Some(raw)) => match classping_sync::auth::Credential::from_secret(&raw) {
            Ok(credential) => auth_state.credential = Some(credential),
            Err(error) => auth_state.error = format!("Couldn't read the saved sign-in: {error}"),
        },
        Ok(None) => {}
        Err(error) => auth_state.error = format!("Couldn't open this computer's credential vault: {error}"),
    }
    let scope = auth_state
        .credential
        .as_ref()
        .map(|credential| credential.account.user_id.clone())
        .unwrap_or_else(|| "anonymous".into());
    let db_path = if scope == "anonymous" {
        base_db_path.clone()
    } else {
        account_database_path(&base_db_path, &scope)
    };
    let base_db = Database::open(&base_db_path)?;
    let planner_on_device = base_db.device_setting(PLANNER_ON_DEVICE)?.as_deref() == Some("true");
    drop(base_db);
    let db = Database::open(&db_path)?;
    let mut state = State {
        db,
        db_path,
        base_db_path,
        scope,
        planner_on_device,
        sync: Arc::new(sync_driver::Runtime::default()),
        classes: Vec::new(),
        tasks: Vec::new(),
        notes: Vec::new(),
        grades: Vec::new(),
        note_query: String::new(),
        note_filter: "*".into(),
        note_draft: None,
        note_tools: note_tools::Tools::default(),
        note_error: String::new(),
        note_reading: false,
        profile: Profile::default(),
        offset: 0,
        later: std::collections::BTreeSet::new(),
        screen: nav::Screen::Today,
        sheet: nav::Sheet::None,
        nav_by_key: false,
        menu_more: false,
        class_editor: classes::Editor::new_class(),
        task_editor: tasks::Editor::new_task(classping_domain::TaskKind::Assignment, now().date()),
        task_detail: None,
        extras: today_extras::Open::default(),
        capture: None,
        term_setup: None,
        paste: None,
        handout: None,
        handout_inbox: handout::Inbox::default(),
        handout_turn: 0,
        brightspace: None,
        undo: None,
        task_choices: Default::default(),
        notes_layout: Default::default(),
        settings: settings::Form::default(),
        more: profile_more::More::default(),
        restore: None,
        grade_pick: None,
        grade_editor: grades::Editor::new_grade(&[], &[], None, now().date()),
        study_sessions: Vec::new(),
        study: None,
        sound: sound::Sound::new(
            if scripted || std::env::var_os("CLASSPING_NO_NOTICES").is_some() {
                Box::new(classping_integrations::sound::SilentPlayer)
            } else {
                classping_integrations::sound::system_player()
            },
        ),
        study_clock: Timer::default(),
        week_offset: 0,
        week_banner_dismissed: false,
        class_detail: None,
        auth: Arc::new(Mutex::new(auth_state)),
        secrets,
        imports: imports::State::default(),
        notifier,
        login,
        tray: None,
        update: update::State::new(cfg!(target_os = "windows")),
    };
    // Layer 3 of recovery: anything 30 days in Recently Deleted goes for good.
    report(state.db.purge_expired(now_ms()));
    state.reload()?;
    // `--sample` fills an empty planner with the sample week, for demos and
    // screenshots. It never touches a planner that already has classes.
    if std::env::args().any(|a| a == "--sample") && state.classes.is_empty() {
        state
            .db
            .import(&sample::classes(), &sample::tasks(now().date()), now_ms())?;
        state.reload()?;
    }
    load_task_choices(&mut state);
    if let Ok(theme) = std::env::var("CLASSPING_THEME") {
        // Dev-only: open in "dark" or "ocean" (or "dark-ocean") for screenshots.
        state.profile.theme = if theme.contains("dark") {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        state.profile.accent = if theme.contains("ocean") {
            Accent::Ocean
        } else {
            Accent::Pink
        };
    }
    let state = Rc::new(RefCell::new(state));

    let window = AppWindow::new()?;
    window.set_app_version(env!("CARGO_PKG_VERSION").into());
    // Less motion if the OS asked for it (read once; a change applies on the
    // next launch, as most desktop apps do).
    window
        .global::<Theme>()
        .set_reduce_motion(classping_integrations::reduce_motion());
    // Dev-only: open on another screen ("tasks", or the old 0–4) for snapshots.
    if let Some(screen) = std::env::var("CLASSPING_SCREEN")
        .ok()
        .and_then(|v| nav::Screen::parse(&v))
    {
        let mut s = state.borrow_mut();
        s.screen = screen;
        if screen == nav::Screen::Notes && std::env::var_os("CLASSPING_SNAPSHOT").is_some() {
            s.note_draft = s.notes.first().cloned();
            s.note_reading = false;
        }
        s.settings = settings::Form::open(&s.profile);
    }
    // Dev-only: open with a sheet up ("class", "task", "edit-class") for snapshots.
    if let Ok(sheet) = std::env::var("CLASSPING_SHEET") {
        let mut s = state.borrow_mut();
        match sheet.as_str() {
            "class" => run_command(&window, &mut s, nav::Command::NewClass),
            "edit-class" => {
                if let Some(c) = s.classes.first().cloned() {
                    s.class_editor = classes::Editor::edit(&c);
                    show_class_editor(&window, &s);
                    s.sheet = nav::Sheet::ClassEditor;
                }
            }
            "grade" => run_command(&window, &mut s, nav::Command::NewGrade),
            "pings" => s.sheet = nav::Sheet::Pings,
            "term" => setup::ask_term(&window, &mut s, None, false),
            "paste" => setup::demo_paste(&window, &mut s),
            // Both imports' first step, before anything is read.
            "paste-first" => setup::open_paste(&window, &mut s),
            "handout-first" => handout::open(&window, &mut s),
            // The Brightspace import with a made-up semester (no sign-in).
            "brightspace-first" => brightspace::open(&window, &mut s),
            "brightspace-signin" => brightspace::demo_sign_in(&window, &mut s),
            "brightspace" => brightspace::demo(&window, &mut s, false),
            "brightspace-items" => brightspace::demo(&window, &mut s, true),
            // Profile's signed-in cards (with CLASSPING_SECTION).
            "account-demo" if scripted => {
                profile_more::demo(&mut s);
                show_settings(&window, &s);
            }
            "handout" => handout::demo(&window, &mut s),
            // The open note's sheets (with CLASSPING_NOTE).
            "tidy" => note_tools::open_tidy(&window, &mut s),
            "study-note" => note_tools::open_study(&window, &mut s),
            "quick-reminder" => note_tools::open_quick(&window, &mut s, true),
            "quick-assignment" => note_tools::open_quick(&window, &mut s, false),
            // "capture" reads CLASSPING_TEXT, or a sentence with a question.
            "capture" => {
                capture::open(&window, &mut s, None);
                let text = std::env::var("CLASSPING_TEXT")
                    .unwrap_or_else(|_| "biology lab report next Friday at 5, remind me Thursday".into());
                capture::type_text(&window, &mut s, &text);
            }
            // "post-class" asks about the first class.
            "post-class" => {
                let id = s.classes.first().map(|c| c.id.clone());
                today_extras::open_prompt(&window, &mut s, id.as_deref());
            }
            // "task-detail" opens the first open exam (its sheet shows every
            // card), or else the first open task.
            "task-detail" => {
                let open: Vec<&TaskItem> = s.tasks.iter().filter(|t| t.is_live() && !t.done).collect();
                let pick = open
                    .iter()
                    .find(|t| t.kind == classping_domain::TaskKind::Exam)
                    .or(open.first())
                    .map(|t| t.id.clone());
                if let Some(id) = pick {
                    task_detail::open(&window, &mut s, &id);
                }
            }
            // "class-detail" opens the week grid's first block.
            "class-detail" => {
                let classes = active_classes(&s);
                let g = classping_domain::week::build(&classes, &s.profile, now(), 0);
                if let Some(b) = g.blocks.first() {
                    s.screen = nav::Screen::Week;
                    s.class_detail = Some((b.key.clone(), b.column));
                    s.sheet = nav::Sheet::ClassDetail;
                }
            }
            // "study" opens the timer on the first open task; "study-run" has
            // it seven minutes into a block, "study-zen" in focus mode.
            mode if mode.starts_with("study") => {
                if let Some(t) = s.tasks.iter().find(|t| study::can_study(t)).cloned() {
                    s.task_editor = tasks::Editor::edit(&t);
                    let mut run = study::Run::open(&t);
                    if mode != "study" {
                        run.timer.start(now_ms() - 7 * 60_000);
                        run.timer.zen = mode == "study-zen";
                    }
                    s.study = Some(run);
                    s.sheet = nav::Sheet::Study;
                    show_study(&window, &s);
                }
            }
            "task" => run_command(
                &window,
                &mut s,
                nav::Command::NewTask(classping_domain::TaskKind::Assignment),
            ),
            _ => {}
        }
    }
    // Dev-only: open the newest note to "read" or "edit" for snapshots, or
    // "none" for the Notes home.
    if let Ok(mode) = std::env::var("CLASSPING_NOTE") {
        let mut s = state.borrow_mut();
        s.note_draft = if mode == "none" {
            None
        } else {
            s.notes
                .iter()
                .filter(|n| n.deleted_at.is_none())
                .max_by_key(|n| n.updated_at)
                .cloned()
        };
        s.note_reading = mode != "edit";
    }
    if let (true, Ok(states)) = (scripted, std::env::var("CLASSPING_STATE")) {
        dev::apply(&window, &mut state.borrow_mut(), &states);
    }
    show_place(&window, &state.borrow());
    show_settings(&window, &state.borrow());
    apply_theme(&window, &state.borrow().profile);
    refresh(&window, &state.borrow());
    let avatar = Rc::new(RefCell::new(avatar::Controller::default()));
    wire_callbacks(&window, &state);

    // The same 800 ms window as the web coalesces a burst of local writes
    // into one push. This timer also notices reconnects and worker results.
    let sync_clock = Timer::default();
    let (weak, st) = (window.as_weak(), Rc::clone(&state));
    sync_clock.start(TimerMode::Repeated, Duration::from_millis(800), move || {
        let Some(w) = weak.upgrade() else { return };
        if state_busy(&st) {
            return;
        }
        sync_tick(&w, &mut st.borrow_mut());
    });

    // Reminders: the web's 30-second loop, run at once and then on a timer.
    // It lives on the event loop, not the window, so it keeps ringing while
    // the window is hidden (phase 4b keeps the app running in the tray).
    reminder_tick(&state.borrow());
    let reminder_clock = Timer::default();
    let st = Rc::clone(&state);
    reminder_clock.start(TimerMode::Repeated, Duration::from_secs(30), move || {
        // A dialog open across a tick only delays a reminder by 30 s: the
        // loop rings anything due since the last run.
        if state_busy(&st) {
            return;
        }
        reminder_tick(&st.borrow());
    });

    // Keep the countdowns and "Now" badges honest while the window is open.
    let clock = Timer::default();
    let (weak, st) = (window.as_weak(), Rc::clone(&state));
    clock.start(TimerMode::Repeated, Duration::from_secs(30), move || {
        if let Some(w) = weak.upgrade() {
            if state_busy(&st) {
                return;
            }
            let s = st.borrow();
            // Rebinding a live TextEdit moves its caret. Notes has no clock
            // labels, so leave its draft alone during the countdown tick.
            if s.screen != nav::Screen::Notes {
                refresh(&w, &s);
            }
        }
    });

    // Dev-only: open Settings with this .ics or .csv already previewed, so
    // snapshots can show the review step without a file picker.
    if let Ok(path) = std::env::var("CLASSPING_IMPORT") {
        let mut s = state.borrow_mut();
        match std::fs::read_to_string(&path) {
            Err(e) => s.imports.error = format!("Could not read that file: {e}"),
            Ok(text) if path.ends_with(".csv") => {
                preview_one_time(
                    &mut s,
                    classping_domain::imports::parse_csv_default(&text),
                    "No classes found.",
                );
            }
            Ok(text) => {
                preview_one_time(
                    &mut s,
                    classping_domain::imports::parse_ics_default(&text, now()),
                    "Nothing found.",
                );
            }
        }
        s.screen = nav::Screen::Settings;
        s.settings = settings::Form::open(&s.profile);
        show_settings(&window, &s);
        show_place(&window, &s);
    }

    // Dev-only, for snapshots: a Profile section to open ("account"), and a
    // window size ("960x680") so the narrow layouts can be checked too.
    if let Ok(section) = std::env::var("CLASSPING_SECTION") {
        window.set_profile_section(section.into());
    }
    if let Some((w, h)) = std::env::var("CLASSPING_SIZE")
        .ok()
        .and_then(|v| {
            v.split_once('x')
                .map(|(w, h)| (w.parse::<f32>(), h.parse::<f32>()))
        })
        .and_then(|(w, h)| Some((w.ok()?, h.ok()?)))
    {
        window.window().set_size(slint::LogicalSize::new(w, h));
    }

    if let Some(path) = std::env::var_os("CLASSPING_SNAPSHOT") {
        let weak = window.as_weak();
        Timer::single_shot(Duration::from_millis(1500), move || {
            if let Some(w) = weak.upgrade() {
                if let Err(e) = snapshot::save(w.window(), std::path::Path::new(&path)) {
                    eprintln!("snapshot failed: {e}");
                }
                let _ = w.hide();
            }
            let _ = slint::quit_event_loop();
        });
    }

    // macOS delivers links as Apple Events; register before the loop starts
    // so the link that launched the app isn't missed.
    {
        let weak = window.as_weak();
        classping_integrations::deep_link::listen(move |link| {
            let text = Message::Open(link).encode();
            let _ = weak.upgrade_in_event_loop(move |w| w.invoke_external(text.into()));
        });
    }
    // Windows started this copy with a link and nothing else was running:
    // handle it once the loop is up.
    if let Message::Open(link) = launch_message() {
        let weak = window.as_weak();
        let text = Message::Open(link).encode();
        Timer::single_shot(Duration::ZERO, move || {
            if let Some(w) = weak.upgrade() {
                w.invoke_external(text.into());
            }
        });
    }
    // Later launches, with or without a link, arrive here off the UI thread.
    if let Some(primary) = primary {
        let weak = window.as_weak();
        primary.serve(move |message| {
            let text = message.encode();
            let _ = weak.upgrade_in_event_loop(move |w| w.invoke_external(text.into()));
        });
    }
    // The tray needs the OS event loop running (macOS creates its status item
    // there), so it is built on the loop's first turn.
    if !scripted {
        let (weak, st) = (window.as_weak(), Rc::clone(&state));
        Timer::single_shot(Duration::ZERO, move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let on = s.login.is_enabled().unwrap_or(false);
            let post_to = w.as_weak();
            s.tray = tray::build(on, move |action| {
                let _ = post_to.upgrade_in_event_loop(move |w| w.invoke_external(action.into()));
            });
            // A login launch starts quietly in the tray, if there is one.
            let hidden = std::env::args().any(|a| a == HIDDEN_ARG) && s.tray.is_some();
            drop(s);
            if hidden {
                hide_window(&w);
            }
        });
    }
    {
        // Closing hides to the tray when there is one; otherwise it quits.
        let st = Rc::clone(&state);
        let weak = window.as_weak();
        window.window().on_close_requested(move || {
            if st.borrow().tray.is_some() {
                if let Some(w) = weak.upgrade() {
                    hide_window(&w);
                }
            } else {
                let _ = slint::quit_event_loop();
            }
            slint::CloseRequestResponse::HideWindow
        });
    }

    // The quiet launch check, once things have settled, then every few hours:
    // ClassPing lives in the tray, so it can run for days without relaunching.
    // A found update notifies once per version, so repeats never nag.
    let update_clock = Timer::default();
    if !scripted {
        let (weak, st) = (window.as_weak(), Rc::clone(&state));
        Timer::single_shot(Duration::from_secs(5), move || {
            let state = Rc::clone(&st);
            when_free(&st, move || {
                if let Some(w) = weak.upgrade() {
                    start_update_check(&w, &mut state.borrow_mut(), false);
                }
            });
        });
        let (weak, st) = (window.as_weak(), Rc::clone(&state));
        update_clock.start(TimerMode::Repeated, UPDATE_EVERY, move || {
            if let Some(w) = weak.upgrade() {
                if state_busy(&st) {
                    return;
                }
                start_update_check(&w, &mut st.borrow_mut(), false);
            }
        });
    }

    window.show()?;
    // Keep native avatar images aligned when the window or sidebar resizes.
    let avatar_clock = Timer::default();
    let (weak, st, avatar) = (window.as_weak(), Rc::clone(&state), Rc::clone(&avatar));
    avatar_clock.start(TimerMode::Repeated, Duration::from_millis(80), move || {
        let Some(w) = weak.upgrade() else { return };
        // Fires inside a native file dialog's loop too (Add photo): skip.
        if state_busy(&st) {
            return;
        }
        avatar::sync(&mut avatar.borrow_mut(), &w, &st.borrow().profile);
    });
    // Runs until Quit, not until the last window closes: a hidden window is
    // still ClassPing running, ringing reminders from the tray.
    slint::run_event_loop_until_quit()?;
    Ok(())
}

/// Debug builds may point at a test manifest and key; release builds only
/// ever trust the key compiled in by CI and the real manifest.
fn update_source() -> (String, Option<String>) {
    let url = classping_sync::update::MANIFEST_URL.to_owned();
    let key = update::PUBLIC_KEY.map(str::to_owned);
    if cfg!(debug_assertions) {
        let env = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        (
            env("CLASSPING_UPDATE_URL").unwrap_or(url),
            env("CLASSPING_UPDATE_PUBLIC_KEY").or(key),
        )
    } else {
        (url, key)
    }
}

fn show_update(w: &AppWindow, s: &State) {
    let view = s.update.view();
    w.set_update_status(view.status.into());
    w.set_update_ready(view.action.is_some());
    w.set_update_action(view.action.unwrap_or_default().into());
    w.set_update_busy(view.busy);
}

/// Hand a worker's result to the UI thread. Called from worker threads.
fn push_update(inbox: &update::Inbox, weak: &slint::Weak<AppWindow>, outcome: update::Outcome) {
    inbox.lock().unwrap_or_else(|e| e.into_inner()).push_back(outcome);
    let _ = weak.upgrade_in_event_loop(|w| w.invoke_update_arrived());
}

/// Check for a newer release off the UI thread. `asked` is a button press;
/// the launch check passes false and stays quiet when offline.
fn start_update_check(w: &AppWindow, s: &mut State, asked: bool) {
    if !s.update.begin_check(asked) {
        return;
    }
    show_update(w, s);
    let inbox = Arc::clone(&s.update.inbox);
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let dir = download_dir();
        // Checks and downloads never overlap, so any `.part` here is left
        // over from a crash or a quit mid-download.
        classping_sync::update::remove_partials(&dir);
        let (url, key) = update_source();
        let result = classping_sync::update::check(&url, key.as_deref(), env!("CARGO_PKG_VERSION"));
        if matches!(result, Ok(None)) {
            // Up to date (often: just installed): no staged installer is
            // needed any more.
            classping_sync::update::prune(&dir, None);
        }
        push_update(&inbox, &weak, update::Outcome::Checked { result, asked });
    });
}

/// Keep automatic downloads in this user's cache, away from planner data.
/// The folder is ClassPing's alone, because cleanup empties it.
fn download_dir() -> PathBuf {
    directories::ProjectDirs::from("space", "classping", "ClassPing")
        .map(|d| d.cache_dir().join("updates"))
        .unwrap_or_else(|| std::env::temp_dir().join("ClassPing-updates"))
}

fn spawn_update_download(w: &AppWindow, s: &State, release: classping_sync::update::Release) {
    let inbox = Arc::clone(&s.update.inbox);
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let size = release.download.size;
        // Only wake the UI thread when the whole percent changes.
        let mut shown = None;
        let mut progress = |done: u64| {
            let pct = update::percent(done, size);
            if shown != Some(pct) {
                shown = Some(pct);
                push_update(&inbox, &weak, update::Outcome::Progress(done));
            }
        };
        let result = classping_sync::update::download(&release, &download_dir(), &mut progress);
        push_update(&inbox, &weak, update::Outcome::Downloaded(result));
    });
}

/// Do what the updater asked for, then refresh About.
fn run_update_next(w: &AppWindow, s: &mut State, next: update::Next) {
    match next {
        update::Next::Nothing => {}
        update::Next::Download(release) => spawn_update_download(w, s, release),
        update::Next::Notify(release) => notify_update_once(s, &release),
        update::Next::Open(file) => {
            let result = SystemLinkOpener.open(&file.display().to_string());
            if s.update.opened(&file, result) {
                // The installer cannot replace a running ClassPing.exe.
                // Leave through Slint's normal event-loop path once this
                // callback returns.
                Timer::single_shot(Duration::ZERO, || {
                    let _ = slint::quit_event_loop();
                });
            }
        }
    }
    show_update(w, s);
}

fn wire_update(window: &AppWindow, state: &Rc<RefCell<State>>) {
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_check_update(move || {
            if let Some(w) = weak.upgrade() {
                start_update_check(&w, &mut st.borrow_mut(), true);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_download_update(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let exists = s.update.staged().is_some_and(std::path::Path::is_file);
            let next = s.update.install(exists);
            run_update_next(&w, &mut s, next);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_update_arrived(move || {
            let Some(w) = weak.upgrade() else { return };
            if state_busy(&st) {
                let weak = w.as_weak();
                when_free(&st, move || {
                    if let Some(w) = weak.upgrade() {
                        w.invoke_update_arrived();
                    }
                });
                return;
            }
            let mut s = st.borrow_mut();
            let outcomes: Vec<_> = s
                .update
                .inbox
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .drain(..)
                .collect();
            for outcome in outcomes {
                let next = s.update.receive(outcome, env!("CARGO_PKG_VERSION"));
                run_update_next(&w, &mut s, next);
            }
            show_update(&w, &s);
        });
    }
}

/// One OS notification per new version, so a student who never opens About
/// still hears about it, without being told again on every launch.
fn notify_update_once(s: &State, release: &classping_sync::update::Release) {
    let version = release.version.to_string();
    if s.db.device_setting(UPDATE_NOTIFIED).ok().flatten().as_deref() == Some(version.as_str()) {
        return;
    }
    if s.db.save_device_setting(UPDATE_NOTIFIED, &version).is_err() {
        return;
    }
    let notifier = Arc::clone(&s.notifier);
    let notice = classping_integrations::Notice {
        title: format!("ClassPing {version} is ready to install"),
        body: "Open About ClassPing when you're ready to install it.".into(),
    };
    std::thread::spawn(move || {
        let _ = notifier.notify(notice);
    });
}

/// What this launch asks of an already running copy: a link Windows passed
/// on the command line, or just "come forward".
fn launch_message() -> Message {
    classping_integrations::deep_link::link_from_args(std::env::args()).map_or(Message::Show, Message::Open)
}

/// Act on a `classping-native://` link. Only sign-in returns exist today:
/// the link goes through the same strict state check as a pasted one.
///
/// Takes only the auth handle: the callbacks it invokes borrow `State`
/// themselves, so the caller must not be holding it.
fn open_link(w: &AppWindow, auth: &Arc<Mutex<auth::State>>, link: &str) {
    let is_auth = link
        .strip_prefix("classping-native://auth")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['?', '/']));
    if !is_auth {
        eprintln!("ignoring a link ClassPing doesn't know");
        return;
    }
    {
        let mut auth = auth.lock().unwrap_or_else(|error| error.into_inner());
        auth.return_url = link.to_owned();
        auth.error.clear();
    }
    w.invoke_go(Screen::Settings);
    w.invoke_account_finish_sign_in();
}

fn show_window(w: &AppWindow) {
    classping_integrations::set_dock_visible(true);
    if let Err(error) = w.show() {
        eprintln!("could not show the window: {error}");
    }
}

/// True while something on this thread already holds the planner state. In
/// practice that's a native file dialog: macOS runs the dialog's own event
/// loop inside the click that opened it (which still holds the state), so
/// timers and posted work keep firing in there, and borrowing the state a
/// second time would panic.
fn state_busy<T>(state: &RefCell<T>) -> bool {
    state.try_borrow_mut().is_err()
}

/// Run `f` now if the state is free, otherwise try again every 100 ms until
/// it is. For one-off work that mustn't be dropped; repeating timers just
/// skip a busy tick instead.
fn when_free<T: 'static>(state: &Rc<RefCell<T>>, f: impl FnOnce() + 'static) {
    if state_busy(state) {
        let state = Rc::clone(state);
        Timer::single_shot(Duration::from_millis(100), move || when_free(&state, f));
    } else {
        f();
    }
}

fn hide_window(w: &AppWindow) {
    let _ = w.hide();
    classping_integrations::set_dock_visible(false);
}

/// Requests from outside the window: tray clicks and later launches.
fn wire_external(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_external(move |text| {
        let Some(w) = weak.upgrade() else { return };
        // Quit needs no state; anything else waits for an open dialog.
        if text.as_str() != tray::QUIT && state_busy(&st) {
            let weak = w.as_weak();
            when_free(&st, move || {
                if let Some(w) = weak.upgrade() {
                    w.invoke_external(text);
                }
            });
            return;
        }
        match text.as_str() {
            tray::QUIT => {
                let _ = slint::quit_event_loop();
            }
            tray::LOGIN => {
                let mut s = st.borrow_mut();
                let next = !s.login.is_enabled().unwrap_or(false);
                set_open_at_login(&mut s, next);
                show_settings(&w, &s);
            }
            other => {
                show_window(&w);
                if let Some(Message::Open(link)) = Message::decode(other)
                    && let Some(link) = classping_integrations::deep_link::accept_link(&link)
                {
                    // Cloned out so no borrow of State is held while the
                    // navigation and sign-in callbacks take their own.
                    let auth = Arc::clone(&st.borrow().auth);
                    open_link(&w, &auth, &link);
                }
            }
        }
    });
}

/// Turn "Open at login" on or off, keeping the tray's tick in step. A
/// failure is shown in Settings rather than silently leaving it unchanged.
fn set_open_at_login(s: &mut State, on: bool) {
    match s.login.set_enabled(on) {
        Ok(()) => s.settings.error.clear(),
        Err(error) => s.settings.error = format!("Couldn't change Open at login: {error}"),
    }
    let now = s.login.is_enabled().unwrap_or(false);
    if let Some(tray) = &s.tray {
        tray.set_login(now);
    }
}

fn wire_callbacks(window: &AppWindow, state: &Rc<RefCell<State>>) {
    wire_navigation(window, state);
    wire_class_editor(window, state);
    wire_task_editor(window, state);
    task_detail::wire(window, state);
    today_extras::wire(window, state);
    capture::wire(window, state);
    setup::wire(window, state);
    brightspace::wire(window, state);
    profile_more::wire(window, state);
    note_tools::wire(window, state);
    handout::wire(window, state);
    wire_recovery(window, state);
    wire_grades(window, state);
    wire_grade_editor(window, state);
    wire_scale(window, state);
    wire_task_list(window, state);
    wire_settings(window, state);
    wire_notes(window, state);
    wire_study(window, state);
    wire_week(window, state);
    wire_pings(window, state);
    wire_auth(window, state);
    wire_imports(window, state);
    wire_external(window, state);
    wire_update(window, state);
    let on = |f: fn(&AppWindow, &mut State)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            if let Some(w) = weak.upgrade() {
                f(&w, &mut st.borrow_mut());
                refresh(&w, &st.borrow());
            }
        }
    };

    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_select_day(move |offset| {
            st.borrow_mut().offset = i64::from(offset);
            if let Some(w) = weak.upgrade() {
                refresh(&w, &st.borrow());
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_step_week(move |step| {
            {
                let mut s = st.borrow_mut();
                // 0 means "back to today"; ±7 moves a week.
                s.offset = if step == 0 { 0 } else { s.offset + i64::from(step) };
            }
            if let Some(w) = weak.upgrade() {
                refresh(&w, &st.borrow());
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_tick(move |id| tick(&weak, &st, id.to_string()));
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_today_later(move |id| {
            st.borrow_mut().later.insert(id.to_string());
            if let Some(w) = weak.upgrade() {
                refresh(&w, &st.borrow());
            }
        });
    }
    window.on_add_sample(on(|w, s| {
        let today = now().date();
        if let Err(e) = s.db.import(&sample::classes(), &sample::tasks(today), now_ms()) {
            eprintln!("sample week not saved: {e}");
        }
        report(s.reload());
        s.screen = nav::Screen::Today;
        show_place(w, s);
    }));
    window.on_toggle_theme(on(|w, s| {
        s.profile.theme = match s.profile.theme {
            ThemeMode::Light => ThemeMode::Dark,
            ThemeMode::Dark => ThemeMode::Light,
        };
        report(s.db.save_profile(&s.profile, now_ms()));
        apply_theme(w, &s.profile);
    }));
}

/// Clicks, menu choices and shortcuts all become a [`nav::Command`], so the
/// three can never disagree about where a choice leads.
fn wire_navigation(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let run = {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |cmd: nav::Command| {
            if let Some(w) = weak.upgrade() {
                let mut s = st.borrow_mut();
                run_command(&w, &mut s, cmd);
            }
        }
    };
    {
        let run = run.clone();
        window.on_go(move |screen| run(nav::Command::Go(from_slint_screen(screen))));
    }
    {
        let run = run.clone();
        window.on_open_new_menu(move || run(nav::Command::OpenNewMenu));
    }
    {
        let run = run.clone();
        window.on_close_sheet(move || run(nav::Command::Close));
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        let run = run.clone();
        window.on_menu_choose(move |id| {
            if id == "more" {
                st.borrow_mut().menu_more = true;
                if let Some(w) = weak.upgrade() {
                    show_place(&w, &st.borrow());
                }
                return;
            }
            let choice = nav::new_menu(true)
                .into_iter()
                .find(|c| menu_id(c.command) == id.as_str());
            if let Some(c) = choice {
                run(c.command);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_shortcut(move |text, control, meta, alt, shift| {
            let Some(w) = weak.upgrade() else { return false };
            let key = nav::KeyPress {
                text: text.as_str(),
                control,
                meta,
                alt,
                shift,
            };
            let mut s = st.borrow_mut();
            if nav::profile_back(&key, s.sheet, s.screen) && !w.get_profile_section().is_empty() {
                w.set_profile_section("".into());
                return true;
            }
            match nav::command_for(&key, s.sheet) {
                Some(cmd) => {
                    s.nav_by_key = true;
                    run_command(&w, &mut s, cmd);
                    s.nav_by_key = false;
                    true
                }
                None => false,
            }
        });
    }
}

fn run_command(w: &AppWindow, s: &mut State, cmd: nav::Command) {
    // The sign-in web view sits over the sheet, so it goes with it.
    if cmd == nav::Command::Close && s.sheet == nav::Sheet::Brightspace {
        brightspace::close(s);
    }
    if cmd == nav::Command::Close && s.sheet == nav::Sheet::Study {
        close_study(w, s);
        return;
    }
    if cmd == nav::Command::Close && back_to_detail(w, s) {
        return;
    }
    if s.sheet == nav::Sheet::TermSetup {
        // However it closes, it counts as Not now.
        setup::decline_term(w, s);
        if cmd == nav::Command::Close {
            return;
        }
    }
    s.paste = None;
    s.handout = None;
    // Anywhere else, the detail sheet and the prompt are done with.
    s.task_detail = None;
    s.extras.prompt = None;
    s.capture = None;
    if cmd == nav::Command::Capture {
        capture::open(w, s, None);
        return;
    }
    if cmd == nav::Command::NewClass {
        s.class_editor = classes::Editor::new_class();
        show_class_editor(w, s);
    }
    if cmd == nav::Command::Go(nav::Screen::Settings) {
        // Arriving at Profile opens on the hub, as tapping a tab does on iOS.
        w.set_profile_section("".into());
        s.settings = settings::Form::open(&s.profile);
        show_settings(w, s);
    }
    if cmd == nav::Command::NewGrade {
        // From the Grades screen, the class it's showing (as the web's
        // header button passes `?classId=`); elsewhere, the newest grade's.
        let wanted = (s.screen == nav::Screen::Grades)
            .then(|| grades::selected_class(&s.classes, &s.grades, s.grade_pick.as_deref()))
            .flatten()
            .map(|c| c.id);
        s.grade_editor = grades::Editor::new_grade(&s.classes, &s.grades, wanted.as_deref(), now().date());
        show_grade_editor(w, s);
    }
    if let nav::Command::NewTask(kind) = cmd {
        s.task_editor = tasks::Editor::new_task(kind, now().date());
        show_task_editor(w, s);
    }
    let (screen, sheet) = nav::apply(s.screen, cmd);
    if sheet == nav::Sheet::NewMenu && s.sheet != nav::Sheet::NewMenu {
        // Each time the menu opens it starts short again.
        s.menu_more = false;
    }
    s.screen = screen;
    s.sheet = sheet;
    show_place(w, s);
}

/// Closing the editor that the detail sheet opened goes back to that sheet
/// (iOS pops to the task), rather than dropping the student on the list.
fn back_to_detail(w: &AppWindow, s: &mut State) -> bool {
    if s.sheet != nav::Sheet::TaskEditor {
        return false;
    }
    let Some(id) = s.task_detail.as_ref().map(|o| o.id.clone()) else {
        return false;
    };
    s.task_editor.editing.as_deref() == Some(id.as_str()) && task_detail::open(w, s, &id)
}

/// The class sheet. Typing only updates the draft (the field already shows
/// the text); taps that change the form's shape redraw it.
fn wire_class_editor(window: &AppWindow, state: &Rc<RefCell<State>>) {
    // `f` changes the editor; `redraw` says whether the sheet must be redrawn.
    let edit = |redraw: bool, f: Box<dyn Fn(&mut classes::Editor)>| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            let mut s = st.borrow_mut();
            f(&mut s.class_editor);
            if redraw && let Some(w) = weak.upgrade() {
                show_class_editor(&w, &s);
            }
        }
    };
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_edit_class(move |id| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let Some(c) = s.classes.iter().find(|c| c.id == id.as_str()).cloned() else {
                return;
            };
            s.class_editor = classes::Editor::edit(&c);
            show_class_editor(&w, &s);
            s.sheet = nav::Sheet::ClassEditor;
            show_place(&w, &s);
        });
    }
    {
        let st = Rc::clone(state);
        window.on_class_field(move |f, t| st.borrow_mut().class_editor.set_text(&f, &t));
    }
    {
        let st = Rc::clone(state);
        window.on_class_meeting_text(move |i, f, t| {
            st.borrow_mut().class_editor.set_meeting_text(i as usize, &f, &t);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_class_toggle(move |f| {
            let mut s = st.borrow_mut();
            s.class_editor.toggle(&f);
            if let Some(w) = weak.upgrade() {
                show_class_editor(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_class_meeting_day(move |i, d| {
            let mut s = st.borrow_mut();
            s.class_editor.toggle_day(i as usize, d as usize);
            if let Some(w) = weak.upgrade() {
                show_class_editor(&w, &s);
            }
        });
    }
    window.on_class_add_meeting(edit(true, Box::new(|e| e.draft.add_meeting(new_id()))));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_class_remove_meeting(move |i| {
            let mut s = st.borrow_mut();
            s.class_editor.draft.remove_meeting(i as usize);
            if let Some(w) = weak.upgrade() {
                show_class_editor(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_class_color(move |i| {
            let mut s = st.borrow_mut();
            s.class_editor.set_color(i as usize);
            if let Some(w) = weak.upgrade() {
                show_class_editor(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_class_remind(move |n| {
            let mut s = st.borrow_mut();
            s.class_editor.draft.remind_before = u16::try_from(n).unwrap_or(15);
            if let Some(w) = weak.upgrade() {
                show_class_editor(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_class_pick(move |f, id| {
            let mut s = st.borrow_mut();
            s.class_editor.pick(&f, &id);
            if let Some(w) = weak.upgrade() {
                show_class_editor(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_class_save(move |another| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            save_class(&w, &mut s, another);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_class_delete(move || {
            let Some(w) = weak.upgrade() else { return };
            let undo = {
                let mut s = st.borrow_mut();
                let Some(id) = s.class_editor.editing.clone() else {
                    return;
                };
                let at = now_ms();
                report(s.db.delete_class(&id, at));
                report(s.reload());
                s.sheet = nav::Sheet::None;
                show_place(&w, &s);
                PendingUndo {
                    action: UndoAction::Delete(EntityKind::Class),
                    label: format!("{} deleted", s.class_editor.draft.name.trim()),
                    id,
                    at,
                }
            };
            offer_undo(&w, &st, undo);
        });
    }
}

fn save_class(w: &AppWindow, s: &mut State, another: bool) {
    // Read before adding: adding is what makes the planner non-empty.
    let ask =
        s.class_editor.editing.is_none() && classping_domain::term_setup::should_ask(&s.classes, &s.profile);
    let existing = s
        .class_editor
        .editing
        .as_ref()
        .and_then(|id| s.classes.iter().find(|c| &c.id == id));
    match classping_domain::class_form::build(&s.class_editor.draft, existing, &new_id(), now().date()) {
        Err(problem) => {
            s.class_editor.error = problem;
            show_class_editor(w, s);
        }
        Ok(class) => match s.db.upsert_class(&class, now_ms()) {
            Err(e) => {
                s.class_editor.error = format!("Could not save this class: {e}");
                show_class_editor(w, s);
            }
            Ok(()) => {
                report(s.reload());
                if another {
                    s.class_editor.next();
                    show_class_editor(w, s);
                } else {
                    s.sheet = nav::Sheet::None;
                }
                show_place(w, s);
                refresh(w, s);
                if ask {
                    setup::ask_term(w, s, None, another);
                }
            }
        },
    }
}

fn show_class_editor(w: &AppWindow, s: &State) {
    let v = s.class_editor.view();
    w.set_class_editor(ClassEditorData {
        title: v.title.into(),
        editing: v.editing,
        name: v.name.into(),
        short: v.short.into(),
        short_hint: v.short_hint.into(),
        color: v.color as i32,
        unscheduled: v.unscheduled,
        async_online: v.async_online,
        meeting_url: v.meeting_url.into(),
        meetings: model(
            v.meetings
                .into_iter()
                .map(|m| MeetingRow {
                    title: m.title.into(),
                    extra: m.extra,
                    label: m.label.into(),
                    days: model(m.days.to_vec()),
                    start: m.start.into(),
                    end: m.end.into(),
                    room: m.room.into(),
                })
                .collect(),
        ),
        can_add_meeting: v.can_add_meeting,
        remind: i32::from(v.remind),
        remind_choices: model(v.remind_choices.into_iter().map(i32::from).collect()),
        archived: v.archived,
        alarm: v.alarm,
        instructor: v.instructor.into(),
        credits: v.credits.into(),
        notes: v.notes.into(),
        formats: choices(v.formats),
        modality: v.modality.into(),
        checkins: choices(v.checkins),
        checkin: v.checkin.into(),
        checkin_time: v.checkin_time.into(),
        added: v.added.into(),
        error: v.error.into(),
    });
}

/// The task sheet, wired the same way as the class sheet.
fn wire_task_editor(window: &AppWindow, state: &Rc<RefCell<State>>) {
    // Run `f` on the editor, then redraw the sheet when `redraw` is set.
    let with = |redraw: bool| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |f: &dyn Fn(&mut tasks::Editor)| {
            let mut s = st.borrow_mut();
            f(&mut s.task_editor);
            if redraw && let Some(w) = weak.upgrade() {
                show_task_editor(&w, &s);
            }
        }
    };
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_edit_task(move |id| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let Some(t) = s.tasks.iter().find(|t| t.id == id.as_str()).cloned() else {
                return;
            };
            s.task_editor = tasks::Editor::edit(&t);
            show_task_editor(&w, &s);
            s.sheet = nav::Sheet::TaskEditor;
            show_place(&w, &s);
        });
    }
    {
        let quiet = with(false);
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_task_field(move |f, t| {
            quiet(&|e| e.set_text(&f, &t));
            // The Repeat row appears and goes as a due date is typed.
            if f == "due"
                && let Some(w) = weak.upgrade()
            {
                let s = st.borrow();
                w.set_task_can_repeat(s.task_editor.view(&s.classes, now().date()).show_repeat);
            }
            if matches!(f.as_str(), "due" | "due-time")
                && let Some(w) = weak.upgrade()
            {
                show_due_words(&w, &st.borrow());
            }
        });
    }
    {
        let redraw = with(true);
        window.on_task_pick(move |f, id| redraw(&|e| e.pick(&f, &id)));
    }
    {
        let redraw = with(true);
        window.on_task_preset(move |i| redraw(&|e| e.draft.choose_preset(i as usize, now().date())));
    }
    {
        let redraw = with(true);
        window.on_task_add_subtask(move |t| {
            redraw(&|e| {
                e.draft.add_subtask(new_id(), &t);
            })
        });
    }
    {
        let redraw = with(true);
        window.on_task_toggle_subtask(move |i| redraw(&|e| e.draft.toggle_subtask(i as usize)));
    }
    {
        let redraw = with(true);
        window.on_task_remove_subtask(move |i| redraw(&|e| e.draft.remove_subtask(i as usize)));
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_task_save(move || {
            let Some(w) = weak.upgrade() else { return };
            save_task(&w, &mut st.borrow_mut());
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_task_delete(move || {
            let Some(w) = weak.upgrade() else { return };
            let undo = {
                let mut s = st.borrow_mut();
                let Some(id) = s.task_editor.editing.clone() else {
                    return;
                };
                let at = now_ms();
                report(s.db.delete_task(&id, at));
                report(s.reload());
                s.task_detail = None;
                s.sheet = nav::Sheet::None;
                show_place(&w, &s);
                PendingUndo {
                    action: UndoAction::Delete(EntityKind::Task),
                    label: format!("{} deleted", s.task_editor.draft.title.trim()),
                    id,
                    at,
                }
            };
            offer_undo(&w, &st, undo);
        });
    }
}

fn save_task(w: &AppWindow, s: &mut State) {
    let today = now().date();
    let existing = s
        .task_editor
        .editing
        .as_ref()
        .and_then(|id| s.tasks.iter().find(|t| &t.id == id));
    match classping_domain::task_form::build(&s.task_editor.draft, existing, &new_id(), today) {
        Err(problem) => {
            s.task_editor.error = problem;
            show_task_editor(w, s);
        }
        Ok(mut task) => {
            if existing.is_none() {
                // Personal planning counts the days available from here.
                classping_domain::device_fields::stamp_created(&mut task, now_ms());
            }
            match s.db.upsert_task(&task, now_ms()) {
                Err(e) => {
                    s.task_editor.error = format!("Could not save this task: {e}");
                    show_task_editor(w, s);
                }
                Ok(()) => {
                    report(s.reload());
                    if !back_to_detail(w, s) {
                        s.sheet = nav::Sheet::None;
                        show_place(w, s);
                    }
                    refresh(w, s);
                }
            }
        }
    }
}

fn choices(items: Vec<tasks::Choice>) -> ModelRc<Choice> {
    model(
        items
            .into_iter()
            .map(|(id, label)| Choice {
                id: id.into(),
                label: label.into(),
            })
            .collect(),
    )
}

fn show_task_editor(w: &AppWindow, s: &State) {
    let v = s.task_editor.view(&s.classes, now().date());
    let saved = s
        .task_editor
        .editing
        .as_ref()
        .and_then(|id| s.tasks.iter().find(|t| &t.id == id));
    w.set_task_editor(TaskEditorData {
        heading: v.heading.into(),
        editing: v.editing,
        kind: v.kind.into(),
        kinds: choices(v.kinds),
        title: v.title.into(),
        title_label: v.title_label.into(),
        title_hint: v.title_hint.into(),
        class_id: v.class_id.into(),
        classes: choices(v.classes),
        presets: model(v.presets.into_iter().map(SharedString::from).collect()),
        preset: v.preset.map_or(-1, |i| i as i32),
        due: v.due.into(),
        due_time: v.due_time.into(),
        show_estimate: v.show_estimate,
        estimates: choices(v.estimates),
        estimate: v.estimate.into(),
        notes: v.notes.into(),
        subtasks: model(
            v.subtasks
                .into_iter()
                .map(|(title, done)| SubtaskRow {
                    title: title.into(),
                    done,
                })
                .collect(),
        ),
        subtask_count: v.subtask_count.into(),
        repeats: choices(v.repeats),
        repeat: v.repeat.into(),
        repeat_until: v.repeat_until.into(),
        error: v.error.into(),
        focused: saved
            .map_or_else(String::new, |t| study::focused_line(&s.study_sessions, &t.id))
            .into(),
        can_study: saved.is_some_and(study::can_study),
    });
    w.set_task_can_repeat(v.show_repeat);
    show_due_words(w, s);
}

/// The task form's deadline in words, kept in step as it's typed.
fn show_due_words(w: &AppWindow, s: &State) {
    let d = &s.task_editor.draft;
    let words = classping_domain::task_form::due_words(&d.due, &d.due_time, now());
    w.set_task_due_words(words.into());
}

fn class_card(c: classes::Card) -> ClassCard {
    ClassCard {
        id: c.id.into(),
        name: c.name.into(),
        initials: c.initials.into(),
        color: c.color as i32,
        summary: c.summary.into(),
        archived: c.archived,
    }
}

fn show_notes(w: &AppWindow, s: &State) {
    let (active_classes, _) = classes::cards(&s.classes);
    let live = |id: &str| {
        s.classes
            .iter()
            .find(|c| c.id == id)
            .is_some_and(|c| classping_domain::home::is_live(c, &s.profile, now()))
    };
    w.set_notes_page(notes_page(s));
    w.set_notes_widgets(s.notes_layout == classping_domain::layout::NotesLayout::Widgets);
    w.set_note_inbox_count(
        s.notes
            .iter()
            .filter(|n| n.deleted_at.is_none() && n.class_id.is_empty())
            .count() as i32,
    );
    w.set_notes_today(today::long_today_text(now().date()).into());
    w.set_note_classes(rows::keep(
        &w.get_note_classes(),
        active_classes
            .into_iter()
            .map(|c| NoteClassRow {
                live: live(&c.id),
                summary: c.summary.clone().into(),
                count: i32::try_from(
                    s.notes
                        .iter()
                        .filter(|n| n.deleted_at.is_none() && n.class_id == c.id)
                        .count(),
                )
                .unwrap_or(i32::MAX),
                id: c.id.into(),
                name: c.name.into(),
                initials: c.initials.into(),
                color: i32::try_from(c.color).unwrap_or(0),
            })
            .collect(),
    ));
    let list = s
        .notes
        .iter()
        .filter(|n| {
            n.deleted_at.is_none()
                && (s.note_filter == "*" || n.class_id == s.note_filter)
                && matches_search(n, &s.note_query)
        })
        .map(|n| {
            let class = s
                .classes
                .iter()
                .find(|c| c.id == n.class_id)
                .map(|c| c.name.as_str())
                .unwrap_or("Inbox");
            NoteRow {
                id: n.id.clone().into(),
                title: note_title(n).into(),
                detail: format!("{} · {}", class, day_label(&n.date, now().date())).into(),
                preview: note_preview(&n.body, PREVIEW_CHARS).into(),
                day: day_label(&n.date, now().date()).into(),
            }
        })
        .collect();
    w.set_note_rows(rows::keep(&w.get_note_rows(), list));
    w.set_notes_home(notes_home(s));
    w.set_note_status(note_status(s, false));
    note_tools::show(w, s);
    w.set_note_query(s.note_query.clone().into());
    w.set_note_filter(s.note_filter.clone().into());
    if let Some(n) = &s.note_draft {
        let class_name = s
            .classes
            .iter()
            .find(|c| c.id == n.class_id)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "Inbox".into());
        w.set_note_editor(NoteEditorData {
            id: n.id.clone().into(),
            title: n.title.clone().into(),
            date: n.date.clone().into(),
            body: n.body.clone().into(),
            class_id: n.class_id.clone().into(),
            class_name: class_name.into(),
            error: s.note_error.clone().into(),
            reading: s.note_reading,
            heading: n.title.trim().into(),
            day: day_label(&n.date, now().date()).into(),
            blocks: model(if s.note_reading {
                note_view::blocks(&n.body, &note_view::inks(w))
            } else {
                Vec::new()
            }),
        });
    } else {
        w.set_note_editor(NoteEditorData {
            id: "".into(),
            title: "".into(),
            date: "".into(),
            body: "".into(),
            class_id: "".into(),
            class_name: "".into(),
            error: "".into(),
            reading: false,
            heading: "".into(),
            day: "".into(),
            blocks: model(Vec::new()),
        });
    }
}

/// The editor footer for the open draft: full, in a table, unsaved or saved.
fn note_status(s: &State, cursor_in_table: bool) -> NoteStatus {
    let Some(draft) = &s.note_draft else {
        return NoteStatus::default();
    };
    let budget = note_editor::budget(&draft.body);
    let dirty = s.notes.iter().find(|n| n.id == draft.id) != Some(draft);
    // It saves itself, except with a date it can't keep.
    let bad_date = classping_domain::deadline::parse_date(&draft.date).is_none();
    NoteStatus {
        text: if bad_date {
            "Not saved yet: the date needs to be YYYY-MM-DD"
        } else {
            note_editor::status_label(budget, cursor_in_table, dirty)
        }
        .into(),
        count: note_editor::budget_label(budget).into(),
        tone: if budget.full { "danger" } else { "warn" }.into(),
    }
}

/// A domain edit as the Slint struct; `None` is "nothing changed".
fn note_edit(edit: Option<note_editor::Edit>) -> NoteEdit {
    match edit {
        Some(e) => NoteEdit {
            ok: true,
            text: e.text.into(),
            anchor: i32::try_from(e.anchor).unwrap_or(i32::MAX),
            cursor: i32::try_from(e.cursor).unwrap_or(i32::MAX),
        },
        None => NoteEdit::default(),
    }
}

/// Validate and store the open note, as the Save button does. Errors land in
/// `note_error`, which the editor and the reader both show.
fn save_note_draft(s: &mut State) {
    let Some(mut note) = s.note_draft.clone() else {
        return;
    };
    s.note_error = if classping_domain::deadline::parse_date(&note.date).is_none() {
        "Enter a real date as YYYY-MM-DD.".into()
    } else if note.title.chars().count() > 200 {
        "Keep the title under 200 characters.".into()
    } else if !fits_budget(&s.notes, &note.id, js_len(&note.body)) {
        "A note can hold up to 20,000 characters.".into()
    } else if s.notes.len() >= MAX_NOTES && !s.notes.iter().any(|n| n.id == note.id) {
        "This planner has reached 400 notes.".into()
    } else {
        String::new()
    };
    if s.note_error.is_empty() {
        note.updated_at = now_ms();
        match s.db.save_note(&note) {
            Ok(()) => {
                s.note_draft = Some(note);
                report(s.reload());
            }
            Err(e) => s.note_error = format!("Could not save this note: {e}"),
        }
    }
}

fn wire_notes(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_close(move || {
        let mut s = st.borrow_mut();
        let blank_new = s.note_draft.as_ref().is_some_and(|draft| {
            draft.title.trim().is_empty()
                && draft.body.trim().is_empty()
                && !s.notes.iter().any(|n| n.id == draft.id)
        });
        if !blank_new {
            save_note_draft(&mut s);
        }
        if s.note_error.is_empty() {
            s.note_draft = None;
            s.note_filter = "*".into();
        }
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_search(move |query| {
        let mut s = st.borrow_mut();
        s.note_query = query.to_string();
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_filter_change(move |id| {
        let mut s = st.borrow_mut();
        s.note_filter = id.to_string();
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_notes_layout(move |widgets| {
            use classping_domain::layout::NotesLayout;
            let mut s = st.borrow_mut();
            s.notes_layout = if widgets {
                NotesLayout::Widgets
            } else {
                NotesLayout::Covers
            };
            report(s.db.save_device_setting(NOTES_LAYOUT, s.notes_layout.as_str()));
            if let Some(w) = weak.upgrade() {
                show_notes(&w, &s);
            }
        });
    }
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_create(move || {
        let mut s = st.borrow_mut();
        note_tools::flush(&mut s);
        s.note_error.clear();
        // A new note opens ready for typing.
        s.note_reading = false;
        s.note_draft = Some(Note {
            id: new_id(),
            class_id: if s.note_filter == "*" {
                String::new()
            } else {
                s.note_filter.clone()
            },
            task_id: None,
            date: now().date().to_string(),
            title: String::new(),
            body: String::new(),
            updated_at: now_ms(),
            deleted_at: None,
        });
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    // Up next's button: show that class, then reopen today's note while the
    // class is on (no blank twin), or start a new one in it.
    window.on_note_start(move |class_id, live| {
        let Some(w) = weak.upgrade() else { return };
        let existing = live
            .then(|| {
                let s = st.borrow();
                classping_domain::home::todays_note(&s.notes, &class_id, now().date()).map(|n| n.id.clone())
            })
            .flatten();
        // The borrow is released above: these callbacks borrow the state too.
        w.invoke_note_filter_change(class_id);
        match existing {
            Some(id) => w.invoke_note_select(id.into()),
            None => w.invoke_note_create(),
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_select(move |id| {
        let mut s = st.borrow_mut();
        // The last words typed go with the note they were typed in.
        note_tools::flush(&mut s);
        s.note_draft = s
            .notes
            .iter()
            .find(|n| n.id == id.as_str() && n.deleted_at.is_none())
            .cloned();
        s.note_error.clear();
        // The desktop document opens ready for writing, like the reference.
        s.note_reading = false;
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_field(move |field, value| {
        if let Some(note) = st.borrow_mut().note_draft.as_mut() {
            match field.as_str() {
                "title" => note.title = value.to_string(),
                "date" => note.date = value.to_string(),
                "body" => note.body = value.to_string(),
                _ => {}
            }
        }
        if let Some(w) = weak.upgrade() {
            w.set_note_status(note_status(&st.borrow(), false));
            note_tools::typed(&w, &st);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_class(move |id| {
        let mut s = st.borrow_mut();
        if let Some(note) = s.note_draft.as_mut() {
            note.class_id = id.to_string();
        }
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_save(move || {
        let mut s = st.borrow_mut();
        save_note_draft(&mut s);
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_mode(move |reading| {
        let mut s = st.borrow_mut();
        s.note_reading = reading;
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_toggle_check(move |line| {
        let mut s = st.borrow_mut();
        let toggled = usize::try_from(line)
            .ok()
            .and_then(|line| s.note_draft.as_ref().and_then(|n| toggle_check(&n.body, line)));
        // A tick saves at once, like the web editor's click on the box.
        if let (Some(body), Some(note)) = (toggled, s.note_draft.as_mut()) {
            note.body = body;
            save_note_draft(&mut s);
        }
        if let Some(w) = weak.upgrade() {
            show_notes(&w, &s);
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_format(move |action, text, anchor, cursor| {
        let offset = |v: i32| usize::try_from(v).unwrap_or(0);
        let edit =
            Format::parse(&action).map(|f| note_editor::apply(&text, offset(anchor), offset(cursor), f));
        let mut s = st.borrow_mut();
        if let (Some(e), Some(note)) = (&edit, s.note_draft.as_mut()) {
            note.body = e.text.clone();
        }
        if let Some(w) = weak.upgrade() {
            w.set_note_status(note_status(&s, note_editor::in_table(&text, offset(cursor))));
        }
        note_edit(edit)
    });
    window.on_note_table_tab(|text, cursor, backwards| {
        note_edit(note_editor::table_tab(
            &text,
            usize::try_from(cursor).unwrap_or(0),
            backwards,
        ))
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_caret(move |text, cursor| {
        let in_table = note_editor::in_table(&text, usize::try_from(cursor).unwrap_or(0));
        if let Some(w) = weak.upgrade() {
            w.set_note_status(note_status(&st.borrow(), in_table));
        }
    });
    window.on_note_open_link(|url| {
        // Re-checked here, so only http(s) and mailto ever reach the OS.
        if let Some(href) = safe_href(&url)
            && let Err(e) = SystemLinkOpener.open(&href)
        {
            eprintln!("ClassPing could not open {href}: {e}");
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_export_word(move || {
        let draft = st.borrow().note_draft.clone();
        let Some(note) = draft else { return };
        let result = export_note_word(&note);
        if let Err(error) = result {
            let mut s = st.borrow_mut();
            s.note_error = format!("Could not export this note: {error}");
            if let Some(w) = weak.upgrade() {
                show_notes(&w, &s);
            }
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_print(move || {
        let draft = st.borrow().note_draft.clone();
        let Some(note) = draft else { return };
        let result = print_note(&note);
        if let Err(error) = result {
            let mut s = st.borrow_mut();
            s.note_error = format!("Could not open the print dialog: {error}");
            if let Some(w) = weak.upgrade() {
                show_notes(&w, &s);
            }
        }
    });
    let (weak, st) = (window.as_weak(), Rc::clone(state));
    window.on_note_delete(move || {
        let undo = {
            let mut s = st.borrow_mut();
            let Some(note) = s.note_draft.clone() else { return };
            let saved = s.notes.iter().any(|n| n.id == note.id);
            if !saved {
                s.note_draft = None;
                None
            } else {
                let at = now_ms();
                match s.db.delete_note(&note.id, at) {
                    Ok(()) => {
                        report(s.reload());
                        s.note_draft = None;
                        let label = format!("{} deleted", note_title(&note));
                        Some(PendingUndo {
                            action: UndoAction::Delete(EntityKind::Note),
                            id: note.id,
                            label,
                            at,
                        })
                    }
                    Err(e) => {
                        s.note_error = format!("Could not delete this note: {e}");
                        None
                    }
                }
            }
        };
        if let Some(w) = weak.upgrade() {
            if let Some(undo) = undo {
                offer_undo(&w, &st, undo);
            } else {
                refresh(&w, &st.borrow());
            }
        }
    });
}

fn export_note_word(note: &Note) -> Result<(), String> {
    let name = note_title(note)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let Some(path) = rfd::FileDialog::new()
        .set_title("Export note as Microsoft Word")
        .set_file_name(format!("{name}.docx"))
        .add_filter("Microsoft Word document", &["docx"])
        .save_file()
    else {
        return Ok(());
    };
    let bytes = classping_domain::notes::document::word_bytes(note).map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}

fn print_note(note: &Note) -> Result<(), String> {
    let path = std::env::temp_dir().join(format!("classping-note-{}.html", uuid::Uuid::new_v4()));
    std::fs::write(&path, classping_domain::notes::document::print_html(note))
        .and_then(|()| open_print_page(&path))
        .map_err(|e| e.to_string())
}

fn open_print_page(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let status = std::process::Command::new("open").arg(path).status()?;
    #[cfg(target_os = "windows")]
    let status = std::process::Command::new("cmd")
        .args(["/C", "start", ""])
        .arg(path)
        .status()?;
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let status = std::process::Command::new("xdg-open").arg(path).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other("the browser could not open the print page"))
    }
}

/// The ids the Slint menu sends back; one place, so they can't drift.
fn menu_id(cmd: nav::Command) -> &'static str {
    use classping_domain::TaskKind;
    match cmd {
        nav::Command::NewTask(TaskKind::Assignment) => "task:assignment",
        nav::Command::NewTask(TaskKind::Exam) => "task:exam",
        nav::Command::NewTask(TaskKind::Quiz) => "task:quiz",
        nav::Command::NewTask(TaskKind::Reminder) => "task:reminder",
        nav::Command::NewClass => "class",
        nav::Command::NewGrade => "grade",
        nav::Command::Capture => "capture",
        _ => "",
    }
}

/// Copy where the window is (screen, sheet, menu) into Slint.
fn show_place(w: &AppWindow, s: &State) {
    // How the screen comes in is set first: the new screen reads it as it
    // is made, which happens when `screen` changes.
    let from = from_slint_screen(w.get_screen());
    w.set_entrance(match nav::entrance(from, s.screen, s.nav_by_key) {
        nav::Entrance::Instant => Entrance::Instant,
        nav::Entrance::FromBelow => Entrance::FromBelow,
        nav::Entrance::FromAbove => Entrance::FromAbove,
    });
    w.set_screen(to_slint_screen(s.screen));
    w.set_sheet(match s.sheet {
        nav::Sheet::None => Sheet::None,
        nav::Sheet::NewMenu => Sheet::NewMenu,
        nav::Sheet::ClassEditor => Sheet::ClassEditor,
        nav::Sheet::TaskEditor => Sheet::TaskEditor,
        nav::Sheet::GradeEditor => Sheet::GradeEditor,
        nav::Sheet::Restore => Sheet::Restore,
        nav::Sheet::Study => Sheet::Study,
        nav::Sheet::ClassDetail => Sheet::ClassDetail,
        nav::Sheet::Pings => Sheet::Pings,
        nav::Sheet::TaskDetail => Sheet::TaskDetail,
        nav::Sheet::PostClass => Sheet::PostClass,
        nav::Sheet::Capture => Sheet::Capture,
        nav::Sheet::TermSetup => Sheet::TermSetup,
        nav::Sheet::Paste => Sheet::Paste,
        nav::Sheet::Tidy => Sheet::Tidy,
        nav::Sheet::QuickTask => Sheet::QuickTask,
        nav::Sheet::Handout => Sheet::Handout,
        nav::Sheet::StudyNote => Sheet::StudyNote,
        nav::Sheet::Brightspace => Sheet::Brightspace,
    });
    let mut entries: Vec<MenuEntry> = nav::new_menu(s.menu_more)
        .into_iter()
        .map(|c| MenuEntry {
            id: menu_id(c.command).into(),
            label: c.label.into(),
        })
        .collect();
    if !s.menu_more {
        entries.push(MenuEntry {
            id: "more".into(),
            label: "More".into(),
        });
    }
    // Kept, not rebuilt: under More only the new pills are made, so only
    // they slide out while the rest stay put.
    w.set_menu_entries(rows::keep(&w.get_menu_entries(), entries));
}

fn to_slint_screen(s: nav::Screen) -> Screen {
    match s {
        nav::Screen::Today => Screen::Today,
        nav::Screen::Notes => Screen::Notes,
        nav::Screen::Tasks => Screen::Tasks,
        nav::Screen::Grades => Screen::Grades,
        nav::Screen::Settings => Screen::Settings,
        nav::Screen::About => Screen::About,
        nav::Screen::Trash => Screen::Trash,
        nav::Screen::Week => Screen::Week,
    }
}

fn from_slint_screen(s: Screen) -> nav::Screen {
    match s {
        Screen::Today => nav::Screen::Today,
        Screen::Notes => nav::Screen::Notes,
        Screen::Tasks => nav::Screen::Tasks,
        Screen::Grades => nav::Screen::Grades,
        Screen::Settings => nav::Screen::Settings,
        Screen::About => nav::Screen::About,
        Screen::Trash => nav::Screen::Trash,
        Screen::Week => nav::Screen::Week,
    }
}

/// Mark a task done, and for a repeating one add its next occurrence (web
/// toggleTask). Undo only un-ticks; the copy stays, and the "no live copy"
/// rule stops the next tick spawning a second one. Used by the tick and by
/// the study timer's "Mark it done", so both follow the same rule.
fn complete_task_now(s: &mut State, id: &str) {
    if let Some(task) = s.tasks.iter().find(|t| t.id == id && !t.done).cloned() {
        task_detail::record_completion(s, &task);
    }
    let next = s
        .tasks
        .iter()
        .find(|t| t.id == id)
        .and_then(|t| recurrence::next_occurrence(t, &s.tasks, new_id()));
    report(s.db.complete_task(id, next.as_ref(), now_ms()).map(|_| ()));
    report(s.reload());
}

/// Celebrate first, then complete: the button says "Done!" and the card fades,
/// and only then is the task saved as done (the web's useTickCelebration).
fn tick(weak: &slint::Weak<AppWindow>, state: &Rc<RefCell<State>>, id: String) {
    let Some(w) = weak.upgrade() else { return };
    w.set_celebrating_id(id.clone().into());
    let (weak, st) = (weak.clone(), Rc::clone(state));
    Timer::single_shot(Duration::from_millis(650), move || {
        let state = Rc::clone(&st);
        when_free(&state, move || {
            let undo = {
                let mut s = st.borrow_mut();
                complete_task_now(&mut s, &id);
                let title = s.tasks.iter().find(|t| t.id == id).map(|t| t.title.clone());
                PendingUndo {
                    action: UndoAction::Complete,
                    label: format!("{} done", title.unwrap_or_else(|| "Task".into())),
                    id: id.clone(),
                    at: now_ms(),
                }
            };
            if let Some(w) = weak.upgrade() {
                w.set_celebrating_id(SharedString::new());
                offer_undo(&w, &st, undo);
            }
        });
    });
}

/// Show the Undo bar for `undo`, and take it away after the window unless a
/// newer undo has replaced it by then.
fn offer_undo(w: &AppWindow, state: &Rc<RefCell<State>>, undo: PendingUndo) {
    let at = undo.at;
    state.borrow_mut().undo = Some(undo);
    refresh(w, &state.borrow());
    let (weak, st) = (w.as_weak(), Rc::clone(state));
    let wait = u64::try_from(UNDO_WINDOW_MS).unwrap_or(8_000) + 100;
    Timer::single_shot(Duration::from_millis(wait), move || {
        let state = Rc::clone(&st);
        when_free(&state, move || {
            let mut s = st.borrow_mut();
            if s.undo.as_ref().is_some_and(|u| u.at == at) {
                s.undo = None;
                if let Some(w) = weak.upgrade() {
                    refresh(&w, &s);
                }
            }
        });
    });
}

/// Settings: the form, the instant switches, and backups in and out.
fn wire_settings(window: &AppWindow, state: &Rc<RefCell<State>>) {
    window.on_open_profile_link(|kind| {
        let url = match kind.as_str() {
            "privacy" => format!("{}/privacy", web_base()),
            "terms" => format!("{}/terms", web_base()),
            "release" => format!(
                "https://github.com/Classping/ClassPing_Rust/releases/tag/v{}",
                env!("CARGO_PKG_VERSION")
            ),
            _ => return,
        };
        if let Err(error) = SystemLinkOpener.open(&url) {
            eprintln!("could not open ClassPing link in the browser: {error}");
        }
    });
    window.on_open_web_import(|| {
        let url = format!("{}/settings?section=import", web_base());
        if let Err(error) = SystemLinkOpener.open(&url) {
            eprintln!("could not open ClassPing import in the browser: {error}");
        }
    });
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_delete_semester_class(move |id| {
            let Some(w) = weak.upgrade() else { return };
            let undo = {
                let mut s = st.borrow_mut();
                let Some(class) = s
                    .classes
                    .iter()
                    .find(|class| class.id == id.as_str() && class.is_active())
                else {
                    return;
                };
                let name = class.name.clone();
                let at = now_ms();
                report(s.db.delete_class(id.as_str(), at));
                report(s.reload());
                refresh(&w, &s);
                show_settings(&w, &s);
                PendingUndo {
                    action: UndoAction::Delete(EntityKind::Class),
                    label: format!("{name} deleted"),
                    id: id.to_string(),
                    at,
                }
            };
            offer_undo(&w, &st, undo);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_settings_sync_now(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            sync_tick(&w, &mut s);
            show_settings(&w, &s);
        });
    }
    let act = |f: fn(&AppWindow, &mut State)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            if let Some(w) = weak.upgrade() {
                let mut s = st.borrow_mut();
                f(&w, &mut s);
                show_settings(&w, &s);
            }
        }
    };
    {
        let st = Rc::clone(state);
        window.on_settings_field(move |f, t| st.borrow_mut().settings.set_text(&f, &t));
    }
    window.on_settings_save(act(|w, s| {
        let today = now().date();
        match classping_domain::profile_form::apply(&s.profile, &s.settings.draft, today) {
            Err(e) => s.settings.error = e,
            Ok(p) => match s.db.save_profile(&p, now_ms()) {
                Err(e) => s.settings.error = format!("Could not save: {e}"),
                Ok(()) => {
                    s.profile = p;
                    // Show what was actually stored (finals may have moved),
                    // but keep the scale rows as typed: they save themselves.
                    let scale = std::mem::take(&mut s.settings.scale);
                    s.settings = settings::Form::open(&s.profile);
                    s.settings.scale = scale;
                    s.settings.status = "Saved.".into();
                    refresh(w, s);
                }
            },
        }
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_archive_term(move |name| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.settings.error.clear();
            setup::archive_term(&w, &mut s, &name);
            show_settings(&w, &s);
        });
    }
    window.on_settings_pick_avatar(act(|w, s| match avatar::pick() {
        Ok(Some(url)) => {
            let mut profile = s.profile.clone();
            profile
                .extra
                .insert("avatarUrl".into(), serde_json::Value::String(url.clone()));
            match s.db.save_profile(&profile, now_ms()) {
                Ok(()) => {
                    s.profile = profile;
                    s.settings.error.clear();
                    s.settings.status = "Photo saved.".into();
                    profile_more::upload_photo(w, s, &url);
                    refresh(w, s);
                }
                Err(error) => s.settings.error = format!("Could not save the photo: {error}"),
            }
        }
        Ok(None) => {}
        Err(error) => s.settings.error = error,
    }));
    window.on_settings_remove_avatar(act(|w, s| {
        let mut profile = s.profile.clone();
        profile.extra.remove("avatarUrl");
        match s.db.save_profile(&profile, now_ms()) {
            Ok(()) => {
                s.profile = profile;
                s.settings.error.clear();
                s.settings.status = "Photo removed.".into();
                refresh(w, s);
            }
            Err(error) => s.settings.error = format!("Could not remove the photo: {error}"),
        }
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_settings_attention(move |n| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            classping_domain::profile_form::set_attention(&mut s.profile, u8::try_from(n).unwrap_or(3));
            report(s.db.save_profile(&s.profile, now_ms()));
            refresh(&w, &s);
            show_settings(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_settings_theme(move |dark| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.profile.theme = if dark { ThemeMode::Dark } else { ThemeMode::Light };
            report(s.db.save_profile(&s.profile, now_ms()));
            apply_theme(&w, &s.profile);
            // The reader's pens are theme inks, so redraw the open note.
            show_notes(&w, &s);
            show_settings(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_settings_accent(move |ocean| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.profile.accent = if ocean { Accent::Ocean } else { Accent::Pink };
            report(s.db.save_profile(&s.profile, now_ms()));
            apply_theme(&w, &s.profile);
            show_settings(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_reminders_quiet(move |on| {
            use classping_domain::reminders::{DEFAULT_QUIET_HOURS, with_quiet_hours};
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.profile = with_quiet_hours(&s.profile, on.then_some(DEFAULT_QUIET_HOURS));
            report(s.db.save_profile(&s.profile, now_ms()));
            show_settings(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_settings_login(move |on| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            set_open_at_login(&mut s, on);
            show_settings(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_reminders_post_class(move |on| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.profile = classping_domain::reminders::with_post_class_nudge(&s.profile, on);
            report(s.db.save_profile(&s.profile, now_ms()));
            show_settings(&w, &s);
        });
    }
    window.on_export_backup(act(|_, s| {
        s.settings.status = match export_backup(s) {
            Ok(Some(path)) => format!("Backup saved to {}.", path.display()),
            Ok(None) => String::new(),
            Err(e) => {
                s.settings.error = e;
                String::new()
            }
        };
    }));
    window.on_import_backup(act(|w, s| {
        s.settings.error.clear();
        let Some(path) = rfd::FileDialog::new()
            .set_title("Restore from a ClassPing backup")
            .add_filter("ClassPing backup", &["json"])
            .pick_file()
        else {
            return;
        };
        let read = std::fs::read_to_string(&path).map_err(|e| format!("Could not read that file: {e}"));
        match read.and_then(|raw| classping_domain::backup::validate_backup(&raw)) {
            Err(e) => s.settings.error = e,
            Ok(file) => {
                s.restore = Some(settings::PendingRestore {
                    file,
                    file_name: path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    mode: classping_domain::backup::Mode::Merge,
                    error: String::new(),
                });
                show_restore(w, s);
                s.sheet = nav::Sheet::Restore;
                show_place(w, s);
            }
        }
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_restore_mode(move |replace| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(r) = s.restore.as_mut() {
                r.mode = if replace {
                    classping_domain::backup::Mode::Replace
                } else {
                    classping_domain::backup::Mode::Merge
                };
            }
            show_restore(&w, &s);
        });
    }
    window.on_restore_confirm(act(|w, s| {
        use classping_domain::backup::{Mode, apply_restore, plan_restore};
        let Some(r) = s.restore.clone() else { return };
        let kept = match s.db.kept() {
            Ok(k) => k,
            Err(e) => {
                s.settings.error = format!("Could not read this device's data: {e}");
                return;
            }
        };
        let plan = plan_restore(&r.file, &s.classes, &s.tasks, &kept, r.mode);
        let out = apply_restore(&r.file, &s.profile, &kept, r.mode);
        let snap = classping_storage::Snapshot {
            classes: out.classes,
            tasks: out.tasks,
            profile: Some(out.profile),
            kept: out.kept,
        };
        let before = match profile_more::snapshot(s) {
            Ok(before) => before,
            Err(e) => {
                s.settings.error = format!("Could not read this device's data: {e}");
                return;
            }
        };
        match s.db.restore(&snap, r.mode == Mode::Replace, now_ms()) {
            Err(e) => {
                // Nothing was written: the restore is one transaction.
                if let Some(p) = s.restore.as_mut() {
                    p.error = format!("Nothing was changed: {e}");
                }
                show_restore(w, s);
            }
            Ok(()) => {
                report(s.reload());
                profile_more::restored(s, before);
                s.restore = None;
                s.sheet = nav::Sheet::None;
                s.settings = settings::Form::open(&s.profile);
                s.settings.status = settings::restored_message(plan.total_changes);
                apply_theme(w, &s.profile);
                show_place(w, s);
                refresh(w, s);
            }
        }
    }));
}

/// Ask where to save, then write the file. `Ok(None)` when cancelled.
fn export_backup(s: &State) -> Result<Option<PathBuf>, String> {
    let today = now().date();
    let Some(path) = rfd::FileDialog::new()
        .set_title("Export a ClassPing backup")
        .set_file_name(classping_domain::backup::backup_filename(today))
        .add_filter("ClassPing backup", &["json"])
        .save_file()
    else {
        return Ok(None);
    };
    let kept =
        s.db.kept()
            .map_err(|e| format!("Could not read this device's data: {e}"))?;
    let exported_at = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let file = classping_domain::backup::build_backup(
        &s.classes,
        &s.tasks,
        &s.profile,
        &kept,
        &exported_at,
        env!("CARGO_PKG_VERSION"),
    );
    let text = serde_json::to_string_pretty(&file).map_err(|e| format!("Could not write the backup: {e}"))?;
    std::fs::write(&path, text + "\n").map_err(|e| format!("Could not save the backup: {e}"))?;
    Ok(Some(path))
}

fn show_settings(w: &AppWindow, s: &State) {
    let f = &s.settings;
    w.set_semester_classes(model(
        active_classes(s)
            .iter()
            .map(|class| SemesterClassRow {
                id: class.id.clone().into(),
                title: class.name.clone().into(),
                initials: classping_domain::initials::class_initials(&class.name).into(),
                detail: classping_domain::profile_hub::semester_class_detail(class).into(),
                color_index: classping_domain::SubjectColor::ALL
                    .iter()
                    .position(|color| *color == class.color)
                    .unwrap_or_default() as i32,
            })
            .collect(),
    ));
    // `sync_detail` briefly reads auth too, so compute it before holding the
    // account guard rather than trying to lock the same mutex twice.
    let sync_detail = sync_detail(s);
    let status = sync_status(s);
    let hub = hub_text(s, &status);
    let auth = s.auth.lock().unwrap_or_else(|error| error.into_inner());
    w.set_settings(SettingsData {
        hero_line: hub.hero_line.into(),
        term_title: hub.term.title.into(),
        term_week: hub.term.week.into(),
        term_fraction: hub.term.fraction.unwrap_or_default() as f32,
        has_term: hub.term.fraction.is_some(),
        gpa_value: hub.gpa.value.into(),
        gpa_caption: hub.gpa.caption.into(),
        finals_value: hub.finals.value.into(),
        finals_caption: hub.finals.caption.into(),
        reminders_value: hub.reminders.value.into(),
        sem_start: hub.semester.start.into(),
        sem_finals: hub.semester.finals.into(),
        sem_end: hub.semester.end.into(),
        sem_summary: hub.semester.summary.into(),
        trash_count: i32::try_from(
            trash::rows(&s.classes, &s.tasks, &s.grades, now_ms()).len()
                + s.notes.iter().filter(|n| n.deleted_at.is_some()).count(),
        )
        .unwrap_or(0),
        reminders_caption: hub.reminders.caption.into(),
        initials: avatar_initial(&s.profile).into(),
        sync_label: status.label().into(),
        sync_good: status.tone() == Tone::Good,
        version: env!("CARGO_PKG_VERSION").into(),
        username: f.draft.username.clone().into(),
        term_name: f.draft.term_name.clone().into(),
        term_start: f.draft.term_start.clone().into(),
        term_end: f.draft.term_end.clone().into(),
        finals: f.draft.finals.clone().into(),
        active_classes: active_classes(s).len() as i32,
        term_note: settings::term_note(&s.profile, now().date()).into(),
        attention: i32::from(classping_domain::attention::normalize_attention_days(
            s.profile.attention_days,
        )),
        quiet_hours: classping_domain::reminders::profile_quiet_hours(&s.profile).is_some(),
        post_class: classping_domain::reminders::post_class_nudge(&s.profile),
        open_at_login: s.login.is_enabled().unwrap_or(false),
        dark: s.profile.theme == ThemeMode::Dark,
        ocean: s.profile.accent == Accent::Ocean,
        error: f.error.clone().into(),
        status: f.status.clone().into(),
        scale: classping_domain::gpa::scale_id(&s.profile).as_str().into(),
        scale_note: classping_domain::grade_form::scale_note(classping_domain::gpa::scale_id(&s.profile))
            .into(),
        signed_in: auth.credential.is_some(),
        can_sync_now: s.scope != "anonymous"
            && auth.credential.is_some()
            && !auth.needs_adoption
            && !auth.expired
            && !s.planner_on_device,
        account_title: auth.account_title().into(),
        account_detail: auth.account_detail().into(),
        auth_action: auth.action_label().into(),
        auth_waiting: auth.waiting,
        auth_busy: auth.busy,
        auth_return_url: auth.return_url.clone().into(),
        auth_error: auth.error.clone().into(),
        needs_adoption: auth.needs_adoption,
        auth_expired: auth.expired,
        planner_on_device: s.planner_on_device,
        sync_detail: sync_detail.into(),
        import_url: s.imports.url.clone().into(),
        import_busy: s.imports.busy,
        import_error: s.imports.error.clone().into(),
        import_status: s.imports.status.clone().into(),
        import_summary: s.imports.summary().into(),
        import_ready: s.imports.preview.is_some(),
        import_has_term: classping_domain::imports::should_offer_term(&s.profile, s.imports.term()),
        import_use_term: s.imports.use_term,
    });
    show_imports(w, s);
    profile_more::show(w, s);
    // Safe here: typing in a band only redraws the check, never this.
    show_scale_rows(w, s);
    show_scale_check(w, s);
}

/// The Profile hub's words and numbers, phrased by `domain::profile_hub` from
/// the *saved* profile (not the open form), so the hero only changes on Save.
struct HubText {
    hero_line: String,
    term: classping_domain::profile_hub::HeroTerm,
    gpa: classping_domain::profile_hub::TileText,
    finals: classping_domain::profile_hub::TileText,
    reminders: classping_domain::profile_hub::TileText,
    semester: classping_domain::profile_hub::SemesterText,
}

fn hub_text(s: &State, status: &SyncStatus) -> HubText {
    use classping_domain::profile_hub as hub;
    let today = now().date();
    let p = &s.profile;
    let active = grades::active(&s.classes);
    // The same GPA as the Grades screen's hero: this term's classes, live grades.
    let gpa = classping_domain::gpa::overall_gpa(
        &active,
        &grades::live(&s.grades),
        &classping_domain::gpa::resolve_scale(p),
    )
    .map(|g| classping_domain::grade_view::js_to_fixed(g, 2));
    HubText {
        hero_line: hub::hero_line(&status.label(), active.len()),
        term: hub::hero_term(
            &classping_domain::profile_form::term_name(p),
            p.term_start,
            p.term_end,
            today,
        ),
        gpa: hub::gpa_tile(gpa.as_deref()),
        finals: hub::finals_tile(p.finals_date, today),
        reminders: hub::reminders_tile(classping_domain::reminders::profile_quiet_hours(p)),
        semester: hub::semester(p.term_start, p.finals_date, p.term_end, today),
    }
}

/// The saved feeds and, while a feed preview is open, its tickable lines.
fn show_imports(w: &AppWindow, s: &State) {
    let at = now_ms();
    w.set_feeds(model(
        classping_domain::imports::profile_feeds(&s.profile)
            .iter()
            .map(|feed| FeedRow {
                id: feed.id.clone().into(),
                label: feed.label.clone().into(),
                detail: classping_domain::imports::last_synced_label(feed, at).into(),
            })
            .collect(),
    ));
    w.set_import_choices(model(
        s.imports
            .preview
            .as_ref()
            .map(imports::preview_rows)
            .unwrap_or_default()
            .into_iter()
            .map(|row| ImportChoiceRow {
                key: row.key.into(),
                title: row.title.into(),
                detail: row.detail.into(),
                on: row.on,
            })
            .collect(),
    ));
}

/// Where the web's import routes live. `CLASSPING_WEB_URL` points a
/// development build at a local Next.js server (http is allowed only there).
fn web_base() -> String {
    std::env::var("CLASSPING_WEB_URL").unwrap_or_else(|_| "https://classping.space".into())
}

/// Ask a file picker for a schedule file and read it, refusing anything too
/// large to be one. `Ok(None)` means the student closed the picker.
fn pick_text(title: &str, filter: &str, extensions: &[&str]) -> Result<Option<String>, String> {
    let Some(path) = rfd::FileDialog::new()
        .set_title(title)
        .add_filter(filter, extensions)
        .pick_file()
    else {
        return Ok(None);
    };
    let size = std::fs::metadata(&path)
        .map_err(|e| format!("Could not read that file: {e}"))?
        .len();
    if size > imports::MAX_FILE_BYTES {
        return Err("That file is too large to be a schedule.".into());
    }
    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|e| format!("Could not read that file: {e}"))
}

/// Show a one-time import's plan for review. Nothing is written yet.
fn preview_one_time(s: &mut State, found: classping_domain::imports::ImportResult, empty: &str) {
    if found.classes.is_empty() && found.tasks.is_empty() {
        s.imports.error = empty.into();
        return;
    }
    let live = s.classes.iter().filter(|c| c.deleted_at.is_none()).count();
    // The desktop has no plan entitlement yet and its class editor isn't
    // capped either, so the import isn't. `plan_import` keeps the web's
    // free-plan rule ready for when the desktop learns about Pro.
    let plan = classping_domain::imports::plan_import(&found, live, true);
    s.imports.preview = Some(imports::Preview::OneTime {
        plan,
        term: found.term,
    });
}

/// Fetch a saved feed through the web's `/api/import/ics` with the student's
/// session, off the UI thread. The answer comes back through the inbox.
fn load_feed(w: &AppWindow, s: &mut State, feed: classping_domain::imports::SavedFeed) {
    s.imports.reset_preview();
    s.imports.busy = true;
    s.imports.generation += 1;
    let generation = s.imports.generation;
    let (auth, secrets) = (Arc::clone(&s.auth), Arc::clone(&s.secrets));
    let inbox = Arc::clone(&s.imports.inbox);
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let fetch = |force| -> Result<_, classping_sync::client::SyncError> {
            let jwt = sync_driver::session_token(&auth, &secrets, now_ms() / 1_000, force)?;
            classping_sync::import_client::ImportClient::new(&web_base())?.calendar(&jwt.jwt, &feed.url)
        };
        // A token can expire between the check and the request: refresh once.
        let result = match fetch(false) {
            Err(classping_sync::client::SyncError::Http { status: 401, .. }) => fetch(true),
            other => other,
        }
        .map_err(|error| feed_error(&error));
        *inbox.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, feed, result));
        let _ = weak.upgrade_in_event_loop(|w| w.invoke_import_arrived());
    });
}

/// A student-facing line for a failed feed request.
fn feed_error(error: &classping_sync::client::SyncError) -> String {
    use classping_sync::client::SyncError;
    match error {
        SyncError::Http { status: 403, .. } => "Calendar feeds need ClassPing Pro on your account.".into(),
        SyncError::Http { message, .. } => message.clone(),
        SyncError::Network(_) => "Couldn't reach ClassPing. Check your connection and try again.".into(),
        SyncError::Config(message) if message == "signed out" => "Sign in to use calendar feeds.".into(),
        other => format!("Couldn't import that calendar: {other}"),
    }
}

/// Commit the reviewed preview in one transaction, then forget it.
fn apply_preview(s: &mut State) -> Result<usize, String> {
    use classping_domain::imports::{
        apply_term, mark_synced, profile_feeds, should_offer_term, with_feeds, with_fresh_ids,
    };
    let Some(preview) = s.imports.preview.clone() else {
        return Ok(0);
    };
    let at = now_ms();
    let term = s
        .imports
        .term()
        .filter(|term| s.imports.use_term && should_offer_term(&s.profile, Some(term)))
        .cloned();
    let mut profile = term.as_ref().map(|term| apply_term(&s.profile, term));
    let (classes, tasks, removed_classes, removed_tasks) = match &preview {
        imports::Preview::OneTime { plan, .. } => {
            let (classes, tasks) = with_fresh_ids(&plan.classes, &plan.tasks, new_id);
            (classes, tasks, Vec::new(), Vec::new())
        }
        imports::Preview::Feed {
            feed, plan, accepted, ..
        } => {
            let write = classping_sync::imports::plan_writes(plan, accepted);
            let (classes, tasks) = classping_sync::imports::feed_rows(&write, &s.classes, &s.tasks, new_id);
            let base = profile.take().unwrap_or_else(|| s.profile.clone());
            profile = Some(with_feeds(
                &base,
                &mark_synced(&profile_feeds(&base), &feed.id, at),
            ));
            (classes, tasks, write.remove_class_ids, write.remove_task_ids)
        }
    };
    let changed = classes.len() + tasks.len() + removed_classes.len() + removed_tasks.len();
    let write = classping_storage::ImportWrite {
        classes: &classes,
        tasks: &tasks,
        notes: &[],
        grades: &[],
        remove_class_ids: &removed_classes,
        remove_task_ids: &removed_tasks,
        profile: profile.as_ref(),
    };
    s.db.apply_import(&write, at)
        .map_err(|e| format!("Nothing was imported: {e}"))?;
    s.reload().map_err(|e| e.to_string())?;
    s.imports.reset_preview();
    Ok(changed)
}

fn wire_imports(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let act = |f: fn(&AppWindow, &mut State)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            if let Some(w) = weak.upgrade() {
                let mut s = st.borrow_mut();
                f(&w, &mut s);
                show_settings(&w, &s);
            }
        }
    };
    let with_text = |f: fn(&AppWindow, &mut State, &str)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |text: SharedString| {
            if let Some(w) = weak.upgrade() {
                let mut s = st.borrow_mut();
                f(&w, &mut s, &text);
                show_settings(&w, &s);
            }
        }
    };
    window.on_import_ics(act(|_, s| {
        s.imports.reset_preview();
        match pick_text("Import a calendar", "Calendar", &["ics"]) {
            Ok(None) => {}
            Err(e) => s.imports.error = e,
            Ok(Some(text)) => match imports::ics_problem(&text) {
                Some(problem) => s.imports.error = problem.into(),
                None => {
                    let found = classping_domain::imports::parse_ics_default(&text, now());
                    preview_one_time(s, found, "No classes or deadlines were found in that calendar.");
                }
            },
        }
    }));
    window.on_import_csv(act(|_, s| {
        s.imports.reset_preview();
        match pick_text("Import a class schedule", "Schedule", &["csv", "tsv", "txt"]) {
            Ok(None) => {}
            Err(e) => s.imports.error = e,
            Ok(Some(text)) => {
                let found = classping_domain::imports::parse_csv_default(&text);
                // A CSV is a schedule: deadlines alone don't count as one.
                let found = if found.classes.is_empty() {
                    Default::default()
                } else {
                    found
                };
                preview_one_time(
                    s,
                    found,
                    "No classes were found. Include Course, Days, Start, and End columns.",
                );
            }
        }
    }));
    {
        // Typing only records the text: redrawing would move the caret.
        let st = Rc::clone(state);
        window.on_import_url(move |text| st.borrow_mut().imports.url = text.into());
    }
    window.on_import_feed(act(|w, s| {
        use classping_domain::imports::{
            MAX_FEEDS, SavedFeed, feed_label_from_url, profile_feeds, upsert_feed, with_feeds,
        };
        let url = s.imports.url.trim().to_owned();
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("webcal://"))
        {
            s.imports.error = "Paste the full calendar link, starting with https://.".into();
            return;
        }
        // Calendar apps hand out webcal:// links; the server fetches https.
        let url = if lower.starts_with("webcal://") {
            format!("https://{}", &url[9..])
        } else {
            url
        };
        let feeds = profile_feeds(&s.profile);
        let feed = match feeds.iter().find(|feed| feed.url == url) {
            Some(feed) => feed.clone(),
            None if feeds.len() >= MAX_FEEDS => {
                s.imports.error = format!("You can save {MAX_FEEDS} feeds. Remove one first.");
                return;
            }
            None => {
                let feed = SavedFeed {
                    id: new_id(),
                    label: feed_label_from_url(&url),
                    url,
                    last_synced_at: 0,
                };
                // Saved before the fetch, so a feed that is briefly down is
                // still in the list to retry rather than pasted again.
                let profile = with_feeds(&s.profile, &upsert_feed(&feeds, feed.clone()));
                if let Err(e) = s.db.save_profile(&profile, now_ms()) {
                    s.imports.error = format!("Could not save the feed: {e}");
                    return;
                }
                s.profile = profile;
                feed
            }
        };
        s.imports.url.clear();
        load_feed(w, s, feed);
    }));
    window.on_feed_refresh(with_text(|w, s, id| {
        if let Some(feed) = classping_domain::imports::profile_feeds(&s.profile)
            .into_iter()
            .find(|feed| feed.id == id)
        {
            load_feed(w, s, feed);
        }
    }));
    window.on_feed_remove(with_text(|_, s, id| {
        use classping_domain::imports::{profile_feeds, remove_feed, with_feeds};
        let profile = with_feeds(&s.profile, &remove_feed(&profile_feeds(&s.profile), id));
        match s.db.save_profile(&profile, now_ms()) {
            Err(e) => s.imports.error = format!("Could not remove the feed: {e}"),
            Ok(()) => {
                s.profile = profile;
                if matches!(&s.imports.preview, Some(imports::Preview::Feed { feed, .. }) if feed.id == id) {
                    s.imports.reset_preview();
                }
                // Rows it already added stay: they are the student's now.
                s.imports.status = "Feed removed. What it added stays in your planner.".into();
            }
        }
    }));
    window.on_import_toggle(with_text(|_, s, key| s.imports.toggle(key)));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_import_term(move |on| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.imports.use_term = on;
            show_settings(&w, &s);
        });
    }
    window.on_import_apply(act(|w, s| {
        // Read before importing: that's what makes the planner non-empty.
        let ask = classping_domain::term_setup::should_ask(&s.classes, &s.profile);
        let term = s.imports.term().cloned();
        match apply_preview(s) {
            Err(e) => s.imports.error = e,
            Ok(changed) => {
                s.imports.status = imports::applied_message(changed);
                s.settings = settings::Form::open(&s.profile);
                refresh(w, s);
                if ask && s.profile.term_start.is_none() && s.profile.term_end.is_none() {
                    setup::ask_term(w, s, term.as_ref(), false);
                }
            }
        }
    }));
    window.on_import_cancel(act(|_, s| {
        // A request still in flight is dropped when it lands.
        s.imports.generation += 1;
        s.imports.busy = false;
        s.imports.reset_preview();
    }));
    // A feed result can land while a file dialog is open: wait for it.
    let import_arrived = Rc::new(act(|_, s| {
        let arrival = s.imports.inbox.lock().unwrap_or_else(|e| e.into_inner()).take();
        let Some((generation, feed, result)) = arrival else {
            return;
        };
        if generation != s.imports.generation {
            return;
        }
        s.imports.busy = false;
        match result {
            Err(e) => s.imports.error = e,
            Ok(found) => {
                // Reconciled against the unfiltered rows, deleted ones too, so
                // a row the student deleted is never resurrected.
                let plan = classping_sync::imports::reconcile_feed(&feed.id, &found, &s.classes, &s.tasks);
                s.imports.preview = Some(imports::feed_preview(feed, plan, found.term));
            }
        }
    }));
    {
        let st = Rc::clone(state);
        window.on_import_arrived(move || {
            let arrived = Rc::clone(&import_arrived);
            when_free(&st, move || arrived());
        });
    }
}

/// Redraw only the Account card after a background auth request. Rebuilding
/// the whole Settings form would move the caret in whatever field is open.
/// Forget the session and go back to the planner that belongs to no account.
fn sign_out(w: &AppWindow, state: &mut State) {
    let deleted = state.secrets.delete(auth::SECRET_KEY);
    state.sync.reset();
    profile_more::forget_account(state);
    profile_more::reopen_anonymous(state);
    let mut auth = state.auth.lock().unwrap_or_else(|error| error.into_inner());
    *auth = auth::State::default();
    if let Err(error) = deleted {
        auth.error = format!("Couldn't remove the saved sign-in: {error}");
    }
    show_auth(w, &auth);
    drop(auth);
    show_settings(w, state);
    refresh(w, state);
}

fn show_auth(w: &AppWindow, auth: &auth::State) {
    let mut data = w.get_settings();
    data.signed_in = auth.credential.is_some();
    data.account_title = auth.account_title().into();
    data.account_detail = auth.account_detail().into();
    data.auth_action = auth.action_label().into();
    data.auth_waiting = auth.waiting;
    data.auth_busy = auth.busy;
    data.auth_return_url = auth.return_url.clone().into();
    data.auth_error = auth.error.clone().into();
    data.needs_adoption = auth.needs_adoption;
    data.auth_expired = auth.expired;
    w.set_settings(data);
}

fn wire_auth(window: &AppWindow, state: &Rc<RefCell<State>>) {
    {
        let (weak, auth) = (window.as_weak(), Arc::clone(&state.borrow().auth));
        window.on_account_sign_in(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut auth = auth.lock().unwrap_or_else(|error| error.into_inner());
            auth.error.clear();
            auth.return_url.clear();
            let result = classping_sync::auth::new_state()
                .map_err(|error| error.to_string())
                .and_then(|state| {
                    let url = classping_sync::auth::browser_url("https://classping.space", &state)
                        .map_err(|error| error.to_string())?;
                    auth.pending.begin(state, now_ms());
                    SystemLinkOpener.open(&url)?;
                    Ok(())
                });
            match result {
                Ok(()) => auth.waiting = true,
                Err(error) => auth.error = format!("Couldn't open sign-in: {error}"),
            }
            show_auth(&w, &auth);
        });
    }
    {
        let (weak, auth) = (window.as_weak(), Arc::clone(&state.borrow().auth));
        window.on_account_auth_return(move |url| {
            let Some(w) = weak.upgrade() else { return };
            let mut auth = auth.lock().unwrap_or_else(|error| error.into_inner());
            auth.return_url = url.to_string();
            auth.error.clear();
            show_auth(&w, &auth);
        });
    }
    {
        let weak = window.as_weak();
        let auth = Arc::clone(&state.borrow().auth);
        let secrets = Arc::clone(&state.borrow().secrets);
        let sync = Arc::clone(&state.borrow().sync);
        window.on_account_finish_sign_in(move || {
            let ticket = {
                let mut current = auth.lock().unwrap_or_else(|error| error.into_inner());
                if current.busy {
                    return;
                }
                let url = current.return_url.clone();
                match current.pending.accept(&url, now_ms()) {
                    Ok(ticket) => {
                        current.busy = true;
                        current.error.clear();
                        ticket
                    }
                    Err(rejected) => {
                        current.error = rejected.message().into();
                        if let Some(w) = weak.upgrade() {
                            show_auth(&w, &current);
                        }
                        return;
                    }
                }
            };
            if let Some(w) = weak.upgrade() {
                let current = auth.lock().unwrap_or_else(|error| error.into_inner());
                show_auth(&w, &current);
            }
            let weak = weak.clone();
            let auth = Arc::clone(&auth);
            let secrets = Arc::clone(&secrets);
            let sync = Arc::clone(&sync);
            std::thread::spawn(move || {
                let result = (|| {
                    let client = classping_sync::auth::ClerkClient::new(auth::clerk_config()?);
                    let mut credential = client.redeem_ticket(&ticket).map_err(|error| error.to_string())?;
                    let (token, rotated) = client.refresh(&credential).map_err(|error| error.to_string())?;
                    credential.device_token = rotated;
                    // Persist the rotated credential before exposing its JWT to
                    // sync; a crash can then mint a fresh JWT on next launch.
                    secrets
                        .set(auth::SECRET_KEY, &credential.to_secret())
                        .map_err(|error| format!("Couldn't save the sign-in securely: {error}"))?;
                    Ok::<_, String>((credential, token))
                })();
                {
                    let mut current = auth.lock().unwrap_or_else(|error| error.into_inner());
                    current.busy = false;
                    match result {
                        Ok((credential, token)) => {
                            let resumed = auth::resumes_open_account(&current, &credential.account.user_id);
                            current.credential = Some(credential);
                            current.token = Some(token);
                            current.waiting = false;
                            current.return_url.clear();
                            current.error.clear();
                            current.expired = false;
                            current.needs_adoption = !resumed;
                            if resumed {
                                // Same account, same open planner: drop the old
                                // back-off and pull first, then push what waited.
                                sync.reset();
                            }
                        }
                        Err(error) => current.error = format!("Couldn't finish sign-in: {error}"),
                    }
                }
                let auth_for_ui = Arc::clone(&auth);
                let _ = weak.upgrade_in_event_loop(move |w| {
                    let current = auth_for_ui.lock().unwrap_or_else(|error| error.into_inner());
                    show_auth(&w, &current);
                });
            });
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_account_sign_out(move || {
            let Some(w) = weak.upgrade() else { return };
            sign_out(&w, &mut st.borrow_mut());
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_account_adopt(move |bring| {
            let Some(w) = weak.upgrade() else { return };
            let mut state = st.borrow_mut();
            let account = state
                .auth
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .credential
                .as_ref()
                .map(|credential| credential.account.user_id.clone());
            let Some(account) = account else { return };
            let result = (|| {
                let old = if bring {
                    Some(classping_storage::Snapshot {
                        classes: state.classes.clone(),
                        tasks: state.tasks.clone(),
                        profile: Some(state.profile.clone()),
                        kept: state.db.kept()?,
                    })
                } else {
                    None
                };
                let path = account_database_path(&state.base_db_path, &account);
                let mut db = Database::open(&path)?;
                if let Some(old) = old {
                    db.adopt_into_empty_account(&old, now_ms())?;
                }
                state.sync.reset();
                state.db = db;
                state.db_path = path;
                state.scope = account;
                state.reload()?;
                Ok::<_, classping_storage::StorageError>(())
            })();
            match result {
                Ok(()) => {
                    state
                        .auth
                        .lock()
                        .unwrap_or_else(|error| error.into_inner())
                        .needs_adoption = false;
                    profile_more::forget_account(&mut state);
                    load_task_choices(&mut state);
                }
                Err(error) => {
                    state.auth.lock().unwrap_or_else(|error| error.into_inner()).error =
                        format!("Couldn't switch this planner: {error}");
                }
            }
            show_settings(&w, &state);
            apply_theme(&w, &state.profile);
            refresh(&w, &state);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_account_storage(move |device_only| {
            let Some(w) = weak.upgrade() else { return };
            let mut state = st.borrow_mut();
            match Database::open(&state.base_db_path).and_then(|db| {
                db.save_device_setting(PLANNER_ON_DEVICE, if device_only { "true" } else { "false" })
            }) {
                Ok(()) => {
                    state.planner_on_device = device_only;
                    state.sync.reset();
                }
                Err(error) => {
                    state.auth.lock().unwrap_or_else(|error| error.into_inner()).error =
                        format!("Couldn't save this device choice: {error}");
                }
            }
            show_settings(&w, &state);
            refresh(&w, &state);
        });
    }
}

/// The custom scale's rows. Only called when rows come or go: redrawing
/// them while someone types would rebuild the fields under their cursor.
fn show_scale_rows(w: &AppWindow, s: &State) {
    w.set_scale_rows(model(
        s.settings
            .scale
            .rows
            .iter()
            .map(|r| BandRow {
                letter: r.letter.clone().into(),
                min: r.min.clone().into(),
                points: r.points.clone().into(),
            })
            .collect(),
    ));
}

fn show_scale_check(w: &AppWindow, s: &State) {
    let e = &s.settings.scale;
    let text = |v: Vec<String>| model(v.into_iter().map(SharedString::from).collect());
    w.set_scale_check(ScaleCheck {
        issues: text(e.issues()),
        preview: text(e.preview().unwrap_or_default()),
        can_add: e.can_add(),
        points_note: classping_domain::grade_form::points_note().into(),
    });
}

/// The grading scale: the switch and the custom editor both save at once.
fn wire_scale(window: &AppWindow, state: &Rc<RefCell<State>>) {
    use classping_domain::gpa::{ScaleId, default_scale, simple_scale};
    use classping_domain::grade_form::{BandField, ScaleEditor, with_custom_scale, with_scale};
    // Apply `f` to the editor, save the bands, redraw (the rows too if `rows`).
    let edit = |rows: bool| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |f: &dyn Fn(&mut ScaleEditor)| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            f(&mut s.settings.scale);
            s.profile = with_custom_scale(&s.profile, &s.settings.scale);
            report(s.db.save_profile(&s.profile, now_ms()));
            if rows {
                show_scale_rows(&w, &s);
            }
            show_scale_check(&w, &s);
            refresh(&w, &s);
        }
    };
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_settings_scale(move |id| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.profile = with_scale(&s.profile, ScaleId::parse(&id));
            report(s.db.save_profile(&s.profile, now_ms()));
            show_settings(&w, &s);
            refresh(&w, &s);
        });
    }
    {
        let typed = edit(false);
        window.on_scale_band(move |i, field, text| {
            let field = match field.as_str() {
                "letter" => BandField::Letter,
                "min" => BandField::Min,
                _ => BandField::Points,
            };
            typed(&|e| e.set(usize::try_from(i).unwrap_or(usize::MAX), field, &text));
        });
    }
    {
        let shaped = edit(true);
        window.on_scale_add(move || shaped(&ScaleEditor::add_row));
    }
    {
        let shaped = edit(true);
        window.on_scale_remove(move |i| shaped(&|e| e.remove_row(usize::try_from(i).unwrap_or(usize::MAX))));
    }
    {
        let shaped = edit(true);
        window.on_scale_start(move |id| {
            let bands = if id == "simple" {
                simple_scale()
            } else {
                default_scale()
            };
            shaped(&|e| *e = ScaleEditor::from_bands(&bands));
        });
    }
}

fn show_restore(w: &AppWindow, s: &State) {
    let Some(r) = &s.restore else { return };
    let kept = s.db.kept().unwrap_or_default();
    let v = settings::restore_view(r, &s.classes, &s.tasks, &kept);
    w.set_restore(RestoreData {
        file_name: v.file_name.into(),
        exported: v.exported.into(),
        lines: model(v.lines.into_iter().map(SharedString::from).collect()),
        warnings: model(v.warnings.into_iter().map(SharedString::from).collect()),
        replace: v.replace,
        error: v.error.into(),
    });
}

/// The Tasks screen: tab, filters and un-ticking completed work.
fn wire_task_list(window: &AppWindow, state: &Rc<RefCell<State>>) {
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_tasks_tab(move |t| {
            let mut s = st.borrow_mut();
            s.task_choices.tab = tasks::parse_tab(&t);
            save_task_choices(&s);
            if let Some(w) = weak.upgrade() {
                refresh(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_tasks_filter(move |f, id| {
            let mut s = st.borrow_mut();
            if f == "group" {
                s.task_choices.by_class = id == "class";
            } else if f == "layout" {
                s.task_choices.widgets = id == "widgets";
            } else {
                tasks::set_filter(&mut s.task_choices.filters, &f, &id);
            }
            save_task_choices(&s);
            if let Some(w) = weak.upgrade() {
                refresh(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_untick(move |id| {
            let mut s = st.borrow_mut();
            report(s.db.set_task_done(&id, false, now_ms()).map(|_| ()));
            report(s.reload());
            if let Some(w) = weak.upgrade() {
                refresh(&w, &s);
            }
        });
    }
}

const TASK_CHOICES: &str = "tasks.view";

/// Kept in the open planner's own file, so one account's class filter never
/// meets another account's classes. Never synced.
fn save_task_choices(s: &State) {
    report(s.db.save_device_setting(TASK_CHOICES, &s.task_choices.to_json()));
}

const NOTES_LAYOUT: &str = "notes.layout";

fn load_task_choices(s: &mut State) {
    s.notes_layout = match s.db.device_setting(NOTES_LAYOUT) {
        Ok(saved) => classping_domain::layout::NotesLayout::parse(&saved.unwrap_or_default()),
        Err(e) => {
            report::<()>(Err(e));
            Default::default()
        }
    };
    s.task_choices = match s.db.device_setting(TASK_CHOICES) {
        Ok(Some(raw)) => classping_domain::task_view::ListChoices::from_json(&raw, &s.classes),
        Ok(None) => Default::default(),
        Err(e) => {
            report::<()>(Err(e));
            Default::default()
        }
    };
}

fn show_task_list(w: &AppWindow, s: &State) {
    let v = tasks::list_view(&s.tasks, &s.classes, &s.task_choices, now());
    let old = w.get_task_list();
    let dot = |c: Option<usize>| c.map_or(-1, |c| c as i32);
    let groups = v
        .groups
        .into_iter()
        .enumerate()
        .map(|(i, g)| {
            let rows = g
                .rows
                .into_iter()
                .map(|r| TaskListRow {
                    id: r.id.into(),
                    title: r.title.into(),
                    kind: r.kind.into(),
                    meta: r.meta.into(),
                    due: r.due.into(),
                    tone: r.tone.into(),
                    color: dot(r.color),
                    place: r.place.into(),
                    done: r.done,
                })
                .collect();
            TaskGroupView {
                label: g.label.into(),
                overdue: g.overdue,
                color: dot(g.color),
                // The group's own rows, so a focused one keeps the keyboard.
                rows: match old.groups.row_data(i) {
                    Some(have) => rows::keep(&have.rows, rows),
                    None => model(rows),
                },
            }
        })
        .collect();
    let chips = |have: &ModelRc<Choice>, list: Vec<(String, String)>| {
        let list = list.into_iter().map(|(id, label)| Choice {
            id: id.into(),
            label: label.into(),
        });
        rows::keep(have, list.collect())
    };
    w.set_task_list(TaskListData {
        groups: rows::keep(&old.groups, groups),
        tab: v.tab.into(),
        subject: v.subject.into(),
        subjects: chips(&old.subjects, v.subjects),
        kind: v.kind.into(),
        kinds: chips(&old.kinds, v.kinds),
        include_archived: v.include_archived,
        by_class: v.by_class,
        widgets: v.widgets,
        filter_count: v.filter_count as i32,
        showing: v.showing.into(),
        empty: v.empty.into(),
    });
}

/// Undo, Restore, Delete now and Delete all now.
fn wire_recovery(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let act = |f: fn(&mut State, &str)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |key: SharedString| {
            let mut s = st.borrow_mut();
            f(&mut s, key.as_str());
            report(s.reload());
            if let Some(w) = weak.upgrade() {
                refresh(&w, &s);
                if s.screen == nav::Screen::Settings {
                    show_settings(&w, &s);
                }
            }
        }
    };
    {
        let undo = act(|s, _| {
            let Some(u) = s.undo.take() else { return };
            let now = now_ms();
            let r = match u.action {
                UndoAction::Delete(EntityKind::Class) => s.db.restore_class(&u.id, now),
                UndoAction::Delete(EntityKind::Task) => s.db.restore_task(&u.id, now),
                UndoAction::Delete(EntityKind::Note) => s.db.restore_note(&u.id, now),
                UndoAction::Delete(EntityKind::Grade) => s.db.restore_grade(&u.id, now),
                UndoAction::Complete => s.db.set_task_done(&u.id, false, now).map(|_| ()),
            };
            report(r);
        });
        window.on_undo(move || undo(SharedString::new()));
    }
    {
        let dismiss = act(|s, _| s.undo = None);
        window.on_dismiss_undo(move || dismiss(SharedString::new()));
    }
    window.on_trash_restore(act(|s, key| {
        let now = now_ms();
        match trash::parse_key(key) {
            Some((EntityKind::Class, id)) => report(s.db.restore_class(id, now)),
            Some((EntityKind::Task, id)) => report(s.db.restore_task(id, now)),
            Some((EntityKind::Note, id)) => report(s.db.restore_note(id, now)),
            Some((EntityKind::Grade, id)) => report(s.db.restore_grade(id, now)),
            None => {}
        }
    }));
    window.on_trash_purge(act(|s, key| match trash::parse_key(key) {
        Some((EntityKind::Class, id)) => report(s.db.purge_class(id)),
        Some((EntityKind::Task, id)) => report(s.db.purge_task(id)),
        Some((EntityKind::Note, id)) => report(s.db.purge_note(id)),
        Some((EntityKind::Grade, id)) => report(s.db.purge_grade(id)),
        None => {}
    }));
    {
        let empty = act(|s, _| {
            // Purging a class takes the tasks that went with it.
            let rows = trash::rows(&s.classes, &s.tasks, &s.grades, now_ms());
            for r in rows.iter().filter(|r| r.can_restore) {
                match trash::parse_key(&r.key) {
                    Some((EntityKind::Class, id)) => report(s.db.purge_class(id)),
                    Some((EntityKind::Task, id)) => report(s.db.purge_task(id)),
                    Some((EntityKind::Note, id)) => report(s.db.purge_note(id)),
                    Some((EntityKind::Grade, id)) => report(s.db.purge_grade(id)),
                    None => {}
                }
            }
            for n in s.notes.iter().filter(|n| n.deleted_at.is_some()) {
                report(s.db.purge_note(&n.id));
            }
            s.undo = None;
        });
        window.on_trash_empty(move || empty(SharedString::new()));
    }
}

fn show_grade_editor(w: &AppWindow, s: &State) {
    w.set_grade_editor(grades::editor_data(&s.grade_editor, &s.classes, &s.grades));
}

/// The grade sheet: every change redraws it, so the budget, the extra-credit
/// note and Save follow the typing. A bound field keeps its own text (and
/// caret); only buttons that change a field make the sheet re-read it.
fn wire_grade_editor(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let with = {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |f: &dyn Fn(&mut State)| {
            let mut s = st.borrow_mut();
            f(&mut s);
            if let Some(w) = weak.upgrade() {
                show_grade_editor(&w, &s);
            }
        }
    };
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_edit_grade(move |id| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let Some(g) = s.grades.iter().find(|g| g.id == id.as_str()).cloned() else {
                return;
            };
            s.grade_editor = grades::Editor::edit(&g);
            show_grade_editor(&w, &s);
            s.sheet = nav::Sheet::GradeEditor;
            show_place(&w, &s);
        });
    }
    {
        let with = with.clone();
        window.on_grade_field(move |f, t| with(&|s| s.grade_editor.set_text(&f, &t)));
    }
    {
        let with = with.clone();
        window.on_grade_kind(move |k| with(&|s| s.grade_editor.tap_kind(&k)));
    }
    {
        let with = with.clone();
        window.on_grade_class(move |id| with(&|s| s.grade_editor.draft.class_id = id.to_string()));
    }
    {
        let with = with.clone();
        window.on_grade_fill(move || {
            with(&|s| {
                let grades = s.grades.clone();
                s.grade_editor.fill_weight(&grades);
            })
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_grade_save(move |another| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let Some(grade) = grades::built(&s.grade_editor, &s.classes, &s.grades, &new_id()) else {
                return;
            };
            let left_before = grades::left_in(&s.grades, &grade.class_id);
            report(s.db.save_grade(&grade, now_ms()));
            report(s.reload());
            if another {
                grades::ready_for_another(&mut s.grade_editor, left_before);
            } else {
                s.sheet = nav::Sheet::None;
                // Land on the class the grade went to.
                s.grade_pick = Some(grade.class_id);
                show_place(&w, &s);
            }
            show_grade_editor(&w, &s);
            refresh(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_grade_delete(move || {
            let Some(w) = weak.upgrade() else { return };
            let undo = {
                let mut s = st.borrow_mut();
                let Some(id) = s.grade_editor.editing.clone() else {
                    return;
                };
                let at = now_ms();
                let label = grades::deleted_label(s.grades.iter().find(|g| g.id == id));
                report(s.db.delete_grade(&id, at));
                report(s.reload());
                s.sheet = nav::Sheet::None;
                show_place(&w, &s);
                PendingUndo {
                    action: UndoAction::Delete(EntityKind::Grade),
                    id,
                    label,
                    at,
                }
            };
            offer_undo(&w, &st, undo);
        });
    }
}

/// The Grades screen: pick a class, tap a goal, bin a grade.
fn wire_grades(window: &AppWindow, state: &Rc<RefCell<State>>) {
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_grades_add(move || {
            if let Some(w) = weak.upgrade() {
                run_command(&w, &mut st.borrow_mut(), nav::Command::NewGrade);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_grades_report(move || {
            let Some(w) = weak.upgrade() else { return };
            let s = st.borrow_mut();
            let note = match grades::save_report(&s.classes, &s.grades, &s.profile, now().date()) {
                Ok(None) => return,
                Ok(Some(path)) => format!("Report saved to {}.", path.display()),
                Err(e) => e,
            };
            w.set_grades_report_note(note.into());
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_grades_select(move |id| {
            let mut s = st.borrow_mut();
            s.grade_pick = Some(id.to_string());
            if let Some(w) = weak.upgrade() {
                refresh(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_grades_goal(move |min| {
            let mut s = st.borrow_mut();
            let Some(c) = grades::selected_class(&s.classes, &s.grades, s.grade_pick.as_deref()) else {
                return;
            };
            let saved = grades::after_goal_tap(&c, grades::chip_min(&s.profile, min));
            report(s.db.upsert_class(&saved, now_ms()));
            report(s.reload());
            if let Some(w) = weak.upgrade() {
                refresh(&w, &s);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_grades_delete(move |id| {
            let undo = {
                let s = st.borrow();
                let at = now_ms();
                let label = grades::deleted_label(s.grades.iter().find(|g| g.id == id.as_str()));
                report(s.db.delete_grade(&id, at));
                PendingUndo {
                    action: UndoAction::Delete(EntityKind::Grade),
                    id: id.to_string(),
                    label,
                    at,
                }
            };
            report(st.borrow_mut().reload());
            if let Some(w) = weak.upgrade() {
                offer_undo(&w, &st, undo);
            }
        });
    }
}

/// A failed write must never pass silently; the UI shows it once sync status
/// grows an error state for local failures (phase 1 follow-up).
/// The pings read marker as local time: the synced epoch-ms value, clamped
/// so a fast clock elsewhere can't hide future pings. `None` = never read.
fn pings_read_at(p: &Profile) -> Option<NaiveDateTime> {
    use chrono::TimeZone;
    let ms = classping_domain::pings::effective_pings_read_at(p.extra.get("pingsReadAt"), now_ms());
    (ms > 0)
        .then(|| Local.timestamp_millis_opt(ms).single())
        .flatten()
        .map(|d| d.naive_local())
}

fn wire_pings(window: &AppWindow, state: &Rc<RefCell<State>>) {
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_open_pings(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.sheet = nav::Sheet::Pings;
            show_place(&w, &s);
        });
    }
    {
        // A ping about a task opens it; "Biology ended" opens a new
        // assignment for that class (the web's capture prompt).
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_pings_open(move |task_id, class_id| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if task_detail::open(&w, &mut s, &task_id) {
                return;
            }
            let mut editor = tasks::Editor::new_task(classping_domain::TaskKind::Assignment, now().date());
            editor.pick("class", &class_id);
            s.task_editor = editor;
            show_task_editor(&w, &s);
            s.sheet = nav::Sheet::TaskEditor;
            show_place(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_pings_mark_read(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let mut profile = s.profile.clone();
            profile
                .extra
                .insert("pingsReadAt".into(), serde_json::json!(now_ms()));
            report(s.db.save_profile(&profile, now_ms()));
            report(s.reload());
            refresh(&w, &s);
        });
    }
    window.on_join_meeting(|url| {
        // Re-checked here, so only an http(s) meeting link reaches the OS.
        if let Some(href) = classping_domain::online::normalize_meeting_url(&url)
            && let Err(e) = SystemLinkOpener.open(&href)
        {
            eprintln!("ClassPing could not open {href}: {e}");
        }
    });
}

/// The classes the week grid draws: live and not archived (`activeClasses`).
fn active_classes(s: &State) -> Vec<ClassItem> {
    s.classes
        .iter()
        .filter(|c| !c.archived && c.deleted_at.is_none())
        .cloned()
        .collect()
}

/// Draw the week planner and, when one is open, a class's sheet.
fn show_week(w: &AppWindow, s: &State) {
    use classping_domain::week;
    let classes = active_classes(s);
    let g = week::build(&classes, &s.profile, now(), s.week_offset);
    let banner = g.banner.as_ref().filter(|_| !s.week_banner_dismissed);
    let join = g.join.as_ref().filter(|_| !s.week_banner_dismissed);
    w.set_week(WeekData {
        label: g.label.into(),
        range: g.range.into(),
        heads: model(
            g.heads
                .iter()
                .map(|h| WeekHead {
                    name: h.name.into(),
                    date: h.date.to_string().into(),
                    today: h.today,
                })
                .collect(),
        ),
        hours: model(
            g.hours
                .iter()
                .map(|h| WeekHour {
                    label: h.label.clone().into(),
                    y: h.y,
                })
                .collect(),
        ),
        height: g.height,
        blocks: model(
            g.blocks
                .iter()
                .map(|b| WeekBlock {
                    key: b.key.clone().into(),
                    column: b.column as i32,
                    short: b.short.clone().into(),
                    time: b.time.clone().into(),
                    top: b.top,
                    height: b.height,
                    color: b.color as i32,
                    label: b.label.clone().into(),
                    live: b.live,
                })
                .collect(),
        ),
        has_now: g.now_y.is_some(),
        now_y: g.now_y.unwrap_or(0.0),
        out_of_term: g.out_of_term.clone().unwrap_or_default().into(),
        unscheduled: model(
            g.unscheduled
                .iter()
                .map(|(id, name)| WeekChip {
                    id: id.clone().into(),
                    name: name.clone().into(),
                })
                .collect(),
        ),
        banner_title: banner.map(|b| b.title.clone()).unwrap_or_default().into(),
        banner_detail: banner.map(|b| b.detail.clone()).unwrap_or_default().into(),
        // Dismissing the banner hides Join too, as on the web.
        join_name: join.map(|j| j.name.clone()).unwrap_or_default().into(),
        join_status: join.map(|j| j.status.clone()).unwrap_or_default().into(),
        join_url: join.map(|j| j.url.clone()).unwrap_or_default().into(),
        join_label: join.map(|j| j.label.clone()).unwrap_or_default().into(),
    });
    let detail = s
        .class_detail
        .as_ref()
        .and_then(|(key, col)| week::class_detail(&classes, key, *col, &g.dates, now()));
    if let Some(d) = detail {
        w.set_class_detail(ClassDetailData {
            class_id: d.class_id.into(),
            initials: classping_domain::initials::class_initials(&d.name).into(),
            name: d.name.into(),
            short: d.short.into(),
            color: d.color as i32,
            day_line: d.day_line.into(),
            rows: model(
                d.rows
                    .into_iter()
                    .map(|r| DetailLine {
                        label: r.label.into(),
                        value: r.value.into(),
                        hint: r.hint.into(),
                        muted: r.muted,
                    })
                    .collect(),
            ),
            note: d.note.unwrap_or_default().into(),
            meeting_url: d.meeting_url.unwrap_or_default().into(),
            join_open: d.join_open,
            join_label: d.join_label.into(),
        });
    }
}

fn wire_week(window: &AppWindow, state: &Rc<RefCell<State>>) {
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_week_step(move |step| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.week_offset += i64::from(step);
            show_week(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_week_open(move |key, col| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.class_detail = Some((key.to_string(), usize::try_from(col).unwrap_or(0)));
            s.sheet = nav::Sheet::ClassDetail;
            show_week(&w, &s);
            show_place(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_week_dismiss_banner(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.week_banner_dismissed = true;
            show_week(&w, &s);
        });
    }
}

/// Draw the study sheet from the timer at this moment.
fn show_study(w: &AppWindow, s: &State) {
    let Some(run) = &s.study else { return };
    let v = study::sheet_view(run, now_ms());
    let ints = |v: Vec<i32>| model(v);
    w.set_study(StudyData {
        phase: v.phase.into(),
        pomodoro: v.pomodoro,
        eyebrow: v.eyebrow.into(),
        title: v.title.into(),
        presets: ints(v.presets),
        minutes: v.minutes,
        minutes_text: v.minutes_text.into(),
        focus: v.focus,
        rounds: v.rounds,
        round_choices: ints(v.round_choices),
        summary: v.summary.into(),
        start_label: v.start_label.into(),
        clock: v.clock.into(),
        caption: v.caption.into(),
        ring: v.ring.into(),
        is_break: v.is_break,
        dots: ints(v.dots),
        done_line: v.done_line.into(),
        can_finish: v.can_finish,
        toggle_label: v.toggle_label.into(),
        zen: v.zen,
        zen_heading: v.zen_heading.into(),
        sounds: model(
            std::iter::once(SoundRow {
                id: SharedString::new(),
                label: "Silent".into(),
                hint: SharedString::new(),
            })
            .chain(
                classping_domain::ambient::Ambience::ALL
                    .into_iter()
                    .map(|a| SoundRow {
                        id: a.id().into(),
                        label: a.label().into(),
                        hint: a.hint().into(),
                    }),
            )
            .collect(),
        ),
        progress: v.progress,
        sound: s.sound.picked.map_or("", |a| a.id()).into(),
        sound_error: s.sound.error.clone().into(),
    });
}

/// Run the half-second clock only while a block is running, so an idle
/// sheet (or no sheet) never wakes the CPU; and keep the sound in step.
fn sync_study_clock(s: &mut State) {
    s.sound.sync(s.study.as_ref().map(|r| r.timer.phase));
    let running = s
        .study
        .as_ref()
        .is_some_and(|r| r.timer.phase == classping_domain::study::Phase::Running);
    if running && !s.study_clock.running() {
        s.study_clock.restart();
    } else if !running && s.study_clock.running() {
        s.study_clock.stop();
    }
}

/// Esc or Close on the study sheet. Focus mode goes first; then the sheet
/// closes back to the task it was opened from. Closing mid-block drops that
/// block, as on the web: only finished focus blocks are recorded.
fn close_study(w: &AppWindow, s: &mut State) {
    let leave = s.study.as_mut().is_none_or(|r| r.timer.escape());
    if !leave {
        show_study(w, s);
        return;
    }
    let task = s.study.take().map(|run| run.task_id);
    sync_study_clock(s);
    // Back to the sheet the timer was opened from.
    let detail = s.task_detail.as_ref().map(|o| o.id.clone());
    if let Some(id) = detail.filter(|id| task.as_ref() == Some(id))
        && task_detail::open(w, s, &id)
    {
        return;
    }
    s.sheet = nav::Sheet::TaskEditor;
    show_task_editor(w, s);
    show_place(w, s);
}

fn wire_study(window: &AppWindow, state: &Rc<RefCell<State>>) {
    {
        // The clock: one tick reads the time, lets the timer move on if the
        // block ended, and records a finished focus block straight away, so
        // stopping later can't lose it.
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        let tick = move || {
            let Some(w) = weak.upgrade() else { return };
            // The block's end is read from the clock, so a skipped tick only
            // delays the redraw.
            if state_busy(&st) {
                return;
            }
            let mut s = st.borrow_mut();
            let at = now_ms();
            let advance = s.study.as_mut().and_then(|r| {
                let title = r.title.clone();
                r.timer.tick(at, &title)
            });
            if let Some(advance) = advance {
                // The web's notification: a block ended, with the window
                // anywhere. Off the UI thread, as showing one can block.
                let notifier = Arc::clone(&s.notifier);
                let notice = classping_integrations::Notice {
                    title: advance.title.clone(),
                    body: advance.body.clone(),
                };
                std::thread::spawn(move || {
                    if let Err(error) = notifier.notify(notice) {
                        eprintln!("could not show the block's end: {error}");
                    }
                });
                let record = s.study.as_ref().and_then(|r| r.record(&advance, new_id(), at));
                if let Some(session) = record {
                    report(s.db.add_study_session(&session));
                    report(s.reload());
                }
                sync_study_clock(&mut s);
            }
            show_study(&w, &s);
        };
        let s = state.borrow();
        s.study_clock
            .start(TimerMode::Repeated, Duration::from_millis(500), tick);
        s.study_clock.stop();
    }
    // Every tap: change the timer, keep the clock in step, redraw.
    let act = |f: fn(&mut classping_domain::study::Timer, i64)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(run) = s.study.as_mut() {
                f(&mut run.timer, now_ms());
            }
            sync_study_clock(&mut s);
            show_study(&w, &s);
        }
    };
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_task_study(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let Some(task) = s
                .task_editor
                .editing
                .as_ref()
                .and_then(|id| s.tasks.iter().find(|t| &t.id == id))
            else {
                return;
            };
            s.study = Some(study::Run::open(task));
            s.sheet = nav::Sheet::Study;
            show_study(&w, &s);
            show_place(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_detail_study(move || {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let open = s.task_detail.as_ref().map(|o| o.id.clone());
            let Some(task) = open.and_then(|id| s.tasks.iter().find(|t| t.id == id)) else {
                return;
            };
            s.study = Some(study::Run::open(task));
            s.sheet = nav::Sheet::Study;
            show_study(&w, &s);
            show_place(&w, &s);
        });
    }
    window.on_study_start(act(|t, now| t.start(now)));
    window.on_study_toggle(act(|t, now| t.toggle(now)));
    window.on_study_stop(act(|t, _| t.reset()));
    window.on_study_again(act(|t, _| t.reset()));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_study_sound(move |id| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.sound.picked = classping_domain::ambient::Ambience::parse(&id);
            s.sound.error.clear();
            show_study(&w, &s);
        });
    }
    // A pick in setup: change the choice and redraw (no clock involved).
    let pick = |f: fn(&mut classping_domain::study::Timer, i32)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |n: i32| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(run) = s.study.as_mut() {
                f(&mut run.timer, n);
            }
            show_study(&w, &s);
        }
    };
    let mode = pick(|t, pomodoro| {
        use classping_domain::study::StudyMode;
        t.mode = if pomodoro != 0 {
            StudyMode::Pomodoro
        } else {
            StudyMode::Timer
        };
    });
    window.on_study_mode(move |pomodoro| mode(i32::from(pomodoro)));
    // Slint ints are i32; the picks are always small and positive.
    window.on_study_minutes(pick(|t, m| t.set_minutes(u32::try_from(m).unwrap_or(1))));
    window.on_study_focus(pick(|t, m| t.set_focus(u32::try_from(m).unwrap_or(1))));
    window.on_study_rounds(pick(|t, r| t.set_rounds(u32::try_from(r).unwrap_or(1))));
    {
        // Typing: keep the draft, but don't redraw under the caret.
        let st = Rc::clone(state);
        window.on_study_type(move |text| {
            if let Some(run) = st.borrow_mut().study.as_mut() {
                run.timer.type_minutes(&text);
            }
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_study_zen(move |on| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(run) = s.study.as_mut() {
                run.timer.zen = on;
            }
            show_study(&w, &s);
        });
    }
    {
        // "Mark it done": tick the task off, close the timer, offer Undo.
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        window.on_study_finish(move || {
            let Some(w) = weak.upgrade() else { return };
            let undo = {
                let mut s = st.borrow_mut();
                let Some(run) = s.study.take() else { return };
                sync_study_clock(&mut s);
                complete_task_now(&mut s, &run.task_id);
                s.task_detail = None;
                s.sheet = nav::Sheet::None;
                show_place(&w, &s);
                PendingUndo {
                    action: UndoAction::Complete,
                    label: format!("{} done", run.title),
                    id: run.task_id,
                    at: now_ms(),
                }
            };
            offer_undo(&w, &st, undo);
        });
    }
}

fn report<T>(r: Result<T, classping_storage::StorageError>) {
    if let Err(e) = r {
        eprintln!("ClassPing storage error: {e}");
    }
}

fn show_sync_chip(w: &AppWindow, status: &SyncStatus) {
    w.set_sync_label(status.label().into());
    w.set_sync_tone(
        match status.tone() {
            Tone::Good => "good",
            Tone::Warn => "warn",
            Tone::Danger => "danger",
        }
        .into(),
    );
}

/// Show every reminder that's due and remember it as shown.
///
/// The fired set is saved *before* anything is shown: a crash in between
/// costs at most one missed notice, never the same one twice.
fn reminder_tick(s: &State) {
    use classping_domain::reminders::{due_now, next_fired};
    let (now, at) = (now(), now_ms());
    let stored: std::collections::BTreeSet<String> =
        s.db.device_setting(FIRED_REMINDERS)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
    let mut due = due_now(&s.classes, &s.tasks, &s.profile, now, at, &stored);
    due.extend(classping_domain::follow_up::due(
        &s.tasks,
        &s.grades,
        &s.profile,
        now,
        &stored,
        &clock::to_local,
    ));
    let next = next_fired(&stored, due.iter().map(|r| r.key.as_str()), now.date(), &s.tasks);
    if next != stored {
        let raw = serde_json::to_string(&next).unwrap_or_else(|_| "[]".into());
        if let Err(error) = s.db.save_device_setting(FIRED_REMINDERS, &raw) {
            // Without a record the next tick would repeat them: show nothing.
            eprintln!("could not record reminders: {error}");
            return;
        }
    }
    if due.is_empty() {
        return;
    }
    // Showing a notice can block briefly inside the OS, so not on the UI thread.
    let notifier = Arc::clone(&s.notifier);
    std::thread::spawn(move || {
        for reminder in due {
            let notice = classping_integrations::Notice {
                title: reminder.title,
                body: reminder.body,
            };
            if let Err(error) = notifier.notify(notice) {
                eprintln!("could not show a reminder: {error}");
            }
        }
    });
}

fn sync_tick(w: &AppWindow, s: &mut State) {
    if s.sync
        .reload_needed
        .swap(false, std::sync::atomic::Ordering::SeqCst)
    {
        report(s.reload());
        profile_more::fill_name(s);
        apply_theme(w, &s.profile);
        refresh(w, s);
        if s.screen == nav::Screen::Settings {
            s.settings = settings::Form::open(&s.profile);
            show_settings(w, s);
        }
    }
    let (account, adopting, expired) = {
        let auth = s.auth.lock().unwrap_or_else(|error| error.into_inner());
        (
            auth.credential
                .as_ref()
                .map(|credential| credential.account.user_id.clone()),
            auth.needs_adoption,
            auth.expired,
        )
    };
    let Some(account) = account else { return };
    // An ended session waits for the student to sign in again; retrying would
    // only ask Clerk to refuse it again.
    if adopting
        || expired
        || s.more.deleting
        || s.scope != account
        || s.sync.should_wait(now_ms())
        || !s.sync.try_start()
    {
        return;
    }
    let kept = match s.db.kept() {
        Ok(kept) => kept,
        Err(error) => {
            s.sync.running.store(false, std::sync::atomic::Ordering::SeqCst);
            s.sync.set_status(SyncStatus::Error {
                message: Some(error.to_string()),
            });
            return;
        }
    };
    let (planner, kept) = sync_driver::planner(
        &s.classes,
        &s.tasks,
        &s.grades,
        &s.notes,
        &s.study_sessions,
        &s.profile,
        kept,
    );
    let snapshot = match s.db.sync_snapshot(&account) {
        Ok(snapshot) => sync_driver::from_storage(snapshot),
        Err(error) => {
            s.sync.running.store(false, std::sync::atomic::Ordering::SeqCst);
            s.sync.set_status(SyncStatus::Error {
                message: Some(error.to_string()),
            });
            return;
        }
    };
    let planner_version = match s.db.planner_version() {
        Ok(version) => version,
        Err(error) => {
            s.sync.running.store(false, std::sync::atomic::Ordering::SeqCst);
            s.sync.set_status(SyncStatus::Error {
                message: Some(error.to_string()),
            });
            return;
        }
    };
    let include_lists = !s.planner_on_device;
    let pending = classping_sync::engine::pending_count_scoped(&planner, &snapshot, &account, include_lists);
    // Deletions for good go up before the next refresh, which would otherwise
    // bring those rows back. The gate stands: never before this session's
    // first pull.
    let purging = include_lists
        && s.sync.is_pulled_for(&account)
        && classping_sync::engine::has_purges(&planner, &snapshot, &account);
    let pull = s.sync.needs_pull(&account, now_ms()) && !purging;
    if !pull && pending == 0 {
        s.sync.running.store(false, std::sync::atomic::Ordering::SeqCst);
        s.sync.set_status(SyncStatus::Synced);
        show_sync_chip(w, &SyncStatus::Synced);
        return;
    }
    let runtime = Arc::clone(&s.sync);
    let generation = runtime.generation();
    let path = s.db_path.clone();
    let auth = Arc::clone(&s.auth);
    let auth_after = Arc::clone(&s.auth);
    let secrets = Arc::clone(&s.secrets);
    let account_for_worker = account.clone();
    let weak = w.as_weak();
    std::thread::spawn(move || {
        if pull {
            sync_driver::pull(
                Arc::clone(&runtime),
                generation,
                &path,
                &account_for_worker,
                planner,
                kept,
                include_lists,
                planner_version,
                auth,
                secrets,
                now_ms(),
            );
        } else {
            sync_driver::push(
                Arc::clone(&runtime),
                generation,
                &path,
                &account_for_worker,
                planner,
                include_lists,
                auth,
                secrets,
                now_ms(),
            );
        }
        let result = Arc::clone(&runtime);
        let _ = weak.upgrade_in_event_loop(move |window| {
            show_sync_chip(&window, &result.status());
            // A refused refresh flips the Account card to "Sign in again".
            show_auth(
                &window,
                &auth_after.lock().unwrap_or_else(|error| error.into_inner()),
            );
        });
    });
    show_sync_chip(w, &SyncStatus::Syncing);
}

fn apply_theme(w: &AppWindow, p: &Profile) {
    let theme = w.global::<Theme>();
    theme.set_dark(p.theme == ThemeMode::Dark);
    theme.set_ocean(p.accent == Accent::Ocean);
    // The std widgets (text fields, pickers) follow the same light/dark switch.
    w.global::<Palette>()
        .set_color_scheme(if p.theme == ThemeMode::Dark {
            slint::language::ColorScheme::Dark
        } else {
            slint::language::ColorScheme::Light
        });
}

fn sync_status(s: &State) -> SyncStatus {
    let auth = s.auth.lock().unwrap_or_else(|error| error.into_inner());
    if auth.credential.is_none() || auth.needs_adoption {
        SyncStatus::Saved { pending: 0 }
    } else {
        s.sync.status()
    }
}

fn sync_detail(s: &State) -> String {
    let status = sync_status(s);
    let last = (s.scope != "anonymous")
        .then(|| s.db.sync_snapshot(&s.scope).ok()?.last_synced_at)
        .flatten()
        .and_then(|at| classping_sync::relative_time(at, now_ms()));
    let detail = status.detail(last.as_deref());
    if s.planner_on_device && s.scope != "anonymous" {
        format!("Classes, tasks, grades and notes stay here. Profile and progress sync. {detail}")
    } else {
        detail
    }
}

fn refresh(w: &AppWindow, s: &State) {
    let view = today::build(&s.classes, &s.tasks, &s.profile, now(), s.offset, &s.later);
    let status = sync_status(s);
    w.set_open_tasks(view.open_tasks as i32);
    w.set_username(s.profile.username.clone().into());
    show_sync_chip(w, &status);
    let pings = pings::build(&s.classes, &s.tasks, &s.profile, now(), pings_read_at(&s.profile));
    let mut today_data = to_slint(view, &s.profile, &w.get_today());
    today_data.bell_dot = pings.unread > 0;
    today_data.bell_label = pings.bell_label.clone().into();
    w.set_today(today_data);
    today_extras::show(w, s);
    w.set_pings_unread(i32::try_from(pings.unread).unwrap_or(0));
    w.set_pings(model(
        pings
            .rows
            .into_iter()
            .map(|r| PingRowData {
                id: r.id.into(),
                tag: r.tag.into(),
                color: r.color.map_or(-1, |c| c as i32),
                title: r.title.into(),
                detail: r.detail.into(),
                age: r.age.into(),
                unread: r.unread,
                task_id: r.task_id.unwrap_or_default().into(),
                class_id: r.class_id.into(),
            })
            .collect(),
    ));
    let (active, archived) = classes::cards(&s.classes);
    w.set_classes_active(model(active.into_iter().map(class_card).collect()));
    w.set_classes_archived(model(archived.into_iter().map(class_card).collect()));
    show_notes(w, s);
    show_week(w, s);
    let mut trash_rows: Vec<TrashRow> = trash::rows(&s.classes, &s.tasks, &s.grades, now_ms())
        .into_iter()
        .map(|r| TrashRow {
            kind: r.key.split(':').next().unwrap_or_default().into(),
            key: r.key.into(),
            title: r.title.into(),
            detail: r.detail.into(),
            can_restore: r.can_restore,
        })
        .collect();
    for n in s.notes.iter().filter(|n| n.deleted_at.is_some()) {
        let via_class = s
            .classes
            .iter()
            .any(|c| c.id == n.class_id && c.deleted_at.is_some());
        let days = classping_domain::recovery::days_until_purge(n.deleted_at.unwrap_or_default(), now_ms());
        trash_rows.push(TrashRow {
            kind: "note".into(),
            key: trash::key(EntityKind::Note, &n.id).into(),
            title: note_title(n).into(),
            detail: if via_class {
                "Note".into()
            } else {
                format!("Note · {days} days left").into()
            },
            can_restore: !via_class,
        });
    }
    w.set_trash_rows(model(trash_rows));
    show_task_list(w, s);
    if s.sheet == nav::Sheet::TaskDetail {
        task_detail::show(w, s);
    }
    w.set_grades(grades::data(
        &s.classes,
        &s.grades,
        &s.profile,
        s.grade_pick.as_deref(),
    ));
    w.set_undo_message(
        s.undo
            .as_ref()
            .map(|u| u.label.clone())
            .unwrap_or_default()
            .into(),
    );
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn task_row(t: today::TaskRow) -> TaskRow {
    TaskRow {
        id: t.id.into(),
        title: t.title.into(),
        due_text: t.due_text.into(),
        urgent: t.urgent,
        meta: t.meta.into(),
        color: t.color as i32,
        show_start: t.show_start,
    }
}

/// The notebook on show when one class, or the Inbox, is picked in Notes.
fn notes_page(s: &State) -> NotesPageData {
    let class = s.classes.iter().find(|c| c.id == s.note_filter);
    let count = s
        .notes
        .iter()
        .filter(|n| n.deleted_at.is_none() && n.class_id == s.note_filter)
        .count();
    let notes = match count {
        0 => "No notes yet".to_owned(),
        1 => "1 note".to_owned(),
        n => format!("{n} notes"),
    };
    match class {
        Some(c) => NotesPageData {
            class_id: c.id.clone().into(),
            name: c.name.clone().into(),
            initials: classping_domain::initials::class_initials(&c.name).into(),
            color: c.color.index() as i32,
            detail: format!("{} · {notes}", classping_domain::meetings::meeting_summary(c)).into(),
            live: classping_domain::home::is_live(c, &s.profile, now()),
        },
        None => NotesPageData {
            class_id: "".into(),
            name: "Inbox".into(),
            initials: "IN".into(),
            // Slate, as iOS draws Quick notes.
            color: classping_domain::SubjectColor::Slate.index() as i32,
            detail: format!("Notes without a class · {notes}").into(),
            live: false,
        },
    }
}

/// The Notes home: the class on now or next, and the latest edited notes.
fn notes_home(s: &State) -> NotesHomeData {
    use classping_domain::home::{class_up_next, recently_edited};
    let today = now().date();
    let class_of = |id: &str| s.classes.iter().find(|c| c.id == id);
    let count = |id: &str| {
        s.notes
            .iter()
            .filter(|n| n.deleted_at.is_none() && n.class_id == id)
            .count()
    };
    let up = class_up_next(&s.classes, &s.profile, now());
    let detail = up.as_ref().map(|u| {
        let notes = match count(&u.class.id) {
            0 => "No notes yet".to_owned(),
            1 => "1 note".to_owned(),
            n => format!("{n} notes"),
        };
        match u.room {
            Some(room) => format!("{room} · {notes}"),
            None => notes,
        }
    });
    NotesHomeData {
        has_up_next: up.is_some(),
        up_next_id: up.as_ref().map(|u| u.class.id.clone()).unwrap_or_default().into(),
        up_next_live: up.as_ref().is_some_and(|u| u.live),
        up_next_caps: up.as_ref().map(|u| u.caps.clone()).unwrap_or_default().into(),
        up_next_name: up
            .as_ref()
            .map(|u| u.class.name.clone())
            .unwrap_or_default()
            .into(),
        up_next_initials: up
            .as_ref()
            .map(|u| classping_domain::initials::class_initials(&u.class.name))
            .unwrap_or_default()
            .into(),
        up_next_color: up.as_ref().map_or(0, |u| u.class.color.index() as i32),
        up_next_detail: detail.unwrap_or_default().into(),
        quick: model(
            s.notes
                .iter()
                .filter(|n| n.deleted_at.is_none() && n.class_id.is_empty())
                .take(6)
                .map(|n| NoteRow {
                    id: n.id.clone().into(),
                    title: note_title(n).into(),
                    detail: "Quick note".into(),
                    preview: note_preview(&n.body, PREVIEW_CHARS).into(),
                    day: day_label(&n.date, today).into(),
                })
                .collect(),
        ),
        recent: model(
            recently_edited(&s.notes, 4)
                .into_iter()
                .map(|n| {
                    let class = class_of(&n.class_id);
                    RecentNoteRow {
                        id: n.id.clone().into(),
                        title: note_title(n).into(),
                        detail: format!(
                            "{} · {}",
                            class.map_or("Inbox", |c| c.name.as_str()),
                            day_label(&n.date, today)
                        )
                        .into(),
                        color: class.map_or(-1, |c| c.color.index() as i32),
                    }
                })
                .collect(),
        ),
    }
}

/// One Exams ahead tile: "12 days", or "Today" on the day itself.
fn exam_row(t: classping_domain::home::ExamTile) -> ExamRow {
    let (count, unit) = match t.days {
        0 => ("Today".to_owned(), ""),
        1 => ("1".to_owned(), "day"),
        n => (n.to_string(), "days"),
    };
    ExamRow {
        finals: t.task_id.is_none(),
        id: t.task_id.unwrap_or_default().into(),
        count: count.into(),
        unit: unit.into(),
        title: t.title.into(),
        detail: t.detail.into(),
        color: t.color.map_or(-1, |c| c as i32),
        progress: t.progress.map_or(-1.0, |p| p as f32),
    }
}

/// The letter in the round avatar when there's no photo: the first name's
/// initial, or "CP" before a name is set.
fn avatar_initial(p: &Profile) -> String {
    let initial: String = p
        .first_name()
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .collect();
    if initial.is_empty() { "CP".into() } else { initial }
}

/// Copy the plain view into Slint's generated types. Nothing is decided here.
/// `old` is what Today shows now: its lists are brought up to date in place,
/// so the 30-second clock never takes the keyboard off a row.
fn to_slint(v: today::TodayView, p: &Profile, old: &TodayData) -> TodayData {
    use today::{ClassState, DayNote};
    let avatar = avatar_initial(p);
    let next = v.next_class;
    let first = v.up_first;
    let status = v.status;
    TodayData {
        first_run: v.first_run,
        avatar: avatar.into(),
        greeting: v.greeting.into(),
        today_line: v.today_line.into(),
        week_label: v.week_label.into(),
        week_chip: v.week_chip.into(),
        days: rows::keep(
            &old.days,
            v.days
                .into_iter()
                .enumerate()
                .map(|(i, d)| DayCell {
                    weekday: d.weekday.into(),
                    date: d.date as i32,
                    caption: d.caption.into(),
                    has_classes: d.has_classes,
                    has_due: d.has_due,
                    dots: {
                        let dots = d.dots.into_iter().map(|c| c as i32).collect();
                        match old.days.row_data(i) {
                            Some(have) => rows::keep(&have.dots, dots),
                            None => model(dots),
                        }
                    },
                    selected: d.selected,
                    is_today: d.is_today,
                    offset: d.offset as i32,
                })
                .collect(),
        ),
        schedule_title: v.schedule_title.into(),
        schedule_aside: v.schedule_aside.into(),
        classes: rows::keep(
            &old.classes,
            v.classes
                .into_iter()
                .map(|c| ClassRow {
                    key: c.key.into(),
                    start: c.start.into(),
                    end: c.end.into(),
                    name: c.name.into(),
                    detail: c.detail.into(),
                    initials: c.initials.into(),
                    color: c.color as i32,
                    state: match c.state {
                        ClassState::Upcoming => "upcoming",
                        ClassState::Now => "now",
                        ClassState::Done => "done",
                    }
                    .into(),
                    bell: c.bell.into(),
                    class_id: c.class_id.into(),
                    days: c.days.into(),
                    time: c.time.into(),
                    room: c.room.into(),
                    teacher: c.teacher.into(),
                    note: c.note.into(),
                })
                .collect(),
        ),
        day_note: match &v.day_note {
            DayNote::None => "",
            DayNote::OutsideTerm => "outside",
            DayNote::Free(_) => "free",
            DayNote::Quiet => "quiet",
        }
        .into(),
        free_title: match v.day_note {
            DayNote::Free(t) => t.into(),
            _ => SharedString::new(),
        },
        plan_heading: v.plan_heading.into(),
        plan_subtitle: v.plan_subtitle.into(),
        tonight: rows::keep(&old.tonight, v.tonight.into_iter().map(task_row).collect()),
        has_next: next.is_some(),
        next_name: next.as_ref().map(|n| n.name.clone()).unwrap_or_default().into(),
        next_slot: next.as_ref().map(|n| n.slot.clone()).unwrap_or_default().into(),
        next_join_url: next
            .as_ref()
            .and_then(|n| n.join_url.clone())
            .unwrap_or_default()
            .into(),
        next_join_label: next
            .as_ref()
            .map(|n| n.join_label.clone())
            .unwrap_or_default()
            .into(),
        next_countdown: next.and_then(|n| n.countdown).unwrap_or_default().into(),
        // Filled in by `refresh`, which also builds the pings.
        bell_dot: false,
        bell_label: "Recent pings".into(),
        status_mood: match status.mood {
            classping_domain::home::Mood::Free => "free",
            classping_domain::home::Mood::Busy => "busy",
            classping_domain::home::Mood::Outside => "outside",
        }
        .into(),
        status_caps: status.caps.into(),
        status_title: status.title.into(),
        status_line: status.line.into(),
        has_up_first: first.is_some(),
        up_first_id: first.as_ref().map(|f| f.id.clone()).unwrap_or_default().into(),
        up_first_title: first.as_ref().map(|f| f.title.clone()).unwrap_or_default().into(),
        up_first_place: first.as_ref().map(|f| f.place.clone()).unwrap_or_default().into(),
        up_first_due: first
            .as_ref()
            .map(|f| f.due_text.clone())
            .unwrap_or_default()
            .into(),
        up_first_urgent: first.as_ref().is_some_and(|f| f.urgent),
        up_first_color: first.as_ref().map_or(1, |f| f.color as i32),
        up_first_exam: first.as_ref().is_some_and(|f| f.exam),
        up_first_exam_ahead: first.as_ref().is_some_and(|f| f.exam_ahead),
        up_first_can_later: first.as_ref().is_some_and(|f| f.can_put_off),
        coming_up: rows::keep(&old.coming_up, v.coming_up.into_iter().map(task_row).collect()),
        exams: rows::keep(&old.exams, v.exams.into_iter().map(exam_row).collect()),
        class_chips: rows::keep(
            &old.class_chips,
            v.class_chips
                .into_iter()
                .map(|c| ClassChipRow {
                    id: c.id.into(),
                    name: c.name.into(),
                    color: c.color as i32,
                })
                .collect(),
        ),
    }
}

#[cfg(test)]
mod account_scope_tests {
    use super::*;

    #[test]
    fn account_database_paths_are_siblings_and_safe() {
        let base = PathBuf::from("/tmp/classping.sqlite");
        assert_eq!(
            account_database_path(&base, "user/../two"),
            PathBuf::from("/tmp/classping-account-user____two.sqlite")
        );
    }

    #[test]
    fn account_files_do_not_inherit_anonymous_or_other_account_rows() {
        let base = std::env::temp_dir().join(format!("classping-scope-{}.sqlite", uuid::Uuid::new_v4()));
        let a = account_database_path(&base, "user_a");
        let b = account_database_path(&base, "user_b");
        let mut anonymous = Database::open(&base).unwrap();
        anonymous.import(&sample::classes()[..1], &[], 1).unwrap();
        let account_a = Database::open(&a).unwrap();
        let account_b = Database::open(&b).unwrap();
        assert_eq!(anonymous.classes().unwrap().len(), 1);
        assert!(account_a.classes().unwrap().is_empty());
        assert!(account_b.classes().unwrap().is_empty());
        drop((anonymous, account_a, account_b));
        for path in [&base, &a, &b] {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(format!("{}-wal", path.display()));
            let _ = std::fs::remove_file(format!("{}-shm", path.display()));
        }
    }
}

#[cfg(test)]
mod busy_state_tests {
    use super::*;

    #[test]
    fn busy_only_while_something_holds_the_state() {
        let state = RefCell::new(0);
        assert!(!state_busy(&state));
        // A click handler that opened a file dialog still holds the state...
        let held = state.borrow_mut();
        // ...so a timer firing inside the dialog must see it as busy.
        assert!(state_busy(&state));
        drop(held);
        // A shared borrow counts too: the waiting work may need to write.
        let read = state.borrow();
        assert!(state_busy(&state));
        drop(read);
        assert!(!state_busy(&state));
    }

    #[test]
    fn free_state_runs_the_work_at_once() {
        let state = Rc::new(RefCell::new(0));
        let ran = Rc::new(std::cell::Cell::new(false));
        let flag = Rc::clone(&ran);
        let inner = Rc::clone(&state);
        when_free(&state, move || {
            // The probe borrow is already released, so the work can borrow.
            *inner.borrow_mut() += 1;
            flag.set(true);
        });
        assert!(ran.get());
        assert_eq!(*state.borrow(), 1);
    }
}
