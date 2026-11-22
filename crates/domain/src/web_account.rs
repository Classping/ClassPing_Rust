//! What the desktop says to, and hears from, the web's account routes: email
//! preferences, a star rating, the photo and deleting the account.
//!
//! Port of iOS `Logic/WebCalls.swift` (tests from `WebCallsTests.swift`) over
//! the web's `app/api/email/prefs`, `/feedback`, `/avatar` and `/account`.
//! iOS has five email streams; the web has six (it added online check-ins),
//! and the web wins (C-1).

use serde_json::{Map, Value, json};

/// An answer, or `status: 0` when there wasn't one.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
}

impl Reply {
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    /// The server's own sentence for what went wrong.
    pub fn message(&self) -> Option<&str> {
        self.body
            .get("message")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|m| !m.is_empty())
    }

    /// The server didn't take the sign-in: a 401, a redirect to a sign-in
    /// page, or a 404 hiding a protected route. Ask for a fresh session once.
    pub fn token_refused(&self) -> bool {
        self.status == 401 || self.status == 404 || (300..400).contains(&self.status)
    }
}

pub const OFFLINE: &str = "Couldn't reach the server. Check your connection and try again.";
pub const SIGNED_OUT: &str = "Your session expired. Sign out and back in, then try again.";

// ── email ────────────────────────────────────────────────────────────────

/// (the server's key, its switch, the line under it), in the web's order.
pub const EMAIL_STREAMS: [(&str, &str, &str); 6] = [
    (
        "checkin",
        "Online class check-ins",
        "At the time you chose for a fully online class.",
    ),
    (
        "preClass",
        "Before class",
        "A heads-up email before each class starts.",
    ),
    (
        "postClass",
        "After class",
        "A prompt to log anything the class assigned.",
    ),
    (
        "assignmentDue",
        "Assignment due soon",
        "A day before and an hour before each assignment is due.",
    ),
    (
        "dailyDigest",
        "End-of-day digest",
        "What's still open, once the school day is done.",
    ),
    (
        "weekly",
        "Week ahead",
        "Sunday evening: your classes and what's due this week.",
    ),
];

/// The settings the server holds. Not part of the planner: the server sends
/// the email, so turning one off has to work even if this device never syncs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmailPrefs {
    pub streams: [bool; 6],
    /// Used an email's Unsubscribe link: none at all, whatever the switches say.
    pub unsubscribed_all: bool,
}

impl EmailPrefs {
    pub fn from_reply(body: &Value) -> Option<Self> {
        let o = body.as_object()?;
        let on = |k: &str| o.get(k).and_then(Value::as_bool).unwrap_or(false);
        Some(Self {
            streams: EMAIL_STREAMS.map(|(key, _, _)| on(key)),
            unsubscribed_all: on("unsubscribedAll"),
        })
    }

    pub fn is_on(&self, i: usize) -> bool {
        self.streams.get(i).copied().unwrap_or(false) && !self.unsubscribed_all
    }

    /// Flip one switch: what to show at once, and what to send. Turning any
    /// on also lifts "unsubscribed from all", or the switch would read on and
    /// still send nothing.
    pub fn flip(&self, i: usize) -> Option<(Self, Value)> {
        let (key, _, _) = EMAIL_STREAMS.get(i)?;
        let on = !self.is_on(i);
        let mut next = self.clone();
        next.streams[i] = on;
        let mut body = Map::from_iter([((*key).to_owned(), json!(on))]);
        if on && self.unsubscribed_all {
            next.unsubscribed_all = false;
            body.insert("unsubscribedAll".into(), json!(false));
        }
        Some((next, Value::Object(body)))
    }
}

// ── the review ───────────────────────────────────────────────────────────

pub const MAX_REVIEW: usize = 4000;

pub fn review_word(stars: u8) -> &'static str {
    match stars {
        1 => "Not for me",
        2 => "It's rough",
        3 => "It's alright",
        4 => "Really like it",
        5 => "Love it!",
        _ => "",
    }
}

pub fn review_body(stars: u8, message: &str, name: &str) -> Value {
    json!({"kind": "review", "rating": stars, "message": message, "name": name})
}

pub fn review_problem(reply: &Reply) -> String {
    if reply.status == 0 {
        OFFLINE.into()
    } else if reply.token_refused() {
        SIGNED_OUT.into()
    } else {
        reply
            .message()
            .unwrap_or("That didn't send. Please try again.")
            .into()
    }
}

