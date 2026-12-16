mod audio;
mod auto_title;
mod db;
mod dictation;
mod dictation_audio;
mod global_dictation;
mod live_preview;
mod llm;
mod logging;
mod model;
mod postprocess;
#[cfg(test)]
mod test_db;
#[cfg(test)]
mod test_log;
mod timing;
mod transcribe;
mod vad;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::{Emitter, Manager, State};

use global_dictation::controller::{self, GlobalDictationState, GlobalDictationStatus, Trigger};
use global_dictation::launch;

use audio::capture::{finalize_recording, AudioCapture};
use db::store::{ChatMessage, PendingRecording, PromptTemplate, SearchHit, Store, Transcription};
use dictation::DictationSession;
use dictation_audio::UnclaimedAudio;
use live_preview::pipeline::{PassResult, PipelineConfig, PreviewEvent};
use live_preview::system_tail::SystemTail;
use live_preview::LivePreview;
use llm::chat::{render_chat_prompt, ChatPrompt};
use llm::choice::{self, AiStatus, Resolution};
use llm::prompt::{render, DEFAULT_SUMMARY_PROMPT};
use transcribe::cpu::check_cpu_support;
use transcribe::job::TranscriptionJob;
use transcribe::model_cache::ModelCache;
use transcribe::segment::Segment;

/// Wrapper to allow AudioCapture (which contains cpal::Stream, a !Send type)
/// to be stored in Tauri managed state. Access is serialized through a Mutex.
/// The live preview sits next to the capture it reads from.
struct SendableCapture {
    capture: Option<AudioCapture>,
    preview: Option<LivePreview>,
}

// SAFETY: AudioCapture is only accessed through a Mutex, serializing all access.
// cpal::Stream is !Send only as a precaution on some platforms; our usage is safe
// because we never move it across threads without synchronization.
unsafe impl Send for SendableCapture {}
unsafe impl Sync for SendableCapture {}

pub struct AppState {
    capture: Mutex<SendableCapture>,
    dictation: Mutex<Option<DictationSession>>,
    store: std::sync::Arc<Mutex<Store>>,
    model: std::sync::Arc<ModelCache>,
    data_dir: PathBuf,
    current_job: Mutex<Option<TranscriptionJob>>,
    global_dictation: GlobalDictationState,
}

#[tauri::command]
fn start_recording(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.capture.lock().map_err(|e| e.to_string())?;
    if guard.capture.is_some() {
        return Err("Recording already in progress".to_string());
    }

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("System clock error: {}", e))?
        .as_millis();
    let audio_path = state.data_dir.join(format!("recording_{}.wav", timestamp));

    let mut capture = AudioCapture::new(audio_path.clone());
    capture.start()?;
    guard.capture = Some(capture);

    log::info!("start_recording path={}", audio_path.display());
    Ok(())
}

#[tauri::command]
async fn stop_recording(state: State<'_, AppState>) -> Result<PendingRecording, String> {
    stop_preview(&state).await?;
    let (stop_result, late_preview) = {
        let mut guard = state.capture.lock().map_err(|e| e.to_string())?;
        let mut capture = guard.capture.take().ok_or("No active recording to stop")?;
        (capture.stop_streams()?, guard.preview.take())
    };
    // Started between the two locks: rare, and the join is one pass at most.
    if let Some(preview) = late_preview {
        preview.stop_and_join();
    }

    let finalized = tauri::async_runtime::spawn_blocking(move || finalize_recording(stop_result))
        .await
        .map_err(|e| format!("Recording finalization failed: {}", e))??;
    let output_path = finalized.path;

    let duration_secs = transcribe::whisper::wav_duration_secs(&output_path)?;
    let file_path = output_path.to_string_lossy().to_string();

    let store = state.store.lock().map_err(|e| e.to_string())?;
    let id = store.save_pending(&file_path, duration_secs, finalized.activity.as_ref())?;
    log::info!(
        "stop_recording pending_id={} duration={:.1}s",
        id,
        duration_secs
    );
    store.get_pending(id)
}

const SUPPORTED_IMPORT_EXTENSIONS: [&str; 5] = ["mp3", "m4a", "wav", "ogg", "flac"];

#[tauri::command]
async fn import_audio_file(
    state: State<'_, AppState>,
    path: String,
) -> Result<PendingRecording, String> {
    log::info!("import_audio_file: path={}", path);
    let source = PathBuf::from(&path);

    if !source.exists() {
        log::error!("import_audio_file: file not found: {}", path);
        return Err("File not found".to_string());
    }

    let ext = source
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if !SUPPORTED_IMPORT_EXTENSIONS.contains(&ext.as_str()) {
        log::error!("import_audio_file: unsupported extension '.{}'", ext);
        return Err(format!("Unsupported file type: .{}", ext));
    }

    let dest_dir = state.data_dir.clone();
    let imported = tauri::async_runtime::spawn_blocking(move || {
        audio::import::import_audio(&source, &dest_dir)
    })
    .await
    .map_err(|e| format!("Import task failed: {}", e))?
    .inspect_err(|e| log::error!("import_audio_file: decode failed: {}", e))?;

    let file_path = imported.wav_path.to_string_lossy().to_string();
    let store = state.store.lock().map_err(|e| e.to_string())?;
    let id = store.save_pending(&file_path, imported.duration_secs, None)?;
    log::info!(
        "import_audio_file: saved pending id={} duration={:.1}s file={}",
        id,
        imported.duration_secs,
        file_path
    );
    store.get_pending(id)
}

