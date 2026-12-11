//! One task in full: what it is, its reminders, its plan, its notes.
//!
//! The desktop of iOS `Screens/Tasks/AssignmentDetailView.swift` (the web's
//! `app/(app)/tasks/[id]`), with the cards from `TaskReminderCard`,
//! `PlanningCards` and `StudyTimeCard`. Every rule lives in
//! `classping_domain`; this phrases them and saves each tap straight away.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use classping_domain::deadline::{Deadline, due_label, format_deadline, format_minutes, month_short};
use classping_domain::exam_prep::{self, MINUTES_PER_STEP};
use classping_domain::notes::{Note, note_title};
use classping_domain::personal_planning::{
    TrainingExample, completion_example, duration_estimate, parse_planning_minutes,
};
use classping_domain::planning::{normalize_task_plans, plan_for, plan_task, remove_task_plan};
use classping_domain::recovery::{EntityKind, PendingUndo, UndoAction};
use classping_domain::recurrence::{Repeat, repeat_of, repeat_until_of};
use classping_domain::reminders::SNOOZE_PRESETS;
use classping_domain::study_scheduler::{
    Schedule, StudyBlockPlan, blocks_from, pending_for, skip_pending, suggest_plan,
};
use classping_domain::typed::{day_text, parse_day};
use classping_domain::{DayIndex, TaskItem, TaskKind, device_fields, task_reminders};
use serde_json::Value;
use slint::{ComponentHandle, ModelRc, SharedString};

use crate::{
    AppWindow, LeadRow, LinkRow, State, SubtaskRow, TaskDetail, TaskDetailData, clock, nav, new_id, now,
    now_ms, offer_undo, refresh, report, rows, show_notes, show_place, study,
};

pub const EXAMPLES: &str = "planningTrainingExamples";
pub const BLOCKS: &str = "plannedStudyBlocks";
pub const PLANS: &str = "taskPlans";

/// What the open detail sheet holds besides the task itself.
#[derive(Debug, Default)]
pub struct Open {
    pub id: String,
    /// The work day as typed; nothing is planned until Plan or Move.
    pub plan_day: String,
    pub error: String,
    /// Typed planning minutes, while adjusting.
    pub adjust: Option<String>,
    /// The suggested blocks, while they're being looked over.
    pub preview: Option<Schedule>,
}

fn kept(s: &State, key: &str) -> Value {
    s.db.kept_value(key).unwrap_or_default()
}

fn blocks(s: &State) -> Vec<StudyBlockPlan> {
    blocks_from(&kept(s, BLOCKS))
}

fn examples(s: &State) -> Vec<TrainingExample> {
    kept(s, EXAMPLES)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| serde_json::from_value(v.clone()).ok())
        .collect()
}

/// "Wed, Oct 28 · 4:30 PM".
pub fn block_label(at: NaiveDateTime) -> String {
    format!(
        "{}, {} {} · {}",
        DayIndex::of(at.date()).short_name(),
        month_short(at.date()),
        at.day(),
        format_minutes(at.hour() * 60 + at.minute())
    )
}

/// "Sep 15".
fn short_day(d: NaiveDate) -> String {
    format!("{} {}", month_short(d), d.day())
}

fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

fn type_line(task: &TaskItem) -> String {
    match repeat_of(task) {
        None => task.kind.label().into(),
        Some(r) => {
            let every = match r {
                Repeat::Weekly => "weekly",
                Repeat::Monthly => "monthly",
            };
            let until = repeat_until_of(task).map_or(String::new(), |d| format!(" through {}", day_text(d)));
            format!("{}, repeats {every}{until}", task.kind.label())
        }
    }
}

/// The notes "Link an existing note" offers: not linked yet, and from the
/// task's class (any class for an Inbox task).
pub fn linkable<'a>(notes: &'a [Note], task: &TaskItem) -> Vec<&'a Note> {
    notes
        .iter()
        .filter(|n| {
            n.deleted_at.is_none()
                && n.task_id.is_none()
                && (task.class_id.is_empty() || n.class_id == task.class_id)
        })
        .collect()
}

