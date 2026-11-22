//! Profile's extra cards, glued to the rules: quiet hours' times, the calendar
//! file, Clear all data, Undo restore, email switches, the review, the photo's
//! upload and deleting the account.
//!
//! iOS: `RemindersSection`, `CalendarCard`, `DataSection`, `EmailPrefsCard`,
//! `ReviewCard`, `AccountCard`. The rules are in `domain::web_account`,
//! `domain::reminders` and `domain::calendar_export`; the requests go through
//! `classping_sync::account_client`.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::Timelike;
use classping_domain::reminders::{move_quiet_hours, profile_quiet_hours, quiet_line, with_quiet_hours};
use classping_domain::web_account::{
    DeleteOutcome, EMAIL_STREAMS, EmailPrefs, MAX_REVIEW, Reply, cleared_profile, cleared_progress,
    delete_outcome, describe_clear, name_to_fill, review_body, review_problem, review_word, uploaded_photo,
};
use classping_domain::{Profile, calendar_export};
use classping_storage::{Database, Snapshot};
use serde_json::{Value, json};
use slint::{ComponentHandle, Timer};

use crate::{
    AppWindow, EmailRow, ProfileMore, ProfileMoreData, State, SyncStatus, account_database_path,
    active_classes, apply_theme, avatar, classes, load_task_choices, model, now, now_ms, refresh, report,
    settings, show_settings, sign_out, sync_driver, web_base, when_free,
};

/// What a background request was for.
#[derive(Debug, Clone)]
pub enum Job {
    EmailLoad,
    /// The settings to go back to if the server doesn't take the change.
    EmailSave(EmailPrefs),
    Review,
    Delete,
    /// The photo it uploaded, so a newer pick isn't overwritten.
    Photo(String),
}

type Inbox = Arc<Mutex<Vec<(String, Job, Reply)>>>;

#[derive(Debug, Default)]
pub struct More {
    quiet_error: String,
    calendar_note: String,
    confirm_clear: bool,
    cleared: bool,
    clear_error: String,
    /// The planner as it was before the last restore, and whose it was. Kept
    /// in memory only: it's for the second thoughts right after.
    before_restore: Option<(String, Snapshot)>,
    email: Option<EmailPrefs>,
    email_failed: bool,
    email_loading: bool,
    email_error: String,
    stars: u8,
    review: String,
    review_sent: bool,
    review_busy: bool,
    review_error: String,
    confirm_delete: bool,
    /// The server is deleting the account: nothing may sync meanwhile, or a
    /// push would put rows back after they were removed.
    pub deleting: bool,
    delete_error: String,
    inbox: Inbox,
}

// ── drawing ──────────────────────────────────────────────────────────────

fn counts(s: &State) -> Option<String> {
    describe_clear(
        s.classes.iter().filter(|c| c.deleted_at.is_none()).count(),
        s.tasks.iter().filter(|t| t.is_live()).count(),
        s.grades.iter().filter(|g| g.deleted_at.is_none()).count(),
        s.notes.iter().filter(|n| n.deleted_at.is_none()).count(),
    )
}

/// Why clearing has to wait. A pull can't tell "cleared here" from "made on
/// another device" until the deletes are sent, so a synced planner is cleared
/// only while it's connected.
fn clear_blocked(s: &State) -> &'static str {
    if s.scope == "anonymous" || s.planner_on_device {
        return "";
    }
    if s.sync.is_pulled_for(&s.scope) && matches!(s.sync.status(), SyncStatus::Synced) {
        ""
    } else {
        "Waiting for this device to finish syncing, so cleared work can't come back from your account."
    }
}

