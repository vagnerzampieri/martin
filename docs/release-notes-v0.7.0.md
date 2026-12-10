# martin v0.7.0

Feature release: **Global dictation**. Dictate into any app, not only into martin. This release also fixes random transcription failures and makes the package run on machines other than the one that built it.

## What's new

- **Global dictation.** Turn on **Ditado global** / **Global dictation** at the bottom of the Dictation tab. In any app, hold **Ctrl+Alt+Space**, speak, and release: the text is transcribed locally and pasted where the cursor is. On GNOME (Wayland), the desktop asks once to allow the shortcut and once to **Allow remote interaction**, which martin uses to paste. If pasting is not possible, the text goes to the clipboard and a notification says so. The shortcut is fixed for now (#28 tracks making it configurable).
- **Timestamped segments.** Recordings and imported files now store each transcribed passage with its start and end time. Nothing changes on screen yet; this is the groundwork for subtitle (SRT) export and You / Others labels.

## Fixes

- **Random "Generic whisper error -6".** whisper-rs called the abort callback through a pointer of the wrong type, so whisper read unrelated memory as "stop now". Long transcriptions failed at random, and a retry with the same audio often worked. Fixed.
- **Cancel now cancels.** The same bug meant the cancel button never stopped a running transcription. It does now, and the recording stays in the pending list.
- **Silently shortened transcriptions.** When that random abort hit after some text was already transcribed, martin saved the partial text as complete without saying anything. Transcriptions made with earlier versions may end before the audio does.
- **Failed saves keep your audio.** If saving the finished transcription fails, the recording is no longer deleted; you can retry it.

## Compatibility

- The package now targets a fixed x86-64 level (AVX, AVX2, FMA, F16C): Intel processors since 2013 and AMD since 2015. Earlier builds were tuned to the build machine's processor and could crash on others.
- On a processor without those instructions, martin shows a warning at startup and does not download the model. History stays available.

## Install

```bash
sudo apt install ./martin_0.7.0_amd64.deb
```

## Full commit log

See `git log v0.6.0..v0.7.0` for the complete history.