fn link_rows(old: &ModelRc<LinkRow>, notes: Vec<&Note>) -> ModelRc<LinkRow> {
    rows::keep(
        old,
        notes
            .into_iter()
            .map(|n| LinkRow {
                id: n.id.clone().into(),
                title: note_title(n).into(),
            })
            .collect(),
    )
}

/// Copy the open task into the sheet.
pub fn show(w: &AppWindow, s: &State) {
    let Some(open) = &s.task_detail else { return };
    let Some(t) = s.tasks.iter().find(|t| t.id == open.id && t.is_live()) else {
        return;
    };
    let (now, at, today) = (now(), now_ms(), now().date());
    let class = s.classes.iter().find(|c| c.id == t.class_id);
    let due = due_label(Deadline::of(t), now);
    let long = format_deadline(Deadline::of(t), now);
    let rem = task_reminders::card(t, now, at, &clock::to_local);

    let steps = exam_prep::prep_ladder(t.due, today);
    let prep = exam_prep::prep_progress(t, &s.study_sessions, today);
    let built = exam_prep::has_prep_ladder(&t.subtasks);
    let plans = normalize_task_plans(&kept(s, PLANS));
    let planned = plan_for(&plans, &t.id).map(|p| p.date);
    let next = exam_prep::next_prep_date(&steps, today).filter(|d| Some(*d) != planned);
    let show_prep = !t.done && t.kind == TaskKind::Exam && t.due.is_some();

    let est = duration_estimate(t, &s.tasks, &s.study_sessions, &examples(s), today, at);
    let pending = pending_for(&blocks(s), &t.id);
    let done_steps = t.subtasks.iter().filter(|x| x.done).count();
    let linked: Vec<&Note> = s
        .notes
        .iter()
        .filter(|n| n.deleted_at.is_none() && n.task_id.as_deref() == Some(t.id.as_str()))
        .collect();
    let preview = open.preview.as_ref();
    // Lists are brought up to date in place: the clock redraws this sheet
    // every 30 seconds, and a rebuilt row would drop the keyboard.
    let old = w.global::<TaskDetail>().get_data();

    w.global::<TaskDetail>().set_data(TaskDetailData {
        id: t.id.clone().into(),
        class_name: class.map_or("Inbox", |c| c.name.as_str()).into(),
        class_id: class.map(|c| c.id.clone()).unwrap_or_default().into(),
        color: class.map_or(-1, |c| c.color.index() as i32),
        archived: class.is_some_and(|c| c.archived),
        title: t.title.clone().into(),
        done: t.done,
        due_line: if t.due.is_none() {
            due.text.clone()
        } else {
            format!("{} · {long}", due.text)
        }
        .into(),
        urgent: due.urgent && !t.done,
        can_study: study::can_study(t),
        brief: t.notes.clone().unwrap_or_default().into(),
        type_line: type_line(t).into(),
        due_long: if t.due.is_none() {
            "No deadline yet".into()
        } else {
            long.into()
        },
        focused: study::focused_line(&s.study_sessions, &t.id).into(),
        reminder_line: task_reminders::summary(t, at).into(),

        rem_on: rem.on,
        rem_hint: rem.hint.into(),
        rem_controls: rem.show_controls,
        leads: rows::keep(
            &old.leads,
            rem.leads
                .iter()
                .map(|(m, label, on)| LeadRow {
                    minutes: *m as i32,
                    label: (*label).into(),
                    on: *on,
                })
                .collect(),
        ),
        lead_caption: rem.lead_caption.into(),
        snoozed: rem.snoozed.unwrap_or_default().into(),
        snooze_choices: rows::keep(
            &old.snooze_choices,
            SNOOZE_PRESETS
                .iter()
                .map(|(_, label)| SharedString::from(*label))
                .collect(),
        ),

        show_prep,
        prep_days: if steps.is_empty() {
            String::new()
        } else {
            format!(
                "{} to go",
                plural(usize::try_from(prep.days_left).unwrap_or(0), "day")
            )
        }
        .into(),
        prep_line: if steps.is_empty() {
            match (prep.days_left, prep.logged) {
                (0, 0) => "It's today. Good luck.".into(),
                (0, n) => format!("It's today. {n} minutes logged."),
                _ => "This exam has passed.".into(),
            }
        } else if built {
            format!(
                "{} left on your plan, {MINUTES_PER_STEP} minutes each.",
                plural(steps.len(), "session")
            )
        } else {
            format!(
                "A {}-step plan working back from the exam, {MINUTES_PER_STEP} minutes a session.",
                steps.len()
            )
        }
        .into(),
        prep_ratio: prep.ratio as f32,
        prep_minutes: if steps.is_empty() {
            String::new()
        } else {
            format!("{} of {} minutes focused", prep.logged, prep.target)
        }
        .into(),
        prep_can_build: show_prep && !built && !steps.is_empty(),
        prep_built: built && !steps.is_empty(),
        prep_next: next
            .map(|d| format!("Study on {}", short_day(d)))
            .unwrap_or_default()
            .into(),

        plan_day: open.plan_day.clone().into(),
        plan_action: if planned.is_some() { "Move" } else { "Plan" }.into(),
        planned: planned
            .map(|d| format!("Planned for {}, {}", DayIndex::of(d).long_name(), short_day(d)))
            .unwrap_or_default()
            .into(),
        error: open.error.clone().into(),

        st_typical: format!("Usually takes about {} minutes.", est.typical).into(),
        st_reserve: format!("Reserve {} minutes to give yourself some room.", est.suggested).into(),
        st_why: est.explanation.clone().into(),
        st_adjusted: est
            .override_minutes
            .map(|m| format!("Suggested {} min · adjusted to {m} min", est.suggested))
            .unwrap_or_default()
            .into(),
        st_remaining: format!("{} focused minutes remaining", est.remaining).into(),
        st_has_override: est.override_minutes.is_some(),
        st_adjusting: open.adjust.is_some(),
        st_adjust_text: open.adjust.clone().unwrap_or_default().into(),
        st_can_plan: est.remaining > 0 && pending.is_empty() && preview.is_none(),
        st_dated: t.due.is_some(),
        blocks: rows::keep(
            &old.blocks,
            pending
                .iter()
                .map(|b| LinkRow {
                    id: b.id.clone().into(),
                    title: format!(
                        "{} · {} min",
                        block_label(clock::to_local(b.start_at_epoch_millis)),
                        b.expected_duration_minutes
                    )
                    .into(),
                })
                .collect(),
        ),
        previewing: preview.is_some(),
        preview_line: preview
            .map(|p| {
                format!(
                    "{} minutes fit. {} minutes still need space.",
                    p.scheduled, p.unscheduled
                )
            })
            .unwrap_or_default()
            .into(),
        preview_rows: rows::keep(&old.preview_rows, preview.map(preview_rows).unwrap_or_default()),
        preview_ok: preview.is_some_and(|p| !p.blocks.is_empty()),

        steps: rows::keep(
            &old.steps,
            t.subtasks
                .iter()
                .map(|x| SubtaskRow {
                    title: x.title.clone().into(),
                    done: x.done,
                })
                .collect(),
        ),
        step_count: if t.subtasks.is_empty() {
            String::new()
        } else {
            format!("{done_steps}/{}", t.subtasks.len())
        }
        .into(),
        linked: link_rows(&old.linked, linked),
        linkable: link_rows(&old.linkable, linkable(&s.notes, t)),
    });
}

