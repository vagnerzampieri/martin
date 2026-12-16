#!/bin/bash
# Fails unless TAG (v1.2.3) matches the version in every file that carries it
# and has its release notes.
set -euo pipefail

tag="${1:?usage: $0 <tag>}"
root="$(cd "$(dirname "$0")/.." && pwd)"
status=0

check() {
    if [ "v$2" != "$tag" ]; then
        echo "error: $1 says $2, the tag says $tag" >&2
        status=1
    fi
}

json_version() {
    node -p 'JSON.parse(require("fs").readFileSync(process.argv[1], "utf8")).version' "$1"
}

check tauri.conf.json "$(json_version "$root/src-tauri/tauri.conf.json")"
check package.json "$(json_version "$root/package.json")"
check Cargo.toml "$(sed -n 's/^version = "\(.*\)"$/\1/p' "$root/src-tauri/Cargo.toml" | head -n 1)"
check Cargo.lock "$(sed -n '/^name = "martin"$/{n;s/^version = "\(.*\)"$/\1/p}' "$root/src-tauri/Cargo.lock")"
if [ ! -f "$root/docs/release-notes-$tag.md" ]; then
    echo "error: docs/release-notes-$tag.md is missing" >&2
    status=1
fi
exit $status
