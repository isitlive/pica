//! Thread-safe content-hash deduplicating media staging store for portable batch exports.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use pica_workspace::AssetProvenance;

use crate::error::ExportError;
use crate::markdown_bundle::{resolve_public_media_url, stage_hashed_media, validate_assets_dir};
use crate::pandoc::CancelToken;

use super::links::relative_output_href;
use super::{BatchExportRequest, BatchMediaLayout};

/// Content-addressed staging store shared across worker threads in one batch run.
pub(super) struct SharedBatchMedia<'a> {
    workspace_root: &'a Path,
    stage_root: &'a Path,
    layout: BatchMediaLayout,
    assets_dir_clean: String,
    split_by_kind: bool,
    media_base_url: Option<&'a str>,
    public_url_profile: Option<&'a str>,
    ledger_by_rel: &'a BTreeMap<String, AssetProvenance>,
    staged_cache: Mutex<HashMap<(String, PathBuf), Option<String>>>,
    copied_files: Mutex<HashSet<String>>,
    preserved_files: Mutex<HashSet<String>>,
}

impl<'a> SharedBatchMedia<'a> {
    pub(super) fn new(
        req: &'a BatchExportRequest,
        workspace_root: &'a Path,
        stage_root: &'a Path,
        ledger_by_rel: &'a BTreeMap<String, AssetProvenance>,
    ) -> Result<Self, ExportError> {
        let raw_dir = match &req.media_layout {
            BatchMediaLayout::SharedAssetsDir { dir } | BatchMediaLayout::PerNoteAssets { dir } => {
                dir.as_str()
            }
        };
        let assets_dir_clean = validate_assets_dir(raw_dir)?;
        Ok(Self {
            workspace_root,
            stage_root,
            layout: req.media_layout.clone(),
            assets_dir_clean,
            split_by_kind: req.split_media_by_kind,
            media_base_url: req.media_base_url.as_deref(),
            public_url_profile: req.public_url_profile.as_deref(),
            ledger_by_rel,
            staged_cache: Mutex::default(),
            copied_files: Mutex::default(),
            preserved_files: Mutex::default(),
        })
    }

    pub(super) fn newly_copied_count(&self) -> usize {
        self.copied_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    pub(super) fn record_external_asset(&self, rel: &str) {
        self.copied_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(rel.to_owned());
    }

    pub(super) fn preserve_existing_asset(
        &self,
        output_dir: &Path,
        asset_rel: &str,
    ) -> Result<(), ExportError> {
        let mut guard = self
            .preserved_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !guard.insert(asset_rel.to_owned()) {
            return Ok(());
        }
        let src = output_dir.join(asset_rel);
        let dst = self.stage_root.join(asset_rel);
        if dst.is_file() {
            return Ok(());
        }
        if let Some(parent) = dst.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| ExportError::io("creating staged asset directory", e))?;
        }
        std::fs::copy(&src, &dst)
            .map_err(|e| ExportError::io("preserving incremental asset", e))?;
        Ok(())
    }

    /// Stages `real` media file and returns `(batch_relative_asset_path, link_url)`
    /// for a note written at `note_output_rel`. Returns `None` when `real` is not
    /// a recognized media file or exceeds its kind's size budget.
    pub(super) fn stage_media(
        &self,
        real: &Path,
        note_output_rel: &str,
        cancel: &CancelToken,
    ) -> Result<Option<(String, String)>, ExportError> {
        let note_dir_rel = note_output_rel.rsplit_once('/').map_or("", |(dir, _)| dir);
        let base_rel = match &self.layout {
            BatchMediaLayout::SharedAssetsDir { .. } => String::new(),
            BatchMediaLayout::PerNoteAssets { .. } => note_dir_rel.to_owned(),
        };
        let cache_key = (base_rel.clone(), real.to_path_buf());
        if let Some(cached) = self
            .staged_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&cache_key)
            .cloned()
        {
            return Ok(cached.map(|asset_rel| {
                let url = self.format_link_url(real, note_output_rel, &asset_rel);
                (asset_rel, url)
            }));
        }

        let Some((asset_rel, _)) = stage_hashed_media(
            real,
            self.stage_root,
            &base_rel,
            &self.assets_dir_clean,
            self.split_by_kind,
            ".pica-batch-media-",
            &|| cancel.is_cancelled(),
        )?
        else {
            self.staged_cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(cache_key, None);
            return Ok(None);
        };

        self.copied_files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(asset_rel.clone());
        self.staged_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(cache_key, Some(asset_rel.clone()));
        let url = self.format_link_url(real, note_output_rel, &asset_rel);
        Ok(Some((asset_rel, url)))
    }

    fn format_link_url(&self, real: &Path, note_output_rel: &str, asset_rel: &str) -> String {
        resolve_public_media_url(
            real,
            self.workspace_root,
            asset_rel,
            self.media_base_url,
            self.public_url_profile,
            |ws_rel_str| {
                let profile = self.public_url_profile?;
                self.ledger_by_rel
                    .get(ws_rel_str)
                    .and_then(|prov| prov.public_urls.get(profile))
                    .cloned()
            },
        )
        .unwrap_or_else(|| relative_output_href(note_output_rel, asset_rel, true))
    }
}
