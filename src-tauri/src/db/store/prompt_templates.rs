//! Prompt templates the user summarizes with, and which one a summary uses.

use rusqlite::{params, Connection, ErrorCode};
use serde::Serialize;

use super::Store;
use crate::llm::prompt::DEFAULT_SUMMARY_PROMPT;

const SEEDED_KEY: &str = "prompt_templates_seeded";
const SUMMARY_TEMPLATE_KEY: &str = "summary_template_id";

const DEFAULTS: [(&str, &str); 3] = [
    ("Resumo de reunião", DEFAULT_SUMMARY_PROMPT),
    (
        "Notas de aula",
        "Transforme esta transcrição de aula em notas de estudo organizadas: os tópicos na ordem em que aparecem, os conceitos e definições principais e os exemplos citados.\n\n{transcript}",
    ),
    (
        "Itens de ação",
        "Liste os itens de ação desta transcrição: o que precisa ser feito, quem ficou responsável e o prazo, quando forem mencionados. Se não houver itens de ação, diga isso.\n\n{transcript}",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PromptTemplate {
    pub id: i64,
    pub name: String,
    pub prompt: String,
}

/// Creates the table once and seeds the defaults once per database, so a
/// default the user deleted does not come back.
pub(super) fn ensure_table(conn: &Connection) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS prompt_templates (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL UNIQUE,
            prompt TEXT NOT NULL
        );",
    )
    .map_err(|e| format!("Failed to create prompt_templates table: {}", e))
}

impl Store {
    pub(super) fn seed_prompt_templates(&self) -> Result<(), String> {
        if self.get_setting(SEEDED_KEY)?.is_some() {
            return Ok(());
        }
        for (name, prompt) in DEFAULTS {
            self.conn
                .execute(
                    "INSERT OR IGNORE INTO prompt_templates (name, prompt) VALUES (?1, ?2)",
                    params![name, prompt],
                )
                .map_err(|e| format!("Failed to seed prompt templates: {}", e))?;
        }
        self.set_setting(SEEDED_KEY, "1")
    }

    pub fn list_prompt_templates(&self) -> Result<Vec<PromptTemplate>, String> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, prompt FROM prompt_templates ORDER BY id ASC")
            .map_err(|e| format!("Failed to prepare prompt templates query: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(PromptTemplate {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    prompt: row.get(2)?,
                })
            })
            .map_err(|e| format!("Failed to query prompt templates: {}", e))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("Failed to read prompt templates: {}", e))
    }

    pub fn create_prompt_template(&self, name: &str, prompt: &str) -> Result<i64, String> {
        let (name, prompt) = validate(name, prompt)?;
        self.conn
            .execute(
                "INSERT INTO prompt_templates (name, prompt) VALUES (?1, ?2)",
                params![name, prompt],
            )
            .map_err(write_error)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_prompt_template(&self, id: i64, name: &str, prompt: &str) -> Result<(), String> {
        let (name, prompt) = validate(name, prompt)?;
        let affected = self
            .conn
            .execute(
                "UPDATE prompt_templates SET name = ?1, prompt = ?2 WHERE id = ?3",
                params![name, prompt, id],
            )
            .map_err(write_error)?;
        found(affected)
    }

    pub fn delete_prompt_template(&self, id: i64) -> Result<(), String> {
        let affected = self
            .conn
            .execute("DELETE FROM prompt_templates WHERE id = ?1", params![id])
            .map_err(|e| format!("Failed to delete prompt template: {}", e))?;
        found(affected)
    }

    /// The template a summary uses: the requested one, else the remembered
    /// one, else the first. None only when there are no templates.
    pub fn summary_template(
        &self,
        requested: Option<i64>,
    ) -> Result<Option<PromptTemplate>, String> {
        let templates = self.list_prompt_templates()?;
        let wanted = requested.or(self.remembered_summary_template()?);
        let picked = wanted
            .and_then(|id| templates.iter().find(|t| t.id == id))
            .or(templates.first());
        Ok(picked.cloned())
    }

    pub fn remember_summary_template(&self, id: i64) -> Result<(), String> {
        self.set_setting(SUMMARY_TEMPLATE_KEY, &id.to_string())
    }

    fn remembered_summary_template(&self) -> Result<Option<i64>, String> {
        Ok(self
            .get_setting(SUMMARY_TEMPLATE_KEY)?
            .and_then(|value| value.parse().ok()))
    }
}

