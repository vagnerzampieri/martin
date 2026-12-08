#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

#[derive(Debug, Clone)]
pub enum JobKind {
    Dictation,
    PendingFile { wav_path: PathBuf, pending_id: i64 },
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

/// Keeps a whisper segment with the same cleanup the final text gets,
/// dropping segments that are left empty (silence, suppressed noise).
fn push_segment(segments: &mut Vec<Segment>, mut seg: Segment) {
    seg.text = crate::postprocess::normalize(seg.text.trim());
    if !seg.text.is_empty() {
        segments.push(seg);
    }
}

/// Only whole-file jobs have timestamps relative to the recording. A
/// dictation finalize transcribes just the tail, so its times would lie.
fn segments_to_store<'a>(kind: &JobKind, segments: &'a [Segment]) -> &'a [Segment] {
    match kind {
        JobKind::PendingFile { .. } => segments,
        JobKind::Dictation => &[],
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
        eprintln!(
            "[finalize id={}] samples below threshold ({} < {}); using prefix-only path",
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

    eprintln!(
        "[finalize id={}] starting whisper on {} samples (~{:.1}s) prefix_chars={}",
        id,
        samples.len(),
        samples.len() as f64 / 16000.0,
        committed_prefix.len()
    );

    let accumulated = Arc::new(Mutex::new(committed_prefix.clone()));
    let acc_for_callback = accumulated.clone();
    let segments = Arc::new(Mutex::new(Vec::new()));
    let segments_for_callback = segments.clone();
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
        let trimmed = seg.text.trim();
        if trimmed.is_empty() {
            return;
        }
        // Lock guards may be poisoned if a previous callback panicked.
        // Skip the segment on poison rather than propagate panic into
        // whisper's inference thread.
        let new_text = match acc_for_callback.lock() {
            Ok(mut acc) => {
                if acc.is_empty()
                    || acc
                        .chars()
                        .last()
                        .map(|c| c.is_whitespace())
                        .unwrap_or(false)
                {
                    // Either fresh accumulator or prefix already supplied a
                    // separator (e.g. trailing "\n\n" for a paragraph break).
                    acc.push_str(trimmed);
                } else {
                    acc.push(' ');
                    acc.push_str(trimmed);
                }
                acc.clone()
            }
            Err(_) => return,
        };
        if let Ok(mut segs) = segments_for_callback.lock() {
            push_segment(&mut segs, seg);
        }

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

    let result = transcriber.transcribe_with_callbacks(
        &samples,
        &language,
        initial_prompt.as_deref(),
        on_progress,
        on_segment,
        on_abort,
    );

    // Trust whisper's return value: an aborted inference returns Err. Do
    // NOT post-hoc check the cancel flag against an Ok result — that would
    // turn a successful-but-late-cancel into a phantom cancellation
    // (deleting work the user actually got back).
    match result {
        Ok(_) => {
            let raw_final = accumulated
                .lock()
                .map(|a| a.clone())
                .unwrap_or(committed_prefix);
            let final_text = crate::postprocess::normalize(&raw_final);
            eprintln!("[finalize id={}] complete: {} chars", id, final_text.len());
            FinalizeOutcome::Complete(Completion {
                final_text,
                duration_secs,
                segments: take_segments(&segments),
            })
        }
        Err(_) if cancel_flag.load(std::sync::atomic::Ordering::Acquire) => {
            eprintln!("[finalize id={}] cancelled", id);
            FinalizeOutcome::Cancelled
        }
        Err(e) => {
            // Whisper failure (commonly error -6 = encode/memory pressure on
            // slow machines). If we already have accumulated text — either
            // from segments produced before the failure OR from the prefix we
            // started with — complete with that text. Losing the un-transcribed
            // tail is strictly better than discarding the whole dictation.
            let fallback = accumulated
                .lock()
                .map(|a| a.clone())
                .unwrap_or_else(|_| committed_prefix.clone());
            if fallback.trim().is_empty() {
                eprintln!("[finalize id={}] error: {} (no fallback text)", id, e);
                FinalizeOutcome::Error(e)
            } else {
                eprintln!(
                    "[finalize id={}] error: {} — completing with fallback text ({} chars)",
                    id,
                    e,
                    fallback.trim().len()
                );
                let final_text = crate::postprocess::normalize(&fallback);
                FinalizeOutcome::Complete(Completion {
                    final_text,
                    duration_secs,
                    segments: take_segments(&segments),
                })
            }
        }
    }
}

fn take_segments(segments: &Mutex<Vec<Segment>>) -> Vec<Segment> {
    segments
        .lock()
        .map(|mut s| std::mem::take(&mut *s))
        .unwrap_or_default()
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
/// user can transcribe it again instead of losing the audio.
fn save_completion(
    store: &Store,
    job: &TranscriptionJob,
    completion: &Completion,
) -> Result<(), String> {
    let segments = segments_to_store(&job.kind, &completion.segments);
    store.complete_with_segments(
        job.id,
        &completion.final_text,
        completion.duration_secs,
        segments,
    )?;

    if let JobKind::PendingFile {
        wav_path,
        pending_id,
    } = &job.kind
    {
        if let Err(e) = std::fs::remove_file(wav_path) {
            eprintln!("[finish_job] failed to remove WAV {:?}: {}", wav_path, e);
        }
        let _ = store.delete_pending(*pending_id);
    }
    Ok(())
}

/// Apply the terminal effect of a finalize run to the DB and the filesystem,
/// then emit the matching event. The caller is responsible for clearing
/// `current_job` from `AppState` BEFORE calling `finish_job` so that any
/// frontend handler reacting to the emitted terminal event can immediately
/// initiate a new job without seeing a stale `current_job` reservation.
pub fn finish_job(
    job: TranscriptionJob,
    outcome: FinalizeOutcome,
    store: Arc<Mutex<Store>>,
    app_handle: AppHandle,
) {
    let id = job.id;
    match outcome {
        FinalizeOutcome::Complete(completion) => {
            if let Ok(s) = store.lock() {
                if let Err(e) = save_completion(&s, &job, &completion) {
                    eprintln!("[finish_job id={}] failed to save transcription: {}", id, e);
                    let _ = app_handle.emit("transcription://error", ErrorPayload { id, error: e });
                    return;
                }

                if let Ok(t) = s.get(id) {
                    let _ = app_handle.emit(
                        "transcription://complete",
                        CompletePayload {
                            id,
                            transcription: t,
                        },
                    );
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
        }
        FinalizeOutcome::Error(err) => {
            // Row stays partial (status='partial') with whatever the
            // debounced segment callback persisted. The user sees it in
            // History via the partial badge — same shape as crash recovery.
            let _ = app_handle.emit("transcription://error", ErrorPayload { id, error: err });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        };
        let job = TranscriptionJob::new(10, kind);
        match &job.kind {
            JobKind::PendingFile {
                wav_path,
                pending_id,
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
        }
    }

    #[test]
    fn push_segment_normalizes_text() {
        let mut segments = Vec::new();

        push_segment(&mut segments, seg("  olá , mundo"));

        assert_eq!(
            segments,
            vec![seg(&crate::postprocess::normalize("olá , mundo"))]
        );
    }

    #[test]
    fn push_segment_drops_text_that_normalizes_to_empty() {
        let mut segments = Vec::new();

        push_segment(&mut segments, seg("   "));

        assert!(segments.is_empty());
    }

    #[test]
    fn pending_file_jobs_store_their_segments() {
        let kind = JobKind::PendingFile {
            wav_path: PathBuf::from("/tmp/foo.wav"),
            pending_id: 1,
        };
        let segments = [seg("Olá")];

        assert_eq!(segments_to_store(&kind, &segments), &segments);
    }

    #[test]
    fn dictation_jobs_store_no_segments() {
        let segments = [seg("Olá")];

        assert!(segments_to_store(&JobKind::Dictation, &segments).is_empty());
    }

    fn pending_file_job(store: &Store, id: i64) -> (TranscriptionJob, tempfile::TempPath, i64) {
        let wav = tempfile::NamedTempFile::new().unwrap().into_temp_path();
        let pending_id = store.save_pending(wav.to_str().unwrap(), 1.0).unwrap();
        let job = TranscriptionJob::new(
            id,
            JobKind::PendingFile {
                wav_path: wav.to_path_buf(),
                pending_id,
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
}