pub fn show(w: &AppWindow, s: &State) {
    let m = &s.more;
    let quiet = profile_quiet_hours(&s.profile);
    let at = |mins: u16| classping_domain::deadline::format_minutes(u32::from(mins));
    let n = now();
    let mins = (n.hour() * 60 + n.minute()) as u16;
    let (classes_n, open) = (
        active_classes(s).len(),
        s.tasks.iter().filter(|t| t.is_live() && !t.done).count(),
    );
    let email = m.email.as_ref();
    w.global::<ProfileMore>().set_data(ProfileMoreData {
        quiet_on: quiet.is_some(),
        quiet_from: quiet.map_or_else(String::new, |q| at(q.start)).into(),
        quiet_until: quiet.map_or_else(String::new, |q| at(q.end)).into(),
        quiet_line: quiet_line(quiet, mins).into(),
        quiet_error: m.quiet_error.clone().into(),
        calendar_line: calendar_export::summary(classes_n, open).into(),
        can_calendar: classes_n + open > 0,
        calendar_note: m.calendar_note.clone().into(),
        clear_summary: counts(s).unwrap_or_default().into(),
        clear_blocked: clear_blocked(s).into(),
        clear_warning: format!(
            "This permanently deletes {}{}, and empties Recently Deleted. Your preferences stay. It can't be undone.",
            counts(s).unwrap_or_default(),
            if s.scope == "anonymous" {
                " on this device"
            } else if s.planner_on_device {
                // The lists stay here, but the profile and progress sync.
                " on this device, and your term dates and progress on every device this account syncs with"
            } else {
                ", here and on every device this account syncs with"
            }
        )
        .into(),
        confirm_clear: m.confirm_clear,
        cleared: m.cleared,
        clear_error: m.clear_error.clone().into(),
        can_undo_restore: m.before_restore.as_ref().is_some_and(|(who, _)| *who == s.scope),
        email: model(
            EMAIL_STREAMS
                .iter()
                .enumerate()
                .map(|(i, (_, label, hint))| EmailRow {
                    label: (*label).into(),
                    hint: (*hint).into(),
                    on: email.is_some_and(|e| e.is_on(i)),
                })
                .collect(),
        ),
        email_state: if email.is_some() {
            "ready"
        } else if m.email_failed {
            "failed"
        } else {
            "loading"
        }
        .into(),
        email_none: email.is_some_and(|e| e.unsubscribed_all),
        email_error: m.email_error.clone().into(),
        stars: i32::from(m.stars),
        star_word: review_word(m.stars).into(),
        review_sent: m.review_sent,
        review_busy: m.review_busy,
        review_error: m.review_error.clone().into(),
        confirm_delete: m.confirm_delete,
        deleting: m.deleting,
        delete_error: m.delete_error.clone().into(),
    });
}

// ── the background requests ──────────────────────────────────────────────

fn account_id(s: &State) -> Option<String> {
    let auth = s.auth.lock().unwrap_or_else(|e| e.into_inner());
    auth.credential.as_ref().map(|c| c.account.user_id.clone())
}

fn send(w: &AppWindow, s: &State, job: Job, method: &'static str, path: &'static str, body: Option<Value>) {
    let Some(account) = account_id(s) else { return };
    let (auth, secrets) = (Arc::clone(&s.auth), Arc::clone(&s.secrets));
    let inbox = Arc::clone(&s.more.inbox);
    let weak = w.as_weak();
    std::thread::spawn(move || {
        let token = |force| {
            sync_driver::session_token(&auth, &secrets, now_ms() / 1_000, force).map(|session| session.jwt)
        };
        let reply = classping_sync::account_client::AccountClient::new(&web_base())
            .map(|client| client.send_signed(method, path, body.as_ref(), token))
            .unwrap_or_default();
        inbox
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((account, job, reply));
        let _ = weak.upgrade_in_event_loop(|w| w.global::<ProfileMore>().invoke_arrived());
    });
}

fn arrived(w: &AppWindow, s: &mut State) {
    let replies = std::mem::take(&mut *s.more.inbox.lock().unwrap_or_else(|e| e.into_inner()));
    let current = account_id(s);
    for (account, job, reply) in replies {
        if matches!(job, Job::Delete) {
            // Even after signing out: the account is gone, so its planner
            // file must go too. `deleted` touches no other account's.
            deleted(w, s, &account, &reply);
            continue;
        }
        if current.as_deref() != Some(&account) {
            // Signed out, or someone else signed in, while it was away.
            continue;
        }
        match job {
            Job::EmailLoad => {
                s.more.email_loading = false;
                s.more.email = reply
                    .ok()
                    .then(|| EmailPrefs::from_reply(&reply.body))
                    .flatten()
                    .or_else(|| s.more.email.take());
                s.more.email_failed = s.more.email.is_none();
            }
            Job::EmailSave(before) => {
                if !reply.ok() {
                    s.more.email = Some(before);
                    s.more.email_error = "That didn't save, so it's back as it was. Please try again.".into();
                }
            }
            Job::Review => {
                s.more.review_busy = false;
                if reply.ok() {
                    s.more.review_sent = true;
                } else {
                    s.more.review_error = review_problem(&reply);
                }
            }
            Job::Delete => {}
            Job::Photo(picked) => {
                if let Some(url) = uploaded_photo(&reply, now_ms())
                    && avatar::source(&s.profile) == picked
                {
                    let mut profile = s.profile.clone();
                    profile.extra.insert("avatarUrl".into(), json!(url));
                    match s.db.save_profile(&profile, now_ms()) {
                        Ok(()) => {
                            s.profile = profile;
                            refresh(w, s);
                        }
                        Err(e) => eprintln!("could not save the photo's address: {e}"),
                    }
                }
            }
        }
    }
    show_settings(w, s);
}