/// Reads glossary terms and builds Whisper's initial prompt. Any failure
/// (poisoned lock, DB error) degrades to no prompt — a transcription
/// without vocabulary hints is strictly better than a failed job.
fn glossary_prompt(store: &std::sync::Arc<Mutex<Store>>) -> Option<String> {
    let guard = match store.lock() {
        Ok(g) => g,
        Err(e) => {
            log::warn!("glossary: store lock failed: {}", e);
            return None;
        }
    };
    match guard.list_glossary_terms() {
        Ok(terms) => transcribe::glossary::build_initial_prompt(&terms),
        Err(e) => {
            log::warn!("glossary: read failed: {}", e);
            None
        }
    }
}

fn clear_current_job_and_emit_error(app: &tauri::AppHandle, job_id: i64, error: String) {
    if let Some(s) = app.try_state::<AppState>() {
        let _ = s.current_job.lock().map(|mut g| *g = None);
    }
    let _ = app.emit(
        "transcription://error",
        crate::transcribe::job::ErrorPayload { id: job_id, error },
    );
}

#[tauri::command]
async fn transcribe_pending_recording(
    state: State<'_, AppState>,
    app_handle: tauri::AppHandle,
    pending_id: i64,
    title: String,
    language: String,
) -> Result<i64, String> {
    use crate::transcribe::job::{
        finish_job, run_finalize_pending_file, ErrorPayload, JobKind, TranscriptionJob,
    };
    use std::panic::AssertUnwindSafe;

    {
        let job_guard = state.current_job.lock().map_err(|e| e.to_string())?;
        if job_guard.is_some() {
            return Err("Another transcription is in progress".to_string());
        }
    }

    let (pending, activity) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        (
            store.get_pending(pending_id)?,
            store.pending_speaker_activity(pending_id)?,
        )
    };

    let wav_path = std::path::PathBuf::from(&pending.file_path);
    if !wav_path.exists() {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let _ = store.delete_pending(pending_id);
        return Err("Recording file not found. It may have been deleted.".to_string());
    }

    log::info!(
        "transcribe_pending_recording pending_id={} duration={:.1}s",
        pending_id,
        pending.duration_secs
    );

    check_cpu_support()?;
    let data_dir = state.data_dir.clone();
    let app_for_model = app_handle.clone();
    tauri::async_runtime::spawn_blocking(move || model::ensure_model(&data_dir, &app_for_model))
        .await
        .map_err(|e| format!("Model check failed: {}", e))??;

    let mut job_guard = state.current_job.lock().map_err(|e| e.to_string())?;
    if job_guard.is_some() {
        return Err("Another transcription is in progress".to_string());
    }

    let id = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        store.insert_attempt(&title, &language, pending_id)?
    };

    let job = TranscriptionJob::new(
        id,
        JobKind::PendingFile {
            wav_path: wav_path.clone(),
            pending_id,
            activity,
        },
    );

    *job_guard = Some(job.clone());
    drop(job_guard);

    let store_for_worker = state.store.clone();
    let app = app_handle.clone();
    let model = state.model.clone();
    let language_owned = language.clone();
    let job_id = id;
    let wav_for_worker = wav_path.clone();
    let initial_prompt = glossary_prompt(&state.store);

    std::thread::spawn(move || {
        let transcriber = match model.take_for_app() {
            Ok(loan) => loan,
            Err(e) => {
                if let Some(s) = app.try_state::<AppState>() {
                    let _ = s.current_job.lock().map(|mut g| *g = None);
                }
                let _ = app.emit(
                    "transcription://error",
                    ErrorPayload {
                        id: job_id,
                        error: e.to_string(),
                    },
                );
                return;
            }
        };

        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let outcome = run_finalize_pending_file(
                &job,
                &transcriber,
                &wav_for_worker,
                language_owned,
                initial_prompt,
                store_for_worker.clone(),
                app.clone(),
            );
            (job, outcome)
        }));

        let (job, outcome) = match result {
            Ok(t) => t,
            Err(_panic) => {
                drop(transcriber);
                if let Some(s) = app.try_state::<AppState>() {
                    let _ = s.current_job.lock().map(|mut g| *g = None);
                }
                let _ = app.emit(
                    "transcription://error",
                    ErrorPayload {
                        id: job_id,
                        error: "Transcription worker panicked".to_string(),
                    },
                );
                return;
            }
        };

        // Back before the slower work below, which does not need it.
        drop(transcriber);
        if let Some(s) = app.try_state::<AppState>() {
            let _ = s.current_job.lock().map(|mut g| *g = None);
        }

        if finish_job(job, outcome, store_for_worker, app.clone()) {
            auto_title::spawn_auto_title(app, job_id);
        }
    });

    Ok(id)
}

#[tauri::command]
fn list_transcriptions(state: State<'_, AppState>) -> Result<Vec<Transcription>, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.list()
}

