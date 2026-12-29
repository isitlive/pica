//! Per-window workspace sidecar coordinator bridging `pica_workspace::SidecarStore`
//! into desktop table/block presentation overlays and per-line bookmarks.
//!
//! Enforces C-1..C-4 (zero `.md` byte mutation), single-file zero-pollution
//! (strictly disabled outside [`WindowSessionMode::Workspace`]), and Invariant
//! C-9 (background disk reloads use [`TaskSlot`] with zero sync `Waker` in `poll`).

use crate::async_slot::{TaskSlot, WakerSlot};
use crate::workbench_host::WindowSessionMode;
use pica_buffer::{BufferOffset, Revision};
use pica_editor::DocumentSession;
use pica_workspace::{
    BlockPresentation, BookmarkRecord, CellMerge, DocumentId, DocumentPresentationRecord,
    FoldBlockKind, PresentationIndex, PruneStalePresentationReport, ResolvedDocumentPresentation,
    SidecarError, SidecarStore, SidecarWorkspaceMode, TablePresentation, sha1_hex,
};
use rune::Waker;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;
use std::path::Path;

pub(crate) const TABLE_COL_WIDTH_MIN: f32 = 64.0;
pub(crate) const TABLE_COL_WIDTH_MAX: f32 = 720.0;

#[derive(Clone, Copy)]
pub(crate) struct SidecarDocRef<'a> {
    pub doc_id: DocumentId,
    pub doc_rel: &'a str,
    pub doc: &'a DocumentSession,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TableOverlayOp {
    SetWidth { col: usize, width: Option<f32> },
    ToggleNowrap { col: usize },
    AddMerge(CellMerge),
    UnmergeCell { row: usize, col: usize },
    Reset,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TableOverlayLookup<'a> {
    pub table_key: &'a str,
    pub presentation: Option<&'a TablePresentation>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FoldOverlayLookup<'a> {
    pub fold_key: &'a str,
    pub presentation: Option<&'a BlockPresentation>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ResolvedOverlays {
    pub presentation: ResolvedDocumentPresentation,
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveDocSidecar {
    pub doc_id: DocumentId,
    pub doc_rel: String,
    pub revision: Revision,
    raw_presentation: DocumentPresentationRecord,
    index: PresentationIndex,
    pub resolved: ResolvedOverlays,
    pub tables_sig: u64,
    pub blocks_sig: u64,
    pub bookmarks: Vec<pica_workspace::ResolvedBookmark>,
    pub bookmarks_sig: u64,
    pub presentation_error: Option<String>,
}

impl ActiveDocSidecar {
    #[must_use]
    pub(crate) fn table_for_range(
        &self,
        r: &Range<BufferOffset>,
    ) -> Option<TableOverlayLookup<'_>> {
        let table_key = self.index.table_key(r.start.get()..r.end.get())?;
        Some(TableOverlayLookup {
            table_key,
            presentation: self
                .resolved
                .presentation
                .table(table_key)
                .map(|x| &x.presentation),
        })
    }

    #[must_use]
    pub(crate) fn fold_for_range(
        &self,
        r: &Range<BufferOffset>,
        kinds: &[FoldBlockKind],
    ) -> Option<FoldOverlayLookup<'_>> {
        let fold_key = self.index.fold_key(r.start.get()..r.end.get(), kinds)?;
        Some(FoldOverlayLookup {
            fold_key,
            presentation: self
                .resolved
                .presentation
                .block(fold_key)
                .map(|x| &x.presentation),
        })
    }

    fn refresh(&mut self, doc: &DocumentSession) {
        self.index.update(doc.syntax(), &doc.text().reader());
        self.resolved.presentation = self.index.resolve(&self.raw_presentation);
        self.bookmarks =
            pica_workspace::resolve_bookmarks(&self.raw_presentation.live_bookmarks(), doc.text());
        self.bookmarks_sig = crate::bookmarks::bookmarks_signature(&self.bookmarks);
        (self.tables_sig, self.blocks_sig) = hash_sidecar_sigs(&self.resolved.presentation);
        self.revision = doc.revision();
    }
}

struct DiskDocSidecar {
    doc_rel: String,
    presentation: Result<DocumentPresentationRecord, String>,
}

