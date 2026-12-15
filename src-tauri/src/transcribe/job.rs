#![allow(dead_code)]

use std::path::PathBuf;

use crate::audio::activity::SpeakerActivity;
use crate::dictation_audio;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum JobKind {
    /// `nothing_lost` is false when the live loop dropped audio it could not
    /// transcribe.
    Dictation { nothing_lost: bool },
    /// `activity` is how loud each track of the recording was, when both
    /// were mixed; it labels the segments You or Others.
    PendingFile {
        wav_path: PathBuf,
        pending_id: i64,
        activity: Option<SpeakerActivity>,
    },
}

#[derive(Clone)]
pub struct TranscriptionJob {
    pub id: i64,
    pub kind: JobKind,
    pub cancel_flag: Arc<AtomicBool>,
    pub committed_text: String,
}

// Cloning a `TranscriptionJob` clones the `Arc<AtomicBool>` — both copies
// observe the same cancel flag. This is what lets `cancel_job` (which
// holds the copy stored in `current_job`) signal the worker thread (which
// owns the original).

impl TranscriptionJob {
    pub fn new(id: i64, kind: JobKind) -> Self {
        Self {
            id,
            kind,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            committed_text: String::new(),
        }
    }

    pub fn cancel(&self) {
        self.cancel_flag
            .store(true, std::sync::atomic::Ordering::Release);
    }

    pub fn is_transcribing(&self, pending: i64) -> bool {
        matches!(self.kind, JobKind::PendingFile { pending_id, .. } if pending_id == pending)
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel_flag.load(std::sync::atomic::Ordering::Acquire)
    }
}

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::db::store::Store;
use crate::transcribe::segment::Segment;
use crate::transcribe::whisper::Transcriber;

/// Final outcome of a finalize run. Used by the orchestrator to decide
/// whether to emit `complete`, `cancelled`, or `error`.
#[derive(Debug)]
pub enum FinalizeOutcome {
    Complete(Completion),
    Cancelled,
    Error(String),
}

/// What a successful finalize run produced, ready to be saved.
#[derive(Debug)]
pub struct Completion {
    pub final_text: String,
    pub duration_secs: f64,
    pub segments: Vec<Segment>,
    /// False when whisper failed partway and this is only the text so far.
    covers_all_audio: bool,
}

/// What one segment added to the text, separator included. The first piece
/// of a run also carries the text from before it.
#[derive(Debug, PartialEq, Eq)]
struct TextPiece {
    text: String,
    first: bool,
}

/// How often the partial text is saved during a run. Each save writes and
/// indexes the whole text, so it must not follow the segments.
const PERSIST_INTERVAL: Duration = Duration::from_secs(10);

struct PersistTimer {
    last: Instant,
}

impl PersistTimer {
    fn new(now: Instant) -> Self {
        Self { last: now }
    }

    fn due(&mut self, now: Instant) -> bool {
        let due = now.duration_since(self.last) >= PERSIST_INTERVAL;
        if due {
            self.last = now;
        }
        due
    }
}

/// Text and timed segments gathered from whisper during one finalize run.
#[derive(Default)]
struct Accumulator {
    text: String,
    started: bool,
    segments: Vec<Segment>,
}

impl Accumulator {
    fn new(prefix: String) -> Self {
        Self {
            text: prefix,
            started: false,
            segments: Vec::new(),
        }
    }

    /// Appends a whisper segment and returns the raw piece it added, or
    /// `None` when the segment is blank.
    fn add(&mut self, seg: Segment) -> Option<TextPiece> {
        let trimmed = seg.text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let first = !std::mem::replace(&mut self.started, true);
        let piece_start = if first { 0 } else { self.text.len() };
        // A trailing separator from the prefix (e.g. "\n\n" for a paragraph
        // break) already splits the words.
        if !self.text.is_empty() && !self.text.ends_with(char::is_whitespace) {
            self.text.push(' ');
        }
        self.text.push_str(trimmed);
        self.push_segment(seg);
        Some(TextPiece {
            text: self.text[piece_start..].to_string(),
            first,
        })
    }