#[tauri::command]
fn search_transcriptions(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<SearchHit>, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.search(&query)
}

#[tauri::command]
fn get_transcription(state: State<'_, AppState>, id: i64) -> Result<Transcription, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.get(id)
}

#[tauri::command]
fn list_segments(state: State<'_, AppState>, id: i64) -> Result<Vec<Segment>, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.list_segments(id)
}

#[tauri::command]
fn write_export_file(path: String, contents: String, overwrite: bool) -> Result<(), String> {
    write_export(Path::new(&path), &contents, overwrite)
}

/// `overwrite` is false when the frontend appended the extension itself: the
/// save dialog never asked the user about that file name, so it must not
/// replace an existing file.
fn write_export(path: &Path, contents: &str, overwrite: bool) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if overwrite {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    options
        .open(path)
        .and_then(|mut file| std::io::Write::write_all(&mut file, contents.as_bytes()))
        .map_err(|e| format!("Could not write {}: {}", path.display(), e))
}

#[tauri::command]
fn delete_transcription(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    dictation_audio::delete_transcription(&store, id)
}

#[tauri::command]
async fn ai_status(state: State<'_, AppState>) -> Result<AiStatus, String> {
    let choice = load_ai_choice(&state)?;
    tauri::async_runtime::spawn_blocking(move || choice::status(&choice, &choice::detect()))
        .await
        .map_err(|e| format!("AI status task failed: {}", e))
}

#[tauri::command]
fn set_ai_backend(
    state: State<'_, AppState>,
    backend: String,
    ollama_model: Option<String>,
) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    choice::save(&store, &backend, ollama_model.as_deref())
}

fn load_ai_choice(state: &State<'_, AppState>) -> Result<choice::Choice, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    choice::load(&store)
}

/// Picks the backend the same way `ai_status` reports it.
fn resolve_backend(choice: &choice::Choice) -> Result<llm::LlmBackend, String> {
    match choice::resolve(choice, &choice::detect()) {
        Resolution::Ready(backend) => Ok(backend),
        Resolution::NeedsChoice => Err("needs_choice".to_string()),
        Resolution::Unavailable(reason) => Err(reason.code().to_string()),
    }
}

fn complete_with_choice(choice: &choice::Choice, prompt: &str) -> Result<String, String> {
    let backend = resolve_backend(choice)?;
    timed(&backend, prompt.chars().count(), || {
        backend.complete(prompt)
    })
}

fn converse_with_choice(choice: &choice::Choice, prompt: &ChatPrompt) -> Result<String, String> {
    let backend = resolve_backend(choice)?;
    timed(&backend, prompt.text.chars().count(), || {
        backend.converse(prompt)
    })
}

/// Logs sizes and time only: the prompt and the answer are the user's text.
fn timed(
    backend: &llm::LlmBackend,
    prompt_chars: usize,
    call: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    let started = std::time::Instant::now();
    let result = call();
    let took_ms = started.elapsed().as_millis();
    match &result {
        Ok(answer) => log::info!(
            "llm {} prompt={} chars answer={} chars took={}ms",
            backend.label(),
            prompt_chars,
            answer.chars().count(),
            took_ms
        ),
        Err(e) => log::warn!(
            "llm {} prompt={} chars failed after {}ms: {}",
            backend.label(),
            prompt_chars,
            took_ms,
            e
        ),
    }
    result
}

/// The prompt a summary sends: the template's, or today's default when the
/// user has no templates.
fn summary_prompt(template: Option<&PromptTemplate>, text: &str) -> String {
    let template = template.map_or(DEFAULT_SUMMARY_PROMPT, |t| t.prompt.as_str());
    render(template, text)
}

/// A blank answer would replace a good summary with nothing, so it is an error.
fn checked_summary(summary: String) -> Result<String, String> {
    if summary.trim().is_empty() {
        return Err("empty_summary".to_string());
    }
    Ok(summary)
}

#[tauri::command]
async fn summarize_transcription(
    state: State<'_, AppState>,
    id: i64,
    template_id: Option<i64>,
) -> Result<String, String> {
    let (text, template) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        (store.prompt_text(id)?, store.summary_template(template_id)?)
    };
    let choice = load_ai_choice(&state)?;
    let prompt = summary_prompt(template.as_ref(), &text);

    let summary =
        tauri::async_runtime::spawn_blocking(move || complete_with_choice(&choice, &prompt))
            .await
            .map_err(|e| format!("Summary task failed: {}", e))??;
    let summary = checked_summary(summary)?;

    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.save_summary(id, &summary)?;
    // The summary is already saved, so failing to remember the template must
    // not turn this into an error the view would show instead of the summary.
    if let Some(template) = template {
        if let Err(e) = store.remember_summary_template(template.id) {
            log::warn!("summarize_transcription: remember template: {}", e);
        }
    }

    Ok(summary)
}

fn checked_question(question: &str) -> Result<&str, String> {
    let question = question.trim();
    if question.is_empty() {
        return Err("empty_question".to_string());
    }
    Ok(question)
}

