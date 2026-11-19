//! ClassPing for macOS and Windows.
//!
//! Startup is local only: open the SQLite file in the OS's app-data folder,
//! read the planner, draw Today. No network, no web view (RustPrep, Goal).
//! The window is Slint, compiled from `ui/` into this binary by `build.rs`.

// Release builds on Windows shouldn't open a console window next to the app.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod sample;
mod snapshot;
mod today;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use chrono::{Local, NaiveDateTime};
use classping_domain::{Accent, ClassItem, Profile, TaskItem, Theme as ThemeMode};
use classping_storage::Database;
use classping_sync::{SyncStatus, Tone};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel};

slint::include_modules!();

/// Everything the window shows, owned in one place on the UI thread.
struct State {
    db: Database,
    classes: Vec<ClassItem>,
    tasks: Vec<TaskItem>,
    profile: Profile,
    /// The day the week strip has selected, in days from today.
    offset: i64,
}

impl State {
    fn reload(&mut self) -> Result<(), classping_storage::StorageError> {
        self.classes = self.db.classes()?;
        self.tasks = self.db.tasks()?;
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let db = Database::open(&database_path())?;
    let mut state = State {
        db,
        classes: Vec::new(),
        tasks: Vec::new(),
        profile: Profile::default(),
        offset: 0,
    };
    state.reload()?;
    // `--sample` fills an empty planner with the sample week, for demos and
    // screenshots. It never touches a planner that already has classes.
    if std::env::args().any(|a| a == "--sample") && state.classes.is_empty() {
        state
            .db
            .import(&sample::classes(), &sample::tasks(now().date()), now_ms())?;
        state.reload()?;
    }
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
    // Dev-only: open on another screen (0 Today … 4 About) for snapshots.
    if let Some(n) = std::env::var("CLASSPING_SCREEN")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        window.set_screen(n);
    }
    apply_theme(&window, &state.borrow().profile);
    refresh(&window, &state.borrow());
    wire_callbacks(&window, &state);

    // Keep the countdowns and "Now" badges honest while the window is open.
    let clock = Timer::default();
    let (weak, st) = (window.as_weak(), Rc::clone(&state));
    clock.start(TimerMode::Repeated, Duration::from_secs(30), move || {
        if let Some(w) = weak.upgrade() {
            refresh(&w, &st.borrow());
        }
    });

    if let Some(path) = std::env::var_os("CLASSPING_SNAPSHOT") {
        let weak = window.as_weak();
        Timer::single_shot(Duration::from_millis(1500), move || {
            if let Some(w) = weak.upgrade() {
                if let Err(e) = snapshot::save(w.window(), std::path::Path::new(&path)) {
                    eprintln!("snapshot failed: {e}");
                }
                let _ = w.hide();
            }
        });
    }

    window.run()?;
    Ok(())
}

fn wire_callbacks(window: &AppWindow, state: &Rc<RefCell<State>>) {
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
    window.on_add_sample(on(|w, s| {
        let today = now().date();
        if let Err(e) = s.db.import(&sample::classes(), &sample::tasks(today), now_ms()) {
            eprintln!("sample week not saved: {e}");
        }
        report(s.reload());
        w.set_screen(0);
    }));
    window.on_toggle_theme(on(|w, s| {
        s.profile.theme = match s.profile.theme {
            ThemeMode::Light => ThemeMode::Dark,
            ThemeMode::Dark => ThemeMode::Light,
        };
        report(s.db.save_profile(&s.profile, now_ms()));
        apply_theme(w, &s.profile);
    }));
    window.on_toggle_accent(on(|w, s| {
        s.profile.accent = match s.profile.accent {
            Accent::Pink => Accent::Ocean,
            Accent::Ocean => Accent::Pink,
        };
        report(s.db.save_profile(&s.profile, now_ms()));
        apply_theme(w, &s.profile);
    }));
}

