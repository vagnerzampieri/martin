//! The prompt that asks a model for a transcription title, and the cleanup
//! of whatever the model answers.

use crate::llm::prompt::render;

/// Asks for a short title in the transcript's own language.
pub const TITLE_PROMPT: &str = "Crie um título curto, de no máximo 8 palavras, para esta transcrição, no mesmo idioma dela. Responda só com o título, sem aspas e sem ponto final.\n\n{transcript}";

/// The beginning is enough to name a meeting, and CPU models read slowly.
const TITLE_INPUT_CHARS: usize = 3000;
const MAX_TITLE_CHARS: usize = 80;

const LABELS: [&str; 3] = ["título:", "titulo:", "title:"];
const LEADING_NOISE: &[char] = &['#', '*', '-', '"', '\'', '“', '”', '«', '»', '`'];
const TRAILING_NOISE: &[char] = &['*', '"', '\'', '“', '”', '«', '»', '`', '.'];

pub fn title_prompt(text: &str) -> String {
    let beginning: String = text.chars().take(TITLE_INPUT_CHARS).collect();
    render(TITLE_PROMPT, &beginning)
}

/// Turns a model's answer into a title, or `None` when nothing usable is left.
pub fn clean_title(raw: &str) -> Option<String> {
    let line = raw.lines().find(|l| !l.trim().is_empty())?;
    let stripped = strip_noise(line);
    let collapsed = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    let capped: String = collapsed.chars().take(MAX_TITLE_CHARS).collect();
    let title = capped.trim();
    (!title.is_empty()).then(|| title.to_string())
}

/// Models wrap titles in markdown, quotes and labels, sometimes several at
/// once, so strip until nothing changes.
fn strip_noise(line: &str) -> String {
    let mut current = line.trim().to_string();
    loop {
        let next = strip_label(
            current
                .trim_start_matches(LEADING_NOISE)
                .trim_end_matches(TRAILING_NOISE)
                .trim(),
        );
        if next == current {
            return current;
        }
        current = next;
    }
}

fn strip_label(text: &str) -> String {
    for label in LABELS {
        let prefix: String = text.chars().take(label.chars().count()).collect();
        if prefix.to_lowercase() == label {
            return text[prefix.len()..].trim().to_string();
        }
    }
    text.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_prompt_uses_the_template_with_the_text() {
        let prompt = title_prompt("Alice falou do orçamento.");
        assert!(prompt.starts_with("Crie um título curto"));
        assert!(prompt.ends_with("Alice falou do orçamento."));
    }

    #[test]
    fn title_prompt_keeps_only_the_first_3000_chars() {
        let text = format!("{}{}", "a".repeat(3000), "FIM");
        let prompt = title_prompt(&text);
        assert!(prompt.ends_with(&"a".repeat(3000)));
        assert!(!prompt.contains("FIM"));
    }

    #[test]
    fn title_prompt_does_not_split_an_accented_char() {
        let text = "ç".repeat(3001);
        assert!(title_prompt(&text).ends_with(&"ç".repeat(3000)));
    }

    #[test]
    fn clean_title_strips_quotes_and_trailing_period() {
        assert_eq!(
            clean_title("\"Orçamento de março.\"").as_deref(),
            Some("Orçamento de março")
        );
        assert_eq!(
            clean_title("“Revisão de contratos”").as_deref(),
            Some("Revisão de contratos")
        );
    }

    #[test]
    fn clean_title_drops_a_label_and_markdown() {
        assert_eq!(
            clean_title("**Título:** Planejamento").as_deref(),
            Some("Planejamento")
        );
        assert_eq!(clean_title("# Title: Kickoff").as_deref(), Some("Kickoff"));
    }

    #[test]
    fn clean_title_takes_the_first_non_blank_line() {
        assert_eq!(
            clean_title("\n\n  Reunião de equipe  \nExplicação extra").as_deref(),
            Some("Reunião de equipe")
        );
    }

    #[test]
    fn clean_title_collapses_inner_whitespace() {
        assert_eq!(
            clean_title("Plano   de\tvendas").as_deref(),
            Some("Plano de vendas")
        );
    }

    #[test]
    fn clean_title_caps_at_80_chars() {
        let title = clean_title(&"é".repeat(200)).unwrap();
        assert_eq!(title.chars().count(), 80);
    }

    #[test]
    fn clean_title_of_a_blank_answer_is_none() {
        assert_eq!(clean_title("  \n\t "), None);
        assert_eq!(clean_title("\"\""), None);
    }

    #[test]
    #[ignore = "needs a running Ollama with qwen2.5:1.5b"]
    fn real_ollama_titles_portuguese() {
        let prompt = title_prompt(
            "Alice disse que o orçamento fecha em março. Bob vai revisar os contratos.",
        );
        let raw =
            crate::llm::ollama::complete(crate::llm::ollama::DEFAULT_BASE, "qwen2.5:1.5b", &prompt)
                .unwrap();
        let title = clean_title(&raw).unwrap();
        println!("{title}");
        assert!(title.split_whitespace().count() <= 12);
    }
}
