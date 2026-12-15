# Finalize: per-segment updates that do not grow with the transcript

Issue: #25

## Why

Each Whisper segment of a finalize run clones the whole text so far and emits
it to the window. The partial text also goes whole to SQLite (and its search
index) at most once per second, which is once per segment when segments take
longer than that. Both costs grow with the square of the transcript length.

## Goals

- The text event of a segment carries only what that segment added.
- The partial text is saved at most every 10 seconds, without a copy.
- The live text looks the same as today, paragraph breaks included.

Non-goals: changing the final save, the recording-time dictation loop
(`dictation://segment`), or how the live text is rendered.

## Approaches

- **A, chosen: emit the appended piece.** A lost event would leave a gap in
  the live text only. Both listeners exist before the job starts.
- **B: throttle the full text.** Heals itself, but still grows with the
  length and shows the text in jumps.

## Design

`transcription://text` becomes `{ id, text, first }`. `text` is the piece the
segment added, with its separator. The first event of a run has `first: true`
and also carries the text dictated before the run, so it replaces what the
window shows; later events are appended. Blank segments emit nothing.

`src/lib/liveText.js` has the one function both listeners use
(`finalizeProgress.js`, `Dictation.svelte`).

The timer is checked when a segment arrives, so if the app dies mid-run the
partial text misses up to 10 seconds plus the wait for the next segments. A
pending recording keeps its audio until the result is saved, and the dictated
text from before the run is already saved.
