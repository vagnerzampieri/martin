# Instrumentation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Leveled logs in a rotated local file, and timing lines for Whisper, LLM calls and global dictation, with no transcript content.

**Architecture:** `tauri-plugin-log` is configured in a new `logging.rs` (pure level parsing plus the plugin builder). A pure `timing.rs` computes the real-time factor. Timing lines are `log::info!` calls at the measured points. Every `eprintln!` becomes a `log` macro; the frontend's `console.*` calls go through `@tauri-apps/plugin-log`.

**Tech Stack:** Tauri 2.10.3, `tauri-plugin-log` 2.10.2, `log` 0.4, Svelte 5, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-10-instrumentation-design.md`

## Global Constraints

- `tauri-plugin-log = "2.10.2"`, `log = "0.4"`; npm `@tauri-apps/plugin-log` at the 2.x release matching the crate; permission `log:default` in `src-tauri/capabilities/default.json`.
- Targets `Stdout` and `LogDir { file_name: Some("martin") }`; `RotationStrategy::KeepSome(5)`; `max_file_size` **1_000_000**; `TimezoneStrategy::UseLocal`.
- Level `Info`, or `Debug` only when env `MARTIN_LOG=debug` (case-insensitive). No `debug_assertions` switch.
- Noisy crates (`reqwest`, `hyper`, `hyper_util`, `rustls` at least) capped at `Warn` via `level_for`.
- Never log transcript text, summaries, titles or prompts. Sizes (chars, samples, seconds), ids, durations and error messages only.
- Levels: `error!` user-visible failure; `warn!` fallback or logged-only failure; `info!` lifecycle and timing lines; `debug!` per-step detail.
- Frontend log calls are fire-and-forget: `void error(...)`.
- Commits in English, no Co-Authored-By. `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, `npm run check` clean.

## Review Focus

1. **Transcript content leaking into the log** through an error string or a debug line — read every converted call; none may print `text`, `prompt`, `summary`, `title` or an answer. No test can prove this.
2. **The menu app logging at Debug** — `MARTIN_LOG` unset must give `Info` (pinned by `level_defaults_to_info`, Task 1).
3. **Rotation settings** — the plugin's defaults (`KeepOne`, 40 KB, UTC) must not survive (read the builder in Task 1).
4. **Cancelled or failed Whisper runs** still log their elapsed time and do not panic on a zero-length clip (pinned by `real_time_factor_of_zero_audio_is_none`, Task 2).
5. **A frontend log call failing** (plugin missing in SSR tests, IPC error) must not break the component — `History.ssr.test.js` must still pass (Task 5).

---

### Task 1: Logging setup

**Files:**
- Create: `src-tauri/src/logging.rs`
- Modify: `src-tauri/Cargo.toml`, `src-tauri/src/lib.rs` (`mod logging;`, register the plugin first in `run()`), `src-tauri/capabilities/default.json`, `package.json` (via `npm install @tauri-apps/plugin-log@^2`)

**Interfaces:**
- Produces: `pub fn level_from_env(value: Option<&str>) -> log::LevelFilter`; `pub fn plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R>` (reads `std::env::var("MARTIN_LOG")`, builds the plugin with the Global Constraints values); `pub const MAX_LOG_FILE_BYTES: u128 = 1_000_000; pub const KEPT_LOG_FILES: usize = 5;`

- [ ] **Step 1: Failing tests** in `logging.rs`:

```rust
#[test]
fn level_defaults_to_info() {
    assert_eq!(level_from_env(None), LevelFilter::Info);
}

#[test]
fn martin_log_debug_turns_on_debug() {
    assert_eq!(level_from_env(Some("debug")), LevelFilter::Debug);
    assert_eq!(level_from_env(Some(" DEBUG ")), LevelFilter::Debug);
}

#[test]
fn any_other_value_stays_at_info() {
    assert_eq!(level_from_env(Some("trace")), LevelFilter::Info);
    assert_eq!(level_from_env(Some("")), LevelFilter::Info);
}
```

