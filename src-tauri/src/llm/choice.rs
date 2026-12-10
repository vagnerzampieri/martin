use serde::Serialize;

use crate::db::store::Store;
use crate::llm::{claude_cli, ollama, LlmBackend};

pub const BACKEND_KEY: &str = "ai_backend";
pub const OLLAMA_MODEL_KEY: &str = "ollama_model";

const CLAUDE: &str = "claude";
const OLLAMA: &str = "ollama";

/// What the user picked in the AI settings, as saved.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub backend: Option<String>,
    pub ollama_model: Option<String>,
}

/// What is installed right now. `ollama_models` is `None` when Ollama is not running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Availability {
    pub claude: bool,
    pub ollama_models: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    ClaudeMissing,
    OllamaNotRunning,
    ModelMissing,
    NoBackend,
}

impl Reason {
    /// Stable code the frontend maps to a translated message.
    pub fn code(self) -> &'static str {
        match self {
            Reason::ClaudeMissing => "claude_missing",
            Reason::OllamaNotRunning => "ollama_not_running",
            Reason::ModelMissing => "model_missing",
            Reason::NoBackend => "no_backend",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Ready(LlmBackend),
    NeedsChoice,
    Unavailable(Reason),
}

/// Which backend a summary goes to. A chosen backend is never swapped for
/// the other one: if it is missing, the answer is `Unavailable`.
pub fn resolve(choice: &Choice, available: &Availability) -> Resolution {
    match choice.backend.as_deref() {
        Some(CLAUDE) => resolve_claude(available),
        Some(OLLAMA) => resolve_ollama(choice.ollama_model.as_deref(), available),
        _ => resolve_unchosen(available),
    }
}

fn resolve_claude(available: &Availability) -> Resolution {
    if available.claude {
        Resolution::Ready(LlmBackend::ClaudeCli)
    } else {
        Resolution::Unavailable(Reason::ClaudeMissing)
    }
}

fn resolve_ollama(model: Option<&str>, available: &Availability) -> Resolution {
    let Some(models) = &available.ollama_models else {
        return Resolution::Unavailable(Reason::OllamaNotRunning);
    };
    match model {
        Some(model) if models.iter().any(|m| m == model) => Resolution::Ready(LlmBackend::Ollama {
            model: model.to_string(),
        }),
        _ => Resolution::Unavailable(Reason::ModelMissing),
    }
}

fn resolve_unchosen(available: &Availability) -> Resolution {
    let first_model = available.ollama_models.as_ref().and_then(|m| m.first());
    match (available.claude, first_model) {
        (true, Some(_)) => Resolution::NeedsChoice,
        (true, None) => Resolution::Ready(LlmBackend::ClaudeCli),
        (false, Some(model)) => Resolution::Ready(LlmBackend::Ollama {
            model: model.clone(),
        }),
        (false, None) => Resolution::Unavailable(Reason::NoBackend),
    }
}

pub fn validate(backend: &str, ollama_model: Option<&str>) -> Result<(), String> {
    match (backend, ollama_model) {
        (CLAUDE, _) => Ok(()),
        (OLLAMA, Some(model)) if !model.is_empty() => Ok(()),
        (OLLAMA, _) => Err("Choose an Ollama model".to_string()),
        (other, _) => Err(format!("Unknown AI backend '{}'", other)),
    }
}

pub fn load(store: &Store) -> Result<Choice, String> {
    Ok(Choice {
        backend: store.get_setting(BACKEND_KEY)?,
        ollama_model: store.get_setting(OLLAMA_MODEL_KEY)?,
    })
}

/// Saves the choice; choosing Claude keeps the last Ollama model for later.
pub fn save(store: &Store, backend: &str, ollama_model: Option<&str>) -> Result<(), String> {
    validate(backend, ollama_model)?;
    if let (OLLAMA, Some(model)) = (backend, ollama_model) {
        store.set_setting(OLLAMA_MODEL_KEY, model)?;
    }
    store.set_setting(BACKEND_KEY, backend)
}

/// What the AI settings and the summary buttons need to know.
#[derive(Debug, Serialize, PartialEq)]
pub struct AiStatus {
    pub claude_available: bool,
    pub ollama_running: bool,
    pub ollama_models: Vec<String>,
    pub backend: Option<String>,
    pub ollama_model: Option<String>,
    pub resolution: &'static str,
    pub reason: Option<&'static str>,
}

pub fn status(choice: &Choice, available: &Availability) -> AiStatus {
    let (resolution, reason) = match resolve(choice, available) {
        Resolution::Ready(_) => ("ready", None),
        Resolution::NeedsChoice => ("needs_choice", None),
        Resolution::Unavailable(reason) => ("unavailable", Some(reason.code())),
    };
    AiStatus {
        claude_available: available.claude,
        ollama_running: available.ollama_models.is_some(),
        ollama_models: available.ollama_models.clone().unwrap_or_default(),
        backend: choice.backend.clone(),
        ollama_model: choice.ollama_model.clone(),
        resolution,
        reason,
    }
}

/// Looks for both backends. Blocking (PATH scan and a localhost request):
/// call it off the async runtime.
pub fn detect() -> Availability {
    Availability {
        claude: claude_cli::is_available(),
        ollama_models: ollama::list_models(ollama::DEFAULT_BASE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::LlmBackend;
    use Reason::*;
    use Resolution::*;

    fn avail(claude: bool, models: Option<&[&str]>) -> Availability {
        Availability {
            claude,
            ollama_models: models.map(|m| m.iter().map(|s| s.to_string()).collect()),
        }
    }

    fn chose(backend: Option<&str>, model: Option<&str>) -> Choice {
        Choice {
            backend: backend.map(str::to_string),
            ollama_model: model.map(str::to_string),
        }
    }

    fn ollama(model: &str) -> Resolution {
        Ready(LlmBackend::Ollama {
            model: model.to_string(),
        })
    }

    #[test]
    fn chosen_claude_ready_when_installed() {
        let r = resolve(&chose(Some("claude"), None), &avail(true, None));
        assert_eq!(r, Ready(LlmBackend::ClaudeCli));
    }

    #[test]
    fn chosen_claude_unavailable_when_missing() {
        let r = resolve(&chose(Some("claude"), None), &avail(false, Some(&["m"])));
        assert_eq!(r, Unavailable(ClaudeMissing));
    }

    #[test]
    fn chosen_ollama_not_running() {
        let r = resolve(&chose(Some("ollama"), Some("m")), &avail(true, None));
        assert_eq!(r, Unavailable(OllamaNotRunning));
    }

    #[test]
    fn chosen_ollama_model_removed() {
        let r = resolve(
            &chose(Some("ollama"), Some("gone")),
            &avail(false, Some(&["m"])),
        );
        assert_eq!(r, Unavailable(ModelMissing));
    }

    #[test]
    fn chosen_ollama_with_no_models() {
        let r = resolve(&chose(Some("ollama"), Some("m")), &avail(false, Some(&[])));
        assert_eq!(r, Unavailable(ModelMissing));
    }

    #[test]
    fn chosen_ollama_ready() {
        let r = resolve(
            &chose(Some("ollama"), Some("m")),
            &avail(false, Some(&["x", "m"])),
        );
        assert_eq!(r, ollama("m"));
    }

    #[test]
    fn unchosen_only_claude() {
        assert_eq!(
            resolve(&chose(None, None), &avail(true, None)),
            Ready(LlmBackend::ClaudeCli)
        );
    }

    #[test]
    fn unchosen_only_ollama_uses_first_model() {
        assert_eq!(
            resolve(&chose(None, None), &avail(false, Some(&["a", "b"]))),
            ollama("a")
        );
    }

    #[test]
    fn unchosen_ollama_without_models_counts_as_absent() {
        assert_eq!(
            resolve(&chose(None, None), &avail(true, Some(&[]))),
            Ready(LlmBackend::ClaudeCli)
        );
        assert_eq!(
            resolve(&chose(None, None), &avail(false, Some(&[]))),
            Unavailable(NoBackend)
        );
    }

    #[test]
    fn unchosen_both_needs_choice() {
        assert_eq!(
            resolve(&chose(None, None), &avail(true, Some(&["a"]))),
            NeedsChoice
        );
    }

    #[test]
    fn unchosen_neither() {
        assert_eq!(
            resolve(&chose(None, None), &avail(false, None)),
            Unavailable(NoBackend)
        );
    }

    #[test]
    fn unknown_saved_backend_is_treated_as_unchosen() {
        assert_eq!(
            resolve(&chose(Some("gpt"), None), &avail(true, Some(&["a"]))),
            NeedsChoice
        );
    }

    #[test]
    fn reason_codes() {
        assert_eq!(ClaudeMissing.code(), "claude_missing");
        assert_eq!(OllamaNotRunning.code(), "ollama_not_running");
        assert_eq!(ModelMissing.code(), "model_missing");
        assert_eq!(NoBackend.code(), "no_backend");
    }

    #[test]
    fn validate_rules() {
        assert!(validate("claude", None).is_ok());
        assert!(validate("ollama", Some("m")).is_ok());
        assert!(validate("ollama", None).is_err());
        assert!(validate("ollama", Some("")).is_err());
        assert!(validate("gpt", None).is_err());
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("martin.db")).unwrap();
        (dir, store)
    }

    #[test]
    fn save_then_load_round_trips() {
        let (_dir, store) = store();
        assert_eq!(load(&store).unwrap(), Choice::default());
        save(&store, "ollama", Some("m")).unwrap();
        assert_eq!(load(&store).unwrap(), chose(Some("ollama"), Some("m")));
        save(&store, "claude", None).unwrap();
        assert_eq!(load(&store).unwrap(), chose(Some("claude"), Some("m")));
    }

    #[test]
    fn save_rejects_invalid_and_writes_nothing() {
        let (_dir, store) = store();
        assert!(save(&store, "ollama", None).is_err());
        assert_eq!(load(&store).unwrap(), Choice::default());
    }

    fn status_of(choice: Choice, available: Availability) -> AiStatus {
        status(&choice, &available)
    }

    #[test]
    fn status_ready_has_no_reason() {
        assert_eq!(
            status_of(chose(Some("claude"), None), avail(true, Some(&["m"]))),
            AiStatus {
                claude_available: true,
                ollama_running: true,
                ollama_models: vec!["m".to_string()],
                backend: Some("claude".to_string()),
                ollama_model: None,
                resolution: "ready",
                reason: None,
            }
        );
    }

    #[test]
    fn status_unavailable_carries_code() {
        let s = status_of(chose(None, None), avail(false, None));
        assert_eq!(s.resolution, "unavailable");
        assert_eq!(s.reason, Some("no_backend"));
        assert!(!s.ollama_running);
        assert!(s.ollama_models.is_empty());
    }

    #[test]
    fn status_needs_choice() {
        let s = status_of(chose(None, None), avail(true, Some(&["a"])));
        assert_eq!(s.resolution, "needs_choice");
        assert_eq!(s.reason, None);
    }
}