/// With no text there is nothing for the model to answer from.
fn checked_transcript(text: &str) -> Result<(), String> {
    if text.trim().is_empty() {
        return Err("empty_transcript".to_string());
    }
    Ok(())
}

/// A blank answer is not worth keeping, and keeping it would pair the
/// question with nothing.
fn checked_answer(answer: String) -> Result<String, String> {
    if answer.trim().is_empty() {
        return Err("empty_answer".to_string());
    }
    Ok(answer)
}

#[tauri::command]
fn list_chat_messages(
    state: State<'_, AppState>,
    transcription_id: i64,
) -> Result<Vec<ChatMessage>, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.list_chat(transcription_id)
}

/// Answers `question` from the transcript and the earlier exchanges, and
/// stores the question with its answer. On any error nothing is stored.
#[tauri::command]
async fn ask_about_transcription(
    state: State<'_, AppState>,
    transcription_id: i64,
    question: String,
) -> Result<Vec<ChatMessage>, String> {
    let question = checked_question(&question)?.to_string();
    let (text, history) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        (
            store.prompt_text(transcription_id)?,
            store.list_chat(transcription_id)?,
        )
    };
    checked_transcript(&text)?;
    let prompt = render_chat_prompt(&text, &history, &question);
    let choice = load_ai_choice(&state)?;

    let answer =
        tauri::async_runtime::spawn_blocking(move || converse_with_choice(&choice, &prompt))
            .await
            .map_err(|e| format!("Chat task failed: {}", e))??;
    let answer = checked_answer(answer)?;

    let store = state.store.lock().map_err(|e| e.to_string())?;
    let (asked, answered) = store.save_chat_exchange(transcription_id, &question, &answer)?;
    Ok(vec![asked, answered])
}

#[tauri::command]
fn clear_chat(state: State<'_, AppState>, transcription_id: i64) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.clear_chat(transcription_id)
}

/// A rename to nothing would leave the history with a blank row.
fn checked_title(title: &str) -> Result<String, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("title_empty".to_string());
    }
    Ok(title.to_string())
}

#[tauri::command]
fn rename_transcription(
    state: State<'_, AppState>,
    id: i64,
    title: String,
) -> Result<String, String> {
    let title = checked_title(&title)?;
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.rename(id, &title)?;
    Ok(title)
}

#[tauri::command]
fn get_auto_titles(state: State<'_, AppState>) -> Result<bool, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.auto_titles_enabled()
}

#[tauri::command]
fn set_auto_titles(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.set_auto_titles(enabled)
}

#[tauri::command]
fn get_live_preview(state: State<'_, AppState>) -> Result<bool, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.live_preview_enabled()
}

#[tauri::command]
fn set_live_preview(state: State<'_, AppState>, enabled: bool) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.set_live_preview(enabled)
}

#[tauri::command]
fn start_live_preview(
    state: State<'_, AppState>,
    app_handle: tauri::AppHandle,
    language: String,
) -> Result<(), String> {
    let mut guard = state.capture.lock().map_err(|e| e.to_string())?;
    let capture = guard.capture.as_ref().ok_or("No active recording")?;
    if guard.preview.is_some() {
        return Ok(());
    }
    if !model::model_exists(&state.data_dir) {
        return Err("Whisper model not downloaded".to_string());
    }
    let (sample_rate, channels) = capture.format();
    let system = capture
        .system_audio_path()
        .map(|path| SystemTail::new(path, channels));
    log::info!(
        "live preview started sources={}",
        if system.is_some() {
            "mic+system"
        } else {
            "mic-only"
        }
    );
    let config = PipelineConfig {
        tap: capture.preview_tap(),
        system,
        sample_rate,
        channels,
    };
    let prompt = glossary_prompt(&state.store);
    let pass_app = app_handle.clone();
    let run_pass = Box::new(move |samples: &[f32]| {
        preview_pass(&pass_app, samples, &language, prompt.as_deref())
    });
    let emit = Box::new(move |event: PreviewEvent| emit_preview_event(&app_handle, event));
    guard.preview = Some(LivePreview::start(config, run_pass, emit));
    Ok(())
}

#[tauri::command]
async fn stop_live_preview(state: State<'_, AppState>) -> Result<(), String> {
    stop_preview(&state).await
}

/// Takes the preview out under the lock and joins it outside, so a pass in
/// progress never blocks the capture lock.
async fn stop_preview(state: &AppState) -> Result<(), String> {
    let preview = {
        let mut guard = state.capture.lock().map_err(|e| e.to_string())?;
        guard.preview.take()
    };
    if let Some(preview) = preview {
        tauri::async_runtime::spawn_blocking(move || preview.stop_and_join())
            .await
            .map_err(|e| format!("Stopping the live preview failed: {}", e))?;
        log::info!("live preview stopped");
    }
    Ok(())
}

fn emit_preview_event(app: &tauri::AppHandle, event: PreviewEvent) {
    let _ = match event {
        PreviewEvent::Segment(text) => app.emit("preview://segment", text),
        PreviewEvent::Status(status) => {
            app.emit("preview://status", serde_json::json!({ "state": status }))
        }
    };
}

