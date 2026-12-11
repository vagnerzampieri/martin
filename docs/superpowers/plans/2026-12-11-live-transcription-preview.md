# Live Transcription Preview Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** An opt-in toggle on the recording screen that shows a live transcript of microphone + system audio while recording, without changing what is recorded or stored.

**Architecture:** A new `live_preview` module. Pure units (`LiveMixer`, `PreviewWindow`, `SystemTail`) are driven by a `PreviewPipeline` that one worker thread ticks every 500 ms. The pipeline reads a mic tap in `AudioCapture` and the growing `.sys.wav`, and runs Whisper through an injected runner. The runner takes the shared transcriber per pass and skips when someone else has it. The frontend adds a toggle, a persisted setting and a `LivePreview.svelte` panel fed by `preview://` events.

**Tech Stack:** Rust (Tauri 2, cpal, whisper-rs, rusqlite), Svelte 5, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-11-live-transcription-preview-design.md`

## Global Constraints

- The preview never writes to SQLite and never alters `*.mic.wav`, `*.sys.wav` or the mixed WAV.
- With the toggle off, the only extra work in the mic callback is one relaxed atomic load.
- Poll every 500 ms. Run a pass at ≥ 2 s of window audio. Commit on 10 consecutive silent polls with separator `"\n\n"`. Roll over when the window exceeds 30 s (`30 * 16000` mono samples) with separator `" "`.
- Mixer lag limit: 1 s of interleaved audio (`sample_rate * channels` samples).
- The preview never waits for the transcriber and never loads a model while anyone holds one.
- Events: `preview://segment` `{ stableText, provisionalText }` and `preview://status` `{ state: "waiting" | "live" }`.
- Setting key `live_preview`, values `"1"`/`"0"`, off by default.
- Logs carry ids, sizes and durations only, never transcript text. Use the `log` macros (CLAUDE.md).
- Strings: pt `"Mostrar transcrição ao vivo"`, `"Aguardando a transcrição em andamento terminar…"`; en `"Show live transcription"`, `"Waiting for the transcription in progress to finish…"`.
- Dictation (`dictation.rs`, Dictation tab, global dictation) is not modified.
- Commits are in English with no Co-Authored-By line. Run `cargo fmt` and `cargo clippy` before each Rust commit.

## Review Focus

1. **`pw-record` has not created `.sys.wav` yet when the preview starts.** The preview is enabled right after `start_recording`. The tail must keep retrying and must not turn the preview mic-only for good. Covered by a `SystemTail` test in Task 3.
2. **The system source stalls (nothing playing) or is absent.** The mic text must keep flowing. Covered by the mixer lag test in Task 2.
3. **The toggle is flipped off and on fast, or stop is pressed mid-pass.** There must be no second worker, no deadlock on the capture lock and no event after stop. Covered by the idempotency and stop-join tests in Task 6.
4. **The transcriber is held by a finalize job for minutes.** The window must stay bounded, show "waiting", and resume with fresh audio. Covered by `PreviewWindow` tests in Task 4.
5. **A whisper error or panic in a pass.** The worker must survive, return the transcriber to the slot and keep the claim balanced. Covered by the runner test in Task 6.

---

### Task 1: Remembered toggle setting

**Files:**
- Create: `src-tauri/src/db/store/live_preview.rs`
- Modify: `src-tauri/src/db/store.rs` (add `mod live_preview;` next to `mod titles;`)

**Interfaces:**
- Produces: `Store::live_preview_enabled(&self) -> Result<bool, String>`, `Store::set_live_preview(&self, enabled: bool) -> Result<(), String>`. Same shape as `db/store/titles.rs`.

