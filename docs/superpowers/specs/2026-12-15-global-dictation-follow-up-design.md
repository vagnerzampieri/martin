# Global dictation follow-up — design

Issue #23. Approved by Vagner on 2026-12-15.

## Intent

Close what global dictation left open: a press that loses the start of the
speech, a wait nobody explains, English errors in a Portuguese UI, and code
that grew in the wrong places.

## Behaviour

- **Press right after a paste.** The previous clipboard is given back 500 ms
  after the paste. Today the service sleeps through that, so a press in the
  window opens the mic late. Now the service keeps listening: the mic opens at
  once and the clipboard is restored when its time comes, recording or not.
  A pending restore is always finished before the next text is delivered and
  before the service stops, never earlier than 500 ms after its paste. A
  selection the user changed meanwhile is still left alone.
- **Waiting.** While an app job holds the model after a release, the state is
  `waiting` ("Aguardando outra transcrição" / "Waiting for another
  transcription"), then `transcribing` once the model is free. Waiting for
  the model load that the press started stays `transcribing`.
- **Errors.** Every global dictation message shown in the toggle or in a
  notification follows the UI language (the one saved with the toggle).
  A technical detail from the system stays as it came, in parentheses. The
  log stays in English and never carries dictated text.

## Code

- **One mic input** (`audio/mic_input.rs`): opens the default device, knows
  its format and builds the stream. Each of the three capture paths gives it
  a callback. Samples reach the callback in the device's own type, so WAV
  files keep the exact samples they had. Conversions are the current ones:
  i16 to f32 divides by 32767, f32 to i16 multiplies by 32767 and truncates.
- **Errors as a type** (`global_dictation/error.rs`): one enum with the text
  in both languages; `Display` is the English log text.
- **`lib.rs` keeps commands and wiring.** The shared model (slot, holder
  marks, load, idle drop) moves to `transcribe/model_cache.rs`. Enabling,
  startup restore and the model hooks move to `global_dictation/launch.rs`.

## Approaches considered

Where to translate:

1. In Rust, one file with both languages (chosen). Notifications come from
   Rust, sometimes before the window loads, so the window and the
   notification share one text. Cost: texts outside `i18n.js`.
2. Codes from Rust, text in `i18n.js`: notifications would still need their
   own text in Rust.

Restore on another thread was dropped: the service loop already wakes up
while recording, so no clipboard has to be shared between threads.

## Out of scope

- A transcriber pool: a second model doubles the memory #22 just saved.
- Translating errors of recording, import, history and in-app dictation.
- New sample formats.

## Release manual test

Recording, in-app dictation and global dictation each capture sound; two
global dictations in quick succession; a global dictation during a job.
