# Local LLM via Ollama Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the user summarize transcriptions with a local Ollama model or the Claude CLI, chosen explicitly in an AI settings modal, with clear feedback when the chosen backend is unavailable and a refusal (not silent truncation) when the transcript does not fit the model.

**Architecture:** `summarize.rs` becomes a `llm/` module: `LlmBackend` enum (`ClaudeCli`, `Ollama { model }`) with `complete`, a blocking Ollama HTTP client sized per request, and a pure resolver that turns the saved choice plus what is installed into Ready / NeedsChoice / Unavailable. Tauri exposes `ai_status` and `set_ai_backend`; `summarize_transcription` goes through the resolver. The frontend replaces `check_claude_cli` with `ai_status` and gains `AiSettings.svelte`.

**Tech Stack:** Rust (reqwest 0.12 blocking + rustls, serde_json, rusqlite), Tauri 2, Svelte 5 runes, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-10-local-llm-ollama-design.md`

## Global Constraints

- No new crates or npm packages. HTTP via the existing `reqwest::blocking`; JSON via `serde_json` (reqwest's `json` feature is not enabled — serialize/parse by hand).
- Ollama base URL in production: `http://127.0.0.1:11434`. The client takes the base as a parameter so tests can point at a fake server.
- Every Ollama client is built with `.no_proxy()` (localhost must never go through `HTTP_PROXY`).
- Timeouts: `/api/tags` and `/api/show` 1 s; `/api/chat` 15 min.
- `/api/chat` body: `{"model", "messages":[{"role":"user","content":prompt}], "stream": false, "options": {"num_ctx": N}}`; answer at `message.content`; on non-2xx return an error containing Ollama's `error` field.
- Context sizing: estimate = `prompt.chars().count() / 3 + 1024`, rounded up to a multiple of 1024, minimum 4096. Ceiling = model `context_length` from `/api/show` (`model_info["<general.architecture>.context_length"]`) or 32768 when unknown. Estimate > ceiling → error, never a capped request.
- Never switch backends silently; a chosen backend that is unavailable is an error/disabled button, not a fallback.
- Settings keys: `ai_backend` (`"claude"` | `"ollama"`), `ollama_model`.
- Reason codes (Rust → JS, snake_case strings): `claude_missing`, `ollama_not_running`, `model_missing`, `no_backend`.
- Rust: `cargo fmt`, `cargo clippy` clean; functions under ~20 lines; no `.unwrap()` in production code.
- Commits in English, no Co-Authored-By line. UI strings in pt and en in `src/lib/i18n.js`.

## Review Focus

- Ollama running with **zero models** installed: not chosen → behaves as if Ollama is absent; chosen `ollama` → `model_missing`. (Pinned in Task 4.)
- Saved `ollama_model` that was later removed with `ollama rm`: `model_missing`, not a chat call that fails with an opaque 404. (Pinned in Task 4.)
- Ollama answers chat with HTTP 404/500 and `{"error": "..."}`: the user sees Ollama's message, not "expected value at line 1". (Pinned in Task 2.)
- `/api/show` without `model_info` or without the `<arch>.context_length` key: ceiling falls back to 32768, no panic. (Pinned in Task 2.)
- `HTTP_PROXY` set in the environment: requests to 127.0.0.1 still go direct (`.no_proxy()`); reviewed by reading, not tested.

---

### Task 1: Move the Claude CLI code into `llm/` behind `LlmBackend`

Pure move plus a one-variant enum; behavior unchanged.

**Files:**
- Create: `src-tauri/src/llm/mod.rs`, `src-tauri/src/llm/claude_cli.rs`
- Delete: `src-tauri/src/summarize.rs`
- Modify: `src-tauri/src/lib.rs` (`mod summarize;` → `mod llm;`, the `use summarize::…` line, `summarize_transcription`)

**Interfaces:**
- Produces: `llm::claude_cli::{is_available() -> bool, complete(prompt: &str) -> Result<String, String>}` (renamed from `is_claude_cli_available` / `call_claude_cli`); `llm::build_prompt(text: &str) -> String` (unchanged body); `pub enum llm::LlmBackend { ClaudeCli }` with `pub fn complete(&self, prompt: &str) -> Result<String, String>`.

