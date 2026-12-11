# Chat with a transcription Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let the user ask free-form questions about a transcription, answered by the chosen AI backend, with the conversation stored per transcription.

**Architecture:** A pure renderer builds one prompt per question (instructions + transcript first, stored exchanges, new question last) and the existing `LlmBackend` sends it. Ollama gets a chat-specific context size that depends on the transcript so its prefix cache survives a growing conversation; the Claude CLI receives prompts on stdin. Exchanges live in a new `chat_messages` table; a new Svelte panel in the transcription view lists, asks and clears.

**Tech Stack:** Rust (Tauri 2, rusqlite, reqwest blocking, serde), Svelte 5 runes, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-11-transcription-chat-design.md`

## Global Constraints

- No new crates or npm packages.
- Never log transcript, question, answer or prompt text: ids, sizes and durations only (`log` macros, never `eprintln!`).
- A question is stored only together with its answer, in one transaction; on any error nothing is stored.
- Prompt copy, verbatim: `Você vai responder perguntas sobre a transcrição abaixo. Use apenas o que está na transcrição; quando a resposta não estiver nela, diga isso. Responda no mesmo idioma da pergunta.`
- Error codes returned to the frontend: `empty_question`, `empty_transcript`, `empty_answer`, plus the existing `needs_choice`, `claude_missing`, `ollama_not_running`, `model_missing`, `no_backend`.
- Chat window step: `8192` tokens of history headroom; `keep_alive` `"30m"`.
- UI strings in `src/lib/i18n.js`, both `pt` and `en`.
- `cargo fmt`, `cargo clippy` clean; commits in English, no Co-Authored-By line.

## Review Focus

1. Leaving the transcription view while a question is pending: the answer is saved anyway and shows on the next visit; reopening must not show a duplicate or a stuck "Pensando…".
2. A transcription deleted while its question is pending: no orphan rows, no crash (Task 2 test).
3. A prompt larger than 128 KiB through the Claude CLI: answered, not "argument list too long" (Task 1 test).
4. A conversation growing past a few exchanges on Ollama keeps the same `num_ctx` until the 8,192-token headroom is used (Task 4 tests).
5. A backend error message that could echo prompt text into `martin.log` (Task 5 check).

---

### Task 1: Claude CLI reads the prompt from stdin

**Files:**
- Modify: `src-tauri/src/llm/claude_cli.rs`

**Interfaces:**
- Produces: `claude_cli::complete(prompt: &str) -> Result<String, String>` unchanged in signature; now delegates to `fn run(program: &OsStr, prompt: &str) -> Result<String, String>` which spawns `program -p`, writes the prompt to stdin from a separate thread (so a large prompt cannot deadlock against stdout), and returns trimmed stdout.

- [ ] **Step 1: Write the failing test** (unix-only module, uses a fake CLI that echoes stdin)

```rust
#[test]
fn a_prompt_larger_than_an_argument_reaches_the_cli_on_stdin() {
    let dir = tempfile::tempdir().unwrap();
    let fake = dir.path().join("fake-claude");
    std::fs::write(&fake, "#!/bin/sh\ncat\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let prompt = "- ".to_string() + &"a".repeat(200_000);
    assert_eq!(run(fake.as_os_str(), &prompt), Ok(prompt.trim().to_string()));
}

#[test]
fn a_failing_cli_reports_its_stderr() {
    // script: echo boom >&2; exit 1
    // assert error contains "boom"
}
```

- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib claude_cli` — Expected: FAIL, `run` not found.
- [ ] **Step 3: Implement `run` and make `complete` call `run(OsStr::new("claude"), prompt)`.** Remove `prompt_args` and its test module (the prompt is no longer an argument).
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib claude_cli` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: send prompts to the Claude CLI on stdin (#6)`

### Task 2: Chat storage

**Files:**
- Create: `src-tauri/src/db/store/chat.rs`
- Modify: `src-tauri/src/db/store.rs` (declare module, call `chat::ensure_table(&conn)?` in `Store::new` after `prompt_templates::ensure_table`)

**Interfaces:**
- Produces:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)] #[serde(rename_all = "lowercase")] pub enum ChatRole { User, Assistant }`
  - `#[derive(Debug, Clone, PartialEq, Serialize)] #[serde(rename_all = "camelCase")] pub struct ChatMessage { pub id: i64, pub role: ChatRole, pub content: String, pub created_at: String }`
  - `Store::list_chat(&self, transcription_id: i64) -> Result<Vec<ChatMessage>, String>` ordered by `id`
  - `Store::save_chat_exchange(&self, transcription_id: i64, question: &str, answer: &str) -> Result<(ChatMessage, ChatMessage), String>`
  - `Store::clear_chat(&self, transcription_id: i64) -> Result<(), String>`
