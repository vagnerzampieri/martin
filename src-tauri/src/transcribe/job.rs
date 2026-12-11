#![allow(dead_code)]

use std::path::PathBuf;

use crate::audio::activity::SpeakerActivity;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum JobKind {
    Dictation,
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
}

/// Text and timed segments gathered from whisper during one finalize run.
#[derive(Default)]
struct Accumulator {
    text: String,
    segments: Vec<Segment>,
}

impl Accumulator {
    fn new(prefix: String) -> Self {
        Self {
            text: prefix,
            segments: Vec::new(),
        }
    }

    /// Appends a whisper segment and returns the raw text so far, or `None`
    /// when the segment is blank.
    fn add(&mut self, seg: Segment) -> Option<&str> {
        let trimmed = seg.text.trim();
        if trimmed.is_empty() {
            return None;
        }
        // A trailing separator from the prefix (e.g. "\n\n" for a paragraph
        // break) already splits the words.
        if !self.text.is_empty() && !self.text.ends_with(char::is_whitespace) {
            self.text.push(' ');
        }
        self.text.push_str(trimmed);
        self.push_segment(seg);
        Some(&self.text)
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

    fn into_completion(self, duration_secs: f64) -> Completion {
        Completion {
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
        JobKind::Dictation => Vec::new(),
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
    text: String,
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
/// Persistence is debounced: SQLite writes happen at most every
/// `PERSIST_DEBOUNCE_MS` to avoid fsync storms during fast segment cadence.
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
    const PERSIST_DEBOUNCE_MS: u64 = 1000;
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
    let last_persist = Arc::new(Mutex::new(Instant::now()));
    let last_persist_for_callback = last_persist.clone();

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
        let new_text = match acc_for_callback.lock() {
            Ok(mut acc) => match acc.add(seg) {
                Some(text) => text.to_string(),
                None => return,
            },
            Err(_) => {
                log::warn!("finalize id={} accumulator poisoned; segment skipped", id);
                return;
            }
        };

        // Debounced persistence: write at most once per PERSIST_DEBOUNCE_MS.
        // The final authoritative write happens in finish_job's Complete arm.
        let should_persist = match last_persist_for_callback.lock() {
            Ok(mut last) => {
                if last.elapsed() >= Duration::from_millis(PERSIST_DEBOUNCE_MS) {
                    *last = Instant::now();
                    true
                } else {
                    false
                }
            }
            Err(_) => false,
        };

        if should_persist {
            if let Ok(s) = store_for_callback.lock() {
                let _ = s.update_text(id, &new_text, duration_secs);
            }
        }

        // Emit on every segment — UI feedback should be immediate even when
        // SQLite writes are debounced.
        let _ = app_for_callback.emit("transcription://text", TextPayload { id, text: new_text });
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
            let completion =
                take_accumulator(&accumulated, committed_prefix).into_completion(duration_secs);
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
            // started with — complete with that text. Losing the un-transcribed
            // tail is strictly better than discarding the whole dictation.
            let fallback = take_accumulator(&accumulated, committed_prefix);
            if !fallback.has_text() {
                log::error!("finalize id={} error: {} (no fallback text)", id, e);
                FinalizeOutcome::Error(e)
            } else {
                log::warn!(
                    "finalize id={} error: {} — completing with fallback text ({} chars)",
                    id,
                    e,
                    fallback.text.trim().len()
                );
                FinalizeOutcome::Complete(fallback.into_completion(duration_secs))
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

/// Saves the transcription, and only once it is safely stored releases the
/// source recording. On failure the WAV and its pending row stay, so the
/// user can transcribe it again, and the final text is still written on
/// its own: in-app dictation has no audio left to retry from.
fn save_completion(
    store: &Store,
    job: &TranscriptionJob,
    completion: &Completion,
) -> Result<(), String> {
    let segments = segments_to_store(&job.kind, &completion.segments);
    if let Err(e) = store.complete_with_segments(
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

    if let JobKind::PendingFile {
        wav_path,
        pending_id,
        ..
    } = &job.kind
    {
        if let Err(e) = std::fs::remove_file(wav_path) {
            log::warn!("finish_job: failed to remove WAV {:?}: {}", wav_path, e);
        }
        if let Err(e) = store.delete_pending(*pending_id) {
            log::warn!("finish_job: failed to delete pending {}: {}", pending_id, e);
        }
    }
    Ok(())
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
                    save_completion(&s, &job, &completion)?;
                    s.get(id)
                });
            match saved {
                Ok(transcription) => {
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
                let _ = s.delete(id);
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
        let job = TranscriptionJob::new(7, JobKind::Dictation);
        assert_eq!(job.id, 7);
        assert_eq!(job.committed_text, "");
        assert!(!job.is_cancelled());
    }

    #[test]
    fn cancel_sets_the_flag() {
        let job = TranscriptionJob::new(1, JobKind::Dictation);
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

    #[test]
    fn accumulator_joins_segments_with_a_space() {
        let mut acc = Accumulator::new(String::new());

        acc.add(timed(0, 900, " Olá"));
        let text = acc.add(timed(900, 1800, " mundo")).map(str::to_string);

        assert_eq!(text.as_deref(), Some("Olá mundo"));
    }

    #[test]
    fn accumulator_keeps_the_paragraph_break_from_the_prefix() {
        let mut acc = Accumulator::new("Antes.\n\n".into());

        let text = acc.add(timed(0, 900, " depois")).map(str::to_string);

        assert_eq!(text.as_deref(), Some("Antes.\n\ndepois"));
    }

    #[test]
    fn accumulator_ignores_blank_segments() {
        let mut acc = Accumulator::new("Antes".into());

        assert!(acc.add(timed(0, 900, "   ")).is_none());
        assert!(acc.into_completion(1.0).segments.is_empty());
    }

    #[test]
    fn accumulator_completion_normalizes_text_and_keeps_timestamps() {
        let mut acc = Accumulator::new(String::new());
        acc.add(timed(0, 1500, " olá vírgula tudo bem"));
        acc.add(timed(1500, 3000, " como vai ponto de interrogação"));

        let completion = acc.into_completion(3.0);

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

        assert!(acc.into_completion(1.0).segments.is_empty());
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
        let job = TranscriptionJob::new(id, JobKind::Dictation);

        save_completion(&store, &job, &completion()).unwrap();

        assert_eq!(store.get(id).unwrap().text, "Olá.");
        assert!(store.list_segments(id).unwrap().is_empty());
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
