# martin

Privacy-first meeting transcriber and dictation tool for Linux. Records microphone and system audio, transcribes locally with Whisper, stores results in SQLite. Your audio never leaves your machine, and after the model download transcription needs no internet. AI summaries are optional and run on a local Ollama model or on Claude, in the cloud.

Two modes: **Record** meetings with dual audio capture (mic + system), or **Dictate** with real-time speech-to-text that shows words as you speak.

## Screenshots

The interface follows the system language, Portuguese or English. The content below is demo data.

### Record and dictate

| Recorder and pending recordings | Recording with live transcription |
|---------------------------------|-----------------------------------|
| ![Recorder and pending recordings](docs/images/recorder-pending.png) | ![Recording with live transcription](docs/images/recorder-recording.png) |

| Dictation | Transcription in progress |
|-----------|---------------------------|
| ![Dictation](docs/images/dictation.png) | ![Transcription in progress](docs/images/finalizing.png) |

### Find and use your transcriptions

| History | Search |
|---------|--------|
| ![History](docs/images/history.png) | ![Search](docs/images/search.png) |

| Transcription with You/Others | Summary and questions |
|-------------------------------|-----------------------|
| ![Transcription with You/Others](docs/images/transcription.png) | ![Summary and questions](docs/images/summary.png) |

| Export | Summary templates |
|--------|-------------------|
| ![Export](docs/images/export.png) | ![Summary templates](docs/images/templates.png) |

### Settings

| Glossary | AI backend |
|----------|------------|
| ![Glossary](docs/images/glossary.png) | ![AI backend](docs/images/ai-settings.png) |

## Features

### Recording mode
- **Dual audio capture** — records microphone + system audio (browser, Zoom, Meet) via PipeWire
- **Import audio files** — bring in existing audio (mp3, m4a, wav, ogg, flac) decoded locally with Symphonia; the file lands in the pending list and transcribes through the same flow
- **Pending recordings** — recordings are tracked in the database, survive app restarts, and can be transcribed or deleted from a list
- **Non-blocking stop** — stopping long recordings runs mixing in the background, UI stays responsive
- **Record while transcribing** — start a new recording or import another file while a previous transcription is still finalizing; progress is shown as a non-modal banner at the top of the app and stays visible across tabs
- **Cancel a transcription** — stop a transcription that is still running; the recording stays in the pending list
- **Safe to retry** — if a transcription fails partway, the recording stays in the pending list and the text so far is kept in the history, marked Partial. A retry that works replaces it and keeps a title you typed; the summary and questions of the partial one are deleted
- **Live transcription preview (opt-in)** — turn on **Show live transcription** / **Mostrar transcrição ao vivo** before or during a recording to see the text of both the mic and system audio as it is spoken; the preview is never saved, the stored transcription still comes from the full recording
- **Timestamped segments** — each transcribed passage is stored with its start and end time, used for SRT export and the You / Others labels

