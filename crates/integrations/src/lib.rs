//! Operating-system services, behind small traits.
//!
//! Reminders, the tray, login startup, secure token storage and deep links all
//! differ between macOS and Windows. Each gets a trait here and one adapter per
//! OS (RustPrep phase 4), so the app and its tests depend on the trait, never on
//! an OS API. Only the in-memory fakes exist so far.

use std::sync::Mutex;

/// A notification the OS shows, such as "Biology starts in 10 minutes".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

pub trait Notifier: Send + Sync {
    fn notify(&self, notice: Notice) -> Result<(), String>;
}

/// Records notices instead of showing them; for tests and headless runs.
#[derive(Debug, Default)]
pub struct RecordingNotifier {
    sent: Mutex<Vec<Notice>>,
}

impl RecordingNotifier {
    pub fn sent(&self) -> Vec<Notice> {
        self.sent.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl Notifier for RecordingNotifier {
    fn notify(&self, notice: Notice) -> Result<(), String> {
        self.sent.lock().map_err(|e| e.to_string())?.push(notice);
        Ok(())
    }
}

/// Where tokens live: Keychain on macOS, Credential Manager on Windows.
/// Never SQLite, logs or the repository (RustPrep, Identity).
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_notifier_keeps_order() {
        let n = RecordingNotifier::default();
        n.notify(Notice {
            title: "a".into(),
            body: String::new(),
        })
        .unwrap();
        n.notify(Notice {
            title: "b".into(),
            body: String::new(),
        })
        .unwrap();
        let titles: Vec<String> = n.sent().into_iter().map(|x| x.title).collect();
        assert_eq!(titles, ["a", "b"]);
    }
}
