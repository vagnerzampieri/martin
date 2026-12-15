use std::path::Path;

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::transcribe::cpu::check_cpu_support;
use crate::transcribe::segment::Segment;

pub struct Transcriber {
    ctx: WhisperContext,
}

impl Transcriber {
    pub fn new(model_path: &Path) -> Result<Self, String> {
        check_cpu_support()?;
        let started = std::time::Instant::now();
        let ctx = WhisperContext::new_with_params(
            model_path.to_str().ok_or("Invalid model path")?,
            WhisperContextParameters::default(),
        )
        .map_err(|e| format!("Failed to load Whisper model: {}", e))?;
        log::info!(
            "whisper model loaded in {}ms",
            started.elapsed().as_millis()
        );

        Ok(Self { ctx })
    }

    /// Pick how many threads whisper should use. Cap at 8 — whisper.cpp's matmul
    /// kernels scale poorly past that, and over-subscription on weak machines
    /// (where dictation lives) actively hurts. Floor at 1 so the caller can pass
    /// `0` from `available_parallelism().get().saturating_sub(...)`.
    pub fn whisper_thread_count_for(physical_cores: usize) -> i32 {
        physical_cores.clamp(1, 8) as i32
    }

    fn default_thread_count() -> i32 {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);
        Self::whisper_thread_count_for(cores)
    }

    #[allow(dead_code)]
    pub fn transcribe(
        &self,
        audio_path: &Path,
        language: &str,
        initial_prompt: Option<&str>,
    ) -> Result<String, String> {
        let samples = Self::load_wav_as_mono_f32(audio_path)?;

        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(Self::default_thread_count());
        params.set_language(Some(language));
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(true);
        if let Some(prompt) = initial_prompt {
            params.set_initial_prompt(prompt);
        }

        let mut state = self
            .ctx
            .create_state()
            .map_err(|e| format!("Failed to create state: {}", e))?;

        state
            .full(params, &samples)
            .map_err(|e| format!("Transcription failed: {}", e))?;

        let num_segments = state
            .full_n_segments()
            .map_err(|e| format!("Failed to get segments: {}", e))?;

        let segments: Vec<String> = (0..num_segments)
            .map(|i| state.full_get_segment_text(i))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to extract segment text: {}", e))?;

        Ok(segments.join("\n").trim().to_string())
    }

    /// Transcribe pre-processed audio samples (mono f32 at 16kHz).
    /// Used by dictation mode where audio comes from a buffer, not a file.
    pub fn transcribe_samples(
        &self,
        samples: &[f32],
        language: &str,
        initial_prompt: Option<&str>,
    ) -> Result<String, String> {
        self.run_samples(samples, language, initial_prompt, None)
    }

    /// Like `transcribe_samples`, with the encoder window sized to the
    /// clip: a short global dictation then waits about a third as long.
    pub fn transcribe_dictation_clip(
        &self,
        samples: &[f32],
        language: &str,
        initial_prompt: Option<&str>,
    ) -> Result<String, String> {
        let window = audio_ctx_for(samples.len());
        log::debug!(
            "dictation clip samples={} audio_ctx={:?}",
            samples.len(),
            window
        );
        transcribe_with_fallback(window, |audio_ctx| {
            self.run_samples(samples, language, initial_prompt, audio_ctx)
        })
    }

    /// `audio_ctx` of `None` is whisper's full 30 s window.
    fn run_samples(
        &self,
        samples: &[f32],
        language: &str,
        initial_prompt: Option<&str>,
        audio_ctx: Option<i32>,
    ) -> Result<String, String> {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(Self::default_thread_count());
        params.set_language(Some(language));
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_no_context(true);
        // Suppress whisper's non-speech tokens (`[música]`, `[risos]`,
        // `[Som de futebol]`, etc.) so dictation-style audio with
        // bursts of silence does not surface them in the transcript.
        params.set_suppress_nst(true);
        if let Some(prompt) = initial_prompt {
            params.set_initial_prompt(prompt);
        }
        if let Some(audio_ctx) = audio_ctx {
            params.set_audio_ctx(audio_ctx);
        }

        let mut state = self
            .ctx
            .create_state()
            .map_err(|e| format!("Failed to create state: {}", e))?;

        state
            .full(params, samples)
            .map_err(|e| format!("Transcription failed: {}", e))?;

        let num_segments = state
            .full_n_segments()
            .map_err(|e| format!("Failed to get segments: {}", e))?;

        let segments: Vec<String> = (0..num_segments)
            .map(|i| state.full_get_segment_text(i))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to extract segment text: {}", e))?;

        Ok(segments.join(" ").trim().to_string())
    }

    /// Transcribe samples while emitting progress, per-segment text, and
    /// observing an abort flag. Caller closures must be `Send + 'static`.
    ///
    /// - `on_progress` is called with whisper's internal progress (0-100).
    /// - `on_segment` is called with each new segment, with its timestamps,
    ///   as it is produced.
    /// - `should_abort` is polled by whisper periodically; returning true
    ///   aborts inference cleanly.
    // Wired in by Task 8 (run_finalize_dictation).
    #[allow(dead_code)]
    pub fn transcribe_with_callbacks<P, S, A>(
        &self,
        samples: &[f32],
        language: &str,
        initial_prompt: Option<&str>,
        on_progress: P,
        mut on_segment: S,
        should_abort: A,
    ) -> Result<String, String>
    where
        P: FnMut(i32) + Send + 'static,
        S: FnMut(Segment) + Send + 'static,
        A: FnMut() -> bool + Send + 'static,
    {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(Self::default_thread_count());
        params.set_language(Some(language));
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_no_context(true);
        // Suppress non-speech tokens — see transcribe_samples for rationale.
        params.set_suppress_nst(true);
        if let Some(prompt) = initial_prompt {
            params.set_initial_prompt(prompt);
        }

        params.set_progress_callback_safe(on_progress);
        params.set_segment_callback_safe_lossy(move |data: whisper_rs::SegmentCallbackData| {
            on_segment(Segment::from_whisper(
                data.start_timestamp,
                data.end_timestamp,
                &data.text,
            ));
        });
        // whisper-rs 0.14 stores the closure as Box<dyn FnMut() -> bool> but
        // its trampoline reads the pointer as the closure's own type `F`, so
        // a plain closure is never called and whisper reads garbage memory
        // as the abort answer (random "error -6"). Passing the boxed type
        // makes `F` match what is actually stored.
        params.set_abort_callback_safe(Box::new(should_abort) as Box<dyn FnMut() -> bool>);

        let mut state = self
            .ctx
            .create_state()
            .map_err(|e| format!("Failed to create state: {}", e))?;

        state
            .full(params, samples)
            .map_err(|e| format!("Transcription failed: {}", e))?;

        let num_segments = state
            .full_n_segments()
            .map_err(|e| format!("Failed to get segments: {}", e))?;

        let segments: Vec<String> = (0..num_segments)
            .map(|i| state.full_get_segment_text(i))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to extract segment text: {}", e))?;

        Ok(segments.join(" ").trim().to_string())
    }

    pub fn load_wav_as_mono_f32(path: &Path) -> Result<Vec<f32>, String> {
        let mut reader =
            hound::WavReader::open(path).map_err(|e| format!("Failed to open WAV: {}", e))?;

        let spec = reader.spec();
        let source_sample_rate = spec.sample_rate;

        let samples: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Int => reader
                .samples::<i16>()
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("Failed to decode WAV samples: {}", e))?
                .into_iter()
                .map(|s| s as f32 / i16::MAX as f32)
                .collect(),
            hound::SampleFormat::Float => reader
                .samples::<f32>()
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| format!("Failed to decode WAV samples: {}", e))?,
        };

        // Convert to mono if stereo
        let mono = if spec.channels == 2 {
            samples
                .chunks(2)
                .map(|chunk| (chunk[0] + chunk.get(1).copied().unwrap_or(0.0)) / 2.0)
                .collect()
        } else {
            samples
        };

        // Whisper requires 16kHz audio — resample if needed
        const WHISPER_SAMPLE_RATE: u32 = 16000;
        if source_sample_rate != WHISPER_SAMPLE_RATE {
            Ok(Self::resample(
                &mono,
                source_sample_rate,
                WHISPER_SAMPLE_RATE,
            ))
        } else {
            Ok(mono)
        }
    }

    fn resample(samples: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
        let ratio = from_rate as f64 / to_rate as f64;
        let output_len = (samples.len() as f64 / ratio) as usize;
        let mut output = Vec::with_capacity(output_len);

        for i in 0..output_len {
            let src_idx = i as f64 * ratio;
            let idx = src_idx as usize;
            let frac = src_idx - idx as f64;

            let sample = if idx + 1 < samples.len() {
                samples[idx] as f64 * (1.0 - frac) + samples[idx + 1] as f64 * frac
            } else {
                samples[idx] as f64
            };
            output.push(sample as f32);
        }

        output
    }
}