- [ ] **Step 2: Run** `cd src-tauri && cargo test logging` — Expected: compile error, `level_from_env` not found (after adding the two crates to `Cargo.toml` and `mod logging;`).
- [ ] **Step 3: Implement** `level_from_env` and `plugin()`.
- [ ] **Step 4: Run** `cd src-tauri && cargo test logging` — Expected: 3 passed. Then `cargo build` succeeds.
- [ ] **Step 5: Smoke check.** Run `cd src-tauri && timeout 20 cargo run` (the window opening is expected), then `ls ~/.local/share/com.nuuvem.martin/logs/` and `tail -5` of `martin.log`. Expected: the file exists and lines carry a local timestamp and a level. Use what appears to extend the `level_for` list if a crate floods it. If the smoke run is impossible (no display), ledger a ruling and leave it to the manual checklist.
- [ ] **Step 6: Commit** `feat: write leveled logs to a rotated local file`.

### Task 2: Whisper and dictation timings

**Files:**
- Create: `src-tauri/src/timing.rs`
- Modify: `src-tauri/src/lib.rs` (`mod timing;`; the dictation fast path), `src-tauri/src/transcribe/job.rs` (`run_finalize_dictation`)

**Interfaces:**
- Produces: `pub fn real_time_factor(audio_secs: f64, took: std::time::Duration) -> Option<f64>`

Pending files and the dictation slow path both run Whisper through `run_finalize_dictation` (`run_finalize_pending_file` calls it), so one timing line around `transcriber.transcribe_with_callbacks` covers both of the spec's first two points.

- [ ] **Step 1: Failing tests** in `timing.rs`:

```rust
#[test]
fn real_time_factor_is_elapsed_over_audio() {
    assert_eq!(real_time_factor(60.0, Duration::from_secs(30)), Some(0.5));
}

#[test]
fn real_time_factor_of_zero_audio_is_none() {
    assert_eq!(real_time_factor(0.0, Duration::from_secs(1)), None);
}

#[test]
fn real_time_factor_of_non_finite_audio_is_none() {
    assert_eq!(real_time_factor(f64::NAN, Duration::from_secs(1)), None);
    assert_eq!(real_time_factor(f64::INFINITY, Duration::from_secs(1)), None);
}
```

- [ ] **Step 2: Run** `cd src-tauri && cargo test timing` — Expected: compile error.
- [ ] **Step 3: Implement**, then add the lines: in `run_finalize_dictation`, `Instant::now()` before `transcribe_with_callbacks` and one `info!` after it with id, audio seconds (`samples.len() as f64 / 16000.0`), elapsed seconds, real-time factor (formatted `{:.2}` or `n/a`) and the outcome (`ok`, `cancelled`, `error`). In `stop_dictation`'s fast path, `info!` that it skipped Whisper, with id and tail seconds.
- [ ] **Step 4: Run** `cd src-tauri && cargo test` — Expected: all pass.
- [ ] **Step 5: Commit** `feat: log Whisper duration and real-time factor`.

### Task 3: LLM and global dictation timings

**Files:**
- Modify: `src-tauri/src/lib.rs` (`complete_with_choice`), `src-tauri/src/llm/mod.rs`, `src-tauri/src/global_dictation/service.rs`

**Interfaces:**
- Produces: `impl LlmBackend { pub fn label(&self) -> String }` — `"claude"` or `"ollama:<model>"`; `deliver_text(deps: &mut Deps, dictated: &DictatedText, released_at: u64, transcribe_ms: u64)`.

- [ ] **Step 1: Failing test** in `llm/mod.rs`:

```rust
#[test]
fn label_names_the_backend_and_model() {
    assert_eq!(LlmBackend::ClaudeCli.label(), "claude");
    assert_eq!(LlmBackend::Ollama { model: "qwen2.5:1.5b".into() }.label(), "ollama:qwen2.5:1.5b");
}
```

