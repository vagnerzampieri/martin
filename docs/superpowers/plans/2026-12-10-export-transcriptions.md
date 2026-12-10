# Export Transcriptions Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Export a transcription as Markdown, plain text or SRT through the native save dialog, from the transcription view and from history.

**Architecture:** Formatting is pure JavaScript in `src/lib/export.js`, tested with Vitest. Rust exposes whether a transcription has segments, lists them, and writes a string to the path the save dialog returned. A new `ExportMenu.svelte` ties both together and is placed in `TranscriptionView` and on each `History` item.

**Tech Stack:** Tauri 2, Rust (rusqlite), Svelte 5, `@tauri-apps/plugin-dialog`, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-09-export-transcriptions-design.md`

## Global Constraints

- SRT only for transcriptions with rows in `transcription_segments`; otherwise the option is disabled with tooltip `t("srtUnavailable")`.
- Markdown and plain text work for every transcription, including `status = "partial"`.
- SRT time format `HH:MM:SS,mmm --> HH:MM:SS,mmm`, cues numbered from 1, text trimmed, cues separated by a blank line, `\n` line endings.
- Default file name `{slug}-{YYYY-MM-DD}.{md|txt|srt}`; slug lowercased, accents removed, runs of other characters become one `-`, no leading/trailing `-`, fallback `martin`; date = first 10 chars of `created_at`.
- Never write an empty `.srt`.
- New i18n keys (pt and en): `export`, `exportMarkdown`, `exportText`, `exportSrt`, `srtUnavailable`, `exported`, `exportFailed`.
- Capability `dialog:allow-save`.
- Vitest tests must not depend on `navigator.language`: `export.js` does not import `i18n.js`; translated headings come in as a parameter.
- Commits in English, no Co-Authored-By line. `cargo fmt` and `cargo clippy` clean before each Rust commit.

## Review Focus

1. The user types a file name without the extension in the save dialog (the GTK dialog does not add it) → the file still ends in `.md` / `.txt` / `.srt`. Pinned by `ensureExtension` tests in Task 2.
2. A title made only of symbols or emoji (`"🎙️ !!!"`) → default name falls back to `martin-YYYY-MM-DD.ext`. Pinned in Task 2.
3. A transcription whose `summary` is an empty string → Markdown has no summary section. Pinned in Task 2.
4. Writing to a folder that does not exist or is not writable → the user sees `exportFailed` with the reason, nothing crashes. Pinned by `write_export_file` test in Task 1.
5. Clicking Export (or a format) on a History item → the item does not open. Covered by `stopPropagation` in Task 3, checked manually.

---

### Task 1: Backend — `has_segments`, `list_segments`, `write_export_file`

**Files:**
- Modify: `src-tauri/src/transcribe/segment.rs` (derive `Serialize`)
- Modify: `src-tauri/src/db/store.rs` (`Transcription.has_segments`, `list`, `get`, tests)
- Modify: `src-tauri/src/lib.rs` (two commands, register in `generate_handler!`, test for the write helper)
- Modify: `src-tauri/capabilities/default.json` (add `"dialog:allow-save"`)

**Interfaces:**
- Produces (IPC): `Transcription` JSON gains `has_segments: boolean`.
- Produces (IPC): `invoke("list_segments", { id })` → `Array<{ start_ms: number, end_ms: number, text: string }>`, in time order.
- Produces (IPC): `invoke("write_export_file", { path, contents })` → `void`, rejects with a string message.

- [ ] **Step 1: Write failing store tests** in `store.rs` tests module (reuse `create_temp_store`, `seg`):

```rust
#[test]
fn has_segments_is_false_without_segments() {
    let (store, _f) = create_temp_store();
    let id = store.save("t", "x", "pt", 1.0).unwrap();
    assert!(!store.get(id).unwrap().has_segments);
    assert!(!store.list().unwrap()[0].has_segments);
}

#[test]
fn has_segments_is_true_once_segments_are_saved() {
    let (store, _f) = create_temp_store();
    let id = store.insert_partial("t", "pt").unwrap();
    store.complete_with_segments(id, "a", 1.0, &[seg(0, 1000, "a")]).unwrap();
    assert!(store.get(id).unwrap().has_segments);
    assert!(store.list().unwrap()[0].has_segments);
}
```

- [ ] **Step 2: Run** `cd src-tauri && cargo test has_segments` — Expected: compile error, no field `has_segments`.

- [ ] **Step 3: Implement** `pub has_segments: bool` on `Transcription`; in `list` and `get` add `EXISTS (SELECT 1 FROM transcription_segments s WHERE s.transcription_id = transcriptions.id)` as the last selected column, read with `row.get(9)?`.

- [ ] **Step 4: Run** `cargo test has_segments` — Expected: 2 passed.

- [ ] **Step 5: Write failing test for the write helper** in a new `#[cfg(test)] mod tests` at the end of `lib.rs` (`tempfile` is already a dependency):

