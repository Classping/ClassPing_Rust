//! Keeps the study timer's sound in step with its session: playing while a
//! block runs, held on pause, gone when it ends (web `StudyTimer.tsx`, iOS
//! `StudyTimerView.syncSound`).

use std::path::PathBuf;

use classping_domain::ambient::{Ambience, wav};
use classping_domain::study::Phase;
use classping_integrations::sound::LoopPlayer;

/// What the player last did, so each change is sent once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Now {
    #[default]
    Stopped,
    Playing(Ambience),
    Paused(Ambience),
}

pub struct Sound {
    player: Box<dyn LoopPlayer>,
    now: Now,
    /// The sound picked in setup; kept for the next session.
    pub picked: Option<Ambience>,
    pub error: String,
}

impl Sound {
    pub fn new(player: Box<dyn LoopPlayer>) -> Self {
        Self {
            player,
            now: Now::Stopped,
            picked: None,
            error: String::new(),
        }
    }

    /// Match the player to the session. `phase` is `None` with no session.
    pub fn sync(&mut self, phase: Option<Phase>) {
        let wanted = match (self.picked, phase) {
            (Some(a), Some(Phase::Running)) => Now::Playing(a),
            (Some(a), Some(Phase::Paused)) => Now::Paused(a),
            _ => Now::Stopped,
        };
        if wanted == self.now {
            return;
        }
        match (self.now, wanted) {
            (Now::Paused(was), Now::Playing(a)) if was == a => self.player.resume(),
            (_, Now::Playing(a)) => {
                let started = file(a).and_then(|f| self.player.play(&f));
                // A sound that won't play never stops the session.
                self.error = started.err().unwrap_or_default();
            }
            (Now::Playing(_), Now::Paused(_)) => self.player.pause(),
            _ => self.player.stop(),
        }
        self.now = wanted;
    }
}

/// The loop on disk, made the first time it's needed (about 960 KB).
fn file(a: Ambience) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!("classping-{}-1.wav", a.id()));
    let bytes = wav(a);
    let whole = std::fs::metadata(&path).is_ok_and(|m| m.len() == bytes.len() as u64);
    if !whole {
        std::fs::write(&path, &bytes).map_err(|e| format!("Could not prepare the sound: {e}"))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::path::Path;
    use std::rc::Rc;

    struct Recorder(Rc<RefCell<Vec<String>>>);
    impl LoopPlayer for Recorder {
        fn play(&mut self, file: &Path) -> Result<(), String> {
            let name = file.file_name().unwrap().to_string_lossy().into_owned();
            self.0.borrow_mut().push(format!("play {name}"));
            Ok(())
        }
        fn pause(&mut self) {
            self.0.borrow_mut().push("pause".into());
        }
        fn resume(&mut self) {
            self.0.borrow_mut().push("resume".into());
        }
        fn stop(&mut self) {
            self.0.borrow_mut().push("stop".into());
        }
    }

    #[test]
    fn follows_the_session_and_sends_each_change_once() {
        let log = Rc::new(RefCell::new(Vec::new()));
        let mut s = Sound::new(Box::new(Recorder(Rc::clone(&log))));
        s.sync(Some(Phase::Running));
        assert!(log.borrow().is_empty(), "silent until a sound is picked");
        s.picked = Some(Ambience::Rain);
        s.sync(Some(Phase::Setup));
        s.sync(Some(Phase::Running));
        s.sync(Some(Phase::Running));
        s.sync(Some(Phase::Paused));
        s.sync(Some(Phase::Running));
        s.sync(Some(Phase::Done));
        s.sync(None);
        assert_eq!(
            *log.borrow(),
            ["play classping-rain-1.wav", "pause", "resume", "stop"]
        );
    }
}
