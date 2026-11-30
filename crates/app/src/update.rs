//! The About screen's updater (phase 4d) over `classping_sync::update`.
//!
//! Checked a few seconds after launch, every six hours while running, and
//! whenever the student asks. A verified release downloads in the background
//! into the cache; the student chooses when to install it. Offline, the
//! launch check stays quiet.
//!
//! This is the whole lifecycle as a pure state machine:
//!
//! ```text
//! idle ─check─▶ checking ─▶ up to date
//!                        └─▶ available ─▶ downloading (n%) ─▶ ready ─Install─▶ opened
//!                                                     └─▶ failed (retry)
//! ```
//!
//! `main.rs` owns the threads, the file system and Slint. It feeds each
//! result in through [`State::receive`] and does whatever [`Next`] says, so
//! every rule here is tested without a window or a network.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use classping_sync::update::{Release, UpdateError};

/// The public half of the release signing key, set when CI builds the app
/// (`CLASSPING_UPDATE_PUBLIC_KEY`, a repository variable). Without it the
/// app never trusts a manifest, so a build without it can't update.
pub const PUBLIC_KEY: Option<&str> = option_env!("CLASSPING_UPDATE_PUBLIC_KEY");

/// What a background job reports back to the UI thread.
#[derive(Debug)]
pub enum Outcome {
    /// `asked` is true for a button press, false for the quiet timed check.
    Checked {
        result: Result<Option<Release>, UpdateError>,
        asked: bool,
    },
    /// Bytes downloaded so far.
    Progress(u64),
    Downloaded(Result<PathBuf, UpdateError>),
}

/// Results waiting for the UI thread, oldest first. A queue rather than a
/// single slot so progress reports can't overwrite the final result.
pub type Inbox = Arc<Mutex<VecDeque<Outcome>>>;

/// The one background job that may run at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Job {
    Checking,
    Downloading,
}

/// What `main.rs` should do after a change of state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Nothing,
    /// Start downloading this release off the UI thread.
    Download(Release),
    /// Tell the student once that this release is ready to install.
    Notify(Release),
    /// Open the verified installer.
    Open(PathBuf),
}

/// What the About screen shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub status: String,
    /// Whether the install/retry button is shown, and its text.
    pub action: Option<String>,
    pub busy: bool,
}

#[derive(Debug, Default)]
pub struct State {
    job: Option<Job>,
    status: String,
    release: Option<Release>,
    staged: Option<PathBuf>,
    /// Windows must quit for its installer, so its wording differs.
    windows: bool,
    pub inbox: Inbox,
}

