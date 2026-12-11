//! Sync: where the student's work is, said honestly, and how this device's
//! rows are reconciled with the server's.
//!
//! - `hash`, `row`, `merge`: the three-way merge (web `lib/merge.ts`).
//! - this file: the status chip and its rules (web `lib/sync.ts`): "Synced"
//!   only after the server acknowledges (decision C-3), retry backoff, error
//!   wording, and the gate that stops a device pushing before its first
//!   successful pull.
//!
//! Pure: no network, no clock. The Supabase client (3b) and sign-in (3c)
//! drive these functions; until then the desktop is "Saved on this device",
//! which is true, since the SQLite commit already happened.

pub mod account_client;
pub mod auth;
pub mod brightspace;
pub mod client;
pub mod columns;
pub mod engine;
pub mod hash;
pub mod import_client;
pub mod imports;
pub mod map;
pub mod merge;
#[cfg(test)]
mod mock;
pub mod notes;
pub mod planner;
pub mod row;
pub mod update;

use classping_domain::recovery::is_cache_stale;

/// The status chip's states, the same five the web uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncStatus {
    /// Committed to the local database; this device is the only copy.
    Saved {
        pending: usize,
    },
    Syncing,
    /// The server has acknowledged every change.
    Synced,
    Offline {
        pending: usize,
    },
    Error {
        message: Option<String>,
    },
}

impl SyncStatus {
    /// Short label for the status chip.
    pub fn label(&self) -> String {
        match self {
            Self::Saved { .. } => "Saved on this device".into(),
            Self::Syncing => "Syncing…".into(),
            Self::Synced => "Synced".into(),
            Self::Offline { pending: 0 } => "Offline".into(),
            Self::Offline { pending } => {
                format!(
                    "Offline, {pending} change{} waiting",
                    if *pending == 1 { "" } else { "s" }
                )
            }
            Self::Error { message } => message.clone().unwrap_or_else(|| "Sync problem".into()),
        }
    }

