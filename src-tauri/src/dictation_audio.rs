//! The WAV an in-app dictation writes while it runs. It exists to survive a
//! crash or a failed transcription, so it is deleted once the final text is
//! saved, or together with its transcription.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use crate::db::store::Store;

const PREFIX: &str = "dictation_";
const EXTENSION: &str = ".wav";

pub fn path_for(data_dir: &Path, started_at_ms: u128) -> PathBuf {
    data_dir.join(format!("{PREFIX}{started_at_ms}{EXTENSION}"))
}

/// Audio of a dictation that has no transcription row yet. Dropping it
/// deletes the file, so a dictation that fails to start leaves none behind.
pub struct UnclaimedAudio(Option<PathBuf>);

impl UnclaimedAudio {
    pub fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    /// Hands the file over to the transcription `id`.
    pub fn claim(mut self, store: &Store, id: i64) -> Result<(), String> {
        if let Some(path) = &self.0 {
            store.set_audio_path(id, &path.to_string_lossy())?;
        }
        self.0 = None;
        Ok(())
    }
}

impl Drop for UnclaimedAudio {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            remove(path);
        }
    }
}

/// Deletes the audio of a dictation whose final text is saved. The path stays
/// stored when the file could not be deleted, so deleting the dictation later
/// tries again.
pub fn discard(store: &Store, id: i64) {
    let result = store.get(id).and_then(|t| match t.audio_path {
        Some(path) if remove(Path::new(&path)) => store.clear_audio_path(id),
        _ => Ok(()),
    });
    if let Err(e) = result {
        log::warn!("dictation id={}: audio not discarded: {}", id, e);
    }
}

/// Deletes a transcription and the audio it still has, if any. The row goes
/// first: a file that outlives it is picked up by `remove_orphans`.
pub fn delete_transcription(store: &Store, id: i64) -> Result<(), String> {
    let audio_path = store.get(id)?.audio_path;
    store.delete(id)?;
    if let Some(path) = audio_path {
        remove(Path::new(&path));
    }
    Ok(())
}

/// Deletes the dictation audio in `data_dir` that no transcription names and
/// returns how many files went. Only safe before a dictation can start.
pub fn remove_orphans(store: &Store, data_dir: &Path) -> Result<usize, String> {
    // By name, so a moved data folder does not turn every file into an orphan.
    let kept: HashSet<OsString> = store
        .audio_paths()?
        .iter()
        .filter_map(|path| Path::new(path).file_name().map(OsString::from))
        .collect();
    let entries = std::fs::read_dir(data_dir)
        .map_err(|e| format!("Failed to list the data folder: {}", e))?;
    Ok(entries
        .flatten()
        .filter(|entry| is_dictation_audio(&entry.file_name().to_string_lossy()))
        .filter(|entry| !kept.contains(&entry.file_name()))
        .filter(|entry| remove(&entry.path()))
        .count())
}

fn is_dictation_audio(file_name: &str) -> bool {
    file_name
        .strip_prefix(PREFIX)
        .and_then(|rest| rest.strip_suffix(EXTENSION))
        .is_some_and(|ms| !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit()))
}

/// True when the file is gone, whether or not it was there before.
fn remove(path: &Path) -> bool {
    match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(e) => {
            log::warn!("failed to delete dictation audio {:?}: {}", path, e);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_dir_with_store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(&dir.path().join("martin.db")).unwrap();
        (dir, store)
    }

    fn dictation(store: &Store, dir: &Path, started_at_ms: u128) -> (i64, PathBuf) {
        let path = path_for(dir, started_at_ms);
        std::fs::write(&path, b"audio").unwrap();
        let id = store.insert_partial("Ditado", "pt").unwrap();
        UnclaimedAudio::new(path.clone()).claim(store, id).unwrap();
        (id, path)
    }

    #[test]
    fn audio_of_a_dictation_that_never_started_is_deleted() {
        let (dir, _store) = data_dir_with_store();
        let path = path_for(dir.path(), 1);
        std::fs::write(&path, b"audio").unwrap();

        drop(UnclaimedAudio::new(path.clone()));

        assert!(!path.exists());
    }

    #[test]
    fn claimed_audio_stays_and_is_linked_to_its_row() {
        let (dir, store) = data_dir_with_store();

        let (id, path) = dictation(&store, dir.path(), 1);

        assert!(path.exists());
        assert_eq!(store.get(id).unwrap().audio_path.as_deref(), path.to_str());
    }

    #[test]
    fn discard_deletes_the_file_and_forgets_its_path() {
        let (dir, store) = data_dir_with_store();
        let (id, path) = dictation(&store, dir.path(), 1);

        discard(&store, id);

        assert!(!path.exists());
        assert_eq!(store.get(id).unwrap().audio_path, None);
    }

    #[test]
    fn discard_keeps_the_path_of_a_file_it_could_not_delete() {
        let (dir, store) = data_dir_with_store();
        let id = store.insert_partial("Ditado", "pt").unwrap();
        // remove_file refuses a directory, whatever user runs the tests.
        let undeletable = path_for(dir.path(), 1);
        std::fs::create_dir(&undeletable).unwrap();
        store
            .set_audio_path(id, &undeletable.to_string_lossy())
            .unwrap();

        discard(&store, id);

        assert!(store.get(id).unwrap().audio_path.is_some());
    }

    #[test]
    fn deleting_a_dictation_deletes_its_audio() {
        let (dir, store) = data_dir_with_store();
        let (id, path) = dictation(&store, dir.path(), 1);

        delete_transcription(&store, id).unwrap();

        assert!(store.get(id).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn a_missing_file_does_not_block_the_deletion() {
        let (dir, store) = data_dir_with_store();
        let (id, path) = dictation(&store, dir.path(), 1);
        std::fs::remove_file(path).unwrap();

        assert_eq!(delete_transcription(&store, id), Ok(()));
        assert!(store.get(id).is_err());
    }

    #[test]
    fn a_transcription_without_audio_is_deleted() {
        let (_dir, store) = data_dir_with_store();
        let id = store.save("Reunião", "Olá.", "pt", 1.0).unwrap();

        assert_eq!(delete_transcription(&store, id), Ok(()));
        assert!(store.get(id).is_err());
    }

    #[test]
    fn only_dictation_audio_without_a_row_is_an_orphan() {
        let (dir, store) = data_dir_with_store();
        let (_, kept) = dictation(&store, dir.path(), 1);
        let orphan = path_for(dir.path(), 2);
        let others = ["recording_3.wav", "dictation_notes.wav", "dictation_4.txt"]
            .map(|name| dir.path().join(name));
        for path in others.iter().chain([&orphan]) {
            std::fs::write(path, b"audio").unwrap();
        }

        assert_eq!(remove_orphans(&store, dir.path()), Ok(1));

        assert!(!orphan.exists());
        assert!(kept.exists());
        assert!(others.iter().all(|path| path.exists()));
    }

    #[test]
    fn audio_is_not_an_orphan_after_the_data_folder_moved() {
        let (dir, store) = data_dir_with_store();
        let (id, path) = dictation(&store, dir.path(), 1);
        store
            .set_audio_path(id, "/old/home/martin/dictation_1.wav")
            .unwrap();

        assert_eq!(remove_orphans(&store, dir.path()), Ok(0));
        assert!(path.exists());
    }
}