/// After a pick, signed in: swap the photo inside the profile for a short
/// address once the server has it, so every sync doesn't carry the picture.
pub fn upload_photo(w: &AppWindow, s: &State, data_url: &str) {
    send(
        w,
        s,
        Job::Photo(data_url.into()),
        "POST",
        "/api/avatar",
        Some(json!({ "dataUrl": data_url })),
    );
}

/// After a pull: a name from the sign-in, only where there is none. After,
/// not before, so the name typed on the web gets to arrive first.
pub fn fill_name(s: &mut State) {
    let Some(account) = account_id(s) else { return };
    if s.scope != account || !s.sync.is_pulled_for(&account) {
        return;
    }
    let name = {
        let auth = s.auth.lock().unwrap_or_else(|e| e.into_inner());
        auth.credential
            .as_ref()
            .map(|c| c.account.display_name.clone())
            .unwrap_or_default()
    };
    if let Some(name) = name_to_fill(&s.profile.username, &name) {
        let mut profile = s.profile.clone();
        profile.username = name;
        match s.db.save_profile(&profile, now_ms()) {
            Ok(()) => s.profile = profile,
            Err(e) => eprintln!("could not save the account's name: {e}"),
        }
    }
}

// ── deleting the account ─────────────────────────────────────────────────

fn deleted(w: &AppWindow, s: &mut State, account: &str, reply: &Reply) {
    s.more.deleting = false;
    match delete_outcome(reply) {
        DeleteOutcome::Deleted => {
            let path = account_database_path(&s.base_db_path, account);
            if s.scope == account {
                // Emptied before the file goes, in case something still has it
                // open and the file itself can't be removed (Windows).
                let wiped =
                    s.db.restore(
                        &Snapshot {
                            classes: Vec::new(),
                            tasks: Vec::new(),
                            profile: Some(Profile::default()),
                            kept: Default::default(),
                        },
                        true,
                        now_ms(),
                    )
                    .and_then(|()| s.db.forget_sync(account));
                report(wiped);
            }
            if account_id(s).as_deref() == Some(account) {
                sign_out(w, s);
            }
            remove_database(&path);
        }
        DeleteOutcome::NeedsFreshSignIn => {
            s.more.delete_error =
                "For your safety, deleting needs a recent sign-in. Sign out, sign back in, then delete within 10 minutes."
                    .into();
        }
        DeleteOutcome::Failed(words) => s.more.delete_error = words,
    }
}

/// The planner file and SQLite's two companions.
fn remove_database(path: &Path) {
    for suffix in ["", "-wal", "-shm"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        if let Err(e) = std::fs::remove_file(&name)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("could not remove the deleted account's planner file: {e}");
        }
    }
}

// ── your data ────────────────────────────────────────────────────────────

/// What's here now, for Undo restore.
pub fn snapshot(s: &State) -> classping_storage::Result<Snapshot> {
    Ok(Snapshot {
        classes: s.db.classes()?,
        tasks: s.db.tasks()?,
        profile: Some(s.profile.clone()),
        kept: s.db.kept()?,
    })
}

pub fn restored(s: &mut State, before: Snapshot) {
    s.more.before_restore = Some((s.scope.clone(), before));
}

