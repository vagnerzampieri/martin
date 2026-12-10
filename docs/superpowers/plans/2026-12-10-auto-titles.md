# Auto-generated Transcription Titles Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An opt-in setting that makes the chosen AI backend title every finished transcription in the background, plus a rename action in the transcription view.

**Architecture:** Pure title logic (prompt, cleaning) lives in `llm/title.rs`; the setting and a conditional title update live in a new store child module; `auto_title.rs` holds a testable `retitle` core that takes the LLM call as a closure, and a thin `spawn_auto_title` that runs it on a thread and emits `transcription://title`. The frontend adds a checkbox to the AI settings, a rename editor to the transcription view, and listens for the title event in the view and in History.

**Tech Stack:** Tauri 2, Rust (rusqlite), Svelte 5 runes, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-10-auto-titles-design.md`

## Global Constraints

- Setting key `auto_titles`, values `"1"` / `"0"`, missing row means **off**.
- Title prompt, exact text: `Crie um título curto, de no máximo 8 palavras, para esta transcrição, no mesmo idioma dela. Responda só com o título, sem aspas e sem ponto final.\n\n{transcript}`
- Prompt input: first **3000** `char`s of the text. Title cap: **80** `char`s. Minimum trimmed text to generate: **20** `char`s.
- Never generate when the setting is off or no backend is saved (`Choice.backend == None`), even if `resolve` would auto-pick one.
- Title replacement is conditional: `UPDATE … WHERE id = ? AND title = <title read before the AI call>`. A user rename always wins.
- Title failures are logged with `eprintln!("[martin] auto_title id={id}: …")` and never surface in the UI.
- Event `transcription://title`, payload `{ id: i64, title: String }`, emitted only when the title was replaced.
- Rename error code `title_empty` for a blank title; i18n key `titleEmpty`.
- Copy (pt / en): `autoTitles` "Gerar títulos automaticamente" / "Generate titles automatically"; `autoTitlesHint` "Ao terminar uma transcrição, o começo do texto vai para o backend escolhido acima. Com o Claude, ele sai do seu computador." / "When a transcription finishes, its beginning goes to the backend chosen above. With Claude, it leaves your computer."; `rename` "Renomear" / "Rename"; `titleEmpty` "O título não pode ficar vazio." / "The title can't be empty."
- Commits in English, no Co-Authored-By line. `cargo fmt`, `cargo clippy` clean; `npm run check` clean.

## Review Focus

1. **A user rename racing the AI** — the AI result must not overwrite it. Pinned by `retitle_keeps_a_title_renamed_during_the_call` (Task 3).
2. **Model answers with noise** (quotes, `Título:`, markdown, several lines, a 200-char paragraph, only whitespace) — the title must be clean or the date title kept. Pinned by the `clean_title_*` tests (Task 1) and `retitle_keeps_the_title_when_the_answer_is_blank` (Task 3).
3. **Accented text cut at 3000 chars** — must not panic on a char boundary. Pinned by `title_prompt_does_not_split_an_accented_char` (Task 1).
4. **Backend auto-picked when nothing was saved** — nothing may be sent. Pinned by `retitle_does_not_call_the_backend_without_a_saved_choice` (Task 3).
5. **The three completion points** (pending file, dictation slow path, dictation fast path) all trigger titling; an errored or cancelled job never does. Not unit-testable without an `AppHandle`; the reviewer checks the wiring in Task 3 by reading, and it goes on the release checklist.

---

### Task 1: Title prompt and answer cleaning

**Files:**
- Create: `src-tauri/src/llm/title.rs`
- Modify: `src-tauri/src/llm/mod.rs` (add `pub mod title;`)

**Interfaces:**
- Consumes: `crate::llm::prompt::render(template: &str, transcript: &str) -> String`
- Produces: `pub const TITLE_PROMPT: &str`, `pub fn title_prompt(text: &str) -> String`, `pub fn clean_title(raw: &str) -> Option<String>`

- [ ] **Step 1: Write the failing tests** in `title.rs`'s `#[cfg(test)] mod tests`:

