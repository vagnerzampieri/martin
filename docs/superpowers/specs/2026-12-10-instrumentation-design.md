# Instrumentation: local log file and timings — design

Issue: #37. Approach approved in the conversation: the official `tauri-plugin-log`.

## Intent

Martin's only diagnostics are 56 `eprintln!` calls in Rust and 10 `console.*` calls in the frontend. They have no levels, no timestamps and no file. They show in the terminal under `cargo tauri dev`. Opened from the desktop menu (the entry runs `src-tauri/target/debug/martin`), their fate is unknown: the user journal works but holds no `[martin]` line in the last 30 days. When a transcription goes wrong on a real machine, there is nothing to read afterwards.

Nothing is timed either. The numbers used so far (CPU Ollama at about 7 prompt and 5 generated tokens/s in #7, a 15 s title in #5) came from manual runs. The performance cards #21, #22 and #25 need a baseline to prove their gains.

## Goals

- A log file on disk with timestamps (local time) and levels, rotated so it stays small, written by the installed app and by dev builds alike. Dev builds keep printing to the terminal.
- Every `eprintln!` becomes a leveled `log` call; the frontend's `console.*` calls go to the same file.
- Durations logged at the four points that matter: Whisper on a pending file, dictation finalize, each LLM call, and the global dictation cycle.
- README says where the file lives.

## Non-goals

- Remote telemetry of any kind. Martin sends nothing off the machine without the user asking.
- A screen in the app that shows logs or timings.
- whisper.cpp's own console output (printed by the C library, not by Martin's code).
- Structured/JSON logs, spans, or a metrics store.

## Anti-goals

- Transcript text, summaries, titles or prompts in the log. The file sits next to the user's data and may be attached to a bug report. Log sizes, ids, durations and error messages only. Two existing messages already follow this (`complete: {} chars`); keep it that way everywhere, including error strings that could embed text.
- A log that grows without bound or that loses the last hour of a long meeting to rotation.

## Constraints (verified)

- `tauri-plugin-log` 2.10.x requires Tauri `^2.12`; Tauri is locked at 2.10.3, and adding 2.10.2 would re-resolve the lockfile and need rustc 1.94. **Use `~2.9.2`** (requires Tauri `^2.10` and Rust 1.77.2; it adds only new packages to `Cargo.lock`), with npm `@tauri-apps/plugin-log` 2.9.2. It brings `fern`, `time` and `log` (`log` 0.4.29 is already in `Cargo.lock`). *(Corrected during implementation: the first version of this spec said 2.10.2 matched Tauri 2.10.)*
- Its `TargetKind::LogDir` (same in 2.9.2) writes to `$XDG_DATA_HOME/{identifier}/logs`, which for identifier `com.nuuvem.martin` is `~/.local/share/com.nuuvem.martin/logs/`, the folder that already holds `martin.db` and the models.
- Its defaults are unsuitable: one file (`RotationStrategy::KeepOne`) of 40 000 bytes, deleted when full, with UTC timestamps.
- The frontend side needs the npm package `@tauri-apps/plugin-log` and the `log:default` permission in `src-tauri/capabilities/default.json`.
- Existing call sites: `lib.rs` (20), `transcribe/job.rs` (12), `audio/capture.rs` (5), `global_dictation/controller.rs` (5), `dictation.rs` (4), `auto_title.rs` (3), and 1–2 each in `audio/import.rs`, `audio/system/pipewire.rs`, `global_dictation/clipboard.rs`, `global_dictation/mic.rs`. The two `println!` in `llm/` are inside ignored tests and stay.

## Approaches considered

- **`tauri-plugin-log`. Chosen.** Official, already knows the OS log folder, rotates, bridges the frontend. Configuration only.
- **`log` plus a hand-written file writer with rotation.** Same result with code to own and test, for no gain.
- **`tracing` + `tracing-subscriber` + `tracing-appender`.** Spans would be nice for timings, but three crates and a second frontend bridge are too much for an app this size.

## Design

### Setup

Register the plugin first in `run()`. Values live as named constants next to the setup:

