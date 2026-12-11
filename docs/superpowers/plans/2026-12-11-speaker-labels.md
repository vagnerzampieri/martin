# Speaker labels (You / Others) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Label each segment of a two-source recording as You or Others, show it as a dialogue, and send the dialogue to summaries and the chat.

**Architecture:** The mix loop also measures each track's level per 100 ms; that activity is stored with the pending recording. When the pending recording's transcription is saved, each segment is labelled by which track was active during it (only if both speakers occur). Labels live in `transcription_segments.speaker`; a dialogue built from labelled segments replaces the plain text in prompts and in the view.

**Tech Stack:** Rust (Tauri 2, rusqlite, hound, serde), Svelte 5 runes, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-11-speaker-labels-design.md`

## Global Constraints

- Whisper runs once per recording, as today; `transcriptions.text` never changes.
- Mic-only recordings, imports, dictation and old transcriptions behave exactly as today (no labels).
- Activity BLOB: 4 bytes per 100 ms frame, mic `u16` LE then system `u16` LE, value `round(rms * 10_000)` clamped to `u16::MAX`, rms over all interleaved samples of the frame normalized by `i16::MAX`; a length not multiple of 4 is a decode error.
- `ACTIVITY_THRESHOLD = 0.005` (RMS). Frame is Others when system ≥ threshold; You when only mic ≥ threshold.
- Segment label: Others when others ≥ you and others > 0; You when you > others; none when no active frame or empty frame range. Labels kept only when both You and Others occur in the recording.
- Stored/serialized speaker values: `"you"`, `"others"`.
- Dialogue prefixes: `"Você: "`, `"Outros: "`; turns separated by `"\n\n"`.
- i18n: `speakerYou` "Você" / "You", `speakerOthers` "Outros" / "Others".
- No new crates or npm packages; log ids, sizes and durations only.

## Review Focus

1. A recording where the mix fell back to mic-only (format mismatch, no system file): no activity stored, no labels, transcription unchanged.
2. Retrying a pending recording after a failed or cancelled transcription: the activity is still there and labels appear.
3. An in-person recording (system track captured but quiet): no labels, plain text (Task 4 test).
4. Segments past the end of the activity or with `end_ms < start_ms`: no label, no panic (Task 4 test).
5. Search highlight inside the dialogue view and the scroll to the first match still work.

---

### Task 1: Speaker on segments

**Files:** Modify `src-tauri/src/transcribe/segment.rs`, `src-tauri/src/db/store.rs` (`replace_segments`, `list_segments`), every `Segment { … }` literal (job.rs, store.rs tests).

**Interfaces:**
- Produces: `#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)] #[serde(rename_all = "lowercase")] pub enum Speaker { You, Others }` in `segment.rs`, with `as_str(self) -> &'static str` and `parse(&str) -> Option<Speaker>`; `Segment` gains `pub speaker: Option<Speaker>` (`from_whisper` sets `None`). `replace_segments` writes it; `list_segments` reads it (unknown text → `None`).

- [ ] **Step 1: Failing tests** in store.rs tests: `segments_keep_their_speaker` (save segments with `Some(You)`, `Some(Others)`, `None` via `complete_with_segments`, `list_segments` returns them equal); in segment.rs: `speaker_serializes_lowercase` (`serde_json::to_value(Speaker::Others) == "others"`), `speaker_parses_what_it_stores`.
- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib segment` — Expected: FAIL to compile.
- [ ] **Step 3: Implement**, updating literals with `speaker: None`.
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: segments carry an optional speaker (#3)`

### Task 2: Measure activity while mixing

**Files:** Create `src-tauri/src/audio/activity.rs`; modify `src-tauri/src/audio/mod.rs`, `audio/mix.rs`, `audio/capture.rs`, `lib.rs` (`stop_recording` destructures the new return).

