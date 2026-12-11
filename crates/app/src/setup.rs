//! Setting a semester up: the one-time term question, pasting a timetable
//! and starting a new term.
//!
//! Web: `TermSetupSheet.tsx`, `PasteSchedule.tsx` and `archiveTerm`; iOS
//! `TermSetupSheet`, `PasteScheduleView` and `SemesterSection`. The rules are
//! in `domain::term_setup` and `domain::paste_schedule`.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::Datelike;
use classping_domain::deadline::{month_short, parse_date};
use classping_domain::imports::TermDateSuggestion;
use classping_domain::paste_schedule::{
    Column, EXAMPLE, PasteRow, already_there, build_classes, existing_slots, parse_row, read_pasted_schedule,
    review_rows,
};
use classping_domain::term_setup;
use slint::ComponentHandle;

use crate::{
    AppWindow, Paste, PasteData, PasteRowData, State, TermSetup, TermSetupData, nav, new_id, now, now_ms,
    refresh, report, rows, settings, show_class_editor, show_place,
};

#[derive(Debug, Default, Clone)]
pub struct TermOpen {
    start: String,
    end: String,
    /// An import found a whole range: confirm it rather than ask for it.
    found: bool,
    error: String,
    /// "Save & add another" sent the question: back to the class form after.
    another: bool,
}

#[derive(Debug, Default)]
pub struct PasteOpen {
    text: String,
    rows: Vec<PasteRow>,
    group: bool,
    error: String,
}

// ── the term question ────────────────────────────────────────────────────

fn md(iso: &str) -> String {
    parse_date(iso).map_or_else(|| iso.to_owned(), |d| format!("{} {}", month_short(d), d.day()))
}

pub fn show_term(w: &AppWindow, s: &State) {
    let Some(o) = &s.term_setup else { return };
    w.global::<TermSetup>().set_data(TermSetupData {
        title: if o.found {
            "We found a term"
        } else {
            "When does your semester run?"
        }
        .into(),
        detail: if o.found {
            format!(
                "We found a term from {} to {}. Use these dates?",
                md(&o.start),
                md(&o.end)
            )
        } else {
            "Set this once to keep your timetable and grade report in the right term. You can change it later in Profile."
                .into()
        }
        .into(),
        start: o.start.clone().into(),
        end: o.end.clone().into(),
        error: o.error.clone().into(),
    });
}

/// Ask, over whatever is open. `another` goes back to the class form after.
pub fn ask_term(w: &AppWindow, s: &mut State, suggestion: Option<&TermDateSuggestion>, another: bool) {
    s.term_setup = Some(TermOpen {
        start: suggestion.map(|t| t.start.clone()).unwrap_or_default(),
        end: suggestion.and_then(|t| t.end.clone()).unwrap_or_default(),
        found: suggestion.is_some_and(|t| t.end.is_some()),
        another,
        ..TermOpen::default()
    });
    s.sheet = nav::Sheet::TermSetup;
    show_term(w, s);
    show_place(w, s);
}

/// Record the answer, however the sheet closed, and carry on.
fn finish_term(w: &AppWindow, s: &mut State, profile: classping_domain::Profile) {
    if let Err(e) = s.db.save_profile(&profile, now_ms()) {
        if let Some(o) = s.term_setup.as_mut() {
            o.error = format!("Could not save on this device: {e}");
        }
        show_term(w, s);
        return;
    }
    report(s.reload());
    let another = s.term_setup.take().is_some_and(|o| o.another);
    s.sheet = if another {
        nav::Sheet::ClassEditor
    } else {
        nav::Sheet::None
    };
    if another {
        show_class_editor(w, s);
    }
    show_place(w, s);
    refresh(w, s);
}

/// Esc, ×, the backdrop and Not now all count as "not now": asked, never again.
pub fn decline_term(w: &AppWindow, s: &mut State) {
    let next = term_setup::declined(&s.profile);
    finish_term(w, s, next);
}

// ── pasting a timetable ──────────────────────────────────────────────────

pub fn show_paste(w: &AppWindow, s: &State) {
    let Some(o) = &s.paste else { return };
    let existing = existing_slots(&s.classes);
    let list: Vec<PasteRowData> = o
        .rows
        .iter()
        .map(|r| {
            let parsed = parse_row(r);
            PasteRowData {
                name: r.get(Column::Name).into(),
                days: r.get(Column::Days).into(),
                start: r.get(Column::Start).into(),
                end: r.get(Column::End).into(),
                room: r.get(Column::Room).into(),
                instructor: r.get(Column::Instructor).into(),
                credits: r.get(Column::Credits).into(),
                selected: r.selected,
                repeated: parsed.as_ref().is_ok_and(|m| already_there(m, &existing)),
                problem: parsed.err().unwrap_or_default().into(),
            }
        })
        .collect();
    let count = o.rows.iter().filter(|r| r.selected).count();
    let blocked = o.rows.iter().any(|r| r.selected && parse_row(r).is_err());
    w.global::<Paste>().set_data(PasteData {
        text: o.text.clone().into(),
        reviewing: !o.rows.is_empty(),
        rows: rows::keep(&w.global::<Paste>().get_data().rows, list),
        group: o.group,
        count: count as i32,
        can_add: count > 0 && !blocked,
        error: if o.error.is_empty() && blocked {
            // The row itself may be scrolled out of sight.
            "A ticked row can't be read yet. Fix it, or untick it.".into()
        } else {
            o.error.clone().into()
        },
    });
}

