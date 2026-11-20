//! "Open at login", off unless the student turns it on.
//!
//! macOS gets a LaunchAgent in `~/Library/LaunchAgents`, Windows a value under
//! the current user's `Run` key: both per user, no admin prompt. A login launch
//! passes `--hidden`, so ClassPing starts in the menu bar / tray, not in your face.

use std::path::Path;

/// The flag a login launch carries.
pub const HIDDEN_ARG: &str = "--hidden";

pub trait LoginItem: Send + Sync {
    fn is_enabled(&self) -> Result<bool, String>;
    fn set_enabled(&self, on: bool) -> Result<(), String>;
}

pub struct SystemLoginItem {
    inner: auto_launch::AutoLaunch,
}

/// How the OS should start `exe`. Windows reads the `Run` value as a command
/// line, so a path with spaces ("C:\Users\Ada Lovelace\…") must be quoted;
/// `auto-launch` doesn't. A LaunchAgent takes the bare path as one argument.
pub fn launch_target(exe: &Path, windows: bool) -> String {
    let path = exe.display().to_string();
    if windows { format!("\"{path}\"") } else { path }
}

impl SystemLoginItem {
    /// `label` names the entry: the LaunchAgent's label on macOS, the `Run`
    /// value's name on Windows.
    pub fn new(label: &str, exe: &Path) -> Result<Self, String> {
        let inner = auto_launch::AutoLaunchBuilder::new()
            .set_app_name(label)
            .set_app_path(&launch_target(exe, cfg!(target_os = "windows")))
            .set_use_launch_agent(true)
            .set_args(&[HIDDEN_ARG])
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { inner })
    }
}

impl LoginItem for SystemLoginItem {
    fn is_enabled(&self) -> Result<bool, String> {
        self.inner.is_enabled().map_err(|e| e.to_string())
    }

    fn set_enabled(&self, on: bool) -> Result<(), String> {
        if on {
            self.inner.enable()
        } else {
            self.inner.disable()
        }
        .map_err(|e| e.to_string())
    }
}

/// Remembers the switch instead of touching the OS; for tests.
#[derive(Debug, Default)]
pub struct MemoryLoginItem {
    on: std::sync::Mutex<bool>,
}

impl LoginItem for MemoryLoginItem {
    fn is_enabled(&self) -> Result<bool, String> {
        self.on.lock().map(|on| *on).map_err(|e| e.to_string())
    }

    fn set_enabled(&self, on: bool) -> Result<(), String> {
        *self.on.lock().map_err(|e| e.to_string())? = on;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_paths_are_quoted_and_mac_paths_are_not() {
        let exe = Path::new("C:/Users/Ada Lovelace/AppData/Local/Programs/ClassPing/ClassPing.exe");
        assert_eq!(
            launch_target(exe, true),
            "\"C:/Users/Ada Lovelace/AppData/Local/Programs/ClassPing/ClassPing.exe\""
        );
        let app = Path::new("/Applications/ClassPing.app/Contents/MacOS/classping");
        assert_eq!(
            launch_target(app, false),
            "/Applications/ClassPing.app/Contents/MacOS/classping"
        );
    }

    #[test]
    fn the_memory_item_remembers() {
        let item = MemoryLoginItem::default();
        assert!(!item.is_enabled().unwrap());
        item.set_enabled(true).unwrap();
        assert!(item.is_enabled().unwrap());
    }
}
