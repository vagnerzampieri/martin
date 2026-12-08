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

/// 30 ms of mono 16 kHz audio, short enough that a pause around the speech
/// cannot dilute it below the silence threshold.
const FRAME_SAMPLES: usize = 480;

/// 150 ms of frames above the silence threshold: a short word passes, a
/// key click (a frame or three) does not.
const MIN_SPEECH_FRAMES: usize = 5;

/// Whisper hallucinates text on silence, so taps and silent captures are dropped.
pub fn should_transcribe(held_ms: u64, samples: &[f32]) -> bool {
    held_ms >= MIN_PRESS_MS && has_speech(samples)
}

/// Per frame, with the same threshold the app's dictation loop uses per chunk.
fn has_speech(samples: &[f32]) -> bool {
    samples
        .chunks(FRAME_SAMPLES)
        .filter(|frame| !vad::is_silent(vad::rms(frame)))
        .nth(MIN_SPEECH_FRAMES - 1)
        .is_some()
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

    const RATE: usize = 16_000;

    /// A ±`level` square wave: its RMS equals `level`.
    fn tone(level: f32, ms: usize) -> Vec<f32> {
        (0..RATE * ms / 1000)
            .map(|i| if i % 2 == 0 { level } else { -level })
            .collect()
    }

    fn concat(parts: &[Vec<f32>]) -> Vec<f32> {
        parts.concat()
    }

    /// `vad.rs` puts soft speech around 0.01 RMS.
    const SOFT_SPEECH: f32 = 0.01;

    #[test]
    fn short_press_is_not_transcribed() {
        let loud = vec![0.5; 16000];
        assert!(!should_transcribe(299, &loud));
    }

    #[test]
    fn min_press_applies_even_to_clear_speech() {
        let speech = tone(SOFT_SPEECH, 299);
        assert!(!should_transcribe(299, &speech));
        assert!(should_transcribe(300, &tone(SOFT_SPEECH, 300)));
    }

    #[test]
    fn soft_speech_after_a_long_pause_is_transcribed() {
        let samples = concat(&[tone(0.0, 3000), tone(SOFT_SPEECH, 1000), tone(0.0, 500)]);
        assert!(
            vad::is_silent(vad::rms(&samples)),
            "whole capture reads as silent"
        );
        assert!(should_transcribe(4500, &samples));
    }

    #[test]
    fn low_background_noise_is_not_transcribed() {
        assert!(!should_transcribe(4000, &tone(0.003, 4000)));
    }

    #[test]
    fn a_click_shorter_than_a_syllable_is_not_transcribed() {
        let click = concat(&[tone(0.0, 1000), tone(0.5, 60), tone(0.0, 1000)]);
        assert!(!should_transcribe(2060, &click));
    }

    #[test]
    fn a_short_word_is_transcribed() {
        let word = concat(&[tone(0.0, 1000), tone(SOFT_SPEECH, 150), tone(0.0, 1000)]);
        assert!(should_transcribe(2150, &word));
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