impl State {
    pub fn new(windows: bool) -> Self {
        Self {
            windows,
            ..Self::default()
        }
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The verified installer waiting to be opened, if any.
    pub fn staged(&self) -> Option<&Path> {
        self.staged.as_deref()
    }

    /// Start a check unless a job is already running. Returns whether to
    /// spawn the check worker.
    pub fn begin_check(&mut self, asked: bool) -> bool {
        if self.busy() {
            return false;
        }
        self.job = Some(Job::Checking);
        if asked {
            self.status = "Checking…".into();
        }
        true
    }

    /// Start downloading the known release, unless a job is running or it is
    /// already staged. Returns the release to download.
    fn begin_download(&mut self) -> Option<Release> {
        if self.busy() || self.staged.is_some() {
            return None;
        }
        let release = self.release.clone()?;
        self.job = Some(Job::Downloading);
        self.status = format!("Downloading ClassPing {}…", release.version);
        Some(release)
    }

    /// Feed in one result from a background job.
    pub fn receive(&mut self, outcome: Outcome, current: &str) -> Next {
        match outcome {
            Outcome::Checked { result, asked } => self.checked(result, current, asked),
            Outcome::Progress(done) => {
                if let (Some(Job::Downloading), Some(release)) = (self.job, &self.release) {
                    let pct = percent(done, release.download.size);
                    self.status = format!("Downloading ClassPing {}… {pct}%", release.version);
                }
                Next::Nothing
            }
            Outcome::Downloaded(Ok(file)) => {
                self.job = None;
                self.staged = Some(file);
                let Some(release) = self.release.clone() else {
                    return Next::Nothing;
                };
                self.status = ready_message(&release, self.windows);
                Next::Notify(release)
            }
            Outcome::Downloaded(Err(error)) => {
                self.job = None;
                self.staged = None;
                self.status = format!("The update didn't download: {error}. It will try again later.");
                Next::Nothing
            }
        }
    }

    fn checked(&mut self, result: Result<Option<Release>, UpdateError>, current: &str, asked: bool) -> Next {
        self.job = None;
        match result {
            Ok(Some(release)) if self.release.as_ref() == Some(&release) && self.staged.is_some() => {
                // The same version is already downloaded: keep saying it's
                // ready instead of going back to "is available".
                self.status = ready_message(&release, self.windows);
                Next::Nothing
            }
            Ok(Some(release)) => {
                if self.release.as_ref() != Some(&release) {
                    self.staged = None;
                }
                self.status = checked_message(&Ok(Some(release.clone())), current, asked);
                self.release = Some(release);
                // Also retries a download that failed last time.
                self.begin_download().map_or(Next::Nothing, Next::Download)
            }
            Ok(None) => {
                self.release = None;
                self.staged = None;
                self.status = checked_message(&Ok(None), current, asked);
                Next::Nothing
            }
            Err(error) => {
                // Keep any release and staged installer: they were verified,
                // and a failed check (offline, say) doesn't change that.
                let message = checked_message(&Err(error), current, asked);
                if !message.is_empty() {
                    self.status = message;
                }
                Next::Nothing
            }
        }
    }

    /// The Install / Retry button. `staged_exists` is whether the staged
    /// installer is still on disk: the OS may clear the cache at any time,
    /// and then the button downloads it again instead of failing forever.
    pub fn install(&mut self, staged_exists: bool) -> Next {
        if self.busy() {
            return Next::Nothing;
        }
        match self.staged.clone() {
            Some(file) if staged_exists => Next::Open(file),
            _ => {
                self.staged = None;
                self.begin_download().map_or(Next::Nothing, Next::Download)
            }
        }
    }

    /// After trying to open the installer. Returns whether ClassPing must
    /// now quit (Windows, so the installer can replace the running app).
    pub fn opened(&mut self, file: &Path, result: Result<(), String>) -> bool {
        match result {
            Ok(()) => {
                self.status = opened_message(file, self.windows);
                self.windows
            }
            Err(error) => {
                // Keep it staged so the button can try again.
                self.status = format!("Couldn't open {}: {error}", file.display());
                false
            }
        }
    }

    pub fn view(&self) -> View {
        let action = self.release.as_ref().map(|_| {
            if self.job == Some(Job::Downloading) {
                "Downloading…"
            } else if self.staged.is_none() {
                "Retry download"
            } else if self.windows {
                "Restart to install"
            } else {
                "Install update"
            }
            .to_owned()
        });
        View {
            status: self.status.clone(),
            action,
            busy: self.busy(),
        }
    }
}

/// Whole percent of `size` that `done` covers, never above 100.
pub fn percent(done: u64, size: u64) -> u64 {
    if size == 0 {
        return 100;
    }
    (done.saturating_mul(100) / size).min(100)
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

/// The status line once a verified installer is waiting. On Windows the
/// button quits ClassPing, so say so before the student presses it.
pub fn ready_message(release: &Release, windows: bool) -> String {
    if windows {
        format!(
            "ClassPing {} is ready. Restarting closes ClassPing while the installer runs.",
            release.version
        )
    } else {
        format!("ClassPing {} is ready to install.", release.version)
    }
}

/// The status line once the installer is opened.
pub fn opened_message(file: &Path, windows: bool) -> String {
    let name = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if windows {
        format!("Opened {name}. ClassPing will quit so the installer can update it.")
    } else {
        format!("Opened {name}. Quit ClassPing, then drag the new ClassPing into Applications.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(minor: u64) -> Release {
        Release {
            version: semver::Version::new(0, minor, 0),
            notes: String::new(),
            download: classping_sync::update::Download {
                url: String::new(),
                sha256: String::new(),
                size: 200,
            },
        }
    }

    fn found(minor: u64) -> Outcome {
        Outcome::Checked {
            result: Ok(Some(release(minor))),
            asked: false,
        }
    }

    fn staged() -> PathBuf {
        PathBuf::from("/cache/updates/ClassPing-0.3.0.dmg")
    }

    /// A state with 0.3.0 downloaded and ready.
    fn ready(windows: bool) -> State {
        let mut s = State::new(windows);
        assert!(s.begin_check(false));
        s.receive(found(3), "0.2.0");
        s.receive(Outcome::Downloaded(Ok(staged())), "0.2.0");
        s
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
            checked_message(&Ok(Some(release(2))), "0.1.0", false),
            "ClassPing 0.2.0 is available."
        );
        assert_eq!(
            checked_message(&Err(UpdateError::BadSignature), "0.1.0", false),
            "Couldn't check for updates: the update's signature didn't verify."
        );
    }

    #[test]
    fn only_one_job_runs_at_a_time() {
        let mut s = State::new(false);
        assert!(s.begin_check(true));
        assert_eq!(s.view().status, "Checking…");
        assert!(!s.begin_check(true), "no second check while one runs");
        assert_eq!(s.install(false), Next::Nothing);
    }

    #[test]
    fn a_found_release_downloads_without_a_click() {
        let mut s = State::new(false);
        s.begin_check(false);
        assert_eq!(s.receive(found(3), "0.2.0"), Next::Download(release(3)));
        assert!(s.busy());
        assert!(
            !s.begin_check(false),
            "the six-hourly check waits for the download"
        );
        let view = s.view();
        assert_eq!(view.status, "Downloading ClassPing 0.3.0…");
        assert_eq!(view.action.as_deref(), Some("Downloading…"));
    }

    #[test]
    fn download_progress_shows_a_percentage() {
        let mut s = State::new(false);
        s.begin_check(false);
        s.receive(found(3), "0.2.0");
        s.receive(Outcome::Progress(84), "0.2.0"); // 84 of 200 bytes.
        assert_eq!(s.view().status, "Downloading ClassPing 0.3.0… 42%");
        assert!(s.busy(), "progress doesn't end the job");
        assert_eq!(percent(500, 200), 100);
        assert_eq!(percent(0, 0), 100);
    }

    #[test]
    fn a_finished_download_is_ready_and_notifies() {
        let mut s = State::new(false);
        s.begin_check(false);
        s.receive(found(3), "0.2.0");
        assert_eq!(
            s.receive(Outcome::Downloaded(Ok(staged())), "0.2.0"),
            Next::Notify(release(3))
        );
        assert!(!s.busy());
        let view = s.view();
        assert_eq!(view.status, "ClassPing 0.3.0 is ready to install.");
        assert_eq!(view.action.as_deref(), Some("Install update"));
        assert_eq!(s.install(true), Next::Open(staged()));
    }

    #[test]
    fn rechecking_the_same_version_keeps_the_ready_line() {
        let mut s = ready(false);
        s.begin_check(false);
        assert_eq!(s.receive(found(3), "0.2.0"), Next::Nothing, "no second download");
        assert_eq!(s.view().status, "ClassPing 0.3.0 is ready to install.");
        // A quiet offline check doesn't wipe it either.
        s.begin_check(false);
        s.receive(
            Outcome::Checked {
                result: Err(UpdateError::Network("dns".into())),
                asked: false,
            },
            "0.2.0",
        );
        assert_eq!(s.view().status, "ClassPing 0.3.0 is ready to install.");
        assert_eq!(s.install(true), Next::Open(staged()));
    }

    #[test]
    fn a_newer_release_replaces_the_staged_one() {
        let mut s = ready(false);
        s.begin_check(false);
        assert_eq!(s.receive(found(4), "0.2.0"), Next::Download(release(4)));
        assert_eq!(s.view().status, "Downloading ClassPing 0.4.0…");
    }

    #[test]
    fn being_up_to_date_forgets_any_release() {
        let mut s = ready(false);
        s.begin_check(true);
        s.receive(
            Outcome::Checked {
                result: Ok(None),
                asked: true,
            },
            "0.3.0",
        );
        let view = s.view();
        assert_eq!(view.status, "You're up to date (0.3.0).");
        assert_eq!(view.action, None);
    }

    #[test]
    fn a_failed_download_can_be_retried_by_hand_or_by_the_next_check() {
        let mut s = State::new(false);
        s.begin_check(false);
        s.receive(found(3), "0.2.0");
        s.receive(Outcome::Downloaded(Err(UpdateError::HashMismatch)), "0.2.0");
        let view = s.view();
        assert!(view.status.starts_with("The update didn't download"));
        assert_eq!(view.action.as_deref(), Some("Retry download"));
        assert_eq!(s.install(false), Next::Download(release(3)));
        s.receive(
            Outcome::Downloaded(Err(UpdateError::Network("reset".into()))),
            "0.2.0",
        );
        s.begin_check(false);
        assert_eq!(s.receive(found(3), "0.2.0"), Next::Download(release(3)));
    }

    #[test]
    fn a_cleared_cache_downloads_again_instead_of_failing() {
        let mut s = ready(false);
        assert_eq!(s.install(false), Next::Download(release(3)));
        assert_eq!(s.view().action.as_deref(), Some("Downloading…"));
    }

    #[test]
    fn windows_says_it_will_restart_and_then_quits() {
        let mut s = ready(true);
        let view = s.view();
        assert_eq!(view.action.as_deref(), Some("Restart to install"));
        assert!(view.status.contains("closes ClassPing"));
        assert!(s.opened(&staged(), Ok(())), "Windows quits for the installer");
        assert!(s.view().status.contains("ClassPing will quit"));
        let mut mac = ready(false);
        assert!(!mac.opened(&staged(), Ok(())), "macOS keeps running");
        assert!(mac.view().status.contains("drag the new ClassPing"));
    }

    #[test]
    fn an_installer_that_wont_open_stays_staged() {
        let mut s = ready(true);
        assert!(
            !s.opened(&staged(), Err("no handler".into())),
            "never quit on failure"
        );
        assert!(s.view().status.starts_with("Couldn't open"));
        assert_eq!(s.install(true), Next::Open(staged()));
    }
}
