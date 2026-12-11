//! One poll of the preview: gather both sources, mix them, and run a Whisper
//! pass when the window asks for one. Whisper and the screen come in as
//! functions, so the whole poll can be tested without either.

use std::time::Instant;

use super::mixer::LiveMixer;
use super::system_tail::SystemTail;
use super::window::PreviewWindow;
pub use super::window::{PreviewStatus, PreviewText};
pub use crate::audio::preview_tap::PreviewTap;
use crate::dictation::convert_to_mono_16k;

pub enum PassResult {
    Text(String),
    /// Someone else has the transcriber; the pass is skipped.
    Busy,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum PreviewEvent {
    Segment(PreviewText),
    Status(PreviewStatus),
}

pub struct PipelineConfig {
    pub tap: PreviewTap,
    pub system: Option<SystemTail>,
    pub sample_rate: u32,
    pub channels: u16,
}

pub struct PreviewPipeline {
    tap: PreviewTap,
    system: Option<SystemTail>,
    mixer: LiveMixer,
    window: PreviewWindow,
    sample_rate: u32,
    channels: u16,
}

impl PreviewPipeline {
    pub fn new(config: PipelineConfig) -> Self {
        let one_second = config.sample_rate as usize * config.channels as usize;
        Self {
            mixer: LiveMixer::new(one_second, config.system.is_some()),
            tap: config.tap,
            system: config.system,
            window: PreviewWindow::new(),
            sample_rate: config.sample_rate,
            channels: config.channels,
        }
    }

    pub fn tick(
        &mut self,
        run_pass: &mut dyn FnMut(&[f32]) -> PassResult,
        emit: &mut dyn FnMut(PreviewEvent),
    ) {
        let chunk = self.next_chunk();
        if !self.window.push(&chunk) {
            return;
        }
        let window_secs = self.window.audio().len() as f32 / 16000.0;
        let started = Instant::now();
        let result = run_pass(self.window.audio());
        log::debug!(
            "live preview pass window={:.1}s took={}ms",
            window_secs,
            started.elapsed().as_millis()
        );
        match result {
            PassResult::Text(text) => {
                let (text, status) = self.window.pass_done(&text);
                emit(PreviewEvent::Segment(text));
                if let Some(status) = status {
                    emit(PreviewEvent::Status(status));
                }
            }
            PassResult::Busy => {
                log::debug!("live preview pass skipped: transcriber busy");
                if let Some(status) = self.window.pass_skipped() {
                    emit(PreviewEvent::Status(status));
                }
            }
            PassResult::Failed(e) => {
                log::warn!("live preview pass failed: {}", e);
                self.window.pass_failed();
            }
        }
    }

    /// The audio both sources produced since the last poll, as mono 16 kHz.
    fn next_chunk(&mut self) -> Vec<f32> {
        self.mixer.push_mic(&self.tap.take());
        if let Some(system) = self.system.as_mut() {
            self.mixer.push_system(&system.read_new());
        }
        let mixed: Vec<f32> = self
            .mixer
            .drain()
            .into_iter()
            .map(|s| s as f32 / i16::MAX as f32)
            .collect();
        convert_to_mono_16k(&mixed, self.channels, self.sample_rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mic_only() -> (PreviewPipeline, PreviewTap) {
        let tap = PreviewTap::default();
        tap.enable();
        let pipeline = PreviewPipeline::new(PipelineConfig {
            tap: tap.clone(),
            system: None,
            sample_rate: 16000,
            channels: 1,
        });
        (pipeline, tap)
    }

    fn speak(tap: &PreviewTap, seconds: usize) {
        tap.offer(&vec![8000; seconds * 16000]);
    }

    fn tick_with(pipeline: &mut PreviewPipeline, result: PassResult) -> Vec<PreviewEvent> {
        let mut events = Vec::new();
        let mut result = Some(result);
        pipeline.tick(
            &mut |_samples| result.take().expect("one pass per tick"),
            &mut |event| events.push(event),
        );
        events
    }

    #[test]
    fn a_tick_with_two_seconds_of_mic_speech_emits_a_segment() {
        let (mut pipeline, tap) = mic_only();
        speak(&tap, 2);
        let mut seen = 0;
        let mut events = Vec::new();
        pipeline.tick(
            &mut |samples| {
                seen = samples.len();
                PassResult::Text("olá mundo".to_string())
            },
            &mut |event| events.push(event),
        );
        assert_eq!(seen, 2 * 16000);
        assert_eq!(
            events,
            vec![PreviewEvent::Segment(PreviewText {
                stable_text: String::new(),
                provisional_text: "Olá mundo".to_string(),
            })]
        );
    }

    #[test]
    fn a_busy_runner_emits_waiting_once_then_live() {
        let (mut pipeline, tap) = mic_only();
        speak(&tap, 2);
        assert_eq!(
            tick_with(&mut pipeline, PassResult::Busy),
            vec![PreviewEvent::Status(PreviewStatus::Waiting)]
        );
        speak(&tap, 2);
        assert!(tick_with(&mut pipeline, PassResult::Busy).is_empty());
        speak(&tap, 2);
        let events = tick_with(&mut pipeline, PassResult::Text("oi".to_string()));
        assert!(matches!(events[0], PreviewEvent::Segment(_)));
        assert_eq!(events[1], PreviewEvent::Status(PreviewStatus::Live));
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn a_failed_pass_emits_nothing_and_the_next_tick_retries() {
        let (mut pipeline, tap) = mic_only();
        speak(&tap, 2);
        assert!(tick_with(&mut pipeline, PassResult::Failed("boom".to_string())).is_empty());
        speak(&tap, 1);
        let events = tick_with(&mut pipeline, PassResult::Text("oi".to_string()));
        assert_eq!(events.len(), 1);
        assert!(matches!(events[0], PreviewEvent::Segment(_)));
    }
}
