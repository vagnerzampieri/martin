//! Whether the recording screen shows the live transcription preview.

use super::Store;

const LIVE_PREVIEW_KEY: &str = "live_preview";

impl Store {
    pub fn live_preview_enabled(&self) -> Result<bool, String> {
        Ok(self.get_setting(LIVE_PREVIEW_KEY)?.as_deref() == Some("1"))
    }

    pub fn set_live_preview(&self, enabled: bool) -> Result<(), String> {
        self.set_setting(LIVE_PREVIEW_KEY, if enabled { "1" } else { "0" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_db::TempDb;

    fn create_temp_store() -> (Store, TempDb) {
        let temp_file = TempDb::new();
        let store = Store::new(temp_file.path()).expect("Failed to create store");
        (store, temp_file)
    }

    #[test]
    fn live_preview_is_off_by_default() {
        let (store, _f) = create_temp_store();
        assert!(!store.live_preview_enabled().unwrap());
    }

    #[test]
    fn live_preview_setting_round_trips() {
        let (store, _f) = create_temp_store();
        store.set_live_preview(true).unwrap();
        assert!(store.live_preview_enabled().unwrap());
        store.set_live_preview(false).unwrap();
        assert!(!store.live_preview_enabled().unwrap());
    }
}