/// One preview pass. Takes the shared transcriber only for this pass and
/// skips instead of waiting or loading a second model.
fn preview_pass(
    app: &tauri::AppHandle,
    samples: &[f32],
    language: &str,
    prompt: Option<&str>,
) -> PassResult {
    use std::panic::AssertUnwindSafe;

    let state = app.state::<AppState>();
    let transcriber = match state.model.take_for_preview() {
        Ok(Some(loan)) => loan,
        Ok(None) => return PassResult::Busy,
        Err(e) => return PassResult::Failed(e.to_string()),
    };
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        transcriber.transcribe_samples(samples, language, prompt)
    }));
    match result {
        Ok(Ok(text)) => PassResult::Text(text),
        Ok(Err(e)) => PassResult::Failed(e),
        Err(_panic) => PassResult::Failed("Transcription worker panicked".to_string()),
    }
}

#[derive(serde::Serialize)]
struct PromptTemplateList {
    templates: Vec<PromptTemplate>,
    selected_id: Option<i64>,
}

#[tauri::command]
fn list_prompt_templates(state: State<'_, AppState>) -> Result<PromptTemplateList, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    Ok(PromptTemplateList {
        templates: store.list_prompt_templates()?,
        selected_id: store.summary_template(None)?.map(|t| t.id),
    })
}

#[tauri::command]
fn create_prompt_template(
    state: State<'_, AppState>,
    name: String,
    prompt: String,
) -> Result<i64, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.create_prompt_template(&name, &prompt)
}

#[tauri::command]
fn update_prompt_template(
    state: State<'_, AppState>,
    id: i64,
    name: String,
    prompt: String,
) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.update_prompt_template(id, &name, &prompt)
}

#[tauri::command]
fn delete_prompt_template(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.delete_prompt_template(id)
}

#[tauri::command]
fn list_pending_recordings(state: State<'_, AppState>) -> Result<Vec<PendingRecording>, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.list_pending()
}

#[tauri::command]
fn delete_pending_recording(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    // Held to the end, so no transcription of it can start meanwhile.
    let job = state.current_job.lock().map_err(|e| e.to_string())?;
    if job.as_ref().is_some_and(|job| job.is_transcribing(id)) {
        return Err("This recording is being transcribed".to_string());
    }

    let file_path = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let pending = store.get_pending(id)?;
        pending.file_path
    };

    // Delete file first, then DB row — avoids orphaned files if DB delete succeeds but file delete fails
    if let Err(e) = std::fs::remove_file(&file_path) {
        log::warn!("failed to delete recording file: {}", e);
    }

    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.delete_pending(id)?;

    Ok(())
}

#[tauri::command]
fn list_glossary_terms(state: State<'_, AppState>) -> Result<Vec<String>, String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.list_glossary_terms()
}

#[tauri::command]
fn add_glossary_term(state: State<'_, AppState>, term: String) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.add_glossary_term(&term)
}

#[tauri::command]
fn remove_glossary_term(state: State<'_, AppState>, term: String) -> Result<(), String> {
    let store = state.store.lock().map_err(|e| e.to_string())?;
    store.remove_glossary_term(&term)
}

#[tauri::command]
async fn start_dictation(
    state: State<'_, AppState>,
    app_handle: tauri::AppHandle,
    language: String,
) -> Result<i64, String> {
    {
        let guard = state.dictation.lock().map_err(|e| e.to_string())?;
        if guard.as_ref().is_some_and(|d| d.is_running()) {
            return Err("Dictation already in progress".to_string());
        }
    }

    check_cpu_support()?;
    let data_dir = state.data_dir.clone();
    let app_for_model = app_handle.clone();
    tauri::async_runtime::spawn_blocking(move || model::ensure_model(&data_dir, &app_for_model))
        .await
        .map_err(|e| format!("Model check failed: {}", e))??;

    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("System clock error: {}", e))?
        .as_millis();
    let audio_path = dictation_audio::path_for(&state.data_dir, timestamp);
    // Before the session, so on an early return the session closes the file
    // first and the file is then deleted.
    let unclaimed_audio = UnclaimedAudio::new(audio_path.clone());
    let mut session = DictationSession::new();
    session.start(audio_path)?;

    let buffer = session.buffer();
    let running = session.running_flag();
    let source_rate = session.source_rate();
    let channels = session.channels();
    let committed_out = session.committed();
    let last_full_text_out = session.last_full_text();

    log::info!(
        "start_dictation source_rate={}Hz channels={} language={}",
        source_rate,
        channels,
        language
    );
    let final_audio_out = session.final_audio();

    let model = state.model.clone();
    let transcriber = tauri::async_runtime::spawn_blocking(move || model.take_for_app())
        .await
        .map_err(|e| format!("Model load task failed: {}", e))??;

    let state_for_loop = session.state();
    let last_transcribed_atom_for_loop = session.last_transcribed_raw_len();
    let nothing_lost_for_loop = session.nothing_lost();
    let pending_paragraph_atom_for_loop = session.pending_paragraph_break_flag();
    let store_for_loop = state.store.clone();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| format!("System clock error: {}", e))?
        .as_secs();
    let title = format!("Dictation {}", now);
    let partial_id = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let id = store.insert_partial(&title, &language)?;
        unclaimed_audio.claim(&store, id)?;
        id
    };
    let app_for_loop = app_handle.clone();
    let language_owned = language.clone();
    let initial_prompt = glossary_prompt(&state.store);
    let worker = std::thread::spawn(move || {
        dictation::run_transcription_loop(
            buffer,
            running,
            committed_out,
            last_full_text_out,
            final_audio_out,
            state_for_loop,
            last_transcribed_atom_for_loop,
            nothing_lost_for_loop,
            pending_paragraph_atom_for_loop,
            &transcriber,
            &language_owned,
            initial_prompt,
            source_rate,
            channels,
            partial_id,
            store_for_loop,
            app_for_loop,
        );
    });

    let level_running = session.running_flag();
    let level_peak = session.last_peak_bits();
    let level_state = session.state();
    let level_app = app_handle.clone();
    let level_worker = std::thread::spawn(move || {
        dictation::run_level_emitter(level_running, level_peak, level_state, level_app);
    });

    session.set_worker(worker);
    session.set_level_worker(level_worker);

    *state.dictation.lock().map_err(|e| e.to_string())? = Some(session);

    Ok(partial_id)
}