/// Per-window workspace sidecar coordinator.
pub(crate) struct SidecarHost {
    store: Option<SidecarStore>,
    active: Option<ActiveDocSidecar>,
    disk_dirty: bool,
    waker: WakerSlot,
    reload_slot: TaskSlot<DiskDocSidecar>,
}

impl SidecarHost {
    #[must_use]
    pub(crate) fn new(root: &Path, mode: &WindowSessionMode, isolated: bool) -> Self {
        let waker = WakerSlot::new();
        let reload_slot = TaskSlot::with_waker(waker.clone());
        let store = mode
            .is_workspace()
            .then(|| {
                SidecarStore::open_in_mode(
                    Some(root),
                    desktop_device_id(root, isolated),
                    SidecarWorkspaceMode::Workspace,
                )
                .ok()
            })
            .flatten();
        Self {
            store,
            active: None,
            disk_dirty: false,
            waker,
            reload_slot,
        }
    }

    pub(crate) fn install_waker(&mut self, waker: Waker) {
        self.waker.install(waker);
    }

    #[must_use]
    pub(crate) const fn has_store(&self) -> bool {
        self.store.is_some()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) const fn is_enabled(&self) -> bool {
        self.store.is_some()
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) const fn is_settled(&self) -> bool {
        !self.reload_slot.is_running()
    }

    pub(crate) fn mark_disk_dirty(&mut self) {
        if self.store.is_some() {
            self.disk_dirty = true;
        }
    }

    #[must_use]
    pub(crate) fn for_document(&self, doc_id: DocumentId) -> Option<&ActiveDocSidecar> {
        self.active.as_ref().filter(|c| c.doc_id == doc_id)
    }

    #[must_use]
    pub(crate) fn active(&self) -> Option<&ActiveDocSidecar> {
        self.active.as_ref()
    }

    /// Reconciles active-doc cache and drains async reloads without sync `Waker` (C-9).
    pub(crate) fn poll(&mut self, target: Option<SidecarDocRef<'_>>, prefer_sync: bool) -> bool {
        let mut changed = false;
        if let Some(disk) = self.reload_slot.poll()
            && let Some(t) = target
            && disk.doc_rel == t.doc_rel
        {
            self.install_resolved(t, disk);
            changed = true;
        }
        let (Some(_), Some(t)) = (self.store.as_ref(), target) else {
            if self.active.take().is_some() {
                self.reload_slot.cancel();
                return true;
            }
            return changed;
        };

        let switched = self
            .active
            .as_ref()
            .is_none_or(|c| c.doc_id != t.doc_id || c.doc_rel != t.doc_rel);
        if switched {
            return self.reload_now(t).is_ok() || self.active.take().is_some() || changed;
        }

        if self.disk_dirty {
            self.disk_dirty = false;
            if prefer_sync {
                return self.reload_now(t).is_ok() || changed;
            } else if let Some(store) = self.store.as_ref() {
                let store_clone = store.clone();
                let rel_owned = t.doc_rel.to_owned();
                let _ = self.reload_slot.start("pica-sidecar-reload", move || {
                    load_disk_sidecar(&store_clone, &rel_owned)
                });
            }
        }

        if let Some(active) = &mut self.active
            && active.revision != t.doc.revision()
        {
            active.refresh(t.doc);
            changed = true;
        }
        changed
    }

    pub(crate) fn reload_now(&mut self, target: SidecarDocRef<'_>) -> Result<(), SidecarError> {
        let store = self
            .store
            .as_ref()
            .ok_or(SidecarError::SingleFileModeDisallowed)?;
        self.disk_dirty = false;
        self.reload_slot.cancel();
        let disk = load_disk_sidecar(store, target.doc_rel);
        self.install_resolved(target, disk);
        Ok(())
    }

    /// Prunes mismatched table/fold sidecar keys after an external disk `.md` reload.
    pub(crate) fn on_external_md_reloaded(
        &mut self,
        target: SidecarDocRef<'_>,
    ) -> Option<PruneStalePresentationReport> {
        let store = self.store.as_mut()?;
        let report = store
            .prune_stale_presentation_in_tree(
                target.doc_rel,
                target.doc.syntax(),
                &target.doc.text().reader(),
            )
            .ok();
        let _ = self.reload_now(target);
        report
    }

