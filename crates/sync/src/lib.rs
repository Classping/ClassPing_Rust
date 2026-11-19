//! Where the student's work is, said honestly.
//!
//! Port of the status half of the web's `lib/sync.ts`. "Synced" is only shown
//! after the server acknowledges a change (decision C-3); until sign-in and the
//! Supabase adapter exist (RustPrep phase 3) the desktop is always "Saved on
//! this device", which is true: the SQLite commit already happened.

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

#[cfg(test)]
mod tests {
    use super::*;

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