fn undo_restore(w: &AppWindow, s: &mut State) {
    let Some((who, before)) = s.more.before_restore.clone() else {
        return;
    };
    if who != s.scope {
        s.more.before_restore = None;
        return;
    }
    match s.db.restore(&before, true, now_ms()) {
        Err(e) => s.settings.status = format!("Couldn't undo the restore, nothing was changed: {e}"),
        Ok(()) => {
            s.more.before_restore = None;
            report(s.reload());
            s.settings = settings::Form::open(&s.profile);
            s.settings.status = "Restore undone.".into();
            apply_theme(w, &s.profile);
            refresh(w, s);
        }
    }
}

fn clear_now(w: &AppWindow, s: &mut State) {
    if counts(s).is_none() || !clear_blocked(s).is_empty() {
        s.more.confirm_clear = false;
        return;
    }
    match s
        .db
        .clear_planner(&cleared_profile(&s.profile), &cleared_progress(), now_ms())
    {
        Err(e) => s.more.clear_error = format!("Couldn't save on this device. Nothing was cleared. ({e})"),
        Ok(()) => {
            s.more.confirm_clear = false;
            s.more.cleared = true;
            s.more.before_restore = None;
            // An Undo bar must not offer a row that no longer exists, nor a
            // half-written note or filter point at one.
            s.undo = None;
            s.note_draft = None;
            s.grade_pick = None;
            s.class_editor = classes::Editor::default();
            report(s.reload());
            s.settings = settings::Form::open(&s.profile);
            refresh(w, s);
        }
    }
}

fn save_calendar(s: &mut State) {
    let picked = rfd::FileDialog::new()
        .set_title("Save your timetable as a calendar file")
        .set_file_name("classping.ics")
        .add_filter("Calendar", &["ics"])
        .save_file();
    let Some(path) = picked else { return };
    let text = calendar_export::build_calendar(
        &s.classes,
        &s.tasks,
        now(),
        chrono::Utc::now().naive_utc(),
        calendar_export::Term {
            start: s.profile.term_start,
            end: s.profile.term_end,
        },
    );
    s.more.calendar_note = match std::fs::write(&path, text) {
        Ok(()) => format!(
            "Saved to {}. Open it to add everything to your calendar.",
            path.display()
        ),
        Err(e) => {
            s.settings.error = format!("Could not save the calendar: {e}");
            String::new()
        }
    };
}

fn set_quiet(s: &mut State, end: &str, text: &str) -> bool {
    let Some(quiet) = profile_quiet_hours(&s.profile) else {
        return false;
    };
    // Half-typed is normal: say so quietly, and keep the last good time.
    let Some(mins) = classping_domain::typed::parse_clock(text) else {
        s.more.quiet_error = "Use a time like 10:00 PM or 22:00.".into();
        return true;
    };
    s.more.quiet_error.clear();
    let next = match end {
        "from" => move_quiet_hours(quiet, Some(mins), None),
        _ => move_quiet_hours(quiet, None, Some(mins)),
    };
    s.profile = with_quiet_hours(&s.profile, Some(next));
    report(s.db.save_profile(&s.profile, now_ms()));
    true
}

// ── wiring ───────────────────────────────────────────────────────────────

