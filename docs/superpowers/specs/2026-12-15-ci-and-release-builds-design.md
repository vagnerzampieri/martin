# CI and release builds (#17)

## Why

Nothing checks a pull request today, and releases are built by hand on one Linux machine. Windows and macOS support (#15, #16) needs machines we do not have; GitHub's runners are free for a public repository.

## Goals

- Every pull request runs formatting, lints, type checks and all tests on Linux, and the Rust tests on Windows and macOS.
- A version tag produces installers for the three systems in a draft release.
- The installers are opened and used once before anybody downloads them.

Not goals: system audio on Windows and macOS (#15, #16), paid code signing, updates from inside the app, Intel Macs.

## Approaches

1. **Own workflow steps, one draft release at the end (chosen).** Build jobs keep their installers as files of the run; one job creates the draft when every build and test passed.
2. **`tauri-action`.** Less to write, but each system uploads to the release by itself, so a release can be left with two of three installers, and the smoke test would run after the upload.
3. **Checks only, releases still by hand.** Does not give us Windows or macOS installers.

## Design

**`ci.yml`** runs on pull requests and on pushes to `main`. The Rust version is pinned, so a new release of Rust cannot fail a pull request with new lints.

**`release.yml`** runs on a `v*` tag, by hand, and on pull requests that change how installers are made. Only a tag creates a release, always as a draft: publishing stays a person's decision.

- The tag must match the version in `tauri.conf.json`, `package.json`, `Cargo.toml` and `Cargo.lock`, and have its release notes, checked before anything is built.
- Linux builds on Ubuntu 22.04 with `scripts/build-release.sh`, so the packages open on 22.04 and later and keep the portable whisper.cpp check.
- Windows makes an NSIS installer. The C++ runtime is linked into the program, and the build fails if it still needs the Visual C++ Redistributable.
- macOS makes a `.dmg` for Apple Silicon, signed ad hoc: without any signature, macOS refuses to open a downloaded program on those Macs. `Info.plist` has the microphone message, without which macOS closes a program that asks for the microphone. It needs macOS 13.3: whisper.cpp uses a matrix function that Apple added in that version.

**`scripts/smoke-test.py`** runs on a clean machine with the installer from the build. It opens martin, closes it, adds a recording (an 11 s public clip) to the pending list, opens martin again, finds the Transcribe button by its colour, clicks it and waits for the text in the database. One script covers the three systems and tests the same program that people download; WebDriver would need a special build on macOS. It saves screenshots, and refuses to run where martin already has data.

## What this does not prove

The `.rpm` is built but not opened, because GitHub has no Fedora runner. Runners have no microphone and no user: recording, the permission windows, global dictation and pasting still need a person on each system. The release notes call the Windows and macOS packages experimental (`docs/release-platform-notes.md`).