    /// Keeps the segment with the same cleanup the final text gets,
    /// dropping it when nothing is left (punctuation noise, lone commands).
    fn push_segment(&mut self, mut seg: Segment) {
        seg.text = crate::postprocess::normalize(seg.text.trim());
        if !seg.text.is_empty() {
            self.segments.push(seg);
        }
    }

    fn has_text(&self) -> bool {
        !self.text.trim().is_empty()
    }

    fn into_completion(self, duration_secs: f64, covers_all_audio: bool) -> Completion {
        Completion {
            covers_all_audio,
            final_text: crate::postprocess::normalize(&self.text),
            duration_secs,
            segments: self.segments,
        }
    }
}

/// Only whole-file jobs have timestamps relative to the recording. A
/// dictation finalize transcribes just the tail, so its times would lie.
/// A recording of both tracks also gets its speakers.
fn segments_to_store(kind: &JobKind, segments: &[Segment]) -> Vec<Segment> {
    match kind {
        JobKind::PendingFile {
            activity: Some(activity),
            ..
        } => crate::transcribe::speakers::label_segments(segments, activity),
        JobKind::PendingFile { activity: None, .. } => segments.to_vec(),
        JobKind::Dictation { .. } => Vec::new(),
    }
}

#[derive(Clone, Serialize)]
struct ProgressPayload {
    id: i64,
    percent: u8,
}

#[derive(Clone, Serialize)]
struct TextPayload {
    id: i64,
    /// Only what the segment added, so events do not grow with the
    /// transcript. `first` says to replace what is shown.
    text: String,
    first: bool,
}

#[derive(Clone, Serialize)]
pub struct ErrorPayload {
    pub id: i64,
    pub error: String,
}

#[derive(Clone, Serialize)]
struct CancelledPayload {
    id: i64,
}