fn validate<'a>(name: &'a str, prompt: &'a str) -> Result<(&'a str, &'a str), String> {
    let (name, prompt) = (name.trim(), prompt.trim());
    if name.is_empty() {
        return Err("template_name_empty".to_string());
    }
    if prompt.is_empty() {
        return Err("template_prompt_empty".to_string());
    }
    Ok((name, prompt))
}

fn write_error(e: rusqlite::Error) -> String {
    match e.sqlite_error_code() {
        Some(ErrorCode::ConstraintViolation) => "template_name_taken".to_string(),
        _ => format!("Failed to save prompt template: {}", e),
    }
}

fn found(affected: usize) -> Result<(), String> {
    if affected == 0 {
        return Err("template_not_found".to_string());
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

    fn names(store: &Store) -> Vec<String> {
        store
            .list_prompt_templates()
            .unwrap()
            .into_iter()
            .map(|t| t.name)
            .collect()
    }

    fn id_of(store: &Store, name: &str) -> i64 {
        store
            .list_prompt_templates()
            .unwrap()
            .into_iter()
            .find(|t| t.name == name)
            .unwrap()
            .id
    }

    #[test]
    fn new_store_seeds_the_three_default_templates() {
        let (store, _f) = create_temp_store();

        assert_eq!(
            names(&store),
            ["Resumo de reunião", "Notas de aula", "Itens de ação"]
        );
        assert_eq!(
            store.list_prompt_templates().unwrap()[0].prompt,
            DEFAULT_SUMMARY_PROMPT
        );
    }

    #[test]
    fn reopening_the_store_does_not_seed_again() {
        let (store, f) = create_temp_store();
        drop(store);

        let store = Store::new(f.path()).unwrap();

        assert_eq!(store.list_prompt_templates().unwrap().len(), 3);
    }

    #[test]
    fn deleted_default_is_not_seeded_again() {
        let (store, f) = create_temp_store();
        store
            .delete_prompt_template(id_of(&store, "Notas de aula"))
            .unwrap();
        drop(store);

        let store = Store::new(f.path()).unwrap();

        assert_eq!(names(&store), ["Resumo de reunião", "Itens de ação"]);
    }

    #[test]
    fn existing_database_gets_the_defaults() {
        let f = NamedTempFile::new().unwrap();
        {
            let conn = Connection::open(f.path()).unwrap();
            conn.execute_batch(
                "CREATE TABLE transcriptions (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    title TEXT NOT NULL,
                    text TEXT NOT NULL,
                    language TEXT NOT NULL DEFAULT 'pt',
                    duration_secs REAL NOT NULL DEFAULT 0.0,
                    created_at TEXT NOT NULL DEFAULT (datetime('now', 'localtime')),
                    summary TEXT
                );
                CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
            )
            .unwrap();
        }

        let store = Store::new(f.path()).unwrap();

        assert_eq!(store.list_prompt_templates().unwrap().len(), 3);
    }

    #[test]
    fn create_trims_and_lists_the_template() {
        let (store, _f) = create_temp_store();

        let id = store
            .create_prompt_template("  Ata  ", "  Faça a ata: {transcript} ")
            .unwrap();

        let created = store
            .list_prompt_templates()
            .unwrap()
            .into_iter()
            .find(|t| t.id == id)
            .unwrap();
        assert_eq!(created.name, "Ata");
        assert_eq!(created.prompt, "Faça a ata: {transcript}");
    }

    #[test]
    fn create_rejects_empty_name_and_prompt() {
        let (store, _f) = create_temp_store();

        assert_eq!(
            store.create_prompt_template("  ", "p"),
            Err("template_name_empty".to_string())
        );
        assert_eq!(
            store.create_prompt_template("n", "  "),
            Err("template_prompt_empty".to_string())
        );
    }

    #[test]
    fn create_rejects_a_duplicate_name() {
        let (store, _f) = create_temp_store();

        assert_eq!(
            store.create_prompt_template("Notas de aula", "p"),
            Err("template_name_taken".to_string())
        );
    }

    #[test]
    fn update_changes_name_and_prompt() {
        let (store, _f) = create_temp_store();
        let id = id_of(&store, "Itens de ação");

        store
            .update_prompt_template(id, " Tarefas ", " Liste: {transcript} ")
            .unwrap();

        let updated = store
            .list_prompt_templates()
            .unwrap()
            .into_iter()
            .find(|t| t.id == id)
            .unwrap();
        assert_eq!(updated.name, "Tarefas");
        assert_eq!(updated.prompt, "Liste: {transcript}");
    }

    #[test]
    fn update_to_another_templates_name_is_taken() {
        let (store, _f) = create_temp_store();
        let id = id_of(&store, "Itens de ação");

        assert_eq!(
            store.update_prompt_template(id, "Notas de aula", "p"),
            Err("template_name_taken".to_string())
        );
    }

    #[test]
    fn update_rejects_empty_name_and_prompt() {
        let (store, _f) = create_temp_store();
        let id = id_of(&store, "Itens de ação");

        assert_eq!(
            store.update_prompt_template(id, " ", "p"),
            Err("template_name_empty".to_string())
        );
        assert_eq!(
            store.update_prompt_template(id, "n", " "),
            Err("template_prompt_empty".to_string())
        );
    }

    #[test]
    fn update_unknown_id_is_not_found() {
        let (store, _f) = create_temp_store();

        assert_eq!(
            store.update_prompt_template(999, "n", "p"),
            Err("template_not_found".to_string())
        );
    }

    #[test]
    fn delete_unknown_id_is_not_found() {
        let (store, _f) = create_temp_store();

        assert_eq!(
            store.delete_prompt_template(999),
            Err("template_not_found".to_string())
        );
    }

    #[test]
    fn summary_template_prefers_the_requested_id() {
        let (store, _f) = create_temp_store();
        let notes = id_of(&store, "Notas de aula");
        store
            .remember_summary_template(id_of(&store, "Itens de ação"))
            .unwrap();

        let picked = store.summary_template(Some(notes)).unwrap().unwrap();

        assert_eq!(picked.id, notes);
    }

    #[test]
    fn summary_template_uses_the_remembered_id_when_none_requested() {
        let (store, _f) = create_temp_store();
        let actions = id_of(&store, "Itens de ação");
        store.remember_summary_template(actions).unwrap();

        let picked = store.summary_template(None).unwrap().unwrap();

        assert_eq!(picked.id, actions);
    }

    #[test]
    fn summary_template_uses_the_first_when_nothing_is_remembered() {
        let (store, _f) = create_temp_store();

        let picked = store.summary_template(None).unwrap().unwrap();

        assert_eq!(picked.name, "Resumo de reunião");
    }

    #[test]
    fn summary_template_falls_back_to_the_first_when_the_requested_id_was_deleted() {
        let (store, _f) = create_temp_store();
        let notes = id_of(&store, "Notas de aula");
        store.delete_prompt_template(notes).unwrap();

        let picked = store.summary_template(Some(notes)).unwrap().unwrap();

        assert_eq!(picked.name, "Resumo de reunião");
    }

    #[test]
    fn summary_template_falls_back_to_the_first_when_the_remembered_id_was_deleted() {
        let (store, _f) = create_temp_store();
        let notes = id_of(&store, "Notas de aula");
        store.remember_summary_template(notes).unwrap();
        store.delete_prompt_template(notes).unwrap();

        let picked = store.summary_template(None).unwrap().unwrap();

        assert_eq!(picked.name, "Resumo de reunião");
    }

    #[test]
    fn summary_template_ignores_an_unreadable_remembered_value() {
        let (store, _f) = create_temp_store();
        store
            .set_setting(SUMMARY_TEMPLATE_KEY, "not a number")
            .unwrap();

        let picked = store.summary_template(None).unwrap().unwrap();

        assert_eq!(picked.name, "Resumo de reunião");
    }

    #[test]
    fn summary_template_is_none_when_there_are_no_templates() {
        let (store, _f) = create_temp_store();
        for template in store.list_prompt_templates().unwrap() {
            store.delete_prompt_template(template.id).unwrap();
        }

        assert_eq!(store.summary_template(None).unwrap(), None);
    }
}
