//! The questions asked about a transcription and the AI's answers, kept
//! per transcription so a follow-up sees the earlier exchanges.

use rusqlite::{params, Connection, Row, Transaction};
use serde::Serialize;

use super::Store;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChatRole {
    User,
    Assistant,
}

impl ChatRole {
    fn as_str(self) -> &'static str {
        match self {
            ChatRole::User => "user",
            ChatRole::Assistant => "assistant",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "user" => Some(ChatRole::User),
            "assistant" => Some(ChatRole::Assistant),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub id: i64,
    pub role: ChatRole,
    pub content: String,
    pub created_at: String,
}

pub(super) fn ensure_table(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS chat_messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            transcription_id INTEGER NOT NULL REFERENCES transcriptions(id) ON DELETE CASCADE,
            role TEXT NOT NULL CHECK (role IN ('user', 'assistant')),
            content TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT (datetime('now', 'localtime'))
        );
        CREATE INDEX IF NOT EXISTS idx_chat_messages_transcription_id
            ON chat_messages(transcription_id);",
    )
    .map_err(|e| format!("Failed to create chat_messages table: {}", e))
}

const COLUMNS: &str = "id, role, content, created_at";

fn message_from_row(row: &Row) -> rusqlite::Result<ChatMessage> {
    let role: String = row.get(1)?;
    let role = ChatRole::parse(&role).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            format!("unknown chat role {role:?}").into(),
        )
    })?;
    Ok(ChatMessage {
        id: row.get(0)?,
        role,
        content: row.get(2)?,
        created_at: row.get(3)?,
    })
}

fn insert_message(
    tx: &Transaction,
    transcription_id: i64,
    role: ChatRole,
    content: &str,
) -> Result<ChatMessage, String> {
    tx.execute(
        "INSERT INTO chat_messages (transcription_id, role, content) VALUES (?1, ?2, ?3)",
        params![transcription_id, role.as_str(), content],
    )
    .map_err(|e| format!("Failed to save chat message: {}", e))?;
    tx.query_row(
        &format!("SELECT {COLUMNS} FROM chat_messages WHERE id = ?1"),
        params![tx.last_insert_rowid()],
        message_from_row,
    )
    .map_err(|e| format!("Failed to read chat message: {}", e))
}

