//! Operating-system services, behind small traits.
//!
//! Reminders, the tray, login startup, secure token storage and deep links all
//! differ between macOS and Windows. Each gets a trait here and one adapter per
//! OS (RustPrep phase 4), so the app and its tests depend on the trait, never on
//! an OS API. Only the in-memory fakes and the link opener exist so far.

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

/// Opens a web or mail link in the user's default browser or mail app.
///
/// Callers pass only addresses the note parser's `safe_href` allowed
/// (`http(s):` and `mailto:`), so a `javascript:` link from a synced note can
/// never reach the OS.
pub trait LinkOpener {
    fn open(&self, url: &str) -> Result<(), String>;
}

/// The OS's own opener: `open` on macOS, `explorer` on Windows,
/// `xdg-open` elsewhere. The URL goes as one argument, never through a shell,
/// so characters like `&` in a query can't split it into commands.
#[derive(Debug, Default)]
pub struct SystemLinkOpener;

impl LinkOpener for SystemLinkOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        let program = if cfg!(target_os = "macos") {
            "open"
        } else if cfg!(target_os = "windows") {
            "explorer"
        } else {
            "xdg-open"
        };
        let mut child = std::process::Command::new(program)
            .arg(url)
            .spawn()
            .map_err(|e| e.to_string())?;
        // The opener exits at once; wait for it off the UI thread so it
        // doesn't linger as a zombie process.
        std::thread::spawn(move || child.wait());
        Ok(())
    }
}

/// Records links instead of opening them; for tests.
#[derive(Debug, Default)]
pub struct RecordingLinkOpener {
    opened: Mutex<Vec<String>>,
}

impl RecordingLinkOpener {
    pub fn opened(&self) -> Vec<String> {
        self.opened.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl LinkOpener for RecordingLinkOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        self.opened
            .lock()
            .map_err(|e| e.to_string())?
            .push(url.to_owned());
        Ok(())
    }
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

    #[test]
    fn recording_opener_keeps_links_in_order() {
        let o = RecordingLinkOpener::default();
        o.open("https://a.test").unwrap();
        o.open("mailto:b@c.test").unwrap();
        assert_eq!(o.opened(), ["https://a.test", "mailto:b@c.test"]);
    }
}
