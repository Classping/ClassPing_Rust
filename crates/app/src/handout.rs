//! Importing a handout: a syllabus's text (pasted, or read from a PDF or text
//! file) becomes tasks, a note and the class's format, after a review.
//!
//! Web `HandoutImport.tsx`; iOS `HandoutWorkflow`. The rules are in
//! `domain::handout`. Scans and photos need OCR, which the desktop hasn't.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use classping_domain::deadline::{format_time, parse_date};
use classping_domain::handout::{Analysis, Candidate, Page, analyze, plan_import};
use classping_domain::notes::{MAX_NOTES, fits_budget, js_len};
use classping_storage::ImportWrite;
use slint::ComponentHandle;

use crate::{
    AppWindow, Choice, Handout, HandoutData, HandoutRow, State, active_classes, nav, new_id, now, now_ms,
    pdf, refresh, report, rows, show_place, when_free,
};

const MAX_TEXT_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone)]
struct Row {
    found: Candidate,
    on: bool,
    due: String,
}

pub type Inbox = Arc<Mutex<Option<(u64, Result<Vec<Page>, String>)>>>;

#[derive(Debug, Default)]
pub struct Open {
    text: String,
    /// Titles the note: the file's name, or "Handout".
    name: String,
    pages: Vec<Page>,
    rows: Vec<Row>,
    reviewing: bool,
    class_id: String,
    format: String,
    detected: bool,
    busy: bool,
    error: String,
}

pub fn show(w: &AppWindow, s: &State) {
    let Some(o) = &s.handout else { return };
    let chosen = o.rows.iter().filter(|r| r.on).count();
    let mut classes = vec![Choice {
        id: "".into(),
        label: "No class".into(),
    }];
    classes.extend(active_classes(s).into_iter().map(|c| Choice {
        id: c.id.into(),
        label: c.name.into(),
    }));
    // A tick redraws the rows in place, so none of them flashes or loses focus.
    let old = w.global::<Handout>().get_data();
    w.global::<Handout>().set_data(HandoutData {
        text: o.text.clone().into(),
        name: o.name.clone().into(),
        reviewing: o.reviewing,
        busy: o.busy,
        classes: rows::keep(&old.classes, classes),
        class_id: o.class_id.clone().into(),
        format: o.format.clone().into(),
        format_hint: if o.class_id.is_empty() {
            "Choose a class to save its format."
        } else if o.format.is_empty() {
            "ClassPing couldn't confirm the format. Choose one now or edit the class later."
        } else if o.detected {
            "Detected from the handout. Change it if the handout is unclear."
        } else {
            "You can change this later in Edit Class."
        }
        .into(),
        found: match o.rows.len() {
            0 => "No dated work was found. The text can still be saved as a note.".into(),
            1 => "Found 1 item".into(),
            n => format!("Found {n} items").into(),
        },
        rows: rows::keep(
            &old.rows,
            o.rows
                .iter()
                .map(|r| HandoutRow {
                    title: r.found.title.clone().into(),
                    kind: match r.found.kind {
                        classping_domain::TaskKind::Exam => "Exam",
                        classping_domain::TaskKind::Quiz => "Quiz",
                        _ => "Assignment",
                    }
                    .into(),
                    due: r.due.clone().into(),
                    time: r
                        .found
                        .due_time
                        .map(|t| format!("at {}", format_time(t)))
                        .unwrap_or_default()
                        .into(),
                    source: format!("Page {}: “{}”", r.found.page, r.found.source).into(),
                    needs_date: r.found.needs_review,
                    on: r.on,
                })
                .collect(),
        ),
        save_label: if chosen == 0 {
            "Save note".into()
        } else {
            format!("Save {chosen} + note").into()
        },
        error: o.error.clone().into(),
    });
}

pub fn open(w: &AppWindow, s: &mut State) {
    s.handout = Some(Open {
        // The notebook on show is the likeliest class.
        class_id: if s.note_filter == "*" {
            String::new()
        } else {
            s.note_filter.clone()
        },
        ..Open::default()
    });
    s.sheet = nav::Sheet::Handout;
    show(w, s);
    show_place(w, s);
}