/// Runs whisper on `samples`, updating the row in `store` and emitting
/// `transcription://*` events. Returns the outcome so the orchestrator
/// can choose the terminal action (mark_complete, delete, leave partial).
///
/// The partial text is saved at most every `PERSIST_INTERVAL`.
/// The Tauri text event is emitted on every segment for live UI feedback.
/// `finish_job`'s Complete arm performs the final authoritative write, so
/// no data is lost if the last debounced write was skipped.
#[allow(clippy::too_many_arguments)]
pub fn run_finalize_dictation(
    job: &TranscriptionJob,
    transcriber: &Transcriber,
    samples: Vec<f32>,
    duration_secs: f64,
    language: String,
    initial_prompt: Option<String>,
    store: Arc<Mutex<Store>>,
    app_handle: AppHandle,
) -> FinalizeOutcome {
    // Whisper trips on very short clips (<~1s of mono 16kHz audio is
    // 16000 samples). Below this we skip the inference pass entirely
    // and use the live-loop's prefix as the final text.
    const MIN_FINALIZE_SAMPLES: usize = 16_000;

    let id = job.id;
    let cancel_flag = job.cancel_flag.clone();
    let committed_prefix = job.committed_text.clone();

    if samples.len() < MIN_FINALIZE_SAMPLES {
        log::debug!(
            "finalize id={} samples below threshold ({} < {}); using prefix-only path",
            id,
            samples.len(),
            MIN_FINALIZE_SAMPLES
        );
        return if committed_prefix.trim().is_empty() {
            FinalizeOutcome::Cancelled
        } else {
            FinalizeOutcome::Complete(Completion {
                final_text: committed_prefix,
                duration_secs,
                segments: Vec::new(),
                covers_all_audio: true,
            })
        };
    }

    log::debug!(
        "finalize id={} starting whisper on {} samples (~{:.1}s) prefix_chars={}",
        id,
        samples.len(),
        samples.len() as f64 / 16000.0,
        committed_prefix.len()
    );

    let accumulated = Arc::new(Mutex::new(Accumulator::new(committed_prefix.clone())));
    let acc_for_callback = accumulated.clone();
    let store_for_callback = store.clone();
    let app_for_callback = app_handle.clone();
    let mut persist_timer = PersistTimer::new(Instant::now());

    let on_progress = {
        let app = app_handle.clone();
        move |percent: i32| {
            let p = percent.clamp(0, 100) as u8;
            let _ = app.emit(
                "transcription://progress",
                ProgressPayload { id, percent: p },
            );
        }
    };

    let on_segment = move |seg: Segment| {
        // A poisoned lock means an earlier callback panicked. Skip the
        // segment rather than propagate a panic into whisper's thread.
        let piece = match acc_for_callback.lock() {
            Ok(mut acc) => {
                let Some(piece) = acc.add(seg) else { return };
                if persist_timer.due(Instant::now()) {
                    if let Ok(s) = store_for_callback.lock() {
                        let _ = s.update_text(id, &acc.text, duration_secs);
                    }
                }
                piece
            }
            Err(_) => {
                log::warn!("finalize id={} accumulator poisoned; segment skipped", id);
                return;
            }
        };

        let _ = app_for_callback.emit(
            "transcription://text",
            TextPayload {
                id,
                text: piece.text,
                first: piece.first,
            },
        );
    };

    let abort_flag = cancel_flag.clone();
    let on_abort = move || abort_flag.load(std::sync::atomic::Ordering::Acquire);

    let audio_secs = samples.len() as f64 / 16000.0;
    let started = std::time::Instant::now();
    let result = transcriber.transcribe_with_callbacks(
        &samples,
        &language,
        initial_prompt.as_deref(),
        on_progress,
        on_segment,
        on_abort,
    );
    log_whisper_timing(id, audio_secs, started.elapsed(), &result, &cancel_flag);

    // Trust whisper's return value: an aborted inference returns Err. Do
    // NOT post-hoc check the cancel flag against an Ok result — that would
    // turn a successful-but-late-cancel into a phantom cancellation
    // (deleting work the user actually got back).
    match result {
        Ok(_) => {
            let text_is_whole = !accumulated.is_poisoned();
            let completion = take_accumulator(&accumulated, committed_prefix)
                .into_completion(duration_secs, text_is_whole);
            log::info!(
                "finalize id={} complete: {} chars",
                id,
                completion.final_text.len()
            );
            FinalizeOutcome::Complete(completion)
        }
        Err(_) if cancel_flag.load(std::sync::atomic::Ordering::Acquire) => {
            log::info!("finalize id={} cancelled", id);
            FinalizeOutcome::Cancelled
        }
        Err(e) => {
            // Whisper failure (for example a failed allocation in the
            // encoder). If we already have accumulated text — either
            // from segments produced before the failure OR from the prefix we
            // started with — keep that text and say it is not all of it, so
            // `save_completion` keeps the audio.
            let fallback = take_accumulator(&accumulated, committed_prefix);
            if !fallback.has_text() {
                log::error!("finalize id={} error: {} (no fallback text)", id, e);
                FinalizeOutcome::Error(e)
            } else {
                log::warn!(
                    "finalize id={} error: {} — keeping the text so far ({} chars)",
                    id,
                    e,
                    fallback.text.trim().len()
                );
                FinalizeOutcome::Complete(fallback.into_completion(duration_secs, false))
            }
        }
    }
}