**Interfaces:**
- Produces:
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct SpeakerActivity { frames: Vec<FrameLevels> }`, `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub struct FrameLevels { pub mic: u16, pub system: u16 }`; `SpeakerActivity::new(frames)`, `frames(&self) -> &[FrameLevels]`, `to_blob(&self) -> Vec<u8>`, `from_blob(&[u8]) -> Result<SpeakerActivity, String>`.
  - `pub const FRAME_MS: i64 = 100;`
  - `pub struct ActivityMeter` with `new(sample_rate: u32, channels: u16) -> Self`, `push(&mut self, mic: i16, system: i16)` (one interleaved sample of each track), `finish(self) -> SpeakerActivity` (flushes a partial last frame).
  - `mix_wav_files(...) -> Result<SpeakerActivity, String>`.
  - `pub struct FinalizedRecording { pub path: PathBuf, pub activity: Option<SpeakerActivity> }`; `finalize_recording(result) -> Result<FinalizedRecording, String>` (activity only when the mix succeeded).

- [ ] **Step 1: Failing tests** (activity.rs): `meter_reports_one_frame_per_100_ms` (rate 1000, 1 channel, 250 samples → 3 frames); `meter_measures_rms_per_track` (frame of constant mic 16384 and system 0 → mic level `round(16384/32767*10000)` = 5000, system 0); `meter_counts_every_channel_in_a_frame` (rate 1000, 2 channels: a frame is 200 samples); `blob_round_trips`; `blob_is_four_little_endian_bytes_per_frame` (`FrameLevels{mic:1,system:258}` → `[1,0,2,1]`); `blob_of_odd_length_is_rejected`; `levels_are_clamped_to_u16` (via a helper `level(rms: f32) -> u16`: `level(10.0) == u16::MAX`). In mix.rs: `mix_reports_the_activity_of_each_track` (existing fixture helpers; mic loud, system silent → every frame mic > 0, system == 0).
- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib audio::` — Expected: FAIL to compile.
- [ ] **Step 3: Implement**; update `finalize_recording` and `stop_recording` (keep the path; pass activity on to Task 3 — until then bind it as `_activity`).
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: measure each track's activity while mixing (#3)`

### Task 3: Keep the activity with the pending recording

**Files:** Modify `src-tauri/src/db/store.rs`, `src-tauri/src/lib.rs` (`stop_recording`, `import_audio_file`).

**Interfaces:**
- Consumes: `SpeakerActivity` (Task 2).
- Produces: column `pending_recordings.speaker_activity BLOB` (idempotent `ALTER TABLE` like `audio_path`); `Store::save_pending(&self, file_path: &str, duration_secs: f64, activity: Option<&SpeakerActivity>) -> Result<i64, String>`; `Store::pending_speaker_activity(&self, id: i64) -> Result<Option<SpeakerActivity>, String>` (a BLOB that fails to decode is logged with `warn!` and read as `None`).

- [ ] **Step 1: Failing tests**: `pending_keeps_its_speaker_activity`, `pending_without_activity_reads_none`, `undecodable_activity_reads_none` (write 3 bytes directly), `speaker_activity_migration_is_idempotent` (open twice).
- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib store::tests::pending` — Expected: FAIL to compile.
- [ ] **Step 3: Implement**; `stop_recording` passes `finalized.activity.as_ref()`; imports pass `None`; update other `save_pending` callers with `None`.
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: keep speaker activity with the pending recording (#3)`

### Task 4: Label segments when the transcription is saved

**Files:** Create `src-tauri/src/transcribe/speakers.rs`; modify `transcribe/mod.rs`, `transcribe/job.rs` (`JobKind::PendingFile` gains `activity: Option<SpeakerActivity>`; `save_completion` labels before storing), `lib.rs` (`transcribe_pending_recording` loads `pending_speaker_activity`).

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces: `pub const ACTIVITY_THRESHOLD: f32 = 0.005;` `pub fn label_segments(segments: &[Segment], activity: &SpeakerActivity) -> Vec<Segment>` (applies the Global Constraints rules, including the both-speakers rule; returns the segments with `speaker` set or all `None`).

- [ ] **Step 1: Failing tests** (speakers.rs, frames built directly with `SpeakerActivity::new`; threshold 0.005 ≙ level 50):
  - `system_voice_is_others_and_mic_only_voice_is_you` (two segments).
  - `echo_on_the_mic_is_still_others` (both tracks loud → Others).
  - `a_tie_goes_to_others`.
  - `a_segment_with_no_active_frame_gets_no_label`.
  - `only_you_in_the_recording_means_no_labels` (in-person class).
  - `only_others_in_the_recording_means_no_labels`.
  - `segments_past_the_activity_or_reversed_get_no_label`.
  - `frames_cover_start_to_end_inclusive` (segment 0..=250 ms reads frames 0,1,2).
  - job.rs: `pending_file_completion_stores_labelled_segments` (extend the existing `pending_file_job` helper with an activity; after `save_completion`, `list_segments` carries speakers) and `pending_file_without_activity_stores_no_labels`.
- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib speakers` — Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cd src-tauri && cargo test --lib` — Expected: PASS.
- [ ] **Step 5: Commit** `feat: label segments as You or Others from track activity (#3)`

### Task 5: Dialogue for summaries and the chat

**Files:** Modify `src-tauri/src/transcribe/speakers.rs`, `src-tauri/src/db/store.rs`, `src-tauri/src/lib.rs`.

**Interfaces:**
- Produces: `pub fn dialogue(segments: &[Segment]) -> Option<String>` (Global Constraints format; unlabelled segments continue the current turn; leading unlabelled segments form an unprefixed paragraph; segment texts joined by a space within a turn); `Store::prompt_text(&self, id: i64) -> Result<String, String>` — the dialogue of its segments when there is one, else `get(id)?.text`. `summarize_transcription` and `ask_about_transcription` read `prompt_text` instead of `.text` (the chat still checks `empty_transcript` on it).

- [ ] **Step 1: Failing tests**: `no_labels_means_no_dialogue`; `consecutive_segments_of_a_speaker_form_one_turn` (`You a`, `You b`, `Others c` → `"Você: a b\n\nOutros: c"`); `unlabelled_segments_continue_the_turn`; `leading_unlabelled_segments_have_no_prefix` (`None x`, `You y` → `"x\n\nVocê: y"`); store: `prompt_text_is_the_dialogue_when_labelled`, `prompt_text_is_the_text_otherwise`.
- [ ] **Step 2: Run** `cd src-tauri && cargo test --lib dialogue prompt_text` — Expected: FAIL to compile.
- [ ] **Step 3: Implement** and switch the two commands.
- [ ] **Step 4: Run** `cd src-tauri && cargo test && cargo clippy --all-targets -- -D warnings && cargo fmt --check` — Expected: all pass.
- [ ] **Step 5: Commit** `feat: summaries and chat read the labelled dialogue (#3)`

### Task 6: Dialogue view

**Files:** Create `src/lib/dialogue.js`, `src/lib/dialogue.test.js`; modify `src/lib/TranscriptionView.svelte`, `src/lib/i18n.js`, `README.md`, `CLAUDE.md`.

**Interfaces:**
- `toTurns(segments) -> Array<{ speaker: "you" | "others" | null, text: string }>` — same grouping rules as Rust `dialogue` (consecutive same speaker merge, unlabelled continue the turn, leading unlabelled form a `null` turn); returns `[]` when no segment has a speaker.
- The view: when `transcription.has_segments`, `invoke("list_segments", { id })` on mount; when `toTurns` is non-empty, render turns (speaker name from i18n, distinct style per speaker, highlight via `splitHighlighted(turn.text, findMatches(turn.text, highlight))`) in place of the plain `<pre>`; otherwise unchanged. The scroll-to-first-mark runs after the turns render.

- [ ] **Step 1: Failing tests** (`dialogue.test.js`): the four grouping cases mirroring Task 5, plus `[]` without speakers; translations test for `speakerYou`, `speakerOthers` in pt and en.
- [ ] **Step 2: Run** `npx vitest run src/lib/dialogue.test.js` — Expected: FAIL (module missing).
- [ ] **Step 3: Implement `dialogue.js`, i18n keys.**
- [ ] **Step 4: Run** `npx vitest run src/lib/dialogue.test.js` — Expected: PASS.
- [ ] **Step 5: Wire the view**, update README (feature line, tree: `audio/activity.rs`, `transcribe/speakers.rs`) and CLAUDE.md (Audio Pipeline bullet).
- [ ] **Step 6: Run** `npm test && npm run check` — Expected: all pass, 0 errors.
- [ ] **Step 7: Commit** `feat: show labelled transcriptions as a dialogue (#3)`
