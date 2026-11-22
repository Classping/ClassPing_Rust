//! The open note's extra tools: saving as you type, Tidy, New page near the
//! limit, and the bell and plus that file a reminder or an assignment for the
//! note's class.
//!
//! iOS: `NoteView`, `NoteTidySheet`, `QuickTaskSheet`. The rules are in
//! `domain::notes::tidy` and `domain::quick_task`.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use classping_domain::TaskKind;
use classping_domain::deadline::parse_date;
use classping_domain::handout_study::{Kind, blocks, citation, has_pages, outline, search};
use classping_domain::notes::note_title;
use classping_domain::notes::tidy::{LineKind, line_diff, tidy_note};
use classping_domain::notes::{MAX_NOTE_CHARS, Note, editor, js_len};
use classping_domain::quick_task::{self, Mode};
use classping_domain::typed::parse_clock;
use slint::{ComponentHandle, Timer};

use crate::{
    AppWindow, DiffRow, NoteTools, NoteToolsData, State, StudyRow, model, nav, new_id, note_view, now,
    now_ms, refresh, report, save_note_draft, show_notes, show_place, when_free,
};

/// The web and iOS both save half a second after the last keystroke.
const SAVE_AFTER: Duration = Duration::from_millis(500);

#[derive(Debug, Clone)]
struct Quick {
    mode: Mode,
    class_id: String,
    class_name: String,
    title: String,
    kind: TaskKind,
    day: String,
    time: String,
}

#[derive(Default)]
pub struct Tools {
    tidy: Option<(String, String)>,
    quick: Option<Quick>,
    error: String,
    /// What's typed in the study sheet's search.
    query: String,
    /// The note's id, its text before the last Apply, and after it. Offered
    /// only until the note is changed again.
    undo: Option<(String, String, String)>,
    timer: Timer,
}

// ── saving as you type ───────────────────────────────────────────────────

fn never_written(s: &State, n: &Note) -> bool {
    n.title.trim().is_empty() && n.body.trim().is_empty() && !s.notes.iter().any(|x| x.id == n.id)
}

/// Save what's open, if it changed and can be saved. A half-typed date or a
/// full note is left for the student to fix: the footer says so.
pub fn flush(s: &mut State) {
    let Some(n) = s.note_draft.clone() else { return };
    let changed = s.notes.iter().find(|x| x.id == n.id) != Some(&n);
    if changed && !never_written(s, &n) && parse_date(&n.date).is_some() && js_len(&n.body) <= MAX_NOTE_CHARS
    {
        save_note_draft(s);
    }
}

/// Every keystroke starts the wait again, so only the last one saves.
pub fn typed(w: &AppWindow, state: &Rc<RefCell<State>>) {
    let (weak, st) = (w.as_weak(), Rc::clone(state));
    state
        .borrow()
        .note_tools
        .timer
        .start(slint::TimerMode::SingleShot, SAVE_AFTER, move || {
            let (weak, inner) = (weak.clone(), Rc::clone(&st));
            when_free(&st, move || {
                let Some(w) = weak.upgrade() else { return };
                let mut s = inner.borrow_mut();
                flush(&mut s);
                show_notes(&w, &s);
            });
        });
}

// ── drawing ──────────────────────────────────────────────────────────────

pub fn show(w: &AppWindow, s: &State) {
    let t = &s.note_tools;
    let inks = note_view::inks(w);
    let (before, after) = t.tidy.clone().unwrap_or_default();
    let tidied = tidy_note(&before);
    let changed = t.tidy.is_some() && tidied.changed;
    let budget = s.note_draft.as_ref().map(|n| editor::budget(&n.body));
    let q = t.quick.as_ref();
    let studying = s.sheet == nav::Sheet::StudyNote;
    w.global::<NoteTools>().set_data(NoteToolsData {
        tidy_changed: changed,
        tidy_summary: tidied.summary.into(),
        tidy_before: model(if changed {
            note_view::blocks(&before, &inks)
        } else {
            Vec::new()
        }),
        tidy_after: model(if changed {
            note_view::blocks(&after, &inks)
        } else {
            Vec::new()
        }),
        diff: model(if changed {
            line_diff(&before, &after)
                .into_iter()
                .map(|(kind, text)| DiffRow {
                    kind: match kind {
                        LineKind::Same => "same",
                        LineKind::Add => "add",
                        LineKind::Del => "del",
                    }
                    .into(),
                    text: text.into(),
                })
                .collect()
        } else {
            Vec::new()
        }),
        can_undo_tidy: s.note_draft.as_ref().is_some_and(|n| {
            t.undo
                .as_ref()
                .is_some_and(|(id, _, after)| *id == n.id && *after == n.body)
        }),
        near: budget.is_some_and(|b| b.near || b.full),
        reminder: q.is_some_and(|q| q.mode == Mode::Reminder),
        quick_class: q.map(|q| q.class_name.clone()).unwrap_or_default().into(),
        quick_title: q.map(|q| q.title.clone()).unwrap_or_default().into(),
        quick_kind: q.map_or("assignment", |q| q.kind.as_str()).into(),
        quick_day: q.map(|q| q.day.clone()).unwrap_or_default().into(),
        quick_time: q.map(|q| q.time.clone()).unwrap_or_default().into(),
        quick_ready: q.is_some_and(|q| quick_task::can_save(q.mode, &q.title)),
        error: t.error.clone().into(),
        can_study: s.note_draft.as_ref().is_some_and(|n| !n.body.trim().is_empty()),
        query: t.query.clone().into(),
        sections: model(if studying { sections(s) } else { Vec::new() }),
        hits: model(if studying { hits(s, &t.query) } else { Vec::new() }),
    });
}

