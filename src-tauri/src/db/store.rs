use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;

use crate::audio::activity::SpeakerActivity;
use crate::transcribe::segment::{Segment, Speaker};

mod attempts;
mod chat;
mod live_preview;
mod prompt_templates;
mod titles;
pub use chat::{ChatMessage, ChatRole};
pub use prompt_templates::PromptTemplate;

#[derive(Debug, Serialize, Clone)]
pub struct Transcription {
    pub id: i64,
    pub title: String,
    pub text: String,
    pub language: String,
    pub duration_secs: f64,
    pub created_at: String,
    pub summary: Option<String>,
    pub status: String,
    pub audio_path: Option<String>,
    pub has_segments: bool,
}

#[derive(Debug, Serialize, Clone)]
pub struct SearchHit {
    pub transcription: Transcription,
    pub snippet: String,
}

#[derive(Debug, Serialize, Clone)]
pub struct PendingRecording {
    pub id: i64,
    pub file_path: String,
    pub duration_secs: f64,
    pub created_at: String,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn new(db_path: &Path) -> Result<Self, String> {
        let conn =
            Connection::open(db_path).map_err(|e| format!("Failed to open database: {}", e))?;

        conn.pragma_update(None, "journal_mode", "WAL")
            .map_err(|e| format!("Failed to set WAL mode: {}", e))?;
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(|e| format!("Failed to set synchronous mode: {}", e))?;
        // SQLite ignores ON DELETE CASCADE unless this is on, per connection.
        conn.pragma_update(None, "foreign_keys", "ON")
            .map_err(|e| format!("Failed to enable foreign keys: {}", e))?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS transcriptions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT NOT NULL,
                text TEXT NOT NULL,
                language TEXT NOT NULL DEFAULT 'pt',
                duration_secs REAL NOT NULL DEFAULT 0.0,
                created_at TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
                summary TEXT
            );",
        )
        .map_err(|e| format!("Failed to create table: {}", e))?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS pending_recordings (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                file_path TEXT NOT NULL,
                duration_secs REAL NOT NULL DEFAULT 0.0,
                created_at TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
            );",
        )
        .map_err(|e| format!("Failed to create pending_recordings table: {}", e))?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS glossary_terms (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                term TEXT NOT NULL UNIQUE
            );",
        )
        .map_err(|e| format!("Failed to create glossary_terms table: {}", e))?;

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )
        .map_err(|e| format!("Failed to create settings table: {}", e))?;

        // Migration: add `status` column if missing. Idempotent — older databases
        // (created before this column existed) gain it on next launch with
        // existing rows backfilled to 'complete' via the column DEFAULT.
        let migration_result = conn.execute(
            "ALTER TABLE transcriptions ADD COLUMN status TEXT NOT NULL DEFAULT 'complete'",
            [],
        );
        match migration_result {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(_, Some(msg)))
                if msg.contains("duplicate column name") => {}
            Err(e) => return Err(format!("Failed to add status column: {}", e)),
        }

        let audio_path_migration =
            conn.execute("ALTER TABLE transcriptions ADD COLUMN audio_path TEXT", []);
        match audio_path_migration {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(_, Some(msg)))
                if msg.contains("duplicate column name") => {}
            Err(e) => return Err(format!("Failed to add audio_path column: {}", e)),
        }

        let activity_migration = conn.execute(
            "ALTER TABLE pending_recordings ADD COLUMN speaker_activity BLOB",
            [],
        );
        match activity_migration {
            Ok(_) => {}
            Err(rusqlite::Error::SqliteFailure(_, Some(msg)))
                if msg.contains("duplicate column name") => {}
            Err(e) => return Err(format!("Failed to add speaker_activity column: {}", e)),
        }

        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS transcription_segments (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                transcription_id INTEGER NOT NULL REFERENCES transcriptions(id) ON DELETE CASCADE,
                start_ms INTEGER NOT NULL,
                end_ms INTEGER NOT NULL,
                text TEXT NOT NULL,
                speaker TEXT
            );
            CREATE INDEX IF NOT EXISTS idx_transcription_segments_transcription_id
                ON transcription_segments(transcription_id);",
        )
        .map_err(|e| format!("Failed to create transcription_segments table: {}", e))?;

        attempts::ensure_columns(&conn)?;
        ensure_search_index(&conn)?;
        prompt_templates::ensure_table(&conn)?;
        chat::ensure_table(&conn)?;

        let store = Self { conn };
        store.seed_prompt_templates()?;
        Ok(store)
    }

    /// Writes the final text, its segments and the `complete` status
    /// atomically. Segments already stored for `id` are replaced.
    pub fn complete_with_segments(
        &self,
        id: i64,
        text: &str,
        duration_secs: f64,
        segments: &[Segment],
    ) -> Result<(), String> {
        self.write_result(id, text, duration_secs, segments, "complete")
    }

    /// Like `complete_with_segments`, for a transcription that stopped early.
    pub fn keep_partial_with_segments(
        &self,
        id: i64,
        text: &str,
        duration_secs: f64,
        segments: &[Segment],
    ) -> Result<(), String> {
        self.write_result(id, text, duration_secs, segments, "partial")
    }

    fn write_result(
        &self,
        id: i64,
        text: &str,
        duration_secs: f64,
        segments: &[Segment],
        status: &str,
    ) -> Result<(), String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Failed to start transaction: {}", e))?;
        let affected = tx
            .execute(
                "UPDATE transcriptions SET text = ?1, duration_secs = ?2, status = ?4 WHERE id = ?3",
                params![text, duration_secs, id, status],
            )
            .map_err(|e| format!("Failed to complete transcription: {}", e))?;
        if affected == 0 {
            return Err(format!("Transcription with id {} not found", id));
        }
        replace_segments(&tx, id, segments)?;
        tx.commit()
            .map_err(|e| format!("Failed to commit transcription: {}", e))
    }

    /// What a prompt about the transcription reads: the You/Others dialogue
    /// when its segments are labelled, the plain text otherwise.
    pub fn prompt_text(&self, id: i64) -> Result<String, String> {
        let segments = self.list_segments(id)?;
        match crate::transcribe::speakers::dialogue(&segments) {
            Some(dialogue) => Ok(dialogue),
            None => Ok(self.get(id)?.text),
        }
    }

    pub fn list_segments(&self, transcription_id: i64) -> Result<Vec<Segment>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT start_ms, end_ms, text, speaker FROM transcription_segments
                 WHERE transcription_id = ?1 ORDER BY start_ms, id",
            )
            .map_err(|e| format!("Failed to prepare segment query: {}", e))?;
        let rows = stmt
            .query_map(params![transcription_id], |r| {
                let speaker: Option<String> = r.get(3)?;
                Ok(Segment {
                    start_ms: r.get(0)?,
                    end_ms: r.get(1)?,
                    text: r.get(2)?,
                    speaker: speaker.as_deref().and_then(Speaker::parse),
                })
            })
            .map_err(|e| format!("Failed to list segments: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read segment: {}", e));
        rows
    }

    #[allow(dead_code)]
    pub fn save(
        &self,
        title: &str,
        text: &str,
        language: &str,
        duration_secs: f64,
    ) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO transcriptions (title, text, language, duration_secs) VALUES (?1, ?2, ?3, ?4)",
                params![title, text, language, duration_secs],
            )
            .map_err(|e| format!("Failed to save transcription: {}", e))?;

        Ok(self.conn.last_insert_rowid())
    }

    pub fn insert_partial(&self, title: &str, language: &str) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO transcriptions (title, text, language, duration_secs, status) VALUES (?1, '', ?2, 0.0, 'partial')",
                params![title, language],
            )
            .map_err(|e| format!("Failed to insert partial transcription: {}", e))?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_text(&self, id: i64, text: &str, duration_secs: f64) -> Result<(), String> {
        let affected = self
            .conn
            .execute(
                "UPDATE transcriptions SET text = ?1, duration_secs = ?2 WHERE id = ?3",
                params![text, duration_secs, id],
            )
            .map_err(|e| format!("Failed to update text: {}", e))?;
        if affected == 0 {
            return Err(format!("Transcription with id {} not found", id));
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn mark_complete(&self, id: i64) -> Result<(), String> {
        let affected = self
            .conn
            .execute(
                "UPDATE transcriptions SET status = 'complete' WHERE id = ?1",
                params![id],
            )
            .map_err(|e| format!("Failed to mark complete: {}", e))?;
        if affected == 0 {
            return Err(format!("Transcription with id {} not found", id));
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn set_audio_path(&self, id: i64, audio_path: &str) -> Result<(), String> {
        let affected = self
            .conn
            .execute(
                "UPDATE transcriptions SET audio_path = ?1 WHERE id = ?2",
                params![audio_path, id],
            )
            .map_err(|e| format!("Failed to set audio_path: {}", e))?;
        if affected == 0 {
            return Err(format!("Transcription with id {} not found", id));
        }
        Ok(())
    }

    /// Sets a title the app made up. One the user typed stays.
    pub fn update_title(&self, id: i64, title: &str) -> Result<(), String> {
        let affected = self
            .conn
            .execute(
                "UPDATE transcriptions
                 SET title = CASE title_edited WHEN 1 THEN title ELSE ?1 END WHERE id = ?2",
                params![title, id],
            )
            .map_err(|e| format!("Failed to update title: {}", e))?;
        if affected == 0 {
            return Err(format!("Transcription with id {} not found", id));
        }
        Ok(())
    }

    /// Partial rows that have no text and no duration, with their audio: the
    /// app was killed, or the transcription failed, before any text was saved.
    /// Not an attempt the user titled, as a retry takes that title over.
    pub fn empty_partials(&self) -> Result<Vec<(i64, Option<String>)>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, audio_path FROM transcriptions WHERE status = 'partial' AND text = '' AND duration_secs = 0.0
                 AND NOT (title_edited = 1 AND pending_recording_id IS NOT NULL)")
            .map_err(|e| format!("Failed to prepare query: {}", e))?;
        let rows = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| format!("Failed to query: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read row: {}", e))
    }

    pub fn clear_audio_path(&self, id: i64) -> Result<(), String> {
        self.conn
            .execute(
                "UPDATE transcriptions SET audio_path = NULL WHERE id = ?1",
                params![id],
            )
            .map_err(|e| format!("Failed to clear audio_path: {}", e))?;
        Ok(())
    }

    /// The audio files transcriptions still point to.
    pub fn audio_paths(&self) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT audio_path FROM transcriptions WHERE audio_path IS NOT NULL")
            .map_err(|e| format!("Failed to prepare query: {}", e))?;
        let rows = stmt
            .query_map([], |row| row.get(0))
            .map_err(|e| format!("Failed to query: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read row: {}", e))
    }

    pub fn list(&self) -> Result<Vec<Transcription>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, title, text, language, duration_secs, created_at, summary, status, audio_path, EXISTS (SELECT 1 FROM transcription_segments s WHERE s.transcription_id = transcriptions.id) FROM transcriptions ORDER BY created_at DESC")
            .map_err(|e| format!("Failed to prepare query: {}", e))?;

        let rows = stmt
            .query_map([], transcription_from_row)
            .map_err(|e| format!("Failed to query: {}", e))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read row: {}", e))
    }

    pub fn get(&self, id: i64) -> Result<Transcription, String> {
        self.conn
            .query_row(
                "SELECT id, title, text, language, duration_secs, created_at, summary, status, audio_path, EXISTS (SELECT 1 FROM transcription_segments s WHERE s.transcription_id = transcriptions.id) FROM transcriptions WHERE id = ?1",
                params![id],
                transcription_from_row,
            )
            .map_err(|e| format!("Transcription not found: {}", e))
    }

    /// Transcriptions containing every word of `input`, best match first.
    /// Snippets wrap each match in STX (`\u{2}`) and ETX (`\u{3}`).
    pub fn search(&self, input: &str) -> Result<Vec<SearchHit>, String> {
        let Some(query) = fts_query(input) else {
            return Ok(Vec::new());
        };
        let mut stmt = self
            .conn
            .prepare(
                "SELECT t.id, t.title, t.text, t.language, t.duration_secs, t.created_at, t.summary, t.status, t.audio_path,
                    EXISTS (SELECT 1 FROM transcription_segments s WHERE s.transcription_id = t.id),
                    snippet(transcriptions_fts, -1, char(2), char(3), '…', 12)
                 FROM transcriptions_fts JOIN transcriptions t ON t.id = transcriptions_fts.rowid
                 WHERE transcriptions_fts MATCH ?1
                 ORDER BY bm25(transcriptions_fts)",
            )
            .map_err(|e| format!("Failed to prepare search: {}", e))?;
        let rows = stmt
            .query_map(params![query], |row| {
                Ok(SearchHit {
                    transcription: transcription_from_row(row)?,
                    snippet: row.get(10)?,
                })
            })
            .map_err(|e| format!("Failed to search: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read search hit: {}", e))
    }

    pub fn save_summary(&self, id: i64, summary: &str) -> Result<(), String> {
        let affected = self
            .conn
            .execute(
                "UPDATE transcriptions SET summary = ?1 WHERE id = ?2",
                params![summary, id],
            )
            .map_err(|e| format!("Failed to save summary: {}", e))?;

        if affected == 0 {
            return Err(format!("Transcription with id {} not found", id));
        }
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<(), String> {
        let affected = self
            .conn
            .execute("DELETE FROM transcriptions WHERE id = ?1", params![id])
            .map_err(|e| format!("Failed to delete: {}", e))?;

        if affected == 0 {
            return Err(format!("Transcription with id {} not found", id));
        }
        Ok(())
    }

    /// `activity` is how loud each track was, kept until the recording is
    /// transcribed so its segments can be labelled You or Others.
    pub fn save_pending(
        &self,
        file_path: &str,
        duration_secs: f64,
        activity: Option<&SpeakerActivity>,
    ) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO pending_recordings (file_path, duration_secs, speaker_activity) VALUES (?1, ?2, ?3)",
                params![file_path, duration_secs, activity.map(SpeakerActivity::to_blob)],
            )
            .map_err(|e| format!("Failed to save pending recording: {}", e))?;

        Ok(self.conn.last_insert_rowid())
    }

    /// A stored activity that no longer decodes only costs the labels, so it
    /// reads as none instead of failing the transcription.
    pub fn pending_speaker_activity(&self, id: i64) -> Result<Option<SpeakerActivity>, String> {
        let blob: Option<Vec<u8>> = self
            .conn
            .query_row(
                "SELECT speaker_activity FROM pending_recordings WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed to read speaker activity: {}", e))?;
        let Some(blob) = blob else {
            return Ok(None);
        };
        match SpeakerActivity::from_blob(&blob) {
            Ok(activity) => Ok(Some(activity)),
            Err(e) => {
                log::warn!("pending_speaker_activity id={}: {}", id, e);
                Ok(None)
            }
        }
    }

    pub fn get_pending(&self, id: i64) -> Result<PendingRecording, String> {
        self.conn
            .query_row(
                "SELECT id, file_path, duration_secs, created_at FROM pending_recordings WHERE id = ?1",
                params![id],
                |row| {
                    Ok(PendingRecording {
                        id: row.get(0)?,
                        file_path: row.get(1)?,
                        duration_secs: row.get(2)?,
                        created_at: row.get(3)?,
                    })
                },
            )
            .map_err(|e| format!("Pending recording not found: {}", e))
    }

    pub fn list_pending(&self) -> Result<Vec<PendingRecording>, String> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT id, file_path, duration_secs, created_at FROM pending_recordings ORDER BY created_at DESC",
            )
            .map_err(|e| format!("Failed to prepare query: {}", e))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(PendingRecording {
                    id: row.get(0)?,
                    file_path: row.get(1)?,
                    duration_secs: row.get(2)?,
                    created_at: row.get(3)?,
                })
            })
            .map_err(|e| format!("Failed to query: {}", e))?;

        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read row: {}", e))
    }

    pub fn delete_pending(&self, id: i64) -> Result<(), String> {
        let affected = self
            .conn
            .execute("DELETE FROM pending_recordings WHERE id = ?1", params![id])
            .map_err(|e| format!("Failed to delete pending recording: {}", e))?;

        if affected == 0 {
            return Err(format!("Pending recording with id {} not found", id));
        }
        Ok(())
    }

    pub fn list_glossary_terms(&self) -> Result<Vec<String>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT term FROM glossary_terms ORDER BY id ASC")
            .map_err(|e| format!("Failed to prepare glossary query: {}", e))?;

        let terms = stmt
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(|e| format!("Failed to query glossary terms: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read glossary terms: {}", e))?;

        Ok(terms)
    }

    pub fn add_glossary_term(&self, term: &str) -> Result<(), String> {
        let term = term.trim();
        if term.is_empty() {
            return Err("Term cannot be empty".to_string());
        }

        self.conn
            .execute(
                "INSERT INTO glossary_terms (term) VALUES (?1)",
                params![term],
            )
            .map_err(|e| {
                if e.to_string().contains("UNIQUE constraint failed") {
                    format!("Term '{}' already exists", term)
                } else {
                    format!("Failed to add glossary term: {}", e)
                }
            })?;

        Ok(())
    }

    pub fn remove_glossary_term(&self, term: &str) -> Result<(), String> {
        let affected = self
            .conn
            .execute("DELETE FROM glossary_terms WHERE term = ?1", params![term])
            .map_err(|e| format!("Failed to remove glossary term: {}", e))?;
        if affected == 0 {
            return Err(format!("Term '{}' not found", term));
        }
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, String> {
        self.conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(|e| format!("Failed to read setting '{}': {}", key, e))
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(|e| format!("Failed to write setting '{}': {}", key, e))?;
        Ok(())
    }
}