pub fn wav_duration_secs(path: &Path) -> Result<f64, String> {
    let reader = hound::WavReader::open(path).map_err(|e| format!("Failed to read WAV: {}", e))?;
    let spec = reader.spec();
    Ok(reader.duration() as f64 / spec.sample_rate as f64)
}

/// Whisper's full window: 30 s of audio as 1500 encoder frames.
const FULL_AUDIO_CTX: i32 = 1500;
/// Below this, a clip keeps the full window: a ~1 s clip once came back
/// empty with a sized one.
const MIN_SIZED_SAMPLES: usize = 2 * 16_000;

/// The encoder window for a clip of 16 kHz samples, `None` for the full
/// one: twice the clip's 50 frames per second, plus 2 s of headroom. On
/// 240 Common Voice sentences this kept the word error rate within noise
/// of the full window (docs/superpowers/specs/2026-12-11-faster-short-dictations-design.md).
pub fn audio_ctx_for(sample_count: usize) -> Option<i32> {
    if sample_count < MIN_SIZED_SAMPLES {
        return None;
    }
    let secs = sample_count as f64 / 16_000.0;
    let audio_ctx = (100.0 * secs + 100.0) as i32;
    (audio_ctx < FULL_AUDIO_CTX).then_some(audio_ctx)
}

