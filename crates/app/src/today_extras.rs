//! Today's quieter cards: the class that just ended, the five-day grade
//! check-in and the quote, plus the post-class prompt.
//!
//! iOS: `TodayView.justEndedBanner`, `GradeFollowUpCard`, `QuoteBanner.swift`
//! and `Screens/Prompt/PostClassPrompt.swift` (the web's `/prompt`).

use std::cell::RefCell;
use std::rc::Rc;

use chrono::NaiveDateTime;
use classping_domain::deadline::format_minutes;
use classping_domain::home::up_first;
use classping_domain::meetings::{self, Meeting, meetings_on};
use classping_domain::quotes::{normalize_quotes, quote_for, quotes_text, with_quotes};
use classping_domain::term::is_within_term;
use classping_domain::{ClassItem, Profile, TaskKind, device_fields, follow_up};
use slint::{ComponentHandle, SharedString};

use crate::{
    AppWindow, State, TodayExtras, TodayExtrasData, clock, grades, nav, now, now_ms, refresh, report,
    show_grade_editor, show_place, show_task_editor, task_detail, tasks,
};

/// What the post-class prompt is showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prompt {
    /// "Did this class come with an assignment?"
    Ask { class_id: String, name: String },
    /// "Nice, nothing to log", pointing at what's next.
    SignedOff { next: String },
    /// Opened late: no class ended recently.
    Nothing,
}

#[derive(Debug, Default)]
pub struct Open {
    pub prompt: Option<Prompt>,
    /// The class whose banner was closed with ×; a later class still shows.
    pub dismissed: Option<String>,
    /// The quote list as typed, while it's being edited.
    pub quote_draft: Option<String>,
    /// The exam no study time could be found for, so Up first can say so.
    pub no_study_time: Option<String>,
}

/// The class that ended in the last half hour, inside the term.
pub fn ended<'a>(classes: &'a [ClassItem], p: &Profile, now: NaiveDateTime) -> Option<&'a ClassItem> {
    if !is_within_term(p.term_start, p.term_end, now.date()) {
        return None;
    }
    let all = meetings::expand(classes.iter().filter(|c| c.is_active()));
    meetings::just_ended(&all, now).map(|m| m.class)
}

/// "No": say something, and point at the next class today.
fn signed_off(classes: &[ClassItem], now: NaiveDateTime) -> String {
    use chrono::Timelike;
    let all = meetings::expand(classes.iter().filter(|c| c.is_active()));
    let mins = (now.hour() * 60 + now.minute()) as u16;
    let next: Option<Meeting<'_>> = meetings_on(&all, now.date()).into_iter().find(|m| m.start > mins);
    match next {
        Some(m) => format!(
            "Enjoy {} at {}.",
            m.class.name,
            format_minutes(u32::from(m.start))
        ),
        None => "That's you done. Have a great rest of your day.".into(),
    }
}

pub fn show(w: &AppWindow, s: &State) {
    let (at, ms) = (now(), now_ms());
    let quotes = normalize_quotes(s.profile.extra.get("quotes"));
    let banner = ended(&s.classes, &s.profile, at).filter(|c| s.extras.dismissed.as_deref() != Some(&c.id));
    let ask = follow_up::next_to_ask(&s.tasks, &s.grades, at, &clock::to_local);
    let first = up_first(&s.tasks, &s.later, at)
        .filter(|f| f.exam_ahead)
        .map(|f| f.task);
    let caps = match &s.extras.prompt {
        Some(Prompt::Ask { name, .. }) => format!("{} JUST ENDED", name.to_uppercase()),
        _ => String::new(),
    };
    let (kind, title, line) = match &s.extras.prompt {
        Some(Prompt::Ask { name, .. }) => ("ask", name.clone(), String::new()),
        Some(Prompt::SignedOff { next }) => ("off", "Nice, nothing to log".into(), next.clone()),
        Some(Prompt::Nothing) => (
            "none",
            "No class just ended".into(),
            "This nudge shows up right after one of your classes finishes, so you can log an assignment while it's still fresh.".into(),
        ),
        None => ("", String::new(), String::new()),
    };
    w.global::<TodayExtras>().set_data(TodayExtrasData {
        ended_name: banner.map(|c| c.name.clone()).unwrap_or_default().into(),
        ask_id: ask.map(|t| t.id.clone()).unwrap_or_default().into(),
        ask_title: ask.map(|t| t.title.clone()).unwrap_or_default().into(),
        ask_detail: ask
            .map(|t| {
                let class = s
                    .classes
                    .iter()
                    .find(|c| c.id == t.class_id)
                    .map_or("Inbox", |c| c.name.as_str());
                let days = device_fields::instant_ms(t, device_fields::COMPLETED_AT)
                    .map_or(0, |ms| (at.date() - clock::to_local(ms).date()).num_days());
                format!("{class} · finished {days} days ago")
            })
            .unwrap_or_default()
            .into(),
        quote: quote_for(&quotes, ms).into(),
        quote_own: !quotes.is_empty(),
        quote_editing: s.extras.quote_draft.is_some(),
        quote_text: s.extras.quote_draft.clone().unwrap_or_default().into(),
        prompt: kind.into(),
        prompt_caps: caps.into(),
        prompt_title: title.into(),
        prompt_line: line.into(),
        study_planned: first.is_some_and(|t| task_detail::has_blocks(s, &t.id)),
        study_note: first
            .filter(|t| s.extras.no_study_time.as_deref() == Some(&t.id))
            .map(|t| {
                format!(
                    "There's no gap between your classes before {}. Open it to pick study time yourself.",
                    t.title
                )
            })
            .unwrap_or_default()
            .into(),
    });
}