/// Creates the full-text index over title, text and summary, and the triggers
/// that keep it in step with `transcriptions`. On a database that predates
/// the index, existing rows are indexed once by `rebuild`.
fn ensure_search_index(conn: &Connection) -> Result<(), String> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("Failed to start transaction: {}", e))?;
    let existed: bool = tx
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'transcriptions_fts')",
            [],
            |row| row.get(0),
        )
        .map_err(|e| format!("Failed to check search index: {}", e))?;
    tx.execute_batch(
        "CREATE VIRTUAL TABLE IF NOT EXISTS transcriptions_fts USING fts5(
            title, text, summary,
            content='transcriptions', content_rowid='id',
            tokenize='unicode61 remove_diacritics 2'
        );
        CREATE TRIGGER IF NOT EXISTS transcriptions_fts_ai AFTER INSERT ON transcriptions BEGIN
            INSERT INTO transcriptions_fts(rowid, title, text, summary)
                VALUES (new.id, new.title, new.text, new.summary);
        END;
        CREATE TRIGGER IF NOT EXISTS transcriptions_fts_ad AFTER DELETE ON transcriptions BEGIN
            INSERT INTO transcriptions_fts(transcriptions_fts, rowid, title, text, summary)
                VALUES ('delete', old.id, old.title, old.text, old.summary);
        END;
        CREATE TRIGGER IF NOT EXISTS transcriptions_fts_au AFTER UPDATE OF title, text, summary ON transcriptions BEGIN
            INSERT INTO transcriptions_fts(transcriptions_fts, rowid, title, text, summary)
                VALUES ('delete', old.id, old.title, old.text, old.summary);
            INSERT INTO transcriptions_fts(rowid, title, text, summary)
                VALUES (new.id, new.title, new.text, new.summary);
        END;",
    )
    .map_err(|e| format!("Failed to create search index: {}", e))?;
    if !existed {
        tx.execute(
            "INSERT INTO transcriptions_fts(transcriptions_fts) VALUES('rebuild')",
            [],
        )
        .map_err(|e| format!("Failed to build search index: {}", e))?;
    }
    tx.commit()
        .map_err(|e| format!("Failed to commit search index: {}", e))
}

