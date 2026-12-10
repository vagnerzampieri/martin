#!/bin/bash
# Builds the release packages with a portable whisper.cpp.
#
# whisper-rs-sys does not rebuild when CMAKE_* variables change, so a
# target/ from before cmake/portable.cmake existed still holds a whisper
# tuned to this CPU. Cleaning it first and checking the CMake cache after
# keeps a native build from shipping by accident.
set -euo pipefail

cd "$(dirname "$0")/../src-tauri"

cargo clean --release -p whisper-rs-sys
cargo tauri build "$@"

cache=$(find target/release/build -path '*whisper-rs-sys-*/out/build/CMakeCache.txt' -newer cmake/portable.cmake | head -n 1)
if [ -z "$cache" ]; then
    echo "error: no fresh whisper.cpp CMake cache found under target/release" >&2
    exit 1
fi
if ! grep -q '^GGML_NATIVE:BOOL=OFF$' "$cache"; then
    echo "error: whisper.cpp was built with native CPU tuning ($cache)" >&2
    exit 1
fi
echo "whisper.cpp built for a portable x86-64 level: $cache"
