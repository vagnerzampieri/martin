# Keep a recording whose transcription failed partway

Issue: #54

## Problem

When Whisper fails partway through a recording, the text so far is saved as a complete transcription and the recording is deleted. The rule came from dictations, which share the finalize function. The error is also easy to miss: only the Record tab listens for it.

## Approaches

- **A, chosen by the user: treat it as a failure that can be retried.** The recording stays pending, the text so far stays in the History as Partial, every tab shows a notice, and a successful retry replaces the earlier attempts.
- B: only stop deleting. No schema change, but every retry leaves a partial to delete by hand.
- C: resume from the failure point. Saves time, but joining the pieces is complex and nothing shows these failures are common.

## Behavior

- Failed partway: text and segments are saved, status stays `partial`, WAV and pending row stay, `transcription://error` carries `transcription_incomplete`.
- A later attempt that succeeds deletes the earlier partial attempts of the same recording, with their summary and chat, which were based on incomplete text. This also covers attempts cut by a crash or a full failure.
- A title the user typed on an earlier attempt moves to the new transcription. Automatic titles never replace a typed title.
- Cancelling a retry discards only that retry.
- The notice for a failed recording lives in the top banner, on every tab, until closed or until another transcription starts.
- Dictations behave as before.

## Schema

- `transcriptions.pending_recording_id`, nullable, references `pending_recordings(id) ON DELETE SET NULL`: the recording this row is an attempt at.
- `transcriptions.title_edited`, 0 or 1, default 0: the user typed the title.