fn review(s: &mut State, pages: Vec<Page>) {
    let Analysis { tasks, format } = analyze(&pages, now().date());
    let Some(o) = s.handout.as_mut() else { return };
    o.rows = tasks
        .into_iter()
        .map(|found| Row {
            due: found.due.map(|d| d.to_string()).unwrap_or_default(),
            found,
            on: true,
        })
        .collect();
    o.pages = pages;
    o.format = format.unwrap_or_default().into();
    o.detected = format.is_some();
    o.reviewing = true;
    o.error.clear();
}

fn review_text(s: &mut State) {
    let Some(o) = s.handout.as_mut() else { return };
    let text = o.text.trim().to_owned();
    if text.is_empty() {
        o.error = "Paste the handout's text first, or open a file.".into();
        return;
    }
    if o.name.is_empty() {
        o.name = "Handout".into();
    }
    review(s, vec![Page { page: 1, text }]);
}

fn read_text(path: &Path) -> Result<Vec<Page>, String> {
    let size = std::fs::metadata(path)
        .map_err(|e| format!("Could not open the file: {e}"))?
        .len();
    if size > MAX_TEXT_BYTES {
        return Err("That file is too large to be a handout.".into());
    }
    let bytes = std::fs::read(path).map_err(|e| format!("Could not open the file: {e}"))?;
    let text = String::from_utf8_lossy(&bytes).trim().to_owned();
    if text.is_empty() {
        return Err("That file has no text in it.".into());
    }
    Ok(vec![Page { page: 1, text }])
}

fn choose_file(w: &AppWindow, s: &mut State) {
    let picked = rfd::FileDialog::new()
        .set_title("Import a handout")
        .add_filter("Handouts", &["pdf", "txt", "md"])
        .pick_file();
    let (Some(path), Some(o)) = (picked, s.handout.as_mut()) else {
        return;
    };
    o.name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Handout".into());
    o.error.clear();
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        o.busy = true;
        s.handout_turn += 1;
        let (turn, inbox, weak) = (s.handout_turn, Arc::clone(&s.handout_inbox), w.as_weak());
        std::thread::spawn(move || {
            let read = pdf::read(&path);
            *inbox.lock().unwrap_or_else(|e| e.into_inner()) = Some((turn, read));
            let _ = weak.upgrade_in_event_loop(|w| w.global::<Handout>().invoke_arrived());
        });
    } else {
        match read_text(&path) {
            Ok(pages) => review(s, pages),
            Err(e) => o.error = e,
        }
    }
}

fn arrived(s: &mut State) {
    let Some((turn, read)) = s.handout_inbox.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        return;
    };
    let current = s.handout_turn;
    let Some(o) = s.handout.as_mut() else { return };
    if turn != current {
        return;
    }
    o.busy = false;
    match read {
        Ok(pages) => review(s, pages),
        Err(e) => o.error = e,
    }
}

