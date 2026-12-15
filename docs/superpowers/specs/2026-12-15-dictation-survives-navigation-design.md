# In-app dictation survives navigation

Issue: #48

## Why

The state of a dictation lives in `Dictation.svelte`. Leaving the tab loses it:
the dictation keeps running with no Stop button, and leaving while it finalizes
keeps Record and Dictation locked until the app restarts.

## Design

`src/lib/dictationSession.js` holds the state and the event listeners, like
`recordingState.js` does for recordings. `Dictation.svelte` only shows it.

- Listeners are registered once, before the first dictation, and never removed.
- Dictation stays reachable at all times. Record is locked while a dictation
  finalizes, as today. `appBusy.js` goes away: the phase says the same.
- Transcribing a pending recording is disabled during a dictation. The backend
  refuses to stop a dictation while another job runs, which would leave the
  same dictation without a Stop button.
- Start answers only after the model loads. Until then the phase is `starting`:
  a second start is ignored and transcribing stays disabled.
- The page's `finalize:complete` handler opens the finished transcription, so
  the component no longer does. During a recording it opens only a dictation
  the user is watching finalize.

## Approaches

- **A, chosen: state outside the component.** Fixes both problems.
- **B: unlock from a global listener.** Leaves the running dictation stranded.
- **C: lock History too.** Undoes b19d34d, which kept it free on purpose.
