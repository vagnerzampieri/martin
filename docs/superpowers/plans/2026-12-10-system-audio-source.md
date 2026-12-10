# System Audio Platform Boundary Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Move system-audio capture behind a compile-time platform boundary and make the `claude` lookup portable, with no behavior change on Linux.

**Architecture:** A new `audio/system/` module exposes one `SystemAudio` type; `pipewire.rs` implements it on Linux and `unsupported.rs` (an empty enum) everywhere else. `capture.rs` only talks to `SystemAudio`. `summarize.rs` finds `claude` by walking `PATH` instead of spawning `which`.

**Tech Stack:** Rust std (`std::env::split_paths`, `std::os::unix::fs::PermissionsExt`), `libc` (Linux only), `tempfile` (dev).

**Spec:** `docs/superpowers/specs/2026-12-10-system-audio-source-design.md`

## Global Constraints

- No behavior change on Linux: mic + system audio, mic-only fallback with the same warning, fast stop on the command thread, wait + mix on the background thread.
- `pw-record` is stopped with SIGTERM via `libc::kill`, never `Child::kill` (SIGKILL leaves an invalid WAV; verified on this machine).
- `capture.rs` must not mention `pw-record`, `wpctl`, `libc` or `Child`.
- `libc` moves to `[target.'cfg(target_os = "linux")'.dependencies]`.
- No new dependency. `cargo fmt`, `cargo clippy --all-targets` clean, `cargo test` green before each commit.
- Commits in English, no `Co-Authored-By` line.

## Review Focus

1. PipeWire running but `wpctl` reports no `object.serial` (no default sink): capture is unavailable and recording goes mic-only. Pinned by `parse_sink_serial_returns_none_without_serial` (Task 2).
2. `pw-record` or `wpctl` not installed: `start` returns `None`, no panic. Not unit-testable (spawns a process); the reviewer checks every `?`/`.ok()` path in `start`.
3. `request_stop` never blocks and `wait` only runs inside `finalize_recording`. The reviewer checks the call sites in `capture.rs`.
4. A `claude` entry on `PATH` that is a directory or lacks the execute bit is not reported as available. Pinned by the `find_in_path` tests (Task 1).
5. The non-Linux stub must compile, but this machine cannot build other targets. Task 2 compiles `unsupported.rs` under `cfg(test)` too, and `unsupported_system_audio_is_never_available` exercises it.

---

### Task 1: Portable `claude` lookup

**Files:**
- Modify: `src-tauri/src/summarize.rs`

**Interfaces:**
- Produces: `fn find_in_path(name: &str, path_var: &OsStr, extensions: &[OsString]) -> Option<PathBuf>` (private) and `fn executable_extensions() -> Vec<OsString>` (private); `pub fn is_claude_cli_available() -> bool` keeps its signature.

- [ ] **Step 1: Write the failing tests** in a `#[cfg(test)] mod tests` in `summarize.rs`. Helper `fn executable(dir: &Path, name: &str, mode: u32) -> PathBuf` writes an empty file and sets its mode (Unix). Use `tempfile::tempdir()` and `std::env::join_paths`.

  - `finds_an_executable_in_a_path_directory`: `PATH` = `[empty_dir, dir]`, `dir/claude` mode `0o755`, extensions `[""]` → `Some(dir/claude)`.
  - `skips_a_file_without_execute_permission`: `dir/claude` mode `0o644` → `None`.
  - `skips_a_directory_with_the_same_name`: `dir/claude/` is a directory → `None`.
  - `tries_extensions_in_order`: `claude.exe` and `claude.cmd` (both `0o755`), extensions `[".exe", ".cmd"]` → `claude.exe`; with only `claude.cmd` present → `claude.cmd`.
  - `returns_none_when_absent_or_path_is_empty`: empty `dir` → `None`; `path_var = ""` → `None`.

- [ ] **Step 2: Run them.** `cargo test --lib summarize` — Expected: compile error, `find_in_path` not found.

- [ ] **Step 3: Implement.** `find_in_path` returns the first `dir.join(format!("{name}{ext}"))` over `split_paths(path_var)` × `extensions` that is a file and, under `cfg(unix)`, has `mode & 0o111 != 0`. `executable_extensions()`: under `cfg(windows)`, `PATHEXT` split on `;` (default `.COM;.EXE;.BAT;.CMD`); otherwise `vec![OsString::new()]`. `is_claude_cli_available()` = `find_in_path("claude", &env::var_os("PATH").unwrap_or_default(), &executable_extensions()).is_some()`. Drop the `which` spawn.

- [ ] **Step 4: Run them.** `cargo test --lib summarize` — Expected: PASS.

- [ ] **Step 5: Verify and commit.** `cargo fmt && cargo clippy --all-targets 2>&1 | grep -c warning` — Expected: `0`. `cargo test 2>&1 | grep "test result" | head -1` — Expected: `ok`.

```bash
git add src-tauri/src/summarize.rs
git commit -m "refactor: find the claude CLI on PATH without spawning which (#14)"
```

---

### Task 2: `SystemAudio` boundary and `capture.rs` on top of it

**Files:**
- Create: `src-tauri/src/audio/system/mod.rs`, `src-tauri/src/audio/system/pipewire.rs`, `src-tauri/src/audio/system/unsupported.rs`
- Modify: `src-tauri/src/audio/mod.rs` (`pub mod system;`), `src-tauri/src/audio/capture.rs`, `src-tauri/Cargo.toml`