fn save(w: &AppWindow, s: &mut State) {
    let Some(o) = s.handout.as_mut() else { return };
    let mut chosen = Vec::new();
    for r in o.rows.iter().filter(|r| r.on) {
        let due = r.due.trim();
        let day = parse_date(due);
        if !due.is_empty() && day.is_none() {
            o.error = format!("“{}” needs a date like 2026-12-03, or none.", r.found.title);
            show(w, s);
            return;
        }
        if r.found.title.trim().is_empty() {
            o.error = "Give every ticked item a title, or untick it.".into();
            show(w, s);
            return;
        }
        chosen.push(Candidate {
            due: day,
            ..r.found.clone()
        });
    }
    let (class_id, format, name, pages) = (
        o.class_id.clone(),
        o.format.clone(),
        o.name.clone(),
        o.pages.clone(),
    );
    let class = s.classes.iter().find(|c| c.id == class_id);
    let plan = plan_import(
        &chosen,
        class,
        (!format.is_empty()).then_some(format.as_str()),
        &name,
        &pages,
        now().date(),
        now_ms(),
        new_id,
    );
    let notes: Vec<_> = plan.note.into_iter().collect();
    let full = notes
        .iter()
        .any(|n| s.notes.len() >= MAX_NOTES || !fits_budget(&s.notes, &n.id, js_len(&n.body)));
    if full {
        if let Some(o) = s.handout.as_mut() {
            o.error = "There's no room left for another note. Delete one first, then save again.".into();
        }
        show(w, s);
        return;
    }
    let classes: Vec<_> = plan.class.into_iter().collect();
    // One transaction, so a failure leaves nothing half imported.
    let saved = s.db.apply_import(
        &ImportWrite {
            classes: &classes,
            tasks: &plan.tasks,
            notes: &notes,
            ..ImportWrite::default()
        },
        now_ms(),
    );
    match saved {
        Ok(()) => {
            s.handout = None;
            s.sheet = nav::Sheet::None;
            report(s.reload());
            show_place(w, s);
            refresh(w, s);
        }
        Err(e) => {
            if let Some(o) = s.handout.as_mut() {
                o.error = format!("Couldn't save on this device, so nothing was added: {e}");
            }
            show(w, s);
        }
    }
}

pub fn wire(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let act = |f: fn(&AppWindow, &mut State)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            if let Some(w) = weak.upgrade() {
                f(&w, &mut st.borrow_mut());
            }
        }
    };
    let g = window.global::<Handout>();
    g.on_open(act(open));
    {
        let st = Rc::clone(state);
        g.on_text(move |text| {
            if let Some(o) = st.borrow_mut().handout.as_mut() {
                o.text = text.into();
                // Typed text is its own handout, not the file opened before it.
                o.name.clear();
            }
        });
    }
    g.on_choose_file(act(|w, s| {
        choose_file(w, s);
        show(w, s);
    }));
    g.on_review(act(|w, s| {
        review_text(s);
        show(w, s);
    }));
    g.on_back(act(|w, s| {
        if let Some(o) = s.handout.as_mut() {
            o.reviewing = false;
            o.error.clear();
        }
        show(w, s);
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_pick(move |field, id| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(o) = s.handout.as_mut() {
                match field.as_str() {
                    "class" => o.class_id = id.into(),
                    _ => {
                        o.format = id.into();
                        o.detected = false;
                    }
                }
            }
            show(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_toggle(move |i| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(r) = row(&mut s, i) {
                r.on = !r.on;
            }
            show(&w, &s);
        });
    }
    {
        let st = Rc::clone(state);
        // Typing only records: a redraw would take the caret away.
        g.on_edit(move |i, field, text| {
            let mut s = st.borrow_mut();
            if let Some(r) = row(&mut s, i) {
                match field.as_str() {
                    "title" => r.found.title = text.into(),
                    _ => r.due = text.into(),
                }
            }
        });
    }
    g.on_save(act(save));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_arrived(move || {
            let weak = weak.clone();
            let inner = Rc::clone(&st);
            when_free(&st, move || {
                if let Some(w) = weak.upgrade() {
                    let mut s = inner.borrow_mut();
                    arrived(&mut s);
                    show(&w, &s);
                }
            });
        });
    }
}

fn row(s: &mut State, i: i32) -> Option<&mut Row> {
    let i = usize::try_from(i).ok()?;
    s.handout.as_mut()?.rows.get_mut(i)
}

/// Dev-only: the review, for snapshots.
pub fn demo(w: &AppWindow, s: &mut State) {
    open(w, s);
    let class = active_classes(s).first().map(|c| c.id.clone());
    if let Some(o) = s.handout.as_mut() {
        o.class_id = class.unwrap_or_default();
        o.text = "CS 340 Database Systems\nThis is a fully online course.\nDatabase exam due Dec 3 at 5pm.\nNormalization assignment due December 10.\nQuiz 2 on Dec 12\nSubmit the project proposal by email.".into();
        o.name = "CS340 Syllabus.pdf".into();
    }
    review_text(s);
    show(w, s);
}
