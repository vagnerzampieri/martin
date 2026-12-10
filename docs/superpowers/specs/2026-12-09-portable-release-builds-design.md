# Portable release builds (#20)

## Intent

whisper.cpp is compiled with `GGML_NATIVE=ON` (`-march=native`), so a `.deb` built on the dev machine targets that exact CPU and may crash with SIGILL elsewhere. Martin has to run on any reasonable computer, not only the one that built it.

## Goals

- Release builds target a fixed x86-64 level: AVX, AVX2, FMA, F16C (the "Haswell" level ggml enables by default once native tuning is off). Covers Intel since 2013 and AMD since 2015.
- No speed regression on the dev machine.
- A CPU below that level gets a clear error message instead of a crash.

## Non-goals

- Running on CPUs without AVX2 (old Celeron/Pentium). They get the message, not a slow path.
- Runtime CPU dispatch (`GGML_CPU_ALL_VARIANTS`), which needs `GGML_BACKEND_DL` and shipping ggml as `.so` files.
- ARM, Windows, macOS builds.

## Approaches

1. **Fixed Haswell level (chosen).** Turn native tuning off; ggml then enables AVX/AVX2/FMA/F16C. Same speed here, broad coverage.
2. Baseline SSE4.2, no AVX. Runs everywhere but much slower, since Whisper's matmuls depend on AVX2.
3. Runtime dispatch. Best coverage and speed, but needs dynamic ggml backends and packaging changes.

## Design

**Turning native off.** whisper-rs-sys only forwards env vars named `WHISPER_*` or `CMAKE_*` to CMake, and `WHISPER_NATIVE` can only turn native on. So a CMake file, `src-tauri/cmake/portable.cmake`, sets `GGML_NATIVE` to `OFF` in the cache, and `CMAKE_PROJECT_INCLUDE_BEFORE` points to it. The env var is set in `.cargo/config.toml` `[env]` (path relative to the config), so every build, dev and release, uses it.

**Stale builds.** whisper-rs-sys does not rerun its build script when `CMAKE_*` vars change, so an existing `target/` keeps the native build. A `scripts/build-release.sh` cleans `whisper-rs-sys`, runs `cargo tauri build`, and fails unless the release `CMakeCache.txt` says `GGML_NATIVE:BOOL=OFF`.

**CPU check.** `Transcriber::new` (the only way the model is loaded) first checks `is_x86_feature_detected!` for `avx`, `avx2`, `fma` and `f16c` and returns an error naming the missing features. That error reaches the UI through the existing model-load error paths.

## Evidence

Spike, 60 s of real Portuguese audio, `small` model, this machine (Raptor Lake):

| build | run 1 | run 2 | output |
|---|---|---|---|
| native | 9.3 s | 9.4 s | 456 chars |
| portable | 9.0 s | 9.2 s | 456 chars, identical |

The portable `CMakeCache.txt` had `GGML_NATIVE=OFF`, `GGML_AVX/AVX2/FMA/F16C=ON`, `GGML_AVX512=OFF`.

## Left to the builder

- Exact wording of the CPU error (pt/en follow the existing Rust error style; Rust errors are not translated yet, see #23).
- Whether `[env]` changes are enough to trigger a rebuild in practice; the script's clean step covers it either way.

## Not verified

No machine without AVX2 is available. The CPU check is tested with the feature probe injected; a real run on an old CPU (or `qemu -cpu` emulation) is still open.