/// Ask about `class_id`, or whichever class just ended, or say none did.
pub fn open_prompt(w: &AppWindow, s: &mut State, class_id: Option<&str>) {
    let class = class_id
        .and_then(|id| s.classes.iter().find(|c| c.id == id && c.is_active()))
        .or_else(|| ended(&s.classes, &s.profile, now()));
    s.extras.prompt = Some(match class {
        Some(c) => Prompt::Ask {
            class_id: c.id.clone(),
            name: c.name.clone(),
        },
        None => Prompt::Nothing,
    });
    s.sheet = nav::Sheet::PostClass;
    show(w, s);
    show_place(w, s);
}

pub fn wire(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let api = window.global::<TodayExtras>();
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
    api.on_log_it(act(|w, s| open_prompt(w, s, None)));
    api.on_dismiss_banner(act(|_, s| {
        s.extras.dismissed = ended(&s.classes, &s.profile, now()).map(|c| c.id.clone());
    }));
    api.on_prompt_yes(act(|w, s| {
        let Some(Prompt::Ask { class_id, .. }) = s.extras.prompt.take() else {
            return;
        };
        let mut editor = tasks::Editor::new_task(TaskKind::Assignment, now().date());
        editor.pick("class", &class_id);
        s.task_editor = editor;
        s.task_detail = None;
        show_task_editor(w, s);
        s.sheet = nav::Sheet::TaskEditor;
        show_place(w, s);
    }));
    api.on_prompt_no(act(|_, s| {
        s.extras.prompt = Some(Prompt::SignedOff {
            next: signed_off(&s.classes, now()),
        });
    }));
    api.on_prompt_home(act(|w, s| {
        s.extras.prompt = None;
        s.sheet = nav::Sheet::None;
        s.screen = nav::Screen::Today;
        show_place(w, s);
    }));

    // Up first's exam: the study blocks its own sheet would suggest.
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        api.on_plan_study(move |id: SharedString| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let planned = task_detail::accept_blocks(&mut s, &id);
            s.extras.no_study_time = (!planned).then(|| id.to_string());
            show(&w, &s);
        });
    }

    // The grade check-in: straight into the grade form, or never ask again.
    api.on_enter_grade(act(|w, s| {
        let Some(t) = follow_up::next_to_ask(&s.tasks, &s.grades, now(), &clock::to_local).cloned() else {
            return;
        };
        s.grade_editor = grades::Editor::for_task(&s.classes, &s.grades, &t, now().date());
        show_grade_editor(w, s);
        s.sheet = nav::Sheet::GradeEditor;
        show_place(w, s);
    }));
    api.on_skip_grade(act(|w, s| {
        let Some(mut t) = follow_up::next_to_ask(&s.tasks, &s.grades, now(), &clock::to_local).cloned()
        else {
            return;
        };
        device_fields::skip_follow_up(&mut t, now_ms());
        report(s.db.upsert_task(&t, now_ms()));
        report(s.reload());
        refresh(w, s);
    }));

    // Quotes.
    api.on_edit_quotes(act(|_, s| {
        let current = normalize_quotes(s.profile.extra.get("quotes"));
        s.extras.quote_draft = Some(quotes_text(&current));
    }));
    {
        // Typing only records the text: redrawing would move the caret.
        let st = Rc::clone(state);
        api.on_quote_field(move |text: SharedString| {
            st.borrow_mut().extras.quote_draft = Some(text.into());
        });
    }
    api.on_save_quotes(act(|w, s| {
        if let Some(text) = s.extras.quote_draft.take() {
            let next = with_quotes(&s.profile, &text);
            report(s.db.save_profile(&next, now_ms()));
            report(s.reload());
            refresh(w, s);
        }
    }));
    api.on_cancel_quotes(act(|_, s| s.extras.quote_draft = None));
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use classping_domain::DayIndex;

    fn at(h: u32, m: u32) -> NaiveDateTime {
        // A Monday.
        NaiveDate::from_ymd_opt(2026, 11, 16)
            .unwrap()
            .and_hms_opt(h, m, 0)
            .unwrap()
    }
    fn class(id: &str, start: u16, end: u16) -> ClassItem {
        ClassItem {
            days: vec![DayIndex::MONDAY],
            start,
            end,
            ..ClassItem::new(id, id)
        }
    }

    #[test]
    fn only_a_class_that_just_ended_in_term_is_asked_about() {
        let classes = [class("Bio", 540, 600), class("Art", 660, 720)];
        let mut p = Profile::default();
        assert_eq!(
            ended(&classes, &p, at(10, 10)).map(|c| c.id.as_str()),
            Some("Bio")
        );
        assert!(ended(&classes, &p, at(10, 31)).is_none());
        p.term_start = NaiveDate::from_ymd_opt(2027, 1, 1);
        assert!(
            ended(&classes, &p, at(10, 10)).is_none(),
            "before the term starts"
        );
    }

    #[test]
    fn saying_no_points_at_the_next_class_today() {
        let classes = [class("Bio", 540, 600), class("Art", 660, 720)];
        assert_eq!(signed_off(&classes, at(10, 5)), "Enjoy Art at 11:00 AM.");
        assert_eq!(
            signed_off(&classes, at(12, 30)),
            "That's you done. Have a great rest of your day."
        );
    }
}