// ── the photo ────────────────────────────────────────────────────────────

/// The photo's https address, or `None` to keep it inside the profile. The
/// server keeps one file per account at one address, so the upload's time goes
/// on the end or every device would keep showing its cached old photo.
pub fn uploaded_photo(reply: &Reply, now_ms: i64) -> Option<String> {
    let url = reply.body.get("url").and_then(Value::as_str)?;
    let join = if url.contains('?') { '&' } else { '?' };
    (reply.ok() && url.starts_with("https://")).then(|| format!("{url}{join}v={now_ms}"))
}

// ── deleting the account ─────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteOutcome {
    Deleted,
    /// The server wants a recent sign-in first. Nothing was deleted.
    NeedsFreshSignIn,
    /// It didn't work; the words say how far it got.
    Failed(String),
}

pub fn delete_outcome(reply: &Reply) -> DeleteOutcome {
    let flag = |k: &str| reply.body.get(k).and_then(Value::as_bool) == Some(true);
    if reply.ok() {
        return DeleteOutcome::Deleted;
    }
    if reply.status == 403 && reply.body.get("clerk_error").is_some() {
        return DeleteOutcome::NeedsFreshSignIn;
    }
    DeleteOutcome::Failed(
        if reply.status == 0 {
            OFFLINE
        } else if reply.token_refused() {
            SIGNED_OUT
        } else if flag("dataDeleted") {
            "Your data was removed, but the account itself couldn't be deleted. Please try again."
        } else if flag("partial") {
            "Some data may have been removed, but deletion didn't finish. Please retry to complete it."
        } else {
            "Couldn't delete your account. Please try again."
        }
        .into(),
    )
}

// ── the name, and clearing ───────────────────────────────────────────────

/// The name a sign-in fills in (iOS `AccountName.swift`), only while there
/// isn't one: a name typed here, or synced from the web, always wins.
pub fn name_to_fill(username: &str, account_name: &str) -> Option<String> {
    let name = account_name.split_whitespace().collect::<Vec<_>>().join(" ");
    (username.trim().is_empty() && !name.is_empty()).then_some(name)
}

/// The profile after "Clear all data" (web and iOS `clearData`): the term the
/// work was in goes, so a new planner is asked about its own.
pub fn cleared_profile(profile: &crate::Profile) -> crate::Profile {
    let mut next = profile.clone();
    next.term_start = None;
    next.term_end = None;
    next.finals_date = None;
    next.extra.remove("termName");
    next.extra.insert("termSetupPrompted".into(), json!(false));
    next
}

