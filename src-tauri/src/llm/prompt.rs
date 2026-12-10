//! Turns a prompt template and a transcript into the prompt sent to the model.

/// Marks where the transcript goes inside a template.
pub const PLACEHOLDER: &str = "{transcript}";

/// The summary prompt Martin used before templates existed. It still applies
/// when the user has no templates at all.
pub const DEFAULT_SUMMARY_PROMPT: &str = "Resuma esta transcrição de reunião. Inclua um resumo geral e os key points principais:\n\n{transcript}";

/// Puts the transcript where the placeholder is, or after the template when
/// the user left the placeholder out. One pass over the template, so a
/// placeholder spoken inside the transcript is kept as text.
pub fn render(template: &str, transcript: &str) -> String {
    if template.contains(PLACEHOLDER) {
        template.replace(PLACEHOLDER, transcript)
    } else {
        format!("{}\n\n{}", template, transcript)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_prompt_renders_to_the_previous_hardcoded_prompt() {
        assert_eq!(
            render(DEFAULT_SUMMARY_PROMPT, "Alice said hello."),
            "Resuma esta transcrição de reunião. Inclua um resumo geral e os key points principais:\n\nAlice said hello."
        );
    }

    #[test]
    fn render_replaces_every_placeholder() {
        assert_eq!(render("A {transcript} B {transcript}", "x"), "A x B x");
    }

    #[test]
    fn render_appends_the_transcript_when_the_placeholder_is_missing() {
        assert_eq!(
            render("List the action items.", "x"),
            "List the action items.\n\nx"
        );
    }

    #[test]
    fn render_keeps_a_placeholder_written_inside_the_transcript() {
        assert_eq!(
            render("Notes: {transcript}", "says {transcript} aloud"),
            "Notes: says {transcript} aloud"
        );
    }
}
