//! A looping sound file, played by the OS: `NSSound` on macOS, `PlaySound`
//! on Windows. Both are already linked, so there's no audio crate to carry.

use std::path::Path;

/// What the study timer needs from a player, so its tests use a recorder.
pub trait LoopPlayer {
    /// Start `file` on repeat, replacing anything already playing.
    fn play(&mut self, file: &Path) -> Result<(), String>;
    /// Hold it where it is.
    fn pause(&mut self);
    fn resume(&mut self);
    fn stop(&mut self);
}

/// Does nothing: snapshots, tests and other platforms.
#[derive(Debug, Default)]
pub struct SilentPlayer;

impl LoopPlayer for SilentPlayer {
    fn play(&mut self, _file: &Path) -> Result<(), String> {
        Ok(())
    }
    fn pause(&mut self) {}
    fn resume(&mut self) {}
    fn stop(&mut self) {}
}

/// The OS player.
pub fn system_player() -> Box<dyn LoopPlayer> {
    #[cfg(target_os = "macos")]
    {
        Box::new(mac::MacPlayer::default())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(win::WinPlayer::default())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        Box::new(SilentPlayer)
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::AnyThread;
    use objc2::rc::Retained;
    use objc2_app_kit::NSSound;
    use objc2_foundation::NSString;

    #[derive(Default)]
    pub struct MacPlayer {
        sound: Option<Retained<NSSound>>,
    }

    impl LoopPlayer for MacPlayer {
        fn play(&mut self, file: &Path) -> Result<(), String> {
            self.stop();
            let path = NSString::from_str(&file.to_string_lossy());
            let sound = NSSound::initWithContentsOfFile_byReference(NSSound::alloc(), &path, true)
                .ok_or("macOS could not open the sound")?;
            sound.setLoops(true);
            if !sound.play() {
                return Err("macOS could not play the sound".into());
            }
            self.sound = Some(sound);
            Ok(())
        }
        fn pause(&mut self) {
            if let Some(s) = &self.sound {
                s.pause();
            }
        }
        fn resume(&mut self) {
            if let Some(s) = &self.sound {
                s.resume();
            }
        }
        fn stop(&mut self) {
            if let Some(s) = self.sound.take() {
                s.stop();
            }
        }
    }
}

#[cfg(target_os = "windows")]
mod win {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_LOOP, SND_NODEFAULT};

    /// `PlaySound` can't pause, so a pause stops it and a resume starts it
    /// again. For rain that's the same thing.
    #[derive(Default)]
    pub struct WinPlayer {
        file: Option<PathBuf>,
    }

    /// `None` stops whatever is playing.
    #[allow(unsafe_code)]
    fn play_sound(file: Option<&Path>) -> bool {
        let wide: Option<Vec<u16>> =
            file.map(|f| f.as_os_str().encode_wide().chain(std::iter::once(0)).collect());
        let name = wide.as_ref().map_or(std::ptr::null(), |w| w.as_ptr());
        // SAFETY: `name` is null (stop) or a NUL-terminated path that `wide`
        // keeps alive across the call; Windows copies it before returning.
        unsafe {
            PlaySoundW(
                name,
                std::ptr::null_mut(),
                SND_ASYNC | SND_LOOP | SND_FILENAME | SND_NODEFAULT,
            ) != 0
        }
    }

    impl LoopPlayer for WinPlayer {
        fn play(&mut self, file: &Path) -> Result<(), String> {
            if !play_sound(Some(file)) {
                return Err("Windows could not play the sound".into());
            }
            self.file = Some(file.to_owned());
            Ok(())
        }
        fn pause(&mut self) {
            play_sound(None);
        }
        fn resume(&mut self) {
            if let Some(file) = &self.file {
                play_sound(Some(file));
            }
        }
        fn stop(&mut self) {
            if self.file.take().is_some() {
                play_sound(None);
            }
        }
    }
}