```rust
#[test]
fn write_export_writes_the_contents() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("out.md");
    write_export(&path, "# Hi\n").unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Hi\n");
}

#[test]
fn write_export_reports_a_missing_folder() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("missing").join("out.md");
    let err = write_export(&path, "x").unwrap_err();
    assert!(err.contains("out.md"), "{err}");
}
```

- [ ] **Step 6: Run** `cargo test write_export` — Expected: compile error, `write_export` not found.

- [ ] **Step 7: Implement** `fn write_export(path: &Path, contents: &str) -> Result<(), String>` with `std::fs::write`, error `format!("Could not write {}: {}", path.display(), e)`. Then the commands:
  - `#[tauri::command] fn write_export_file(path: String, contents: String) -> Result<(), String>` → `write_export(Path::new(&path), &contents)`.
  - `#[tauri::command] fn list_segments(state: State<'_, AppState>, id: i64) -> Result<Vec<Segment>, String>` → lock store, `store.list_segments(id)`.
  - Register both in `generate_handler!`. Derive `serde::Serialize` on `Segment`. Add `"dialog:allow-save"` to the capability.

- [ ] **Step 8: Run** `cargo fmt && cargo clippy --all-targets -- -D warnings && cargo test` — Expected: all pass, no warnings.

- [ ] **Step 9: Commit**

```bash
git add src-tauri
git commit -m "feat(export): expose segments and a file writer to the frontend (#2)"
```

### Task 2: `export.js` formatters with Vitest

**Files:**
- Modify: `package.json` (devDependency `vitest`, script `"test": "vitest run"`)
- Create: `src/lib/export.js`
- Create: `src/lib/export.test.js`

**Interfaces:**
- Consumes: `formatDate`, `formatDuration` from `src/lib/format.js`.
- Produces:
  - `formatSrtTime(ms: number): string`
  - `toSrt(segments: Array<{start_ms, end_ms, text}>): string`
  - `toMarkdown(transcription, labels: { summary: string, transcription: string }): string`
  - `toPlainText(transcription): string`
  - `defaultExportFilename(title: string, createdAt: string, format: "markdown"|"text"|"srt"): string`
  - `ensureExtension(path: string, format): string`
  - `EXTENSIONS = { markdown: "md", text: "txt", srt: "srt" }`

- [ ] **Step 1: Install Vitest** — `npm install -D vitest`, add `"test": "vitest run"`. Run `npm test` — Expected: "No test files found" (exit non-zero is fine).

- [ ] **Step 2: Write failing tests** in `src/lib/export.test.js`:

```js
import { describe, it, expect } from "vitest";
import { formatSrtTime, toSrt, toMarkdown, toPlainText, defaultExportFilename, ensureExtension } from "./export.js";
import { formatDate, formatDuration } from "./format.js";

const labels = { summary: "Resumo", transcription: "Transcrição" };
const base = { title: "Aula 1", text: "Olá mundo.", language: "pt", duration_secs: 75, created_at: "2026-12-09 14:03:00", summary: null };

describe("formatSrtTime", () => {
  it("formats zero", () => expect(formatSrtTime(0)).toBe("00:00:00,000"));
  it("formats under a second", () => expect(formatSrtTime(450)).toBe("00:00:00,450"));
  it("formats over an hour", () => expect(formatSrtTime(3723004)).toBe("01:02:03,004"));
});

describe("toSrt", () => {
  it("formats one cue with trimmed text", () =>
    expect(toSrt([{ start_ms: 0, end_ms: 1500, text: " Olá." }])).toBe("1\n00:00:00,000 --> 00:00:01,500\nOlá.\n"));
  it("numbers cues and separates them with a blank line", () =>
    expect(toSrt([{ start_ms: 0, end_ms: 1000, text: " A" }, { start_ms: 1000, end_ms: 2500, text: " B" }]))
      .toBe("1\n00:00:00,000 --> 00:00:01,000\nA\n\n2\n00:00:01,000 --> 00:00:02,500\nB\n"));
});

describe("toMarkdown", () => {
  const meta = `${formatDate(base.created_at)} · pt · ${formatDuration(75)}`;
  it("omits the summary section without a summary", () =>
    expect(toMarkdown(base, labels)).toBe(`# Aula 1\n\n${meta}\n\n## Transcrição\n\nOlá mundo.\n`));
  it("omits the summary section for an empty summary", () =>
    expect(toMarkdown({ ...base, summary: "" }, labels)).not.toContain("## Resumo"));
  it("includes the summary before the text", () =>
    expect(toMarkdown({ ...base, summary: "Curto." }, labels))
      .toBe(`# Aula 1\n\n${meta}\n\n## Resumo\n\nCurto.\n\n## Transcrição\n\nOlá mundo.\n`));
});

describe("toPlainText", () => {
  it("returns the text with a trailing newline", () => expect(toPlainText(base)).toBe("Olá mundo.\n"));
});

