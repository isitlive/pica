//! Crash-safe atomic file replacement and corrupt-file immunity helpers for `pica-sync`.

use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::Path;

use serde::de::DeserializeOwned;

use crate::error::{SyncError, SyncResult};

/// Atomically writes `bytes` to `target` via a unique sibling temp file,
/// `sync_all` (`fsync`), and atomic replace (cleaning up the temp file on failure).
pub(crate) fn write_atomic_synced(target: &Path, bytes: &[u8]) -> SyncResult<()> {
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| SyncError::io(parent, e))?;
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("pica-sync");
    let prefix = format!(".{name}.pica-tmp-");
    let mut temp = tempfile::Builder::new()
        .prefix(&prefix)
        .tempfile_in(parent)
        .map_err(|e| SyncError::io(parent, e))?;
    temp.as_file_mut()
        .write_all(bytes)
        .map_err(|e| SyncError::io(temp.path(), e))?;
    temp.as_file()
        .sync_all()
        .map_err(|e| SyncError::io(temp.path(), e))?;
    persist_replace(temp, target)?;
    #[cfg(unix)]
    if let Ok(dir) = fs::File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

#[cfg(not(windows))]
fn persist_replace(temp: tempfile::NamedTempFile, target: &Path) -> SyncResult<()> {
    temp.persist(target)
        .map(|_| ())
        .map_err(|e| SyncError::io(target, e.error))
}

#[cfg(windows)]
fn persist_replace(mut temp: tempfile::NamedTempFile, target: &Path) -> SyncResult<()> {
    for delay_ms in [5_u64, 10, 20, 40, 80] {
        match temp.persist(target) {
            Ok(_) => return Ok(()),
            Err(err)
                if err.error.kind() == ErrorKind::PermissionDenied
                    || matches!(err.error.raw_os_error(), Some(5 | 32)) =>
            {
                temp = err.file;
                std::thread::sleep(std::time::Duration::from_millis(delay_ms));
            }
            Err(err) => return Err(SyncError::io(target, err.error)),
        }
    }
    temp.persist(target)
        .map(|_| ())
        .map_err(|e| SyncError::io(target, e.error))
}

/// Returns `true` when `path` already exists on disk but cannot be read or
/// deserialized as `T`. Callers must refuse to silently overwrite such files.
pub(crate) fn is_corrupt_json_file<T: DeserializeOwned>(path: &Path) -> bool {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<T>(&bytes).is_err(),
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        Err(_) => true,
    }
}
