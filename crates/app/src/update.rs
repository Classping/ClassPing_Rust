//! The About screen's update check (phase 4d) over `classping_sync::update`.
//!
//! Checked a few seconds after launch, every six hours while running, and
//! whenever the student asks.
//! Nothing downloads until they press Download, and nothing installs itself:
//! the verified installer is opened for them to run. Offline, the launch
//! check just says it couldn't check.

use std::sync::{Arc, Mutex};

use classping_sync::update::{Release, UpdateError};

/// The public half of the release signing key, set when CI builds the app
/// (`CLASSPING_UPDATE_PUBLIC_KEY`, a repository variable). Without it the
/// app never trusts a manifest, so a build without it can't update.
pub const PUBLIC_KEY: Option<&str> = option_env!("CLASSPING_UPDATE_PUBLIC_KEY");

/// What a background job reports back to the UI thread.
#[derive(Debug)]
pub enum Outcome {
    Checked(Result<Option<Release>, UpdateError>),
    Downloaded(Result<std::path::PathBuf, UpdateError>),
}

#[derive(Debug, Default)]
pub struct State {
    pub busy: bool,
    pub status: String,
    pub release: Option<Release>,
    pub inbox: Arc<Mutex<Option<Outcome>>>,
}

/// The status line after a check. `asked` is false for the quiet launch
/// check, which says nothing alarming when offline.
pub fn checked_message(result: &Result<Option<Release>, UpdateError>, current: &str, asked: bool) -> String {
    match result {
        Ok(Some(release)) => format!("ClassPing {} is available.", release.version),
        Ok(None) => format!("You're up to date ({current})."),
        Err(UpdateError::NotConfigured) => "Updates aren't set up in this build.".into(),
        Err(UpdateError::Network(_)) if !asked => String::new(),
        Err(UpdateError::Network(_)) => "Couldn't check for updates. Are you online?".into(),
        Err(error) => format!("Couldn't check for updates: {error}."),
    }
}

/// The status line once the installer is downloaded and opened.
pub fn opened_message(file: &std::path::Path) -> String {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if cfg!(target_os = "windows") {
        format!("Opened {name}. Follow the installer; it closes ClassPing and updates it.")
    } else {
        format!("Opened {name}. Quit ClassPing, then drag the new ClassPing into Applications.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> Release {
        Release {
            version: semver::Version::new(0, 2, 0),
            notes: String::new(),
            download: classping_sync::update::Download {
                url: String::new(),
                sha256: String::new(),
                size: 1,
            },
        }
    }

    #[test]
    fn the_launch_check_stays_quiet_offline_but_a_click_explains() {
        let offline = Err(UpdateError::Network("dns".into()));
        assert_eq!(checked_message(&offline, "0.1.0", false), "");
        assert!(checked_message(&offline, "0.1.0", true).contains("online"));
        assert_eq!(
            checked_message(&Ok(None), "0.1.0", true),
            "You're up to date (0.1.0)."
        );
        assert_eq!(
            checked_message(&Ok(Some(release())), "0.1.0", false),
            "ClassPing 0.2.0 is available."
        );
        assert_eq!(
            checked_message(&Err(UpdateError::BadSignature), "0.1.0", false),
            "Couldn't check for updates: the update's signature didn't verify."
        );
    }
}
