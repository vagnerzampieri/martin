use crate::vad;

pub const MIN_PRESS_MS: u64 = 300;

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Phase {
    Idle,
    Recording,
    Transcribing,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Action {
    StartCapture,
    StopAndTranscribe,
    Ignore,
}

pub struct PushToTalk {
    phase: Phase,
}

impl PushToTalk {
    pub fn new() -> Self {
        Self { phase: Phase::Idle }
    }

    #[cfg(test)]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn on_press(&mut self) -> Action {
        if self.phase != Phase::Idle {
            return Action::Ignore;
        }
        self.phase = Phase::Recording;
        Action::StartCapture
    }

    pub fn on_release(&mut self) -> Action {
        if self.phase != Phase::Recording {
            return Action::Ignore;
        }
        self.phase = Phase::Transcribing;
        Action::StopAndTranscribe
    }

    pub fn on_transcription_done(&mut self) {
        self.phase = Phase::Idle;
    }
}

/// Whisper hallucinates text on silence, so taps and silent captures are dropped.
pub fn should_transcribe(held_ms: u64, samples: &[f32]) -> bool {
    held_ms >= MIN_PRESS_MS && !vad::is_silent(vad::rms(samples))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn press_from_idle_starts_capture() {
        let mut ptt = PushToTalk::new();
        assert_eq!(ptt.on_press(), Action::StartCapture);
        assert_eq!(ptt.phase(), Phase::Recording);
    }

    #[test]
    fn repeated_press_while_recording_is_ignored() {
        let mut ptt = PushToTalk::new();
        ptt.on_press();
        for _ in 0..50 {
            assert_eq!(ptt.on_press(), Action::Ignore);
        }
        assert_eq!(ptt.phase(), Phase::Recording);
    }

    #[test]
    fn release_while_recording_stops_and_transcribes() {
        let mut ptt = PushToTalk::new();
        ptt.on_press();
        assert_eq!(ptt.on_release(), Action::StopAndTranscribe);
        assert_eq!(ptt.phase(), Phase::Transcribing);
    }

    #[test]
    fn release_without_press_is_ignored() {
        let mut ptt = PushToTalk::new();
        assert_eq!(ptt.on_release(), Action::Ignore);
        assert_eq!(ptt.phase(), Phase::Idle);
    }

    #[test]
    fn press_and_release_while_transcribing_are_ignored() {
        let mut ptt = PushToTalk::new();
        ptt.on_press();
        ptt.on_release();
        assert_eq!(ptt.on_press(), Action::Ignore);
        assert_eq!(ptt.on_release(), Action::Ignore);
        assert_eq!(ptt.phase(), Phase::Transcribing);
    }

    #[test]
    fn transcription_done_returns_to_idle_and_allows_new_press() {
        let mut ptt = PushToTalk::new();
        ptt.on_press();
        ptt.on_release();
        ptt.on_transcription_done();
        assert_eq!(ptt.phase(), Phase::Idle);
        assert_eq!(ptt.on_press(), Action::StartCapture);
    }

    #[test]
    fn short_press_is_not_transcribed() {
        let loud = vec![0.5; 16000];
        assert!(!should_transcribe(299, &loud));
    }

    #[test]
    fn silent_capture_is_not_transcribed() {
        assert!(!should_transcribe(2000, &vec![0.0; 32000]));
    }

    #[test]
    fn long_loud_capture_is_transcribed() {
        assert!(should_transcribe(1000, &vec![0.5; 16000]));
    }
}