/// Moves the run's result out of the shared accumulator. If a callback
/// panicked and poisoned it, falls back to the text committed before the run.
/// One line per Whisper run, whatever its outcome, so slow runs show up
/// even when they were cancelled or failed.
fn log_whisper_timing<T, E>(
    id: i64,
    audio_secs: f64,
    took: std::time::Duration,
    result: &Result<T, E>,
    cancel_flag: &std::sync::atomic::AtomicBool,
) {
    let outcome = match result {
        Ok(_) => "ok",
        Err(_) if cancel_flag.load(std::sync::atomic::Ordering::Acquire) => "cancelled",
        Err(_) => "error",
    };
    let factor = crate::timing::real_time_factor(audio_secs, took);
    log::info!(
        "whisper id={} audio={:.1}s took={:.1}s rtf={} outcome={}",
        id,
        audio_secs,
        took.as_secs_f64(),
        crate::timing::format_factor(factor),
        outcome
    );
}

fn take_accumulator(accumulated: &Mutex<Accumulator>, committed_prefix: String) -> Accumulator {
    match accumulated.lock() {
        Ok(mut acc) => std::mem::take(&mut *acc),
        Err(_) => {
            log::warn!("finalize: accumulator poisoned; keeping the committed prefix only");
            Accumulator::new(committed_prefix)
        }
    }
}

/// Loads the WAV at `wav_path` then runs the same finalize loop as the
/// dictation worker. On success, the caller is responsible for deleting
/// the WAV and the matching `pending_recordings` row.
pub fn run_finalize_pending_file(
    job: &TranscriptionJob,
    transcriber: &Transcriber,
    wav_path: &std::path::Path,
    language: String,
    initial_prompt: Option<String>,
    store: Arc<Mutex<Store>>,
    app_handle: AppHandle,
) -> FinalizeOutcome {
    let samples = match Transcriber::load_wav_as_mono_f32(wav_path) {
        Ok(s) => s,
        Err(e) => return FinalizeOutcome::Error(format!("Failed to read WAV: {}", e)),
    };

    let duration_secs = match crate::transcribe::whisper::wav_duration_secs(wav_path) {
        Ok(d) => d,
        Err(e) => return FinalizeOutcome::Error(format!("Failed to read WAV duration: {}", e)),
    };

    run_finalize_dictation(
        job,
        transcriber,
        samples,
        duration_secs,
        language,
        initial_prompt,
        store,
        app_handle,
    )
}

#[derive(Clone, Serialize)]
struct CompletePayload {
    id: i64,
    transcription: crate::db::store::Transcription,
}

/// Error the UI turns into a message: the text so far and the recording were
/// both kept.
const INCOMPLETE: &str = "transcription_incomplete";

#[derive(Debug, PartialEq, Eq)]
enum Saved {
    Finished,
    /// Whisper failed partway through a recording. It is still pending, so
    /// the user can transcribe it again.
    StoppedEarly,
}

/// Saves the transcription, and only once it is safely stored releases the
/// source audio. On failure the WAV stays, with its pending row if it has
/// one, so the user can transcribe it again. The final text is still written
/// on its own: the app cannot transcribe a dictation's WAV again.
fn save_completion(
    store: &Store,
    job: &TranscriptionJob,
    completion: &Completion,
) -> Result<Saved, String> {
    let segments = segments_to_store(&job.kind, &completion.segments);
    let stopped_early =
        matches!(job.kind, JobKind::PendingFile { .. }) && !completion.covers_all_audio;
    let write = if stopped_early {
        Store::keep_partial_with_segments
    } else {
        Store::complete_with_segments
    };
    if let Err(e) = write(
        store,
        job.id,
        &completion.final_text,
        completion.duration_secs,
        &segments,
    ) {
        if let Err(text_err) =
            store.update_text(job.id, &completion.final_text, completion.duration_secs)
        {
            log::error!(
                "finish_job id={} could not keep the final text either: {}",
                job.id,
                text_err
            );
        }
        return Err(e);
    }
    if stopped_early {
        return Ok(Saved::StoppedEarly);
    }

    match &job.kind {
        JobKind::Dictation { nothing_lost } if *nothing_lost && completion.covers_all_audio => {
            dictation_audio::discard(store, job.id)
        }
        JobKind::Dictation { .. } => log::warn!(
            "dictation id={}: part of it was not transcribed; audio kept",
            job.id
        ),
        JobKind::PendingFile {
            wav_path,
            pending_id,
            ..
        } => {
            if let Err(e) = store.replace_earlier_attempts(job.id, *pending_id) {
                log::warn!("finish_job id={}: earlier attempts kept: {}", job.id, e);
            }
            if let Err(e) = std::fs::remove_file(wav_path) {
                log::warn!("finish_job: failed to remove WAV {:?}: {}", wav_path, e);
            }
            if let Err(e) = store.delete_pending(*pending_id) {
                log::warn!("finish_job: failed to delete pending {}: {}", pending_id, e);
            }
        }
    }
    Ok(Saved::Finished)
}