/// The first eight blocks, then how many more.
fn preview_rows(p: &Schedule) -> Vec<SharedString> {
    let mut rows: Vec<SharedString> = p
        .blocks
        .iter()
        .take(8)
        .map(|b| {
            format!(
                "{} · {} min",
                block_label(clock::to_local(b.start_at_epoch_millis)),
                b.expected_duration_minutes
            )
            .into()
        })
        .collect();
    if p.blocks.len() > 8 {
        rows.push(format!("And {} more blocks", p.blocks.len() - 8).into());
    }
    rows
}

/// Open the sheet on a task. `false` when it's gone.
pub fn open(w: &AppWindow, s: &mut State, id: &str) -> bool {
    if !s.tasks.iter().any(|t| t.id == id && t.is_live()) {
        return false;
    }
    let planned = plan_for(&normalize_task_plans(&kept(s, PLANS)), id).map(|p| p.date);
    s.task_detail = Some(Open {
        id: id.into(),
        plan_day: day_text(planned.unwrap_or_else(|| now().date())),
        ..Open::default()
    });
    s.sheet = nav::Sheet::TaskDetail;
    show(w, s);
    show_place(w, s);
    true
}

/// Change the open task and save it.
fn edit(w: &AppWindow, s: &mut State, f: impl FnOnce(&mut TaskItem)) {
    let Some(id) = s.task_detail.as_ref().map(|o| o.id.clone()) else {
        return;
    };
    let Some(mut t) = s.tasks.iter().find(|t| t.id == id).cloned() else {
        return;
    };
    f(&mut t);
    let saved = s.db.upsert_task(&t, now_ms());
    finish(w, s, saved);
}

