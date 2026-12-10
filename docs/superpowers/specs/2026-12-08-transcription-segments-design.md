# Persist timestamped transcription segments (#13)

## Intent

Whisper already produces segments with start/end times, but Martin keeps only the joined text. #2 (SRT export) and #3 (You/Others labels) both need per-segment timestamps. This change stores them once, in one shared model, so neither feature invents its own.

## Goals

- New recordings and imports store their segments with `start_ms` / `end_ms`.
- Deleting a transcription deletes its segments.
- Existing transcriptions (no segments) keep working unchanged.
- `transcriptions.text` stays exactly as it is produced today.

## Non-goals

- In-app dictation (`stop_dictation`): its text is stitched from live rollovers plus a tail pass, so tail timestamps are relative to the tail, not the recording. It stores no segments.
- Global dictation (#12): never persists anything.
- Any UI, export or speaker labelling. `speaker` exists as a nullable column for #3 and stays NULL.
- Backfilling old transcriptions.

## Approach (approved)

Recording and import both end in `run_finalize_pending_file` → `run_finalize_dictation`, so one change covers both. The whisper segment callback already receives `start_timestamp` / `end_timestamp` (whisper.cpp units of 10 ms); today only the text is forwarded.

- `transcribe_with_callbacks` forwards a `Segment { start_ms, end_ms, text }` instead of `&str`.
- `run_finalize_dictation` collects segments next to the joined text. Each segment's text goes through `postprocess::normalize`; segments that normalize to empty are dropped. The joined `final_text` is computed exactly as today.
- On whisper failure with fallback text, the segments produced before the failure are kept, mirroring the text fallback.
- `finish_job` writes text, segments and `status='complete'` in one SQLite transaction, and only for `JobKind::PendingFile`. Writing segments replaces any existing ones for that id.
- Table `transcription_segments(id, transcription_id REFERENCES transcriptions(id) ON DELETE CASCADE, start_ms, end_ms, text, speaker NULL)`, with an index on `transcription_id`.
- `Store::new` turns on `PRAGMA foreign_keys = ON`: SQLite ignores `ON DELETE CASCADE` without it, and Martin never set it.

Alternatives dropped: reading segments from `state` after `full()` loses the partial segments on failure; storing segments as a JSON column on `transcriptions` makes #3's per-segment speaker updates awkward.

## Left to the builder

Names of helpers, test layout, and where the `Segment` type lives, as long as `db` does not depend on whisper types.
