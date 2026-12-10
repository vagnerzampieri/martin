# Transcription Segments Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Persist whisper's timestamped segments for recordings and imports, so #2 and #3 share one model.

**Architecture:** A plain `Segment` type flows from the whisper segment callback, through `run_finalize_dictation` (which normalizes each segment's text), into `finish_job`, which writes text + segments + status in one SQLite transaction for `JobKind::PendingFile` only. A new `transcription_segments` table cascades on delete, with `PRAGMA foreign_keys = ON`.

**Tech Stack:** Rust, rusqlite, whisper-rs 0.14.4, Tauri 2.

**Spec:** `docs/superpowers/specs/2026-12-08-transcription-segments-design.md`

## Global Constraints

- `transcriptions.text` must be produced exactly as today: `postprocess::normalize` over the joined accumulator. Segments never feed back into it.
- whisper.cpp timestamps are in units of 10 ms: `start_ms = t0 * 10`, `end_ms = t1 * 10`.
- Segments are stored only for `JobKind::PendingFile` (recording and import). `JobKind::Dictation` stores none.
- `speaker` column exists, nullable, always NULL in this change.
- Commits in English, Conventional Commits, no `Co-Authored-By` line. `cargo fmt`, `cargo clippy` clean, `cargo test` green.

## Review Focus

1. Opening a database created by the previous version (no segments table, FK pragma off) must succeed and keep all rows — Task 1 `upgrade_from_previous_schema_keeps_rows`.
2. Re-running a transcription for the same id must not duplicate segments — Task 1 `complete_with_segments_replaces_previous_segments`.
3. Whisper emitting a non-speech or whitespace-only segment must not create an empty row — Task 3 `push_segment_drops_text_that_normalizes_to_empty`.
4. `Store::delete` of a transcription that has segments must succeed (FK on) and leave no orphans — Task 1 `deleting_transcription_deletes_its_segments`.
5. In-app dictation's finish must not write tail-relative timestamps — Task 3 `dictation_jobs_store_no_segments`.

---

### Task 1: Segment type and storage

**Files:**
- Create: `src-tauri/src/transcribe/segment.rs` (register in `transcribe/mod.rs`)
- Modify: `src-tauri/src/db/store.rs` (`Store::new`, new methods, tests)

**Interfaces:**
- Produces: `pub struct Segment { pub start_ms: i64, pub end_ms: i64, pub text: String }` deriving `Debug, Clone, PartialEq`.
- Produces: `Store::complete_with_segments(&self, id: i64, text: &str, duration_secs: f64, segments: &[Segment]) -> Result<(), String>` — in one transaction (`conn.unchecked_transaction()`): update text + duration, delete existing segments for `id`, insert `segments` in order, set `status='complete'`. Err if `id` not found (nothing written).
- Produces: `Store::list_segments(&self, transcription_id: i64) -> Result<Vec<Segment>, String>` ordered by `start_ms, id`.

- [ ] **Step 1: Write failing tests in `store.rs`**

```rust
fn seg(s: i64, e: i64, t: &str) -> Segment { Segment { start_ms: s, end_ms: e, text: t.into() } }

#[test] fn complete_with_segments_stores_text_status_and_segments() {
    // insert_partial → complete_with_segments(id, "Olá mundo.", 3.0, &[seg(0,1500,"Olá"), seg(1500,3000,"mundo.")])
    // get(id).text == "Olá mundo.", status == "complete", duration_secs == 3.0
    // list_segments(id) == both segments in order
}
#[test] fn complete_with_segments_replaces_previous_segments() { /* call twice; second with 1 segment → list_segments len 1 */ }
#[test] fn complete_with_segments_on_missing_id_errors_and_writes_nothing() { /* id 999 → Err; no rows in transcription_segments */ }
#[test] fn deleting_transcription_deletes_its_segments() { /* delete(id) Ok; count(*) WHERE transcription_id=id == 0 */ }
#[test] fn transcription_without_segments_lists_empty() { /* save(...) → list_segments == [] */ }
#[test] fn upgrade_from_previous_schema_keeps_rows() {
    // build a DB file with the pre-change `transcriptions` schema + 1 row (follow the existing upgrade tests ~line 815),
    // Store::new opens it, get(row) unchanged, list_segments(row) == [], foreign_keys pragma reads 1
}
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml store::` — expected: compile failure (no `Segment`, no methods).

- [ ] **Step 3: Implement.** In `Store::new`, right after the `synchronous` pragma: `pragma_update(None, "foreign_keys", "ON")`. After the existing migrations:

```sql
CREATE TABLE IF NOT EXISTS transcription_segments (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    transcription_id INTEGER NOT NULL REFERENCES transcriptions(id) ON DELETE CASCADE,
    start_ms INTEGER NOT NULL,
    end_ms INTEGER NOT NULL,
    text TEXT NOT NULL,
    speaker TEXT
);
CREATE INDEX IF NOT EXISTS idx_transcription_segments_transcription_id
    ON transcription_segments(transcription_id);
```

Then the two methods per Interfaces.

- [ ] **Step 4: Run** the same command — expected: PASS, plus the full suite still green.

- [ ] **Step 5: Commit** `feat(db): store timestamped transcription segments`

---

### Task 2: Whisper callback forwards timed segments

**Files:**
- Modify: `src-tauri/src/transcribe/segment.rs`, `src-tauri/src/transcribe/whisper.rs:129-182` and its signature test (~line 417)

**Interfaces:**
- Consumes: `Segment` (Task 1).
- Produces: `Segment::from_whisper(t0: i64, t1: i64, text: &str) -> Segment` (centiseconds → ms, text kept as-is).
- Produces: `transcribe_with_callbacks`'s `on_segment` bound becomes `S: FnMut(Segment) + Send + 'static`, called with `Segment::from_whisper(data.start_timestamp, data.end_timestamp, &data.text)`. Return value unchanged.

- [ ] **Step 1: Failing test in `segment.rs`:** `from_whisper_converts_centiseconds_to_ms` — `from_whisper(150, 320, " Olá")` == `Segment { start_ms: 1500, end_ms: 3200, text: " Olá".into() }`. Update the signature test closure to `|_seg: Segment| {}`.
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml segment` — expected: FAIL (no `from_whisper`).
- [ ] **Step 3: Implement** `from_whisper` and the callback change. `job.rs` will not compile until Task 3; adapt its closure minimally (`move |seg: Segment|` using `&seg.text`) so the tree builds.
- [ ] **Step 4: Run** full `cargo test` — expected: PASS.
- [ ] **Step 5: Commit** `feat(transcribe): forward segment timestamps from whisper`

---

### Task 3: Collect segments in finalize and persist them for recordings and imports

**Files:**
- Modify: `src-tauri/src/transcribe/job.rs` (`FinalizeOutcome`, `run_finalize_dictation`, `finish_job`, tests)
- Modify: `src-tauri/src/lib.rs` only if it constructs `FinalizeOutcome::Complete` (it does not today; `stop_dictation`'s fast path keeps `update_text` + `mark_complete`).

**Interfaces:**
- Consumes: `Segment`, `Store::complete_with_segments` (Task 1), `on_segment(Segment)` (Task 2).
- Produces: `FinalizeOutcome::Complete { final_text: String, duration_secs: f64, segments: Vec<Segment> }`.
- Produces: `fn push_segment(segments: &mut Vec<Segment>, seg: Segment)` — sets `seg.text = postprocess::normalize(seg.text.trim())`; drops it if the result is empty.
- Produces: `fn segments_to_store<'a>(kind: &JobKind, segments: &'a [Segment]) -> &'a [Segment]` — `segments` for `PendingFile`, `&[]` for `Dictation`.

- [ ] **Step 1: Failing tests in `job.rs`:**

```rust
#[test] fn push_segment_normalizes_text() {
    // push_segment(&mut v, Segment{start_ms:0,end_ms:900,text:"  olá , mundo".into()})
    // v[0].text == postprocess::normalize("olá , mundo"), timestamps unchanged
}
#[test] fn push_segment_drops_text_that_normalizes_to_empty() { /* "   " → v.is_empty() */ }
#[test] fn pending_file_jobs_store_their_segments() { /* segments_to_store(&PendingFile{..}, &[a]) == [a] */ }
#[test] fn dictation_jobs_store_no_segments() { /* segments_to_store(&JobKind::Dictation, &[a]).is_empty() */ }
```

- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml job::` — expected: compile failure.
- [ ] **Step 3: Implement.** In `run_finalize_dictation` keep an `Arc<Mutex<Vec<Segment>>>` next to `accumulated`; the `on_segment` closure appends to the text accumulator exactly as today (using `seg.text`) and calls `push_segment` on a clone. The success arm and the error-with-fallback arm return the collected segments; the prefix-only path returns `segments: vec![]`. In `finish_job`'s `Complete` arm replace `update_text` + `mark_complete` with `complete_with_segments(id, &final_text, duration_secs, segments_to_store(&job.kind, &segments))`, keeping the rest (WAV removal, `delete_pending`, emit) as is.
- [ ] **Step 4: Run** `cargo fmt && cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings && cargo test --manifest-path src-tauri/Cargo.toml` — expected: clean and all green.
- [ ] **Step 5: Commit** `feat(transcribe): persist segments for recordings and imports`
