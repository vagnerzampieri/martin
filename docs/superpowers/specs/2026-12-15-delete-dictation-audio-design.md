# Delete dictation audio when it is no longer needed

Issue: #51

## Problem

Every in-app dictation writes `dictation_<ms>.wav` and nothing ever deletes it. Nothing reads it either. It is left behind when a dictation is deleted, when startup sweeps an empty partial, and when the model fails to load after the microphone opened.

## Approaches

- **A, chosen by the user: keep the audio only while it can be useful.** Delete it once the final text is saved, as recordings already do. Keep it after a crash or a failed transcription, until the row is deleted.
- B: keep it until the row is deleted. Still costs about 4 MB a minute for a file nothing reads.
- C: never write it. Simplest, but a crash loses the audio of whatever was not transcribed yet.

## Behavior

- Dictation saved as complete with all its audio transcribed: the file is deleted and `audio_path` cleared.
- Any part of it not transcribed (a failed pass whose audio was dropped, a failed final pass, a panic): the text is saved as before, but the file and `audio_path` stay. Audio of a failed live pass that is still in the buffer is transcribed again on stop.
- Dictation failed or app crashed: file and `audio_path` stay.
- While recording, the WAV header is updated once a second. Otherwise the file left by a crash says it has no samples and opens as empty.
- Row deleted from the History, or dictation cancelled while finalizing: the row goes first, then the file.
- Dictation that fails to start: its file is deleted.
- Startup sweeps a partial row without text only if its audio is shorter than 2 s or missing. Otherwise the audio is the only copy, so the row stays in the History.
- Startup never touches a file modified in the last minute: another martin window may be recording it.
- Startup, after the empty-partial sweep: `dictation_*.wav` files in the data folder that no row names are deleted. This removes files left by earlier versions.
- Completed dictations from earlier versions keep their audio until deleted, because the README promised it.
- A missing file counts as deleted. Any other failure is logged and never blocks the user's action; the startup sweep retries files that lost their row.

## Code

`src-tauri/src/dictation_audio.rs` owns the file name, the deletion rules and the sweep. The store only gains `clear_audio_path` and `audio_paths`.
