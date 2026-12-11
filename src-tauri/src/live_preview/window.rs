//! Decides, poll by poll, when the preview runs a Whisper pass, when the
//! text it produced becomes stable, and what the screen shows.

use crate::postprocess::normalize;
use crate::vad;

const SAMPLE_RATE: usize = 16000;
const MIN_PASS_SAMPLES: usize = 2 * SAMPLE_RATE;
/// Smaller than dictation's 120 s so a pass over continuous meeting speech
/// stays short and the preview does not fall further behind.
const MAX_WINDOW_SAMPLES: usize = 30 * SAMPLE_RATE;
/// 10 polls of 500 ms: a pause long enough to be a paragraph break.
const PARAGRAPH_SILENT_POLLS: u32 = 10;
const PARAGRAPH_BREAK: &str = "\n\n";
const SPACE: &str = " ";

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewText {
    pub stable_text: String,
    pub provisional_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PreviewStatus {
    Waiting,
    Live,
}

/// Mono 16 kHz audio since the last commit, plus the text made so far.
pub struct PreviewWindow {
    samples: Vec<f32>,
    committed: String,
    /// Separator the next committed segment starts with.
    next_separator: &'static str,
    pass_text: Option<String>,
    last_pass_len: usize,
    silent_polls: u32,
    skipping: bool,
}

impl Default for PreviewWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewWindow {
    pub fn new() -> Self {
        Self {
            samples: Vec::new(),
            committed: String::new(),
            next_separator: SPACE,
            pass_text: None,
            last_pass_len: 0,
            silent_polls: 0,
            skipping: false,
        }
    }

    /// Appends one poll of audio; true when a pass should run now.
    pub fn push(&mut self, chunk: &[f32]) -> bool {
        self.samples.extend_from_slice(chunk);
        let silent = chunk.is_empty() || vad::is_silent(vad::rms(chunk));
        self.silent_polls = if silent { self.silent_polls + 1 } else { 0 };

        if silent && self.silent_polls == PARAGRAPH_SILENT_POLLS && !self.samples.is_empty() {
            self.commit_pass_text(PARAGRAPH_BREAK);
            self.clear_audio();
            return false;
        }
        if self.samples.len() > MAX_WINDOW_SAMPLES && self.pass_text.is_none() {
            self.clear_audio();
            return false;
        }
        self.samples.len() >= MIN_PASS_SAMPLES
            && self.samples.len() != self.last_pass_len
            && !(silent && self.last_pass_len > 0)
    }

    pub fn audio(&self) -> &[f32] {
        &self.samples
    }

    pub fn pass_done(&mut self, text: &str) -> (PreviewText, Option<PreviewStatus>) {
        let text = text.trim();
        self.pass_text = (!text.is_empty()).then(|| text.to_string());
        self.last_pass_len = self.samples.len();
        let status = std::mem::take(&mut self.skipping).then_some(PreviewStatus::Live);
        if self.samples.len() > MAX_WINDOW_SAMPLES {
            self.commit_pass_text(SPACE);
            self.clear_audio();
        }
        (self.text(), status)
    }

    /// A pass errored. The window keeps its audio for the next try, but the
    /// 30 s cap still holds, so repeated failures never grow it unbounded.
    pub fn pass_failed(&mut self) {
        if self.samples.len() > MAX_WINDOW_SAMPLES {
            self.commit_pass_text(SPACE);
            self.clear_audio();
        }
    }

    /// The transcriber was busy: this audio will never be transcribed, but
    /// text an earlier pass made from it stays.
    pub fn pass_skipped(&mut self) -> Option<PreviewStatus> {
        self.commit_pass_text(SPACE);
        self.clear_audio();
        let first = !self.skipping;
        self.skipping = true;
        first.then_some(PreviewStatus::Waiting)
    }

    fn text(&self) -> PreviewText {
        PreviewText {
            stable_text: normalize(&self.committed),
            provisional_text: normalize(self.pass_text.as_deref().unwrap_or_default()),
        }
    }

    fn commit_pass_text(&mut self, separator_after: &'static str) {
        if let Some(text) = self.pass_text.take() {
            if !self.committed.is_empty() {
                self.committed.push_str(self.next_separator);
            }
            self.committed.push_str(&text);
            self.next_separator = separator_after;
        }
    }

    fn clear_audio(&mut self) {
        self.samples.clear();
        self.last_pass_len = 0;
        self.pass_text = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: usize = 16000;

    fn speech(seconds: f32) -> Vec<f32> {
        vec![0.5; (seconds * SECOND as f32) as usize]
    }

    fn silence(seconds: f32) -> Vec<f32> {
        vec![0.0; (seconds * SECOND as f32) as usize]
    }

    fn paragraph_pause(window: &mut PreviewWindow) {
        for _ in 0..10 {
            window.push(&silence(0.5));
        }
    }

    #[test]
    fn no_pass_under_two_seconds() {
        let mut window = PreviewWindow::new();
        assert!(!window.push(&speech(1.0)));
        assert!(window.push(&speech(1.0)));
    }

    #[test]
    fn silent_chunk_after_a_pass_does_not_trigger_another() {
        let mut window = PreviewWindow::new();
        assert!(window.push(&speech(2.0)));
        window.pass_done("oi");
        assert!(!window.push(&silence(0.5)));
    }

    #[test]
    fn ten_silent_polls_commit_a_paragraph() {
        let mut window = PreviewWindow::new();
        window.push(&speech(2.0));
        window.pass_done("primeira frase");
        paragraph_pause(&mut window);
        assert!(window.audio().is_empty());

        assert!(window.push(&speech(2.0)));
        let (text, _) = window.pass_done("segunda");
        assert_eq!(text.stable_text, "Primeira frase");
        assert_eq!(text.provisional_text, "Segunda");

        paragraph_pause(&mut window);
        window.push(&speech(2.0));
        let (text, _) = window.pass_done("terceira");
        assert!(text.stable_text.contains("Primeira frase\n\nSegunda"));
    }

    #[test]
    fn window_rolls_over_after_thirty_seconds() {
        let mut window = PreviewWindow::new();
        let mut rolled = false;
        for _ in 0..62 {
            if window.push(&speech(0.5)) {
                window.pass_done("a");
                if window.audio().is_empty() {
                    rolled = true;
                    break;
                }
            }
        }
        assert!(rolled);
        window.push(&speech(2.0));
        let (text, _) = window.pass_done("b");
        assert!(text.stable_text.ends_with('A'));
    }

    #[test]
    fn window_never_exceeds_thirty_seconds_without_text() {
        let mut window = PreviewWindow::new();
        for _ in 0..62 {
            window.push(&speech(0.5));
        }
        assert!(window.audio().len() <= 30 * SECOND);
    }

    #[test]
    fn skipped_pass_discards_audio_and_reports_waiting_once() {
        let mut window = PreviewWindow::new();
        window.push(&speech(2.0));
        assert_eq!(window.pass_skipped(), Some(PreviewStatus::Waiting));
        assert!(window.audio().is_empty());
        assert_eq!(window.pass_skipped(), None);

        window.push(&speech(2.0));
        assert_eq!(window.pass_done("x").1, Some(PreviewStatus::Live));
        window.push(&speech(0.5));
        assert_eq!(window.pass_done("x y").1, None);
    }

    #[test]
    fn a_skip_keeps_the_text_already_transcribed() {
        let mut window = PreviewWindow::new();
        window.push(&speech(2.0));
        window.pass_done("antes");
        window.push(&speech(0.5));
        window.pass_skipped();
        window.push(&speech(2.0));
        let (text, _) = window.pass_done("depois");
        assert_eq!(text.stable_text, "Antes");
    }

    #[test]
    fn failed_passes_after_a_success_still_keep_the_window_bounded() {
        let mut window = PreviewWindow::new();
        window.push(&speech(2.0));
        window.pass_done("oi");
        for _ in 0..200 {
            if window.push(&speech(0.5)) {
                window.pass_failed();
            }
        }
        assert!(window.audio().len() <= 30 * SECOND);
        window.push(&speech(2.0));
        let (text, _) = window.pass_done("tchau");
        assert!(text.stable_text.starts_with("Oi"));
    }
}