- Table and index exactly as in the spec's Storage section.

- [ ] **Step 1: Write the failing tests** (`create_temp_store` helper as in `titles.rs`)
  - `a_new_transcription_has_no_chat` — `list_chat(id)` is empty.
  - `a_saved_exchange_lists_question_then_answer` — roles `[User, Assistant]`, contents as given, the returned pair equals the listed rows.
  - `exchanges_list_in_the_order_they_were_saved`.
  - `chats_are_kept_per_transcription` — two transcriptions, each lists only its own.
  - `clear_chat_removes_only_that_transcriptions_messages`; clearing an empty chat is `Ok`.
  - `deleting_the_transcription_deletes_its_chat` — `store.delete(id)`, then a raw `SELECT COUNT(*) FROM chat_messages` is 0.
  - `saving_for_a_missing_transcription_fails_and_stores_nothing` — `save_chat_exchange(9999, …)` is `Err`, count is 0.
  - `chat_table_creation_is_idempotent` — opening the same file twice with `Store::new` works.
- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib store::chat` — Expected: FAIL to compile (module missing).
- [ ] **Step 3: Implement.** Use `unchecked_transaction` like `complete_with_segments`; read each inserted row back (or build it from `last_insert_rowid` plus a `SELECT created_at`).
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib store::chat` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: store chat messages per transcription (#6)`

### Task 3: Chat prompt rendering

**Files:**
- Create: `src-tauri/src/llm/chat.rs`; Modify: `src-tauri/src/llm/mod.rs` (`pub mod chat;`)

**Interfaces:**
- Consumes: `ChatMessage`, `ChatRole` (Task 2).
- Produces:
  - `pub const CHAT_INSTRUCTIONS: &str` = the Global Constraints copy.
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct ChatPrompt { pub text: String, pub fixed_chars: usize }` — `fixed_chars` is the char count of the part that never changes between questions (instructions + transcript block).
  - `pub fn render_chat_prompt(transcript: &str, history: &[ChatMessage], question: &str) -> ChatPrompt`

Layout: fixed part `"{CHAT_INSTRUCTIONS}\n\nTranscrição:\n{transcript}\n\n"`; then per message, user `"Pergunta: {content}\n"`, assistant `"Resposta: {content}\n\n"`; then `"Pergunta: {question}\nResposta:"`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn first_question_renders_instructions_transcript_and_question() {
    let prompt = render_chat_prompt("Alice falou.", &[], "Quem falou?");
    assert_eq!(
        prompt.text,
        format!("{CHAT_INSTRUCTIONS}\n\nTranscrição:\nAlice falou.\n\nPergunta: Quem falou?\nResposta:")
    );
}

#[test]
fn earlier_exchanges_come_between_the_transcript_and_the_new_question() {
    // history: User "Quem falou?", Assistant "Alice."
    // expected ends with "Alice falou.\n\nPergunta: Quem falou?\nResposta: Alice.\n\nPergunta: Quando?\nResposta:"
}

#[test]
fn the_fixed_part_is_a_shared_prefix_of_every_question() {
    // render with [] and with a two-message history: equal fixed_chars,
    // and text.chars().take(fixed_chars) identical in both
}

#[test]
fn fixed_chars_counts_chars_not_bytes() {
    // transcript "ação" → fixed_chars == CHAT_INSTRUCTIONS.chars().count() + "\n\nTranscrição:\nação\n\n".chars().count()
}
```

- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib llm::chat` — Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib llm::chat` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: render the chat prompt with a stable prefix (#6)`

### Task 4: Ollama chat sizing and backend entry point

**Files:**
- Modify: `src-tauri/src/llm/ollama.rs`, `src-tauri/src/llm/mod.rs`

**Interfaces:**
- Consumes: `ChatPrompt` (Task 3).
- Produces:
  - `const KEEP_ALIVE: &str = "30m";` sent as top-level `"keep_alive"` in every `/api/chat` request (summaries and titles share it, as the spec allows).
  - `const CHAT_HEADROOM: u32 = 8192;`
  - `pub fn chat_window(fixed_chars: usize, total_chars: usize, ceiling: u32) -> Result<u32, String>`
  - `pub fn converse(base: &str, model: &str, prompt: &ChatPrompt) -> Result<String, String>` — `context_length` → ceiling (default `UNKNOWN_CONTEXT_CEILING`), `chat_window`, then `chat`.
  - `LlmBackend::converse(&self, prompt: &ChatPrompt) -> Result<String, String>` — Claude: `claude_cli::complete(&prompt.text)`; Ollama: `ollama::converse(DEFAULT_BASE, model, prompt)`.
- The length-cap error reads `"The model did not finish the answer within {ANSWER_TOKENS} tokens"`.

`chat_window` algorithm (tokens = chars * 2 / 5, as `context_window`): `needed = tokens(total) + ANSWER_TOKENS`; if `needed > ceiling` → `Err` ("Conversation is too long for this model (needs about {needed} tokens, the model allows {ceiling})"). Otherwise the window is the smallest `round_up_1024(tokens(fixed) + ANSWER_TOKENS + CHAT_HEADROOM * k)`, `k >= 1`, that is `>= needed`, capped at `ceiling`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn chat_window_reserves_headroom_after_the_transcript() {
    // 10_000 chars → 4000 tokens; 4000 + 1024 + 8192 = 13216 → 13312
    assert_eq!(chat_window(10_000, 10_000, 32768), Ok(13312));
}
#[test]
fn chat_window_stays_the_same_while_the_history_fits_the_headroom() {
    assert_eq!(chat_window(10_000, 30_000, 32768), Ok(13312));
}
#[test]
fn chat_window_steps_up_when_the_history_outgrows_the_headroom() {
    // 32_000 chars → 12800 + 1024 = 13824 > 13312 → 4000 + 1024 + 16384 = 21408 → 21504
    assert_eq!(chat_window(10_000, 32_000, 32768), Ok(21504));
}
#[test]
fn chat_window_is_capped_at_the_ceiling_when_the_prompt_fits() {
    assert_eq!(chat_window(10_000, 10_000, 8192), Ok(8192));
}
#[test]
fn chat_window_refuses_a_conversation_above_the_ceiling() {
    assert!(chat_window(10_000, 25_000, 8192).unwrap_err().contains("too long"));
}
#[test]
fn chat_requests_keep_the_model_loaded() {
    // extend chat_sends_num_ctx_and_returns_the_content: sent["keep_alive"] == "30m"
}
#[test]
fn converse_sends_the_chat_window() {
    // serve [(200, show with 32768), (200, chat ok)]; ChatPrompt { text: 10_000 chars, fixed_chars: 10_000 }
    // options.num_ctx == 13312
}
```
Update `chat_refuses_an_answer_cut_off_by_the_length_cap` to also assert the error contains "answer".

- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib llm::ollama` — Expected: FAIL to compile.
- [ ] **Step 3: Implement** in `ollama.rs` and `LlmBackend::converse` in `mod.rs`.
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib llm` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: size Ollama chat context so follow-ups reuse the cache (#6)`

### Task 5: Chat commands

**Files:**
- Modify: `src-tauri/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 2–4.
- Produces (Tauri commands, registered in `invoke_handler`):
  - `list_chat_messages(transcription_id: i64) -> Result<Vec<ChatMessage>, String>`
  - `ask_about_transcription(transcription_id: i64, question: String) -> Result<Vec<ChatMessage>, String>` — returns `[question_row, answer_row]`
  - `clear_chat(transcription_id: i64) -> Result<(), String>`
- Helpers (pure, tested): `fn checked_question(question: &str) -> Result<&str, String>` (`empty_question` when blank, otherwise trimmed), `fn checked_transcript(text: &str) -> Result<(), String>` (`empty_transcript` when blank), `fn checked_answer(answer: String) -> Result<String, String>` (`empty_answer` when blank).
- Refactor: extract `fn resolve_backend(choice: &choice::Choice) -> Result<llm::LlmBackend, String>` out of `complete_with_choice` (same codes), and generalize `timed_complete` so both `complete` and `converse` go through the same size/time logging (e.g. `fn timed(backend: &LlmBackend, prompt_chars: usize, call: impl FnOnce() -> Result<String, String>)`). `complete_with_choice` keeps its signature (used by `auto_title`).

Order inside `ask_about_transcription`: `checked_question` → lock store, read `get(id)?.text` and `list_chat(id)?`, unlock → `checked_transcript` → `render_chat_prompt` → `load_ai_choice` → `spawn_blocking(resolve_backend + timed converse)` → `checked_answer` → lock, `save_chat_exchange`.

- [ ] **Step 1: Write the failing tests** in `lib.rs`'s test module: `blank_question_is_rejected` (`"  \n"` → `Err("empty_question")`), `question_is_trimmed` (`" Oi? "` → `Ok("Oi?")`), `blank_transcript_is_rejected`, `blank_answer_is_rejected`, `non_blank_answer_passes`.
- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib checked_` — Expected: FAIL to compile.
- [ ] **Step 3: Implement** helpers, refactor, the three commands, registration.
- [ ] **Step 4: Log check.** Read the error paths of `ollama::parse_chat_response` / `context_length` and `claude_cli::run`; confirm none includes prompt text. If the CLI's stderr could, log only its length. Record the finding in the commit body.
- [ ] **Step 5: Run** `cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check` — Expected: all pass, no warnings.
- [ ] **Step 6: Commit** `feat: commands to ask about a transcription and keep the chat (#6)`

### Task 6: Chat panel

**Files:**
- Create: `src/lib/chat.js`, `src/lib/chat.test.js`, `src/lib/TranscriptChat.svelte`
- Modify: `src/lib/TranscriptionView.svelte` (render the panel below the summary, pass `transcriptionId`, `transcriptText`, `aiStatus`, and an `onChooseBackend` that opens the view's AI settings), `src/lib/i18n.js`, `README.md` (feature line), `CLAUDE.md` (one sentence in Project about the chat)

**Interfaces:**
- `chat.js` exports:
  - `chatErrorKey(error) -> string | null` — `"empty_answer"` → `"chatEmptyAnswer"`, `"empty_question"` → `"chatEmptyQuestion"`, `"empty_transcript"` → `"chatNothingToAsk"`, otherwise `summaryErrorKey(error)`.
  - `appendExchange(messages, saved) -> messages` — returns a new array with the two saved rows appended.
  - `isSendKey(event) -> boolean` — Enter without Shift (and not while composing: `event.isComposing` false).
- i18n keys (pt / en): `chatHeading` "Perguntas sobre a transcrição" / "Ask about this transcription"; `chatPlaceholder` "Pergunte algo sobre esta transcrição" / "Ask something about this transcription"; `chatAsk` "Perguntar" / "Ask"; `chatThinking` "Pensando…" / "Thinking…"; `chatSlowNote` "Com um modelo local, a primeira pergunta pode levar alguns minutos: o modelo lê a transcrição inteira antes." / "With a local model the first question can take a few minutes: the model reads the whole transcript first."; `chatClear` "Limpar conversa" / "Clear conversation"; `chatConfirmClear` "Confirmar limpeza" / "Confirm clear"; `chatEmptyAnswer` "O modelo devolveu uma resposta vazia. Nada foi salvo." / "The model returned an empty answer. Nothing was saved."; `chatEmptyQuestion` "Escreva uma pergunta." / "Type a question."; `chatNothingToAsk` "Esta transcrição não tem texto para perguntar." / "This transcription has no text to ask about."; `chatError` "Pergunta" / "Question" (prefix for raw errors, like `summarize` is for summaries).

- [ ] **Step 1: Write the failing tests** in `src/lib/chat.test.js`: `chatErrorKey` for the three chat codes, a reason code (`"no_backend"` → `"aiReason_no_backend"`), and an unknown string (→ `null`); `appendExchange` leaves the input array unchanged and returns old + new in order; `isSendKey` true for `{ key: "Enter", shiftKey: false, isComposing: false }`, false with Shift, false while composing, false for other keys.
- [ ] **Step 2: Run** `npx vitest run src/lib/chat.test.js` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement `chat.js`.**
- [ ] **Step 4: Run** `npx vitest run src/lib/chat.test.js` — Expected: PASS.
- [ ] **Step 5: Implement `TranscriptChat.svelte`** per the spec's Frontend section: load on mount; questions/answers distinct, `white-space: pre-wrap`; textarea + button, Enter sends via `isSendKey`; disabled while pending, when the transcript is blank (show `chatNothingToAsk`), or when `summaryButton(aiStatus).action === "disabled"` (show its reason); when the action is `"choose"`, the button calls `onChooseBackend`; pending shows `chatThinking` and `chatSlowNote`; error shown in the panel, textarea keeps the text; `chatClear` with a second click to confirm (`chatConfirmClear`), only when there are messages. Add i18n keys, wire into `TranscriptionView.svelte`, update README and CLAUDE.md.
- [ ] **Step 6: Run** `npm test && npm run check` — Expected: all tests pass, 0 errors.
- [ ] **Step 7: Commit** `feat: chat panel in the transcription view (#6)`
