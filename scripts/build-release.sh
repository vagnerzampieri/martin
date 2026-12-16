#!/bin/bash
# Builds the release packages with a portable whisper.cpp.
#
# whisper-rs-sys does not rebuild when CMAKE_* variables change, so a
# target/ from before cmake/portable.cmake existed still holds a whisper
# tuned to this CPU. Cleaning it first and checking the build after keeps
# a native build from shipping by accident.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"

# Compiler flags from the environment reach whisper.cpp (and rustc) and can
# target this CPU even with GGML_NATIVE=OFF.
for var in CFLAGS CXXFLAGS TARGET_CFLAGS TARGET_CXXFLAGS CMAKE_C_FLAGS CMAKE_CXX_FLAGS \
    CMAKE_PROJECT_INCLUDE_BEFORE RUSTFLAGS CARGO_ENCODED_RUSTFLAGS; do
    if [ -n "${!var:-}" ]; then
        echo "error: unset $var before building a release; it can tie the build to this CPU" >&2
        exit 1
    fi
done
for arg in "$@"; do
    case "$arg" in
        --target* | -t | --debug | -d)
            echo "error: $arg is not supported; this script checks target/release only" >&2
            exit 1
            ;;
    esac
done

cd "$root/src-tauri"
cargo clean --release -p whisper-rs-sys
(cd "$root" && npx --no-install tauri build "$@")

build_dir=$(find target/release/build -path '*/whisper-rs-sys*/out/build' -type d 2>/dev/null | head -n 1 || true)
"$root/scripts/check-portable-whisper.sh" "${build_dir:-target/release/build/whisper-rs-sys-missing}"