- [ ] **Step 1: Write the failing tests** in `live_preview.rs`, with the temp-store helper as in `titles.rs`: `live_preview_is_off_by_default` asserts `!store.live_preview_enabled().unwrap()`. `live_preview_setting_round_trips` sets true and asserts true, then sets false and asserts false.
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml live_preview` and expect FAIL (methods missing).
- [ ] **Step 3: Implement** both methods with key `live_preview` via `get_setting`/`set_setting`.
- [ ] **Step 4: Run** the same command and expect 2 passed.
- [ ] **Step 5: Commit** `feat: remember the live preview toggle (#10)`.

### Task 2: LiveMixer

**Files:**
- Create: `src-tauri/src/live_preview/mod.rs` (module root, `pub mod mixer;` for now)
- Create: `src-tauri/src/live_preview/mixer.rs`
- Modify: `src-tauri/src/lib.rs` (add `mod live_preview;`)

**Interfaces:**
- Produces: `pub struct LiveMixer`, `LiveMixer::new(lag_limit: usize, with_system: bool) -> Self`, `push_mic(&mut self, samples: &[i16])`, `push_system(&mut self, samples: &[i16])`, `drain(&mut self) -> Vec<i16>`. Samples are interleaved.

Rules: with `with_system == false`, `drain` returns the whole mic queue. Otherwise it returns the common prefix summed sample by sample with clamping to the i16 range, the same rule as `mix.rs`. When one queue is longer than the other by more than `lag_limit`, the leading part of the longer queue beyond the limit is drained as is, before the mixed prefix. That keeps the newest `lag_limit` samples waiting for the other source.

- [ ] **Step 1: Write the failing tests**:
  - `mixes_the_common_prefix`: mic `[1, 2, 3]` and sys `[10, 20]` give `[11, 22]`, and the mic `3` stays queued. A later `push_system(&[30])` then drain gives `[33]`.
  - `clamps_the_sum`: mic `[i16::MAX]` and sys `[1]` give `[i16::MAX]`.
  - `drains_a_lagging_source_beyond_the_limit`: with `new(4, true)`, push 10 mic samples `1..=10` and no system, and drain gives `[1, 2, 3, 4, 5, 6]`. The 4 newest stay queued.
  - `mic_only_drains_everything`: with `new(4, false)`, push `[5, 6]` and drain gives `[5, 6]`. A `push_system` in mic-only mode is ignored.
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml live_preview::mixer` and expect FAIL.
- [ ] **Step 3: Implement** with two `VecDeque<i16>` queues.
- [ ] **Step 4: Run** and expect 4 passed.
- [ ] **Step 5: Commit** `feat: mix live preview sources with a lag limit (#10)`.

### Task 3: SystemTail

**Files:**
- Create: `src-tauri/src/live_preview/system_tail.rs` (and add `pub mod system_tail;` to `live_preview/mod.rs`)

**Interfaces:**
- Produces: `pub struct SystemTail`, `SystemTail::new(path: PathBuf, channels: u16) -> Self` (does no I/O), `read_new(&mut self) -> Vec<i16>`.

Behaviour of `read_new`:
- When the file is missing, or the `data` tag is not within the first 4096 bytes yet, return empty and retry on the next call.
- On the first call that finds the header, set the read offset to the file's current length aligned down to a whole frame (`channels * 2` bytes) past the data start. That is the no-backfill rule; when the file holds only the header, the offset is the data start.
- On later calls, return the whole frames appended since the last offset as little-endian i16 and advance by that many bytes. A partial trailing frame stays for the next call.
- I/O errors are logged at `warn` once and return empty.

- [ ] **Step 1: Write the failing tests.** Use a helper that writes the 44-byte header `RIFF....WAVEfmt ` + 16-byte PCM fmt + `data....` into a tempfile, plus a helper that appends i16 LE frames.
  - `returns_nothing_until_the_file_exists`: `new` on a missing path, `read_new()` is empty. Create the file with the header only and `read_new()` is empty. Append `[1, 2]` with `channels = 2` and `read_new()` gives `[1, 2]`.
  - `skips_audio_written_before_it_first_saw_the_header`: the file has header + `[7, 8, 9, 10]` before the first read (`channels = 2`), so the first read is empty. Append `[1, 2]` and the next read gives `[1, 2]`.
  - `keeps_a_partial_frame_for_the_next_read`: with `channels = 2`, the first read is empty. Append 3 samples' bytes (`[1, 2, 3]`) and read gives `[1, 2]`. Append `[4]` and read gives `[3, 4]`.
  - `waits_for_the_data_tag`: a file holding only `RIFF....WAVE` reads empty. Complete the header, append `[5, 6]` (`channels = 2`), and a read gives `[5, 6]`.
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml live_preview::system_tail` and expect FAIL.
- [ ] **Step 3: Implement** with `std::fs::File`, seek and read. Keep no file handle between calls, or keep one; both are fine.
- [ ] **Step 4: Run** and expect 4 passed.
- [ ] **Step 5: Commit** `feat: read system audio from the growing pw-record file (#10)`.

### Task 4: PreviewWindow

**Files:**
- Create: `src-tauri/src/live_preview/window.rs` (and add `pub mod window;`)

**Interfaces:**
- Produces:
  - `pub struct PreviewWindow`, `PreviewWindow::new() -> Self`.
  - `push(&mut self, chunk: &[f32]) -> bool`: appends one poll of mono 16 kHz audio and returns true when a pass should run now.
  - `audio(&self) -> &[f32]`.
  - `pass_done(&mut self, text: &str) -> (PreviewText, Option<PreviewStatus>)`.
  - `pass_skipped(&mut self) -> Option<PreviewStatus>`.
  - `#[derive(Debug, Clone, PartialEq, serde::Serialize)] #[serde(rename_all = "camelCase")] pub struct PreviewText { pub stable_text: String, pub provisional_text: String }`.
  - `#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)] #[serde(rename_all = "lowercase")] pub enum PreviewStatus { Waiting, Live }`.

Rules, with constants `MIN_PASS_SAMPLES = 2 * 16000`, `MAX_WINDOW_SAMPLES = 30 * 16000` and `PARAGRAPH_SILENT_POLLS = 10`:
- `push` counts a chunk as silent when it is empty or `vad::is_silent(vad::rms(chunk))`.
- After the 10th consecutive silent poll with a non-empty window: if a pass text exists, commit it with `"\n\n"`; clear the window either way.
- If the window exceeds the max before any pass text exists, clear it.
- Return true when the window holds ≥ min samples, has grown since the last pass, and it is not the case that the chunk is silent while a pass already ran on this window.
- `pass_done` stores the text as provisional. It returns `stable_text = normalize(committed)` and `provisional_text = normalize(text)`. If the window exceeds the max, it commits the text with `" "` and clears the window. The status is `Some(Live)` only when the previous pass was skipped.
- `pass_skipped` clears the window audio (it is discarded) and returns `Some(Waiting)` only on the first skip in a row.
- Committed segments join with the separator chosen when they were committed. The first segment has no leading separator.

- [ ] **Step 1: Write the failing tests** (build speech as `vec![0.5; n]` and silence as `vec![0.0; n]`):
  - `no_pass_under_two_seconds`: push 1 s of speech and get false; push another 1 s and get true.
  - `silent_chunk_after_a_pass_does_not_trigger_another`: 2 s of speech gives true, then `pass_done("oi")`. Pushing 0.5 s of silence gives false.
  - `ten_silent_polls_commit_a_paragraph`: 2 s of speech, `pass_done("primeira frase")`, then push silence 10 times; `audio()` is empty. Then 2 s of speech gives true, and `pass_done("segunda")` returns `stable_text == "Primeira frase"` and `provisional_text == "Segunda"`. Then trigger another paragraph commit and a pass `"terceira"`; `stable_text` contains `"Primeira frase\n\nSegunda"`.
  - `window_rolls_over_after_thirty_seconds`: push 31 s of speech in 0.5 s chunks, calling `pass_done("a")` whenever push returns true. After the last pass, `audio()` is empty and the next pass's `stable_text` ends with `"A"`.
  - `window_never_exceeds_thirty_seconds_without_text`: push 31 s of speech in chunks without calling `pass_done`, then assert `audio().len() <= 30 * 16000`.
  - `skipped_pass_discards_audio_and_reports_waiting_once`: 2 s of speech, `pass_skipped()` gives `Some(Waiting)` and `audio()` is empty. A second skip gives `None`. Then 2 s of speech and `pass_done("x")` gives status `Some(Live)`; the next `pass_done` gives `None`.
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml live_preview::window` and expect FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** and expect 6 passed. Adjust the expected capitalisation only if `postprocess::normalize` provably differs; read it first.
- [ ] **Step 5: Commit** `feat: decide live preview passes and commits (#10)`.

### Task 5: Preview acquire rule and mic tap

**Files:**
- Modify: `src-tauri/src/global_dictation/shared_transcriber.rs`
- Create: `src-tauri/src/audio/preview_tap.rs` (and add `pub mod preview_tap;` in `audio/mod.rs`)
- Modify: `src-tauri/src/audio/capture.rs`

**Interfaces:**
- Produces:
  - `pub fn preview_acquire(cached: bool, holders: Holders) -> Acquire`. It returns `Take` when cached, `Load` when not cached and `holders == Holders { global: false, apps: 0 }`, and `Wait` otherwise; the caller skips on `Wait`.
  - `pub fn try_take_for_preview<T>(slot: &Mutex<Option<T>>, marks: &Arc<HolderMarks>) -> Result<Option<(AppClaim, Option<T>)>, String>`, like `try_take_for_app` but with `preview_acquire`.
  - `#[derive(Clone, Default)] pub struct PreviewTap` with `enable(&self)`, `disable(&self)` (also clears the buffer), `offer(&self, data: &[i16])`, `offer_f32(&self, data: &[f32])` (same conversion as the WAV path, `(s * i16::MAX as f32) as i16`), and `take(&self) -> Vec<i16>`.
  - On `AudioCapture`: `preview_tap(&self) -> PreviewTap`, `format(&self) -> (u32, u16)` (sample rate and channels, set in `start`), and `system_audio_path(&self) -> Option<PathBuf>` (Some only when `SystemAudio::start` succeeded).

- [ ] **Step 1: Write the failing tests**:
  - `preview_takes_a_cached_transcriber`, `preview_loads_only_when_nobody_holds_one`, and `preview_skips_when_the_slot_is_empty_and_held`. The last covers both `{global: true, apps: 0}` and `{global: false, apps: 1}`.
  - `try_take_for_preview_returns_none_while_an_app_holds_it`: claim an app on the marks with an empty slot and expect `Ok(None)`.
  - In `preview_tap.rs`: `disabled_tap_collects_nothing` (offer `[1, 2]` and `take()` is empty), `enabled_tap_collects_until_disabled` (enable, offer `[1, 2]`, take gives `[1, 2]`; offer `[3]`, disable, take is empty), and `offer_f32_converts_like_the_wav_writer` (`[1.0, -1.0]` gives `[i16::MAX, -i16::MAX]`).
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml preview` and expect FAIL.
- [ ] **Step 3: Implement.** The tap is an `Arc<AtomicBool>` plus an `Arc<Mutex<Vec<i16>>>`. `offer` returns right after one `Ordering::Relaxed` load when disabled. In `capture.rs`, group the callback's shared handles into `struct StreamSinks { writer: WavWriterHandle, error_flag: Arc<AtomicBool>, tap: PreviewTap }` so `build_input_stream` takes `(device, config, sample_format, sinks)`. Both callbacks call the tap after writing the WAV samples.
- [ ] **Step 4: Run** the preview tests, then the full `cargo test --manifest-path src-tauri/Cargo.toml`, and expect all green (capture and mix tests unchanged).
- [ ] **Step 5: Commit** `feat: preview transcriber rule and mic tap (#10)`.

### Task 6: PreviewPipeline, worker and commands

**Files:**
- Create: `src-tauri/src/live_preview/pipeline.rs`
- Modify: `src-tauri/src/live_preview/mod.rs` (`LivePreview` worker handle)
- Modify: `src-tauri/src/lib.rs`

**Interfaces:**
- Consumes: Tasks 1–5.
- Produces:
  - `pub enum PassResult { Text(String), Busy, Failed(String) }`.
  - `pub enum PreviewEvent { Segment(PreviewText), Status(PreviewStatus) }`.
  - `pub struct PipelineConfig { pub tap: PreviewTap, pub system: Option<SystemTail>, pub sample_rate: u32, pub channels: u16 }`.
  - `PreviewPipeline::new(config: PipelineConfig) -> Self`.
  - `tick(&mut self, run_pass: &mut dyn FnMut(&[f32]) -> PassResult, emit: &mut dyn FnMut(PreviewEvent))`. One tick drains the tap and the tail into the mixer, converts the mixed i16 to f32 (`/ i16::MAX as f32`), runs `dictation::convert_to_mono_16k`, then `window.push`. When a pass is due it calls `run_pass`: `Text` leads to `pass_done` and emits a `Segment` (plus a `Status` if one is returned); `Busy` leads to `pass_skipped`, logs `debug` "live preview pass skipped: transcriber busy" and emits a `Status` if returned; `Failed` is logged at `warn` and emits nothing. Each tick logs at `debug` the window seconds and the pass ms.
  - `LivePreview::start(config: PipelineConfig, run_pass: Box<dyn FnMut(&[f32]) -> PassResult + Send>, emit: Box<dyn FnMut(PreviewEvent) + Send>) -> LivePreview`. It enables the tap and spawns a thread that ticks every 500 ms while a running flag is set.
  - `LivePreview::stop_and_join(self)`. It clears the flag, joins the thread and disables the tap. No event is emitted after it returns.
  - In `lib.rs`:
    - `SendableCapture` becomes `struct SendableCapture { capture: Option<AudioCapture>, preview: Option<LivePreview> }`. Update the existing `guard.0` uses.
    - Commands `get_live_preview`, `set_live_preview(enabled: bool)`, `start_live_preview(language: String)` and `stop_live_preview()` are registered in the `invoke_handler`.
    - `stop_recording` takes the preview out under the lock, joins it after releasing the lock, then stops the streams.

The `lib.rs` runner closure, `preview_pass(app, samples, language, prompt) -> PassResult`, calls `try_take_for_preview`:
- `None` gives `Busy`.
- A `None` cached slot loads the model via `load_downloaded_model`.
- Otherwise it transcribes inside `catch_unwind` as `transcribe_for_global` does, puts the transcriber back, then drops the claim.
- Errors and panics give `Failed`.

`start_live_preview` validates before spawning:
- With no recording it returns the error `"No active recording"`.
- With a preview already running it returns `Ok(())`.
- Without a downloaded model it returns the error `"Whisper model not downloaded"`.
- It logs at `info` `live preview started sources=mic+system|mic-only`; `stop` logs `live preview stopped`.
- Events go out as `preview://segment` and `preview://status`.

- [ ] **Step 1: Write the failing pipeline tests** with a fake runner that records the sample counts it received, and a `Vec<PreviewEvent>` sink:
  - `a_tick_with_two_seconds_of_mic_speech_emits_a_segment`: `sample_rate = 16000`, `channels = 1`, no system tail. Offer 2 s of `i16` value `8000`, tick, and expect one `Segment` with the runner's text, normalized.
  - `a_busy_runner_emits_waiting_once_then_live`: Busy twice gives `[Status(Waiting)]`. Then Text after 2 s more speech gives `Segment` followed by `Status(Live)`.
  - `a_failed_pass_emits_nothing_and_the_next_tick_retries`: `Failed` then `Text` across two ticks with new speech gives exactly one `Segment`.
  - `stop_and_join_emits_nothing_afterwards`: start `LivePreview` with a sink that pushes to an `Arc<Mutex<Vec<_>>>`, offer speech, call `stop_and_join`, record the length, sleep 600 ms, and assert the length is unchanged.
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml live_preview` and expect FAIL.
- [ ] **Step 3: Implement** `pipeline.rs` and `LivePreview`, then wire `lib.rs`.
- [ ] **Step 4: Run** the full `cargo test --manifest-path src-tauri/Cargo.toml`, `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` and `cargo fmt --check`, and expect all clean.
- [ ] **Step 5: Commit** `feat: run the live preview while recording (#10)`.

### Task 7: Frontend toggle and panel

**Files:**
- Create: `src/lib/livePreview.js`, `src/lib/livePreview.test.js`, `src/lib/LivePreview.svelte`
- Modify: `src/lib/Recorder.svelte`, `src/lib/i18n.js`

**Interfaces:**
- Consumes: commands and events from Task 6.
- Produces, in `livePreview.js`:
  - `export const livePreview = writable(emptyPreview())`.
  - `emptyPreview() -> { runs: string[], stable: string, provisional: string, waiting: boolean }`.
  - Pure reducers: `applySegment(state, { stableText, provisionalText })`, `applyStatus(state, { state })`, and `endRun(state)`. `endRun` appends `stable + " " + provisional` (trimmed, skipped when empty) to `runs` and clears the rest.
  - `committedText(state) -> string`, which joins `runs` and the current `stable` with `"\n\n"`, skipping empties.

- [ ] **Step 1: Write the failing Vitest tests** in `livePreview.test.js`:
  - `applySegment` replaces `stable` and `provisional`, and clears `waiting`.
  - `applyStatus({state: "waiting"})` sets `waiting` and `"live"` clears it.
  - `endRun` moves the text into `runs` and an empty run adds nothing.
  - `committedText` joins two runs and the current stable with blank lines.
  - `emptyPreview()` has no text.
- [ ] **Step 2: Run** `npm test -- livePreview` and expect FAIL.
- [ ] **Step 3: Implement the helper**, then the UI:
  - `LivePreview.svelte` listens to both events while mounted and updates the store through the reducers. It renders `committedText` with the provisional text in a muted style, or the waiting string when `waiting`, and auto-scrolls to the bottom. Scoped CSS uses existing CSS variables.
  - In `Recorder.svelte`, the toggle checkbox loads its value with `get_live_preview` on mount. On change it calls `set_live_preview`; while recording, it also calls `start_live_preview({ language: locale })` or `stop_live_preview` and, on stop, `endRun`.
  - `startRecording` resets the store to `emptyPreview()` and, when the toggle is on, calls `start_live_preview` after `start_recording`. If that call fails, show the error, uncheck the toggle without saving, and keep recording.
  - `stopRecording` calls `endRun` before stopping.
  - Render `<LivePreview/>` under the recording status only while recording and toggled on.
  - In i18n, add the keys `livePreview` and `livePreviewWaiting` in pt and en with the exact strings from Global Constraints.
- [ ] **Step 4: Run** `npm test` and `npm run check` and expect all passed and 0 errors.
- [ ] **Step 5: Commit** `feat: live preview toggle and panel (#10)`.

### Task 8: Docs

**Files:**
- Modify: `README.md` (feature list and architecture entries for `live_preview/` and `audio/preview_tap.rs`)
- Modify: `CLAUDE.md` (one sentence in Audio Pipeline: the optional live preview taps the mic, tails `.sys.wav` and never stores text)

- [ ] **Step 1: Edit** both files in English, the language they use today.
- [ ] **Step 2: Run** `cargo test --manifest-path src-tauri/Cargo.toml && npm test` and expect green.
- [ ] **Step 3: Commit** `docs: live transcription preview (#10)`.
