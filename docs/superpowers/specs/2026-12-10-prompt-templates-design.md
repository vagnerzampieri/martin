# Prompt templates for summaries — Design

Issue: #4. Status: approved in conversation (2026-12-10).

## Intent

The summary prompt is one fixed Portuguese sentence ("Resuma esta transcrição de reunião…"). Recordings differ: a meeting wants minutes, a class wants notes, a planning call wants action items. Templates let the user decide what the AI produces from a transcription, and keep the prompts they like.

## Goals

- The user creates, edits and deletes prompt templates (name + prompt text).
- Three templates are seeded once: "Resumo de reunião" (today's prompt, byte-for-byte), "Notas de aula", "Itens de ação".
- When summarizing an open transcription, the user picks the template. A transcription that already has a summary can be summarized again with any template; the new result replaces the old one.
- Summarizing from the History list uses the last template the user picked.
- Summaries always work: with every template deleted, Martin falls back to today's prompt.

## Non-goals

- Several results per transcription (decided with the user: one summary per transcription, option 1).
- Recording which template produced a summary.
- English versions of the seeded templates.
- A summarize/redo picker in the History list; History keeps its single "Resumir" button for items without a summary.

## Anti-goals

- Re-seeding a default the user deleted.
- A summary that fails because the template list is empty or the remembered template is gone.
- New crates or npm packages.

## Constraints (verified in the code)

- One summary per transcription: `transcriptions.summary TEXT`, written by `Store::save_summary`. The FTS triggers already re-index it on update, so a redone summary is searchable with no extra work.
- `llm::build_prompt(text)` produces `"Resuma esta transcrição de reunião. Inclua um resumo geral e os key points principais:\n\n{text}"`. The seeded "Resumo de reunião" template must render to exactly this string.
- The `settings` key/value table and `Store::get_setting` / `set_setting` exist.
- Schema setup lives in `Store::new` with `CREATE TABLE IF NOT EXISTS`; the Glossary (`glossary_terms`, `Glossary.svelte`, header button in `src/routes/+page.svelte`) is the pattern for a small CRUD list with a modal.
- `summarize_transcription(id)` loads the text, resolves the backend and calls `LlmBackend::complete(prompt)`; the frontend calls it from `History.svelte` and `TranscriptionView.svelte`.

## Approaches considered

1. **SQLite table + modal, Glossary-style** — chosen. Editable in the app, stored next to the data it acts on, same patterns the codebase already has.
2. Template files in the config directory — no in-app editing, which the issue requires.

## Design

### Storage

- Table `prompt_templates (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, prompt TEXT NOT NULL)`, created in `Store::new`.
- Seeding runs in `Store::new` when the setting `prompt_templates_seeded` is absent: insert the three defaults (skipping any name that already exists), then set the flag. Existing installs get the defaults on their next launch; a deleted default never returns.
- Store methods: list (ordered by id), create (returns id), update, delete. Name and prompt are trimmed and must be non-empty; a duplicate name is rejected. The frontend maps these errors to translated messages.

### Seeded templates (Portuguese, exact text)

- **Resumo de reunião**: `Resuma esta transcrição de reunião. Inclua um resumo geral e os key points principais:\n\n{transcript}`
- **Notas de aula**: `Transforme esta transcrição de aula em notas de estudo organizadas: os tópicos na ordem em que aparecem, os conceitos e definições principais e os exemplos citados.\n\n{transcript}`
- **Itens de ação**: `Liste os itens de ação desta transcrição: o que precisa ser feito, quem ficou responsável e o prazo, quando forem mencionados. Se não houver itens de ação, diga isso.\n\n{transcript}`

### Rendering

`{transcript}` is the placeholder. Every occurrence is replaced by the transcription text. A prompt without the placeholder gets `"\n\n"` plus the text appended, so a quickly written prompt still works.

### Which template a summary uses

One rule in Rust, so both views agree: take the requested template id, else the remembered one (setting `summary_template_id`), and look it up; if it does not exist, use the first template by id; if there are none, use today's prompt. After a successful summary that used a template, its id is saved as `summary_template_id`.

### Tauri commands

- `summarize_transcription(id, template_id: Option<i64>)` — History passes none; TranscriptionView passes the picked one.
- `list_prompt_templates()` returns the templates and the id the rule above would pick now, so the picker opens on the remembered template.
- `create_prompt_template(name, prompt)`, `update_prompt_template(id, name, prompt)`, `delete_prompt_template(id)`.

### UI

- Header button "Templates" next to "Glossário" and "IA" opens `PromptTemplates.svelte`: the list, and a form with name and a multi-line prompt field, with a hint that `{transcript}` marks where the text goes. Create, edit, delete.
- TranscriptionView: a template select next to the summarize button. Without a summary the button reads "Resumir"; with one it reads "Refazer resumo" and replaces the summary on success. Existing disabled states and the AI-settings flow stay as they are.
- Saving or deleting templates refreshes any open picker (same mechanism as `aiSettingsVersion`).
- New strings in `i18n.js`, pt and en.

### Testing

- Rust: store CRUD and validation, seeding once and not after deletion, rendering (placeholder, repeated placeholder, missing placeholder), the default template rendering to today's prompt, the pick rule (requested, remembered, deleted, empty list).
- Vitest: any pure JS added (error-code mapping, button label).
- Manual, batched for the release: create/edit/delete a template; summarize with a non-default template; redo a summary; History uses the last template.

## Left to the builder

Function and type names, the error-code strings, the modal's layout within the Glossary's style, and whether `build_prompt` stays as the fallback or becomes a constant.
