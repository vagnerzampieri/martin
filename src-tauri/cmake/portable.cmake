# Loaded through CMAKE_PROJECT_INCLUDE_BEFORE (see ../.cargo/config.toml).
# Without it whisper.cpp builds with -march=native and the package only runs
# on CPUs like the one that built it. With native tuning off, ggml enables
# AVX, AVX2, FMA and F16C, the level transcribe/cpu.rs checks at runtime.
set(GGML_NATIVE OFF CACHE BOOL "portable build: no -march=native")
