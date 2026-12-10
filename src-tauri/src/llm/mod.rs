pub mod choice;
pub mod claude_cli;
pub mod ollama;

/// The language model a summary is sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmBackend {
    ClaudeCli,
    Ollama { model: String },
}

impl LlmBackend {
    pub fn complete(&self, prompt: &str) -> Result<String, String> {
        match self {
            LlmBackend::ClaudeCli => claude_cli::complete(prompt),
            LlmBackend::Ollama { model } => ollama::complete(ollama::DEFAULT_BASE, model, prompt),
        }
    }
}

pub fn build_prompt(transcription_text: &str) -> String {
    format!(
        "Resuma esta transcrição de reunião. Inclua um resumo geral e os key points principais:\n\n{}",
        transcription_text
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_prompt_includes_transcription_text() {
        let text = "Alice said hello. Bob replied.";
        let prompt = build_prompt(text);

        assert!(prompt.contains("Resuma esta transcrição de reunião"));
        assert!(prompt.contains("key points"));
        assert!(prompt.contains(text));
    }

    #[test]
    fn build_prompt_handles_empty_text() {
        let prompt = build_prompt("");

        assert!(prompt.contains("Resuma esta transcrição de reunião"));
        assert!(prompt.ends_with("\n\n"));
    }
}
