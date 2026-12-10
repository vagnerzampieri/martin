# Full-text search across the history (#8)

## Intent

The history is mostly classes and meetings. Finding "the class where X was discussed" means opening transcriptions one by one. Search should list every transcription that mentions the words, show the passage in context, and open the transcription scrolled to the passage with the words highlighted, so a one-hour class does not have to be reread.

## Goals

- A search box at the top of History. Results replace the list while there is a query.
- Every transcription whose title, text or summary contains all the typed words, best match first, each with a short highlighted snippet.
- Matching ignores case and accents (`reuniao` finds `Reunião`). The last word typed matches as a word prefix (`transcr` finds `transcrição`). The other words match whole words.
- Clicking a result opens the transcription with every occurrence of the words highlighted and the first one scrolled into view.
- The index stays correct through every write: new transcriptions, `update_text` during transcription and dictation, summaries, title changes and deletes.
- Going back from a transcription opened from a search returns to the same results.

## Non-goals

- Jumping to a time in the audio or to a segment (old transcriptions and dictations have no segments).
- Search syntax (quotes, OR, NOT, `-word`). Whatever the user types is treated as plain words.
- Searching pending recordings, which have no text yet.
- Actions (summarize, export, delete) on result rows. Results only open the transcription.

## Anti-goals

- Typing quotes, `*`, `-` or parentheses must never show an SQLite syntax error.
- Text in snippets must never be rendered as HTML.

## Approaches

1. **FTS5 index over the whole transcription (chosen).** One FTS5 table covers title, text and summary, and triggers keep it in step with `transcriptions` on every insert, update and delete. Search and highlighting happen in different places, so the frontend has to mirror FTS5's matching rules when it highlights.
2. **FTS5 over `transcription_segments`.** Each result would point at a segment and its time, but dictations and every transcription from before v0.7.0 have no segments and would be unsearchable. Dropped.
3. **`LIKE` over an accent-free copy of the text.** Just as fast at this size (about 22 transcriptions, 160k characters), but snippets, ranking and keeping the copy in sync would all be hand-written. Dropped.

The bundled SQLite already has FTS5: `libsqlite3-sys` 0.28 builds with `-DSQLITE_ENABLE_FTS5`. No new dependency.

## Design

### Index (`db/store.rs`, in `Store::new`)

```sql
CREATE VIRTUAL TABLE transcriptions_fts USING fts5(
    title, text, summary,
    content='transcriptions', content_rowid='id',
    tokenize='unicode61 remove_diacritics 2'
);
```

- Three triggers on `transcriptions`. `AFTER INSERT` inserts the new row. `AFTER DELETE` sends FTS5's `'delete'` command with the old values. `AFTER UPDATE` sends `'delete'` with the old values, then inserts the new ones. All use `CREATE TRIGGER IF NOT EXISTS`.
- On a database where `transcriptions_fts` did not exist yet, create it and run `INSERT INTO transcriptions_fts(transcriptions_fts) VALUES('rebuild')` once, so existing transcriptions become searchable. Running `Store::new` again must not rebuild or duplicate anything.

### Query (Rust)

- `fn fts_query(input: &str) -> Option<String>`, a pure function. It splits the input into words: runs of Unicode letters and digits, the same boundaries `unicode61` uses. Each word is wrapped in double quotes, the last one gets `*` after the closing quote, and the words are joined with spaces, which FTS5 reads as AND. It returns `None` when there are no words. Example: `reunião "café` becomes `"reunião" "café"*`.
- `Store::search(&self, input: &str) -> Result<Vec<SearchHit>, String>`, with `SearchHit { transcription: Transcription, snippet: String }`. With `None` from `fts_query` it returns an empty list. Otherwise it joins `transcriptions_fts` to `transcriptions`, orders by `bm25(transcriptions_fts)`, and builds the snippet with `snippet(transcriptions_fts, -1, '\u{2}', '\u{3}', '…', 12)`. STX and ETX mark the start and end of each match: they cannot appear in transcribed text and never need HTML escaping.
- Command `search_transcriptions(query: String) -> Result<Vec<SearchHit>, String>`.

### Highlighting (`src/lib/highlight.js`, pure, tested with Vitest)

- `findMatches(text: string, query: string): Array<[start, end]>`. It splits the query into words with `/[\p{L}\p{N}]+/gu`. It walks the words of `text` with `/[\p{L}\p{N}\p{M}]+/gu`, keeping each word's original offsets, and compares accent-free lowercased forms (NFD, then drop `\p{M}`). A text word matches when it equals any query word except the last, or starts with the last one. It returns the ranges in text order.
- `splitHighlighted(text, ranges): Array<{ text, mark: boolean }>` for rendering.
- `splitSnippet(snippet): Array<{ text, mark: boolean }>`, which splits on the STX/ETX markers.
- Svelte renders these parts as text and `<mark>` elements, never with `{@html}`.

### UI

- `History.svelte` has a search input at the top, with placeholder `t("searchPlaceholder")`. It calls `search_transcriptions` about 200 ms after the user stops typing. A response that arrives after a newer one is discarded. While the trimmed query is not empty, the list shows the results: title, date, and the snippet with `<mark>`. With no hits it shows `t("noSearchResults")`. Clearing the input, or pressing `Escape` in it, brings back the full list.
- Clicking a result calls `onSelect(hit.transcription, query)`.
- `+page.svelte` keeps the current search query in its own state, passes it to `History` as the input's starting value, and passes it to `TranscriptionView` as `highlight` when the transcription was opened from a search. Opening from anywhere else (the plain list, the end of a recording, dictation) passes no highlight.
- `TranscriptionView.svelte` with a non-empty `highlight` renders the transcript and the summary through `findMatches` and `splitHighlighted`. On mount it scrolls the first `<mark>` into view (`block: "center"`). Without `highlight` the view is unchanged.
- New pt/en keys: `searchPlaceholder` ("Buscar nas transcrições" / "Search transcriptions") and `noSearchResults` ("Nenhuma transcrição encontrada" / "No transcriptions found").

## Errors

- An empty or symbols-only query returns no hits and shows the full list, without calling SQLite with an empty `MATCH`.
- A search error from Rust shows in History's existing error line. The previous list stays.

## Tests

- **Rust:**
  - `fts_query`: plain words, accents, quotes and `*` in the input, symbols only (`None`), and a single word with a prefix.
  - Search finds matches in the title, the text and the summary. It ignores accents and case, and matches prefixes on the last word.
  - It requires all the words.
  - It ranks a transcription with more occurrences above one with fewer.
  - After `update_text`, the old text no longer matches and the new one does. After `save_summary` and `update_title`, the new values match.
  - After `delete`, the transcription no longer matches.
  - Migration: on a database created before this change, existing rows become searchable, and a second `Store::new` keeps one hit per match.
  - Snippets contain the STX/ETX markers around the match.
- **Vitest:**
  - `findMatches` with an accented query against unaccented text and the reverse, a prefix on the last word only, a whole-word match for the others (`aula` must not mark `aulas` unless it is the last word), and a text with no match.
  - `splitHighlighted` and `splitSnippet` round-trip back to the original text.

## Calls made without asking

- Partial transcriptions (a dictation in progress or one interrupted) are rows in `transcriptions`, so they are searchable too.
- The saved query only survives the round trip from a search result to the transcription and back. Opening History from the navigation button starts with an empty search.
- `findMatches` approximates `unicode61` word boundaries. A mismatch on unusual characters only changes which characters get highlighted, never which transcriptions are found.

## Left to the builder

Markup and styles of the search box and the result rows, the exact debounce, and how the query flows between `History` and `+page`, as long as going back keeps the results.
