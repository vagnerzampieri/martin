# Chat with a transcription — Design

Issue: #6. Status: approach and outline approved in conversation (2026-12-11).

## Intent

A summary answers one fixed question. A person who recorded a class or a meeting wants to ask their own: "what was decided about X?", "explain the concept the professor mentioned", "list every deadline". Martin's main user is studying for a master's degree and uses recordings of classes; asking about a recording should not require reading all of it again.

## Goals

- In the transcription view, the user types a free-form question about that transcription and gets an answer from the AI backend already chosen in the AI settings (Claude CLI or Ollama).
- The conversation is kept per transcription in SQLite: closing the view, the app, or the computer does not lose it, and follow-up questions see the earlier exchanges.
- The user can clear a transcription's conversation.
- When no backend is usable, the panel says why, with the same messages the summary button uses, and lets the user open the AI settings when the backend is not chosen yet.
- Follow-up questions are fast on Ollama: only the first question of a session pays for reading the transcript (see Constraints).

## Non-goals

- Speaker labels in the context. They do not exist yet (`transcription_segments.speaker` is always NULL; that is issue #3). When #3 lands, the prompt can use labelled text instead of `transcriptions.text`.
- Streaming the answer while it is generated. Neither backend path streams today.
- Exporting the conversation, or including it in the History search.
- Several conversations per transcription, editing or deleting single messages, regenerating an answer.
- Retrieval of relevant passages (embeddings); the whole transcript is sent.
- Making the summary and the chat share Ollama's cache (their prompts start differently).

## Anti-goals

- A question stored without its answer, or an answer stored without its question.
- A failed question that loses what the user typed.
- Transcript, question or answer text in `martin.log` (CLAUDE.md rule: ids, sizes and durations only).
- A long transcript that works for summaries but fails in the chat only because of how the prompt reaches the Claude CLI.
- New crates or npm packages.

## Constraints (verified)

- **Ollama reuses a shared prompt prefix.** Measured on this machine with `qwen2.5:1.5b`: two requests sharing the same ~7,500-token start (instructions + transcript) and differing only in the final question. The first took 1,561 s of prompt evaluation; the second took 3.7 s (8.7 s wall). The prompt layout below keeps everything that does not change at the start, so every follow-up hits the cache. The cache lives as long as Ollama keeps the model loaded.
- **A different `num_ctx` throws the cache away.** Measured with a ~1,700-token prompt: the first request at `num_ctx` 4096 evaluated in 244 s; the same prefix again at 4096 took 1.3 s; the same prefix at 5120 reloaded the model (`load_duration` 1.9 s) and evaluated in 240 s. Today `ollama::context_window` sizes `num_ctx` to each prompt in steps of 1,024, so a growing conversation would cross a step every few exchanges and re-read the transcript each time. The chat needs its own sizing (see Backend changes).
- **The Claude CLI cannot take a large prompt as an argument.** `claude_cli::complete` passes the prompt as one argv element; Linux refuses a single argument above 128 KiB (measured: a 130,000-byte argument ran, 140,000 failed with "argument list too long"). Transcript plus history reaches that. `claude -p` reads the prompt from standard input when no prompt argument is given (verified: `echo "…" | claude -p` answered, and a 194,944-byte prompt on stdin was answered correctly). The CLI path switches to stdin; summaries and titles benefit too.
- `LlmBackend::complete(prompt) -> Result<String, String>` is the single entry point for both backends; `complete_with_choice` in `lib.rs` resolves the user's choice and returns the reason codes `needs_choice`, `claude_missing`, `ollama_not_running`, `model_missing`, `no_backend`. The frontend maps them with `summaryButton` / `summaryErrorKey` in `src/lib/aiStatus.js`.
- `ollama::complete` sizes `num_ctx` to the prompt and refuses a prompt that exceeds the model's context ("Transcription is too long for this model…"). It caps the answer at 1,024 tokens (`ANSWER_TOKENS`) and treats `done_reason == "length"` as an error whose message says "summary".
- Foreign keys are on per connection (`Store::new`), so `ON DELETE CASCADE` works; `transcription_segments` already relies on it.

## Approaches

1. **One prompt assembled per question (chosen).** Fixed instructions, the transcript, the stored exchanges and the new question, rendered into one string and sent through `LlmBackend::complete`. One code path for both backends; the rendering is a pure function; the layout is what makes Ollama's prefix cache work.
2. **Each backend's native multi-turn mode**: an Ollama `messages` array and the Claude CLI's `--resume <session>`. Dropped: the Claude session lives in `~/.claude`, outside Martin's database, so the history would exist twice; and two code paths to test.
3. **Retrieval of relevant chunks.** Dropped: needs an embeddings model and index, and a whole transcript already fits the context.

## Design

### Prompt (`src-tauri/src/llm/chat.rs`, pure)

`render_chat_prompt(transcript: &str, history: &[ChatMessage], question: &str) -> String` produces, in this order and with this exact copy:

```
Você vai responder perguntas sobre a transcrição abaixo. Use apenas o que está na transcrição; quando a resposta não estiver nela, diga isso. Responda no mesmo idioma da pergunta.

Transcrição:
{transcript}

Pergunta: {question 1}
Resposta: {answer 1}

Pergunta: {question N}
Resposta:
```

The instructions and the transcript come first and never change between questions of the same transcription; each exchange is appended after the previous ones. Text is inserted as is (no escaping); a transcript containing "Pergunta:" is harmless.

History has no cap. When transcript plus history exceeds an Ollama model's context, the existing "too long" error reaches the user, and clearing the conversation is the way out.

### Storage (`src-tauri/src/db/store/chat.rs`)

```sql
CREATE TABLE IF NOT EXISTS chat_messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    transcription_id INTEGER NOT NULL REFERENCES transcriptions(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
    content TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
);
CREATE INDEX IF NOT EXISTS idx_chat_messages_transcription_id ON chat_messages(transcription_id);
```

Created in `Store::new` like `prompt_templates::ensure_table`. Store methods:

- `list_chat(transcription_id) -> Result<Vec<ChatMessage>, String>`, ordered by `id`.
- `save_chat_exchange(transcription_id, question, answer) -> Result<(ChatMessage, ChatMessage), String>`: both rows in one transaction. A transcription deleted meanwhile makes this fail with the foreign-key error, which is fine: nothing is shown for a deleted transcription.
- `clear_chat(transcription_id) -> Result<(), String>`: deletes that transcription's rows; clearing an empty conversation is not an error.

`ChatMessage { id: i64, role: ChatRole, content: String, created_at: String }`, `ChatRole { User, Assistant }` serialized lowercase, serde camelCase for the frontend.

### Commands (`lib.rs`)

- `list_chat_messages(transcription_id: i64) -> Vec<ChatMessage>`.
- `ask_about_transcription(transcription_id: i64, question: String) -> Vec<ChatMessage>` returns the two saved rows (question, answer). Steps: reject a blank question with `empty_question`; read the transcript and history under the store lock and release it; reject a transcription whose text is blank with `empty_transcript` (a partial transcription with text is allowed, as the summary allows it); render the prompt; run `complete_with_choice` in `spawn_blocking` (same as `summarize_transcription`); reject a blank answer with `empty_answer`; save the exchange. On any error nothing is saved.
- `clear_chat(transcription_id: i64)`.

Logging goes through `timed_complete` as today (backend, prompt and answer sizes, time); the command adds no text to the log. `timed_complete` logs the backend's error message; the builder checks that neither backend's error can echo the prompt (Ollama's errors come from its JSON `error` field, the CLI's from its stderr) and trims the logged error if one can.

### Backend changes

- `claude_cli::complete` writes the prompt to the child's stdin and runs `claude -p` with no prompt argument. The existing `prompt_args` "--" safeguard becomes unnecessary because the prompt is no longer an argument; remove it with its test.
- The Ollama "did not finish … within 1024 tokens" message says "answer" instead of "summary", so it reads right in both places.
- **Chat context sizing (Ollama).** `num_ctx` for a chat request depends on the transcript, not on the whole prompt, so it stays the same across questions: `base` = the tokens of the instructions plus transcript (same 2.5 chars/token estimate as `context_window`), and the window is `base + ANSWER_TOKENS + 8192 * k`, rounded up to a multiple of 1,024, with the smallest `k >= 1` whose window fits the whole prompt plus the answer. A conversation therefore reloads the model only after about 8,192 tokens of history (several pages of answers), not every few exchanges. A window above the model's ceiling is refused with the existing "too long" error. This is a pure function next to `context_window`, tested for: same window for a growing history within a step; next step when the history overflows; refusal above the ceiling.
- Ollama chat requests keep the model loaded longer than Ollama's default, so a person reading an answer before asking the next question still hits the cache: requests from the chat pass `keep_alive: "30m"`. **Builder's call** how to thread it (a parameter on the Ollama path, or the same value for every request); summaries and titles may share it.

### Frontend

- New `src/lib/TranscriptChat.svelte`, rendered by `TranscriptionView.svelte` below the summary, receiving the transcription id and the AI status the view already loads.
- It loads `list_chat_messages` on mount and shows the exchanges in order, questions and answers visually distinct, text with preserved line breaks.
- A textarea and an "Perguntar" button. Enter sends, Shift+Enter makes a new line. While waiting, the input and button are disabled and a "Pensando…" line stands where the answer will go, with a smaller note that the first question of a conversation can take minutes with a local model, because the model reads the whole transcript first (measured: 26 minutes for ~7,500 tokens on this machine). On success both messages are appended and the textarea is cleared. On error the textarea keeps the question and the error shows inside the panel.
- When the transcription text is empty, the panel shows that there is nothing to ask about and the input stays disabled.
- When the AI status is not ready, the input is disabled with the reason, using `summaryButton`'s mapping; when the backend is not chosen yet, the button opens the AI settings like the summary button does. Error codes map like `summaryErrorKey`, plus `empty_answer` (new message: the model returned an empty answer; nothing was saved).
- "Limpar conversa" appears when there are messages and asks for a second click to confirm, the pattern `PromptTemplates.svelte` uses for deleting.
- Leaving the view while a question is pending does not cancel it: the backend saves the exchange, and it appears the next time the view opens.
- New i18n keys in `pt` and `en` for the heading, placeholder, button, thinking state, clear and its confirmation, and the empty-answer message.

## What is left to the builder

- Component layout and styling, within the view's existing look.
- Whether `summaryButton` / `summaryErrorKey` get a neutral name or a small `chat.js` wraps them.
- How `keep_alive` reaches the Ollama request (see above).

## Acceptance (from the issue)

- The user can ask free-form questions about any transcription.
- The conversation is kept per transcription.
- A clear error state shows when no LLM backend is available.