/// After a save: reload, or say why it didn't work.
fn finish<T>(w: &AppWindow, s: &mut State, saved: Result<T, classping_storage::StorageError>) {
    let problem = saved.err().map(|e| format!("Could not save on this device: {e}"));
    report(s.reload());
    if let Some(o) = s.task_detail.as_mut() {
        o.error = problem.unwrap_or_default();
    }
    refresh(w, s);
    show(w, s);
}

/// What finishing a task leaves behind besides `done`: one training example
/// (with linked minutes) and its pending blocks skipped. Call before the tick
/// is saved, while the task is still out of its own history.
pub fn record_completion(s: &State, task: &TaskItem) {
    let list = examples(s);
    if let Some(e) = completion_example(
        task,
        &s.tasks,
        &s.study_sessions,
        &list,
        now(),
        now_ms(),
        clock::LOCAL,
    ) {
        let mut raw = kept(s, EXAMPLES).as_array().cloned().unwrap_or_default();
        raw.push(serde_json::to_value(e).unwrap_or_default());
        report(s.db.save_kept(EXAMPLES, &Value::Array(raw), now_ms()));
    }
    let mut all = blocks(s);
    if skip_pending(&mut all, &task.id) {
        save_blocks(s, &all);
    }
}

fn save_blocks(s: &State, all: &[StudyBlockPlan]) {
    let value = serde_json::to_value(all).unwrap_or_default();
    report(s.db.save_kept(BLOCKS, &value, now_ms()));
}

/// Whether the task already has study blocks to come.
pub fn has_blocks(s: &State, id: &str) -> bool {
    !pending_for(&blocks(s), id).is_empty()
}

/// Suggest study blocks for a task and keep them (Up first's Plan study).
/// `false` when nothing fits before its deadline, or some are planned already.
pub fn accept_blocks(s: &mut State, id: &str) -> bool {
    if has_blocks(s, id) {
        return false;
    }
    let Some(p) = plan_for_task(s, id).filter(|p| !p.blocks.is_empty()) else {
        return false;
    };
    let mut all = blocks(s);
    all.extend(p.blocks);
    save_blocks(s, &all);
    true
}

/// The plan for the open task, worked out fresh.
fn plan(s: &State) -> Option<Schedule> {
    plan_for_task(s, &s.task_detail.as_ref()?.id)
}

fn plan_for_task(s: &State, id: &str) -> Option<Schedule> {
    let t = s.tasks.iter().find(|t| t.id == id && t.is_live() && !t.done)?;
    let remaining = duration_estimate(
        t,
        &s.tasks,
        &s.study_sessions,
        &examples(s),
        now().date(),
        now_ms(),
    )
    .remaining;
    Some(suggest_plan(
        t,
        remaining,
        &s.classes,
        &blocks(s),
        now(),
        now_ms(),
        clock::LOCAL,
    ))
}

