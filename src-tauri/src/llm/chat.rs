//! Turns a transcript, the stored exchanges and a new question into the
//! prompt for one chat answer.

use crate::db::store::{ChatMessage, ChatRole};

pub const CHAT_INSTRUCTIONS: &str = "Você vai responder perguntas sobre a transcrição abaixo. Use apenas o que está na transcrição; quando a resposta não estiver nela, diga isso. Responda no mesmo idioma da pergunta.";

/// The prompt for one answer. `fixed_chars` counts the start that never
/// changes between questions about the same transcription: Ollama reuses
/// what it already read of that start, and sizes the chat context from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatPrompt {
    pub text: String,
    pub fixed_chars: usize,
}

/// Instructions and transcript first, then each stored exchange, then the
/// new question: everything that stays the same comes before what changes.
pub fn render_chat_prompt(transcript: &str, history: &[ChatMessage], question: &str) -> ChatPrompt {
    let mut text = format!("{CHAT_INSTRUCTIONS}\n\nTranscrição:\n{transcript}\n\n");
    let fixed_chars = text.chars().count();
    for message in history {
        match message.role {
            ChatRole::User => text.push_str(&format!("Pergunta: {}\n", message.content)),
            ChatRole::Assistant => text.push_str(&format!("Resposta: {}\n\n", message.content)),
        }
    }
    text.push_str(&format!("Pergunta: {question}\nResposta:"));
    ChatPrompt { text, fixed_chars }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: ChatRole, content: &str) -> ChatMessage {
        ChatMessage {
            id: 0,
            role,
            content: content.to_string(),
            created_at: String::new(),
        }
    }

    #[test]
    fn first_question_renders_instructions_transcript_and_question() {
        let prompt = render_chat_prompt("Alice falou.", &[], "Quem falou?");
        assert_eq!(
            prompt.text,
            format!(
                "{CHAT_INSTRUCTIONS}\n\nTranscrição:\nAlice falou.\n\nPergunta: Quem falou?\nResposta:"
            )
        );
    }

    #[test]
    fn earlier_exchanges_come_between_the_transcript_and_the_new_question() {
        let history = [
            message(ChatRole::User, "Quem falou?"),
            message(ChatRole::Assistant, "Alice."),
        ];
        let prompt = render_chat_prompt("Alice falou.", &history, "Quando?");
        assert_eq!(
            prompt.text,
            format!(
                "{CHAT_INSTRUCTIONS}\n\nTranscrição:\nAlice falou.\n\nPergunta: Quem falou?\nResposta: Alice.\n\nPergunta: Quando?\nResposta:"
            )
        );
    }

    #[test]
    fn the_fixed_part_is_a_shared_prefix_of_every_question() {
        let first = render_chat_prompt("Alice falou.", &[], "Quem falou?");
        let history = [
            message(ChatRole::User, "Quem falou?"),
            message(ChatRole::Assistant, "Alice."),
        ];
        let later = render_chat_prompt("Alice falou.", &history, "Quando?");
        assert_eq!(first.fixed_chars, later.fixed_chars);
        let prefix = |p: &ChatPrompt| p.text.chars().take(p.fixed_chars).collect::<String>();
        assert_eq!(prefix(&first), prefix(&later));
        assert!(prefix(&first).ends_with("Alice falou.\n\n"));
    }

    #[test]
    fn fixed_chars_counts_chars_not_bytes() {
        let prompt = render_chat_prompt("ação", &[], "?");
        assert_eq!(
            prompt.fixed_chars,
            CHAT_INSTRUCTIONS.chars().count() + "\n\nTranscrição:\nação\n\n".chars().count()
        );
    }
}