    /// Applies one display-only table presentation overlay mutation without mutating `.md`.
    pub(crate) fn apply_table_op(
        &mut self,
        target: SidecarDocRef<'_>,
        table_key: &str,
        column_count: usize,
        row_count: usize,
        op: TableOverlayOp,
    ) -> Result<(), SidecarError> {
        if matches!(op, TableOverlayOp::Reset) {
            return self.write_and_reload(target, |s| {
                s.delete_table_presentation(target.doc_rel, table_key)
                    .map(|_| ())
            });
        }
        self.write_and_reload(target, |s| {
            let mut p = s
                .get_table_presentation(target.doc_rel, table_key)?
                .unwrap_or_default();
            match op {
                TableOverlayOp::SetWidth { col, width } if col < column_count => {
                    if p.widths.len() < column_count {
                        p.widths.resize(column_count, None);
                    }
                    p.widths[col] = width
                        .filter(|w| w.is_finite() && *w > 0.0)
                        .map(|w| w.clamp(TABLE_COL_WIDTH_MIN, TABLE_COL_WIDTH_MAX).round());
                }
                TableOverlayOp::ToggleNowrap { col } if col < column_count => {
                    if p.nowrap.len() < column_count {
                        p.nowrap.resize(column_count, false);
                    }
                    p.nowrap[col] = !p.nowrap[col];
                }
                TableOverlayOp::AddMerge(m)
                    if m.row_span > 0
                        && m.col_span > 0
                        && (m.row_span > 1 || m.col_span > 1)
                        && m.row
                            .checked_add(m.row_span)
                            .is_some_and(|end| end <= row_count)
                        && m.col
                            .checked_add(m.col_span)
                            .is_some_and(|end| end <= column_count) =>
                {
                    p.merges.retain(|e| !merges_overlap(e, &m));
                    p.merges.push(m);
                }
                TableOverlayOp::UnmergeCell { row, col } => {
                    p.merges.retain(|m| !merge_covers(m, row, col));
                }
                _ => return Ok(()),
            }
            let sanitized = p.sanitized_for_columns(column_count);
            if sanitized.is_empty() {
                s.delete_table_presentation(target.doc_rel, table_key)
                    .map(|_| ())
            } else {
                s.set_table_presentation(target.doc_rel, table_key, sanitized)
                    .map(|_| ())
            }
        })
    }

    /// Persists code-wrap and/or fold overlay flags for `fold_key` without mutating `.md`.
    pub(crate) fn set_block_overlay(
        &mut self,
        target: SidecarDocRef<'_>,
        fold_key: &str,
        code_wrap: Option<bool>,
        folded: Option<bool>,
    ) -> Result<(), SidecarError> {
        self.write_and_reload(target, |s| {
            let mut p = s
                .get_block_presentation(target.doc_rel, fold_key)?
                .unwrap_or_default();
            if let Some(w) = code_wrap {
                p.code_wrap = Some(w);
            }
            if let Some(f) = folded {
                p.folded = Some(f);
            }
            if p.is_empty() {
                s.delete_block_presentation(target.doc_rel, fold_key)
                    .map(|_| ())
            } else {
                s.set_block_presentation(target.doc_rel, fold_key, p)
                    .map(|_| ())
            }
        })
    }

    fn write_and_reload<T>(
        &mut self,
        target: SidecarDocRef<'_>,
        op: impl FnOnce(&mut SidecarStore) -> Result<T, SidecarError>,
    ) -> Result<T, SidecarError> {
        let store = self
            .store
            .as_mut()
            .ok_or(SidecarError::SingleFileModeDisallowed)?;
        let out = op(store).inspect_err(|_| {
            self.disk_dirty = true;
        })?;
        self.reload_now(target)?;
        Ok(out)
    }