pub fn wire(window: &AppWindow, state: &Rc<RefCell<State>>) {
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
    let g = window.global::<ProfileMore>();
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_quiet(move |end, text| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            if set_quiet(&mut s, &end, &text) {
                // Only the sentence: rewriting the field being typed in would
                // fight the typing ("9" must not become "9:00 AM").
                let mut d = w.global::<ProfileMore>().get_data();
                let n = now();
                d.quiet_error = s.more.quiet_error.clone().into();
                d.quiet_line = quiet_line(
                    profile_quiet_hours(&s.profile),
                    (n.hour() * 60 + n.minute()) as u16,
                )
                .into();
                w.global::<ProfileMore>().set_data(d);
            }
        });
    }
    g.on_calendar(act(|_, s| save_calendar(s)));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_clear_ask(move |ask| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.more.confirm_clear = ask;
            s.more.cleared = false;
            s.more.clear_error.clear();
            show(&w, &s);
        });
    }
    g.on_clear_now(act(clear_now));
    g.on_undo_restore(act(undo_restore));
    g.on_keep_restore(act(|_, s| s.more.before_restore = None));
    {
        // The card asks as it appears, which can be in the middle of a redraw
        // that already holds the state: take a turn first.
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_email_load(move || {
            let (weak, st) = (weak.clone(), Rc::clone(&st));
            Timer::single_shot(Duration::ZERO, move || {
                let inner = Rc::clone(&st);
                when_free(&st, move || {
                    let Some(w) = weak.upgrade() else { return };
                    let mut s = inner.borrow_mut();
                    if s.more.email.is_some() || s.more.email_loading || account_id(&s).is_none() {
                        return;
                    }
                    s.more.email_loading = true;
                    s.more.email_failed = false;
                    send(&w, &s, Job::EmailLoad, "GET", "/api/email/prefs", None);
                    show(&w, &s);
                });
            });
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_email_flip(move |i| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            let Some(before) = s.more.email.clone() else {
                return;
            };
            let Some((next, body)) = usize::try_from(i).ok().and_then(|i| before.flip(i)) else {
                return;
            };
            s.more.email = Some(next);
            s.more.email_error.clear();
            send(
                &w,
                &s,
                Job::EmailSave(before),
                "PUT",
                "/api/email/prefs",
                Some(body),
            );
            show(&w, &s);
        });
    }
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_star(move |n| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.more.stars = u8::try_from(n).unwrap_or(0).min(5);
            s.more.review_error.clear();
            show(&w, &s);
        });
    }
    {
        let st = Rc::clone(state);
        g.on_review_text(move |text| {
            st.borrow_mut().more.review = text.chars().take(MAX_REVIEW).collect();
        });
    }
    g.on_review_send(act(|w, s| {
        if s.more.stars == 0 || s.more.review_busy {
            return;
        }
        s.more.review_busy = true;
        s.more.review_error.clear();
        let body = review_body(s.more.stars, &s.more.review, &s.profile.username);
        send(w, s, Job::Review, "POST", "/api/feedback", Some(body));
    }));
    g.on_review_again(act(|_, s| {
        s.more.stars = 0;
        s.more.review.clear();
        s.more.review_sent = false;
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_delete_ask(move |ask| {
            let Some(w) = weak.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.more.confirm_delete = ask;
            s.more.delete_error.clear();
            show(&w, &s);
        });
    }
    g.on_delete_now(act(|w, s| {
        if s.more.deleting || account_id(s).is_none() {
            return;
        }
        s.more.deleting = true;
        s.more.delete_error.clear();
        // Stop whatever is in flight: see `More::deleting`.
        s.sync.reset();
        send(w, s, Job::Delete, "DELETE", "/api/account", None);
    }));
    {
        let (weak, st) = (window.as_weak(), Rc::clone(state));
        g.on_arrived(move || {
            let weak = weak.clone();
            let inner = Rc::clone(&st);
            when_free(&st, move || {
                if let Some(w) = weak.upgrade() {
                    arrived(&w, &mut inner.borrow_mut());
                }
            });
        });
    }
}

/// Signing in or out starts every card afresh: they belong to one account.
pub fn forget_account(s: &mut State) {
    let inbox = Arc::clone(&s.more.inbox);
    s.more = More {
        inbox,
        ..More::default()
    };
}

/// Dev-only: the signed-in cards without an account, for snapshots.
pub fn demo(s: &mut State) {
    s.auth.lock().unwrap_or_else(|e| e.into_inner()).credential = Some(classping_sync::auth::Credential {
        device_token: String::new(),
        client_id: String::new(),
        session_id: String::new(),
        account: classping_sync::auth::Account {
            user_id: "user_demo".into(),
            email: "sam@example.com".into(),
            display_name: "Sam Rivera".into(),
        },
    });
    s.more.email = EmailPrefs::from_reply(&json!({"preClass": true, "assignmentDue": true, "weekly": true}));
    s.more.stars = 4;
    s.more.confirm_delete = true;
    s.more.confirm_clear = true;
    s.more.before_restore = Some((
        s.scope.clone(),
        Snapshot {
            classes: Vec::new(),
            tasks: Vec::new(),
            profile: None,
            kept: Default::default(),
        },
    ));
}

/// Back to the planner that belongs to no account.
pub fn reopen_anonymous(s: &mut State) {
    match Database::open(&s.base_db_path) {
        Ok(db) => {
            s.db = db;
            s.db_path = s.base_db_path.clone();
            s.scope = "anonymous".into();
            report(s.reload());
            load_task_choices(s);
        }
        Err(error) => eprintln!("could not reopen the anonymous planner: {error}"),
    }
}