// ── study ────────────────────────────────────────────────────────────────

fn row(
    heading: &str,
    body: String,
    answer: Option<String>,
    verified: bool,
    at: (&str, Option<usize>),
) -> StudyRow {
    let (title, page) = at;
    StudyRow {
        heading: heading.into(),
        citation: citation(&body, title, page).into(),
        body: body.into(),
        answer: answer.unwrap_or_default().into(),
        page: page.map(|p| format!("Page {p}")).unwrap_or_default().into(),
        verified,
    }
}

fn sections(s: &State) -> Vec<StudyRow> {
    let Some(n) = &s.note_draft else { return Vec::new() };
    let found = blocks(&n.body);
    let (title, paged) = (note_title(n), has_pages(&found));
    let mut shown = None;
    outline(&found)
        .into_iter()
        .map(|x| {
            // A caption over the first of each kind.
            let heading = if shown.replace(x.kind) == Some(x.kind) {
                ""
            } else {
                match x.kind {
                    Kind::Definition => "DEFINITIONS",
                    Kind::Example => "EXAMPLES",
                    Kind::Question => "QUESTIONS",
                }
            };
            // A question's citation is the sentence itself, not the blank.
            let mut r = row(
                heading,
                x.body,
                x.answer,
                x.verified,
                (&title, paged.then_some(x.page)),
            );
            r.citation = citation(&x.evidence, &title, paged.then_some(x.page)).into();
            r
        })
        .collect()
}

fn hits(s: &State, query: &str) -> Vec<StudyRow> {
    let Some(n) = &s.note_draft else { return Vec::new() };
    let found = blocks(&n.body);
    let (title, paged) = (note_title(n), has_pages(&found));
    search(&found, query)
        .into_iter()
        .map(|h| row("", h.excerpt, None, true, (&title, paged.then_some(h.page))))
        .collect()
}

pub fn open_study(w: &AppWindow, s: &mut State) {
    s.note_tools.query.clear();
    s.sheet = nav::Sheet::StudyNote;
    show(w, s);
    show_place(w, s);
}

// ── tidy ─────────────────────────────────────────────────────────────────

pub fn open_tidy(w: &AppWindow, s: &mut State) {
    let Some(n) = s.note_draft.clone() else { return };
    let tidied = tidy_note(&n.body);
    s.note_tools.tidy = Some((n.body, tidied.body));
    s.note_tools.error.clear();
    s.sheet = nav::Sheet::Tidy;
    show(w, s);
    show_place(w, s);
}

fn apply_tidy(w: &AppWindow, s: &mut State) {
    let Some((before, after)) = s.note_tools.tidy.clone() else {
        return;
    };
    let Some(n) = s.note_draft.as_mut() else { return };
    let id = n.id.clone();
    n.body = after.clone();
    save_note_draft(s);
    if s.note_error.is_empty() {
        s.note_tools.undo = Some((id, before, after));
        s.note_tools.tidy = None;
        s.sheet = nav::Sheet::None;
    } else {
        if let Some(n) = s.note_draft.as_mut() {
            n.body = before;
        }
        s.note_error.clear();
        s.note_tools.error = "Couldn't save the tidied note. Your original is unchanged.".into();
    }
    show_notes(w, s);
    show_place(w, s);
}

fn undo_tidy(w: &AppWindow, s: &mut State) {
    if let Some((id, before, _)) = s.note_tools.undo.take()
        && let Some(n) = s.note_draft.as_mut()
        && n.id == id
    {
        n.body = before;
        save_note_draft(s);
    }
    show_notes(w, s);
}

