# Global Dictation Follow-up Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** One mic input builder, translated global dictation errors, a waiting state, a mic that opens during the clipboard restore, and a smaller `lib.rs`.

**Architecture:** Refactors first (mic input, model cache), then behaviour in the service loop and the error enum.

**Tech Stack:** Rust, Tauri 2, cpal, Svelte 5.

**Spec:** docs/superpowers/specs/2026-12-15-global-dictation-follow-up-design.md

## Global Constraints

- i16→f32 is `s / 32767`; f32→i16 is `(s * 32767) as i16`. No allocation added to audio callbacks.
- Restore never earlier than 500 ms after its paste, always before the next delivery and before the service ends.
- Logs in English, never with dictated text. clippy `-D warnings`, `cargo fmt`.

## Review Focus

- Service stops (toggle off) with a restore pending: the clipboard is still given back.
- The second dictation in quick succession: the original clipboard returns, not the first dictated text.
- User copies something during a recording with a restore pending: it is kept.
- WAV content and write-error flag of recordings unchanged for i16 and f32 devices.
- Failed transcription and lost text: no dictated text in the log.

### Task 1: One mic input
**Files:** Create `src-tauri/src/audio/mic_input.rs`; modify `audio/mod.rs`, `audio/capture.rs`, `dictation.rs`, `global_dictation/mic.rs`
**Produces:** `enum MicError { NoDevice, Failed(String) }` (Display = today's English), `enum MicSamples<'a> { I16(&'a [i16]), F32(&'a [f32]) }` with `iter_f32()` and `iter_i16()`, `MicInput::open_default()`, `.sample_rate()`, `.channels()`, `.start(on_samples, on_error) -> Result<Stream, MicError>`
- [ ] Failing tests for both conversions in both directions; then implement.
- [ ] Extract each callback to a function and test it with both sample types: WAV samples, tap, peak, buffer, error flag. Move the three paths over. Suite green. Commit.

### Task 2: Model cache and launch modules
**Files:** Create `transcribe/model_cache.rs`, `global_dictation/launch.rs`; modify `lib.rs`
**Produces:** `ModelCache::new(model_path)`, `take_for_app` (async), `take_for_worker`, `take_for_preview`, `take_for_global`, `put_back`, `warm`, `drop_if_idle`; `launch::{enable, restore}`
- [ ] Move with no behaviour change; suite green. Commit.

### Task 3: Deferred clipboard restore
**Files:** Modify `global_dictation/clipboard.rs`, `service.rs`
**Produces:** `Delivery::Pasted(PendingRestore)`, `PendingRestore::restore(self, &mut dyn Clipboard)`
- [ ] Failing tests: mic opens while a restore is pending; restore runs while recording; quick second dictation gives back the original text; restore happens on shutdown; not before 500 ms.
- [ ] Implement in the service loop; suite green. Commit.

### Task 4: Waiting state
**Files:** Modify `shared_transcriber.rs`, `service.rs`, `launch.rs`, `GlobalDictationToggle.svelte`, `i18n.js`
- [ ] Failing tests: `claim_for_global` reports the wait once for an app job and never for a warm-up; states go `transcribing, waiting, transcribing, idle`.
- [ ] Implement; commit.

### Task 5: Translated errors
**Files:** Create `global_dictation/error.rs`; modify `controller.rs`, `service.rs`, `clipboard.rs`, `mic.rs`, `launch.rs`, `lib.rs`, `README.md`
**Produces:** `enum DictationError`, `message(&self, language: &str) -> String`
- [ ] Failing tests: each variant in pt and en; the log text has no dictated text; details kept in parentheses.
- [ ] Implement; full suite, clippy, fmt, `npm run check`, Vitest. Commit.
- [ ] Run the real app in the isolated session: quick succession, waiting, a forced error.
