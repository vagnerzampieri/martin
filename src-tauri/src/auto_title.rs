//! Titles a finished transcription with the chosen AI backend, when the user
//! turned that on in the AI settings.

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager};

use crate::db::store::Store;
use crate::llm::choice::{self, Choice};
use crate::llm::title::{clean_title, title_prompt};

/// A one-word dictation would only get a made-up title.
pub const MIN_TITLE_TEXT_CHARS: usize = 20;

#[derive(Clone, serde::Serialize)]
struct TitlePayload {
    id: i64,
    title: String,
}

/// Consent covers the backend the user saved, never one `resolve` would
/// pick on its own, so an unsaved choice means no title.
pub fn should_generate(enabled: bool, choice: &Choice, text: &str) -> bool {
    enabled && choice.backend.is_some() && text.trim().chars().count() >= MIN_TITLE_TEXT_CHARS
}

/// Asks `complete` for a title and applies it. `Some(title)` only when the
/// title was replaced. The store stays unlocked while the model works, so the
/// app (and a user rename) is never blocked behind it.
pub fn retitle(
    store: &Mutex<Store>,
    id: i64,
    complete: impl FnOnce(&Choice, &str) -> Result<String, String>,
) -> Result<Option<String>, String> {
    let (old_title, text, choice, enabled) = read_state(store, id)?;
    if !should_generate(enabled, &choice, &text) {
        return Ok(None);
    }
    let answer = match complete(&choice, &title_prompt(&text)) {
        Ok(answer) => answer,
        Err(e) => {
            log::warn!("auto_title id={}: {}", id, e);
            return Ok(None);
        }
    };
    let Some(new_title) = clean_title(&answer) else {
        log::warn!("auto_title id={}: blank answer", id);
        return Ok(None);
    };
    let store = store.lock().map_err(|e| e.to_string())?;
    let replaced = store.replace_title(id, &old_title, &new_title)?;
    Ok(replaced.then_some(new_title))
}

fn read_state(store: &Mutex<Store>, id: i64) -> Result<(String, String, Choice, bool), String> {
    let store = store.lock().map_err(|e| e.to_string())?;
    let transcription = store.get(id)?;
    Ok((
        transcription.title,
        transcription.text,
        choice::load(&store)?,
        store.auto_titles_enabled()? && !store.title_edited(id)?,
    ))
}

/// Titles transcription `id` on its own thread and tells the UI when the
/// title changed. Failures are only logged: the date title stays.
pub fn spawn_auto_title(app: AppHandle, id: i64) {
    std::thread::spawn(move || {
        let store = app.state::<crate::AppState>().store.clone();
        match retitle(&store, id, crate::complete_with_choice) {
            Ok(Some(title)) => {
                let _ = app.emit("transcription://title", TitlePayload { id, title });
            }
            Ok(None) => {}
            Err(e) => log::warn!("auto_title id={}: {}", id, e),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::title::title_prompt;
    use tempfile::NamedTempFile;

    const DATE_TITLE: &str = "Reunião 10/12";
    const TEXT: &str = "Alice disse que o orçamento fecha em março.";

    struct Fixture {
        store: Mutex<Store>,
        id: i64,
        _file: NamedTempFile,
    }

    fn fixture_with(text: &str, enabled: bool, chosen: bool) -> Fixture {
        let file = NamedTempFile::new().unwrap();
        let store = Store::new(file.path()).unwrap();
        let id = store.insert_partial(DATE_TITLE, "pt").unwrap();
        store.update_text(id, text, 12.0).unwrap();
        store.mark_complete(id).unwrap();
        store.set_auto_titles(enabled).unwrap();
        if chosen {
            choice::save(&store, "claude", None).unwrap();
        }
        Fixture {
            store: Mutex::new(store),
            id,
            _file: file,
        }
    }

    fn ready() -> Fixture {
        fixture_with(TEXT, true, true)
    }

    fn title_of(f: &Fixture) -> String {
        f.store.lock().unwrap().get(f.id).unwrap().title
    }

    fn never_called(_: &Choice, _: &str) -> Result<String, String> {
        panic!("the backend must not be called");
    }

    #[test]
    fn should_generate_needs_the_setting_a_saved_backend_and_enough_text() {
        let chosen = Choice {
            backend: Some("ollama".into()),
            ollama_model: Some("m".into()),
        };
        let long = "a".repeat(20);
        assert!(should_generate(true, &chosen, &long));
        assert!(!should_generate(false, &chosen, &long));
        assert!(!should_generate(true, &Choice::default(), &long));
        assert!(!should_generate(
            true,
            &chosen,
            &format!("  {}  ", "a".repeat(19))
        ));
    }

    #[test]
    fn retitle_replaces_the_date_title() {
        let f = ready();
        let new = retitle(&f.store, f.id, |_, _| Ok("\"Orçamento de março.\"".into())).unwrap();
        assert_eq!(new.as_deref(), Some("Orçamento de março"));
        assert_eq!(title_of(&f), "Orçamento de março");
    }

    #[test]
    fn retitle_leaves_a_title_typed_before_the_transcription_finished() {
        let f = ready();
        f.store.lock().unwrap().rename(f.id, "Meu título").unwrap();
        assert_eq!(retitle(&f.store, f.id, never_called).unwrap(), None);
        assert_eq!(title_of(&f), "Meu título");
    }

    #[test]
    fn retitle_does_not_call_the_backend_when_the_setting_is_off() {
        let f = fixture_with(TEXT, false, true);
        assert_eq!(retitle(&f.store, f.id, never_called).unwrap(), None);
        assert_eq!(title_of(&f), DATE_TITLE);
    }

    #[test]
    fn retitle_does_not_call_the_backend_without_a_saved_choice() {
        let f = fixture_with(TEXT, true, false);
        assert_eq!(retitle(&f.store, f.id, never_called).unwrap(), None);
        assert_eq!(title_of(&f), DATE_TITLE);
    }

    #[test]
    fn retitle_does_not_call_the_backend_for_short_text() {
        let f = fixture_with("ok", true, true);
        assert_eq!(retitle(&f.store, f.id, never_called).unwrap(), None);
        assert_eq!(title_of(&f), DATE_TITLE);
    }

    #[test]
    fn retitle_keeps_a_title_renamed_during_the_call() {
        let f = ready();
        let new = retitle(&f.store, f.id, |_, _| {
            f.store
                .lock()
                .unwrap()
                .update_title(f.id, "Meu título")
                .unwrap();
            Ok("Orçamento de março".into())
        })
        .unwrap();
        assert_eq!(new, None);
        assert_eq!(title_of(&f), "Meu título");
    }

    #[test]
    fn retitle_keeps_the_title_when_the_backend_fails() {
        let f = ready();
        let new = retitle(&f.store, f.id, |_, _| Err("ollama_not_running".into())).unwrap();
        assert_eq!(new, None);
        assert_eq!(title_of(&f), DATE_TITLE);
    }

    #[test]
    fn retitle_keeps_the_title_when_the_answer_is_blank() {
        let f = ready();
        let new = retitle(&f.store, f.id, |_, _| Ok("  \n".into())).unwrap();
        assert_eq!(new, None);
        assert_eq!(title_of(&f), DATE_TITLE);
    }

    #[test]
    fn retitle_sends_the_title_prompt() {
        let f = ready();
        retitle(&f.store, f.id, |choice, prompt| {
            assert_eq!(choice.backend.as_deref(), Some("claude"));
            assert_eq!(prompt, title_prompt(TEXT));
            Ok("Orçamento".into())
        })
        .unwrap();
    }
}
