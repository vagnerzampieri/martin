# Portable Release Builds Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build whisper.cpp for a fixed x86-64 level (AVX, AVX2, FMA, F16C) instead of the build machine's CPU, and refuse to load the model with a clear message on CPUs below that level.

**Architecture:** A CMake include file turns `GGML_NATIVE` off, wired through `CMAKE_PROJECT_INCLUDE_BEFORE` in `src-tauri/.cargo/config.toml`. A release script cleans the cached whisper build and checks the resulting `CMakeCache.txt`. `Transcriber::new` runs a CPU feature check first.

**Tech Stack:** Rust (std `is_x86_feature_detected!`), Cargo `[env]`, CMake, Bash.

**Spec:** `docs/superpowers/specs/2026-12-09-portable-release-builds-design.md`

## Global Constraints

- Required CPU features: `avx`, `avx2`, `fma`, `f16c`. Nothing beyond them (no AVX-512, no AVX-VNNI).
- No new crates.
- On non-x86_64 targets the CPU check passes (ARM is out of scope, not blocked).
- Commits in English, no Co-Authored-By line.

## Review Focus

- A `target/` that already holds a native whisper build: the release script must rebuild it, not reuse it (Task 2 checks `GGML_NATIVE:BOOL=OFF` after building).
- The CPU error must name the missing features, so a user can tell why (Task 1 test asserts the names).
- `cargo tauri dev` run from the repo root or from `src-tauri/` must pick up the same config (Task 2 verification runs from both).
- Speed on the dev machine must not regress (Task 2 reruns the spike numbers: ~9 s for 60 s of audio).
- A CPU with AVX but no AVX2 must be refused, not only CPUs with no AVX at all (Task 1 test).

---

### Task 1: CPU feature check before loading the model

**Files:**
- Create: `src-tauri/src/transcribe/cpu.rs`
- Modify: `src-tauri/src/transcribe/mod.rs` (add `pub mod cpu;`)
- Modify: `src-tauri/src/transcribe/whisper.rs` (`Transcriber::new` calls the check first)

**Interfaces:**
- Produces: `pub const REQUIRED_FEATURES: [&str; 4] = ["avx", "avx2", "fma", "f16c"];`
- Produces: `pub fn missing_features(has: impl Fn(&str) -> bool) -> Vec<&'static str>`
- Produces: `pub fn unsupported_cpu_message(missing: &[&str]) -> String`
- Produces: `pub fn check_cpu_support() -> Result<(), String>` (uses `is_x86_feature_detected!` on x86_64, `Ok(())` elsewhere; the error lists the missing features in upper case, e.g. "This processor lacks AVX2, FMA, which Martin needs to transcribe.")

- [ ] **Step 1: Write the failing tests** in `cpu.rs`:

```rust
#[test]
fn a_cpu_with_every_feature_misses_nothing() {
    assert!(missing_features(|_| true).is_empty());
}

#[test]
fn a_cpu_with_avx_but_no_avx2_is_refused() {
    let missing = missing_features(|f| f == "avx");
    assert_eq!(missing, vec!["avx2", "fma", "f16c"]);
}

#[test]
fn the_error_names_the_missing_features() {
    let message = unsupported_cpu_message(&["avx2", "fma"]);
    assert!(message.contains("AVX2"));
    assert!(message.contains("FMA"));
}

#[test]
fn this_machine_passes_the_check() {
    assert_eq!(check_cpu_support(), Ok(()));
}
```

- [ ] **Step 2: Run** `cargo test cpu::` in `src-tauri/`. Expected: compile errors (functions missing).
- [ ] **Step 3: Implement** `missing_features`, `unsupported_cpu_message(missing: &[&str]) -> String` and `check_cpu_support` in `cpu.rs`; call `check_cpu_support()?` as the first line of `Transcriber::new`.
- [ ] **Step 4: Run** `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`. Expected: all pass.
- [ ] **Step 5: Commit** `feat(transcribe): refuse to load whisper on CPUs without AVX2`

### Task 2: Portable whisper build and release script

**Files:**
- Create: `src-tauri/cmake/portable.cmake` (one line: `set(GGML_NATIVE OFF CACHE BOOL "portable build: no -march=native")`)
- Create: `src-tauri/.cargo/config.toml` with `[env] CMAKE_PROJECT_INCLUDE_BEFORE = { value = "cmake/portable.cmake", relative = true }`
- Create: `scripts/build-release.sh`
- Modify: `README.md` (Development: release builds go through the script, and why)

**Interfaces:**
- Produces: `scripts/build-release.sh` — `set -euo pipefail`; from `src-tauri/` runs `cargo clean --release -p whisper-rs-sys`, then `cargo tauri build`; then finds the release `whisper-rs-sys-*/out/build/CMakeCache.txt` and exits non-zero with a message unless it contains `GGML_NATIVE:BOOL=OFF`.

- [ ] **Step 1: Check the current state fails the check.** Run the script's check part against today's release cache. Expected: `GGML_NATIVE:BOOL=ON`, the check fails.
- [ ] **Step 2: Add** `portable.cmake`, `.cargo/config.toml` and the script.
- [ ] **Step 3: Run** `scripts/build-release.sh`. Expected: build succeeds; the cache shows `GGML_NATIVE:BOOL=OFF` and `GGML_AVX2:BOOL=ON`, `GGML_AVX512:BOOL=OFF`; the script exits 0.
- [ ] **Step 4: Run** `cargo build` from `src-tauri/` and confirm the debug `CMakeCache.txt` of the rebuilt whisper also shows `GGML_NATIVE:BOOL=OFF` (dev builds use the same config).
- [ ] **Step 5: Benchmark** with the spike test from the spec (60 s of audio, `small`, release): expected ~9 s per run, same output length as native (456 chars). The bench test is a throwaway and is not committed.
- [ ] **Step 6: Update the README** and commit `build: compile whisper for a fixed x86-64 level instead of the build CPU`.
