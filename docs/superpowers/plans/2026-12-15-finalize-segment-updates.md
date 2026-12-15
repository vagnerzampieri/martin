# Finalize Segment Updates Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Per-segment work in a finalize run no longer grows with the transcript.

**Architecture:** `Accumulator::add` returns the piece to emit. A small timer decides when the partial text is saved. One JS function joins the pieces.

**Spec:** docs/superpowers/specs/2026-12-15-finalize-segment-updates-design.md

## Review Focus

- A dictation prefix ending in `"\n\n"` or a space: shown once, with its break.
- A second run in the same session: nothing from the first run remains.
- A blank first segment: the first real segment still carries `first: true`.
- Poisoned accumulator: the segment is skipped, no panic into Whisper.

### Task 1: Emit and join only the new piece

**Files:** `src-tauri/src/transcribe/job.rs`, create `src/lib/liveText.js` and `src/lib/liveText.test.js`, modify `src/lib/finalizeProgress.js`, `src/lib/Dictation.svelte`

**Interfaces:** `Accumulator::add(&mut self, seg: Segment) -> Option<TextPiece>`; `TextPiece { text: String, first: bool }`; `appendLiveText(current, { text, first }) -> string`

- [ ] Failing Rust tests: the first piece carries the prefix, the second only `" mundo"`, a blank segment does not use up `first`.
- [ ] Failing Vitest tests: first replaces, later append, missing text keeps the current text.
- [ ] Implement, run both suites, commit.

### Task 2: Save the partial text every 10 seconds

**Files:** `src-tauri/src/transcribe/job.rs`

**Interfaces:** `PersistTimer::new(now: Instant)`, `PersistTimer::due(&mut self, now: Instant) -> bool`; `PERSIST_INTERVAL: Duration` of 10 s

- [ ] Failing test: not due at 9 s, due at 10 s, not due again until 20 s.
- [ ] Implement, writing from the accumulator without a clone; run the suite, clippy and fmt; commit.
