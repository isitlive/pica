//! Layer 0 declarative TOML extension pack discovery, toggle, and memory
//! reclamation.
//!
//! Packs and standalone `action.toml` manifests are discovered from:
//! 1. User packs: `<config_dir>/packs/`
//! 2. Workspace packs: `<workspace>/.pica-packs/` (overrides user pack on ID collision)
//!
//! Externally discovered packs default to `enabled = false` until explicitly
//! enabled by the user.

use std::path::{Path, PathBuf};
use std::time::Instant;

use pica_settings::PluginSettings;

pub use pica_settings::packs::{
    ACTION_MANIFEST_FILE, ActionContext, ActionManifest, DiscoveredPack,
    LAYER0_ALLOWED_PERMISSIONS, PACK_ACTION_DEFAULT_TIMEOUT_MS, PACK_ACTION_MAX_ARGV,
    PACK_ACTION_MAX_ENV, PACK_ACTION_MAX_TIMEOUT_MS, PACK_ACTION_MIN_TIMEOUT_MS,
    PACK_ALLOWED_EXPORT_FORMATS, PACK_MANIFEST_FILE, PACK_MAX_ACTIONS, PACK_MAX_FILE_BYTES,
    PACK_MAX_PER_DIR, PackAction, PackDiscoveryResult, PackError, PackExportPreset, PackLoadIssue,
    PackManifest, PackSnippet, PackSource, PackTemplate, PackThemeOverride, WhenPredicate,
    WorkspaceMode, discover_pack_manifests, ensure_contained_pack_path, user_packs_dir,
    validate_action_argv, workspace_packs_dir,
};

/// Summary returned by [`PackRegistry::reload`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackLoadReport {
    /// Number of valid packs discovered.
    pub loaded: usize,
    /// Rejected pack files with reasons.
    pub rejected: Vec<PackLoadIssue>,
    /// Total wall-clock load time across all scanned packs in milliseconds.
    pub total_load_ms: f64,
    /// Total estimated memory held by enabled packs in bytes.
    pub total_memory_bytes: usize,
}

/// One discovered Layer 0 declarative pack in [`PackRegistry`].
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedPack {
    /// Stable pack identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Version string.
    pub version: String,
    /// User-facing description.
    pub description: String,
    /// Layer tier (`0`).
    pub layer: u8,
    /// Declared Layer 0 permissions.
    pub permissions: Vec<String>,
    /// Origin directory category.
    pub source: PackSource,
    /// Canonical path to the `pica-pack.toml` / `action.toml` file (or synthetic path).
    pub path: PathBuf,
    /// Whether the pack is currently active.
    pub enabled: bool,
    /// Measured load and validation duration in milliseconds.
    pub load_ms: f64,
    /// Estimated resident memory in bytes (`0` when disabled and unloaded).
    pub memory_bytes: usize,
    /// Number of theme/style override blocks when loaded.
    pub has_theme: bool,
    /// Number of snippets declared by this pack.
    pub snippet_count: usize,
    /// Number of templates declared by this pack.
    pub template_count: usize,
    /// Number of export presets declared by this pack.
    pub export_preset_count: usize,
    /// Number of external CLI actions declared by this pack.
    pub action_count: usize,
    /// Active parsed payload (`None` when disabled to release memory immediately).
    manifest: Option<PackManifest>,
}

impl LoadedPack {
    /// Returns the parsed manifest when this pack is enabled and loaded.
    #[must_use]
    pub fn manifest(&self) -> Option<&PackManifest> {
        self.manifest.as_ref()
    }
}

/// UI-framework-free manager for Layer 0 declarative extension pack discovery and toggling.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackRegistry {
    packs: Vec<LoadedPack>,
    issues: Vec<PackLoadIssue>,
}

