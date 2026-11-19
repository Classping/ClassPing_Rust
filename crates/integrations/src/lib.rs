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

/// Whether the student asked the OS for less motion: macOS "Reduce motion"
/// (Accessibility > Display), or Windows "Animation effects" turned off.
/// The app then drops its springs and fades, like the web's
/// `prefers-reduced-motion`. `CLASSPING_REDUCE_MOTION=1` (or `0`) overrides it,
/// for testing. Any failure to ask means "no preference".
pub fn reduce_motion() -> bool {
    if let Ok(v) = std::env::var("CLASSPING_REDUCE_MOTION") {
        return v == "1";
    }
    let read = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
    };
    if cfg!(target_os = "macos") {
        read("defaults", &["read", "com.apple.universalaccess", "reduceMotion"])
            .is_some_and(|out| macos_reduce_motion(&out))
    } else if cfg!(target_os = "windows") {
        read(
            "reg",
            &[
                "query",
                r"HKCU\Control Panel\Desktop\WindowMetrics",
                "/v",
                "MinAnimate",
            ],
        )
        .is_some_and(|out| windows_animations_off(&out))
    } else {
        false
    }
}

/// `defaults read` prints `1` when Reduce motion is on.
pub fn macos_reduce_motion(stdout: &str) -> bool {
    stdout.trim() == "1"
}

/// `reg query` prints a line like `MinAnimate    REG_SZ    0`; Windows writes
/// 0 there when "Animation effects" is turned off.
pub fn windows_animations_off(stdout: &str) -> bool {
    stdout
        .lines()
        .find(|l| l.contains("MinAnimate"))
        .and_then(|l| l.split_whitespace().last())
        .is_some_and(|v| v == "0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_os_motion_settings() {
        assert!(macos_reduce_motion("1\n"));
        assert!(!macos_reduce_motion("0\n"));
        assert!(!macos_reduce_motion(""));
        let off = "\r\nHKEY_CURRENT_USER\\Control Panel\\Desktop\\WindowMetrics\r\n    MinAnimate    REG_SZ    0\r\n";
        assert!(windows_animations_off(off));
        assert!(!windows_animations_off(
            &off.replace("REG_SZ    0", "REG_SZ    1")
        ));
        assert!(!windows_animations_off("ERROR: not found"));
    }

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