- [ ] **Step 1:** `git mv src-tauri/src/summarize.rs src-tauri/src/llm/claude_cli.rs`; move `build_prompt` and its two tests into `llm/mod.rs`; rename the two public functions as above; `mod.rs` declares `pub mod claude_cli;` and the enum. `#[derive(Debug, Clone, PartialEq, Eq)]` on the enum (later tasks compare it in tests).
- [ ] **Step 2:** In `lib.rs`, `check_claude_cli` calls `llm::claude_cli::is_available()`; `summarize_transcription` calls `LlmBackend::ClaudeCli.complete(&prompt)` inside the existing `spawn_blocking`.
- [ ] **Step 3:** Run `cd src-tauri && cargo test 2>&1 | tail -3 && cargo clippy --all-targets 2>&1 | tail -2`. Expected: same pass count as before the move (256 passed, 2 ignored), clippy clean.
- [ ] **Step 4:** Commit `refactor: move the Claude CLI summary code into an llm module (#7)`.

### Task 2: Ollama HTTP client and context sizing

**Files:**
- Create: `src-tauri/src/llm/ollama.rs` (with `#[cfg(test)] mod tests` and a fake server helper inside it)
- Modify: `src-tauri/src/llm/mod.rs` (`pub mod ollama;`)

**Interfaces:**
- Produces (all in `llm::ollama`):
  - `pub const DEFAULT_BASE: &str = "http://127.0.0.1:11434";`
  - `pub const UNKNOWN_CONTEXT_CEILING: u32 = 32768;`
  - `pub fn list_models(base: &str) -> Option<Vec<String>>` — `None` when unreachable or the body is not the expected shape; names from `models[].name` in response order.
  - `pub fn context_length(base: &str, model: &str) -> Option<u32>`
  - `pub fn context_window(prompt: &str, ceiling: u32) -> Result<u32, String>`
  - `pub fn chat(base: &str, model: &str, prompt: &str, num_ctx: u32) -> Result<String, String>`