```rust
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
    assert_eq!(clean_title("\"Orçamento de março.\"").as_deref(), Some("Orçamento de março"));
    assert_eq!(clean_title("“Revisão de contratos”").as_deref(), Some("Revisão de contratos"));
}

#[test]
fn clean_title_drops_a_label_and_markdown() {
    assert_eq!(clean_title("**Título:** Planejamento").as_deref(), Some("Planejamento"));
    assert_eq!(clean_title("# Title: Kickoff").as_deref(), Some("Kickoff"));
}

#[test]
fn clean_title_takes_the_first_non_blank_line() {
    assert_eq!(clean_title("\n\n  Reunião de equipe  \nExplicação extra").as_deref(), Some("Reunião de equipe"));
}

#[test]
fn clean_title_collapses_inner_whitespace() {
    assert_eq!(clean_title("Plano   de\tvendas").as_deref(), Some("Plano de vendas"));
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
```

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && cargo test llm::title`
Expected: compile error, `title_prompt` / `clean_title` not found.

- [ ] **Step 3: Implement** `TITLE_PROMPT` (exact text from Global Constraints, with `{transcript}`), `title_prompt` (take `text.chars().take(3000)`, then `render`), and `clean_title` following the spec's six cleaning steps in order. Strip label case-insensitively, and repeat the marker/quote stripping until stable so `**Título:** X` works.

- [ ] **Step 4: Run the tests**

Run: `cd src-tauri && cargo test llm::title`
Expected: 9 passed.

- [ ] **Step 5: Add the ignored real-model test** next to them:

```rust
#[test]
#[ignore = "needs a running Ollama with qwen2.5:1.5b"]
fn real_ollama_titles_portuguese() {
    let prompt = title_prompt("Alice disse que o orçamento fecha em março. Bob vai revisar os contratos.");
    let raw = crate::llm::ollama::complete(crate::llm::ollama::DEFAULT_BASE, "qwen2.5:1.5b", &prompt).unwrap();
    let title = clean_title(&raw).unwrap();
    println!("{title}");
    assert!(title.split_whitespace().count() <= 12);
}
```

- [ ] **Step 6: Commit**

```bash
git add src-tauri/src/llm/title.rs src-tauri/src/llm/mod.rs
git commit -m "feat: title prompt and answer cleaning for auto titles"
```

### Task 2: Store — setting and conditional title update

**Files:**
- Create: `src-tauri/src/db/store/titles.rs` (child module, same pattern as `prompt_templates.rs`: `impl Store { … }` plus its own tests and `create_temp_store`)
- Modify: `src-tauri/src/db/store.rs` (add `mod titles;` next to `mod prompt_templates;`)

**Interfaces:**
- Consumes: `Store::get_setting`, `Store::set_setting`, `Store::insert_partial`, `Store::update_title`, `Store::get`
- Produces: `Store::auto_titles_enabled(&self) -> Result<bool, String>`, `Store::set_auto_titles(&self, enabled: bool) -> Result<(), String>`, `Store::replace_title(&self, id: i64, from: &str, to: &str) -> Result<bool, String>`

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn auto_titles_are_off_by_default() {
    let (store, _f) = create_temp_store();
    assert!(!store.auto_titles_enabled().unwrap());
}

#[test]
fn auto_titles_setting_round_trips() {
    let (store, _f) = create_temp_store();
    store.set_auto_titles(true).unwrap();
    assert!(store.auto_titles_enabled().unwrap());
    store.set_auto_titles(false).unwrap();
    assert!(!store.auto_titles_enabled().unwrap());
}

#[test]
fn replace_title_changes_a_matching_title() {
    let (store, _f) = create_temp_store();
    let id = store.insert_partial("Reunião 10/12", "pt").unwrap();
    assert!(store.replace_title(id, "Reunião 10/12", "Orçamento de março").unwrap());
    assert_eq!(store.get(id).unwrap().title, "Orçamento de março");
}

#[test]
fn replace_title_leaves_a_renamed_title() {
    let (store, _f) = create_temp_store();
    let id = store.insert_partial("Reunião 10/12", "pt").unwrap();
    store.update_title(id, "Meu título").unwrap();
    assert!(!store.replace_title(id, "Reunião 10/12", "Orçamento de março").unwrap());
    assert_eq!(store.get(id).unwrap().title, "Meu título");
}

#[test]
fn replace_title_of_a_missing_transcription_changes_nothing() {
    let (store, _f) = create_temp_store();
    assert!(!store.replace_title(999, "a", "b").unwrap());
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && cargo test db::store::titles`
Expected: compile error, methods not found.

