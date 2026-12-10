//! Platforms without system audio capture yet: never available.

use std::path::Path;

/// Has no values: `start` always returns `None`, so the other methods can
/// never be called.
pub enum SystemAudio {}

impl SystemAudio {
    pub fn start(_path: &Path, _sample_rate: u32, _channels: u16) -> Option<SystemAudio> {
        None
    }

    pub fn request_stop(&mut self) {
        match *self {}
    }

    pub fn wait(self) {
        match self {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_system_audio_is_never_available() {
        assert!(SystemAudio::start(Path::new("/tmp/x.wav"), 48000, 2).is_none());
    }
}
