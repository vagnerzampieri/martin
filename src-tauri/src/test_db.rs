use std::path::{Path, PathBuf};

use tempfile::TempDir;

/// A database path in a folder of its own. SQLite writes `-wal` and `-shm`
/// files beside the database; deleting only the database would leave them
/// behind after every test.
pub struct TempDb {
    _dir: TempDir,
    path: PathBuf,
}

impl TempDb {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("failed to create temp dir");
        let path = dir.path().join("martin.db");
        Self { _dir: dir, path }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}
