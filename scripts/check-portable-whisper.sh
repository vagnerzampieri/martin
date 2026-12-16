#!/bin/bash
# Fails unless the whisper.cpp build in BUILD_DIR (whisper-rs-sys's
# out/build) targets the portable x86-64 level that src/transcribe/cpu.rs
# checks for. The CMake cache alone is not enough: CFLAGS=-march=native
# reaches the compiler even with GGML_NATIVE=OFF.
set -euo pipefail

build_dir="${1:?usage: $0 <whisper-rs-sys out/build dir>}"
cache="$build_dir/CMakeCache.txt"
flags="$build_dir/ggml/src/CMakeFiles/ggml-cpu.dir/flags.make"
# Visual Studio keeps the compiler flags in the project file instead.
[ -f "$flags" ] || flags="$build_dir/ggml/src/ggml-cpu.vcxproj"

fail() {
    echo "error: $1 ($build_dir)" >&2
    exit 1
}

[ -f "$cache" ] || fail "no CMakeCache.txt"
[ -f "$flags" ] || fail "no ggml-cpu compiler flags"
grep -q '^GGML_NATIVE:BOOL=OFF' "$cache" || fail "built with GGML_NATIVE=ON"
grep -q '^GGML_AVX512:BOOL=OFF' "$cache" || fail "AVX-512 enabled"
grep -q '^GGML_AVX_VNNI:BOOL=OFF' "$cache" || fail "AVX-VNNI enabled"
if grep -q -e '-march=native' -e '-mavx512' -e '-mavxvnni' -e 'AdvancedVectorExtensions512' "$flags"; then
    fail "ggml-cpu compiled with CPU-specific flags: $(grep -o -e '-march=native' -e '-mavx512[a-z]*' -e '-mavxvnni' -e 'AdvancedVectorExtensions512' "$flags" | sort -u | tr '\n' ' ')"
fi
echo "whisper.cpp built for a portable x86-64 level: $build_dir"