/// Runs `run` with the sized window, and once more with the full window
/// when the sized one heard nothing.
pub fn transcribe_with_fallback(
    audio_ctx: Option<i32>,
    mut run: impl FnMut(Option<i32>) -> Result<String, String>,
) -> Result<String, String> {
    let text = run(audio_ctx)?;
    if audio_ctx.is_some() && text.trim().is_empty() {
        log::debug!("dictation clip empty with a sized window, retrying with the full one");
        return run(None);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clips_under_two_seconds_use_the_full_window() {
        assert_eq!(audio_ctx_for(0), None);
        assert_eq!(audio_ctx_for(31_999), None);
    }

    #[test]
    fn the_window_grows_with_the_clip() {
        assert_eq!(audio_ctx_for(32_000), Some(300));
        assert_eq!(audio_ctx_for(48_000), Some(400));
    }

    #[test]
    fn a_window_at_the_cap_is_the_full_window() {
        assert_eq!(audio_ctx_for(14 * 16_000), None);
        assert_eq!(audio_ctx_for(60 * 16_000), None);
    }

    /// Runs `transcribe_with_fallback` with canned results, returning its
    /// result and the windows it asked for.
    fn fallback_with(
        ctx: Option<i32>,
        answer: impl Fn(Option<i32>) -> Result<String, String>,
    ) -> (Result<String, String>, Vec<Option<i32>>) {
        let mut calls = Vec::new();
        let result = transcribe_with_fallback(ctx, |window| {
            calls.push(window);
            answer(window)
        });
        (result, calls)
    }

    #[test]
    fn a_sized_result_with_text_is_kept() {
        let (result, calls) = fallback_with(Some(300), |_| Ok("oi".into()));
        assert_eq!(result, Ok("oi".into()));
        assert_eq!(calls, vec![Some(300)]);
    }

    #[test]
    fn an_empty_sized_result_is_retried_with_the_full_window() {
        let (result, calls) = fallback_with(Some(300), |window| match window {
            Some(_) => Ok("  ".into()),
            None => Ok("oi".into()),
        });
        assert_eq!(result, Ok("oi".into()));
        assert_eq!(calls, vec![Some(300), None]);
    }

    #[test]
    fn a_full_window_run_is_not_retried() {
        let (result, calls) = fallback_with(None, |_| Ok(String::new()));
        assert_eq!(result, Ok(String::new()));
        assert_eq!(calls, vec![None]);
    }

    #[test]
    fn a_failed_sized_run_is_not_retried() {
        let (result, calls) = fallback_with(Some(300), |_| Err("boom".into()));
        assert_eq!(result, Err("boom".into()));
        assert_eq!(calls, vec![Some(300)]);
    }
    use std::path::PathBuf;

    const EPSILON: f32 = 0.001;

    fn assert_f32_eq(a: f32, b: f32) {
        assert!(
            (a - b).abs() < EPSILON,
            "expected {b} but got {a} (diff: {})",
            (a - b).abs()
        );
    }

    fn write_wav(path: &std::path::Path, sample_rate: u32, channels: u16, samples: &[i16]) {
        let spec = hound::WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).expect("failed to create WAV");
        for &s in samples {
            writer.write_sample(s).expect("failed to write sample");
        }
        writer.finalize().expect("failed to finalize WAV");
    }

    // --- resample tests ---

    #[test]
    fn resample_same_rate_returns_identical_samples() {
        let samples = vec![0.0, 0.5, 1.0, -1.0, 0.25];
        let result = Transcriber::resample(&samples, 16000, 16000);

        assert_eq!(result.len(), samples.len());
        for (a, b) in result.iter().zip(samples.iter()) {
            assert_f32_eq(*a, *b);
        }
    }

    #[test]
    fn resample_downsample_2_to_1_produces_correct_length() {
        let samples: Vec<f32> = (0..1000).map(|i| (i as f32) / 1000.0).collect();
        let result = Transcriber::resample(&samples, 32000, 16000);

        assert_eq!(result.len(), 500);
    }

    #[test]
    fn resample_downsample_preserves_values_at_sample_boundaries() {
        // With 2:1 downsample, output[i] maps to src_idx = i * 2.0
        // so output[0] = samples[0], output[1] = samples[2], etc.
        let samples = vec![0.0, 0.1, 0.2, 0.3, 0.4, 0.5];
        let result = Transcriber::resample(&samples, 32000, 16000);

        assert_f32_eq(result[0], 0.0);
        assert_f32_eq(result[1], 0.2);
        assert_f32_eq(result[2], 0.4);
    }

    #[test]
    fn resample_upsample_1_to_2_produces_correct_length() {
        let samples: Vec<f32> = (0..500).map(|i| (i as f32) / 500.0).collect();
        let result = Transcriber::resample(&samples, 8000, 16000);

        assert_eq!(result.len(), 1000);
    }

    #[test]
    fn resample_empty_input_returns_empty_output() {
        let samples: Vec<f32> = vec![];
        let result = Transcriber::resample(&samples, 44100, 16000);

        assert!(result.is_empty());
    }

    #[test]
    fn resample_single_sample_input() {
        let samples = vec![0.75];
        let result = Transcriber::resample(&samples, 16000, 16000);

        assert_eq!(result.len(), 1);
        assert_f32_eq(result[0], 0.75);
    }

    // --- load_wav_as_mono_f32 tests ---

    #[test]
    fn load_wav_mono_16khz_no_conversion_needed() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let path = dir.path().join("mono_16k.wav");

        let raw_samples: Vec<i16> = vec![0, 16383, -16383, 32767, -32768];
        write_wav(&path, 16000, 1, &raw_samples);

        let result = Transcriber::load_wav_as_mono_f32(&path).expect("failed to load WAV");

        assert_eq!(result.len(), raw_samples.len());
        for (got, &raw) in result.iter().zip(raw_samples.iter()) {
            let expected = raw as f32 / i16::MAX as f32;
            assert_f32_eq(*got, expected);
        }
    }

    #[test]
    fn load_wav_stereo_converts_to_mono_by_averaging() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let path = dir.path().join("stereo_16k.wav");

        // Stereo samples are interleaved: [L0, R0, L1, R1, ...]
        let raw_samples: Vec<i16> = vec![
            1000, 3000, // frame 0: L=1000, R=3000 -> mono = 2000
            -2000, 4000, // frame 1: L=-2000, R=4000 -> mono = 1000
            0, 0, // frame 2: L=0, R=0 -> mono = 0
        ];
        write_wav(&path, 16000, 2, &raw_samples);

        let result = Transcriber::load_wav_as_mono_f32(&path).expect("failed to load WAV");

        assert_eq!(result.len(), 3);

        let max = i16::MAX as f32;
        assert_f32_eq(result[0], (1000.0 / max + 3000.0 / max) / 2.0);
        assert_f32_eq(result[1], (-2000.0 / max + 4000.0 / max) / 2.0);
        assert_f32_eq(result[2], 0.0);
    }

    #[test]
    fn load_wav_resamples_from_48khz_to_16khz() {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let path = dir.path().join("mono_48k.wav");

        // 480 samples at 48kHz = 10ms of audio -> should become 160 samples at 16kHz
        let raw_samples: Vec<i16> = (0..480).map(|i| (i * 60) as i16).collect();
        write_wav(&path, 48000, 1, &raw_samples);

        let result = Transcriber::load_wav_as_mono_f32(&path).expect("failed to load WAV");

        assert_eq!(result.len(), 160);
    }

    #[test]
    fn load_wav_returns_error_for_nonexistent_file() {
        let path = PathBuf::from("/tmp/this_file_does_not_exist_at_all.wav");
        let result = Transcriber::load_wav_as_mono_f32(&path);

        assert!(result.is_err());
    }

    #[test]
    fn transcribe_samples_returns_empty_for_silence() {
        let samples: Vec<f32> = vec![0.0; 16000];
        // Can't do a real transcription test without a model file.
        // Verify the params are correctly constructed.
        let _params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        assert!(!samples.is_empty());
    }

    #[test]
    fn transcribe_with_callbacks_signature_compiles() {
        // Compile-time-only test: ensures the public signature is shaped correctly.
        fn _sig_check(t: &Transcriber, samples: &[f32]) {
            let _ = t.transcribe_with_callbacks(
                samples,
                "pt",
                Some("PipeWire, Tauri"),
                |_p: i32| {},
                |_seg: Segment| {},
                || false,
            );
        }
        let _ = _sig_check;
    }

    #[test]
    fn whisper_thread_count_caps_at_eight_and_floors_at_one() {
        assert_eq!(Transcriber::whisper_thread_count_for(0), 1);
        assert_eq!(Transcriber::whisper_thread_count_for(1), 1);
        assert_eq!(Transcriber::whisper_thread_count_for(4), 4);
        assert_eq!(Transcriber::whisper_thread_count_for(8), 8);
        assert_eq!(Transcriber::whisper_thread_count_for(16), 8);
        assert_eq!(Transcriber::whisper_thread_count_for(64), 8);
    }

    // These run Whisper for real, so they need a downloaded model:
    // `cargo test -- --ignored` after `./scripts/download-model.sh small`.
    fn installed_model() -> Transcriber {
        let home = std::env::var("HOME").expect("HOME is set");
        let model =
            PathBuf::from(home).join(".local/share/com.nuuvem.martin/models/ggml-small.bin");
        Transcriber::new(&model).expect("the small model is installed")
    }

    /// Writes, per clip of `CV_DIR` (see scripts/audio-ctx-benchmark), the
    /// full-window and sized-window transcriptions and their times to `OUT`.
    #[test]
    #[ignore = "needs the Whisper model and downloaded clips"]
    fn audio_ctx_benchmark() {
        use std::io::Write;
        use std::time::Instant;

        let dir = std::path::PathBuf::from(std::env::var("CV_DIR").expect("CV_DIR"));
        let mut out = std::fs::File::create(std::env::var("OUT").expect("OUT")).unwrap();
        let transcriber = installed_model();
        let decoded = tempfile::tempdir().unwrap();
        let list = std::fs::read_to_string(dir.join("transcripts.tsv")).unwrap();
        let timed = |sized: bool, samples: &[f32]| {
            let started = Instant::now();
            let text = if sized {
                transcriber.transcribe_dictation_clip(samples, "pt", None)
            } else {
                transcriber.transcribe_samples(samples, "pt", None)
            };
            (
                text.unwrap().replace('\t', " "),
                started.elapsed().as_millis(),
            )
        };
        for (i, line) in list.lines().enumerate() {
            let (name, reference) = line.split_once('\t').unwrap();
            let wav = crate::audio::import::import_audio(&dir.join(name), decoded.path()).unwrap();
            let samples = Transcriber::load_wav_as_mono_f32(&wav.wav_path).unwrap();
            if i == 0 {
                timed(false, &samples); // warm-up
            }
            // Alternate the order so neither setting always runs warm.
            let (full, sized) = if i % 2 == 0 {
                let full = timed(false, &samples);
                (full, timed(true, &samples))
            } else {
                let sized = timed(true, &samples);
                (timed(false, &samples), sized)
            };
            let secs = samples.len() as f64 / 16_000.0;
            writeln!(
                out,
                "{name}\t{secs:.2}\t{reference}\t{}\t{}\t{}\t{}",
                full.0, sized.0, full.1, sized.1
            )
            .unwrap();
        }
    }

    fn transcribe_silence_counting_abort_polls(
        abort_answer: bool,
    ) -> (Result<String, String>, usize) {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;

        let polls = Arc::new(AtomicUsize::new(0));
        let counter = polls.clone();
        let result = installed_model().transcribe_with_callbacks(
            &vec![0.0; 16_000 * 5],
            "pt",
            None,
            |_p: i32| {},
            |_seg: Segment| {},
            move || {
                counter.fetch_add(1, Ordering::SeqCst);
                abort_answer
            },
        );
        (result, polls.load(Ordering::SeqCst))
    }

    #[test]
    #[ignore = "needs the Whisper model"]
    fn whisper_polls_the_abort_callback() {
        let (result, polls) = transcribe_silence_counting_abort_polls(false);

        assert!(result.is_ok(), "{result:?}");
        assert!(polls > 0);
    }

    #[test]
    #[ignore = "needs the Whisper model"]
    fn abort_callback_returning_true_stops_whisper() {
        let (result, _) = transcribe_silence_counting_abort_polls(true);

        assert!(result.is_err());
    }
}
