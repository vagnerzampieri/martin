# Load the Whisper model on demand — design

Issue #22. Small change.

## Intent

With global dictation on, the model is loaded at startup and stays resident
until the app closes, even if the shortcut is never used. Martin starts with
the desktop session for this feature, so that memory is taken all day. The
app should be light while idle without making a dictation wait longer.

## Measurement

ggml-small, release build, NVMe disk, isolated process, five loads each.

| | Result |
|---|---|
| Resident memory taken by the model | ~470 MB |
| Given back when it is dropped | ~465 MB |
| Load, file in the page cache | 181–192 ms |
| Load, file evicted from the page cache | 428–482 ms (first run ever: 583 ms) |

The issue saw ~1.15 s for a cold load. The load runs while the user speaks,
so only the part longer than the speech is added to the wait.

## Design

- **On press:** the microphone starts first, then the model loads on another
  thread. Nothing loads when the model is cached, or when anyone holds it. A
  press on a cached model counts as use.
- **On release:** the dictation waits for the load, as it already does for
  any holder. That wait polls every 200 ms today; for global dictation it
  becomes 20 ms, so a short clip does not pay for the polling.
- **Idle:** 5 minutes after the last use the cached model is dropped. Every
  use counts: global and in-app dictation, recordings, live preview. A model
  in use is never dropped. The check runs every 30 s, so the drop happens
  between 5 and 5.5 minutes.
- **Startup and toggle:** nothing is loaded any more.
- **Failed load on press:** logged only. The release tries again and reports
  the error, as today.
- **Log:** one line when the model loads (with the time taken) and one when
  it is dropped.

"Last use" is recorded when a holder's claim is dropped. Every path that takes
the transcriber already holds a claim until it is put back, so no put-back
site changes.

The 5 minutes are a choice, not a measurement; they live in one constant.

## Approaches considered

1. Load on press, drop after 5 idle minutes (chosen by Vagner, 2026-12-15).
2. Load on press, never drop: simpler, but the first dictation of the day
   brings the memory back until the app closes.
3. Drop after every dictation: least memory, but every dictation loads again,
   which a slow machine feels.

## Out of scope

A setting for the idle time, and loading early for the in-app paths.

## Acceptance

- Idle memory of the real app measured before and after.
- First-dictation latency: time from release to text with the load started on
  press, against a model already loaded.