#[tauri::command]
async fn stop_dictation(
    state: State<'_, AppState>,
    app_handle: tauri::AppHandle,
    partial_id: i64,
    title: String,
    language: String,
    duration_secs: f64,
) -> Result<i64, String> {
    use crate::transcribe::job::{finish_job, run_finalize_dictation, JobKind, TranscriptionJob};
    use std::panic::AssertUnwindSafe;

    let mut dictation_guard = state.dictation.lock().map_err(|e| e.to_string())?;
    let session = dictation_guard.as_mut().ok_or("No dictation in progress")?;

    let mut job_guard = state.current_job.lock().map_err(|e| e.to_string())?;
    if job_guard.is_some() {
        return Err("Another transcription is in progress".to_string());
    }

    // Capture device rate + channels BEFORE join+drop so we can
    // convert the raw audio to mono 16kHz (whisper's required format)
    // after the session is taken.
    let source_rate = session.source_rate();
    let channels = session.channels();

    session.stop_and_join();

    // Read only after the join: the pass running when the user stopped may
    // still move these, and an older length would not match the final audio.
    let last_transcribed_raw_len = session
        .last_transcribed_raw_len()
        .load(std::sync::atomic::Ordering::Acquire);
    let pending_paragraph_break = session
        .pending_paragraph_break_flag()
        .load(std::sync::atomic::Ordering::Acquire);
    let nothing_lost = session
        .nothing_lost()
        .load(std::sync::atomic::Ordering::Acquire);

    // After join: raw audio (device rate, multi-channel) is in final_audio.
    // The un-transcribed tail is the slice after `last_transcribed_raw_len`.
    let raw_samples = session.take_final_audio();
    let total_raw = raw_samples.len();
    let raw_samples_per_second = (source_rate as usize) * (channels as usize);

    // Align the tail boundary to a frame to keep channel interleaving correct.
    let tail_start = if channels > 0 {
        let aligned = (last_transcribed_raw_len / channels as usize) * channels as usize;
        aligned.min(total_raw)
    } else {
        last_transcribed_raw_len.min(total_raw)
    };

    let tail_raw_len = total_raw - tail_start;
    let tail_seconds = if raw_samples_per_second > 0 {
        tail_raw_len as f64 / raw_samples_per_second as f64
    } else {
        0.0
    };

    log::debug!(
        "stop_dictation raw={} last_transcribed={} tail={} (~{:.1}s) pending_para={}",
        total_raw,
        last_transcribed_raw_len,
        tail_raw_len,
        tail_seconds,
        pending_paragraph_break
    );

    // last_full_text: best-effort transcription up to the last successful
    // pass (or up to the last rollover — the loop keeps this current).
    let last_full = session
        .last_full_text()
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();

    *dictation_guard = None;
    drop(dictation_guard);

    let id = partial_id;
    {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        store.update_title(id, &title)?;
        if !last_full.trim().is_empty() {
            store.update_text(id, last_full.trim(), duration_secs)?;
        }
    }

    // Fast path: tail is short (well under MIN_FINALIZE_SAMPLES) — last_full
    // already captures everything that mattered. Skip the finalize whisper pass.
    // This avoids a duplicate whisper run when the live loop kept up.
    if tail_seconds < 1.0 {
        log::info!(
            "dictation id={} tail={:.1}s: skipped whisper (fast path, {} chars)",
            id,
            tail_seconds,
            last_full.trim().len()
        );
        let final_text = crate::postprocess::normalize(last_full.trim());
        let transcription = {
            let store = state.store.lock().map_err(|e| e.to_string())?;
            store.update_text(id, &final_text, duration_secs)?;
            store.mark_complete(id)?;
            if nothing_lost {
                dictation_audio::discard(&store, id);
            } else {
                log::warn!(
                    "dictation id={}: part of it was not transcribed; audio kept",
                    id
                );
            }
            store.get(id)?
        };

        drop(job_guard);

        #[derive(Clone, serde::Serialize)]
        struct CompletePayload {
            id: i64,
            transcription: db::store::Transcription,
        }
        let _ = app_handle.emit(
            "transcription://complete",
            CompletePayload { id, transcription },
        );
        auto_title::spawn_auto_title(app_handle.clone(), id);
        return Ok(id);
    }

    // Slow path: we have un-transcribed tail audio. Run whisper ONLY on the
    // tail, then prepend `last_full` (which already covers everything before
    // the tail). The trailing separator decides whether tail starts a new
    // paragraph (paragraph rollover happened) or continues the current one.
    let tail_raw: Vec<f32> = raw_samples[tail_start..].to_vec();
    let tail_samples = dictation::convert_to_mono_16k(&tail_raw, channels, source_rate);
    log::debug!(
        "stop_dictation slow path: tail mono16k={} samples (~{:.1}s)",
        tail_samples.len(),
        tail_samples.len() as f64 / 16000.0
    );

    let last_full_trimmed = last_full.trim_end().to_string();
    let committed_prefix = if last_full_trimmed.is_empty() {
        String::new()
    } else if pending_paragraph_break {
        format!("{}\n\n", last_full_trimmed)
    } else {
        format!("{} ", last_full_trimmed)
    };

    let mut job = TranscriptionJob::new(id, JobKind::Dictation { nothing_lost });
    job.committed_text = committed_prefix;
    let job_id = job.id;
    let samples = tail_samples;

    *job_guard = Some(job.clone());
    drop(job_guard);

    let store_for_worker = state.store.clone();
    let app = app_handle.clone();
    let model = state.model.clone();
    let initial_prompt = glossary_prompt(&state.store);

    std::thread::spawn(move || {
        let transcriber = match model.take_for_app() {
            Ok(loan) => loan,
            Err(e) => {
                clear_current_job_and_emit_error(&app, job_id, e.to_string());
                return;
            }
        };

        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let outcome = run_finalize_dictation(
                &job,
                &transcriber,
                samples,
                duration_secs,
                language,
                initial_prompt,
                store_for_worker.clone(),
                app.clone(),
            );
            (job, outcome)
        }));

        let (job, outcome) = match result {
            Ok(t) => t,
            Err(_panic) => {
                clear_current_job_and_emit_error(
                    &app,
                    job_id,
                    "Transcription worker panicked".to_string(),
                );
                return;
            }
        };

        // Back before the slower work below, which does not need it.
        drop(transcriber);
        if let Some(s) = app.try_state::<AppState>() {
            let _ = s.current_job.lock().map(|mut g| *g = None);
        }

        if finish_job(job, outcome, store_for_worker, app.clone()) {
            auto_title::spawn_auto_title(app, job_id);
        }
    });

    Ok(id)
}

