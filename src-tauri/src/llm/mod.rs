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
    pub fn complete(&self, prompt: &str) -> Result<String, String> {
        match self {
            LlmBackend::ClaudeCli => claude_cli::complete(prompt),
            LlmBackend::Ollama { model } => ollama::complete(ollama::DEFAULT_BASE, model, prompt),
        }
    }
}
