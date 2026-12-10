# Local LLM via Ollama — Design

Issue: #7. Status: awaiting approval.

## Intent

Martin is local-first: capture, transcription and storage never leave the machine. The one exception is the summary, which shells out to `claude -p` (cloud). Supporting Ollama lets a user get summaries with no internet and no Claude CLI, closing the last privacy gap. The user picks which backend Martin uses and can change it at any time.

Today the summary is the only AI feature. Chat (#6), auto titles (#5) and prompt templates (#4) are separate issues that do not exist yet; this work gives them one place to call (`LlmBackend::complete`) and does not build them.

## Goals

- Summaries work through Ollama with no network beyond `localhost` and no Claude CLI installed.
- The user explicitly chooses the backend (Claude CLI or Ollama) and, for Ollama, the model. The choice persists and can be changed whenever they want.
- When nothing has been chosen yet, Martin does the obvious thing: if exactly one backend is available it uses it; if both are, it asks.
- Clear feedback when the chosen backend is unavailable, or when none is.

## Non-goals

- Chat, auto titles, prompt templates (#4–#6).
- Streaming the summary token by token.
- Configurable Ollama host/port (`OLLAMA_HOST`); Martin talks to `http://127.0.0.1:11434`, Ollama's default bind.
- Pulling/downloading models from inside Martin. The user installs models with `ollama pull`.
- Chunked (map-reduce) summarization for transcripts longer than the model's context.

## Anti-goals

- Silently switching backends. If the user chose Ollama and it is not running, Martin says so; it never falls back to the cloud behind their back.
- Silently summarizing a truncated transcript. If the transcript does not fit the model's context, Martin refuses with a message instead of summarizing only part of it.
- New crates. `reqwest` (blocking, rustls) and `serde_json` are already dependencies.

## Constraints (verified)

- Ollama API (docs.ollama.com): `GET /api/tags` lists installed models (`{"models":[{"name":…}]}`); `POST /api/chat` with `"stream": false` returns one object whose answer is `message.content`; per-request options go in `"options"`, including `num_ctx`.
- Ollama's default context window is 4096 tokens. A one-hour meeting exceeds it, so every request sets `num_ctx` from the prompt size.
- Verified locally (Ollama 0.23.4, qwen2.5:1.5b): a prompt longer than `num_ctx` is **silently truncated from the start** — the HTTP response is a normal success and the only trace is a server-side WARN (`truncating input prompt limit=2048 prompt=11938 keep=4`). This is why Martin must refuse instead of sending a capped request.
- Verified locally: `POST /api/show {"model": …}` returns `model_info["general.architecture"]` (e.g. `qwen2`) and `model_info["qwen2.context_length"]` (32768).
- Verified locally: Portuguese text ran at ~3.0 characters per token (36 k chars → 11 938 tokens), so `chars / 3` is a close estimate; the 1024-token answer margin absorbs the error.
- `reqwest::blocking` has a 30 s default timeout. Measured on the dev machine (Homebrew Ollama, CPU only): ~7 prompt tokens/s and ~5 generated tokens/s, so a one-hour transcript takes tens of minutes. The chat request therefore has no overall timeout (only a 1 s connect timeout) and caps the answer with `num_predict` = the 1024 tokens reserved for it; without the cap a small model was seen generating for 18 minutes on a one-line question.
- The `settings` key/value table already exists (`Store::get_setting` / `set_setting`).

## Approaches considered

1. **Closed enum `LlmBackend { ClaudeCli, Ollama { model } }` with `complete(&self, prompt)`** — chosen. Two known backends, no runtime plugin need; an enum keeps dispatch explicit and the compiler checks every match. Matches the project rule "a concrete type is fine until you need polymorphism".
2. Trait object `Box<dyn LlmBackend>` — what the issue sketched. More ceremony for the same two cases; would be worth it only with third-party backends.
3. Ollama's OpenAI-compatible endpoint (`/v1/chat/completions`) — no gain over the native API, and the native API is where `num_ctx` is documented.

Choice semantics were decided with the user: explicit, persistent, changeable; no hidden preference order.

## Design

### Backend module (`src-tauri/src/llm/`)

Replaces `summarize.rs` (the PATH lookup and `build_prompt` move with it).

- `enum LlmBackend { ClaudeCli, Ollama { model: String } }`, `fn complete(&self, prompt: &str) -> Result<String, String>`.
- Claude CLI: today's `call_claude_cli`, unchanged.
- Ollama client against a base URL (production: `http://127.0.0.1:11434`; tests: a fake server):
  - `list_models(base) -> Option<Vec<String>>` — `GET /api/tags`, 1 s timeout; `None` when unreachable.
  - `context_length(base, model) -> Result<Option<u32>, String>` — `POST /api/show` (10 s timeout), read `model_info["<arch>.context_length"]`; `Ok(None)` if the key is absent, `Err` if Ollama could not be asked (a failure must not silently become the default ceiling).
  - `chat(base, model, prompt, num_ctx) -> Result<String, String>` — `POST /api/chat`, `stream:false`, one `user` message, `think: false` (a reasoning model would spend the answer budget thinking), `options.num_ctx` and `options.num_predict` (1024), no overall timeout. An answer with `done_reason: "length"` is an error, never a saved summary. Non-2xx → error carrying Ollama's `error` field.
- Context sizing (pure, tested): estimate tokens as `prompt.chars() / 2.5` (measured Portuguese is 3.0; the extra ~20% covers denser text and the chat template), plus 1024 for the answer, rounded up to a multiple of 1024, never below 4096 unless the model's ceiling is smaller. `num_ctx` is the estimate itself, never the model's maximum, so a 128k-context model on a short meeting does not reserve a huge window (memory and speed on CPU). The ceiling is the model's `context_length` when `/api/show` reports it, else 32768 (builder's call: a conservative default when metadata lacks the key). If the estimate exceeds the ceiling, `complete` returns an error ("transcription too long for this model") instead of calling chat — in both cases, never a capped request, because a capped window drops the start of the prompt.

### Choice and availability

Settings keys: `ai_backend` (`"claude"` | `"ollama"`, absent = not chosen) and `ollama_model`.

A pure resolver, tested without I/O:

```
resolve(chosen, claude_available, ollama_models) -> Resolution
  Ready(LlmBackend) | NeedsChoice | Unavailable(Reason)
```

- Chosen `claude`: Ready if the CLI is on PATH, else Unavailable(ClaudeMissing).
- Chosen `ollama`: Unavailable(OllamaNotRunning) if unreachable; Unavailable(ModelMissing) if the saved model is not installed (or none saved); else Ready.
- Not chosen: exactly one usable backend → Ready with it (Ollama with its first model, by `/api/tags` order); both → NeedsChoice; neither → Unavailable(NoBackend).

### Tauri commands

- `ai_status() -> AiStatus { claude_available, ollama_running, ollama_models, backend: Option<String>, ollama_model: Option<String>, resolution: "ready" | "needs_choice" | "unavailable", reason: Option<String> }` — replaces `check_claude_cli`.
- `set_ai_backend(backend: String, ollama_model: Option<String>) -> Result<(), String>` — validates `backend` ∈ {claude, ollama} and that `ollama` comes with a model.
- `summarize_transcription(id)` — resolves as above; anything but Ready is an error string; otherwise runs `complete` on the blocking pool, saves and returns the summary (same contract as today).

### UI

- `AiSettings.svelte`: a modal in the Glossary's style, opened from a header button ("IA" / "AI"). Radio for Claude CLI / Ollama, each marked available or not; when Ollama is selected and running, a dropdown of installed models; Save. When Ollama is not running it shows a one-line hint (`ollama serve`, `ollama pull <model>`).
- History and TranscriptionView call `ai_status` instead of `check_claude_cli`. Summary button:
  - ready → summarizes;
  - needs_choice → opens the AI settings modal; after Save the modal closes, the status refreshes and the user clicks Summarize again (builder's call: no pending-action handoff between components);
  - unavailable → disabled, tooltip with the reason (e.g. "Ollama não está rodando", "Modelo X não está instalado", "Nenhum backend de IA disponível").
- A small pure JS helper maps `AiStatus` to button state and reason text (Vitest).
- New pt/en strings in `i18n.js`.

### Testing

- Rust: context sizing, resolver, settings validation, and the Ollama client against a fake HTTP server on a `std::net::TcpListener` in the test (tags, show, chat success, chat error body, unreachable). No real Ollama needed for `cargo test`.
- Vitest: the status→button helper.
- End-to-end once by hand on the dev machine with Ollama installed (Homebrew, CPU) and a small model, recorded in the PR; repeated at release from the manual checklist.

## Left to the builder

- Exact component markup and CSS, following Glossary.svelte.
- Error string wording beyond the reasons above.
- How the fake HTTP server is factored inside tests.
