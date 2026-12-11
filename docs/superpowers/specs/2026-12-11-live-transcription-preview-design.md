# Live transcription preview while recording — design

Issue: #10. Status: draft for approval.

## Intent

Today a recording is only transcribed after it stops, and only when the user
clicks "transcribe" on the pending recording. In a long meeting or class the
user wants to *see* what is being said while it happens. Live decoding costs
CPU and is less accurate than a batch pass, so it is an opt-in layer on top of
recording, not a new mode: a toggle the user can flip before or during a
recording. The preview is ephemeral. What gets stored is still the batch
transcription of the full mixed audio, exactly as today.

## Goals

- A "Show live transcription" toggle on the recording screen, usable before
  and during a recording.
- While it is on, the preview shows text for **both sources**: the microphone
  and the system audio (the other side of an online meeting or class). The
  final transcription has both, so a preview with only half the conversation
  would mislead.
- Turning it off mid-recording stops the work at once; turning it on again
  resumes from that moment.
- The toggle remembers the last choice across recordings and app restarts.

## Non-goals

- No change to what is stored. The preview never writes to SQLite; stop still
  produces a pending recording and the user transcribes it as today.
- No backfill: turning the preview on at minute 20 does not transcribe minutes
  0–20.
- No change to the Dictation tab or to global dictation behaviour.
- No speaker separation, no per-source labels in the preview.

## Anti-goals (failure even if it works)

- Recording with the toggle off behaves differently or costs more CPU than
  today.
- The preview corrupts, delays or alters the recorded WAV files.
- The preview starves global dictation: a hotkey press must not wait for the
  whole recording to end.
- The preview itself loads a second Whisper model into memory. (Another app
  path — the Dictation tab started mid-pass — may still load its own, as app
  paths already do among themselves today; see "Calls made".)
- Transcript text reaches the log file.

## Constraints found in the code

- Microphone audio passes through memory in the cpal callback in
  `audio/capture.rs` before it is written to `*.mic.wav`.
- System audio exists only as `*.sys.wav`, written by a `pw-record`
  subprocess, in the mic's rate and channel count, s16 interleaved
  (`audio/system/pipewire.rs`). Verified on this machine: the file grows in
  real time (~192 KB/s at 48 kHz stereo) and starts with a standard 44-byte
  RIFF/`fmt `/`data` header whose size fields are only fixed when
  `pw-record` exits.
- One Whisper transcriber is shared through the slot in `AppState` and the
  rules in `global_dictation/shared_transcriber.rs`. `app_acquire` loads a
  second model when the slot is empty and global dictation does not hold it.
- `dictation.rs` has the live engine (500 ms polling, RMS silence gate,
  re-transcribe the growing window, commit on long pauses and on size
  rollover). Its loop is wired to the dictation session: it persists a partial
  row, emits `dictation://` events and hands off final audio. It has no unit
  tests.
- Settings use the `settings` table through `Store::get_setting`/
  `set_setting`, as auto titles do (`db/store/titles.rs`).

## Approaches

1. **Reuse `run_transcription_loop` as is**, by parametrising its sinks
   (events, persistence). Least new code, but it changes an untested 16-param
   function that the Dictation tab — the main user's daily tool — depends on.
2. **New `live_preview` module built from the dictation engine's parts**
   (`convert_to_mono_16k`, `vad`, `postprocess::normalize`, `Transcriber`)
   and its strategy, with the decisions in small pure units that have tests.
   Dictation stays untouched. Some duplication of the windowing idea.
3. **Extract a shared windowing core and move both to it.** The right end
   state if the two loops converge, but it refactors dictation before the
   preview has proven what the shared shape is.

**Chosen: 2.** It honours "zero regression risk" for both recording and
dictation, and the duplication is cheaper than guessing the shared
abstraction now. Converging dictation onto the preview's units is a possible
follow-up once both exist. (The issue says "through the existing dictation
engine"; this reuses the engine's primitives and strategy rather than its
function, for the reason above.)

## Design

### Audio path

```
cpal callback ──► mic.wav (unchanged)
      └─(if tap enabled)──► mic tap buffer (i16)
pw-record ──► sys.wav (unchanged)
                 └─ SystemTail reads new frames from the growing file
preview worker (every 500 ms):
  drain mic tap + SystemTail ──► LiveMixer ──► mixed i16 ──► f32
  ──► convert_to_mono_16k ──► window ──► Whisper pass ──► preview://segment
```

- **Mic tap.** `AudioCapture` gets a `PreviewTap`: an `Arc<AtomicBool>`
  (enabled) and an `Arc<Mutex<Vec<i16>>>`. The callback checks the flag with
  one relaxed load; only when it is set does it also push the samples it
  already converted for the WAV. With the toggle off the callback does one
  atomic load more than today and nothing else. Disabling clears the buffer.
- **`SystemTail`** (`live_preview/system_tail.rs`). Opens the `.sys.wav`
  path read-only, finds the `data` chunk by scanning the first 4 KB for the
  tag (retrying on the next poll if the header is not there yet), starts at
  the current end of the file aligned down to a whole frame
  (`channels × 2` bytes) — no backfill — and on each `read_new()` returns the
  whole frames appended since, as `i16`. A partial trailing frame stays for
  the next read. If the file does not exist (system audio unavailable) the
  tail is absent and the preview is mic-only.
- **`LiveMixer`** (`live_preview/mixer.rs`, pure). Two queues. `push_mic`,
  `push_system`, then `drain()` returns the common prefix summed with
  clamping (same rule as `mix.rs`). If one queue gets more than 1 s of audio
  ahead of the other (the other source stalled or is absent), the excess
  beyond 1 s is drained as single-source audio, so a silent or missing
  source never freezes the preview. Mic-only mode drains the mic queue as is.