// ── a new page ───────────────────────────────────────────────────────────

/// Carry on in a new note, in the same class, day and assignment.
fn new_page(w: &AppWindow, s: &mut State) {
    flush(s);
    let Some(n) = s.note_draft.clone() else { return };
    s.note_error.clear();
    s.note_reading = false;
    s.note_draft = Some(Note {
        id: new_id(),
        title: String::new(),
        body: String::new(),
        updated_at: now_ms(),
        deleted_at: None,
        ..n
    });
    show_notes(w, s);
}

// ── the bell and the plus ────────────────────────────────────────────────

pub fn open_quick(w: &AppWindow, s: &mut State, reminder: bool) {
    let Some(n) = s.note_draft.as_ref() else { return };
    let mode = if reminder {
        Mode::Reminder
    } else {
        Mode::Assignment
    };
    let class = s.classes.iter().find(|c| c.id == n.class_id);
    s.note_tools.quick = Some(Quick {
        mode,
        class_id: class.map(|c| c.id.clone()).unwrap_or_default(),
        class_name: class.map_or_else(|| "Quick note".into(), |c| c.name.clone()),
        title: String::new(),
        kind: TaskKind::Assignment,
        day: quick_task::starting_day(mode, now().date()).to_string(),
        time: String::new(),
    });
    s.note_tools.error.clear();
    s.sheet = nav::Sheet::QuickTask;
    show(w, s);
    show_place(w, s);
}

fn quick_add(w: &AppWindow, s: &mut State) {
    let Some(q) = s.note_tools.quick.clone() else {
        return;
    };
    let time = q.time.trim();
    let clock = parse_clock(time)
        .and_then(|m| chrono::NaiveTime::from_hms_opt(u32::from(m) / 60, u32::from(m) % 60, 0));
    let built = match parse_date(&q.day) {
        None => Err("Enter a real date as YYYY-MM-DD.".to_owned()),
        Some(_) if !time.is_empty() && clock.is_none() => Err("Use a time like 5:00 PM or 17:00.".into()),
        Some(day) => Ok(quick_task::build(
            q.mode,
            &q.title,
            &q.class_id,
            &q.class_name,
            q.kind,
            day,
            clock,
            new_id(),
        )),
    };
    let saved = built.and_then(|t| {
        s.db.upsert_task(&t, now_ms())
            .map_err(|e| format!("Couldn't save on this device: {e}"))
    });
    match saved {
        Err(e) => {
            s.note_tools.error = e;
            show(w, s);
        }
        Ok(()) => {
            s.note_tools.quick = None;
            s.sheet = nav::Sheet::None;
            report(s.reload());
            show_place(w, s);
            refresh(w, s);
            show(w, s);
        }
    }
}

// ── wiring ───────────────────────────────────────────────────────────────

pub fn wire(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let act = |f: fn(&AppWindow, &mut State)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            if let Some(w) = weak.upgrade() {
                f(&w, &mut st.borrow_mut());
            }
        }
    };
    let g = window.global::<NoteTools>();
    g.on_tidy(act(open_tidy));
    g.on_apply_tidy(act(apply_tidy));
    g.on_undo_tidy(act(undo_tidy));
    g.on_new_page(act(new_page));
    g.on_quick(
        // `false` is the plus, `true` the bell.
        {
            let (weak, st) = (window.as_weak(), Rc::clone(state));
            move |reminder| {
                if let Some(w) = weak.upgrade() {
                    open_quick(&w, &mut st.borrow_mut(), reminder);
                }
            }
        },
    );
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_quick_field(move |field, text| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let Some(q) = s.note_tools.quick.as_mut() else {
                return;
            };
            match field.as_str() {
                "title" => q.title = text.into(),
                "day" => q.day = text.into(),
                "time" => q.time = text.into(),
                _ => {
                    q.kind = quick_task::TYPES
                        .into_iter()
                        .find(|k| k.as_str() == text.as_str())
                        .unwrap_or(q.kind)
                }
            }
            show(&w, &s);
        });
    }
    g.on_quick_add(act(quick_add));
    {
        // The tidy preview's links open as the note's own do.
        let weak = window.as_weak();
        g.on_open_link(move |url| {
            if let Some(w) = weak.upgrade() {
                w.invoke_note_open_link(url);
            }
        });
    }
    g.on_study(act(open_study));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_study_search(move |text| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.note_tools.query = text.trim().into();
            show(&w, &s);
        });
    }
}