/// The progress documents after "Clear all data": the web's empty ones
/// (`emptyTrophyState`, `emptyXpState`, `emptyBossState`), written out rather
/// than removed so another device reads "none", not "unknown", and can't put
/// its own back. The pet isn't here: it stays.
pub fn cleared_progress() -> [(&'static str, Value); 3] {
    [
        (
            "trophies",
            json!({"streak": 0, "trophies": [], "awarded": [], "counted": [], "missed": []}),
        ),
        (
            "xp",
            json!({"xp": 0, "seenLevel": 1, "credited": [], "creditDay": "", "creditSpent": 0}),
        ),
        (
            "boss",
            json!({"current": null, "won": 0, "lost": 0, "lastResult": null}),
        ),
    ]
}

/// What "Clear all data" would erase, in words, or `None` for nothing
/// (iOS `describeClear`).
pub fn describe_clear(classes: usize, tasks: usize, grades: usize, notes: usize) -> Option<String> {
    let mut parts: Vec<String> = [
        (classes, "class", "classes"),
        (tasks, "assignment", "assignments"),
        (grades, "grade", "grades"),
        (notes, "note", "notes"),
    ]
    .into_iter()
    .filter(|(n, _, _)| *n > 0)
    .map(|(n, one, many)| format!("{n} {}", if n == 1 { one } else { many }))
    .collect();
    let last = parts.pop()?;
    Some(if parts.is_empty() {
        last
    } else {
        format!("{} and {last}", parts.join(", "))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(status: u16, body: Value) -> Reply {
        Reply { status, body }
    }

    #[test]
    fn a_refused_session_is_told_from_a_failure() {
        for status in [401, 404, 302] {
            assert!(reply(status, Value::Null).token_refused());
        }
        assert!(!reply(503, Value::Null).token_refused());
        assert_eq!(reply(400, json!({"message": " No "})).message(), Some("No"));
    }

    #[test]
    fn email_switches_follow_the_server_and_lift_the_opt_out() {
        let prefs =
            EmailPrefs::from_reply(&json!({"preClass": true, "weekly": true, "unsubscribedAll": true}))
                .unwrap();
        assert!((0..6).all(|i| !prefs.is_on(i)), "unsubscribed from everything");
        let (next, body) = prefs.flip(5).unwrap();
        assert!(
            next.is_on(5) && next.is_on(1),
            "lifting the opt-out brings the rest back"
        );
        assert_eq!(body, json!({"weekly": true, "unsubscribedAll": false}));
        let (off, body) = next.flip(5).unwrap();
        assert!(!off.is_on(5));
        assert_eq!(body, json!({"weekly": false}));
        assert!(EmailPrefs::from_reply(&json!("nope")).is_none());
        assert!(next.flip(6).is_none());
    }

    #[test]
    fn a_review_says_what_went_wrong() {
        assert_eq!(review_word(5), "Love it!");
        assert_eq!(review_body(4, "Nice", "Kelvin")["rating"], 4);
        assert_eq!(review_problem(&reply(0, Value::Null)), OFFLINE);
        assert_eq!(review_problem(&reply(401, Value::Null)), SIGNED_OUT);
        assert_eq!(
            review_problem(&reply(429, json!({"message": "Slow down"}))),
            "Slow down"
        );
        assert!(review_problem(&reply(500, Value::Null)).starts_with("That didn't send"));
    }

    #[test]
    fn only_an_https_photo_replaces_the_one_in_the_profile() {
        assert_eq!(
            uploaded_photo(&reply(200, json!({"url": "https://blob/x.jpg"})), 5).as_deref(),
            Some("https://blob/x.jpg?v=5")
        );
        assert_eq!(
            uploaded_photo(&reply(200, json!({"url": "data:image/png"})), 5),
            None
        );
        assert_eq!(uploaded_photo(&reply(501, json!({"url": "https://x"})), 5), None);
    }

    #[test]
    fn deleting_reports_how_far_it_got() {
        assert_eq!(delete_outcome(&reply(200, Value::Null)), DeleteOutcome::Deleted);
        assert_eq!(
            delete_outcome(&reply(403, json!({"clerk_error": {}}))),
            DeleteOutcome::NeedsFreshSignIn
        );
        let failed = |r: Reply| match delete_outcome(&r) {
            DeleteOutcome::Failed(m) => m,
            other => panic!("{other:?}"),
        };
        assert_eq!(failed(reply(0, Value::Null)), OFFLINE);
        assert_eq!(failed(reply(401, Value::Null)), SIGNED_OUT);
        assert!(failed(reply(500, json!({"dataDeleted": true}))).starts_with("Your data was removed"));
        assert!(failed(reply(500, json!({"partial": true}))).starts_with("Some data"));
        assert!(failed(reply(500, Value::Null)).starts_with("Couldn't delete"));
    }

    #[test]
    fn the_account_name_only_fills_an_empty_one() {
        assert_eq!(
            name_to_fill("  ", " Kelvin   Wilch ").as_deref(),
            Some("Kelvin Wilch")
        );
        assert_eq!(name_to_fill("KW", "Kelvin Wilch"), None);
        assert_eq!(name_to_fill("", " "), None);
    }

    #[test]
    fn clearing_forgets_the_term_and_keeps_the_rest() {
        let mut p = crate::Profile {
            username: "Sam".into(),
            term_start: chrono::NaiveDate::from_ymd_opt(2026, 9, 1),
            ..Default::default()
        };
        p.extra.insert("termName".into(), json!("Fall 2026"));
        p.extra.insert("termSetupPrompted".into(), json!(true));
        p.extra.insert("future".into(), json!(1));
        let c = cleared_profile(&p);
        assert_eq!((c.username.as_str(), c.term_start), ("Sam", None));
        assert!(!c.extra.contains_key("termName"));
        assert_eq!(c.extra["termSetupPrompted"], json!(false));
        assert_eq!(c.extra["future"], json!(1));
    }

    #[test]
    fn clearing_names_what_would_go() {
        assert_eq!(describe_clear(0, 0, 0, 0), None);
        assert_eq!(describe_clear(1, 0, 0, 0).as_deref(), Some("1 class"));
        assert_eq!(
            describe_clear(4, 6, 0, 1).as_deref(),
            Some("4 classes, 6 assignments and 1 note")
        );
    }
}