pub fn wire(window: &AppWindow, state: &Rc<RefCell<State>>) {
    let api = window.global::<TaskDetail>();
    // Every tap: borrow, change, redraw.
    let act = |f: fn(&AppWindow, &mut State)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move || {
            if let Some(w) = weak.upgrade() {
                f(&w, &mut st.borrow_mut());
            }
        }
    };
    let act_text = |f: fn(&AppWindow, &mut State, &str)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |text: SharedString| {
            if let Some(w) = weak.upgrade() {
                f(&w, &mut st.borrow_mut(), &text);
            }
        }
    };
    let act_int = |f: fn(&AppWindow, &mut State, usize)| {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        move |n: i32| {
            if let (Some(w), Ok(n)) = (weak.upgrade(), usize::try_from(n)) {
                f(&w, &mut st.borrow_mut(), n);
            }
        }
    };

    api.on_open(act_text(|w, s, id| {
        open(w, s, id);
    }));

    // Reminders.
    api.on_toggle_reminder(act(|w, s| {
        edit(w, s, |t| {
            task_reminders::set_reminder(t, !task_reminders::reminder_on(t))
        });
    }));
    api.on_toggle_lead(act_int(|w, s, m| {
        edit(w, s, |t| task_reminders::toggle_lead(t, m as u32));
    }));
    api.on_snooze(act_int(|w, s, i| {
        if let Some((preset, _)) = SNOOZE_PRESETS.get(i) {
            edit(w, s, |t| task_reminders::snooze(t, *preset, now(), &clock::to_ms));
        }
    }));
    api.on_wake(act(|w, s| edit(w, s, task_reminders::wake)));

    // Exam prep and the work day.
    api.on_build_prep(act(|w, s| {
        edit(w, s, |t| {
            exam_prep::add_prep_steps(t, now().date(), new_id);
        });
    }));
    api.on_study_on_next(act(|w, s| {
        let Some(t) = open_task(s) else { return };
        let today = now().date();
        let steps = exam_prep::prep_ladder(t.due, today);
        if let Some(day) = exam_prep::next_prep_date(&steps, today) {
            set_plan(w, s, Some(day));
        }
    }));
    {
        // Typing only records the text: redrawing would move the caret.
        let st = Rc::clone(state);
        api.on_plan_field(move |text| {
            if let Some(o) = st.borrow_mut().task_detail.as_mut() {
                o.plan_day = text.into();
            }
        });
    }
    api.on_plan(act(|w, s| {
        let typed = s
            .task_detail
            .as_ref()
            .map(|o| o.plan_day.clone())
            .unwrap_or_default();
        match parse_day(&typed, now().date()) {
            Some(day) => set_plan(w, s, Some(day)),
            None => {
                if let Some(o) = s.task_detail.as_mut() {
                    o.error = "Enter the work day like 2026-11-24, today or tomorrow.".into();
                }
                show(w, s);
            }
        }
    }));
    api.on_unplan(act(|w, s| set_plan(w, s, None)));

    // Study time.
    api.on_adjust(act(|w, s| {
        let Some(t) = open_task(s) else { return };
        let est = duration_estimate(
            &t,
            &s.tasks,
            &s.study_sessions,
            &examples(s),
            now().date(),
            now_ms(),
        );
        if let Some(o) = s.task_detail.as_mut() {
            o.adjust = Some(est.effective.to_string());
        }
        show(w, s);
    }));
    {
        let st = Rc::clone(state);
        api.on_adjust_field(move |text| {
            if let Some(o) = st.borrow_mut().task_detail.as_mut() {
                o.adjust = Some(text.into());
            }
        });
    }
    api.on_adjust_save(act(|w, s| {
        let typed = s
            .task_detail
            .as_ref()
            .and_then(|o| o.adjust.clone())
            .unwrap_or_default();
        let Some(minutes) = parse_planning_minutes(&typed) else {
            if let Some(o) = s.task_detail.as_mut() {
                o.error = "Planning minutes are a whole number from 10 to 480.".into();
            }
            show(w, s);
            return;
        };
        if let Some(o) = s.task_detail.as_mut() {
            o.adjust = None;
        }
        edit(w, s, |t| {
            t.extra
                .insert(device_fields::PLANNING_OVERRIDE.into(), minutes.into());
        });
    }));
    api.on_adjust_cancel(act(|w, s| {
        if let Some(o) = s.task_detail.as_mut() {
            o.adjust = None;
            o.error.clear();
        }
        show(w, s);
    }));
    api.on_use_suggestion(act(|w, s| {
        edit(w, s, |t| {
            t.extra.remove(device_fields::PLANNING_OVERRIDE);
        });
    }));
    api.on_preview_plan(act(|w, s| {
        let suggestion = plan(s);
        if let Some(o) = s.task_detail.as_mut() {
            o.preview = suggestion;
        }
        show(w, s);
    }));
    api.on_accept_plan(act(|w, s| {
        // Worked out again here, so a preview that went stale while the sheet
        // stayed open can't add blocks that clash.
        let fresh = plan(s).filter(|p| !p.blocks.is_empty());
        if let Some(o) = s.task_detail.as_mut() {
            o.preview = None;
            if fresh.is_none() {
                o.error = "No study block fits before the deadline.".into();
            }
        }
        if let Some(p) = fresh {
            let mut all = blocks(s);
            all.extend(p.blocks);
            save_blocks(s, &all);
        }
        show(w, s);
    }));
    api.on_cancel_plan(act(|w, s| {
        if let Some(o) = s.task_detail.as_mut() {
            o.preview = None;
        }
        show(w, s);
    }));
    api.on_remove_block(act_text(|w, s, id| {
        let all: Vec<StudyBlockPlan> = blocks(s).into_iter().filter(|b| b.id != id).collect();
        save_blocks(s, &all);
        show(w, s);
    }));

    // Checklist.
    api.on_toggle_step(act_int(|w, s, i| {
        edit(w, s, |t| {
            if let Some(x) = t.subtasks.get_mut(i) {
                x.done = !x.done;
            }
        });
    }));
    api.on_add_step(act_text(|w, s, text| {
        let title = text.trim().to_owned();
        if !title.is_empty() {
            edit(w, s, |t| {
                t.subtasks.push(classping_domain::Subtask {
                    id: new_id(),
                    title: title.chars().take(200).collect(),
                    done: false,
                });
            });
        }
    }));

    // Linked notes.
    api.on_link_note(act_text(|w, s, id| {
        let task = s.task_detail.as_ref().map(|o| o.id.clone());
        link(w, s, id, task);
    }));
    api.on_unlink_note(act_text(|w, s, id| link(w, s, id, None)));
    api.on_open_note(act_text(|w, s, id| {
        open_note(w, s, s.notes.iter().find(|n| n.id == id).cloned());
    }));
    api.on_new_note(act(|w, s| {
        let Some(t) = open_task(s) else { return };
        let note = Note {
            id: new_id(),
            class_id: t.class_id.clone(),
            task_id: Some(t.id),
            date: now().date().to_string(),
            title: String::new(),
            body: String::new(),
            updated_at: now_ms(),
            deleted_at: None,
        };
        open_note(w, s, Some(note));
    }));
    api.on_open_class(act_text(|w, s, id| {
        s.note_draft = None;
        s.note_filter = id.into();
        s.screen = nav::Screen::Notes;
        s.sheet = nav::Sheet::None;
        s.task_detail = None;
        show_notes(w, s);
        show_place(w, s);
    }));
    api.on_reopen(act(|w, s| {
        let Some(id) = s.task_detail.as_ref().map(|o| o.id.clone()) else {
            return;
        };
        let saved = s.db.set_task_done(&id, false, now_ms());
        finish(w, s, saved);
    }));
    {
        // Delete: soft, with the Undo bar on the screen underneath.
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        api.on_delete(move || {
            let Some(w) = weak.upgrade() else { return };
            let undo = {
                let mut s = st.borrow_mut();
                let Some(t) = open_task(&s) else { return };
                let at = now_ms();
                report(s.db.delete_task(&t.id, at));
                report(s.reload());
                s.task_detail = None;
                s.sheet = nav::Sheet::None;
                show_place(&w, &s);
                PendingUndo {
                    action: UndoAction::Delete(EntityKind::Task),
                    label: format!("{} deleted", t.title.trim()),
                    id: t.id,
                    at,
                }
            };
            offer_undo(&w, &st, undo);
        });
    }
}

