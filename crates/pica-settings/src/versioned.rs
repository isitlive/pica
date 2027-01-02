//! Reading a versioned TOML state file without ever damaging a newer or corrupt one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// What a state file at the expected schema version holds, or why it is not
/// usable.
pub(crate) enum Versioned {
    /// No file exists at `path` yet; safe to create on save.
    Missing,
    /// The text of a readable valid TOML file at the expected version (or omitting `version`).
    Current(String),
    /// A readable valid TOML file from an older schema version (`found < version`).
    Older(String),
    /// A file written by a newer Pica: it must be left alone.
    Newer,
    /// An existing file that is unreadable or contains invalid TOML: must never be overwritten.
    Corrupt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FileStamp {
    modified: Option<SystemTime>,
    len: u64,
    #[cfg(unix)]
    dev: u64,
    #[cfg(unix)]
    ino: u64,
}

impl FileStamp {
    fn from_metadata(meta: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            Self {
                modified: meta.modified().ok(),
                len: meta.len(),
                dev: meta.dev(),
                ino: meta.ino(),
            }
        }
        #[cfg(not(unix))]
        {
            Self {
                modified: meta.modified().ok(),
                len: meta.len(),
            }
        }
    }
}

const MAX_CACHE_ENTRIES: usize = 128;

fn status_cache() -> &'static Mutex<HashMap<PathBuf, (FileStamp, bool)>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, (FileStamp, bool)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Returns `true` when the top-level TOML header explicitly declares
/// `version = <expected>` before any `[table]` section.
pub(crate) fn has_explicit_version(input: &str, expected: u32) -> bool {
    let trimmed_bom = input.strip_prefix('\u{feff}').unwrap_or(input);
    for raw_line in trimmed_bom.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            return false;
        }
        if let Some(rest) = line.strip_prefix("version") {
            let after_key = rest.trim_start();
            if let Some(after_eq) = after_key.strip_prefix('=') {
                let raw_val = after_eq.split('#').next().unwrap_or("").trim();
                return raw_val.parse::<u32>() == Ok(expected);
            }
        }
    }
    false
}

/// Checks cached writability for `path` via a single `stat` syscall.
///
/// - `Some(true)`: file is missing or its `(mtime, len[, dev, ino])` matches a
///   previously validated/written file.
/// - `Some(false)`: file is unreadable or matches a previously seen corrupt/newer file.
/// - `None`: cache miss (file unseen or modified externally since last load/save).
pub(crate) fn cached_writable(path: &Path) -> Option<bool> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Some(true),
        Err(_) => return Some(false),
    };
    let stamp = FileStamp::from_metadata(&meta);
    let guard = status_cache().lock().ok()?;
    guard
        .get(path)
        .and_then(|&(cached_stamp, writable)| (cached_stamp == stamp).then_some(writable))
}

/// Records the current on-disk `(mtime, len[, dev, ino])` status of `path`.
pub(crate) fn record_file_status(path: &Path, writable: bool) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    let stamp = FileStamp::from_metadata(&meta);
    if let Ok(mut guard) = status_cache().lock() {
        if guard.len() >= MAX_CACHE_ENTRIES && !guard.contains_key(path) {
            guard.clear();
        }
        guard.insert(path.to_path_buf(), (stamp, writable));
    }
}

/// Classifies already-read TOML text against `version`.
pub(crate) fn classify_versioned(input: String, version: u32) -> Versioned {
    let Ok(table) = toml::from_str::<toml::Table>(&input) else {
        return Versioned::Corrupt;
    };
    match table.get("version") {
        None => Versioned::Current(input),
        Some(value) => match value.as_integer() {
            Some(found) if found > i64::from(version) => Versioned::Newer,
            Some(found) if found < i64::from(version) => Versioned::Older(input),
            Some(_) => Versioned::Current(input),
            None => Versioned::Corrupt,
        },
    }
}

/// Reads `path` and classifies it against `version`.
pub(crate) fn read_versioned(path: &Path, version: u32) -> Versioned {
    let input = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Versioned::Missing,
        Err(_) => return Versioned::Corrupt,
    };
    classify_versioned(input, version)
}
