use std::path::Path;

use sha2::{Digest as _, Sha256};

use super::PluginSecurityError;

/// Computes the lowercase hex FIPS 180-4 SHA-256 digest of `data`.
#[must_use]
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256_bytes(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Computes raw 32-byte FIPS 180-4 SHA-256 digest of `data`.
#[must_use]
pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Computes a deterministic SHA-256 digest over a plugin bundle's relative file
/// paths and contents. Any edit, rename, addition, or deletion changes the hash.
#[must_use]
pub fn hash_plugin_bundle(files: &[(&str, &[u8])]) -> String {
    let mut sorted: Vec<(&str, &[u8])> = files.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(b.0));

    let mut framed = Vec::new();
    framed.extend_from_slice(b"pica-plugin-bundle-v1\0");
    for (rel_path, content) in sorted {
        framed.extend_from_slice(&(rel_path.len() as u64).to_le_bytes());
        framed.extend_from_slice(rel_path.as_bytes());
        framed.push(0);
        framed.extend_from_slice(&(content.len() as u64).to_le_bytes());
        framed.extend_from_slice(content);
    }
    sha256_hex(&framed)
}

/// Walks a plugin directory deterministically, rejects symlinks escaping `root`,
/// and returns its bundle SHA-256 content hash.
///
/// # Errors
///
/// Returns [`PluginSecurityError::Store`] on IO failure or symlink escape.
pub fn hash_plugin_dir(root: &Path) -> Result<String, PluginSecurityError> {
    let canonical_root = std::fs::canonicalize(root).map_err(|err| {
        PluginSecurityError::Store(format!("canonicalize {}: {err}", root.display()))
    })?;
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    collect_bundle_files(&canonical_root, &canonical_root, &mut entries)?;
    let refs: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(path, bytes)| (path.as_str(), bytes.as_slice()))
        .collect();
    Ok(hash_plugin_bundle(&refs))
}

fn collect_bundle_files(
    canonical_root: &Path,
    dir: &Path,
    out: &mut Vec<(String, Vec<u8>)>,
) -> Result<(), PluginSecurityError> {
    let mut paths = Vec::new();
    let read_dir = std::fs::read_dir(dir)
        .map_err(|err| PluginSecurityError::Store(format!("read_dir {}: {err}", dir.display())))?;
    for entry in read_dir {
        let entry = entry.map_err(|err| {
            PluginSecurityError::Store(format!("dir entry in {}: {err}", dir.display()))
        })?;
        paths.push(entry.path());
    }
    paths.sort();

    for path in paths {
        let canonical = std::fs::canonicalize(&path).map_err(|err| {
            PluginSecurityError::Store(format!("canonicalize {}: {err}", path.display()))
        })?;
        if !canonical.starts_with(canonical_root) {
            return Err(PluginSecurityError::Store(format!(
                "plugin bundle file '{}' escapes plugin root",
                path.display()
            )));
        }
        if canonical.is_dir() {
            collect_bundle_files(canonical_root, &canonical, out)?;
        } else if canonical.is_file() {
            let rel = canonical
                .strip_prefix(canonical_root)
                .map_err(|err| PluginSecurityError::Store(err.to_string()))?;
            let rel_posix = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = std::fs::read(&canonical).map_err(|err| {
                PluginSecurityError::Store(format!("read {}: {err}", canonical.display()))
            })?;
            out.push((rel_posix, bytes));
        }
    }
    Ok(())
}
