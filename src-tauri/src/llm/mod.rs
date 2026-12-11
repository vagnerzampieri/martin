pub mod chat;
pub mod choice;
pub mod claude_cli;
pub mod ollama;
pub mod prompt;
pub mod title;

/// The language model a summary is sent to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlmBackend {
    ClaudeCli,
    Ollama { model: String },
}

impl LlmBackend {
    /// Names the backend in logs, with the Ollama model it runs.
    pub fn label(&self) -> String {
        match self {
            LlmBackend::ClaudeCli => "claude".to_string(),
            LlmBackend::Ollama { model } => format!("ollama:{}", model),
        }
    }

    pub fn complete(&self, prompt: &str) -> Result<String, String> {
        match self {
            LlmBackend::ClaudeCli => claude_cli::complete(prompt),
            LlmBackend::Ollama { model } => ollama::complete(ollama::DEFAULT_BASE, model, prompt),
        }
    }

    pub fn converse(&self, prompt: &chat::ChatPrompt) -> Result<String, String> {
        match self {
            LlmBackend::ClaudeCli => claude_cli::complete(&prompt.text),
            LlmBackend::Ollama { model } => ollama::converse(ollama::DEFAULT_BASE, model, prompt),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn label_names_the_backend_and_model() {
        assert_eq!(LlmBackend::ClaudeCli.label(), "claude");
        assert_eq!(
            LlmBackend::Ollama {
                model: "qwen2.5:1.5b".into()
            }
            .label(),
            "ollama:qwen2.5:1.5b"
        );
    }
}