impl PackRegistry {
    /// Creates an empty Layer 0 pack registry.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            packs: Vec::new(),
            issues: Vec::new(),
        }
    }

    /// Scans user (`<config_dir>/packs/`) and workspace (`<workspace>/.pica-packs/`)
    /// directories via [`discover_pack_manifests`].
    ///
    /// Externally discovered packs default to `enabled = false` until explicitly
    /// enabled in `plugins` (`<pack.id> = true`).
    pub fn reload(
        &mut self,
        config_dir: Option<&Path>,
        workspace_root: Option<&Path>,
        plugins: &PluginSettings,
    ) -> PackLoadReport {
        let total_start = Instant::now();
        let discovery = discover_pack_manifests(config_dir, workspace_root);
        let mut packs = Vec::with_capacity(discovery.packs.len());
        for item in discovery.packs {
            let enabled = plugins.explicit_enabled(&item.manifest.id).unwrap_or(false);
            packs.push(build_loaded_pack(
                item.manifest,
                item.source,
                item.path,
                enabled,
                item.load_ms,
            ));
        }

        self.packs = packs;
        self.issues = discovery.issues.clone();

        let total_memory_bytes = self.total_memory_bytes();
        PackLoadReport {
            loaded: self.packs.len(),
            rejected: discovery.issues,
            total_load_ms: total_start.elapsed().as_secs_f64() * 1000.0,
            total_memory_bytes,
        }
    }

    /// Registers a validated pack manifest directly in memory (for tests and previews).
    pub fn register_in_memory(
        &mut self,
        manifest: PackManifest,
        source: PackSource,
        path: PathBuf,
        enabled: bool,
    ) {
        let loaded = build_loaded_pack(manifest, source, path, enabled, 0.05);
        if let Some(existing) = self.packs.iter_mut().find(|p| p.id == loaded.id) {
            *existing = loaded;
        } else {
            self.packs.push(loaded);
            self.packs.sort_by(|a, b| a.id.cmp(&b.id));
        }
    }

    /// Enables or disables a discovered pack immediately.
    ///
    /// Disabling drops the parsed [`PackManifest`] payload and sets
    /// `memory_bytes = 0` immediately. Re-enabling reloads the manifest from
    /// disk so edits take effect without restarting Pica.
    ///
    /// # Errors
    ///
    /// Returns [`PackError`] if re-enabling fails to re-read or re-validate the
    /// manifest file on disk.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<bool, PackError> {
        let Some(pack) = self.packs.iter_mut().find(|p| p.id == id) else {
            return Ok(false);
        };
        if !enabled {
            pack.enabled = false;
            pack.manifest = None;
            pack.memory_bytes = 0;
            return Ok(true);
        }
        pack.enabled = true;
        if pack.manifest.is_none() && pack.path.is_file() {
            let start = Instant::now();
            let mut manifest = PackManifest::load_pack_or_action_file(&pack.path)?;
            for action in &mut manifest.actions {
                action.enabled = true;
            }
            pack.load_ms = start.elapsed().as_secs_f64() * 1000.0;
            pack.memory_bytes = manifest.estimated_memory_bytes();
            pack.has_theme = manifest.theme.as_ref().is_some_and(|t| !t.is_empty());
            pack.snippet_count = manifest.snippets.len();
            pack.template_count = manifest.templates.len();
            pack.export_preset_count = manifest.export_presets.len();
            pack.action_count = manifest.actions.len();
            pack.manifest = Some(manifest);
        } else if let Some(manifest) = &mut pack.manifest {
            for action in &mut manifest.actions {
                action.enabled = true;
            }
            pack.memory_bytes = manifest.estimated_memory_bytes();
        }
        Ok(true)
    }

    /// All discovered packs in deterministic ID order.
    #[must_use]
    pub fn packs(&self) -> &[LoadedPack] {
        &self.packs
    }

    /// Looks up one discovered pack by its stable ID.
    #[must_use]
    pub fn pack(&self, id: &str) -> Option<&LoadedPack> {
        self.packs.iter().find(|p| p.id == id)
    }

    /// Non-fatal validation or path errors from the latest [`Self::reload`].
    #[must_use]
    pub fn issues(&self) -> &[PackLoadIssue] {
        &self.issues
    }

    /// Total estimated resident memory in bytes across all enabled packs.
    #[must_use]
    pub fn total_memory_bytes(&self) -> usize {
        self.packs.iter().map(|p| p.memory_bytes).sum()
    }
}

fn build_loaded_pack(
    mut manifest: PackManifest,
    source: PackSource,
    path: PathBuf,
    enabled: bool,
    load_ms: f64,
) -> LoadedPack {
    for action in &mut manifest.actions {
        action.enabled = enabled;
    }
    let memory_bytes = if enabled {
        manifest.estimated_memory_bytes()
    } else {
        0
    };
    let has_theme = manifest.theme.as_ref().is_some_and(|t| !t.is_empty());
    let snippet_count = manifest.snippets.len();
    let template_count = manifest.templates.len();
    let export_preset_count = manifest.export_presets.len();
    let action_count = manifest.actions.len();
    LoadedPack {
        id: manifest.id.clone(),
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        description: manifest.description.clone(),
        layer: manifest.layer,
        permissions: manifest.permissions.clone(),
        source,
        path,
        enabled,
        load_ms,
        memory_bytes,
        has_theme,
        snippet_count,
        template_count,
        export_preset_count,
        action_count,
        manifest: enabled.then_some(manifest),
    }
}

#[cfg(test)]
#[path = "plugin_packs_tests.rs"]
mod tests;