- [ ] **Step 3: Implement** the three methods. `replace_title` returns `affected == 1`; a missing id is `Ok(false)` (the transcription may have been deleted while the AI worked, which is not an error). Settings key constant `AUTO_TITLES_KEY = "auto_titles"`; any value other than `"1"` reads as off.

- [ ] **Step 4: Run the tests**

Run: `cd src-tauri && cargo test db::store::titles`
Expected: 5 passed.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/db/store/titles.rs src-tauri/src/db/store.rs
git commit -m "feat: auto titles setting and conditional title update in the store"
```

### Task 3: Background titling after a transcription completes

**Files:**
- Create: `src-tauri/src/auto_title.rs`
- Modify: `src-tauri/src/lib.rs` (`mod auto_title;`; rename `summarize_with_choice` to `complete_with_choice` and update its doc comment and caller; call `auto_title::spawn_auto_title` at the three completion points)
- Modify: `src-tauri/src/transcribe/job.rs` (`finish_job` returns `bool`: `true` only when the `Complete` branch saved and emitted `transcription://complete`)

**Interfaces:**
- Consumes: Task 1 `title_prompt`, `clean_title`; Task 2 `auto_titles_enabled`, `replace_title`; `llm::choice::{load, Choice}`; `crate::complete_with_choice(choice: &Choice, prompt: &str) -> Result<String, String>`
- Produces:
  - `pub const MIN_TITLE_TEXT_CHARS: usize = 20;`
  - `pub fn should_generate(enabled: bool, choice: &Choice, text: &str) -> bool`
  - `pub fn retitle(store: &Mutex<Store>, id: i64, complete: impl FnOnce(&Choice, &str) -> Result<String, String>) -> Result<Option<String>, String>` — `Some(title)` only when the title was replaced. Holds the store lock only to read and to write, never across `complete`.
  - `pub fn spawn_auto_title(app: tauri::AppHandle, id: i64)` — spawns a thread, takes the store from `app.state::<AppState>()`, calls `retitle` with `crate::complete_with_choice`, emits `transcription://title` `{ id, title }` on `Ok(Some(_))`, logs `Err` and a failed call.

- [ ] **Step 1: Write the failing tests** in `auto_title.rs`. Helper: a temp `Store` wrapped in `Mutex`, with one transcription titled `"Reunião 10/12"` whose text is `"Alice disse que o orçamento fecha em março."` (use `insert_partial` + `update_text` + `mark_complete`), `set_auto_titles(true)` and `choice::save(&store, "claude", None)`.

```rust
#[test]
fn should_generate_needs_the_setting_a_saved_backend_and_enough_text() {
    let chosen = Choice { backend: Some("ollama".into()), ollama_model: Some("m".into()) };
    let long = "a".repeat(20);
    assert!(should_generate(true, &chosen, &long));
    assert!(!should_generate(false, &chosen, &long));
    assert!(!should_generate(true, &Choice::default(), &long));
    assert!(!should_generate(true, &chosen, &format!("  {}  ", "a".repeat(19))));
}

#[test]
fn retitle_replaces_the_date_title() {
    let store = ready_store();
    let new = retitle(&store, id, |_, _| Ok("\"Orçamento de março.\"".into())).unwrap();
    assert_eq!(new.as_deref(), Some("Orçamento de março"));
    assert_eq!(title_of(&store, id), "Orçamento de março");
}

#[test]
fn retitle_does_not_call_the_backend_when_the_setting_is_off() { /* set_auto_titles(false); closure panics if called; result Ok(None) */ }

#[test]
fn retitle_does_not_call_the_backend_without_a_saved_choice() { /* store with the setting on but no choice::save; closure panics if called; Ok(None) */ }

#[test]
fn retitle_does_not_call_the_backend_for_short_text() { /* text "ok"; closure panics if called; Ok(None) */ }

#[test]
fn retitle_keeps_a_title_renamed_during_the_call() {
    let store = ready_store();
    let new = retitle(&store, id, |_, _| {
        store.lock().unwrap().update_title(id, "Meu título").unwrap();
        Ok("Orçamento de março".into())
    }).unwrap();
    assert_eq!(new, None);
    assert_eq!(title_of(&store, id), "Meu título");
}

#[test]
fn retitle_keeps_the_title_when_the_backend_fails() { /* closure Err("ollama_not_running"); Ok(None); title unchanged */ }

#[test]
fn retitle_keeps_the_title_when_the_answer_is_blank() { /* closure Ok("  \n"); Ok(None); title unchanged */ }

#[test]
fn retitle_sends_the_title_prompt() { /* closure asserts prompt == title_prompt(text) and choice.backend == Some("claude") */ }
```