    /// The dot beside the label: good, warning or danger.
    pub fn tone(&self) -> Tone {
        match self {
            Self::Error { .. } => Tone::Danger,
            Self::Offline { .. } => Tone::Warn,
            _ => Tone::Good,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Warn,
    Danger,
}

impl SyncStatus {
    /// Changes waiting for the server, in the states that count them.
    pub fn pending(&self) -> usize {
        match self {
            Self::Saved { pending } | Self::Offline { pending } => *pending,
            _ => 0,
        }
    }

    /// The longer line for Settings (`syncDetail`): where the data actually
    /// is. `last_synced` is the last acknowledgement already worded
    /// ("6 minutes ago", see [`relative_time`]), or `None` if never.
    pub fn detail(&self, last_synced: Option<&str>) -> String {
        match (self, last_synced) {
            (Self::Saved { pending: 0 }, _) => "Your work is saved on this device.".into(),
            (Self::Saved { .. }, _) => {
                "Your changes are on this device. They'll go to the cloud when you're signed in and online."
                    .into()
            }
            (Self::Syncing, _) => "Sending your latest changes…".into(),
            (Self::Synced, Some(ago)) => format!("Everything is backed up. Last synced {ago}."),
            (Self::Synced, None) => "Everything is backed up.".into(),
            (Self::Offline { .. }, Some(ago)) => format!(
                "You're offline. Changes are safe on this device and will sync automatically. Last synced {ago}."
            ),
            (Self::Offline { .. }, None) => {
                "You're offline. Changes are safe on this device and will sync when you reconnect.".into()
            }
            (Self::Error { message }, _) => format!(
                "{} Your work is still saved on this device.",
                message.as_deref().unwrap_or("Something went wrong syncing.")
            ),
        }
    }
}

/// "just now", "6 minutes ago", "yesterday", "12 days ago" (`relativeTime`).
/// `None` from 30 days on, where the web prints a date: the caller formats
/// it in the local zone.
pub fn relative_time(at_ms: i64, now_ms: i64) -> Option<String> {
    // JavaScript's Math.round: halves go up.
    let round = |n: f64| (n + 0.5).floor() as i64;
    let secs = round(((now_ms - at_ms).max(0)) as f64 / 1000.0);
    if secs < 45 {
        return Some("just now".into());
    }
    let unit = |n: i64, word: &str| format!("{n} {word}{} ago", if n == 1 { "" } else { "s" });
    let mins = round(secs as f64 / 60.0);
    if mins < 60 {
        return Some(unit(mins, "minute"));
    }
    let hours = round(mins as f64 / 60.0);
    if hours < 24 {
        return Some(unit(hours, "hour"));
    }
    let days = round(hours as f64 / 24.0);
    match days {
        1 => Some("yesterday".into()),
        d if d < 30 => Some(format!("{d} days ago")),
        _ => None,
    }
}

/// Retry backoff for a failed push, in ms: fast first (most failures are a
/// dropped connection that's already back), topping out at half a minute.
pub const RETRY_DELAYS_MS: [u64; 5] = [1_000, 3_000, 8_000, 20_000, 30_000];

pub fn retry_delay(attempt: usize) -> u64 {
    RETRY_DELAYS_MS[attempt.min(RETRY_DELAYS_MS.len() - 1)]
}

/// Is this the kind of failure a fresh token can fix (`isAuthError`)? A
/// stale cached JWT is the usual cause, so the client refreshes and retries
/// rather than asking the student to sign in.
pub fn is_auth_error(message: &str) -> bool {
    let lower = message.to_lowercase();
    lower.contains("jwt") || lower.contains("401") || lower.contains("unauthor")
}

/// A server or network error, said so a student can act on it
/// (`describeSyncError`).
pub fn describe_sync_error(message: &str) -> String {
    let lower = message.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if is_auth_error(message) {
        "Your session expired. Sign in again to keep syncing."
    } else if has(&["quota", "storage", "full"]) {
        "There's no room left to save more. Free some space and try again."
    } else if has(&["row-level security", "policy"]) {
        "This account isn't allowed to save that. Sign out and back in."
    } else if has(&["fetch", "network"]) {
        "Couldn't reach the server."
    } else {
        "Couldn't save your latest changes to the cloud."
    }
    .into()
}

/// What a failed pull means for the chip. A device that hasn't reconciled
/// in longer than the deletion window may hold rows the server has purged;
/// it must not push until a pull succeeds ([`can_push`]), and the student
/// should be told the device is out of date rather than read silence as
/// agreement.
pub fn pull_failed(offline: bool, error: &str, last_synced_at: Option<i64>, now_ms: i64) -> SyncStatus {
    if is_cache_stale(last_synced_at, now_ms) {
        return SyncStatus::Error {
            message: Some(
                "This device hasn't synced in over a month. Reconnect to bring it up to date before making more changes."
                    .into(),
            ),
        };
    }
    if offline {
        // The count of waiting changes is filled in by the push side.
        SyncStatus::Offline { pending: 0 }
    } else {
        SyncStatus::Error {
            message: Some(describe_sync_error(error)),
        }
    }
}

/// The initial-pull gate: nothing is pushed until this device has pulled
/// and merged at least once for the signed-in account, and the rows in
/// memory belong to that account. Pushing before that would treat every
/// row deleted elsewhere as new work, and could write one student's rows
/// into another's account.
pub fn can_push(signed_in: bool, pulled_for_account: bool) -> bool {
    signed_in && pulled_for_account
}

/// The chip after a push is computed: nothing waiting is "Synced" (unless
/// an error is showing, which stays until something succeeds).
pub fn after_diff(previous: &SyncStatus, pending: usize) -> SyncStatus {
    match (previous, pending) {
        (SyncStatus::Error { .. }, 0) => previous.clone(),
        (_, 0) => SyncStatus::Synced,
        (SyncStatus::Offline { .. }, n) => SyncStatus::Offline { pending: n },
        (_, _) => SyncStatus::Syncing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use classping_domain::recovery::RETENTION_MS;

    #[test]
    fn details_say_where_the_work_is() {
        assert_eq!(
            SyncStatus::Saved { pending: 0 }.detail(None),
            "Your work is saved on this device."
        );
        assert!(
            SyncStatus::Saved { pending: 2 }
                .detail(None)
                .contains("signed in and online")
        );
        assert_eq!(
            SyncStatus::Synced.detail(Some("6 minutes ago")),
            "Everything is backed up. Last synced 6 minutes ago."
        );
        assert_eq!(
            SyncStatus::Error { message: None }.detail(None),
            "Something went wrong syncing. Your work is still saved on this device."
        );
        assert!(
            SyncStatus::Offline { pending: 1 }
                .detail(None)
                .ends_with("when you reconnect.")
        );
    }

    #[test]
    fn relative_time_reads_like_the_web() {
        let now = 1_800_000_000_000_i64;
        let ago = |ms: i64| relative_time(now - ms, now);
        assert_eq!(ago(10_000).as_deref(), Some("just now"));
        assert_eq!(ago(6 * 60_000).as_deref(), Some("6 minutes ago"));
        assert_eq!(ago(60_000).as_deref(), Some("1 minute ago"));
        assert_eq!(ago(3 * 3_600_000).as_deref(), Some("3 hours ago"));
        assert_eq!(ago(26 * 3_600_000).as_deref(), Some("yesterday"));
        assert_eq!(ago(12 * 86_400_000).as_deref(), Some("12 days ago"));
        assert_eq!(ago(40 * 86_400_000), None);
        assert_eq!(relative_time(now + 5_000, now).as_deref(), Some("just now"));
    }

    #[test]
    fn retries_back_off_then_hold() {
        let delays: Vec<_> = (0..7).map(retry_delay).collect();
        assert_eq!(delays, [1_000, 3_000, 8_000, 20_000, 30_000, 30_000, 30_000]);
    }

    #[test]
    fn errors_are_said_so_a_student_can_act() {
        assert!(is_auth_error("JWT expired"));
        assert!(is_auth_error("HTTP 401"));
        assert!(!is_auth_error("network down"));
        assert_eq!(
            describe_sync_error("JWT expired"),
            "Your session expired. Sign in again to keep syncing."
        );
        assert!(describe_sync_error("disk quota exceeded").starts_with("There's no room"));
        assert!(
            describe_sync_error("new row violates row-level security policy").starts_with("This account")
        );
        assert_eq!(
            describe_sync_error("error sending request (fetch)"),
            "Couldn't reach the server."
        );
        assert_eq!(
            describe_sync_error("500"),
            "Couldn't save your latest changes to the cloud."
        );
    }

    #[test]
    fn a_failed_pull_names_a_stale_device() {
        let now = 100 * RETENTION_MS;
        assert_eq!(
            pull_failed(true, "", Some(now - 1000), now),
            SyncStatus::Offline { pending: 0 }
        );
        let stale = pull_failed(true, "", Some(now - RETENTION_MS - 1), now);
        assert!(stale.label().contains("over a month"));
        assert_eq!(
            pull_failed(false, "fetch failed", None, now).label(),
            "Couldn't reach the server."
        );
    }

    #[test]
    fn nothing_pushes_before_the_first_pull_for_this_account() {
        assert!(!can_push(false, false));
        assert!(!can_push(true, false));
        assert!(can_push(true, true));
    }

    #[test]
    fn the_chip_after_a_diff() {
        assert_eq!(after_diff(&SyncStatus::Syncing, 0), SyncStatus::Synced);
        assert_eq!(after_diff(&SyncStatus::Synced, 2), SyncStatus::Syncing);
        assert_eq!(
            after_diff(&SyncStatus::Offline { pending: 1 }, 3),
            SyncStatus::Offline { pending: 3 }
        );
        let err = SyncStatus::Error {
            message: Some("x".into()),
        };
        assert_eq!(after_diff(&err, 0), err);
        assert_eq!(SyncStatus::Offline { pending: 3 }.pending(), 3);
    }

    #[test]
    fn labels_match_the_web() {
        assert_eq!(SyncStatus::Saved { pending: 0 }.label(), "Saved on this device");
        assert_eq!(SyncStatus::Offline { pending: 0 }.label(), "Offline");
        assert_eq!(
            SyncStatus::Offline { pending: 1 }.label(),
            "Offline, 1 change waiting"
        );
        assert_eq!(
            SyncStatus::Offline { pending: 3 }.label(),
            "Offline, 3 changes waiting"
        );
        assert_eq!(SyncStatus::Error { message: None }.label(), "Sync problem");
    }

    #[test]
    fn tone_follows_the_sidebar_dot() {
        assert_eq!(SyncStatus::Synced.tone(), Tone::Good);
        assert_eq!(SyncStatus::Offline { pending: 2 }.tone(), Tone::Warn);
        assert_eq!(SyncStatus::Error { message: None }.tone(), Tone::Danger);
    }
}