describe("defaultExportFilename", () => {
  it("slugs accents and symbols", () =>
    expect(defaultExportFilename("Reunião: Café & Ação!", "2026-12-09 14:03:00", "markdown")).toBe("reuniao-cafe-acao-2026-12-09.md"));
  it("falls back to martin for an empty title", () =>
    expect(defaultExportFilename("", "2026-12-09 14:03:00", "text")).toBe("martin-2026-12-09.txt"));
  it("falls back to martin for a symbols-only title", () =>
    expect(defaultExportFilename("🎙️ !!!", "2026-12-09 14:03:00", "srt")).toBe("martin-2026-12-09.srt"));
});

describe("ensureExtension", () => {
  it("adds a missing extension", () => expect(ensureExtension("/home/a/notes", "markdown")).toBe("/home/a/notes.md"));
  it("keeps a present extension", () => expect(ensureExtension("/home/a/notes.srt", "srt")).toBe("/home/a/notes.srt"));
  it("is case-insensitive", () => expect(ensureExtension("/home/a/NOTES.TXT", "text")).toBe("/home/a/NOTES.TXT"));
});
```

- [ ] **Step 3: Run** `npm test` — Expected: FAIL, cannot resolve `./export.js`.

- [ ] **Step 4: Implement** `src/lib/export.js` with the signatures above. Slug: `normalize("NFD")`, drop `\p{Diacritic}`, lowercase, replace `/[^a-z0-9]+/g` with `-`, trim `-`.

- [ ] **Step 5: Run** `npm test` — Expected: all pass. Also `npm run check` — Expected: 0 errors.

- [ ] **Step 6: Commit**

```bash
git add package.json package-lock.json src/lib/export.js src/lib/export.test.js
git commit -m "feat(export): Markdown, text and SRT formatters (#2)"
```

### Task 3: `ExportMenu.svelte` in the view and in history

**Files:**
- Create: `src/lib/ExportMenu.svelte`
- Modify: `src/lib/TranscriptionView.svelte` (header, next to the summarize button)
- Modify: `src/lib/History.svelte` (each `<li>`, between summarize and delete)
- Modify: `src/lib/i18n.js` (7 keys, pt and en)
- Modify: `README.md` (one Features line for export)

**Interfaces:**
- Consumes: everything Task 2 produces; IPC from Task 1; `save` from `@tauri-apps/plugin-dialog`.
- Produces: `<ExportMenu transcription={item} />`, reading `id`, `title`, `created_at`, `has_segments`, plus the fields `toMarkdown` / `toPlainText` use.

i18n copy:

| key | pt | en |
|---|---|---|
| export | Exportar | Export |
| exportMarkdown | Markdown | Markdown |
| exportText | Texto | Text |
| exportSrt | Legenda (SRT) | Subtitles (SRT) |
| srtUnavailable | Esta transcrição não tem trechos com tempo. SRT só existe para gravações e áudios importados a partir da v0.7.0. | This transcription has no timed segments. SRT is only available for recordings and imported audio from v0.7.0 on. |
| exported | Exportado! | Exported! |
| exportFailed | Falha ao exportar | Export failed |

- [ ] **Step 1: Add the i18n keys** above.

- [ ] **Step 2: Build `ExportMenu.svelte`.** Flow for a chosen `format`:
  1. `save({ defaultPath: defaultExportFilename(...), filters: [{ name, extensions: [EXTENSIONS[format]] }] })`; `null` → return.
  2. Contents: `toMarkdown(transcription, { summary: t("summary"), transcription: t("transcription") })`, `toPlainText(transcription)`, or for SRT `invoke("list_segments", { id })` then `toSrt` — an empty list throws so `exportFailed` shows and nothing is written.
  3. `invoke("write_export_file", { path: ensureExtension(path, format), contents })`.
  4. Inline feedback `t("exported")` or `` `${t("exportFailed")}: ${e}` `` for 2 s, like `btn-copy-section`.
  - SRT item `disabled={!transcription.has_segments}` with `title={t("srtUnavailable")}` when disabled.
  - Every click handler calls `e.stopPropagation()`. Closes on outside click and `Escape`.

- [ ] **Step 3: Place it** in `TranscriptionView` header and in each History `<li>`. Add the README line under Features.

- [ ] **Step 4: Run** `npm run check && npm test` — Expected: 0 errors, all tests pass.

- [ ] **Step 5: Manual check** with `cargo tauri dev`:
  - A recording from v0.7.0: export SRT, open the file, times match the audio.
  - An old transcription or a dictation: SRT disabled, tooltip shows.
  - Markdown with and without summary; plain text.
  - Type a name without extension: file gets it.
  - Cancel the dialog: nothing happens.
  - In History, Export does not open the item.
  - UI in English (`LANG=en_US.UTF-8`): headings in English.

- [ ] **Step 6: Commit**

```bash
git add src/lib README.md
git commit -m "feat(export): export menu in the transcription view and history (#2)"
```