impl Store {
    pub fn list_chat(&self, transcription_id: i64) -> Result<Vec<ChatMessage>, String> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {COLUMNS} FROM chat_messages WHERE transcription_id = ?1 ORDER BY id"
            ))
            .map_err(|e| format!("Failed to prepare chat query: {}", e))?;
        let rows = stmt
            .query_map(params![transcription_id], message_from_row)
            .map_err(|e| format!("Failed to list chat: {}", e))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read chat message: {}", e));
        rows
    }

    /// Stores a question with its answer, both or neither.
    pub fn save_chat_exchange(
        &self,
        transcription_id: i64,
        question: &str,
        answer: &str,
    ) -> Result<(ChatMessage, ChatMessage), String> {
        let tx = self
            .conn
            .unchecked_transaction()
            .map_err(|e| format!("Failed to start transaction: {}", e))?;
        let asked = insert_message(&tx, transcription_id, ChatRole::User, question)?;
        let answered = insert_message(&tx, transcription_id, ChatRole::Assistant, answer)?;
        tx.commit()
            .map_err(|e| format!("Failed to commit chat exchange: {}", e))?;
        Ok((asked, answered))
    }

    pub fn clear_chat(&self, transcription_id: i64) -> Result<(), String> {
        self.conn
            .execute(
                "DELETE FROM chat_messages WHERE transcription_id = ?1",
                params![transcription_id],
            )
            .map_err(|e| format!("Failed to clear chat: {}", e))?;
        Ok(())
    }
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

    fn transcription(store: &Store) -> i64 {
        store.save("Aula", "Alice falou.", "pt", 1.0).unwrap()
    }

    fn chat_rows(store: &Store) -> i64 {
        store
            .conn
            .query_row("SELECT COUNT(*) FROM chat_messages", [], |r| r.get(0))
            .unwrap()
    }

    fn contents(messages: &[ChatMessage]) -> Vec<(ChatRole, &str)> {
        messages
            .iter()
            .map(|m| (m.role, m.content.as_str()))
            .collect()
    }

    #[test]
    fn a_new_transcription_has_no_chat() {
        let (store, _f) = create_temp_store();
        let id = transcription(&store);
        assert!(store.list_chat(id).unwrap().is_empty());
    }

    #[test]
    fn a_saved_exchange_lists_question_then_answer() {
        let (store, _f) = create_temp_store();
        let id = transcription(&store);
        let (question, answer) = store.save_chat_exchange(id, "Quem?", "Alice.").unwrap();
        let listed = store.list_chat(id).unwrap();
        assert_eq!(
            contents(&listed),
            vec![(ChatRole::User, "Quem?"), (ChatRole::Assistant, "Alice.")]
        );
        assert_eq!(listed, vec![question, answer]);
    }

    #[test]
    fn exchanges_list_in_the_order_they_were_saved() {
        let (store, _f) = create_temp_store();
        let id = transcription(&store);
        store.save_chat_exchange(id, "Q1", "A1").unwrap();
        store.save_chat_exchange(id, "Q2", "A2").unwrap();
        assert_eq!(
            contents(&store.list_chat(id).unwrap()),
            vec![
                (ChatRole::User, "Q1"),
                (ChatRole::Assistant, "A1"),
                (ChatRole::User, "Q2"),
                (ChatRole::Assistant, "A2"),
            ]
        );
    }

    #[test]
    fn chats_are_kept_per_transcription() {
        let (store, _f) = create_temp_store();
        let first = transcription(&store);
        let second = transcription(&store);
        store.save_chat_exchange(first, "Q1", "A1").unwrap();
        store.save_chat_exchange(second, "Q2", "A2").unwrap();
        assert_eq!(
            contents(&store.list_chat(first).unwrap()),
            vec![(ChatRole::User, "Q1"), (ChatRole::Assistant, "A1")]
        );
        assert_eq!(
            contents(&store.list_chat(second).unwrap()),
            vec![(ChatRole::User, "Q2"), (ChatRole::Assistant, "A2")]
        );
    }

    #[test]
    fn clear_chat_removes_only_that_transcriptions_messages() {
        let (store, _f) = create_temp_store();
        let first = transcription(&store);
        let second = transcription(&store);
        store.save_chat_exchange(first, "Q1", "A1").unwrap();
        store.save_chat_exchange(second, "Q2", "A2").unwrap();
        store.clear_chat(first).unwrap();
        assert!(store.list_chat(first).unwrap().is_empty());
        assert_eq!(store.list_chat(second).unwrap().len(), 2);
    }

    #[test]
    fn clearing_an_empty_chat_is_fine() {
        let (store, _f) = create_temp_store();
        let id = transcription(&store);
        assert_eq!(store.clear_chat(id), Ok(()));
    }

    #[test]
    fn deleting_the_transcription_deletes_its_chat() {
        let (store, _f) = create_temp_store();
        let id = transcription(&store);
        store.save_chat_exchange(id, "Q", "A").unwrap();
        store.delete(id).unwrap();
        assert_eq!(chat_rows(&store), 0);
    }

    #[test]
    fn saving_for_a_missing_transcription_fails_and_stores_nothing() {
        let (store, _f) = create_temp_store();
        assert!(store.save_chat_exchange(9999, "Q", "A").is_err());
        assert_eq!(chat_rows(&store), 0);
    }

    #[test]
    fn chat_table_creation_is_idempotent() {
        let temp_file = NamedTempFile::new().unwrap();
        let id = {
            let store = Store::new(temp_file.path()).unwrap();
            let id = transcription(&store);
            store.save_chat_exchange(id, "Q", "A").unwrap();
            id
        };
        let store = Store::new(temp_file.path()).unwrap();
        assert_eq!(store.list_chat(id).unwrap().len(), 2);
    }
}
