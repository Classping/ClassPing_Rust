//! Operating-system services, behind small traits.
//!
//! Reminders, the tray, login startup, secure token storage and deep links all
//! differ between macOS and Windows. Each gets a trait here and one adapter per
//! OS (phase 4), so the app and its tests depend on the trait, never on
//! an OS API. The secure store uses Keychain on macOS and Credential Manager
//! on Windows through `keyring`; tests use the in-memory fake.

use std::sync::Mutex;

pub mod deep_link;
pub mod instance;
pub mod login;
pub mod sound;

/// Show or hide ClassPing in the macOS Dock and app switcher. Hidden while
/// it lives only in the menu bar, so a closed window doesn't leave a Dock
/// icon that seems to do nothing. A no-op elsewhere (Windows has the tray).
pub fn set_dock_visible(visible: bool) {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
        // AppKit may only be touched from the main thread; elsewhere, skip.
        let Some(mtm) = objc2::MainThreadMarker::new() else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let policy = if visible {
            NSApplicationActivationPolicy::Regular
        } else {
            NSApplicationActivationPolicy::Accessory
        };
        app.setActivationPolicy(policy);
        if visible {
            #[allow(deprecated)] // `activate` needs macOS 14; we support 11.
            app.activateIgnoringOtherApps(true);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = visible;
}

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

/// The real notifier: Notification Center on macOS, a toast on Windows.
///
/// `app_id` names the app to the OS. macOS uses the bundle identifier (an
/// unbundled development run shows under Finder instead); Windows uses the
/// AppUserModelID the installer stamps on the Start menu shortcut, without
/// which Windows drops the toast.
#[derive(Debug, Clone)]
pub struct SystemNotifier {
    #[cfg_attr(not(target_os = "windows"), allow(dead_code))]
    app_id: String,
}

impl SystemNotifier {
    pub fn new(app_id: impl Into<String>) -> Self {
        let app_id = app_id.into();
        #[cfg(target_os = "macos")]
        {
            // Only works for an identifier macOS knows (an installed bundle).
            // Failing leaves the default, so a dev run still shows notices.
            let _ = notify_rust::set_application(&app_id);
        }
        Self { app_id }
    }
}

impl Notifier for SystemNotifier {
    fn notify(&self, notice: Notice) -> Result<(), String> {
        let mut n = notify_rust::Notification::new();
        n.summary(&notice.title).body(&notice.body);
        #[cfg(target_os = "windows")]
        n.app_id(&self.app_id);
        n.show().map(|_| ()).map_err(|e| e.to_string())
    }
}

/// Where tokens live: Keychain on macOS, Credential Manager on Windows.
/// Never SQLite, logs or the repository (PHASES.md, Identity and data migration).
pub trait SecretStore: Send + Sync {
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// The platform credential vault. The service name is stable across releases;
/// each `key` becomes the account/name inside that service.
#[derive(Debug, Clone)]
pub struct SystemSecretStore {
    service: String,
}

impl SystemSecretStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, key: &str) -> Result<keyring::v1::Entry, String> {
        keyring::v1::Entry::new(&self.service, key).map_err(|e| e.to_string())
    }
}

impl SecretStore for SystemSecretStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        match self.entry(key)?.get_password() {
            Ok(value) => Ok(Some(value)),
            Err(keyring::v1::Error::NoEntry) => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.entry(key)?.set_password(value).map_err(|e| e.to_string())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        match self.entry(key)?.delete_credential() {
            Ok(()) | Err(keyring::v1::Error::NoEntry) => Ok(()),
            Err(error) => Err(error.to_string()),
        }
    }
}

/// A credential vault for unit tests. It deliberately has the same interface
/// as the OS vault so auth code never needs a test-only path.
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    values: Mutex<std::collections::BTreeMap<String, String>>,
}

impl SecretStore for MemorySecretStore {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self.values.lock().map_err(|e| e.to_string())?.get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.values
            .lock()
            .map_err(|e| e.to_string())?
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete(&self, key: &str) -> Result<(), String> {
        self.values.lock().map_err(|e| e.to_string())?.remove(key);
        Ok(())
    }
}

/// Opens a web or mail link in the user's default browser or mail app.
///
/// Callers pass only addresses the note parser's `safe_href` allowed
/// (`http(s):` and `mailto:`), so a `javascript:` link from a synced note can
/// never reach the OS.
pub trait LinkOpener {
    fn open(&self, url: &str) -> Result<(), String>;
}

/// The OS's own default-app opener: `ShellExecuteW` on Windows, `open` on
/// macOS and `xdg-open` elsewhere. The URL goes directly to an OS API or as
/// one process argument, never through a command shell, so characters like
/// `&` in a query cannot split it into commands.
#[derive(Debug, Default)]
pub struct SystemLinkOpener;

impl LinkOpener for SystemLinkOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        #[cfg(target_os = "windows")]
        return windows::open(url);

        #[cfg(not(target_os = "windows"))]
        {
            let program = if cfg!(target_os = "macos") {
                "open"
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
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod windows {
    //! The one Windows FFI call ClassPing needs for default-app launching.

    use std::iter;
    use std::ptr;

    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    pub fn open(target: &str) -> Result<(), String> {
        let verb: Vec<u16> = "open".encode_utf16().chain(iter::once(0)).collect();
        let target: Vec<u16> = target.encode_utf16().chain(iter::once(0)).collect();
        // SAFETY: both strings are NUL-terminated UTF-16 and live for the
        // duration of the call. Null optional arguments ask the shell to use
        // the current directory and no command-line parameters.
        let result = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                verb.as_ptr(),
                target.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        if result as isize <= 32 {
            Err(format!(
                "Windows could not open the target (ShellExecuteW code {})",
                result as isize
            ))
        } else {
            Ok(())
        }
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

    #[test]
    fn memory_secret_store_round_trips_and_delete_is_idempotent() {
        let store = MemorySecretStore::default();
        assert_eq!(store.get("session").unwrap(), None);
        store.set("session", "secret").unwrap();
        assert_eq!(store.get("session").unwrap().as_deref(), Some("secret"));
        store.delete("session").unwrap();
        store.delete("session").unwrap();
        assert_eq!(store.get("session").unwrap(), None);
    }
}
