# Prompt Templates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the user keep prompt templates and pick one when summarizing a transcription, replacing the hardcoded summary prompt.

**Architecture:** Templates live in a new SQLite table owned by `Store`, in a child module of `db/store.rs`. Rendering (`{transcript}` substitution) is a pure function in `llm/prompt.rs`. The "which template" rule runs in Rust, so History and TranscriptionView agree. A Glossary-style modal manages templates; TranscriptionView gets a picker and a redo button.

**Tech Stack:** Rust (rusqlite, serde), Tauri 2 commands, Svelte 5 runes, svelte/store, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-10-prompt-templates-design.md`

## Global Constraints

- One summary per transcription; redoing replaces `transcriptions.summary`.
- Seeded once, guarded by setting `prompt_templates_seeded`; a deleted default never returns.
- Remembered template id lives in setting `summary_template_id`, written only after a successful summary that used a template.
- Placeholder is `{transcript}`; every occurrence replaced; none present means `"\n\n"` + text appended.
- With no templates, the prompt is today's: `Resuma esta transcrição de reunião. Inclua um resumo geral e os key points principais:\n\n{transcript}`.
- Seeded texts are copied verbatim from the spec's "Seeded templates" section.
- No new crates or npm packages. Commits in English, no Co-Authored-By line.
- `cargo fmt`, `cargo clippy` clean; `npm run check` clean.

## Review Focus

1. A transcript that itself contains the text `{transcript}` must appear once, unchanged (substitution is one pass over the template) — test in Task 1.
2. Renaming a template to a name another template already has must fail with the "taken" error, not a raw SQLite message — test in Task 2.
3. Opening an existing database twice must not duplicate the seeded templates, and a database from before this feature must get them — test in Task 2.
4. A remembered or requested template that was deleted must fall back to the first template, and an empty list to the default prompt — test in Task 2.
5. A failed summary must not change the remembered template — enforced by the command's ordering in Task 3; the reviewer checks it.

---

### Task 1: Prompt rendering

**Files:**
- Create: `src-tauri/src/llm/prompt.rs`
- Modify: `src-tauri/src/llm/mod.rs` (remove `build_prompt` and its tests, add `pub mod prompt;`)
- Modify: `src-tauri/src/lib.rs` (the `use llm::build_prompt` import and its one call site, until Task 3 rewires it)

**Interfaces:**
- Produces: `pub const PLACEHOLDER: &str = "{transcript}"`, `pub const DEFAULT_SUMMARY_PROMPT: &str` (the Global Constraints default, with the placeholder), `pub fn render(template: &str, transcript: &str) -> String`.

- [ ] **Step 1: Write the failing tests** in `llm/prompt.rs`:

```rust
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
    assert_eq!(render("List the action items.", "x"), "List the action items.\n\nx");
}
#[test]
fn render_keeps_a_placeholder_written_inside_the_transcript() {
    assert_eq!(render("Notes: {transcript}", "says {transcript} aloud"), "Notes: says {transcript} aloud");
}
```

- [ ] **Step 2:** `cd src-tauri && cargo test llm::prompt` — Expected: FAIL (`render` not found).
- [ ] **Step 3:** Implement `render` with `str::replace` (one pass over the template) or append when `!template.contains(PLACEHOLDER)`. Delete `build_prompt` and its two tests; in `summarize_transcription` use `render(DEFAULT_SUMMARY_PROMPT, &text)`.
- [ ] **Step 4:** `cd src-tauri && cargo test` — Expected: all pass.
- [ ] **Step 5:** Commit `refactor: render summary prompts from a template (#4)`.

### Task 2: Template storage, seeding and the pick rule

**Files:**
- Create: `src-tauri/src/db/store/prompt_templates.rs` (an `impl Store` block, its free functions and its tests)
- Modify: `src-tauri/src/db/store.rs` (`mod prompt_templates;`, re-export `PromptTemplate`, call table creation + seeding from `Store::new`)

**Interfaces:**
- Consumes: `llm::prompt::DEFAULT_SUMMARY_PROMPT` for the "Resumo de reunião" seed text.
- Produces:
  - `#[derive(Debug, Clone, PartialEq, Eq, Serialize)] pub struct PromptTemplate { pub id: i64, pub name: String, pub prompt: String }`
  - `Store::list_prompt_templates(&self) -> Result<Vec<PromptTemplate>, String>` (ordered by id)
  - `Store::create_prompt_template(&self, name: &str, prompt: &str) -> Result<i64, String>`
  - `Store::update_prompt_template(&self, id: i64, name: &str, prompt: &str) -> Result<(), String>`
  - `Store::delete_prompt_template(&self, id: i64) -> Result<(), String>`
  - `Store::summary_template(&self, requested: Option<i64>) -> Result<Option<PromptTemplate>, String>`
  - `Store::remember_summary_template(&self, id: i64) -> Result<(), String>`
  - Error strings, exact: `template_name_empty`, `template_prompt_empty`, `template_name_taken`, `template_not_found`.

- [ ] **Step 1: Write the failing tests** (use the existing `create_temp_store()` helper; make it `pub(super)`-visible or duplicate it locally):
  - `new_store_seeds_the_three_default_templates` — names in order `["Resumo de reunião", "Notas de aula", "Itens de ação"]`; the first's prompt equals `DEFAULT_SUMMARY_PROMPT`.
  - `reopening_the_store_does_not_seed_again` — open, then `Store::new` on the same path again; still 3.
  - `deleted_default_is_not_seeded_again` — delete "Notas de aula", reopen; 2 templates, no "Notas de aula".
  - `existing_database_gets_the_defaults` — build a DB with only the pre-feature `transcriptions` and `settings` tables (raw `rusqlite::Connection`), then `Store::new`; 3 templates.
  - `create_trims_and_lists_the_template` — `create_prompt_template("  Ata  ", "  Faça a ata: {transcript} ")` lists as `("Ata", "Faça a ata: {transcript}")`.
  - `create_rejects_empty_name_and_prompt` — `"  "` name gives `Err("template_name_empty")`; `"  "` prompt gives `Err("template_prompt_empty")`.
  - `create_rejects_a_duplicate_name` — `Err("template_name_taken")`.
  - `update_changes_name_and_prompt`; `update_to_another_templates_name_is_taken` — `Err("template_name_taken")`; `update_unknown_id_is_not_found`; `delete_unknown_id_is_not_found` — `Err("template_not_found")`.
  - Pick rule: `summary_template_prefers_the_requested_id`; `summary_template_uses_the_remembered_id_when_none_requested`; `summary_template_falls_back_to_the_first_when_the_id_was_deleted` (both for requested and remembered); `summary_template_is_none_when_there_are_no_templates`; `summary_template_uses_the_first_when_nothing_is_remembered`.
- [ ] **Step 2:** `cd src-tauri && cargo test prompt_templates` — Expected: FAIL to compile (module missing).
- [ ] **Step 3:** Implement. Table: `prompt_templates (id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, prompt TEXT NOT NULL)`. Seed with `INSERT OR IGNORE` then `set_setting("prompt_templates_seeded", "1")`, both only when the setting is absent. Map the UNIQUE violation (`rusqlite::ErrorCode::ConstraintViolation`) to `template_name_taken`; zero affected rows to `template_not_found`. `summary_template`: list, then `requested.or(remembered)` looked up by id, else `first()`. The remembered value is parsed from `get_setting("summary_template_id")`; an unparsable value counts as absent. `remember_summary_template` writes the id with `set_setting`.
- [ ] **Step 4:** `cd src-tauri && cargo test` — Expected: all pass.
- [ ] **Step 5:** Commit `feat: store prompt templates with seeded defaults (#4)`.

### Task 3: Tauri commands

**Files:**
- Modify: `src-tauri/src/lib.rs` (`summarize_transcription`, four new commands, `invoke_handler` list)

**Interfaces:**
- Consumes: Task 1 `render`, `DEFAULT_SUMMARY_PROMPT`; Task 2 `Store` methods.
- Produces (frontend contract; Tauri maps `template_id` to `templateId`):
  - `summarize_transcription(id: i64, template_id: Option<i64>) -> Result<String, String>`
  - `list_prompt_templates() -> Result<PromptTemplateList, String>`, `#[derive(Serialize)] struct PromptTemplateList { templates: Vec<PromptTemplate>, selected_id: Option<i64> }` (`selected_id` = `summary_template(None)`'s id)
  - `create_prompt_template(name: String, prompt: String) -> Result<i64, String>`
  - `update_prompt_template(id: i64, name: String, prompt: String) -> Result<(), String>`
  - `delete_prompt_template(id: i64) -> Result<(), String>`

- [ ] **Step 1: Write the failing test** for the one piece of logic in `lib.rs`: extract `fn summary_prompt(template: Option<&PromptTemplate>, text: &str) -> String` (template's prompt or `DEFAULT_SUMMARY_PROMPT`, rendered). Tests: `summary_prompt_uses_the_template`, `summary_prompt_without_template_is_the_default`.
- [ ] **Step 2:** `cd src-tauri && cargo test summary_prompt` — Expected: FAIL (not found).
- [ ] **Step 3:** Implement `summary_prompt` and the commands. In `summarize_transcription`, read the text and the template under one lock, run the backend in `spawn_blocking` as today, and only after it returns `Ok` call `save_summary` and then, if a template was used, `remember_summary_template`. The CRUD commands lock the store and delegate.
- [ ] **Step 4:** `cd src-tauri && cargo test && cargo clippy -- -D warnings` — Expected: pass, no warnings.
- [ ] **Step 5:** Commit `feat: commands to manage and pick summary templates (#4)`.

### Task 4: Template management modal

**Files:**
- Create: `src/lib/promptTemplates.js`, `src/lib/promptTemplates.test.js`, `src/lib/PromptTemplates.svelte`
- Modify: `src/routes/+page.svelte` (header button after "IA"), `src/lib/i18n.js`

**Interfaces:**
- Consumes: Task 3 commands.
- Produces: `export const templatesVersion = writable(0)`, `export function templatesChanged()`, `export function templateErrorKey(error: unknown): string | null` (maps the four Task 2 codes to i18n keys `templateNameEmpty`, `templatePromptEmpty`, `templateNameTaken`, `templateNotFound`; anything else `null`).

- [ ] **Step 1: Write the failing tests** in `promptTemplates.test.js`: each of the four codes maps to its key; `"boom"`, `undefined` and `42` map to `null`; `templatesChanged()` increments `templatesVersion` (read with `get`).
- [ ] **Step 2:** `npm test -- promptTemplates` — Expected: FAIL (module missing).
- [ ] **Step 3:** Implement `promptTemplates.js`. Build `PromptTemplates.svelte` in `Glossary.svelte`'s style: list with edit/delete per row, a form with a name input and a textarea (hint `templatePlaceholderHint` explains `{transcript}`), save creates or updates, errors show `t(templateErrorKey(e))` or the raw error. After every successful save or delete, call `templatesChanged()`. Add a header button `t("promptTemplates")`. i18n keys, pt / en: `promptTemplates` "Templates" / "Templates"; `templateName` "Nome" / "Name"; `templatePrompt` "Prompt" / "Prompt"; `templatePlaceholderHint` "Use {transcript} onde o texto da transcrição deve entrar. Sem ele, o texto vai para o final." / "Use {transcript} where the transcription text goes. Without it, the text is added at the end."; `newTemplate` "Novo template" / "New template"; `templateNameEmpty` "Dê um nome ao template." / "Give the template a name."; `templatePromptEmpty` "Escreva o prompt." / "Write the prompt."; `templateNameTaken` "Já existe um template com esse nome." / "A template with that name already exists."; `templateNotFound` "Esse template não existe mais." / "That template no longer exists."; plus the edit/delete/save/cancel labels if the existing keys don't cover them.
- [ ] **Step 4:** `npm test && npm run check` — Expected: pass, 0 errors.
- [ ] **Step 5:** Commit `feat: manage prompt templates from the header (#4)`.

### Task 5: Template picker and redo in the transcription view

**Files:**
- Modify: `src/lib/TranscriptionView.svelte`, `src/lib/i18n.js`, `README.md` (feature line), `CLAUDE.md` (the AI summaries sentence mentions templates)

**Interfaces:**
- Consumes: Task 3 `list_prompt_templates`, `summarize_transcription({ id, templateId })`; Task 4 `templatesVersion`.

- [ ] **Step 1:** The view's logic is invoke wiring with no new pure function; the testable pieces were covered in Tasks 2–4. Add `redoSummary` ("Refazer resumo" / "Redo summary") to i18n.
- [ ] **Step 2:** In `TranscriptionView.svelte`: `$effect(() => { $templatesVersion; loadTemplates(); })` calls `list_prompt_templates` and sets `templates` and `selectedTemplateId` (keep the user's current pick if it still exists, else `selected_id`). Render a `<select>` before the summarize button only when `templates.length > 0`. Show the button always; label `summarizing` while running, else `redoSummary` when `summaryText` exists, else `summarize`. Pass `templateId: selectedTemplateId ?? null`. History stays unchanged (it sends no `templateId`).
- [ ] **Step 3:** `npm test && npm run check && cd src-tauri && cargo test` — Expected: all pass.
- [ ] **Step 4:** Update README and CLAUDE.md lines. Add the manual steps to the PR description, not to code.
- [ ] **Step 5:** Commit `feat: pick a template and redo a summary (#4)`.