/// Celebrate first, then complete: the button says "Done!" and the card fades,
/// and only then is the task saved as done (the web's useTickCelebration).
fn tick(weak: &slint::Weak<AppWindow>, state: &Rc<RefCell<State>>, id: String) {
    let Some(w) = weak.upgrade() else { return };
    w.set_celebrating_id(id.clone().into());
    let (weak, st) = (weak.clone(), Rc::clone(state));
    Timer::single_shot(Duration::from_millis(650), move || {
        {
            let mut s = st.borrow_mut();
            report(s.db.set_task_done(&id, true, now_ms()).map(|_| ()));
            report(s.reload());
        }
        if let Some(w) = weak.upgrade() {
            w.set_celebrating_id(SharedString::new());
            refresh(&w, &st.borrow());
        }
    });
}

/// A failed write must never pass silently; the UI shows it once sync status
/// grows an error state for local failures (phase 1 follow-up).
fn report<T>(r: Result<T, classping_storage::StorageError>) {
    if let Err(e) = r {
        eprintln!("ClassPing storage error: {e}");
    }
}

fn apply_theme(w: &AppWindow, p: &Profile) {
    let theme = w.global::<Theme>();
    theme.set_dark(p.theme == ThemeMode::Dark);
    theme.set_ocean(p.accent == Accent::Ocean);
}

fn refresh(w: &AppWindow, s: &State) {
    let view = today::build(&s.classes, &s.tasks, &s.profile, now(), s.offset);
    let status = SyncStatus::Saved { pending: 0 };
    w.set_open_tasks(view.open_tasks as i32);
    w.set_username(s.profile.username.clone().into());
    w.set_sync_label(status.label().into());
    w.set_sync_tone(
        match status.tone() {
            Tone::Good => "good",
            Tone::Warn => "warn",
            Tone::Danger => "danger",
        }
        .into(),
    );
    w.set_today(to_slint(view, &s.profile));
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

/// Copy the plain view into Slint's generated types. Nothing is decided here.
fn to_slint(v: today::TodayView, p: &Profile) -> TodayData {
    use today::{ClassState, DayNote};
    let avatar: String = p
        .first_name()
        .chars()
        .take(1)
        .flat_map(char::to_uppercase)
        .collect();
    let next = v.next_class;
    let hero = v.hero;
    TodayData {
        first_run: v.first_run,
        avatar: if avatar.is_empty() {
            "CP".into()
        } else {
            avatar.into()
        },
        greeting: v.greeting.into(),
        today_line: v.today_line.into(),
        just_ended: v.just_ended.unwrap_or_default().into(),
        week_label: v.week_label.into(),
        week_chip: v.week_chip.into(),
        days: model(
            v.days
                .into_iter()
                .map(|d| DayCell {
                    weekday: d.weekday.into(),
                    date: d.date as i32,
                    caption: d.caption.into(),
                    has_classes: d.has_classes,
                    has_due: d.has_due,
                    selected: d.selected,
                    is_today: d.is_today,
                    offset: d.offset as i32,
                })
                .collect(),
        ),
        schedule_title: v.schedule_title.into(),
        schedule_aside: v.schedule_aside.into(),
        classes: model(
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
        tonight: model(v.tonight.into_iter().map(task_row).collect()),
        has_next: next.is_some(),
        next_name: next.as_ref().map(|n| n.name.clone()).unwrap_or_default().into(),
        next_slot: next.as_ref().map(|n| n.slot.clone()).unwrap_or_default().into(),
        next_countdown: next.and_then(|n| n.countdown).unwrap_or_default().into(),
        has_hero: hero.is_some(),
        hero_id: hero.as_ref().map(|h| h.id.clone()).unwrap_or_default().into(),
        hero_title: hero.as_ref().map(|h| h.title.clone()).unwrap_or_default().into(),
        hero_meta: hero.as_ref().map(|h| h.meta.clone()).unwrap_or_default().into(),
        hero_due: hero.map(|h| h.due).unwrap_or_default().into(),
        attention_days: i32::from(v.attention_days),
        coming_up: model(v.coming_up.into_iter().map(task_row).collect()),
        finals_days: v
            .finals
            .days
            .map_or_else(|| "–".to_string(), |d| d.to_string())
            .into(),
        finals_title: v.finals.title.into(),
        finals_subtitle: v.finals.subtitle.into(),
        finals_progress: v.finals.progress.map_or(-1.0, |p| p as f32),
    }
}
