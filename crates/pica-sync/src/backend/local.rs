//! Local directory / external SSD / mounted NAS storage backend.

use std::fs;
use std::path::PathBuf;

use super::{SyncBackend, sanitize_key};
use crate::error::{SyncError, SyncResult};

/// Content-addressed backup repository stored in a local directory or mounted volume.
#[derive(Clone, Debug)]
pub struct LocalDirBackend {
    root: PathBuf,
}

impl LocalDirBackend {
    /// Opens or prepares a local directory repository at `root`.
    pub fn new(root: PathBuf) -> SyncResult<Self> {
        if root.as_os_str().is_empty() {
            return Err(SyncError::InvalidConfig(
                "local backup directory path cannot be empty".into(),
            ));
        }
        Ok(Self { root })
    }

    fn resolve(&self, key: &str) -> SyncResult<PathBuf> {
        let clean = sanitize_key(key)?;
        Ok(self.root.join(clean))
    }
}

impl SyncBackend for LocalDirBackend {
    fn put_object(&self, key: &str, bytes: &[u8]) -> SyncResult<()> {
        let target = self.resolve(key)?;
        crate::atomic::write_atomic_synced(&target, bytes)
    }

    fn get_object(&self, key: &str) -> SyncResult<Option<Vec<u8>>> {
        let target = self.resolve(key)?;
        match fs::read(&target) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(SyncError::io(target, err)),
        }
    }

    fn head_object(&self, key: &str) -> SyncResult<bool> {
        let target = self.resolve(key)?;
        match fs::metadata(&target) {
            Ok(meta) => Ok(meta.is_file()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(SyncError::io(target, err)),
        }
    }

    fn list_prefix(&self, prefix: &str) -> SyncResult<Vec<String>> {
        Ok(self
            .list_prefix_with_sizes(prefix)?
            .into_iter()
            .map(|(k, _)| k)
            .collect())
    }

    fn list_prefix_with_sizes(&self, prefix: &str) -> SyncResult<Vec<(String, u64)>> {
        crate::engine_helpers::list_local_prefix_with_sizes(&self.root, prefix)
    }

    fn delete_object(&self, key: &str) -> SyncResult<()> {
        let target = self.resolve(key)?;
        match fs::remove_file(&target) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(SyncError::io(target, err)),
        }
    }

    fn test_connection(&self) -> SyncResult<()> {
        fs::create_dir_all(&self.root).map_err(|e| SyncError::io(&self.root, e))?;
        let probe = self.root.join(".pica-write-probe");
        fs::write(&probe, b"ok").map_err(|e| SyncError::io(&probe, e))?;
        let _ = fs::remove_file(&probe);
        Ok(())
    }
}
