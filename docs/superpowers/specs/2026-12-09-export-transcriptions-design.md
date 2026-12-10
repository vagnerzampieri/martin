# Export transcriptions (#2)

Replaces the June spec on branch `feat/2-export-transcriptions` (commit e919c80). That spec predates #13 and built its own segment table. #13 shipped the segments, so this version only exports.

## Intent

Transcriptions live only inside Martin. The user needs to take them into other tools (Obsidian, Notion, Word) or use them as subtitles. Export a transcription as Markdown, plain text or SRT through the native save dialog, from the transcription view and from the history list.

## Goals

- Markdown with title, date, language, duration, the summary when present, and the text.
- Plain text: the transcription text only.
- SRT built from the real segment timestamps in `transcription_segments`.
- The exported file follows the UI language, like the rest of the app.
- "Copy text" in the transcription view keeps working (it already exists; no change).

## Non-goals

- Estimated timestamps for transcriptions without segments.
- Backfilling segments for old transcriptions.
- Speaker labels in SRT (#3).
- Exporting several transcriptions at once.

## Which transcriptions can export SRT

Only those with rows in `transcription_segments`: recordings and imported audio finished on v0.7.0 or later. In-app dictation and older transcriptions have none. For them the SRT option is disabled, with a tooltip saying why. Markdown and plain text work for every transcription, including a `partial` one (it exports the text it has).

## Approaches

1. **Format in the frontend (chosen).** Pure functions in `src/lib/export.js` build the three formats and the default file name, reusing `t()` from `i18n.js` and `formatDate` / `formatDuration` from `format.js`. Rust gets two small commands: list a transcription's segments, and write a string to a path. Vitest comes in as a dev dependency to test the functions; the project's CLAUDE.md already names it for frontend tests.
2. **Format in Rust.** Tests stay in `cargo test` with no new dependency, but the frontend would have to send translated labels and pre-formatted dates to Rust, so formatting would live half on each side. Dropped.

## Design

### Backend

- `Segment` (`transcribe/segment.rs`) derives `Serialize`.
- `Transcription` gains `has_segments: bool`, filled in `Store::list` and `Store::get` with `EXISTS (SELECT 1 FROM transcription_segments WHERE transcription_id = transcriptions.id)`.
- Command `list_segments(id: i64) -> Result<Vec<Segment>, String>`, delegating to the existing `Store::list_segments`.
- Command `write_export_file(path: String, contents: String) -> Result<(), String>`: `std::fs::write`, the error mapped to a readable message. The path always comes from the save dialog.
- `capabilities/default.json` gains `dialog:allow-save`.

### `src/lib/export.js`

- `toMarkdown(transcription)`:

  ```markdown
  # {title}

  {formatDate(created_at)} · {language} · {formatDuration(duration_secs)}

  ## {t("summary")}        ← only when summary is non-empty

  {summary}

  ## {t("transcription")}

  {text}
  ```

- `toPlainText(transcription)`: `text`, with a trailing newline.
- `toSrt(segments)`: standard SRT. Cues are numbered from 1, times are `HH:MM:SS,mmm --> HH:MM:SS,mmm`, the text is trimmed (whisper segments start with a space), cues are separated by a blank line, and lines end in `\n`. Uses a helper `formatSrtTime(ms)`.
- `defaultExportFilename(title, createdAt, format)`: `{slug}-{YYYY-MM-DD}.{md|txt|srt}`. The slug is the title lowercased, without accents, with every run of other characters replaced by one `-` and no leading or trailing `-`. It falls back to `martin` when empty. The date is the first 10 characters of `created_at`.

### UI

- New `ExportMenu.svelte` with props `{ transcription }`: an "Export" button that opens Markdown / Text / SRT. Choosing one runs `save()` from `@tauri-apps/plugin-dialog`, with the format's extension filter and the default name. On cancel, nothing happens. Otherwise, for SRT it calls `list_segments`, then the formatter, then `write_export_file`. It shows short inline success or error feedback, following the pattern of `btn-copy-section`. It closes on click outside and on `Escape`.
- `TranscriptionView.svelte` places it in the header next to "Summarize".
- `History.svelte` places it on each item, between summarize and delete, with `stopPropagation` so it does not open the transcription.
- New pt/en keys in `i18n.js`: `export`, `exportMarkdown`, `exportText`, `exportSrt`, `srtUnavailable`, `exported`, `exportFailed`.

## Errors

- SRT without segments: disabled in the UI. If it is reached anyway (`list_segments` returns empty), it shows `exportFailed` and writes nothing, so it never writes an empty `.srt`.
- A failed write (no permission, disk full): the Rust error reaches the inline feedback.
- A cancelled dialog: no-op.

## Tests

- **Rust:** `has_segments` is false without segments and true with them, in `list` and in `get`; `list_segments` returns the segments in order.
- **Vitest (`npm test`):**
  - `formatSrtTime` for 0, under 1 s, and over 1 h.
  - `toSrt` with one and with several segments, including text trimming.
  - `toMarkdown` with and without a summary.
  - `toPlainText`.
  - `defaultExportFilename` with accents, symbols, an empty title, and each extension.

## Acceptance criteria (from the issue)

- [ ] Export available from the transcription view and from history
- [ ] Markdown includes metadata (title, date) and the summary when present
- [ ] SRT uses real segment timestamps
- [ ] Copy to clipboard works for the full transcript

## Left to the builder

The component's markup and styles, the test file layout, and whether `toMarkdown` calls `t()` directly or receives it as a parameter, as long as the Vitest tests do not depend on `navigator.language`.

`formatDate` always formats as pt-BR today, so an English Markdown export gets a pt-BR date. Fixing that belongs to `format.js`, not this change.