- Targets: `Stdout` and `LogDir { file_name: Some("martin") }`, so the file is `martin.log`.
- Level: `Info` always, `Debug` only when the environment variable `MARTIN_LOG=debug` is set. *(Builder's call, from the review: the desktop menu entry runs `target/debug/martin`, so tying Debug to `debug_assertions` would fill the real-world file with per-step detail and rotate out the start of a long meeting.)*
- Rotation: `KeepSome(5)` with `max_file_size` of **1 000 000** bytes, about 5 MB at most on disk.
- Timezone: `TimezoneStrategy::UseLocal`.
- Noisy dependencies (`reqwest`, `hyper`, `rustls`, and anything else that floods the file at `Info` during a normal run) capped at `Warn` with `level_for`.

`log = "0.4"` is added as a direct dependency for the macros.

### Levels for existing messages

- `error!`: something the user will notice failed (a save, a finalize error, a worker panic, a lost recording file).
- `warn!`: a fallback or a failure that is only logged and the app carries on (mic-only recording, pw-record exit, auto title failure, remembering the summary template, clipboard restore, notification).
- `info!`: lifecycle (start/stop recording, import, transcription started/complete, startup sweep, global dictation enabled/restored).
- `debug!`: per-step detail useful only while developing (sample counts, tail sizes, prefix lengths).

Drop the hand-made `[martin]` / `[finalize id=…]` prefixes where the log target (module path) already says where the line comes from; keep ids in the message.

### Timings

A small pure helper, `src-tauri/src/timing.rs`: `real_time_factor(audio_secs: f64, took: Duration) -> Option<f64>` (`took / audio`, `None` when the audio length is zero or not finite). One `info!` line per measured event:

- **Whisper on a pending file** (`transcribe/job.rs`, around the Whisper run in the pending-file finalize): id, audio seconds (from the sample count at 16 kHz, as the existing debug line already computes), elapsed seconds, real-time factor.
- **Dictation finalize** (`stop_dictation` slow path in `lib.rs`): id, tail seconds, elapsed ms; the fast path logs that it skipped Whisper.
- **LLM call** (`complete_with_choice` in `lib.rs`, which summaries and auto titles both use; time it inside the `Resolution::Ready(backend)` arm, so the line names the backend that actually ran, including one `resolve` picked on its own): backend (`claude` or `ollama`), model for Ollama, prompt chars, answer chars or the error code, elapsed ms. Never the prompt or the answer.
- **Global dictation cycle** (`global_dictation/service.rs`): held ms, transcribe ms, total ms from release to text delivered, chars delivered, and whether it pasted, only copied, or failed. Use the injected `deps.now_ms` clock, not `Instant`, so the service tests stay deterministic. Log from `deliver_text`, where the outcome is known, with the release time passed in from `finish_capture`; no return-type refactor.

### Frontend

Replace the `console.*` calls with `error`/`info` from `@tauri-apps/plugin-log`, fire-and-forget (`void error(...)`): a logging failure must never break the UI path it sits on. Check that `History.ssr.test.js` still imports cleanly with the package in place. `Recorder.svelte`'s import trace becomes `info` (the selected path is fine to log; it is not content). `+page.svelte`'s `.catch(console.error)` logs through the plugin too. Messages keep their `[import]`-style context.

### Docs

README: a short "Logs" section with the path, the rotation (5 × 1 MB) and the note that logs hold no transcript content. CLAUDE.md: one line that Rust uses `log` macros, never `eprintln!`, and never logs transcript text.

### Testing

- `timing.rs`: real-time factor for a normal case, zero audio, and non-finite audio.
- A test that the log setup constants are the spec's values is not worth having; the reviewer checks them.
- A repo-level check that no `eprintln!` is left outside tests: run `grep` in the final review, not a test.
- Manual, for the release checklist: open the installed app from the menu, record, import, summarize with each backend, use global dictation; then read `~/.local/share/com.nuuvem.martin/logs/martin.log` and check timestamps are local, the timing lines are there, and no transcript text appears.

### Decided after the builder check

- **Dev and the menu app share one file.** The menu entry runs the same debug binary as `cargo tauri dev`, and both use `com.nuuvem.martin` (same `martin.db` too), so one `martin.log` is correct. Running two instances at once is not a supported case.
- **Error strings are audited, not sanitized.** The reviewer reads every logged error and confirms none can carry transcript text (Whisper, Ollama and Claude CLI errors are library or HTTP messages). No truncation helper.

## Left to the builder

- The exact level of each existing message, following the rules above.
- Which extra noisy crates need `level_for`, found by running the app once and reading the file.
- Message wording.