The `retitle_keeps_a_title_renamed_during_the_call` test only passes if `retitle` released the lock before calling `complete`; that is the point of it.

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && cargo test auto_title`
Expected: compile error, module items not found.

- [ ] **Step 3: Implement `should_generate` and `retitle`.** A backend error is logged and becomes `Ok(None)`; store errors propagate as `Err`.

- [ ] **Step 4: Run the tests**

Run: `cd src-tauri && cargo test auto_title`
Expected: 9 passed.

- [ ] **Step 5: Wire it.** Rename `summarize_with_choice` to `complete_with_choice` (one caller, `summarize_transcription`). Make `finish_job` return `bool`. In `transcribe_pending_recording`'s and `stop_dictation`'s worker threads: `if finish_job(job, outcome, store_for_worker, app.clone()) { auto_title::spawn_auto_title(app, job_id) }` (clone `app` as needed). In `stop_dictation`'s fast path, call `auto_title::spawn_auto_title(app_handle.clone(), id)` after emitting `transcription://complete`. Add `spawn_auto_title`.

- [ ] **Step 6: Run the whole suite and lints**

Run: `cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check`
Expected: all pass, no warnings, no diff.

- [ ] **Step 7: Commit**

```bash
git add src-tauri/src/auto_title.rs src-tauri/src/lib.rs src-tauri/src/transcribe/job.rs
git commit -m "feat: title finished transcriptions in the background when enabled"
```

### Task 4: Commands — rename and the setting

**Files:**
- Modify: `src-tauri/src/lib.rs`

**Interfaces:**
- Consumes: Task 2 `auto_titles_enabled`, `set_auto_titles`; `Store::update_title`
- Produces (Tauri commands, registered in `generate_handler!`): `get_auto_titles() -> Result<bool, String>`, `set_auto_titles(enabled: bool) -> Result<(), String>`, `rename_transcription(id: i64, title: String) -> Result<String, String>`; helper `fn checked_title(title: &str) -> Result<String, String>`

- [ ] **Step 1: Write the failing tests** in `lib.rs`'s test module:

```rust
#[test]
fn checked_title_trims() {
    assert_eq!(checked_title("  Planejamento  ").unwrap(), "Planejamento");
}

#[test]
fn checked_title_rejects_blank() {
    assert_eq!(checked_title(" \t ").unwrap_err(), "title_empty");
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cd src-tauri && cargo test checked_title`
Expected: compile error, `checked_title` not found.

- [ ] **Step 3: Implement `checked_title` and the three commands.** `rename_transcription` saves the checked title with `update_title` and returns it.

- [ ] **Step 4: Run the suite**

Run: `cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings`
Expected: all pass, no warnings.

- [ ] **Step 5: Commit**

```bash
git add src-tauri/src/lib.rs
git commit -m "feat: commands to rename a transcription and toggle auto titles"
```

### Task 5: Frontend — setting, rename, live title, docs

