//! What global dictation tells the user when something goes wrong. The texts
//! live here and not in `i18n.js` because system notifications come from
//! Rust, sometimes before the window has loaded.

use std::fmt;

use crate::audio::mic_input::MicError;
use crate::transcribe::model_cache::ModelError;

/// How much dictated text a failed copy shows, so the user can still take
/// it from the notification.
const LOST_TEXT_MAX_CHARS: usize = 500;

/// A `String` is the technical detail, as the system gave it.
#[derive(Clone, PartialEq, Eq)]
pub enum DictationError {
    NoMicrophone,
    Microphone(String),
    ModelMissing,
    Model(String),
    Transcription(String),
    ClipboardUnavailable(String),
    /// The text never reached the clipboard and would otherwise be gone.
    TextLost {
        detail: String,
        text: String,
    },
    Shortcut(String),
    /// Only a warning: the user removed the combination on the desktop.
    NoShortcut,
    /// The change was cancelled or refused, and the old one is back.
    ShortcutUnchanged,
    UnusableShortcut,
    /// Only a warning: the text is still copied.
    PasteKey(String),
    Start(String),
    Settings(String),
    Cpu,
}

impl DictationError {
    pub fn text_lost(detail: String, text: &str) -> Self {
        let mut kept: String = text.chars().take(LOST_TEXT_MAX_CHARS).collect();
        if kept.len() < text.len() {
            kept.push('…');
        }
        Self::TextLost { detail, text: kept }
    }

    /// For the user, in the UI language.
    pub fn message(&self, language: &str) -> String {
        let pt = language == "pt";
        let summary = self.summary_in(pt);
        match self {
            Self::TextLost { text, .. } => {
                let label = if pt { "Texto ditado" } else { "Dictated text" };
                format!("{summary} {label}: {text}")
            }
            _ => summary,
        }
    }

    fn summary_in(&self, pt: bool) -> String {
        let (in_pt, in_en) = self.texts();
        let text = if pt { in_pt } else { in_en };
        match self.detail() {
            Some(detail) => format!("{text} ({detail})"),
            None => text.to_string(),
        }
    }

    fn detail(&self) -> Option<&str> {
        match self {
            Self::NoMicrophone
            | Self::ModelMissing
            | Self::NoShortcut
            | Self::ShortcutUnchanged
            | Self::UnusableShortcut
            | Self::Cpu => None,
            Self::Microphone(detail)
            | Self::Model(detail)
            | Self::Transcription(detail)
            | Self::ClipboardUnavailable(detail)
            | Self::TextLost { detail, .. }
            | Self::Shortcut(detail)
            | Self::PasteKey(detail)
            | Self::Start(detail)
            | Self::Settings(detail) => Some(detail),
        }
    }

    /// Portuguese, then English.
    fn texts(&self) -> (&'static str, &'static str) {
        match self {
            Self::NoMicrophone => ("Nenhum microfone encontrado.", "No microphone found."),
            Self::Microphone(_) => (
                "Não foi possível abrir o microfone.",
                "Could not open the microphone.",
            ),
            Self::ModelMissing => (
                "O modelo de transcrição ainda não foi baixado. Abra o Martin e baixe o modelo.",
                "The transcription model is not downloaded yet. Open Martin and download it.",
            ),
            Self::Model(_) => (
                "Não foi possível carregar o modelo de transcrição.",
                "Could not load the transcription model.",
            ),
            Self::Transcription(_) => ("A transcrição falhou.", "The transcription failed."),
            Self::ClipboardUnavailable(_) => (
                "A área de transferência não está disponível.",
                "The clipboard is not available.",
            ),
            Self::TextLost { .. } => (
                "Não foi possível copiar o texto.",
                "Could not copy the text.",
            ),
            Self::Shortcut(_) => (
                "O atalho não está disponível neste ambiente.",
                "The shortcut is not available on this desktop.",
            ),
            Self::NoShortcut => (
                "Nenhum atalho definido. Clique em Trocar atalho para escolher um.",
                "No shortcut is set. Click Change shortcut to pick one.",
            ),
            Self::ShortcutUnchanged => (
                "O atalho continua o mesmo: a troca foi cancelada ou a combinação já está em uso.",
                "The shortcut is still the same: the change was cancelled or the combination is already in use.",
            ),
            Self::UnusableShortcut => (
                "Use Ctrl, Alt ou Super com outra tecla, ou uma tecla de função, como F9.",
                "Use Ctrl, Alt or Super with another key, or a function key such as F9.",
            ),
            Self::PasteKey(_) => (
                "Não é possível colar automaticamente. O texto será apenas copiado.",
                "Automatic paste is not available. The text will only be copied.",
            ),
            Self::Start(_) => (
                "Não foi possível ligar o ditado global.",
                "Could not start global dictation.",
            ),
            Self::Settings(_) => (
                "Não foi possível salvar as configurações do ditado global.",
                "Could not save the global dictation settings.",
            ),
            Self::Cpu => (
                "Este processador não tem as instruções que o Martin usa para transcrever.",
                "This processor lacks the instructions Martin uses to transcribe.",
            ),
        }
    }
}

