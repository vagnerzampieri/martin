# History Search Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Full-text search over title, text and summary in History, with highlighted snippets, and opening a result scrolled to the first highlighted match.

**Architecture:** An FTS5 external-content table over `transcriptions`, kept in step by triggers and filled once by `'rebuild'` on upgrade. `Store::search` turns the user's input into a safe FTS5 query (`fts_query`) and returns hits with STX/ETX-marked snippets. The frontend mirrors FTS5's matching in a pure `highlight.js` to mark words in the opened transcription.

**Tech Stack:** Rust (rusqlite 0.31 bundled, FTS5 already compiled in), Tauri 2 commands, Svelte 5 runes, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-10-history-search-design.md`

## Global Constraints

- No new dependency, Rust or npm.
- FTS table: `transcriptions_fts`, columns `title, text, summary`, `content='transcriptions'`, `content_rowid='id'`, `tokenize='unicode61 remove_diacritics 2'`.
- Snippet: `snippet(transcriptions_fts, -1, char(2), char(3), '…', 12)`; STX (`\u0002`) opens a match, ETX (`\u0003`) closes it.
- Order: `ORDER BY bm25(transcriptions_fts)` (ascending; lower is better).
- Command: `search_transcriptions(query: String) -> Result<Vec<SearchHit>, String>`; `SearchHit { transcription: Transcription, snippet: String }`, serialized as `{ transcription, snippet }`.
- i18n keys, pt / en: `searchPlaceholder` "Buscar nas transcrições" / "Search transcriptions"; `noSearchResults` "Nenhuma transcrição encontrada" / "No transcriptions found".
- Snippets and transcripts render as text and `<mark>` elements, never `{@html}`.
- Commits in English, Conventional Commits, no `Co-Authored-By` line.
- `npm run check` stays at 0 errors, 0 warnings; `cargo clippy` clean; `cargo fmt` before each Rust commit.

**Calls made in this plan (not in the spec):**
- The update trigger is `AFTER UPDATE OF title, text, summary`, so status and `audio_path` updates do not re-index the row.
- A third i18n key, `searchError` ("Falha na busca" / "Search failed"), prefixes a search error in History's error line; no existing key fits.
- Stale responses are dropped by a small tested helper, `keepLatest`, instead of inline counters in the component.
- `queryWords` decides "is there anything to search", so a symbols-only query shows the full list, as the spec's Errors section requires.

## Review Focus

1. A symbols-only query (`"*-()`) shows the full list, with no error and no SQLite call. Pinned by `fts_query_returns_none_without_words` (Task 1) and `queryWords` tests (Task 2).
2. Typing fast: an older, slower response never replaces the results of the newest query. Pinned by `keepLatest` tests (Task 2).
3. A result whose only match is in the title (or in a summary the view does not show) opens without errors and without scrolling. Pinned by the `findMatches` no-match test (Task 2) and the `?.` guard in Task 4.
4. A dictation that calls `update_text` many times stays one hit with the newest text. Pinned by `search_follows_update_text` (Task 1), which updates twice and asserts one hit.
5. A transcript or snippet containing HTML-like text (`<b>x</b>`) shows literally. Pinned by the `splitSnippet` HTML test (Task 2); the reviewer checks that no `{@html}` was added.

---

### Task 1: Search index and `Store::search`

**Files:**
- Modify: `src-tauri/src/db/store.rs` (index creation in `Store::new`, `fts_query`, `SearchHit`, `search`, row mapper, tests)
- Modify: `src-tauri/src/lib.rs` (command + `generate_handler!`)

**Interfaces:**
- Produces: `pub fn fts_query(input: &str) -> Option<String>`; `#[derive(Debug, Serialize, Clone)] pub struct SearchHit { pub transcription: Transcription, pub snippet: String }`; `Store::search(&self, input: &str) -> Result<Vec<SearchHit>, String>`; Tauri command `search_transcriptions(state, query: String)`, invoked from JS as `invoke("search_transcriptions", { query })`.

- [ ] **Step 1: Preparatory refactor.** Extract `fn transcription_from_row(row: &rusqlite::Row) -> rusqlite::Result<Transcription>` (columns 0–9 in the current order) and use it in `list` and `get`. This is the third use coming, and it fixes the misaligned `has_segments` line in `get`.