### Dictation mode
- **Real-time transcription** — speaks and sees text appear live as you talk
- **Mic-only capture** — uses microphone directly, no system audio needed
- **Three-state indicator** — Listening / Processing / Paused, so you know what the app is doing
- **VU meter** — visual confirmation that the microphone is picking up your voice
- **Provisional vs stable text** — recently transcribed text shown in gray italic (may still be refined), confirmed text in normal style
- **Automatic paragraphs** — long pauses (about 5 s) become paragraph breaks in the output
- **Voice formatting commands** — say "novo parágrafo", "nova linha", "ponto final", "vírgula", "ponto de interrogação", "ponto de exclamação", "abre aspas", "fecha aspas" to insert formatting
- **Smart capitalization** — sentences are capitalized automatically and punctuation spacing is normalized
- **Silence-aware** — skips whisper passes during silence to save CPU
- **Continuous auto-save** — the transcript is saved every 5 seconds, so a crash loses only the last few seconds of text
- **Audio kept only as a safety net** — the raw mic audio is written to `~/.local/share/com.nuuvem.martin/` while you dictate and deleted once the text is saved. If the app crashes or part of the dictation could not be transcribed, the WAV stays until you delete the dictation from the history
- **Global dictation** — hold Ctrl+Alt+Space (or the shortcut you pick) in any app, speak, release, and the text is pasted where the cursor is (see [Global dictation](#global-dictation))

### General
- **Auto-download model** — Whisper model downloads automatically on first use, with progress bar
- **Local transcription** — Whisper runs on your machine, no internet needed
- **Glossary** — register technical terms, names and acronyms Whisper tends to get wrong; they are used as a hint on every transcription
- **Bilingual UI** — Portuguese and English, follows system locale (also used for transcription language)
- **Transcription history** — browse, view, copy, and delete past transcriptions
- **Export** — save a transcription as Markdown (with title, date and summary), plain text, or SRT subtitles from its timed segments
- **Search** — find transcriptions by words in the title, text or summary, ignoring accents; open a result with the words highlighted
- **AI summary** — summarize transcriptions using a local Ollama model (offline) or the Claude Code CLI, chosen in the AI settings, with copy support
- **You / Others** — a recording of an online meeting or class (microphone + system audio) shows as a dialogue: what you said and what the others said, told apart by which source was active, with no extra transcription time; summaries and the chat get the dialogue too
- **Chat with a transcription** — ask free-form questions about a transcription ("what was decided about X?", "list every deadline") and get answers from the same AI backend; the conversation is kept per transcription and can be cleared
- **Prompt templates** — choose what the summary produces (meeting summary, class notes, action items, or your own prompts) and redo a summary with another template
- **Titles** — rename any transcription from its view; optionally, turn on "Generate titles automatically" in the AI settings and the chosen backend titles each finished transcription from its first 3000 characters (off by default, since with Claude that text leaves your computer)
- **Privacy first** — transcription runs locally and the data stays in a local SQLite database. The audio of recordings and dictations is deleted once the text is saved. Dictations made with version 0.7.0 or earlier keep theirs until you delete them from the history. With Claude as the AI backend, the transcript text goes to the cloud for summaries, questions and automatic titles; with Ollama it stays on your machine

## Requirements

- Linux with PipeWire (Ubuntu 22.10+, Fedora 36+, etc.)
- `pw-record` and `wpctl` (included with PipeWire)
- Rust 1.94+
- Node.js 22.17+

### System dependencies

```bash
# Ubuntu/Debian
sudo apt install -y libwebkit2gtk-4.1-dev libgtk-3-dev libasound2-dev libpulse-dev \
  build-essential libayatana-appindicator3-dev librsvg2-dev pipewire
```

## Install

### From .deb (recommended)

Download the latest `.deb` from [GitHub Releases](https://github.com/vagnerzampieri/martin/releases) and install:

```bash
sudo apt install ./martin_<version>_amd64.deb
```

On first use, the app automatically downloads the Whisper model (~466MB). Internet required only for this one-time download.

### From source

```bash
git clone https://github.com/vagnerzampieri/martin.git
cd martin
npm install
cargo install tauri-cli --version "^2"
cargo tauri build
```

The binary will be in `src-tauri/target/release/martin`.

## Usage

### Recording a meeting

1. Open martin and select the **Record** tab
2. Click **Start Recording** / **Iniciar Gravação**
3. Have your meeting — both your mic and system audio are captured
4. Optionally tick **Show live transcription** / **Mostrar transcrição ao vivo** to follow the text while you record (it uses extra CPU and needs the Whisper model)
5. Click **Stop Recording** / **Parar Gravação** — recording appears in the pending list
6. Click **Transcribe** / **Transcrever** on the pending item — wait for local transcription
7. Done. Text is saved, audio is deleted.

You can record multiple times before transcribing — each recording is tracked separately. Close and reopen the app; your pending recordings are still there.

### Importing an audio file

1. On the **Record** tab, click **Import audio** / **Importar áudio**
2. Pick an audio file (mp3, m4a, wav, ogg, flac) — the file dialog is filtered to supported formats
3. The file is decoded locally and appears in the pending list, just like a recording
4. Click **Transcribe** / **Transcrever** to transcribe it

Your original file is never modified — martin decodes a private copy and removes it after a successful transcription.

### Dictating text

1. Select the **Dictation** / **Ditado** tab
2. Click **Start Dictation** / **Iniciar Ditado**
3. Speak — text appears in real time as you talk
4. Click **Stop Dictation** / **Parar Ditado** — the full text is saved to history

### Global dictation

Turn on **Global dictation** / **Ditado global** at the bottom of the Dictation tab. Then, in any app, hold **Ctrl+Alt+Space**, speak, and release: the text is transcribed locally and pasted where the cursor is. Taps shorter than 300 ms and silence paste nothing. Whisper's window is sized to the clip, so a short dictation comes back about three times faster than with the full 30 s window, with accuracy within measurement noise ([benchmark](scripts/audio-ctx-benchmark/README.md)).

The Whisper model (about 470 MB of memory with `small`) loads when you press the shortcut, while you speak, and leaves memory after 5 minutes without any transcription.

Verified on GNOME 49 (Wayland): the desktop asks once to bind the shortcut and once to **Allow remote interaction**, which martin needs to send the paste key. martin stores a restore token, so later launches do not ask again. KDE, X11 and other desktops are expected to work through the same mechanisms but are not tested yet.

Pick another combination with **Change shortcut** / **Trocar atalho**, next to the toggle. On Wayland the desktop opens its own window to choose it: click the pencil, press the new combination, then confirm. On X11, Windows and macOS you press it inside martin, and it needs Ctrl, Alt or Super, or must be a function key. The choice is kept after a restart, and cancelling keeps the one you had.

If a recording is being transcribed when you release, the dictation waits for it and the text is only copied, because the focused window may have changed.

If pasting is not possible, the text is copied to the clipboard and a notification says so.

If you deny **Allow remote interaction**, global dictation stays on but only copies the text, and martin asks for the permission again the next time you turn it on or launch the app.

### Glossary

Click **Glossário** / **Glossary** in the header to add terms such as foreign author names, institution acronyms or project names. martin passes them to Whisper as a recognition hint on every recording, import and dictation. Only about 60 to 80 terms fit in the hint, so add the ones that show up most. A change takes effect on the next transcription, not on one already running.

### AI backend

Summaries, questions and automatic titles need one of two backends. Pick it under **IA** / **AI** in the header:

- **Ollama (local, offline)** — install [Ollama](https://ollama.com), start it with `ollama serve` and get a model with `ollama pull <model>`. The text stays on your machine.
- **Claude CLI (cloud)** — install [Claude Code](https://claude.com/claude-code) and sign in. The text of the transcription is sent to Claude.

If you have not picked one and only one is available, martin uses that one. Recording, dictation and search work without either.

### Using a transcription

Open a transcription from the **Histórico** / **History** tab. The search box there matches words in the title, text and summary.

- **Summary** — pick a template and click **Resumir** / **Summarize**. To try another template, pick it and click **Refazer resumo** / **Redo summary**. Edit or add templates under **Templates** in the header; `{transcript}` marks where the text goes.
- **Questions** — type under **Perguntas sobre a transcrição** / **Ask about this transcription**. With a local model the first question can take a few minutes, because the model reads the whole transcript first.
- **Export** — click **Exportar** / **Export** and choose Markdown, text or SRT subtitles. SRT needs timed segments, so it is not available for dictations.
- **Title** — click **Renomear** / **Rename**.

### Voice commands (Portuguese)

Speak these phrases mid-dictation to insert punctuation or formatting.
Matching is **case-insensitive** and **accent-insensitive** — `novo paragrafo`
works the same as `novo parágrafo`, and Whisper dropping a diacritic
does not break the command.

| Say (PT)                                   | Produces  |
|--------------------------------------------|-----------|
| `novo parágrafo` *or* `ponto parágrafo`    | new paragraph (`\n\n`) |
| `nova linha`                               | newline (`\n`) |
| `ponto final`                              | `.`       |
| `vírgula`                                  | `,`       |
| `ponto de interrogação`                    | `?`       |
| `ponto de exclamação`                      | `!`       |
| `abre aspas`                               | `"` (opening) |
| `fecha aspas`                              | `"` (closing) |

The dictation also reacts to silence:

- A pause of **~2 seconds** flips the UI state to **Pausa detectada**
  (no other effect — speak again and it resumes)
- A pause of **~5 seconds** commits the current text and starts a new
  paragraph automatically — useful when you stop to think between thoughts

### Logs

Martin writes its log to `~/.local/share/com.nuuvem.martin/logs/martin.log` and also prints it to the terminal. The file rotates at 1 MB and keeps the 5 most recent files, so it never takes more than about 5 MB. Each line has the local time and a level. Timing lines show how long Whisper took (with its real-time factor), each AI call and each global dictation. Run with `MARTIN_LOG=debug` for per-step detail. The log holds ids, sizes, durations and errors, never transcript text, prompts or summaries.

## How audio capture works

### Recording mode

Records two audio sources simultaneously:

- **Microphone** — captured via cpal (ALSA backend)
- **System audio** — captured via `pw-record` targeting the default PipeWire sink

When you stop recording, both WAV files are mixed into a single file. If PipeWire is not available or the system audio is corrupt, martin falls back to microphone-only recording. The mixed file is saved as a pending recording and can be transcribed later.

With the live preview on, a worker polls every 500 ms: it copies the mic samples from the capture callback, reads the system audio from the `pw-record` file as it grows, mixes both in memory and re-transcribes a window of at most 30 s. It takes the shared Whisper model only for each pass and skips the pass when another transcription holds it. The WAV files are not touched and the preview text is never stored.

### Dictation mode

Captures microphone audio via cpal and transcribes in real time:

- Audio streams into a shared buffer at the device's native sample rate
- A second thread emits the audio level (`dictation://level`) and session state (`dictation://state`, one of `listening`/`processing`/`paused`) for UI feedback
- Every ~500ms, the transcription loop drains new samples, measures RMS, and skips the whisper pass if the chunk is silent
- When there is enough new audio, the full accumulated buffer is converted to mono 16kHz and sent to Whisper for re-transcription (this is what keeps the output accurate — Whisper self-corrects with more context)
- The output passes through a text-normalization pipeline (voice command substitution → punctuation spacing → whitespace collapse → sentence capitalization) before being emitted
- A pause of about 5 s commits the current text as a segment and inserts a paragraph break (`\n\n`) before the next segment
- When the buffer exceeds 120 seconds, the current segment is committed (reusing the last transcription) and a new buffer starts
- The mic audio is written to a WAV file in real time, so a crash does not lose it; the file is deleted once all of it became text and the text is saved
- The partial transcription row is created on `Start Dictation` and updated every ~5s during the session; on `Stop Dictation` the same row is finalized

## Whisper Models

| Model | Size | Quality | Speed |
|-------|------|---------|-------|
| tiny | 75MB | Usable | Fast |
| base | 142MB | Good | Fast |
| small | 466MB | Very good | Moderate |
| medium | 1.5GB | Excellent | Slow |

Download with: `./scripts/download-model.sh <model>`

## Development

```bash
cargo tauri dev          # Full app dev mode with hot reload
cargo test               # Run Rust tests
npm run check            # Svelte/TypeScript type checking
cargo fmt                # Format Rust code
cargo clippy             # Lint Rust code
./scripts/build-release.sh  # Release packages (.deb, .rpm, AppImage)
```

Build release packages with `./scripts/build-release.sh`, not `cargo tauri build`: it compiles whisper.cpp for a fixed x86-64 level (AVX2) so the package runs on other machines, and fails if the build is tied to your CPU. On a CPU without AVX2, martin shows a warning at startup instead of downloading the model.

### Checks and releases

Every pull request runs the checks above on Linux, and the Rust tests also on Windows and macOS (`.github/workflows/ci.yml`).

To release, set the new version in `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml` and `src-tauri/Cargo.lock` (any `cargo build` updates it), write `docs/release-notes-v<version>.md`, and push a `v<version>` tag. `.github/workflows/release.yml` builds the installers for Linux, Windows and macOS (Apple Silicon), opens them on a clean machine to transcribe a short clip (all but the `.rpm`), and leaves them in a draft release for you to publish. To try the installers without releasing, run the **Installers** workflow by hand; they stay available in the run for one day.

## Architecture

```
src-tauri/src/
├── lib.rs              # Tauri commands, app state
├── logging.rs          # Log file, rotation and level (MARTIN_LOG)
├── timing.rs           # Real-time factor for timing lines
├── auto_title.rs       # Background AI title for a finished transcription (opt-in)
├── audio/
│   ├── capture.rs      # Mic (cpal) + system audio (pw-record)
│   ├── mic_input.rs    # Default microphone, shared by recording and both dictations
│   ├── system/         # System audio per platform (PipeWire on Linux)
│   ├── import.rs       # Decode external audio files (Symphonia) → mono WAV
│   ├── mix.rs          # WAV mixing (mic + system → single file)
│   ├── activity.rs     # Each track's level per 100 ms, measured while mixing
│   ├── preview_tap.rs  # Copy of mic samples for the live preview, only while it is on
│   └── wav_writer.rs   # Thread-safe WAV writer (used by recorder and dictation)
├── db/
│   ├── store.rs        # SQLite CRUD for transcriptions, segments, pending recordings, glossary, settings
│   ├── store/attempts.rs # Attempts at transcribing a recording; the good one replaces the rest
│   ├── store/prompt_templates.rs # Summary prompt templates and which one a summary uses
│   ├── store/live_preview.rs # Live preview toggle setting
│   ├── store/chat.rs   # Questions and answers kept per transcription
│   └── store/titles.rs # Auto titles setting and the rename-safe title update
├── dictation.rs        # Real-time mic capture + transcription loop + level/state emitter
├── dictation_audio.rs  # When the WAV of a dictation is deleted
├── live_preview/       # Opt-in live transcript while recording: mixer, system file tail, window, worker
├── global_dictation/   # Push-to-talk: shortcut, mic, clipboard, paste key, service
├── model.rs            # Auto-download Whisper model with progress events
├── postprocess.rs      # Pure text normalization: voice commands, spacing, capitalization
├── llm/                # AI summaries, titles and chat
│   ├── mod.rs          # LlmBackend: Claude CLI or Ollama
│   ├── claude_cli.rs   # `claude -p` with the prompt on stdin, and the PATH lookup
│   ├── ollama.rs       # Ollama HTTP client, context sizing (chat keeps it stable so follow-ups reuse the cache)
│   ├── prompt.rs       # Template + transcript → prompt
│   ├── chat.rs         # Transcript + earlier exchanges + question → chat prompt
│   ├── title.rs        # Title prompt and cleanup of the model answer
│   └── choice.rs       # the user's backend choice and what is installed
├── vad.rs              # Pure RMS-based silence detection helpers
└── transcribe/
    ├── whisper.rs      # Whisper transcription + WAV loading + resampling
    ├── segment.rs      # Timestamped transcript segment, with its speaker
    ├── speakers.rs     # Labels segments You/Others from track activity; the dialogue for prompts
    ├── model_cache.rs  # The one Whisper model in memory: loads on demand, unloads when idle
    ├── shared_transcriber.rs # Rules for sharing that model between jobs and dictation
    ├── cpu.rs          # Checks the CPU can run the build
    ├── glossary.rs     # Glossary terms → Whisper initial prompt
    └── job.rs          # Finalize worker + cancel/progress orchestration

src/
├── lib/
│   ├── i18n.js         # Locale detection + translations (pt/en)
│   ├── format.js       # Shared date/duration formatting
│   ├── dictationSession.js # Cross-tab dictation state + Tauri listeners (survives navigation)
│   ├── finalizeProgress.js # Cross-tab store + Tauri listeners for pending-file finalize
│   ├── recordingState.js   # Cross-tab recording state (survives navigation between tabs)
│   ├── Recorder.svelte # Recording controls + pending recordings list
│   ├── LivePreview.svelte # Live preview panel while recording
│   ├── livePreview.js  # Live preview text store and reducers
│   ├── Dictation.svelte # Real-time dictation with state/level/provisional UI
│   ├── GlobalDictationToggle.svelte # Global dictation switch + status
│   ├── Glossary.svelte # Glossary modal
│   ├── PromptTemplates.svelte # Prompt templates modal
│   ├── VuMeter.svelte  # Audio-level meter component
│   ├── FinalizingProgress.svelte # Modal progress overlay (dictation finalize)
│   ├── FinalizeBanner.svelte # Non-modal banner for pending-file finalize
│   ├── ModelDownload.svelte # Model download progress overlay
│   ├── History.svelte  # Transcription list
│   ├── TranscriptChat.svelte # Questions about a transcription
│   ├── chat.js         # Chat helpers and error messages
│   ├── AiSettings.svelte # AI backend and automatic titles modal
│   ├── aiStatus.js     # What the summary button does for each AI status
│   ├── promptTemplates.js # Shared template list and error messages
│   ├── ExportMenu.svelte # Export button and format menu
│   ├── export.js       # Markdown, text and SRT output
│   ├── dialogue.js     # Groups segments into You/Others turns
│   ├── highlight.js    # Marks the searched words
│   ├── keepLatest.js   # Ignores results of outdated async calls
│   ├── liveText.js     # Builds the live text of a running transcription
│   ├── transcribeBlock.js # Why a pending recording cannot be transcribed now
│   ├── titles.js       # Title event and rename helpers
│   ├── log.js          # Frontend lines for the log file
│   └── TranscriptionView.svelte  # View + rename + copy + summarize with a template
└── routes/
    └── +page.svelte    # Main page (three tabs: Record / Dictation / History)
```

## License

GPLv3