#[tauri::command]
fn cancel_job(state: State<'_, AppState>) -> Result<(), String> {
    let guard = state.current_job.lock().map_err(|e| e.to_string())?;
    if let Some(job) = guard.as_ref() {
        job.cancel();
    }
    Ok(())
}

#[tauri::command]
fn check_model_exists(state: State<'_, AppState>) -> bool {
    model::model_exists(&state.data_dir)
}

/// Lets the UI warn before the model download on a CPU whisper cannot run on.
#[tauri::command]
fn check_cpu() -> Result<(), String> {
    check_cpu_support()
}

#[tauri::command]
async fn download_whisper_model(
    state: State<'_, AppState>,
    app_handle: tauri::AppHandle,
) -> Result<(), String> {
    check_cpu_support()?;
    let data_dir = state.data_dir.clone();
    tauri::async_runtime::spawn_blocking(move || model::download_model(&data_dir, &app_handle))
        .await
        .map_err(|e| format!("Download task failed: {}", e))??;
    Ok(())
}

#[tauri::command]
fn get_global_dictation_status(app_handle: tauri::AppHandle) -> GlobalDictationStatus {
    controller::status(&app_handle)
}

#[tauri::command]
async fn set_global_dictation(
    app_handle: tauri::AppHandle,
    enabled: bool,
    language: String,
) -> Result<GlobalDictationStatus, String> {
    let ui_language = language.clone();
    let status = if enabled {
        launch::enable(app_handle, language, Trigger::User).await
    } else {
        controller::disable(&app_handle, &language).await
    };
    status.map_err(|e| e.message(&ui_language))
}

