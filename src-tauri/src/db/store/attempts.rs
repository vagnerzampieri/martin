//! Transcribing a recording may take several attempts. Each is a row that
//! points to its recording, so the one that succeeds replaces the others.

use rusqlite::{params, Connection, OptionalExtension};

use super::Store;

pub(super) fn ensure_columns(conn: &Connection) -> Result<(), String> {
    add_column(
        conn,
        "pending_recording_id INTEGER REFERENCES pending_recordings(id) ON DELETE SET NULL",
    )?;
    add_column(
        conn,
        "title_edited INTEGER NOT NULL DEFAULT 0 CHECK (title_edited IN (0, 1))",
    )
}

fn add_column(conn: &Connection, definition: &str) -> Result<(), String> {
    let sql = format!("ALTER TABLE transcriptions ADD COLUMN {definition}");
    match conn.execute(&sql, []) {
        Ok(_) => Ok(()),
        Err(rusqlite::Error::SqliteFailure(_, Some(msg)))
            if msg.contains("duplicate column name") =>
        {
            Ok(())
        }
        Err(e) => Err(format!("Failed to add column ({}): {}", definition, e)),
    }
}

impl Store {
    /// An empty partial transcription of the recording `pending_id`.
    pub fn insert_attempt(
        &self,
        title: &str,
        language: &str,
        pending_id: i64,
    ) -> Result<i64, String> {
        self.conn
            .execute(
                "INSERT INTO transcriptions (title, text, language, status, pending_recording_id)
                 VALUES (?1, '', ?2, 'partial', ?3)",
                params![title, language, pending_id],
            )
            .map_err(|e| format!("Failed to insert transcription attempt: {}", e))?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Deletes the earlier attempts at the recording `pending_id`, now that
    /// `id` transcribed all of it, and returns how many went. A title the
    /// user typed on one of them moves to `id`.
    pub fn replace_earlier_attempts(&self, id: i64, pending_id: i64) -> Result<usize, String> {
        let failed = |e: rusqlite::Error| format!("Failed to replace earlier attempts: {}", e);
        let tx = self.conn.unchecked_transaction().map_err(failed)?;
        let typed_title: Option<String> = tx
            .query_row(
                "SELECT title FROM transcriptions
                 WHERE pending_recording_id = ?1 AND id <> ?2 AND status = 'partial'
                   AND title_edited = 1
                 ORDER BY id DESC LIMIT 1",
                params![pending_id, id],
                |row| row.get(0),
            )
            .optional()
            .map_err(failed)?;
        if let Some(title) = typed_title {
            tx.execute(
                "UPDATE transcriptions SET title = ?1, title_edited = 1
                 WHERE id = ?2 AND title_edited = 0",
                params![title, id],
            )
            .map_err(failed)?;
        }
        let deleted = tx
            .execute(
                "DELETE FROM transcriptions
                 WHERE pending_recording_id = ?1 AND id <> ?2 AND status = 'partial'",
                params![pending_id, id],
            )
            .map_err(failed)?;
        tx.commit().map_err(failed)?;
        Ok(deleted)
    }

    /// Sets a title the user typed.
    pub fn rename(&self, id: i64, title: &str) -> Result<(), String> {
        let affected = self
            .conn
            .execute(
                "UPDATE transcriptions SET title = ?1, title_edited = 1 WHERE id = ?2",
                params![title, id],
            )
            .map_err(|e| format!("Failed to rename: {}", e))?;
        if affected == 0 {
            return Err(format!("Transcription with id {} not found", id));
        }
        Ok(())
    }

    pub fn title_edited(&self, id: i64) -> Result<bool, String> {
        self.conn
            .query_row(
                "SELECT title_edited FROM transcriptions WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed to read title_edited: {}", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (Store, tempfile::NamedTempFile) {
        let file = tempfile::NamedTempFile::new().unwrap();
        (Store::new(file.path()).unwrap(), file)
    }

    #[test]
    fn the_attempt_that_succeeds_replaces_only_its_own_recordings_partials() {
        let (store, _file) = store();
        let pending = store.save_pending("/tmp/a.wav", 60.0, None).unwrap();
        let other = store.save_pending("/tmp/b.wav", 60.0, None).unwrap();
        let first = store.insert_attempt("1", "pt", pending).unwrap();
        let of_other = store.insert_attempt("2", "pt", other).unwrap();
        let dictation = store.insert_partial("3", "pt").unwrap();
        let last = store.insert_attempt("4", "pt", pending).unwrap();
        store.mark_complete(last).unwrap();

        assert_eq!(store.replace_earlier_attempts(last, pending), Ok(1));

        assert!(store.get(first).is_err());
        assert_eq!(store.get(last).unwrap().title, "4");
        assert!(store.get(of_other).is_ok());
        assert!(store.get(dictation).is_ok());
    }

    #[test]
    fn a_title_typed_on_an_earlier_attempt_is_kept() {
        let (store, _file) = store();
        let pending = store.save_pending("/tmp/a.wav", 60.0, None).unwrap();
        let first = store
            .insert_attempt("Reunião 10:00", "pt", pending)
            .unwrap();
        store.rename(first, "Orçamento").unwrap();
        store
            .insert_attempt("Reunião 10:30", "pt", pending)
            .unwrap();
        let last = store
            .insert_attempt("Reunião 11:00", "pt", pending)
            .unwrap();

        assert_eq!(store.replace_earlier_attempts(last, pending), Ok(2));

        assert_eq!(store.get(last).unwrap().title, "Orçamento");
        assert_eq!(store.title_edited(last), Ok(true));
    }

    #[test]
    fn a_title_typed_on_the_new_attempt_wins() {
        let (store, _file) = store();
        let pending = store.save_pending("/tmp/a.wav", 60.0, None).unwrap();
        let first = store.insert_attempt("1", "pt", pending).unwrap();
        store.rename(first, "Antigo").unwrap();
        let last = store.insert_attempt("2", "pt", pending).unwrap();
        store.rename(last, "Novo").unwrap();

        store.replace_earlier_attempts(last, pending).unwrap();

        assert_eq!(store.get(last).unwrap().title, "Novo");
    }

    #[test]
    fn a_title_the_app_made_up_does_not_replace_a_typed_one() {
        let (store, _file) = store();
        let id = store.insert_partial("Ditado", "pt").unwrap();
        store.rename(id, "Capítulo dois").unwrap();

        store.update_title(id, "Ditado 15/12").unwrap();

        assert_eq!(store.get(id).unwrap().title, "Capítulo dois");
    }

    #[test]
    fn an_empty_attempt_is_worth_keeping_only_for_its_typed_title() {
        let (store, _file) = store();
        let pending = store.save_pending("/tmp/a.wav", 60.0, None).unwrap();
        let titled = store.insert_attempt("1", "pt", pending).unwrap();
        store.rename(titled, "Orçamento").unwrap();
        let untitled = store.insert_attempt("2", "pt", pending).unwrap();

        assert_eq!(store.empty_partials(), Ok(vec![(untitled, None)]));
    }

    #[test]
    fn deleting_the_recording_keeps_its_attempts() {
        let (store, _file) = store();
        let pending = store.save_pending("/tmp/a.wav", 60.0, None).unwrap();
        let attempt = store.insert_attempt("1", "pt", pending).unwrap();

        store.delete_pending(pending).unwrap();

        assert!(store.get(attempt).is_ok());
    }

    #[test]
    fn a_database_from_before_the_columns_opens_twice_and_keeps_its_rows() {
        let file = tempfile::NamedTempFile::new().unwrap();
        Connection::open(file.path())
            .unwrap()
            .execute_batch(
                "CREATE TABLE transcriptions (
                    id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL,
                    text TEXT NOT NULL, language TEXT NOT NULL DEFAULT 'pt',
                    duration_secs REAL NOT NULL DEFAULT 0.0,
                    created_at TEXT NOT NULL DEFAULT (datetime('now')), summary TEXT);
                 INSERT INTO transcriptions (title, text) VALUES ('Antiga', 'Olá.');",
            )
            .unwrap();

        drop(Store::new(file.path()).unwrap());
        let store = Store::new(file.path()).unwrap();

        assert_eq!(store.get(1).unwrap().title, "Antiga");
        assert_eq!(store.title_edited(1), Ok(false));
    }
}