Run: `cd src-tauri && cargo test --lib db::store`
Expected: all existing store tests PASS.

- [ ] **Step 2: Write the failing `fts_query` tests** in `store.rs`'s test module:

```rust
#[test]
fn fts_query_quotes_words_and_prefixes_the_last() {
    assert_eq!(fts_query("reunião café").as_deref(), Some("\"reunião\" \"café\"*"));
}
#[test]
fn fts_query_drops_quotes_and_operators() {
    assert_eq!(fts_query("reunião \"café*").as_deref(), Some("\"reunião\" \"café\"*"));
    assert_eq!(fts_query("aula -prova (OR)").as_deref(), Some("\"aula\" \"prova\" \"OR\"*"));
}
#[test]
fn fts_query_single_word_is_a_prefix() {
    assert_eq!(fts_query("  transcr ").as_deref(), Some("\"transcr\"*"));
}
#[test]
fn fts_query_returns_none_without_words() {
    assert_eq!(fts_query("\"*-() "), None);
    assert_eq!(fts_query(""), None);
}
```

- [ ] **Step 3: Run them.** `cargo test --lib fts_query` — Expected: compile error, `fts_query` not found.

- [ ] **Step 4: Implement `fts_query`.** Words are maximal runs of `char::is_alphanumeric`. Run the tests: PASS.

- [ ] **Step 5: Write the failing search tests.** Use `create_temp_store()` and `save` / `insert_partial` / `update_text` / `save_summary` / `update_title` / `delete`. Each asserts on the ids of `store.search(..)`:

  - `search_finds_matches_in_title_text_and_summary`: three rows, the word only in the title of one, only in the text of another, only in the summary (via `save_summary`) of the third; `search("palavra")` returns all three ids.
  - `search_ignores_accents_and_case`: text `"Reunião de pauta"`; `search("REUNIAO")` returns it.
  - `search_matches_a_prefix_on_the_last_word_only`: text `"a transcrição da aula"`; `search("transcr")` finds it; `search("transcr aula")` finds it; `search("aul transcrição")` does not (`aul` is not last, so it must be a whole word).
  - `search_requires_all_words`: rows `"aula de cálculo"` and `"aula de física"`; `search("aula física")` returns only the second.
  - `search_ranks_more_occurrences_first`: rows (inserted in this order) `"aula fim fim fim"` and `"aula aula aula fim"`; `search("aula")` returns the second id first.
  - `search_follows_update_text`: `insert_partial`, `update_text(id, "primeira versão", 1.0)`, then `update_text(id, "segunda versão", 2.0)`; `search("primeira")` is empty, `search("segunda")` returns exactly one hit.
  - `search_follows_summary_and_title_changes`: after `save_summary(id, "resumo novo")` and `update_title(id, "título novo")`, both `search("resumo")` and `search("título")` return it, and `search` for the old title word does not.
  - `search_forgets_deleted_transcriptions`: after `delete(id)`, `search` for its word is empty.
  - `search_with_no_words_returns_empty`: `search("\"*-()")` is `Ok(vec![])`.
  - `search_snippet_marks_the_match`: text `"a transcrição da aula"`; the hit's snippet contains `"\u{2}aula\u{3}"`.
  - `search_works_for_rows_without_summary_or_text`: `insert_partial("Reunião", "pt")` (empty text, NULL summary); `search("reuniao")` returns it.
  - `upgrade_indexes_existing_rows_once`: build the previous schema with a raw `Connection` exactly as `upgrade_from_previous_schema_keeps_rows` does, seed `('old', 'texto antigo')`, drop it; `Store::new` → `search("antigo")` has 1 hit; drop the store, `Store::new` again → still exactly 1 hit.

- [ ] **Step 6: Run them.** `cargo test --lib search_` — Expected: compile error, no method `search` / no `SearchHit`.

- [ ] **Step 7: Implement the index.** At the end of `Store::new`, call a new `fn ensure_search_index(conn: &Connection) -> Result<(), String>`. Inside one transaction (`conn.unchecked_transaction()`): check `sqlite_master` for `transcriptions_fts`; create the virtual table (Global Constraints) and the three triggers with `CREATE TRIGGER IF NOT EXISTS`; if the table did not exist before, run `INSERT INTO transcriptions_fts(transcriptions_fts) VALUES('rebuild')`. Triggers:

```sql
CREATE TRIGGER IF NOT EXISTS transcriptions_fts_ai AFTER INSERT ON transcriptions BEGIN
  INSERT INTO transcriptions_fts(rowid, title, text, summary) VALUES (new.id, new.title, new.text, new.summary);
END;
CREATE TRIGGER IF NOT EXISTS transcriptions_fts_ad AFTER DELETE ON transcriptions BEGIN
  INSERT INTO transcriptions_fts(transcriptions_fts, rowid, title, text, summary) VALUES ('delete', old.id, old.title, old.text, old.summary);
END;
CREATE TRIGGER IF NOT EXISTS transcriptions_fts_au AFTER UPDATE OF title, text, summary ON transcriptions BEGIN
  INSERT INTO transcriptions_fts(transcriptions_fts, rowid, title, text, summary) VALUES ('delete', old.id, old.title, old.text, old.summary);
  INSERT INTO transcriptions_fts(rowid, title, text, summary) VALUES (new.id, new.title, new.text, new.summary);
END;
```

- [ ] **Step 8: Implement `SearchHit` and `Store::search`.** `None` from `fts_query` returns `Ok(vec![])` without touching SQLite. Otherwise select the ten columns `transcription_from_row` reads (from `transcriptions t`, joined `ON t.id = transcriptions_fts.rowid`) plus the snippet as column 10, `WHERE transcriptions_fts MATCH ?1`, ordered by bm25.

- [ ] **Step 9: Run the store tests.** `cargo test --lib db::store` — Expected: all PASS, including the ones from Steps 2 and 5.

- [ ] **Step 10: Add the command.** In `lib.rs`, `#[tauri::command] fn search_transcriptions(state: State<'_, AppState>, query: String) -> Result<Vec<SearchHit>, String>` locks the store and delegates to `search`, the same shape as `list_transcriptions`. Register it in `generate_handler!` after `list_transcriptions`.

- [ ] **Step 11: Verify and commit.**

Run: `cd src-tauri && cargo fmt && cargo clippy --all-targets 2>&1 | tail -3 && cargo test 2>&1 | grep "test result"`
Expected: no clippy warnings; every `test result` line is `ok`.

```bash
git add src-tauri/src/db/store.rs src-tauri/src/lib.rs
git commit -m "feat: full-text search index over transcriptions (#8)"
```

---

### Task 2: Highlighting and latest-response helpers

**Files:**
- Create: `src/lib/highlight.js`, `src/lib/highlight.test.js`
- Create: `src/lib/keepLatest.js`, `src/lib/keepLatest.test.js`

**Interfaces:**
- Produces (`highlight.js`):
  - `queryWords(query: string): string[]` — folded words of the query (fold = NFD, drop `\p{M}`, lowercase; then words by `/[\p{L}\p{N}]+/gu`).
  - `findMatches(text: string, query: string): Array<[number, number]>` — ranges in `text` order, offsets into the original `text`.
  - `splitHighlighted(text: string, ranges: Array<[number, number]>): Array<{ text: string, mark: boolean }>` — no empty parts.
  - `splitSnippet(snippet: string): Array<{ text: string, mark: boolean }>` — STX opens a mark, ETX closes it; markers are not in any part.
- Produces (`keepLatest.js`): `keepLatest(fn)` returns `call(...args): Promise<{ current: true, value } | { current: false }>` plus `call.cancel()`. A call is current only if no later call or `cancel()` happened before it settled. A rejection of a current call rethrows; a rejection of a stale call resolves to `{ current: false }`.

- [ ] **Step 1: Write the failing tests** in `highlight.test.js`:

```js
import { describe, it, expect } from "vitest";
import { queryWords, findMatches, splitHighlighted, splitSnippet } from "./highlight.js";

const marked = (text, query) => findMatches(text, query).map(([s, e]) => text.slice(s, e));

describe("queryWords", () => {
  it("folds accents and case", () => expect(queryWords("Reunião CAFÉ")).toEqual(["reuniao", "cafe"]));
  it("returns no words for symbols only", () => expect(queryWords(" \"*-() ")).toEqual([]));
});

describe("findMatches", () => {
  it("matches an unaccented query against accented text", () =>
    expect(marked("A Reunião de hoje", "reuniao")).toEqual(["Reunião"]));
  it("matches an accented query against unaccented text", () =>
    expect(marked("a reuniao de hoje", "reunião")).toEqual(["reuniao"]));
  it("matches the last word as a prefix", () =>
    expect(marked("transcrição e transcrever", "transcr")).toEqual(["transcrição", "transcrever"]));
  it("matches other words whole", () =>
    expect(marked("aula e aulas de prova", "aula prova")).toEqual(["aula", "prova"]));
  it("returns ranges in text order for every occurrence", () =>
    expect(findMatches("aula x aula", "aula")).toEqual([[0, 4], [7, 11]]));
  it("returns nothing when no word matches", () => expect(findMatches("nada aqui", "aula")).toEqual([]));
  it("returns nothing for a symbols-only query", () => expect(findMatches("aula", "\"*")).toEqual([]));
});

describe("splitHighlighted", () => {
  it("round-trips to the original text", () => {
    const text = "aula x aula fim";
    const parts = splitHighlighted(text, findMatches(text, "aula"));
    expect(parts.map((p) => p.text).join("")).toBe(text);
    expect(parts.filter((p) => p.mark).map((p) => p.text)).toEqual(["aula", "aula"]);
  });
  it("returns one unmarked part without ranges", () =>
    expect(splitHighlighted("texto", [])).toEqual([{ text: "texto", mark: false }]));
});

describe("splitSnippet", () => {
  it("marks the text between STX and ETX", () =>
    expect(splitSnippet("…a \u0002aula\u0003 de…")).toEqual([
      { text: "…a ", mark: false }, { text: "aula", mark: true }, { text: " de…", mark: false },
    ]));
  it("keeps HTML-like text as plain text", () =>
    expect(splitSnippet("<b>\u0002x\u0003</b>").map((p) => p.text).join("")).toBe("<b>x</b>"));
});
```

and in `keepLatest.test.js`:

```js
import { it, expect } from "vitest";
import { keepLatest } from "./keepLatest.js";

const deferred = () => { let resolve, reject; const promise = new Promise((a, b) => { resolve = a; reject = b; }); return { promise, resolve, reject }; };

it("delivers only the newest call when an older one settles later", async () => {
  const slow = deferred(), fast = deferred();
  const call = keepLatest((d) => d.promise);
  const first = call(slow), second = call(fast);
  fast.resolve("new"); slow.resolve("old");
  expect(await second).toEqual({ current: true, value: "new" });
  expect(await first).toEqual({ current: false });
});
it("cancel makes a pending call stale", async () => {
  const d = deferred(); const call = keepLatest(() => d.promise);
  const pending = call(); call.cancel(); d.resolve("x");
  expect(await pending).toEqual({ current: false });
});
it("rethrows the error of a current call", async () => {
  const call = keepLatest(() => Promise.reject(new Error("boom")));
  await expect(call()).rejects.toThrow("boom");
});
it("swallows the error of a stale call", async () => {
  const d = deferred(); const call = keepLatest((x) => x ?? d.promise);
  const stale = call(); call(Promise.resolve(1)); d.reject(new Error("late"));
  expect(await stale).toEqual({ current: false });
});
```

- [ ] **Step 2: Run them.** `npm test` — Expected: FAIL, both modules missing.

- [ ] **Step 3: Implement both modules.** `findMatches` walks `text` with `/[\p{L}\p{N}\p{M}]+/gu` (`matchAll`, keeping `index`), folds each word, and keeps it when it equals one of `queryWords(query)` except the last, or starts with the last. Empty `queryWords` returns `[]`.

- [ ] **Step 4: Run them.** `npm test` — Expected: all PASS (export and format tests included).

- [ ] **Step 5: Commit.**

```bash
git add src/lib/highlight.js src/lib/highlight.test.js src/lib/keepLatest.js src/lib/keepLatest.test.js
git commit -m "feat: highlight helpers mirroring the search tokenizer (#8)"
```

---

### Task 3: Search box in History

**Files:**
- Modify: `src/lib/History.svelte`
- Modify: `src/lib/i18n.js` (pt and en)

**Interfaces:**
- Consumes: `invoke("search_transcriptions", { query })` → `Array<{ transcription, snippet }>` (Task 1); `queryWords`, `splitSnippet` (Task 2); `keepLatest` (Task 2).
- Produces: `History` props `{ onSelect, initialQuery = "" }`. A result click calls `onSelect(hit.transcription, query)`; a plain-list click keeps calling `onSelect(item)`.

