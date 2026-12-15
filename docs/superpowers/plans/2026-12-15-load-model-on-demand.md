# Load Model On Demand Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Load the Whisper model when the shortcut is pressed and drop it after 5 idle minutes.

**Architecture:** `HolderMarks` records when the last claim ended. A watcher thread drops the cached transcriber once that is 5 minutes old and nobody holds it. The push-to-talk service calls a `warm_model` hook after the mic starts.

**Tech Stack:** Rust, Tauri 2.

**Spec:** docs/superpowers/specs/2026-12-15-load-model-on-demand-design.md

## Global Constraints

- Idle limit 5 min (`MODEL_IDLE_LIMIT`), checked every 30 s; global wait poll 20 ms.
- Mic starts before the load. Never a second model. Never drop a model in use.
- Log ids, sizes and durations only. clippy `-D warnings`, `cargo fmt`.

## Review Focus

- Press during an app job: no second load, the dictation still waits and is copied only.
- Release before the load ends: one load, not two, and `waited` stays false.
- Load fails or panics on press: the claim is released and the release reports the error.
- Mic fails to start: no load.
- Idle check racing a press: the decision is taken under the slot lock.

### Task 1: Idle and warm-up rules

**Files:** Modify and test `src-tauri/src/global_dictation/shared_transcriber.rs`

**Interfaces — Produces:**
- `claim_for_warmup<T>(slot: &Mutex<Option<T>>, marks: &Arc<HolderMarks>) -> Result<Option<GlobalClaim>, String>`: `Some` means load now
- `take_if_idle<T>(slot: &Mutex<Option<T>>, marks: &HolderMarks, limit: Duration, now: Instant) -> Result<Option<T>, String>`

- [ ] Failing tests: warm-up claims an empty free slot; not a cached one (and it stays cached); not while an app or global holds it; a warm-up on a cached model counts as use. Idle take returns the model at the limit; not before; not while held; a later claim restarts the count; an empty slot gives `None`.
- [ ] Run `cargo test --lib shared_transcriber`, expect failure to compile on the missing functions.
- [ ] Implement; claims record the time on drop, before clearing their mark.
- [ ] Run again, expect PASS. Commit.

### Task 2: Load on press, drop when idle

**Files:** Modify `src-tauri/src/global_dictation/service.rs` (+ tests), `controller.rs`, `src-tauri/src/lib.rs`, `src-tauri/src/transcribe/whisper.rs`, `README.md`

**Interfaces — Consumes:** Task 1. **Produces:** `Deps.warm_model: Box<dyn Fn() + Send>`

- [ ] Failing service tests: a press warms the model once, after the mic is open, auto-repeat included; a failed mic start does not warm it.
- [ ] Run `cargo test --lib service`, expect failure to compile on `warm_model`.
- [ ] Implement the hook; `controller::enable` takes it beside `transcribe`; `lib.rs` turns `preload_transcriber` into `warm_transcriber`, stops calling it on enable, polls at 20 ms for global, and starts the idle watcher in `setup`.
- [ ] Log load time and idle drop. README sentence in Global dictation.
- [ ] Full suite, clippy, fmt. Commit.
- [ ] Measure the real app idle before and after, and the release-to-text latency; record in the spec.
