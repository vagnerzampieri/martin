# System audio behind a platform boundary (#14)

## Intent

Preparatory refactoring for Windows and macOS (#15, #16). Capturing what the computer plays is Linux-only today and sits inside `audio/capture.rs` (`wpctl`, `pw-record`, `libc::kill`), so the crate cannot even compile elsewhere. Move it behind one boundary, so a new platform adds a file instead of `cfg` branches through the recording flow. Nothing changes for a Linux user.

## Goals

- `audio/capture.rs` no longer mentions `pw-record`, `wpctl`, `libc` or `std::process::Child`.
- The PipeWire code lives in one Linux-only module. Every other target gets a stub whose capture is never available, so recording falls back to microphone only, the same path Linux takes today when PipeWire is missing.
- `libc` becomes a Linux-only dependency.
- `is_claude_cli_available` stops spawning `which`: it searches `PATH` with the standard library and handles Windows extensions (`PATHEXT`).
- Recording on Linux behaves exactly as today: mic + system audio, mic-only fallback, the fast stop on the command thread and the slow wait-and-mix on a background thread.

## Non-goals

- Capturing system audio on Windows or macOS (#15, #16).
- Running `claude` on Windows, where npm installs `claude.cmd` and `Command::new("claude")` does not resolve it. That belongs to #15; only the availability check changes here.
- Cross-compiling in CI (#17). This machine has no Windows or macOS toolchain, so other targets are not compiled here.

## Anti-goals

- Stopping `pw-record` with `Child::kill`. It sends SIGKILL, and a 1.5 s test on this machine showed the result: after SIGTERM the WAV was valid (1.24 s of audio); after SIGKILL Python's `wave` rejected it ("fmt chunk and/or data chunk missing"). SIGTERM stays.
- Any extra work or latency in the stop path.

## Approaches

1. **One type per platform, chosen at compile time (chosen).** `audio/system/` exposes a `SystemAudio` type; `pipewire.rs` provides it on Linux and `unsupported.rs` everywhere else. This is how the Rust standard library organizes platform code. No dynamic dispatch, and only one implementation exists in any build.
2. **A `SystemAudioSource` trait with `Box<dyn ...>`**, as the issue words it. It documents the contract, but adds a dynamic layer for something that never has two implementations in one build, and buys little in tests because the microphone side needs hardware anyway. Dropped.
3. **`cfg` branches inside `capture.rs`.** This is the spread the issue wants to avoid. Dropped.

The user left the how to me, asking for compatibility and performance; approach 1 is my call.

## Design

### `audio/system/` (new)

```rust
/// What the computer is playing, captured into a WAV file.
pub struct SystemAudio { /* platform */ }

impl SystemAudio {
    /// Starts capturing into `path`. `None` when this platform or session
    /// cannot capture system audio; the recording continues mic-only.
    pub fn start(path: &Path, sample_rate: u32, channels: u16) -> Option<SystemAudio>;
    /// Asks the capture to finish. Never blocks.
    pub fn request_stop(&mut self);
    /// Blocks until the WAV file is complete. Called off the command thread.
    pub fn wait(self);
}
```

`SystemAudio` is `Send`, because it travels in `StopResult` to the background thread that mixes.

- **`pipewire.rs`** (`#[cfg(target_os = "linux")]`): today's code, moved. `start` resolves the default sink serial with `wpctl inspect @DEFAULT_AUDIO_SINK@` and spawns `pw-record --target <serial> --rate <r> --channels <c> --format s16 <path>` with null stdio. `request_stop` sends SIGTERM (the `unsafe` block keeps its SAFETY comment). `wait` waits for the child and logs a non-zero exit, as `finalize_recording` does today. Two pure functions carry the parsing and the arguments so they can be tested: `parse_sink_serial(wpctl_output: &str) -> Option<String>` and `pw_record_args(serial: &str, path: &Path, sample_rate: u32, channels: u16) -> Vec<OsString>`.
- **`unsupported.rs`** (`#[cfg(not(target_os = "linux"))]`): `start` returns `None`. The type has no values (an empty enum), so the other methods are unreachable by construction.

### `audio/capture.rs`

`pw_record: Option<Child>` becomes `system_audio: Option<SystemAudio>`, and `StopResult.pw_child` becomes `StopResult.system_audio`. `start` keeps its warning when capture is unavailable. `stop_streams` calls `request_stop`; `finalize_recording` calls `wait` before mixing. The mixing and the mic-only fallback do not change.

### `summarize.rs`

`is_claude_cli_available()` calls `find_in_path("claude", PATH)`. The function walks `std::env::split_paths`, and returns the first candidate that is a file and, on Unix, has an execute bit. On Windows the candidates are the name plus each `PATHEXT` extension (default `.COM;.EXE;.BAT;.CMD`). The extension list is a parameter, so the Windows candidate logic is tested on Linux too. Besides portability, this removes a process spawn each time History or a transcription opens.

### `Cargo.toml`

`libc` moves to `[target.'cfg(target_os = "linux")'.dependencies]`.

## Tests

- `parse_sink_serial`: a real `wpctl inspect` excerpt gives the serial; output without `object.serial` gives `None`.
- `pw_record_args`: exact argument list for a sample serial, path, rate and channels.
- `find_in_path`: finds an executable in a temporary directory; skips a non-executable file on Unix; skips directories with the same name; tries extensions in order; returns `None` when absent or when `PATH` is empty.
- The existing suite stays green; `cargo clippy` stays clean.
- Manual, for the release checklist: record with system audio playing (both sides heard in the transcription); record with PipeWire unavailable (mic-only, warning in the log).

## Left to the builder

Names of private helpers, and whether `wait` returns a status or only logs it.