/// Apply the terminal effect of a finalize run to the DB and the filesystem,
/// then emit the matching event. The caller is responsible for clearing
/// `current_job` from `AppState` BEFORE calling `finish_job` so that any
/// frontend handler reacting to the emitted terminal event can immediately
/// initiate a new job without seeing a stale `current_job` reservation.
/// Returns true only when a complete transcription was saved.
pub fn finish_job(
    job: TranscriptionJob,
    outcome: FinalizeOutcome,
    store: Arc<Mutex<Store>>,
    app_handle: AppHandle,
) -> bool {
    let id = job.id;
    match outcome {
        FinalizeOutcome::Complete(completion) => {
            // Every branch must emit a terminal event, or the UI waits forever.
            let saved = store
                .lock()
                .map_err(|_| "Database unavailable".to_string())
                .and_then(|s| {
                    let saved = save_completion(&s, &job, &completion)?;
                    Ok((saved, s.get(id)?))
                });
            match saved {
                Ok((Saved::StoppedEarly, _)) => {
                    log::warn!("finish_job id={} stopped early; recording kept", id);
                    let error = INCOMPLETE.to_string();
                    let _ = app_handle.emit("transcription://error", ErrorPayload { id, error });
                    false
                }
                Ok((Saved::Finished, transcription)) => {
                    let _ = app_handle.emit(
                        "transcription://complete",
                        CompletePayload { id, transcription },
                    );
                    true
                }
                Err(e) => {
                    log::error!("finish_job id={} failed to save transcription: {}", id, e);
                    let _ = app_handle.emit("transcription://error", ErrorPayload { id, error: e });
                    false
                }
            }
        }
        FinalizeOutcome::Cancelled => {
            if let Ok(s) = store.lock() {
                // Cancel = discard everything. The transcription row, if
                // any, is removed. For pending-file kind we leave BOTH the
                // WAV and the pending_recordings row untouched so the user
                // can simply click Transcrever again.
                let _ = dictation_audio::delete_transcription(&s, id);
            }
            let _ = app_handle.emit("transcription://cancelled", CancelledPayload { id });
            false
        }
        FinalizeOutcome::Error(err) => {
            // Row stays partial (status='partial') with whatever the
            // debounced segment callback persisted. The user sees it in
            // History via the partial badge — same shape as crash recovery.
            let _ = app_handle.emit("transcription://error", ErrorPayload { id, error: err });
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::activity::SpeakerActivity;
    use crate::transcribe::segment::Speaker;

    #[test]
    fn new_initializes_with_empty_text_and_unset_flag() {
        let job = TranscriptionJob::new(7, JobKind::Dictation { nothing_lost: true });
        assert_eq!(job.id, 7);
        assert_eq!(job.committed_text, "");
        assert!(!job.is_cancelled());
    }

    #[test]
    fn a_job_knows_which_recording_it_is_transcribing() {
        let recording = JobKind::PendingFile {
            wav_path: PathBuf::new(),
            pending_id: 3,
            activity: None,
        };
        assert!(TranscriptionJob::new(1, recording.clone()).is_transcribing(3));
        assert!(!TranscriptionJob::new(1, recording).is_transcribing(1));
        let dictation = JobKind::Dictation { nothing_lost: true };
        assert!(!TranscriptionJob::new(3, dictation).is_transcribing(3));
    }

    #[test]
    fn cancel_sets_the_flag() {
        let job = TranscriptionJob::new(1, JobKind::Dictation { nothing_lost: true });
        assert!(!job.is_cancelled());
        job.cancel();
        assert!(job.is_cancelled());
    }

    #[test]
    fn pending_file_carries_path_and_id() {
        let kind = JobKind::PendingFile {
            wav_path: PathBuf::from("/tmp/foo.wav"),
            pending_id: 42,
            activity: None,
        };
        let job = TranscriptionJob::new(10, kind);
        match &job.kind {
            JobKind::PendingFile {
                wav_path,
                pending_id,
                ..
            } => {
                assert_eq!(wav_path, &PathBuf::from("/tmp/foo.wav"));
                assert_eq!(*pending_id, 42);
            }
            _ => panic!("wrong kind"),
        }
    }

    fn seg(text: &str) -> Segment {
        Segment {
            start_ms: 0,
            end_ms: 900,
            text: text.into(),
            speaker: None,
        }
    }

    fn timed(start_ms: i64, end_ms: i64, text: &str) -> Segment {
        Segment {
            start_ms,
            end_ms,
            text: text.into(),
            speaker: None,
        }
    }

    fn piece(text: &str, first: bool) -> Option<TextPiece> {
        Some(TextPiece {
            text: text.to_string(),
            first,
        })
    }

    #[test]
    fn each_segment_adds_only_its_own_piece() {
        let mut acc = Accumulator::new(String::new());

        assert_eq!(acc.add(timed(0, 900, " Olá")), piece("Olá", true));
        assert_eq!(acc.add(timed(900, 1800, " mundo")), piece(" mundo", false));
        assert_eq!(acc.text, "Olá mundo");
    }

    #[test]
    fn the_first_piece_carries_the_prefix_and_its_paragraph_break() {
        let mut acc = Accumulator::new("Antes.\n\n".into());

        assert_eq!(
            acc.add(timed(0, 900, " depois")),
            piece("Antes.\n\ndepois", true)
        );
        assert_eq!(acc.add(timed(900, 1800, " fim")), piece(" fim", false));
    }

    #[test]
    fn a_blank_segment_does_not_use_up_the_first_piece() {
        let mut acc = Accumulator::new("Antes ".into());

        assert_eq!(acc.add(timed(0, 900, "   ")), None);
        assert_eq!(
            acc.add(timed(900, 1800, " depois")),
            piece("Antes depois", true)
        );
    }

    #[test]
    fn the_partial_text_is_saved_at_most_every_ten_seconds() {
        let start = Instant::now();
        let after = |secs| start + Duration::from_secs(secs);
        let mut timer = PersistTimer::new(start);

        assert!(!timer.due(after(9)));
        assert!(timer.due(after(10)));
        assert!(!timer.due(after(19)));
        assert!(timer.due(after(20)));
    }

    #[test]
    fn accumulator_ignores_blank_segments() {
        let mut acc = Accumulator::new("Antes".into());

        assert!(acc.add(timed(0, 900, "   ")).is_none());
        assert!(acc.into_completion(1.0, true).segments.is_empty());
    }

    #[test]
    fn accumulator_completion_normalizes_text_and_keeps_timestamps() {
        let mut acc = Accumulator::new(String::new());
        acc.add(timed(0, 1500, " olá vírgula tudo bem"));
        acc.add(timed(1500, 3000, " como vai ponto de interrogação"));

        let completion = acc.into_completion(3.0, true);

        assert_eq!(completion.final_text, "Olá, tudo bem como vai?");
        assert_eq!(completion.duration_secs, 3.0);
        assert_eq!(
            completion.segments,
            vec![
                timed(0, 1500, "Olá, tudo bem"),
                timed(1500, 3000, "Como vai?")
            ]
        );
    }

    #[test]
    fn accumulator_drops_segments_left_empty_by_cleanup() {
        let mut acc = Accumulator::new(String::new());

        acc.add(timed(0, 900, " ..."));

        assert!(acc.into_completion(1.0, true).segments.is_empty());
    }

    fn pending_file_job(store: &Store, id: i64) -> (TranscriptionJob, tempfile::TempPath, i64) {
        pending_file_job_with(store, id, None)
    }

    fn pending_file_job_with(
        store: &Store,
        id: i64,
        activity: Option<SpeakerActivity>,
    ) -> (TranscriptionJob, tempfile::TempPath, i64) {
        let wav = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let pending_id = store
            .save_pending(wav.to_str().unwrap(), 1.0, None)
            .unwrap();
        let job = TranscriptionJob::new(
            id,
            JobKind::PendingFile {
                wav_path: wav.to_path_buf(),
                pending_id,
                activity,
            },
        );
        (job, wav, pending_id)
    }

    fn completion() -> Completion {
        Completion {
            final_text: "Olá.".into(),
            duration_secs: 1.0,
            segments: vec![seg("Olá.")],
            covers_all_audio: true,
        }
    }

    #[test]
    fn saved_completion_releases_the_pending_recording() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(db.path()).unwrap();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        let (job, wav, pending_id) = pending_file_job(&store, id);

        save_completion(&store, &job, &completion()).unwrap();

        assert!(!wav.exists());
        assert!(store.get_pending(pending_id).is_err());
        assert_eq!(store.list_segments(id).unwrap(), vec![seg("Olá.")]);
    }

    fn two_speaker_completion() -> Completion {
        Completion {
            covers_all_audio: true,
            final_text: "Oi. Olá.".into(),
            duration_secs: 1.0,
            segments: vec![timed(0, 0, "Oi."), timed(100, 100, "Olá.")],
        }
    }

    #[test]
    fn pending_file_completion_stores_labelled_segments() {
        use crate::audio::activity::FrameLevels;
        let db = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(db.path()).unwrap();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        let activity = SpeakerActivity::new(vec![
            FrameLevels {
                mic: 400,
                system: 0,
            },
            FrameLevels {
                mic: 0,
                system: 400,
            },
        ]);
        let (job, _wav, _) = pending_file_job_with(&store, id, Some(activity));

        save_completion(&store, &job, &two_speaker_completion()).unwrap();

        let speakers: Vec<_> = store
            .list_segments(id)
            .unwrap()
            .into_iter()
            .map(|s| s.speaker)
            .collect();
        assert_eq!(speakers, vec![Some(Speaker::You), Some(Speaker::Others)]);
    }

    #[test]
    fn pending_file_without_activity_stores_no_labels() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(db.path()).unwrap();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        let (job, _wav, _) = pending_file_job(&store, id);

        save_completion(&store, &job, &two_speaker_completion()).unwrap();

        assert!(store
            .list_segments(id)
            .unwrap()
            .iter()
            .all(|s| s.speaker.is_none()));
    }

    #[test]
    fn a_recording_transcribed_partway_stays_for_a_retry() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(db.path()).unwrap();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        let (job, wav, pending_id) = pending_file_job(&store, id);
        let completion = Completion {
            covers_all_audio: false,
            ..completion()
        };

        assert_eq!(
            save_completion(&store, &job, &completion),
            Ok(Saved::StoppedEarly)
        );

        assert!(wav.exists(), "recording deleted");
        assert!(store.get_pending(pending_id).is_ok());
        assert_eq!(store.get(id).unwrap().status, "partial");
    }

    #[test]
    fn a_good_retry_replaces_the_attempt_that_stopped_early() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(db.path()).unwrap();
        let (mut job, wav, pending_id) = pending_file_job(&store, 0);
        job.id = store.insert_attempt("1", "pt", pending_id).unwrap();
        let first = job.id;
        let partway = Completion {
            covers_all_audio: false,
            ..completion()
        };
        save_completion(&store, &job, &partway).unwrap();
        job.id = store.insert_attempt("2", "pt", pending_id).unwrap();

        assert_eq!(
            save_completion(&store, &job, &completion()),
            Ok(Saved::Finished)
        );

        assert!(store.get(first).is_err());
        assert_eq!(store.get(job.id).unwrap().status, "complete");
        assert!(!wav.exists());
    }

    #[test]
    fn failed_save_keeps_the_recording_for_a_retry() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(db.path()).unwrap();
        let missing_id = 999;
        let (job, wav, pending_id) = pending_file_job(&store, missing_id);

        let result = save_completion(&store, &job, &completion());

        assert!(result.is_err());
        assert!(wav.exists());
        assert!(store.get_pending(pending_id).is_ok());
    }

    #[test]
    fn dictation_completion_stores_no_segments() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(db.path()).unwrap();
        let id = store.insert_partial("Ditado", "pt").unwrap();
        let job = TranscriptionJob::new(id, JobKind::Dictation { nothing_lost: true });

        save_completion(&store, &job, &completion()).unwrap();

        assert_eq!(store.get(id).unwrap().text, "Olá.");
        assert!(store.list_segments(id).unwrap().is_empty());
    }

    fn dictation_with_audio(store: &Store, dir: &std::path::Path) -> (TranscriptionJob, PathBuf) {
        let wav = dir.join("dictation_1.wav");
        std::fs::write(&wav, b"audio").unwrap();
        let id = store.insert_partial("Ditado", "pt").unwrap();
        store.set_audio_path(id, &wav.to_string_lossy()).unwrap();
        (
            TranscriptionJob::new(id, JobKind::Dictation { nothing_lost: true }),
            wav,
        )
    }

    #[test]
    fn a_saved_dictation_no_longer_needs_its_audio() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("martin.db")).unwrap();
        let (job, wav) = dictation_with_audio(&store, dir.path());

        save_completion(&store, &job, &completion()).unwrap();

        assert!(!wav.exists());
        assert_eq!(store.get(job.id).unwrap().audio_path, None);
    }

    #[test]
    fn a_dictation_saved_with_missing_text_keeps_its_audio() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("martin.db")).unwrap();
        for (nothing_lost, covers_all_audio) in [(false, true), (true, false)] {
            let (mut job, wav) = dictation_with_audio(&store, dir.path());
            job.kind = JobKind::Dictation { nothing_lost };
            let completion = Completion {
                covers_all_audio,
                ..completion()
            };

            save_completion(&store, &job, &completion).unwrap();

            assert!(wav.exists());
            assert!(store.get(job.id).unwrap().audio_path.is_some());
        }
    }

    #[test]
    fn a_dictation_that_could_not_be_saved_keeps_its_audio() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("martin.db");
        let store = Store::new(&db).unwrap();
        let (job, wav) = dictation_with_audio(&store, dir.path());
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER fail_update BEFORE UPDATE ON transcriptions
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();

        assert!(save_completion(&store, &job, &completion()).is_err());

        assert!(wav.exists());
    }

    #[test]
    fn failed_save_still_keeps_the_final_text() {
        let db = tempfile::NamedTempFile::new().unwrap();
        let store = Store::new(db.path()).unwrap();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        rusqlite::Connection::open(db.path())
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER fail_segments BEFORE INSERT ON transcription_segments
                 BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
            )
            .unwrap();
        let (job, wav, _) = pending_file_job(&store, id);

        let result = save_completion(&store, &job, &completion());

        assert!(result.is_err());
        assert!(wav.exists());
        let t = store.get(id).unwrap();
        assert_eq!(t.text, "Olá.");
        assert_eq!(t.status, "partial");
    }
}