    fn install_resolved(&mut self, target: SidecarDocRef<'_>, disk: DiskDocSidecar) {
        let mut current = self
            .active
            .take()
            .filter(|prev| prev.doc_id == target.doc_id && prev.doc_rel == target.doc_rel)
            .unwrap_or_else(|| ActiveDocSidecar {
                doc_id: target.doc_id,
                doc_rel: disk.doc_rel,
                revision: target.doc.revision(),
                raw_presentation: DocumentPresentationRecord::default(),
                index: PresentationIndex::default(),
                resolved: ResolvedOverlays {
                    presentation: ResolvedDocumentPresentation::default(),
                },
                tables_sig: 0,
                blocks_sig: 0,
                bookmarks: Vec::new(),
                bookmarks_sig: 0,
                presentation_error: None,
            });
        current.presentation_error = match disk.presentation {
            Ok(record) => {
                current.raw_presentation = record;
                None
            }
            Err(reason) => Some(reason),
        };
        current.refresh(target.doc);
        self.active = Some(current);
    }
}

#[must_use]
pub(crate) fn merge_covers(merge: &CellMerge, row: usize, col: usize) -> bool {
    row >= merge.row
        && row < merge.row.saturating_add(merge.row_span)
        && col >= merge.col
        && col < merge.col.saturating_add(merge.col_span)
}

fn load_disk_sidecar(store: &SidecarStore, doc_rel: &str) -> DiskDocSidecar {
    DiskDocSidecar {
        doc_rel: doc_rel.to_owned(),
        presentation: store
            .get_document_presentation(doc_rel)
            .map_err(|e| e.to_string()),
    }
}

fn desktop_device_id(root: &Path, isolated: bool) -> String {
    if let Ok(raw) = std::env::var("PICA_DEVICE_ID") {
        let t = raw.trim();
        if !t.is_empty()
            && t.len() <= 64
            && t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return t.to_owned();
        }
    }
    if isolated || cfg!(test) {
        return "pica-desktop".to_owned();
    }
    let host = std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .unwrap_or_default();
    let clean: String = host
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(24)
        .collect();
    let prefix = if clean.is_empty() { "local" } else { &clean };
    format!(
        "desktop-{prefix}-{}",
        &sha1_hex(root.to_string_lossy().as_bytes())[..10]
    )
}

fn merges_overlap(a: &CellMerge, b: &CellMerge) -> bool {
    a.row < b.row.saturating_add(b.row_span)
        && b.row < a.row.saturating_add(a.row_span)
        && a.col < b.col.saturating_add(b.col_span)
        && b.col < a.col.saturating_add(a.col_span)
}

fn hash_sidecar_sigs(pres: &pica_workspace::ResolvedDocumentPresentation) -> (u64, u64) {
    let (mut th, mut bh) = (DefaultHasher::new(), DefaultHasher::new());
    for t in &pres.tables {
        t.fingerprint.table_key.hash(&mut th);
        for w in &t.presentation.widths {
            w.map(f32::to_bits).hash(&mut th);
        }
        t.presentation.nowrap.hash(&mut th);
        for m in &t.presentation.merges {
            (m.row, m.col, m.row_span, m.col_span).hash(&mut th);
        }
    }
    for b in &pres.blocks {
        (
            &b.fingerprint.fold_key,
            b.presentation.code_wrap,
            b.presentation.folded,
        )
            .hash(&mut bh);
    }
    (th.finish(), bh.finish())
}

// ── bookmarks.rs ─────────────────────────────────────────────────────────────────
// Per-line reading bookmark persistence methods on [`SidecarHost`].

impl SidecarHost {
    /// Persists a line bookmark for `target` in `.pica-meta` without mutating `.md`.
    pub(crate) fn set_bookmark(
        &mut self,
        target: SidecarDocRef<'_>,
        bookmark: BookmarkRecord,
    ) -> Result<(), SidecarError> {
        self.write_and_reload(target, |s| {
            s.set_bookmark(target.doc_rel, bookmark).map(|_| ())
        })
    }

    /// Tombstones a line bookmark by ID in `.pica-meta`.
    pub(crate) fn delete_bookmark(
        &mut self,
        target: SidecarDocRef<'_>,
        bookmark_id: &str,
    ) -> Result<(), SidecarError> {
        self.write_and_reload(target, |s| {
            s.delete_bookmark(target.doc_rel, bookmark_id).map(|_| ())
        })
    }

    /// Tombstones all live bookmarks for `target` in `.pica-meta`.
    pub(crate) fn clear_bookmarks(
        &mut self,
        target: SidecarDocRef<'_>,
    ) -> Result<usize, SidecarError> {
        self.write_and_reload(target, |s| s.clear_bookmarks(target.doc_rel))
    }
}