fn open_task(s: &State) -> Option<TaskItem> {
    let id = &s.task_detail.as_ref()?.id;
    s.tasks.iter().find(|t| &t.id == id && t.is_live()).cloned()
}

/// Put the open task on a work day, or take it off. The deadline never moves.
fn set_plan(w: &AppWindow, s: &mut State, day: Option<NaiveDate>) {
    let Some(id) = s.task_detail.as_ref().map(|o| o.id.clone()) else {
        return;
    };
    let raw = kept(s, PLANS);
    let next = match day {
        Some(d) => plan_task(&raw, &id, d, new_id(), now_ms()),
        None => remove_task_plan(&raw, &id),
    };
    let saved = s.db.save_kept(PLANS, &next, now_ms());
    if let (Some(o), Some(d)) = (s.task_detail.as_mut(), day) {
        o.plan_day = day_text(d);
    }
    finish(w, s, saved);
}

fn link(w: &AppWindow, s: &mut State, note_id: &str, task: Option<String>) {
    let Some(mut n) = s.notes.iter().find(|n| n.id == note_id).cloned() else {
        return;
    };
    n.task_id = task;
    n.updated_at = now_ms();
    let saved = s.db.save_note(&n);
    finish(w, s, saved);
}

/// Leave the sheet for the note, ready for typing.
pub fn open_note(w: &AppWindow, s: &mut State, note: Option<Note>) {
    let Some(note) = note else { return };
    s.note_filter = "*".into();
    s.note_query.clear();
    s.note_error.clear();
    s.note_reading = false;
    s.note_draft = Some(note);
    s.screen = nav::Screen::Notes;
    s.sheet = nav::Sheet::None;
    s.task_detail = None;
    show_notes(w, s);
    show_place(w, s);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, class: &str, task: Option<&str>) -> Note {
        Note {
            id: id.into(),
            class_id: class.into(),
            task_id: task.map(str::to_owned),
            date: "2026-11-19".into(),
            title: String::new(),
            body: String::new(),
            updated_at: 0,
            deleted_at: None,
        }
    }

    #[test]
    fn only_unlinked_notes_from_the_tasks_class_can_be_linked() {
        let notes = [
            note("a", "bio", None),
            note("b", "art", None),
            note("c", "bio", Some("other")),
        ];
        let mut t = TaskItem::new("t", "Lab");
        t.class_id = "bio".into();
        let ids =
            |t: &TaskItem| -> Vec<String> { linkable(&notes, t).iter().map(|n| n.id.clone()).collect() };
        assert_eq!(ids(&t), ["a"]);
        t.class_id.clear();
        assert_eq!(ids(&t), ["a", "b"], "an Inbox task may take any note");
    }

    #[test]
    fn blocks_and_types_read_in_words() {
        let at = NaiveDate::from_ymd_opt(2026, 10, 28)
            .unwrap()
            .and_hms_opt(16, 30, 0)
            .unwrap();
        assert_eq!(block_label(at), "Wed, Oct 28 · 4:30 PM");
        let mut t = TaskItem::new("t", "Essay");
        t.due = classping_domain::deadline::parse_date("2026-10-28");
        assert_eq!(type_line(&t), "Assignment");
        classping_domain::recurrence::set_repeat(
            &mut t,
            Some(Repeat::Weekly),
            classping_domain::deadline::parse_date("2026-12-11"),
        );
        assert_eq!(type_line(&t), "Assignment, repeats weekly through 2026-12-11");
    }
}