**Files:**
- Create: `src/lib/titles.js`, `src/lib/titles.test.js`
- Modify: `src/lib/i18n.js`, `src/lib/AiSettings.svelte`, `src/lib/TranscriptionView.svelte`, `src/lib/History.svelte`, `README.md`, `CLAUDE.md`

**Interfaces:**
- Consumes: Task 4 commands; event `transcription://title` `{ id, title }`
- Produces: `applyTitle(list, { id, title })` returns a new array where the item with that id has the new title (other items are the same objects; a list without the id comes back equal); `titleErrorKey(error)` returns `"titleEmpty"` for `"title_empty"`, else `null`; `canSaveTitle(draft)` is `draft.trim() !== ""`.

- [ ] **Step 1: Write the failing tests** in `titles.test.js`:

```js
import { describe, it, expect } from "vitest";
import { applyTitle, titleErrorKey, canSaveTitle } from "./titles.js";

describe("applyTitle", () => {
    it("renames the matching item", () => {
        const list = [{ id: 1, title: "a" }, { id: 2, title: "b" }];
        const next = applyTitle(list, { id: 2, title: "Orçamento" });
        expect(next.map((t) => t.title)).toEqual(["a", "Orçamento"]);
        expect(next[0]).toBe(list[0]);
    });
    it("leaves a list without the id unchanged", () => {
        const list = [{ id: 1, title: "a" }];
        expect(applyTitle(list, { id: 9, title: "x" })).toEqual(list);
    });
});

describe("titleErrorKey", () => {
    it("maps title_empty", () => expect(titleErrorKey("title_empty")).toBe("titleEmpty"));
    it("is null for anything else", () => expect(titleErrorKey("boom")).toBeNull());
});

describe("canSaveTitle", () => {
    it("rejects blank drafts", () => expect(canSaveTitle("  ")).toBe(false));
    it("accepts text", () => expect(canSaveTitle(" x ")).toBe(true));
});
```

- [ ] **Step 2: Run them to see them fail**

Run: `npx vitest run src/lib/titles.test.js`
Expected: FAIL, cannot resolve `./titles.js`.

- [ ] **Step 3: Implement `titles.js`.**

- [ ] **Step 4: Run them**

Run: `npx vitest run src/lib/titles.test.js`
Expected: 6 passed.

- [ ] **Step 5: UI.**
  - `i18n.js`: add the keys from Global Constraints in `pt` and `en` (`autoTitles`, `autoTitlesHint`, `rename`, `titleEmpty`; add `cancel` "Cancelar" / "Cancel" if no such key exists; reuse `aiSave` for the Save label).
  - `AiSettings.svelte`: `autoTitles` state loaded with `invoke("get_auto_titles")` in `onMount`; a checkbox with the hint under it, shown once status loads; `save()` calls `set_auto_titles({ enabled: autoTitles })` after `set_ai_backend`.
  - `TranscriptionView.svelte`: `localTitle` (`null` at start) and `shownTitle = localTitle ?? transcription.title`; the `<h2>` shows `shownTitle` with a "Renomear" button; editing shows an input (prefilled, focused) with Save (disabled unless `canSaveTitle`) and Cancel; Enter saves, Escape cancels; save calls `rename_transcription` and sets `localTitle` to the returned title; errors go to `error` via `titleErrorKey`. `listen("transcription://title")` in `onMount` (unlisten on destroy) sets `localTitle` when the id matches, without touching an open draft. `ExportMenu` gets `title: shownTitle`.
  - `History.svelte`: `listen("transcription://title")` and `transcriptions = applyTitle(transcriptions, event.payload)`; unlisten on destroy.

- [ ] **Step 6: Docs.** README: one paragraph on auto titles (opt-in, what is sent, rename). CLAUDE.md project section: one sentence that titles can be generated by the chosen backend when the user turns it on (`auto_title.rs`).

- [ ] **Step 7: Run everything**

Run: `npm test && npm run check && cd src-tauri && cargo test`
Expected: all pass, 0 check errors.

- [ ] **Step 8: Commit**

```bash
git add src/lib src/routes README.md CLAUDE.md
git commit -m "feat: auto titles setting, rename and live title updates in the UI"
```
