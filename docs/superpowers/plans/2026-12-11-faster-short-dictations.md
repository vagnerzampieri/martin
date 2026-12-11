# Faster Short Dictations Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Global dictation sizes Whisper's encoder window to the clip, falling back to the full window for clips under 2 s and for empty results.

**Architecture:** A pure `audio_ctx_for(sample_count)` picks the window; a pure `transcribe_with_fallback` runs a sized attempt and retries full on empty text; `Transcriber::transcribe_dictation_clip` wires them to whisper. Only `transcribe_for_global` in `lib.rs` calls it.

**Tech Stack:** Rust, whisper-rs 0.14 (`FullParams::set_audio_ctx`).

**Spec:** docs/superpowers/specs/2026-12-11-faster-short-dictations-design.md

## Global Constraints

- `audio_ctx = min(1500, 100·secs + 100)`, secs = samples / 16000.
- Clips under 2 s (32 000 samples) use the full window.
- Empty text (after trim) from a sized window is retried with the full window.
- In-app dictation (`dictation.rs`) and the live preview keep `transcribe_samples` unchanged.
- Log ids, sizes and durations only, never text.

## Review Focus

1. A clip exactly at 2 s (32 000 samples): sized window, `audio_ctx` 300.
2. A clip long enough that the formula reaches 1500 (≥ 14 s): full window, no retry.
3. A sized attempt that errors (not empty): the error propagates, no retry.
4. Whitespace-only text from the sized attempt counts as empty.
5. The glossary prompt still reaches both attempts.

---

### Task 1: Sized window with full-window fallback

**Files:**
- Modify: `src-tauri/src/transcribe/whisper.rs`
- Modify: `src-tauri/src/lib.rs` (`transcribe_for_global`)

**Interfaces:**
- Produces: `pub fn audio_ctx_for(sample_count: usize) -> Option<i32>` (None = full window); `pub fn transcribe_with_fallback(ctx: Option<i32>, run: impl FnMut(Option<i32>) -> Result<String, String>) -> Result<String, String>`; `Transcriber::transcribe_dictation_clip(&self, samples: &[f32], language: &str, initial_prompt: Option<&str>) -> Result<String, String>`.

- [ ] **Step 1: Write the failing tests** in `whisper.rs` tests:
  - `clips_under_two_seconds_use_the_full_window`: `audio_ctx_for(31_999) == None`, `audio_ctx_for(0) == None`.
  - `the_window_grows_with_the_clip`: `audio_ctx_for(32_000) == Some(300)`, `audio_ctx_for(48_000) == Some(400)`.
  - `a_window_at_the_cap_is_the_full_window`: `audio_ctx_for(14 * 16_000) == None`, `audio_ctx_for(60 * 16_000) == None`.
  - `a_sized_result_with_text_is_kept`: run returns "oi" for any ctx; result "oi", run called once with `Some(300)`.
  - `an_empty_sized_result_is_retried_with_the_full_window`: run returns "  " for Some, "oi" for None; result "oi", calls `[Some(300), None]`.
  - `a_full_window_run_is_not_retried`: ctx None, run returns ""; calls `[None]`.
  - `a_failed_sized_run_is_not_retried`: run returns Err; error propagates, calls `[Some(300)]`.
- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib whisper` — Expected: compile errors for the missing functions.
- [ ] **Step 3: Implement** the two functions; extract the params setup of `transcribe_samples` into a private `run(samples, language, prompt, audio_ctx: Option<i32>)` that both `transcribe_samples` (None) and `transcribe_dictation_clip` use; `debug!` the chosen window and whether it retried. Switch `transcribe_for_global` to `transcribe_dictation_clip`.
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib` — Expected: all pass. `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check` clean.
- [ ] **Step 5: Commit** `feat: size Whisper's window to short global dictations (#21)`.

### Task 2: Keep the benchmark

**Files:**
- Create: `scripts/audio-ctx-benchmark/fetch_common_voice.py`, `scripts/audio-ctx-benchmark/wer.py`, `scripts/audio-ctx-benchmark/README.md`
- Modify: `src-tauri/src/transcribe/whisper.rs` (ignored test `audio_ctx_benchmark`)
- Modify: `README.md` (one line on faster global dictation, if a feature line for it exists)

**Interfaces:**
- Consumes: `Transcriber::transcribe_samples`, `Transcriber::transcribe_dictation_clip`.

- [ ] **Step 1:** `fetch_common_voice.py OUT_DIR OFFSET...` writes `NNN.mp3` and `transcripts.tsv` (name, sentence) from the Common Voice pt test split via the Hugging Face datasets server.
- [ ] **Step 2:** Ignored test `audio_ctx_benchmark` (needs `CV_DIR`, `OUT`, model at the app's data dir): for each clip, decode with `import_audio`, run both paths in alternating order, write `name, secs, reference, full_text, sized_text, full_ms, sized_ms`.
- [ ] **Step 3:** `wer.py RESULTS.tsv` prints WER per setting, median latency, per-clip better/worse/same and a bootstrap 95% interval of the difference.
- [ ] **Step 4:** README in the folder with how to run and the spec's results table. Run the benchmark once on set A through the committed code; Expected: WER and latency close to the spec's (same model, same clips).
- [ ] **Step 5: Commit** `test: keep the audio_ctx benchmark (#21)`.
