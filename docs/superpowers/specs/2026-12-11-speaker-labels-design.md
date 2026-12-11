# Speaker labels: You / Others — Design

Issue: #3. Status: approach and outline approved in conversation (2026-12-11).

## Intent

A recording of an online meeting or class has two sources Martin already captures apart: the microphone (the person recording) and the system audio (everyone else). Today they are mixed on stop and that information is lost. Labelling each part of the transcript as **Você** (You) or **Outros** (Others) turns it into a dialogue, and lets summaries and the chat (#6) say who said what.

## Goals

- A recording made with both sources produces a transcript whose segments are labelled You or Others, in time order.
- The transcription view shows a labelled transcription as a dialogue: consecutive segments of the same speaker form one turn.
- Summaries and the chat send the labelled dialogue instead of the plain text when labels exist.
- Mic-only recordings, imported files, dictation and transcriptions made before this change keep working exactly as today, without labels.
- Transcription takes the same time as today.

## Non-goals

- Telling apart different people inside "Others" (diarization).
- Correcting a label by hand.
- Labels in exports (Markdown, text, SRT) and in the copy button: they keep the plain text.
- Automatic titles: they keep using the plain text.
- Labels for the live preview (#10) or dictation.

## Anti-goals

- Making transcription slower or running Whisper more than once per recording.
- Invented text: a silent or noisy track must never produce words of its own.
- Duplicated speech when the person uses speakers instead of headphones.
- Changing `transcriptions.text`: search, copy and export depend on it.
- New crates or npm packages.

## Constraints (verified)

- **Whisper's cost does not drop for a quiet track.** Measured with the small model on this machine, 60 s of audio each: speech 8.7 s (440 chars), pure silence 5.2 s, low noise 12.3 s — and the noise produced 81 characters of invented text. Transcribing each source separately (the issue's proposal) would roughly double the time and invent text in quiet stretches.
- `audio::capture::finalize_recording` mixes `mic_path` and `system_path` sample by sample from sample 0 (`audio/mix.rs`), then deletes both. Mixing requires equal sample rate and channel count; on a mismatch or a missing system file it falls back to the mic file alone. Segment timestamps from the finalize job are relative to the start of the mixed file, so they line up with both tracks.
- `transcription_segments.speaker TEXT` already exists and is always NULL; `Segment` has no speaker field; `replace_segments` and `list_segments` ignore the column.
- A recording becomes a `pending_recordings` row (`file_path`, `duration_secs`); `transcribe_pending_recording` builds `JobKind::PendingFile { wav_path, pending_id }` and `save_completion` stores the segments only for pending-file jobs.
- `vad::SILENCE_THRESHOLD` is `0.005` RMS on samples normalized to [-1, 1].
- **Not verified: how far apart the two tracks start.** cpal and `pw-record` start separately and nothing aligns them; the mix already assumes they start together. Measuring it needs a sound played through speakers during a real recording, so it goes to the release checklist. Both run on the PipeWire graph clock, so drift over a long recording is not expected. The labelling tolerates a start offset of a few hundred milliseconds, because each segment is labelled by the majority of the 100 ms frames it covers and Whisper segments last seconds; only frames at a change of turn are affected.

## Approaches

1. **One transcription of the mix, labelled by which track was active (chosen).** Same Whisper time as today. The system track is clean (no room echo), so "the system track had voice: Others; only the mic had voice: You" holds even without headphones. Cost: a Whisper segment that spans a change of turn gets one label (the majority), and speech over each other is labelled Others.
2. **Two transcriptions, one per track (the issue's proposal).** Exact per-speaker text, but about twice the time, invented text in quiet stretches, and duplicated speech without headphones.
3. **Cut turns from the activity and transcribe each turn.** Good labels, but many short Whisper calls, lost context between pieces, and much more code.

## Design

### Measuring activity while mixing (`src-tauri/src/audio/activity.rs`)

The mix loop already reads every sample of both tracks; it also feeds a meter, so no file is read twice. Per 100 ms frame (sample rate / 10 frames of interleaved samples, all channels), the meter keeps the RMS of each track, samples normalized by `i16::MAX`.

`SpeakerActivity` holds the frames and encodes to a BLOB of 4 bytes per frame: mic level then system level, each `u16` little-endian, `round(rms * 10_000)` clamped to `u16::MAX`. One hour is 36,000 frames, about 140 KB. Decoding a BLOB whose length is not a multiple of 4 is an error.

`mix_wav_files` returns the activity it measured. `finalize_recording` returns it with the output path only when the mix succeeded; the mic-only fallbacks return none.

### Keeping it with the pending recording

`pending_recordings` gains `speaker_activity BLOB` (nullable), added with the same idempotent `ALTER TABLE … ADD COLUMN` pattern as `audio_path`. `stop_recording` saves it; imports and older rows have NULL. The activity stays as long as the pending row does, so a failed or cancelled transcription retried later still gets labels. It is deleted with the row.

### Labelling segments

`Speaker { You, Others }` is stored in `transcription_segments.speaker` as `'you'` / `'others'` and serialized the same way (lowercase); `Segment` gains `speaker: Option<Speaker>`.

`label(segment, activity) -> Option<Speaker>` looks at the frames the segment covers (`start_ms / 100` up to `end_ms / 100`, inclusive, clipped to the frames that exist). A frame counts for **Others** when the system level is at or above the threshold, and for **You** when only the mic level is. The label is Others when its count is at least You's and greater than zero, You when You's count is greater, and none when no frame was active. The threshold is a named constant, `ACTIVITY_THRESHOLD`, starting at the same `0.005` as `vad::SILENCE_THRESHOLD`; it is not calibrated on real recordings yet, and the manual release test checks it. Room noise on the mic does not matter much: a segment is speech somewhere, so a segment where the system track is quiet is the mic's speech anyway.

Labels are applied to a recording only when **both** speakers occur in it. A recording where only You appears (an in-person class: the system track was captured but stayed quiet, and the lecturer speaks into the mic) or only Others appears (a webinar where the person never spoke) gets no labels and shows as plain text, as today. Labelling the lecturer of an in-person class "Você" would be wrong. (Builder's call, accepted: the issue assumed every two-source recording is a conversation.)

`label` runs on the segments the job keeps (after `push_segment` drops the empty ones). A segment whose frame range is empty after clipping (times past the end of the activity, or `end_ms < start_ms`) gets no label.

The labels are applied in the pending-file job before the segments are saved (the both-speakers rule decides per recording); `replace_segments` writes the column and `list_segments` reads it. Dictation jobs store no segments and are unaffected.

### The dialogue

`dialogue(segments) -> Option<String>` returns none when no segment has a label. Otherwise it merges consecutive segments of the same speaker into one turn, `"Você: …"` or `"Outros: …"`, turns separated by a blank line. A segment without a label continues the current turn; unlabelled segments before the first label form a paragraph with no prefix. The prefixes are fixed Portuguese, like the summary prompts.

`summarize_transcription` and `ask_about_transcription` use the dialogue when it exists and the plain text otherwise. `transcriptions.text` is not changed.

### The view

`list_segments` returns the speaker. When a transcription has labelled segments (any segment with a speaker), the transcription view shows the turns instead of the plain text: each turn with its speaker name (i18n `speakerYou` "Você" / "You", `speakerOthers` "Outros" / "Others") and visually distinct per speaker. The search highlight works inside the turns as it does on the plain text. Without labels the view is unchanged.

## What is left to the builder

- How the meter plugs into the mix loop, and the exact types (as long as the BLOB format above holds).
- Turn layout and styling, within the view's existing look.
- Whether the turns are built in Rust (returned by a command) or in JS from `list_segments`; the prompt dialogue is built in Rust.

## Acceptance (from the issue)

- Recordings with both sources produce a transcript with You/Others labels.
- Segments are ordered by timestamp.
- Mic-only recordings keep working unchanged.
- The summary prompt receives the labelled dialogue.