pub fn open_paste(w: &AppWindow, s: &mut State) {
    s.paste = Some(PasteOpen {
        group: true,
        ..PasteOpen::default()
    });
    s.sheet = nav::Sheet::Paste;
    show_paste(w, s);
    show_place(w, s);
}

fn review(s: &mut State) {
    let existing = existing_slots(&s.classes);
    let Some(o) = s.paste.as_mut() else { return };
    match read_pasted_schedule(&o.text) {
        Ok(rows) => {
            o.rows = review_rows(rows, &existing);
            o.error.clear();
        }
        Err(e) => o.error = e,
    }
}

fn add_pasted(w: &AppWindow, s: &mut State) {
    let Some(o) = s.paste.as_ref() else { return };
    let built = build_classes(&o.rows, o.group, new_id);
    // Read before adding: adding is what makes the planner non-empty.
    let ask = term_setup::should_ask(&s.classes, &s.profile);
    let problem = match built {
        Err(e) => e,
        Ok(classes) if classes.is_empty() => return,
        Ok(classes) => match s.db.import(&classes, &[], now_ms()) {
            Err(e) => format!("Couldn't save on this device, so nothing was added: {e}"),
            Ok(()) => {
                report(s.reload());
                s.paste = None;
                s.sheet = nav::Sheet::None;
                show_place(w, s);
                refresh(w, s);
                if ask {
                    ask_term(w, s, None, false);
                }
                return;
            }
        },
    };
    if let Some(o) = s.paste.as_mut() {
        o.error = problem;
    }
    show_paste(w, s);
}

// ── a new term ───────────────────────────────────────────────────────────

/// Archive this term's classes under `name` and clear its dates.
pub fn archive_term(w: &AppWindow, s: &mut State, name: &str) {
    let Some((classes, profile)) = term_setup::archive_term(&s.classes, &s.profile, name) else {
        s.settings.error = "Name this term first, like Fall 2026.".into();
        return;
    };
    // One transaction: the classes and the cleared dates land together.
    let write = classping_storage::ImportWrite {
        classes: &classes,
        profile: Some(&profile),
        ..Default::default()
    };
    match s.db.apply_import(&write, now_ms()) {
        Err(e) => s.settings.error = format!("Could not archive this term: {e}"),
        Ok(()) => {
            report(s.reload());
            s.settings = settings::Form::open(&s.profile);
            s.settings.status = "Term archived, your timetable is clear.".into();
            refresh(w, s);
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
    let term = window.global::<TermSetup>();
    {
        let st = Rc::clone(state);
        term.on_field(move |field, text| {
            if let Some(o) = st.borrow_mut().term_setup.as_mut() {
                match field.as_str() {
                    "start" => o.start = text.into(),
                    _ => o.end = text.into(),
                }
            }
        });
    }
    term.on_save(act(|w, s| {
        let Some(o) = s.term_setup.as_ref() else { return };
        match term_setup::accept(&s.profile, &o.start, &o.end, now().date()) {
            Ok(profile) => finish_term(w, s, profile),
            Err(e) => {
                if let Some(o) = s.term_setup.as_mut() {
                    o.error = e;
                }
                show_term(w, s);
            }
        }
    }));
    term.on_not_now(act(decline_term));

    let paste = window.global::<Paste>();
    paste.on_open(act(open_paste));
    {
        let st = Rc::clone(state);
        paste.on_text(move |text| {
            if let Some(o) = st.borrow_mut().paste.as_mut() {
                o.text = text.into();
            }
        });
    }
    paste.on_example(act(|w, s| {
        if let Some(o) = s.paste.as_mut() {
            o.text = EXAMPLE.into();
            o.error.clear();
        }
        show_paste(w, s);
    }));
    paste.on_review(act(|w, s| {
        review(s);
        show_paste(w, s);
    }));
    paste.on_back(act(|w, s| {
        // The text stays, so a fix to the paste is one click away.
        if let Some(o) = s.paste.as_mut() {
            o.rows.clear();
            o.error.clear();
        }
        show_paste(w, s);
    }));
    paste.on_toggle_group(act(|w, s| {
        if let Some(o) = s.paste.as_mut() {
            o.group = !o.group;
            o.error.clear();
        }
        show_paste(w, s);
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        paste.on_toggle_row(move |i| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if let Some(r) = usize::try_from(i)
                .ok()
                .and_then(|i| s.paste.as_mut().and_then(|o| o.rows.get_mut(i)))
            {
                r.selected = !r.selected;
            }
            show_paste(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        paste.on_cell(move |row, column, text| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let (Ok(row), Ok(column)) = (usize::try_from(row), usize::try_from(column)) else {
                return;
            };
            let mut was_ok = false;
            let mut is_ok = false;
            if let Some(o) = s.paste.as_mut()
                && let (Some(r), Some(c)) = (o.rows.get_mut(row), Column::ALL.get(column))
            {
                was_ok = parse_row(r).is_ok();
                r.set(*c, &text);
                is_ok = parse_row(r).is_ok();
                o.error.clear();
            }
            // Redrawing rebuilds the rows and drops the keyboard focus, so
            // only when a row's verdict changes.
            if was_ok != is_ok {
                show_paste(&w, &s);
            }
        });
    }
    paste.on_add(act(add_pasted));
}

/// Dev-only: the paste sheet mid-review, for snapshots.
pub fn demo_paste(w: &AppWindow, s: &mut State) {
    open_paste(w, s);
    if let Some(o) = s.paste.as_mut() {
        o.text = format!("{EXAMPLE}\nChemistry\tMon/maybe\t9\t8\t\t\t");
    }
    review(s);
    show_paste(w, s);
}
