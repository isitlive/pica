//! Source and bytecode loader for external `rune-psychoscript` plugins.

use std::path::Path;

use rune_psychoscript::Sources;

/// Validates and loads `Sources` from a plugin directory, attaching optional
/// `.psbc` bytecode if present on disk.
pub(crate) fn load_plugin_sources(
    root_dir: &Path,
    entry_rel: &str,
    bytecode_path: Option<&Path>,
) -> Result<Sources, String> {
    let mut sources = Sources::from_dir(root_dir)
        .map_err(|err| {
            format!(
                "failed reading plugin sources {}: {err}",
                root_dir.display()
            )
        })?
        .entry(entry_rel);
    if let Some(psbc) = bytecode_path
        && let Ok(bytes) = std::fs::read(psbc)
    {
        sources.insert_psbc(entry_rel, bytes);
    }
    Ok(sources)
}