- [ ] **Step 2: Run** `cd src-tauri && cargo test llm::tests::label` — Expected: compile error.
- [ ] **Step 3: Implement `label`.** In `complete_with_choice`'s `Ready(backend)` arm, time `backend.complete(prompt)` and `info!` backend label, prompt chars, then answer chars on `Ok` or the error string on `Err`, and elapsed ms. In `service.rs`, `finish_capture` reads `deps.now_ms` at release (it already has `held_ms`) and around `stop_and_transcribe`; `deliver_text` takes `released_at` and `transcribe_ms`, and logs one `info!` with held ms, transcribe ms, total ms (`now_ms() - released_at`), chars delivered and the outcome (`pasted`, `copied`, `failed`). A blank result logs `info!` with `empty` and returns as today.
- [ ] **Step 4: Run** `cd src-tauri && cargo test` — Expected: all pass, the service tests unchanged.
- [ ] **Step 5: Commit** `feat: log LLM call and global dictation timings`.

### Task 4: Convert every eprintln

**Files:**
- Modify: every file listed in the spec's Constraints with an `eprintln!` (`lib.rs`, `transcribe/job.rs`, `audio/capture.rs`, `global_dictation/controller.rs`, `dictation.rs`, `auto_title.rs`, `audio/import.rs`, `audio/system/pipewire.rs`, `global_dictation/clipboard.rs`, `global_dictation/mic.rs`)

No new behavior, so no new test; the suite proves nothing broke and a grep proves the conversion is complete.

- [ ] **Step 1: Convert** each call with the Global Constraints level rules; drop `[martin]`/`[finalize id=…]` prefixes, keep ids. Check each message against Review Focus 1 while converting.
- [ ] **Step 2: Verify none are left**

Run: `grep -rn "eprintln!" src-tauri/src --include=*.rs`
Expected: no output.

- [ ] **Step 3: Run** `cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check` — Expected: all pass, clean.
- [ ] **Step 4: Commit** `refactor: replace eprintln with leveled log calls`.

### Task 5: Frontend logs and docs

**Files:**
- Create: `src/lib/log.js`, `src/lib/log.test.js`
- Modify: `src/lib/finalizeProgress.js`, `src/routes/+page.svelte`, `src/lib/Recorder.svelte`, `src/lib/TranscriptionView.svelte`, `src/lib/History.svelte`, `README.md`, `CLAUDE.md`

**Interfaces:**
- Produces: `logError(context: string, error: unknown): void` and `logInfo(context: string, message: string): void`, which format `"[context] message"` and call the plugin's `error`/`info` without awaiting, swallowing a rejected promise; `formatLogLine(context, value) -> string` (pure, `String(value)` for errors).

- [ ] **Step 1: Failing test** in `log.test.js`:

```js
import { describe, it, expect } from "vitest";
import { formatLogLine } from "./log.js";

describe("formatLogLine", () => {
    it("prefixes the context", () => expect(formatLogLine("import", "failed")).toBe("[import] failed"));
    it("stringifies errors", () => expect(formatLogLine("ai", new Error("boom"))).toBe("[ai] Error: boom"));
});
```

- [ ] **Step 2: Run** `npx vitest run src/lib/log.test.js` — Expected: FAIL, cannot resolve `./log.js`.
- [ ] **Step 3: Implement `log.js`**, then replace the 10 `console.*` calls with `logError`/`logInfo`.
- [ ] **Step 4: Docs.** README: a short "Logs" section (path `~/.local/share/com.nuuvem.martin/logs/martin.log`, 5 files of 1 MB, `MARTIN_LOG=debug` for detail, no transcript content). CLAUDE.md: Rust code uses `log` macros, never `eprintln!`, and never logs transcript text, prompts or summaries.
- [ ] **Step 5: Run** `npm test && npm run check && cd src-tauri && cargo test` — Expected: all pass, 0 check errors, `History.ssr.test.js` included.
- [ ] **Step 6: Commit** `feat: send frontend errors to the log file; document logs`.