/// Turns free text into an FTS5 query that cannot be a syntax error: each
/// word is quoted, so quotes, `*`, `-` and keywords typed by the user lose
/// their meaning. Words are joined with spaces (AND) and the last one is a
/// prefix, so results keep up while the user is still typing it.
pub fn fts_query(input: &str) -> Option<String> {
    let words: Vec<String> = input
        .split(|c: char| !(c.is_alphanumeric() || is_combining_accent(c)))
        .filter(|w| !w.is_empty())
        .map(|w| format!("\"{}\"", w))
        .collect();
    if words.is_empty() {
        return None;
    }
    Some(format!("{}*", words.join(" ")))
}

/// Text pasted from PDFs can carry accents as separate combining marks
/// (`a` + U+0303 instead of `ã`); they belong to the word, as in unicode61.
fn is_combining_accent(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

fn transcription_from_row(row: &rusqlite::Row) -> rusqlite::Result<Transcription> {
    Ok(Transcription {
        id: row.get(0)?,
        title: row.get(1)?,
        text: row.get(2)?,
        language: row.get(3)?,
        duration_secs: row.get(4)?,
        created_at: row.get(5)?,
        summary: row.get(6)?,
        status: row.get(7)?,
        audio_path: row.get(8)?,
        has_segments: row.get(9)?,
    })
}

fn replace_segments(
    tx: &rusqlite::Transaction,
    transcription_id: i64,
    segments: &[Segment],
) -> Result<(), String> {
    tx.execute(
        "DELETE FROM transcription_segments WHERE transcription_id = ?1",
        params![transcription_id],
    )
    .map_err(|e| format!("Failed to clear segments: {}", e))?;
    let mut insert = tx
        .prepare(
            "INSERT INTO transcription_segments (transcription_id, start_ms, end_ms, text, speaker) VALUES (?1, ?2, ?3, ?4, ?5)",
        )
        .map_err(|e| format!("Failed to prepare segment insert: {}", e))?;
    for s in segments {
        insert
            .execute(params![
                transcription_id,
                s.start_ms,
                s.end_ms,
                s.text,
                s.speaker.map(Speaker::as_str)
            ])
            .map_err(|e| format!("Failed to save segment: {}", e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::NamedTempFile;

    fn create_temp_store() -> (Store, NamedTempFile) {
        let temp_file = NamedTempFile::new().expect("Failed to create temp file");
        let store = Store::new(temp_file.path()).expect("Failed to create store");
        (store, temp_file)
    }

    #[test]
    fn new_creates_table_successfully() {
        let (_, _temp_file) = create_temp_store();
    }

    #[test]
    fn save_inserts_record_and_returns_valid_id() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save("Meeting Notes", "Some transcription text", "en", 120.5)
            .expect("Failed to save transcription");

        assert!(id > 0);
    }

    #[test]
    fn get_retrieves_saved_record_with_correct_fields() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save("Meeting Notes", "Hello world", "en", 45.0)
            .expect("Failed to save");

        let transcription = store.get(id).expect("Failed to get transcription");

        assert_eq!(transcription.id, id);
        assert_eq!(transcription.title, "Meeting Notes");
        assert_eq!(transcription.text, "Hello world");
        assert_eq!(transcription.language, "en");
        assert_eq!(transcription.duration_secs, 45.0);
        assert!(!transcription.created_at.is_empty());
    }

    #[test]
    fn list_returns_records_ordered_by_created_at_desc() {
        let (store, _temp_file) = create_temp_store();

        // Insert with explicit timestamps to guarantee ordering
        store.conn.execute(
            "INSERT INTO transcriptions (title, text, language, duration_secs, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params!["First", "text 1", "en", 10.0, "2025-01-01 10:00:00"],
        ).expect("Failed to insert");
        store.conn.execute(
            "INSERT INTO transcriptions (title, text, language, duration_secs, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params!["Second", "text 2", "pt", 20.0, "2025-01-01 11:00:00"],
        ).expect("Failed to insert");
        store.conn.execute(
            "INSERT INTO transcriptions (title, text, language, duration_secs, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params!["Third", "text 3", "es", 30.0, "2025-01-01 12:00:00"],
        ).expect("Failed to insert");

        let records = store.list().expect("Failed to list");

        assert_eq!(records.len(), 3);
        assert_eq!(records[0].title, "Third");
        assert_eq!(records[1].title, "Second");
        assert_eq!(records[2].title, "First");
    }

    #[test]
    fn list_returns_empty_vec_when_no_records_exist() {
        let (store, _temp_file) = create_temp_store();

        let records = store.list().expect("Failed to list");

        assert!(records.is_empty());
    }

    #[test]
    fn get_returns_error_for_nonexistent_id() {
        let (store, _temp_file) = create_temp_store();

        let result = store.get(999);

        assert!(result.is_err());
    }

    #[test]
    fn delete_removes_the_record() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save("To Delete", "some text", "en", 5.0)
            .expect("Failed to save");

        store.delete(id).expect("Failed to delete");

        let result = store.get(id);
        assert!(result.is_err());
    }

    #[test]
    fn delete_returns_error_for_nonexistent_id() {
        let (store, _temp_file) = create_temp_store();

        let result = store.delete(999);

        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not found"));
    }

    #[test]
    fn get_returns_none_summary_when_not_set() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save("Meeting", "Hello world", "en", 45.0)
            .expect("Failed to save");

        let transcription = store.get(id).expect("Failed to get");

        assert!(transcription.summary.is_none());
    }

    #[test]
    fn save_summary_persists_and_get_retrieves_it() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save("Meeting", "Long discussion about project", "en", 120.0)
            .expect("Failed to save");

        store
            .save_summary(id, "Summary of the meeting with key points")
            .expect("Failed to save summary");

        let transcription = store.get(id).expect("Failed to get");

        assert_eq!(
            transcription.summary,
            Some("Summary of the meeting with key points".to_string())
        );
    }

    #[test]
    fn save_summary_returns_error_for_nonexistent_id() {
        let (store, _temp_file) = create_temp_store();

        let result = store.save_summary(999, "some summary");

        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not found"));
    }

    #[test]
    fn list_includes_summary_field() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save("Meeting", "text", "en", 10.0)
            .expect("Failed to save");
        store
            .save_summary(id, "A summary")
            .expect("Failed to save summary");
        store
            .save("No summary", "text 2", "pt", 20.0)
            .expect("Failed to save");

        let records = store.list().expect("Failed to list");

        let with_summary = records.iter().find(|r| r.title == "Meeting").unwrap();
        let without_summary = records.iter().find(|r| r.title == "No summary").unwrap();

        assert_eq!(with_summary.summary, Some("A summary".to_string()));
        assert!(without_summary.summary.is_none());
    }

    #[test]
    fn save_multiple_records_and_list_returns_all() {
        let (store, _temp_file) = create_temp_store();

        store
            .save("Alpha", "text a", "en", 10.0)
            .expect("Failed to save");
        store
            .save("Beta", "text b", "pt", 20.0)
            .expect("Failed to save");
        store
            .save("Gamma", "text c", "es", 30.0)
            .expect("Failed to save");
        store
            .save("Delta", "text d", "fr", 40.0)
            .expect("Failed to save");

        let records = store.list().expect("Failed to list");

        assert_eq!(records.len(), 4);

        let titles: Vec<&str> = records.iter().map(|r| r.title.as_str()).collect();
        assert!(titles.contains(&"Alpha"));
        assert!(titles.contains(&"Beta"));
        assert!(titles.contains(&"Gamma"));
        assert!(titles.contains(&"Delta"));
    }

    #[test]
    fn save_pending_inserts_and_returns_valid_id() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save_pending("/tmp/recording_123.wav", 120.5, None)
            .expect("Failed to save pending");

        assert!(id > 0);
    }

    #[test]
    fn get_pending_retrieves_saved_record() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save_pending("/tmp/rec.wav", 60.0, None)
            .expect("Failed to save");

        let pending = store.get_pending(id).expect("Failed to get");

        assert_eq!(pending.id, id);
        assert_eq!(pending.file_path, "/tmp/rec.wav");
        assert_eq!(pending.duration_secs, 60.0);
        assert!(!pending.created_at.is_empty());
    }

    #[test]
    fn list_pending_returns_records_ordered_by_created_at_desc() {
        let (store, _temp_file) = create_temp_store();

        store.conn.execute(
            "INSERT INTO pending_recordings (file_path, duration_secs, created_at) VALUES (?1, ?2, ?3)",
            params!["/tmp/first.wav", 10.0, "2025-01-01 10:00:00"],
        ).expect("Failed to insert");
        store.conn.execute(
            "INSERT INTO pending_recordings (file_path, duration_secs, created_at) VALUES (?1, ?2, ?3)",
            params!["/tmp/second.wav", 20.0, "2025-01-01 11:00:00"],
        ).expect("Failed to insert");

        let records = store.list_pending().expect("Failed to list");

        assert_eq!(records.len(), 2);
        assert_eq!(records[0].file_path, "/tmp/second.wav");
        assert_eq!(records[1].file_path, "/tmp/first.wav");
    }

    #[test]
    fn list_pending_returns_empty_when_no_records() {
        let (store, _temp_file) = create_temp_store();

        let records = store.list_pending().expect("Failed to list");

        assert!(records.is_empty());
    }

    #[test]
    fn delete_pending_removes_record() {
        let (store, _temp_file) = create_temp_store();

        let id = store
            .save_pending("/tmp/rec.wav", 30.0, None)
            .expect("Failed to save");

        store.delete_pending(id).expect("Failed to delete");

        let result = store.get_pending(id);
        assert!(result.is_err());
    }

    #[test]
    fn delete_pending_returns_error_for_nonexistent_id() {
        let (store, _temp_file) = create_temp_store();

        let result = store.delete_pending(999);

        assert!(result.is_err());
        assert!(result.unwrap_err().contains("not found"));
    }

    #[test]
    fn new_runs_migration_idempotently() {
        let temp_file = NamedTempFile::new().expect("temp file");
        let path = temp_file.path().to_path_buf();

        let _ = Store::new(&path).expect("first open");

        let store = Store::new(&path).expect("second open");

        let id = store.save("t", "x", "pt", 1.0).expect("save");
        let row: String = store
            .conn
            .query_row(
                "SELECT status FROM transcriptions WHERE id = ?1",
                rusqlite::params![id],
                |r| r.get(0),
            )
            .expect("query");
        assert_eq!(row, "complete");
    }

    #[test]
    fn get_returns_status_field() {
        let (store, _temp_file) = create_temp_store();
        let id = store.save("t", "txt", "pt", 1.0).expect("save");
        let t = store.get(id).expect("get");
        assert_eq!(t.status, "complete");
    }

    #[test]
    fn list_returns_status_field() {
        let (store, _temp_file) = create_temp_store();
        store.save("t1", "x", "pt", 1.0).expect("save");
        let rows = store.list().expect("list");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, "complete");
    }

    #[test]
    fn insert_partial_creates_row_with_status_partial() {
        let (store, _temp_file) = create_temp_store();
        let id = store
            .insert_partial("Dictation", "pt")
            .expect("insert_partial");
        let t = store.get(id).expect("get");
        assert_eq!(t.title, "Dictation");
        assert_eq!(t.text, "");
        assert_eq!(t.language, "pt");
        assert_eq!(t.duration_secs, 0.0);
        assert_eq!(t.status, "partial");
    }

    #[test]
    fn update_text_overwrites_text_and_duration() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("t", "pt").expect("insert");

        store.update_text(id, "first chunk", 5.0).expect("update");
        let row = store.get(id).expect("get");
        assert_eq!(row.text, "first chunk");
        assert_eq!(row.duration_secs, 5.0);
        assert_eq!(row.status, "partial");

        store
            .update_text(id, "first chunk and more", 12.0)
            .expect("update");
        let row = store.get(id).expect("get");
        assert_eq!(row.text, "first chunk and more");
        assert_eq!(row.duration_secs, 12.0);
    }

    #[test]
    fn update_text_returns_err_for_missing_id() {
        let (store, _temp_file) = create_temp_store();
        let err = store.update_text(999, "x", 1.0).unwrap_err();
        assert!(err.contains("not found"));
    }

    #[test]
    fn mark_complete_flips_status() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("t", "pt").expect("insert");
        store.mark_complete(id).expect("mark");
        let row = store.get(id).expect("get");
        assert_eq!(row.status, "complete");
    }

    #[test]
    fn empty_partials_skips_rows_with_text_and_complete_ones() {
        let (store, _temp_file) = create_temp_store();

        store.save("c", "x", "pt", 1.0).expect("save");
        let kept_partial_with_text = store.insert_partial("p1", "pt").expect("insert");
        store
            .update_text(kept_partial_with_text, "some text", 5.0)
            .expect("update");
        let ghost = store.insert_partial("ghost", "pt").expect("insert");

        assert_eq!(store.empty_partials(), Ok(vec![(ghost, None)]));
    }

    #[test]
    fn migration_backfills_existing_rows_with_complete_status() {
        let temp_file = NamedTempFile::new().expect("temp file");
        let path = temp_file.path().to_path_buf();

        {
            let conn = rusqlite::Connection::open(&path).expect("open raw");
            conn.execute(
                "CREATE TABLE transcriptions (
                    id INTEGER PRIMARY KEY,
                    title TEXT NOT NULL,
                    text TEXT NOT NULL,
                    language TEXT NOT NULL,
                    duration_secs REAL NOT NULL,
                    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                    summary TEXT
                )",
                [],
            )
            .expect("create v0.1.0 schema");
            conn.execute(
                "INSERT INTO transcriptions (title, text, language, duration_secs) VALUES ('old1', 'a', 'pt', 1.0), ('old2', 'b', 'en', 2.0)",
                [],
            )
            .expect("seed");
        }

        let store = Store::new(&path).expect("upgrade open");
        let rows: Vec<String> = store
            .conn
            .prepare("SELECT status FROM transcriptions ORDER BY id")
            .expect("prepare")
            .query_map([], |r| r.get::<_, String>(0))
            .expect("query_map")
            .collect::<Result<Vec<_>, _>>()
            .expect("collect rows");
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|s| s == "complete"));
    }

    #[test]
    fn migration_adds_audio_path_column_with_null_default() {
        let temp_file = NamedTempFile::new().expect("temp file");
        let path = temp_file.path().to_path_buf();

        {
            let conn = rusqlite::Connection::open(&path).expect("open raw");
            conn.execute(
                "CREATE TABLE transcriptions (
                    id INTEGER PRIMARY KEY,
                    title TEXT NOT NULL,
                    text TEXT NOT NULL,
                    language TEXT NOT NULL,
                    duration_secs REAL NOT NULL,
                    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
                    summary TEXT,
                    status TEXT NOT NULL DEFAULT 'complete'
                )",
                [],
            )
            .expect("create pre-audio_path schema");
            conn.execute(
                "INSERT INTO transcriptions (title, text, language, duration_secs) VALUES ('old', 'a', 'pt', 1.0)",
                [],
            )
            .expect("seed");
        }

        let store = Store::new(&path).expect("upgrade open");
        let row: Option<String> = store
            .conn
            .query_row("SELECT audio_path FROM transcriptions LIMIT 1", [], |r| {
                r.get(0)
            })
            .expect("query");
        assert!(row.is_none());
    }

    #[test]
    fn set_audio_path_persists_and_get_returns_it() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("t", "pt").expect("insert");
        store
            .set_audio_path(id, "/tmp/dictation_42.wav")
            .expect("set");
        let row = store.get(id).expect("get");
        assert_eq!(row.audio_path.as_deref(), Some("/tmp/dictation_42.wav"));
    }

    #[test]
    fn update_title_changes_title() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("Old Title", "pt").expect("insert");
        store.update_title(id, "New Title").expect("update");
        let row = store.get(id).expect("get");
        assert_eq!(row.title, "New Title");
    }

    // --- glossary tests ---

    #[test]
    fn glossary_starts_empty() {
        let (store, _temp_file) = create_temp_store();
        let terms = store.list_glossary_terms().expect("list failed");
        assert!(terms.is_empty());
    }

    #[test]
    fn add_and_list_glossary_terms_in_insertion_order() {
        let (store, _temp_file) = create_temp_store();
        store.add_glossary_term("PipeWire").expect("add failed");
        store.add_glossary_term("Tauri").expect("add failed");

        let terms = store.list_glossary_terms().expect("list failed");
        assert_eq!(terms, vec!["PipeWire".to_string(), "Tauri".to_string()]);
    }

    #[test]
    fn add_glossary_term_trims_whitespace() {
        let (store, _temp_file) = create_temp_store();
        store.add_glossary_term("  Whisper  ").expect("add failed");

        let terms = store.list_glossary_terms().expect("list failed");
        assert_eq!(terms, vec!["Whisper".to_string()]);
    }

    #[test]
    fn add_glossary_term_rejects_empty() {
        let (store, _temp_file) = create_temp_store();
        assert!(store.add_glossary_term("   ").is_err());
    }

    #[test]
    fn add_glossary_term_rejects_duplicates() {
        let (store, _temp_file) = create_temp_store();
        store.add_glossary_term("Svelte").expect("add failed");

        let err = store.add_glossary_term("Svelte").unwrap_err();
        assert!(err.contains("already"), "unexpected error: {}", err);
    }

    #[test]
    fn remove_glossary_term_deletes_it() {
        let (store, _temp_file) = create_temp_store();
        store.add_glossary_term("PipeWire").expect("add failed");
        store.add_glossary_term("Tauri").expect("add failed");

        store
            .remove_glossary_term("PipeWire")
            .expect("remove failed");

        let terms = store.list_glossary_terms().expect("list failed");
        assert_eq!(terms, vec!["Tauri".to_string()]);
    }

    #[test]
    fn remove_glossary_term_errors_when_missing() {
        let (store, _temp_file) = create_temp_store();
        assert!(store.remove_glossary_term("ghost").is_err());
    }

    // --- settings tests ---

    #[test]
    fn get_setting_returns_none_when_missing() {
        let (store, _temp_file) = create_temp_store();
        assert_eq!(store.get_setting("x").unwrap(), None);
    }

    #[test]
    fn set_setting_then_get_returns_value() {
        let (store, _temp_file) = create_temp_store();
        store
            .set_setting("global_dictation.enabled", "true")
            .unwrap();
        assert_eq!(
            store.get_setting("global_dictation.enabled").unwrap(),
            Some("true".into())
        );
    }

    #[test]
    fn set_setting_overwrites_existing_value() {
        let (store, _temp_file) = create_temp_store();
        store.set_setting("k", "a").unwrap();
        store.set_setting("k", "b").unwrap();
        assert_eq!(store.get_setting("k").unwrap(), Some("b".into()));
    }

    #[test]
    fn settings_survive_reopen() {
        let temp_file = NamedTempFile::new().expect("temp file");
        let path = temp_file.path().to_path_buf();

        let store = Store::new(&path).expect("first open");
        store.set_setting("k", "v").unwrap();
        drop(store);

        let store = Store::new(&path).expect("second open");
        assert_eq!(store.get_setting("k").unwrap(), Some("v".into()));
    }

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
        store
            .complete_with_segments(id, "a", 1.0, &[seg(0, 1000, "a")])
            .unwrap();
        assert!(store.get(id).unwrap().has_segments);
        assert!(store.list().unwrap()[0].has_segments);
    }

    fn seg(start_ms: i64, end_ms: i64, text: &str) -> Segment {
        Segment {
            start_ms,
            end_ms,
            text: text.into(),
            speaker: None,
        }
    }

    fn segment_rows(store: &Store, id: i64) -> i64 {
        store
            .conn
            .query_row(
                "SELECT COUNT(*) FROM transcription_segments WHERE transcription_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .expect("count segments")
    }

    #[test]
    fn complete_with_segments_stores_text_status_and_segments() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        let segments = [seg(0, 1500, "Olá"), seg(1500, 3000, "mundo.")];

        store
            .complete_with_segments(id, "Olá mundo.", 3.0, &segments)
            .unwrap();

        let t = store.get(id).unwrap();
        assert_eq!(t.text, "Olá mundo.");
        assert_eq!(t.status, "complete");
        assert_eq!(t.duration_secs, 3.0);
        assert_eq!(store.list_segments(id).unwrap(), segments.to_vec());
    }

    fn some_activity() -> crate::audio::activity::SpeakerActivity {
        use crate::audio::activity::{FrameLevels, SpeakerActivity};
        SpeakerActivity::new(vec![
            FrameLevels { mic: 80, system: 0 },
            FrameLevels { mic: 0, system: 90 },
        ])
    }

    #[test]
    fn pending_keeps_its_speaker_activity() {
        let (store, _temp_file) = create_temp_store();
        let activity = some_activity();
        let id = store
            .save_pending("/tmp/rec.wav", 1.0, Some(&activity))
            .unwrap();
        assert_eq!(store.pending_speaker_activity(id).unwrap(), Some(activity));
    }

    #[test]
    fn pending_without_activity_reads_none() {
        let (store, _temp_file) = create_temp_store();
        let id = store.save_pending("/tmp/rec.wav", 1.0, None).unwrap();
        assert_eq!(store.pending_speaker_activity(id).unwrap(), None);
    }

    #[test]
    fn undecodable_activity_reads_none() {
        let (store, _temp_file) = create_temp_store();
        let id = store.save_pending("/tmp/rec.wav", 1.0, None).unwrap();
        store
            .conn
            .execute(
                "UPDATE pending_recordings SET speaker_activity = ?1 WHERE id = ?2",
                params![vec![1u8, 2, 3], id],
            )
            .unwrap();
        assert_eq!(store.pending_speaker_activity(id).unwrap(), None);
    }

    #[test]
    fn speaker_activity_migration_is_idempotent() {
        let temp_file = NamedTempFile::new().unwrap();
        let id = {
            let store = Store::new(temp_file.path()).unwrap();
            store
                .save_pending("/tmp/rec.wav", 1.0, Some(&some_activity()))
                .unwrap()
        };
        let store = Store::new(temp_file.path()).unwrap();
        assert_eq!(
            store.pending_speaker_activity(id).unwrap(),
            Some(some_activity())
        );
    }

    #[test]
    fn prompt_text_is_the_dialogue_when_labelled() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        let segments = [
            Segment {
                speaker: Some(Speaker::You),
                ..seg(0, 1000, "Oi.")
            },
            Segment {
                speaker: Some(Speaker::Others),
                ..seg(1000, 2000, "Olá.")
            },
        ];
        store
            .complete_with_segments(id, "Oi. Olá.", 2.0, &segments)
            .unwrap();
        assert_eq!(store.prompt_text(id).unwrap(), "Você: Oi.\n\nOutros: Olá.");
    }

    #[test]
    fn prompt_text_is_the_text_otherwise() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        store
            .complete_with_segments(id, "Oi. Olá.", 2.0, &[seg(0, 1000, "Oi. Olá.")])
            .unwrap();
        assert_eq!(store.prompt_text(id).unwrap(), "Oi. Olá.");
    }

    #[test]
    fn segments_keep_their_speaker() {
        use crate::transcribe::segment::Speaker;
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        let segments = [
            Segment {
                speaker: Some(Speaker::You),
                ..seg(0, 1000, "Oi")
            },
            Segment {
                speaker: Some(Speaker::Others),
                ..seg(1000, 2000, "Olá")
            },
            seg(2000, 3000, "tchau"),
        ];

        store
            .complete_with_segments(id, "Oi Olá tchau", 3.0, &segments)
            .unwrap();

        assert_eq!(store.list_segments(id).unwrap(), segments.to_vec());
    }

    #[test]
    fn complete_with_segments_replaces_previous_segments() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        store
            .complete_with_segments(id, "a b", 2.0, &[seg(0, 1000, "a"), seg(1000, 2000, "b")])
            .unwrap();

        store
            .complete_with_segments(id, "c", 1.0, &[seg(0, 1000, "c")])
            .unwrap();

        assert_eq!(store.list_segments(id).unwrap(), vec![seg(0, 1000, "c")]);
    }

    #[test]
    fn complete_with_segments_rejects_an_unknown_transcription() {
        let (store, _temp_file) = create_temp_store();

        let result = store.complete_with_segments(999, "x", 1.0, &[seg(0, 1000, "x")]);

        assert!(result.is_err());
        let total: i64 = store
            .conn
            .query_row("SELECT COUNT(*) FROM transcription_segments", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(total, 0);
    }

    #[test]
    fn deleting_transcription_deletes_its_segments() {
        let (store, _temp_file) = create_temp_store();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        store
            .complete_with_segments(id, "a", 1.0, &[seg(0, 1000, "a")])
            .unwrap();

        store.delete(id).unwrap();

        assert_eq!(segment_rows(&store, id), 0);
    }

    #[test]
    fn transcription_without_segments_lists_empty() {
        let (store, _temp_file) = create_temp_store();
        let id = store.save("Antiga", "texto", "pt", 1.0).unwrap();

        assert!(store.list_segments(id).unwrap().is_empty());
    }

    #[test]
    fn upgrade_from_previous_schema_keeps_rows() {
        let temp_file = NamedTempFile::new().expect("temp file");
        let path = temp_file.path().to_path_buf();
        {
            let conn = rusqlite::Connection::open(&path).expect("open raw");
            conn.execute(
                "CREATE TABLE transcriptions (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    title TEXT NOT NULL,
                    text TEXT NOT NULL,
                    language TEXT NOT NULL DEFAULT 'pt',
                    duration_secs REAL NOT NULL DEFAULT 0.0,
                    created_at TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
                    summary TEXT,
                    status TEXT NOT NULL DEFAULT 'complete',
                    audio_path TEXT
                )",
                [],
            )
            .expect("create previous schema");
            conn.execute(
                "INSERT INTO transcriptions (title, text) VALUES ('old', 'texto antigo')",
                [],
            )
            .expect("seed");
        }

        let store = Store::new(&path).expect("upgrade open");

        let old = store.get(1).unwrap();
        assert_eq!(old.text, "texto antigo");
        assert!(store.list_segments(1).unwrap().is_empty());
        let fk: i64 = store
            .conn
            .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
            .unwrap();
        assert_eq!(fk, 1);
    }

    #[test]
    fn fts_query_quotes_words_and_prefixes_the_last() {
        assert_eq!(
            fts_query("reunião café").as_deref(),
            Some("\"reunião\" \"café\"*")
        );
    }

    #[test]
    fn fts_query_drops_quotes_and_operators() {
        assert_eq!(
            fts_query("reunião \"café*").as_deref(),
            Some("\"reunião\" \"café\"*")
        );
        assert_eq!(
            fts_query("aula -prova (OR)").as_deref(),
            Some("\"aula\" \"prova\" \"OR\"*")
        );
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

    fn hit_ids(store: &Store, query: &str) -> Vec<i64> {
        store
            .search(query)
            .expect("search")
            .iter()
            .map(|hit| hit.transcription.id)
            .collect()
    }

    #[test]
    fn search_finds_matches_in_title_text_and_summary() {
        let (store, _f) = create_temp_store();
        let in_title = store.save("Palavra no título", "nada", "pt", 1.0).unwrap();
        let in_text = store
            .save("Outro", "tem a palavra aqui", "pt", 1.0)
            .unwrap();
        let in_summary = store.save("Terceiro", "sem nada", "pt", 1.0).unwrap();
        store
            .save_summary(in_summary, "resumo com palavra")
            .unwrap();
        store.save("Quarto", "irrelevante", "pt", 1.0).unwrap();

        let mut ids = hit_ids(&store, "palavra");
        ids.sort();
        assert_eq!(ids, vec![in_title, in_text, in_summary]);
    }

    #[test]
    fn search_ignores_accents_and_case() {
        let (store, _f) = create_temp_store();
        let id = store.save("T", "Reunião de pauta", "pt", 1.0).unwrap();
        assert_eq!(hit_ids(&store, "REUNIAO"), vec![id]);
    }

    #[test]
    fn search_matches_a_prefix_on_the_last_word_only() {
        let (store, _f) = create_temp_store();
        let id = store.save("T", "a transcrição da aula", "pt", 1.0).unwrap();
        assert_eq!(hit_ids(&store, "transcr"), vec![id]);
        assert_eq!(hit_ids(&store, "transcrição aul"), vec![id]);
        assert!(hit_ids(&store, "aul transcrição").is_empty());
    }

    #[test]
    fn search_requires_all_words() {
        let (store, _f) = create_temp_store();
        store.save("T", "aula de cálculo", "pt", 1.0).unwrap();
        let fisica = store.save("T", "aula de física", "pt", 1.0).unwrap();
        assert_eq!(hit_ids(&store, "aula física"), vec![fisica]);
    }

    #[test]
    fn search_ranks_more_occurrences_first() {
        let (store, _f) = create_temp_store();
        let fewer = store.save("T", "aula fim fim fim", "pt", 1.0).unwrap();
        let more = store.save("T", "aula aula aula fim", "pt", 1.0).unwrap();
        assert_eq!(hit_ids(&store, "aula"), vec![more, fewer]);
    }

    #[test]
    fn search_follows_update_text() {
        let (store, _f) = create_temp_store();
        let id = store.insert_partial("Ditado", "pt").unwrap();
        store.update_text(id, "primeira versão", 1.0).unwrap();
        store.update_text(id, "segunda versão", 2.0).unwrap();
        assert!(hit_ids(&store, "primeira").is_empty());
        assert_eq!(hit_ids(&store, "segunda"), vec![id]);
    }

    #[test]
    fn search_follows_summary_and_title_changes() {
        let (store, _f) = create_temp_store();
        let id = store.save("Antigo", "texto", "pt", 1.0).unwrap();
        store.save_summary(id, "resumo novo").unwrap();
        store.update_title(id, "título novo").unwrap();
        assert_eq!(hit_ids(&store, "resumo"), vec![id]);
        assert_eq!(hit_ids(&store, "título"), vec![id]);
        assert!(hit_ids(&store, "antigo").is_empty());
    }

    #[test]
    fn search_forgets_deleted_transcriptions() {
        let (store, _f) = create_temp_store();
        let id = store.save("T", "apagar isto", "pt", 1.0).unwrap();
        store.delete(id).unwrap();
        assert!(hit_ids(&store, "apagar").is_empty());
    }

    #[test]
    fn search_with_no_words_returns_empty() {
        let (store, _f) = create_temp_store();
        store.save("T", "texto", "pt", 1.0).unwrap();
        assert!(store.search("\"*-()").unwrap().is_empty());
    }

    #[test]
    fn search_snippet_marks_the_match() {
        let (store, _f) = create_temp_store();
        store.save("T", "a transcrição da aula", "pt", 1.0).unwrap();
        let hits = store.search("aula").unwrap();
        assert!(hits[0].snippet.contains("\u{2}aula\u{3}"));
    }

    #[test]
    fn search_works_for_rows_without_summary_or_text() {
        let (store, _f) = create_temp_store();
        let id = store.insert_partial("Reunião", "pt").unwrap();
        assert_eq!(hit_ids(&store, "reuniao"), vec![id]);
    }

    #[test]
    fn upgrade_indexes_existing_rows_once() {
        let temp_file = NamedTempFile::new().expect("temp file");
        let path = temp_file.path().to_path_buf();
        {
            let conn = rusqlite::Connection::open(&path).expect("open raw");
            conn.execute(
                "CREATE TABLE transcriptions (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    title TEXT NOT NULL,
                    text TEXT NOT NULL,
                    language TEXT NOT NULL DEFAULT 'pt',
                    duration_secs REAL NOT NULL DEFAULT 0.0,
                    created_at TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
                    summary TEXT,
                    status TEXT NOT NULL DEFAULT 'complete',
                    audio_path TEXT
                )",
                [],
            )
            .expect("create previous schema");
            conn.execute(
                "INSERT INTO transcriptions (title, text) VALUES ('old', 'texto antigo')",
                [],
            )
            .expect("seed");
        }

        let store = Store::new(&path).expect("upgrade open");
        assert_eq!(hit_ids(&store, "antigo"), vec![1]);
        drop(store);

        let store = Store::new(&path).expect("second open");
        assert_eq!(hit_ids(&store, "antigo"), vec![1]);
    }

    #[test]
    fn fts_query_keeps_decomposed_accents_inside_the_word() {
        assert_eq!(
            fts_query("reunia\u{303}o").as_deref(),
            Some("\"reunia\u{303}o\"*")
        );
    }

    #[test]
    fn search_finds_text_with_a_decomposed_accent_query() {
        let (store, _f) = create_temp_store();
        let id = store.save("T", "a reunião de pauta", "pt", 1.0).unwrap();
        assert_eq!(hit_ids(&store, "reunia\u{303}o de"), vec![id]);
    }
}