/// For the log: English, and never the dictated text.
impl fmt::Display for DictationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.summary_in(false))
    }
}

impl fmt::Debug for DictationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl From<MicError> for DictationError {
    fn from(error: MicError) -> Self {
        match error {
            MicError::NoDevice => Self::NoMicrophone,
            MicError::Failed(detail) => Self::Microphone(detail),
        }
    }
}

impl From<ModelError> for DictationError {
    fn from(error: ModelError) -> Self {
        match error {
            ModelError::Missing => Self::ModelMissing,
            ModelError::Failed(detail) => Self::Model(detail),
        }
    }
}

/// Why the text was copied and not pasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyReason {
    NoPasteKey,
    PasteFailed(String),
    /// The dictation waited for an app job meanwhile.
    WindowMayHaveChanged,
}

impl CopyReason {
    pub fn message(&self, language: &str) -> String {
        let pt = language == "pt";
        let reason = match self {
            Self::PasteFailed(detail) => detail.as_str(),
            Self::NoPasteKey if pt => "a colagem automática não está disponível",
            Self::NoPasteKey => "automatic paste is not available",
            Self::WindowMayHaveChanged if pt => "a janela pode ter mudado durante a espera",
            Self::WindowMayHaveChanged => "the window may have changed during the wait",
        };
        if pt {
            format!("Texto copiado. Cole com Ctrl+V. ({reason})")
        } else {
            format!("Text copied. Paste it with Ctrl+V. ({reason})")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> Vec<DictationError> {
        let detail = || "os detail".to_string();
        vec![
            DictationError::NoMicrophone,
            DictationError::Microphone(detail()),
            DictationError::ModelMissing,
            DictationError::Model(detail()),
            DictationError::Transcription(detail()),
            DictationError::ClipboardUnavailable(detail()),
            DictationError::text_lost(detail(), "olá mundo"),
            DictationError::Shortcut(detail()),
            DictationError::NoShortcut,
            DictationError::ShortcutUnchanged,
            DictationError::UnusableShortcut,
            DictationError::PasteKey(detail()),
            DictationError::Start(detail()),
            DictationError::Settings(detail()),
            DictationError::Cpu,
        ]
    }

    #[test]
    fn every_error_has_its_own_text_in_both_languages() {
        for error in every_error() {
            assert_ne!(error.message("pt"), error.message("en"), "{error}");
        }
    }

    #[test]
    fn the_system_detail_comes_in_parentheses() {
        let error = DictationError::Shortcut("portal timed out".to_string());
        assert_eq!(
            error.message("pt"),
            "O atalho não está disponível neste ambiente. (portal timed out)"
        );
        assert_eq!(
            error.message("en"),
            "The shortcut is not available on this desktop. (portal timed out)"
        );
    }

    #[test]
    fn an_unknown_language_reads_in_english() {
        assert_eq!(
            DictationError::NoMicrophone.message("es"),
            "No microphone found."
        );
    }

    #[test]
    fn lost_text_is_shown_to_the_user_but_never_logged() {
        let error = DictationError::text_lost("write failed".to_string(), "olá mundo");
        for language in ["pt", "en"] {
            let message = error.message(language);
            assert!(message.contains("write failed"), "{message}");
            assert!(message.ends_with("olá mundo"), "{message}");
        }
        assert!(!error.to_string().contains("olá"), "{error}");
        assert!(!format!("{error:?}").contains("olá"), "{error:?}");
        assert!(error.to_string().contains("write failed"), "{error}");
    }

    #[test]
    fn long_lost_text_is_cut() {
        let long = "é".repeat(LOST_TEXT_MAX_CHARS + 100);
        let message = DictationError::text_lost(String::new(), &long).message("pt");
        assert!(message.contains(&"é".repeat(LOST_TEXT_MAX_CHARS)));
        assert!(!message.contains(&"é".repeat(LOST_TEXT_MAX_CHARS + 1)));
        assert!(message.ends_with('…'), "{message}");
    }

    #[test]
    fn the_copied_notice_says_why_it_was_not_pasted() {
        let failed = CopyReason::PasteFailed("denied".to_string());
        assert_eq!(
            failed.message("pt"),
            "Texto copiado. Cole com Ctrl+V. (denied)"
        );
        assert_eq!(
            failed.message("en"),
            "Text copied. Paste it with Ctrl+V. (denied)"
        );
        assert_eq!(
            CopyReason::WindowMayHaveChanged.message("pt"),
            "Texto copiado. Cole com Ctrl+V. (a janela pode ter mudado durante a espera)"
        );
    }

    #[test]
    fn mic_and_model_errors_keep_their_kind() {
        assert_eq!(
            DictationError::from(MicError::NoDevice),
            DictationError::NoMicrophone
        );
        assert_eq!(
            DictationError::from(ModelError::Missing),
            DictationError::ModelMissing
        );
    }
}