The fake server: bind `127.0.0.1:0`, spawn a thread that accepts one connection, reads headers until `\r\n\r\n` then `Content-Length` bytes, sends back a canned status line + JSON body with `Content-Length` and `Connection: close`, and hands the request (first line + body) back through an `mpsc` channel. Signature suggestion: `fn serve_once(status: u16, body: &str) -> (String /* base url */, Receiver<(String, String)>)`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn context_window_has_a_floor_of_4096() { assert_eq!(context_window("short", 32768), Ok(4096)); }
#[test] fn context_window_rounds_up_to_1024() {
    let prompt = "a".repeat(3 * 5000);            // 5000 + 1024 = 6024 → 6144
    assert_eq!(context_window(&prompt, 32768), Ok(6144));
}
#[test] fn context_window_counts_chars_not_bytes() {
    let prompt = "ç".repeat(3 * 5000);            // 2 bytes each; must still be 6144
    assert_eq!(context_window(&prompt, 32768), Ok(6144));
}
#[test] fn context_window_refuses_above_the_ceiling() {
    let prompt = "a".repeat(3 * 40000);
    assert!(context_window(&prompt, 32768).is_err());
}
#[test] fn context_window_accepts_exactly_the_ceiling() {
    let prompt = "a".repeat(3 * (8192 - 1024));   // → 8192
    assert_eq!(context_window(&prompt, 8192), Ok(8192));
}
#[test] fn list_models_returns_names_in_order() { /* serve_once(200, r#"{"models":[{"name":"qwen2.5:1.5b"},{"name":"llama3.2"}]}"#); request line starts "GET /api/tags" */ }
#[test] fn list_models_is_none_when_nothing_listens() { /* bind a port, drop the listener, call → None */ }
#[test] fn context_length_reads_the_architecture_key() { /* body {"model_info":{"general.architecture":"qwen2","qwen2.context_length":32768}} → Some(32768); request "POST /api/show", body has "model":"qwen2.5:1.5b" */ }
#[test] fn context_length_is_none_without_model_info() { /* body {} → None */ }
#[test] fn chat_sends_num_ctx_and_returns_the_content() {
    /* body {"message":{"role":"assistant","content":"  resumo  "},"done":true} → Ok("resumo") (trimmed);
       request "POST /api/chat"; parsed request JSON has stream == false, options.num_ctx == 6144,
       messages[0].role == "user", messages[0].content == prompt */
}
#[test] fn chat_surfaces_the_ollama_error_message() {
    /* serve_once(404, r#"{"error":"model 'x' not found"}"#) → Err containing "model 'x' not found" */
}
```

- [ ] **Step 2:** Run `cd src-tauri && cargo test llm::ollama 2>&1 | tail -5`. Expected: compile errors for the missing functions.
- [ ] **Step 3:** Implement the six items. One private `fn client(timeout: Duration) -> Result<reqwest::blocking::Client, String>` with `.no_proxy()`. `context_window` returns an English error naming both numbers, e.g. "Transcription is too long for this model (needs about {n} tokens, the model allows {ceiling})".
- [ ] **Step 4:** Run `cd src-tauri && cargo test llm::ollama 2>&1 | tail -5`. Expected: 11 passed.
- [ ] **Step 5:** Commit `feat: add an Ollama HTTP client with per-request context sizing (#7)`.

### Task 3: `LlmBackend::Ollama`

**Files:**
- Modify: `src-tauri/src/llm/mod.rs`, `src-tauri/src/llm/ollama.rs`

**Interfaces:**
- Consumes: Task 2's functions.
- Produces: `LlmBackend::Ollama { model: String }`; `pub fn ollama::complete(base: &str, model: &str, prompt: &str) -> Result<String, String>` — ceiling = `context_length(base, model).unwrap_or(UNKNOWN_CONTEXT_CEILING)`, then `context_window`, then `chat`. `LlmBackend::complete` dispatches with `DEFAULT_BASE`.

The fake server from Task 2 must now answer two requests in sequence (show, then chat); extend it to take a list of canned responses, e.g. `serve(responses: Vec<(u16, String)>)`, accepting one connection per response.

- [ ] **Step 1: Write the failing tests** (in `ollama.rs` tests)

```rust
#[test] fn complete_uses_the_model_ceiling_and_sends_the_estimate() {
    /* show → qwen2 context_length 32768; chat → content "ok". Assert Ok("ok") and chat request num_ctx == 4096 for a short prompt */
}
#[test] fn complete_refuses_without_calling_chat_when_too_long() {
    /* show → context_length 4096; prompt of 3*8000 chars → Err; the server received exactly one request (show) */
}
#[test] fn complete_falls_back_to_32768_when_show_has_no_length() {
    /* show → {}; prompt of 3*20000 chars (needs 21504) → chat called with num_ctx 21504 */
}
```

- [ ] **Step 2:** Run `cd src-tauri && cargo test llm::ollama::tests::complete 2>&1 | tail -5`. Expected: FAIL (no `complete`).
- [ ] **Step 3:** Implement `ollama::complete` and the enum variant/dispatch.
- [ ] **Step 4:** Run `cd src-tauri && cargo test llm 2>&1 | tail -3`. Expected: all llm tests pass.
- [ ] **Step 5:** Commit `feat: summarize through Ollama with a refusal instead of truncation (#7)`.

### Task 4: Backend choice and availability resolver

**Files:**
- Create: `src-tauri/src/llm/choice.rs`
- Modify: `src-tauri/src/llm/mod.rs` (`pub mod choice;`)

**Interfaces:**
- Consumes: `LlmBackend`.
- Produces (in `llm::choice`):
  - `pub const BACKEND_KEY: &str = "ai_backend"; pub const OLLAMA_MODEL_KEY: &str = "ollama_model";`
  - `#[derive(Debug, Clone, Default, PartialEq, Eq)] pub struct Choice { pub backend: Option<String>, pub ollama_model: Option<String> }`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct Availability { pub claude: bool, pub ollama_models: Option<Vec<String>> }` (`None` = Ollama not running)
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum Reason { ClaudeMissing, OllamaNotRunning, ModelMissing, NoBackend }` with `pub fn code(self) -> &'static str` returning the Global Constraints codes.
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub enum Resolution { Ready(LlmBackend), NeedsChoice, Unavailable(Reason) }`
  - `pub fn resolve(choice: &Choice, available: &Availability) -> Resolution`
  - `pub fn validate(backend: &str, ollama_model: Option<&str>) -> Result<(), String>` — `claude` with any model OK; `ollama` needs a non-empty model; anything else is an error.
  - `pub fn load(store: &Store) -> Result<Choice, String>` and `pub fn save(store: &Store, backend: &str, ollama_model: Option<&str>) -> Result<(), String>` (`save` calls `validate` first; for `claude` it leaves any saved model untouched).

- [ ] **Step 1: Write the failing tests** (helper `fn avail(claude: bool, models: Option<&[&str]>) -> Availability`, `fn chose(b: Option<&str>, m: Option<&str>) -> Choice`)

```rust
chosen_claude_ready_when_installed            → resolve(chose(Some("claude"),None), avail(true,None)) == Ready(LlmBackend::ClaudeCli)
chosen_claude_unavailable_when_missing         → avail(false, Some(&["m"])) == Unavailable(ClaudeMissing)   // no fallback to Ollama
chosen_ollama_not_running                      → avail(true, None) == Unavailable(OllamaNotRunning)          // no fallback to Claude
chosen_ollama_model_removed                    → chose(Some("ollama"),Some("gone")), avail(false,Some(&["m"])) == Unavailable(ModelMissing)
chosen_ollama_with_no_models                   → chose(Some("ollama"),Some("m")), avail(false,Some(&[])) == Unavailable(ModelMissing)
chosen_ollama_ready                            → chose(Some("ollama"),Some("m")), avail(false,Some(&["x","m"])) == Ready(Ollama{model:"m"})
unchosen_only_claude                           → chose(None,None), avail(true,None) == Ready(ClaudeCli)
unchosen_only_ollama_uses_first_model          → avail(false,Some(&["a","b"])) == Ready(Ollama{model:"a"})
unchosen_ollama_without_models_counts_as_absent→ avail(true,Some(&[])) == Ready(ClaudeCli); avail(false,Some(&[])) == Unavailable(NoBackend)
unchosen_both_needs_choice                     → avail(true,Some(&["a"])) == NeedsChoice
unchosen_neither                               → avail(false,None) == Unavailable(NoBackend)
reason_codes                                   → ClaudeMissing.code()=="claude_missing", OllamaNotRunning→"ollama_not_running", ModelMissing→"model_missing", NoBackend→"no_backend"
validate_rules                                 → validate("claude",None) ok; validate("ollama",Some("m")) ok; validate("ollama",None) err; validate("ollama",Some("")) err; validate("gpt",None) err
save_then_load_round_trips                     → tempfile Store; load == Choice::default(); save("ollama",Some("m")); load == {Some("ollama"),Some("m")}; save("claude",None); load == {Some("claude"),Some("m")}
save_rejects_invalid_and_writes_nothing        → save("ollama",None) is Err; load == Choice::default()
```

An unknown saved `ai_backend` value (hand-edited DB) resolves as if nothing were chosen — add `unknown_saved_backend_is_treated_as_unchosen`.

- [ ] **Step 2:** Run `cd src-tauri && cargo test llm::choice 2>&1 | tail -5`. Expected: compile errors.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Run `cd src-tauri && cargo test llm::choice 2>&1 | tail -5`. Expected: 16 passed.
- [ ] **Step 5:** Commit `feat: resolve the AI backend from the user's choice and what is installed (#7)`.

### Task 5: Tauri commands

**Files:**
- Modify: `src-tauri/src/lib.rs` (replace `check_claude_cli`; add `ai_status`, `set_ai_backend`; rewrite `summarize_transcription`; update `generate_handler!`)
- Modify: `src-tauri/src/llm/choice.rs` (status assembly + tests)

**Interfaces:**
- Consumes: Tasks 1–4.
- Produces:
  - `#[derive(Debug, Serialize, PartialEq)] pub struct AiStatus { claude_available: bool, ollama_running: bool, ollama_models: Vec<String>, backend: Option<String>, ollama_model: Option<String>, resolution: &'static str /* "ready" | "needs_choice" | "unavailable" */, reason: Option<&'static str> }` in `llm::choice`, built by `pub fn status(choice: &Choice, available: &Availability) -> AiStatus` (uses `resolve`).
  - `pub fn detect() -> Availability` in `llm::choice` — `claude_cli::is_available()` + `ollama::list_models(DEFAULT_BASE)`. Not unit-tested (real I/O).
  - Commands: `async fn ai_status(state) -> Result<AiStatus, String>`; `fn set_ai_backend(state, backend: String, ollama_model: Option<String>) -> Result<(), String>`; `summarize_transcription(state, id)` unchanged signature.
  - `summarize_transcription`: load choice (lock, read, release), then in `spawn_blocking`: `detect()`, `resolve`; `Ready(b)` → `b.complete(&prompt)`; otherwise `Err(reason code or "needs_choice")`. Save and return as today. `detect()` and `list_models` use `reqwest::blocking`, so they must run inside `spawn_blocking`, never directly in an async command.

- [ ] **Step 1: Write the failing tests** (in `choice.rs`)

```rust
status_ready_has_no_reason       → status(chose(Some("claude"),None), avail(true,Some(&["m"]))) == AiStatus{claude_available:true, ollama_running:true, ollama_models:vec!["m"], backend:Some("claude"), ollama_model:None, resolution:"ready", reason:None}
status_unavailable_carries_code  → avail(false,None), unchosen → resolution "unavailable", reason Some("no_backend"), ollama_running false, ollama_models []
status_needs_choice              → resolution "needs_choice", reason None
```

- [ ] **Step 2:** Run `cd src-tauri && cargo test llm::choice::tests::status 2>&1 | tail -5`. Expected: compile errors.
- [ ] **Step 3:** Implement `status`, `detect`, the three commands; remove `check_claude_cli` from `lib.rs` and the handler list.
- [ ] **Step 4:** Run `cd src-tauri && cargo test 2>&1 | tail -3 && cargo clippy --all-targets 2>&1 | tail -2 && cargo fmt --check`. Expected: all pass, clippy and fmt clean.
- [ ] **Step 5:** Commit `feat: expose AI backend status and choice as Tauri commands (#7)`.

### Task 6: Frontend — status helper, AI settings modal, summary buttons

**Files:**
- Create: `src/lib/aiStatus.js`, `src/lib/aiStatus.test.js`, `src/lib/AiSettings.svelte`
- Modify: `src/lib/i18n.js`, `src/lib/History.svelte`, `src/lib/TranscriptionView.svelte`, `src/routes/+page.svelte`

**Interfaces:**
- Consumes: `ai_status` → `AiStatus` JSON (snake_case keys as in Task 5); `set_ai_backend({ backend, ollamaModel })` (Tauri maps camelCase args to `ollama_model`).
- Produces: `export function summaryButton(status)` in `aiStatus.js` returning `{ action: "summarize" | "choose" | "disabled", reasonKey: string | null }`; `null` status (not loaded yet / invoke failed) → `{ action: "disabled", reasonKey: null }`.

i18n keys (pt / en):
| key | pt | en |
|---|---|---|
| `aiSettings` | IA | AI |
| `aiSettingsTitle` | Backend de IA | AI backend |
| `aiClaude` | Claude CLI (nuvem) | Claude CLI (cloud) |
| `aiOllama` | Ollama (local, offline) | Ollama (local, offline) |
| `aiModel` | Modelo | Model |
| `aiNotInstalled` | não encontrado | not found |
| `aiOllamaHint` | Inicie com `ollama serve` e baixe um modelo com `ollama pull <modelo>`. | Start it with `ollama serve` and get a model with `ollama pull <model>`. |
| `aiSave` | Salvar | Save |
| `aiChooseFirst` | Escolha o backend de IA | Choose the AI backend |
| `aiReason_claude_missing` | Claude CLI não encontrado | Claude CLI not found |
| `aiReason_ollama_not_running` | Ollama não está rodando | Ollama is not running |
| `aiReason_model_missing` | O modelo escolhido não está instalado no Ollama | The chosen model is not installed in Ollama |
| `aiReason_no_backend` | Nenhum backend de IA disponível: instale o Ollama ou o Claude CLI | No AI backend available: install Ollama or the Claude CLI |

Remove `claudeNotAvailable` (pt and en) once nothing references it.

- [ ] **Step 1: Write the failing tests** (`aiStatus.test.js`)

```js
summaryButton(null)                                                     → { action: "disabled", reasonKey: null }
summaryButton({ resolution: "ready", reason: null })                    → { action: "summarize", reasonKey: null }
summaryButton({ resolution: "needs_choice", reason: null })             → { action: "choose", reasonKey: "aiChooseFirst" }
summaryButton({ resolution: "unavailable", reason: "ollama_not_running" }) → { action: "disabled", reasonKey: "aiReason_ollama_not_running" }
summaryButton({ resolution: "unavailable", reason: "no_backend" })      → { action: "disabled", reasonKey: "aiReason_no_backend" }
every aiReason_* key used above exists in both translations (import the translations or check t(key) !== key)
```

If `i18n.js` does not export the translations object, export it (`export { translations }`) for that last test.

- [ ] **Step 2:** Run `npm test -- aiStatus 2>&1 | tail -5`. Expected: FAIL (module missing).
- [ ] **Step 3:** Implement `aiStatus.js` and the i18n keys.
- [ ] **Step 4:** Run `npm test -- aiStatus 2>&1 | tail -5`. Expected: PASS.
- [ ] **Step 5:** `AiSettings.svelte` — props `{ onClose }`; same overlay/dialog/Escape/focus-restore pattern as `Glossary.svelte`. On mount `invoke("ai_status")`. Two radio options (Claude / Ollama), each with `aiNotInstalled` when unavailable (Claude: `!claude_available`; Ollama: `!ollama_running || ollama_models.length === 0`) but still selectable. Initial selection: saved `backend`, else the first available. When Ollama is selected and has models, a `<select>` of `ollama_models`, initial value saved `ollama_model` if present in the list, else the first. When Ollama is selected and not usable, show `aiOllamaHint`. Save calls `set_ai_backend` then `onClose()`; Save is disabled when Ollama is selected without a model. Errors shown inline like Glossary.
- [ ] **Step 6:** Wire it up:
  - `+page.svelte`: `showAiSettings` state, header button `t("aiSettings")` after Glossary, renders `<AiSettings onClose=…>`. Closing does not need to notify other views: History/TranscriptionView refresh their own status (below).
  - `History.svelte` and `TranscriptionView.svelte`: replace the `check_claude_cli` call with `aiStatus = await invoke("ai_status")` (on failure `null` + `console.error`). Derive `button = summaryButton(aiStatus)`. `summarize` action → existing summarize; `choose` → local `showAiSettings = true` and render `<AiSettings onClose={…}>` that closes and re-invokes `ai_status`; `disabled` → disabled button with `title={button.reasonKey ? t(button.reasonKey) : ""}`. TranscriptionView today hides the button when Claude is missing; now it always shows it (disabled with the reason) while there is no summary, so the user learns why.
- [ ] **Step 7:** Run `npm run check 2>&1 | tail -3 && npm test 2>&1 | tail -4`. Expected: 0 errors, 0 warnings; all tests pass.
- [ ] **Step 8:** Commit `feat: AI settings modal and backend-aware summary buttons (#7)`.

### Task 7: Real-Ollama check and docs

**Files:**
- Modify: `src-tauri/src/llm/ollama.rs` (one `#[ignore]` test), `README.md`, `CLAUDE.md`

- [ ] **Step 1:** Add `#[test] #[ignore = "needs a running Ollama with qwen2.5:1.5b"] fn real_ollama_summarizes_portuguese()` — `complete(DEFAULT_BASE, "qwen2.5:1.5b", &crate::llm::build_prompt("Alice disse que o orçamento fecha em março. Bob vai revisar os contratos."))` is `Ok` and non-empty.
- [ ] **Step 2:** Run `cd src-tauri && cargo test real_ollama -- --ignored 2>&1 | tail -4`. Expected: 1 passed (Ollama is running on the dev machine). Record the duration in the ledger.
- [ ] **Step 3:** README: the "AI summary" feature line mentions Ollama (local, offline) or Claude CLI, chosen in the AI settings; the file tree replaces `summarize.rs` with `llm/` (`claude_cli.rs`, `ollama.rs`, `choice.rs`). CLAUDE.md "Project" paragraph: summaries go through Ollama (local) or the Claude CLI, chosen by the user.
- [ ] **Step 4:** Run `cd src-tauri && cargo test 2>&1 | tail -3` and `npm test 2>&1 | tail -3`. Expected: all pass.
- [ ] **Step 5:** Commit `docs: document the Ollama backend (#7)`.