**Interfaces:**
- Produces (`audio::system`): `SystemAudio` with `pub fn start(path: &Path, sample_rate: u32, channels: u16) -> Option<SystemAudio>`, `pub fn request_stop(&mut self)`, `pub fn wait(self)`; `SystemAudio: Send`.
- `pipewire.rs` private, tested: `fn parse_sink_serial(wpctl_output: &str) -> Option<String>`, `fn pw_record_args(serial: &str, path: &Path, sample_rate: u32, channels: u16) -> Vec<OsString>`.
- `capture.rs`: `StopResult { mic_path, system_path, output_path, system_audio: Option<SystemAudio> }` (was `pw_child`).

- [ ] **Step 1: Write the failing tests** in `pipewire.rs`:

```rust
const WPCTL_SINK: &str = "id 61, type PipeWire:Interface:Node\n    alsa.card = \"1\"\n    alsa.card_name = \"sof-hda-dsp\"\n  * object.serial = \"61\"\n    node.name = \"alsa_output.pci\"\n";

#[test]
fn parse_sink_serial_reads_object_serial() {
    assert_eq!(parse_sink_serial(WPCTL_SINK).as_deref(), Some("61"));
}

#[test]
fn parse_sink_serial_returns_none_without_serial() {
    assert_eq!(parse_sink_serial("id 61, type PipeWire:Interface:Node\n    alsa.card = \"1\"\n"), None);
    assert_eq!(parse_sink_serial(""), None);
}

#[test]
fn pw_record_args_target_the_sink_with_the_mic_format() {
    let args = pw_record_args("61", Path::new("/tmp/rec.sys.wav"), 48000, 2);
    let expected: Vec<OsString> = ["--target", "61", "--rate", "48000", "--channels", "2", "--format", "s16", "/tmp/rec.sys.wav"]
        .iter().map(OsString::from).collect();
    assert_eq!(args, expected);
}
```

and in `unsupported.rs`:

```rust
#[test]
fn unsupported_system_audio_is_never_available() {
    assert!(SystemAudio::start(Path::new("/tmp/x.wav"), 48000, 2).is_none());
}
```

`system/mod.rs` declares `#[cfg(target_os = "linux")] mod pipewire;` + `pub use pipewire::SystemAudio;`, `#[cfg(not(target_os = "linux"))] pub use unsupported::SystemAudio;`, and `#[cfg(any(not(target_os = "linux"), test))] mod unsupported;` so the stub is type-checked and tested on Linux.

- [ ] **Step 2: Run them.** `cargo test --lib audio::system` — Expected: compile errors, functions and type missing.

- [ ] **Step 3: Implement `pipewire.rs`.** Move today's `get_default_sink_serial` parsing into `parse_sink_serial` (first line containing `object.serial`, text between the first pair of `"`), the argument list into `pw_record_args`. `SystemAudio(Child)`: `start` runs `wpctl inspect @DEFAULT_AUDIO_SINK@`, parses, spawns `pw-record` with the args and null stdin/stdout/stderr; any failure returns `None`. `request_stop` sends SIGTERM with the existing SAFETY comment. `wait` waits and logs `"Warning: pw-record exited with status: {}"` / `"Warning: failed to wait for pw-record: {}"` as today.

- [ ] **Step 4: Implement `unsupported.rs`.** `pub enum SystemAudio {}`; `start` returns `None`; `request_stop` and `wait` are `match *self {}` / `match self {}`. If clippy flags the stub as dead code under `cfg(test)`, allow `dead_code` on the module for the test build only.

- [ ] **Step 5: Run them.** `cargo test --lib audio::system` — Expected: 4 PASS.

- [ ] **Step 6: Switch `capture.rs`.** `pw_record: Option<Child>` → `system_audio: Option<SystemAudio>`; `start` calls `SystemAudio::start(&self.system_path, sample_rate, channels)` keeping the `"Warning: system audio capture unavailable, recording mic only"` log; `stop_streams` calls `request_stop()` on it and moves it into `StopResult.system_audio`; `finalize_recording` calls `wait()` on it before the mix. Update doc comments that name pw-record. Remove `use std::process::{Child, Command}`.

- [ ] **Step 7: Move `libc`** in `Cargo.toml` from `[dependencies]` to `[target.'cfg(target_os = "linux")'.dependencies]`.

- [ ] **Step 8: Verify the acceptance criteria and commit.**

Run: `grep -nE "pw-record|pw_record|wpctl|libc|Child" src-tauri/src/audio/capture.rs` — Expected: no output.
Run: `cd src-tauri && cargo fmt && cargo clippy --all-targets 2>&1 | grep -c warning; cargo test 2>&1 | grep "test result" | head -1` — Expected: `0`, then `ok`.

```bash
git add src-tauri/src/audio src-tauri/Cargo.toml src-tauri/Cargo.lock
git commit -m "refactor: put system audio capture behind a platform boundary (#14)"
```

## Manual checks for the release checklist

Record with something playing on the speakers: the transcription has both your voice and the played audio. Record with PipeWire unavailable (for example `wpctl` renamed temporarily): recording works mic-only and the log shows the warning. Open History and a transcription with and without `claude` on `PATH`: the Summarize button follows.
