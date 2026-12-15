# Dictation Survives Navigation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Leaving the Dictation tab loses nothing and locks nothing.

**Spec:** docs/superpowers/specs/2026-12-15-dictation-survives-navigation-design.md

## Review Focus

- The job ends, is cancelled or fails while another tab is open.
- A pending recording's events must not touch an idle or running dictation.
- A second dictation after the first starts clean.
- A failed stop or start leaves a state the user can act on.

### Task 1: The session store

**Files:** create `src/lib/dictationSession.js`, `src/lib/dictationSession.test.js`

**Interfaces:** `dictation` (readable store: `phase`, `error`, `stableText`, `provisionalText`, `liveText`, `elapsed`, `percent`, `jobLabel`, `peak`, `activity`), `isFinalizing(phase)`, `startDictation()`, `stopDictation()`, `cancelDictation()`

- [ ] Failing tests with `invoke` and `listen` mocked, one per Review Focus line.
- [ ] Implement, run Vitest, commit.

### Task 2: The screens use it

**Files:** modify `src/lib/Dictation.svelte`, `src/routes/+page.svelte`, `src/lib/Recorder.svelte`, `README.md`; delete `src/lib/appBusy.js`; create `src/lib/Dictation.ssr.test.js`

- [ ] Failing SSR tests: a first render during a dictation shows Stop and the text; during finalize shows the progress.
- [ ] Implement, run Vitest and svelte-check, repeat both scenarios in the real app, commit.