### Window and text (`live_preview/window.rs`, pure)

A `PreviewWindow` that owns the accumulated mono-16 kHz samples and the
committed text, and decides — from the samples of each poll and the result of
each Whisper pass — when to run a pass, when to commit, and what to show.
Rules, following dictation's:

- Run a pass when at least 2 s are accumulated and new audio arrived since
  the last pass, except when the new chunk is silent and a pass already ran
  (silence gate, `vad::is_silent`).
- Commit the current pass text and clear the window after 10 consecutive
  silent polls (~5 s, paragraph break) or when the window exceeds **30 s**
  (space break). The 30 s cap holds on audio length alone: if no pass text
  exists when it is reached, the window is cleared anyway, so it never grows
  without bound. Dictation uses 120 s; the preview caps at 30 s so that a pass
  over continuous meeting speech stays bounded and latency does not grow
  with the window.
- Output after each pass: `{ stableText, provisionalText }`, both through
  `postprocess::normalize`, emitted as `preview://segment`.

### Worker and the shared transcriber

`live_preview/mod.rs` owns a `LivePreview` (tap handle, optional
`SystemTail`, running flag, worker `JoinHandle`) with `start` and
`stop_and_join`. The worker thread polls every 500 ms and, for each pass,
**takes the transcriber from the slot and puts it back right after**, instead
of holding it for the whole recording. Global dictation therefore waits at
most one pass.

A new pure rule `preview_acquire(cached, holders)` in `shared_transcriber.rs`:

- slot has the transcriber → take it;
- slot empty and nobody holds it (no global, no apps) → load the model once,
  use it, put it back;
- slot empty and someone holds it → **skip this pass** (the preview lags, it
  never waits and never loads a second model).

While passes are being skipped the worker keeps draining the mixer and
**discards** that audio (consistent with "no backfill"), and emits
`preview://status { state: "waiting" }`; the first successful pass after that
emits `{ state: "live" }`. The UI shows "Aguardando a transcrição em
andamento terminar…" / "Waiting for the transcription in progress to
finish…" in place of the provisional text. This covers the supported flow of
recording while a previous recording is still being transcribed, where the
finalize job holds the transcriber for minutes.

The worker keeps an `AppClaim` only during a pass, like other app paths.

### Commands and lifecycle (`lib.rs`)

- `get_live_preview() -> bool`, `set_live_preview(enabled)` — the remembered
  choice, key `live_preview` in `settings`, off by default (mirrors auto
  titles).
- `start_live_preview(language)` — requires a recording in progress and a
  downloaded model (it does not download; error "Whisper model not
  downloaded" otherwise). Idempotent when already running.
- `stop_live_preview()` — idempotent; stops and joins the worker, disables
  the tap.
- `stop_recording` stops the preview first, before `stop_streams`, so the
  worker never reads a file being finalized.
- `AppState.capture` holds the preview next to the `AudioCapture`
  (`SendableCapture` gains an `Option<LivePreview>`), so one lock guards
  both.

### UI

- Recorder screen: a toggle "Mostrar transcrição ao vivo" / "Show live
  transcription", visible idle and while recording. Flipping it saves the
  choice; while recording it also calls `start_live_preview` /
  `stop_live_preview`. On `startRecording`, if the toggle is on, call
  `start_live_preview` after `start_recording` succeeds. A failure to start
  the preview shows the error and turns the toggle off for this recording
  only; the recording continues.
- New `LivePreview.svelte` under the recording status: committed text plus
  the provisional tail in a muted style, auto-scrolled to the end, hidden when
  the toggle is off. Text from earlier on/off runs in the same recording stays
  above, separated by a paragraph; a new recording starts empty. The join
  logic lives in a pure JS helper with Vitest tests.
- Strings in `i18n.js` (pt and en).

### Logging

`info` on preview start/stop with source mode (mic+system / mic-only);
`debug` per pass with window seconds and pass duration in ms; `debug` when a
pass is skipped because the transcriber is busy. Never the text.

## Testing

- `LiveMixer`: common prefix mix with clamping; lag beyond 1 s drained as
  single-source; mic-only mode.
- `SystemTail`: reads only frames appended after open; keeps a partial frame
  for the next read; header not yet written; missing file.
- `PreviewWindow`: no pass under 2 s; silence gate; commit on 10 silent
  polls with paragraph separator; rollover at 30 s with space separator;
  stable/provisional output.
- `preview_acquire`: the three cases above.
- `PreviewWindow`: window cleared at 30 s even with no pass text; audio
  discarded while waiting; waiting/live status transitions.
- Settings round-trip and default off.
- Frontend helper: joining runs and resetting on a new recording.
- Recording with the toggle off: existing capture/mix tests stay green; the
  tap is covered by a test that, disabled, it collects nothing.
- Manual (batched for release): preview latency on a real meeting; mic and
  system voices both appear; toggle mid-recording; global dictation hotkey
  during a preview; final stored transcript identical in kind to today's.

## Calls made (author's, open to correction)

- Dictation tab started while a preview pass has the transcriber out: the
  Dictation path keeps today's app-path rule and may load its own model for
  that session. Blocking or reordering it would change dictation, which this
  design leaves untouched; running dictation and a recording together is an
  edge case.
- Preview starved by a long finalize: visible "waiting" state, audio
  discarded meanwhile (above), toggle stays usable.

## Left to the builder

File-internal structure, exact event payload field names beyond
`stableText`/`provisionalText`, CSS, and whether `PreviewWindow` returns an
enum of actions or exposes methods — as long as the rules above hold and are
tested.
