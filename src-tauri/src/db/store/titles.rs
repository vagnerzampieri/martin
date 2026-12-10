//! Whether finished transcriptions get an AI title, and the update that
//! applies one without overwriting a title the user typed.

use rusqlite::params;

use super::Store;

const AUTO_TITLES_KEY: &str = "auto_titles";

impl Store {
    pub fn auto_titles_enabled(&self) -> Result<bool, String> {
        Ok(self.get_setting(AUTO_TITLES_KEY)?.as_deref() == Some("1"))
    }

    pub fn set_auto_titles(&self, enabled: bool) -> Result<(), String> {
        self.set_setting(AUTO_TITLES_KEY, if enabled { "1" } else { "0" })
    }

    /// Sets the title only while it is still `from`, so a rename the user
    /// made in the meantime wins. A deleted transcription is not an error:
    /// the user may delete it while the model is still working.
    pub fn replace_title(&self, id: i64, from: &str, to: &str) -> Result<bool, String> {
        let affected = self
            .conn
            .execute(
                "UPDATE transcriptions SET title = ?1 WHERE id = ?2 AND title = ?3",
                params![to, id, from],
            )
            .map_err(|e| format!("Failed to replace title: {}", e))?;
        Ok(affected == 1)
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

    #[test]
    fn auto_titles_are_off_by_default() {
        let (store, _f) = create_temp_store();
        assert!(!store.auto_titles_enabled().unwrap());
    }

    #[test]
    fn auto_titles_setting_round_trips() {
        let (store, _f) = create_temp_store();
        store.set_auto_titles(true).unwrap();
        assert!(store.auto_titles_enabled().unwrap());
        store.set_auto_titles(false).unwrap();
        assert!(!store.auto_titles_enabled().unwrap());
    }

    #[test]
    fn replace_title_changes_a_matching_title() {
        let (store, _f) = create_temp_store();
        let id = store.insert_partial("Reunião 10/12", "pt").unwrap();
        assert!(store
            .replace_title(id, "Reunião 10/12", "Orçamento de março")
            .unwrap());
        assert_eq!(store.get(id).unwrap().title, "Orçamento de março");
    }

    #[test]
    fn replace_title_leaves_a_renamed_title() {
        let (store, _f) = create_temp_store();
        let id = store.insert_partial("Reunião 10/12", "pt").unwrap();
        store.update_title(id, "Meu título").unwrap();
        assert!(!store
            .replace_title(id, "Reunião 10/12", "Orçamento de março")
            .unwrap());
        assert_eq!(store.get(id).unwrap().title, "Meu título");
    }

    #[test]
    fn replace_title_of_a_missing_transcription_changes_nothing() {
        let (store, _f) = create_temp_store();
        assert!(!store.replace_title(999, "a", "b").unwrap());
    }
}
