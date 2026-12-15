//! Turns global dictation on, from the toggle or at startup, and connects
//! it to the shared Whisper model.

use tauri::Manager;

use super::controller::{self, GlobalDictationStatus, Trigger};
use super::error::DictationError;
use super::service::{DictatedText, ModelHooks, ModelWait};
use crate::transcribe::cpu::check_cpu_support;
use crate::{postprocess, AppState};

pub async fn enable(
    app: tauri::AppHandle,
    language: String,
    trigger: Trigger,
) -> Result<GlobalDictationStatus, DictationError> {
    if let Err(e) = check_cpu_support() {
        log::warn!("global dictation not enabled: {e}");
        return Err(DictationError::Cpu);
    }
    let model = ModelHooks {
        warm: {
            let cache = app.state::<AppState>().model.clone();
            Box::new(move || {
                let cache = cache.clone();
                tauri::async_runtime::spawn_blocking(move || cache.warm());
            })
        },
        transcribe: {
            let app = app.clone();
            let language = language.clone();
            Box::new(move |samples: &[f32], on_wait: &dyn Fn(ModelWait)| {
                transcribe(&app, samples, &language, on_wait)
            })
        },
    };
    controller::enable(&app, &language, model, trigger).await
}

/// Retries because at login the portal or the session bus may not be up yet.
/// A failure never rewrites the preference; the status reports the last error.
pub async fn restore(app: tauri::AppHandle) {
    let store = app.state::<AppState>().store.clone();
    let mut last_error = None;
    for delay_ms in controller::RESTORE_DELAYS_MS {
        tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
        if !controller::restore_wanted(&app) {
            return;
        }
        let language = controller::read_setting(&store, controller::LANGUAGE_KEY)
            .ok()
            .flatten()
            .unwrap_or_else(|| "pt".to_string());
        match enable(app.clone(), language.clone(), Trigger::Startup).await {
            Ok(status) if status.enabled => {
                if let Some(warning) = status.error {
                    controller::notify(&app, &warning);
                }
                return;
            }
            Ok(status) => last_error = status.error,
            Err(e) => {
                log::warn!("global dictation restore: {e}");
                last_error = Some(e.message(&language));
            }
        }
        log::warn!("global dictation restore attempt failed");
    }
    if let Some(reason) = last_error {
        controller::notify(&app, &reason);
    }
}

fn transcribe(
    app: &tauri::AppHandle,
    samples: &[f32],
    language: &str,
    on_wait: &dyn Fn(ModelWait),
) -> Result<DictatedText, DictationError> {
    use std::panic::AssertUnwindSafe;

    let state = app.state::<AppState>();
    let taken = state
        .model
        .take_for_global(|| on_wait(ModelWait::Started))?;
    if taken.waited {
        on_wait(ModelWait::Ended);
    }
    let prompt = crate::glossary_prompt(&state.store);
    let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
        taken
            .loan
            .transcribe_dictation_clip(samples, language, prompt.as_deref())
    }));
    drop(taken.loan);
    let text = match result {
        Ok(text) => postprocess::normalize(&text.map_err(DictationError::Transcription)?),
        Err(_panic) => {
            return Err(DictationError::Transcription(
                "transcription panicked".to_string(),
            ))
        }
    };
    Ok(DictatedText {
        text,
        waited: taken.waited,
    })
}