/// `shortcut` is ignored on Wayland, where the desktop asks for it.
#[tauri::command]
async fn change_global_dictation_shortcut(
    app_handle: tauri::AppHandle,
    shortcut: String,
    language: String,
) -> Result<GlobalDictationStatus, String> {
    controller::change_shortcut(&app_handle, &language, &shortcut)
        .await
        .map_err(|e| e.message(&language))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Capture whisper.cpp / ggml stderr noise. With no `log_backend` /
    // `tracing_backend` feature enabled on whisper-rs, this effectively
    // silences whisper's per-token decode prints — the model load lines
    // and the long `whisper_full_with_state: id = N, decoder = 0...`
    // streams that flooded the dev console.
    whisper_rs::install_logging_hooks();

    tauri::Builder::default()
        .plugin(logging::plugin())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            // Marks where each run starts in a file shared by many runs.
            log::info!("martin {} started", env!("CARGO_PKG_VERSION"));
            let data_dir = app
                .path()
                .app_data_dir()
                .expect("Failed to get app data dir");
            std::fs::create_dir_all(&data_dir).expect("Failed to create data dir");

            let db_path = data_dir.join("martin.db");

            let store = Store::new(&db_path).expect("Failed to initialize database");

            let swept = dictation_audio::sweep_empty_partials(&store)
                .expect("Failed to sweep empty partials on startup");
            if swept > 0 {
                log::info!("startup: swept {} empty partial transcription(s)", swept);
            }

            match dictation_audio::remove_orphans(&store, &data_dir) {
                Ok(0) => {}
                Ok(count) => log::info!(
                    "startup: deleted {} orphaned dictation audio file(s)",
                    count
                ),
                Err(e) => log::warn!("startup: orphaned dictation audio not checked: {}", e),
            }

            let model_cache = std::sync::Arc::new(ModelCache::for_data_dir(data_dir.clone()));
            model_cache.spawn_idle_watcher()?;

            app.manage(AppState {
                capture: Mutex::new(SendableCapture {
                    capture: None,
                    preview: None,
                }),
                dictation: Mutex::new(None),
                store: std::sync::Arc::new(Mutex::new(store)),
                model: model_cache,
                data_dir,
                current_job: Mutex::new(None),
                global_dictation: GlobalDictationState::default(),
            });

            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move { launch::restore(handle).await });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            start_recording,
            stop_recording,
            import_audio_file,
            transcribe_pending_recording,
            cancel_job,
            list_transcriptions,
            search_transcriptions,
            get_transcription,
            delete_transcription,
            ai_status,
            set_ai_backend,
            summarize_transcription,
            list_chat_messages,
            ask_about_transcription,
            clear_chat,
            rename_transcription,
            get_auto_titles,
            set_auto_titles,
            get_live_preview,
            set_live_preview,
            start_live_preview,
            stop_live_preview,
            list_prompt_templates,
            create_prompt_template,
            update_prompt_template,
            delete_prompt_template,
            list_pending_recordings,
            delete_pending_recording,
            list_glossary_terms,
            add_glossary_term,
            remove_glossary_term,
            start_dictation,
            stop_dictation,
            check_model_exists,
            check_cpu,
            download_whisper_model,
            get_global_dictation_status,
            set_global_dictation,
            change_global_dictation_shortcut,
            list_segments,
            write_export_file,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod tests {
    #[test]
    fn blank_question_is_rejected() {
        assert_eq!(checked_question("  \n"), Err("empty_question".to_string()));
    }

    #[test]
    fn question_is_trimmed() {
        assert_eq!(checked_question(" Oi? "), Ok("Oi?"));
    }

    #[test]
    fn blank_transcript_is_rejected() {
        assert_eq!(
            checked_transcript(" \n "),
            Err("empty_transcript".to_string())
        );
    }

    #[test]
    fn non_blank_transcript_passes() {
        assert_eq!(checked_transcript("Alice falou."), Ok(()));
    }

    #[test]
    fn blank_answer_is_rejected() {
        assert_eq!(
            checked_answer("  ".to_string()),
            Err("empty_answer".to_string())
        );
    }

    #[test]
    fn non_blank_answer_passes() {
        assert_eq!(
            checked_answer("Alice.".to_string()),
            Ok("Alice.".to_string())
        );
    }

    #[test]
    fn summary_prompt_uses_the_template() {
        let template = PromptTemplate {
            id: 1,
            name: "Ata".to_string(),
            prompt: "Ata: {transcript}".to_string(),
        };

        assert_eq!(summary_prompt(Some(&template), "texto"), "Ata: texto");
    }

    #[test]
    fn blank_summary_is_rejected() {
        assert_eq!(
            checked_summary(" \n ".to_string()),
            Err("empty_summary".to_string())
        );
    }

    #[test]
    fn non_blank_summary_passes() {
        assert_eq!(
            checked_summary("Resumo".to_string()),
            Ok("Resumo".to_string())
        );
    }

    #[test]
    fn summary_prompt_without_template_is_the_default() {
        assert_eq!(
            summary_prompt(None, "texto"),
            render(DEFAULT_SUMMARY_PROMPT, "texto")
        );
    }

    use super::*;

    #[test]
    fn checked_title_trims() {
        assert_eq!(checked_title("  Planejamento  ").unwrap(), "Planejamento");
    }

    #[test]
    fn checked_title_rejects_blank() {
        assert_eq!(checked_title(" \t ").unwrap_err(), "title_empty");
    }

    #[test]
    fn write_export_writes_the_contents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.md");
        write_export(&path, "# Hi\n", true).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Hi\n");
    }

    #[test]
    fn write_export_without_overwrite_keeps_an_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.md");
        std::fs::write(&path, "old").unwrap();
        assert!(write_export(&path, "new", false).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old");
    }

    #[test]
    fn write_export_without_overwrite_creates_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.md");
        write_export(&path, "new", false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }

    #[test]
    fn write_export_reports_a_missing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing").join("out.md");
        let err = write_export(&path, "x", true).unwrap_err();
        assert!(err.contains("out.md"), "{err}");
    }
}