- [ ] **Step 1: Add the i18n keys** `searchPlaceholder`, `noSearchResults`, `searchError` with the texts in Global Constraints, in both `pt` and `en`.

- [ ] **Step 2: Add the search box.** An `<input type="search">` under the heading, bound to `query` (initial value `initialQuery`), placeholder `t("searchPlaceholder")`. An `$effect` on `query`: when `queryWords(query)` is empty, call `cancel()` on the `keepLatest`-wrapped invoke and clear `hits`; otherwise start a 200 ms timer (cleared by the effect's cleanup) that runs the search and assigns `hits` only when the result is `current`. A current error sets `error = \`${t("searchError")}: ${e}\`` and leaves the list as it was. `Escape` in the input sets `query = ""`. If `initialQuery` has words, the first search runs on mount the same way.

- [ ] **Step 3: Render results.** While `queryWords(query)` is not empty, replace the list (not the error line) with the hits: one button per hit with the title, `formatDate(created_at)`, and the snippet rendered from `splitSnippet` as text and `<mark>` parts; no summarize, export or delete on these rows. Zero hits after a search shows `t("noSearchResults")`. Empty query: the existing list, unchanged.

- [ ] **Step 4: Verify.** `npm run check 2>&1 | tail -1` — Expected: `0 ERRORS 0 WARNINGS`. `npm test` — Expected: all PASS.

- [ ] **Step 5: Commit.**

```bash
git add src/lib/History.svelte src/lib/i18n.js
git commit -m "feat: search box with highlighted snippets in History (#8)"
```

---

### Task 4: Open a result highlighted, and come back to it

**Files:**
- Modify: `src/routes/+page.svelte`
- Modify: `src/lib/TranscriptionView.svelte`
- Modify: `README.md` (Features)

**Interfaces:**
- Consumes: `History` props and `onSelect(transcription, query)` (Task 3); `findMatches`, `splitHighlighted` (Task 2).
- Produces: `TranscriptionView` prop `highlight = ""`.

- [ ] **Step 1: Wire `+page.svelte`.** New `let searchQuery = $state("")`. `showTranscription(transcription, query = "")` sets `searchQuery = query`. Pass `initialQuery={searchQuery}` to `History` and `highlight={searchQuery}` to `TranscriptionView`. `TranscriptionView`'s `onBack` returns to History *without* clearing `searchQuery`; the nav History button, Recorder and Dictation clear it. `finalize:complete` and `Dictation`'s `onTranscribed` call `showTranscription(detail)` with no query, so they open unhighlighted.

- [ ] **Step 2: Highlight in `TranscriptionView.svelte`.** Derive `textParts = splitHighlighted(transcription.text, findMatches(transcription.text, highlight))` and the same for `summaryText`. Render both `<pre>` blocks from the parts as text and `<mark>`. Inside `<pre>`, the `{#each}` / `{#if}` blocks must sit on one line with no whitespace between tags, because `<pre>` renders template whitespace. With an empty `highlight`, `findMatches` returns `[]` and the output equals today's text.

- [ ] **Step 3: Scroll to the first match.** Bind the view's root element and, in `onMount`, call `root.querySelector("mark")?.scrollIntoView({ block: "center" })`. No mark (match only in the title, or no highlight) does nothing.

- [ ] **Step 4: README.** Add to Features, after the Export line: `- **Search** — find transcriptions by words in the title, text or summary, ignoring accents; open a result with the words highlighted`.

- [ ] **Step 5: Verify.** `npm run check 2>&1 | tail -1` — Expected: `0 ERRORS 0 WARNINGS`. `npm test` and `cd src-tauri && cargo test 2>&1 | grep "test result"` — Expected: all PASS / `ok`.

- [ ] **Step 6: Commit.**

```bash
git add src/routes/+page.svelte src/lib/TranscriptionView.svelte README.md
git commit -m "feat: open search results highlighted and return to them (#8)"
```

## Manual checks for the release checklist

No component test harness exists, so these go to the next release's manual checklist: typing in the search box (debounce, results replace the list, Escape restores it), accents and prefix in real data, a result opening scrolled to the first `<mark>` inside the scrollable transcript, Back returning to the same results, the nav History button starting empty, a symbols-only query showing the full list, and the English strings.
