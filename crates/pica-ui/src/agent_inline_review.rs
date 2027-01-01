//! Live Optimistic Apply + Inline Changeset Review store (#730).
//!
//! Routine Agent text edits in `review` mode commit directly into the canonical
//! in-memory [`DocumentSession`] (`Rope` + lossless CST + single Undo stack) and
//! register tracked hunks here without touching disk until accepted.
//!
//! Each hunk tracks its live UTF-8 range through [`DocumentSession::track`],
//! automatically shifting across subsequent Agent or human edits, coalesces
//! overlapping re-edits from the same Agent into one logical diff, and supports:
//! - One-click per-hunk `采纳` / `放弃` directly inside the editor canvas,
//! - One-click per-file and global `全部采纳` / `全部放弃` in the bottom drawer,
//! - Cross-file `Prev ↑` / `Next ↓` navigation.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use pica_agent::AgentChange;
use pica_buffer::{
    BufferOffset, TextEdit, TextSource as _, Timestamp, Transaction, TransactionOrigin, UndoPolicy,
};
use pica_editor::{DocumentSession, TrackId};
use pica_workbench::review_engine::AgentAttribution;
use pica_workspace::{DocumentId, WorkspacePath, WorkspaceSession};

/// One live, tracked Agent edit hunk inside an open [`DocumentSession`].
#[derive(Clone, Debug)]
struct InlineChangeHunk {
    id: u64,
    document: DocumentId,
    path: WorkspacePath,
    client: String,
    track: TrackId,
    /// Last known live UTF-8 byte range, kept synchronized on every Agent and
    /// user edit so multi-hunk coalescing recovers exact pre-edit spans (#599 G3).
    last_range: Range<BufferOffset>,
    before_text: String,
    after_text: String,
    revision: pica_buffer::Revision,
}

/// Immutable per-frame snapshot of one pending inline Agent hunk for rendering,
/// IPC queries (`ui_changes_list`), and tests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineHunkSnapshot {
    pub id: u64,
    pub document: DocumentId,
    pub path: WorkspacePath,
    pub client: String,
    /// Current mapped UTF-8 byte range inside the live `Rope`.
    pub range: Range<BufferOffset>,
    /// Original pre-Agent UTF-8 text replaced by this hunk.
    pub before_text: String,
    /// Post-Agent UTF-8 text currently in the document.
    pub after_text: String,
    /// Whether this edit is newer than the last successful save.
    pub unsaved_in_memory: bool,
}

/// Aggregated multi-file summary of pending inline Agent hunks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InlineReviewSummary {
    pub total_hunks: usize,
    pub total_files: usize,
    pub active_doc_hunks: usize,
    pub clients: Vec<String>,
    pub files: Vec<(DocumentId, WorkspacePath, usize)>,
}

/// Presentation style for pending inline Agent diffs inside the editor canvas.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum InlineDiffViewMode {
    /// Editorial word/CJK-level inline track-changes comparison with the live editable block.
    Inline,
    /// Clean final prose preview framed inside an unmistakable highlight border (default).
    #[default]
    Clean,
}

/// One token run in a word/CJK-level editorial diff.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DiffOp {
    Equal(String),
    Delete(String),
    Insert(String),
}

pub(crate) use block_diff::diff_editorial_tokens;

/// Target address cycled by the editor review bar's `↑` / `↓` controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ReviewNavTarget {
    /// One tracked inline Agent diff hunk (`agent-hunk-card-*`).
    Hunk(u64),
    /// One pending file-level operation (`Create` / `Rename` / `Export`).
    ProposalFile(u64),
}

/// Concrete document location returned by [`InlineReviewStore::navigate`].
#[derive(Clone, Debug)]
pub(crate) struct ReviewNavDestination {
    pub target: ReviewNavTarget,
    /// Open `DocumentId` when the target file is already loaded (`None` for unopened or new files).
    pub document: Option<DocumentId>,
    pub path: WorkspacePath,
    pub range: Range<BufferOffset>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct InsertedRangesCacheKey {
    pub(super) doc_id: DocumentId,
    pub(super) revision: u64,
    pub(super) generation: u64,
    pub(super) view_mode: InlineDiffViewMode,
}

/// Process-wide store of active inline Agent changesets across all open documents.
#[derive(Debug, Default)]
pub(crate) struct InlineReviewStore {
    next_id: u64,
    generation: u64,
    active_hunk_id: Option<u64>,
    active_proposal_target: Option<ReviewNavTarget>,
    nav_cursor_visited: bool,
    view_mode: InlineDiffViewMode,
    /// Temporary hold-to-peek original prose mode from the floating review dock.
    peek_original: bool,
    view_prefs: block_diff::ReviewViewPrefs,
    hunks: Vec<InlineChangeHunk>,
    /// Derived per-`(doc, rev, gen, mode)` cache for `inserted_buffer_ranges` (#599 L3).
    inserted_ranges_cache: RefCell<HashMap<InsertedRangesCacheKey, Vec<Range<BufferOffset>>>>,
    /// Documents that had at least one `in_memory_only` Agent edit kept or pending
    /// and should be persisted when the user confirms Accept / Accept All.
    docs_pending_save: HashSet<DocumentId>,
    /// Documents that already had unsaved user draft edits (or received manual user
    /// edits while hunks were pending), so reverting Agent hunks never force-saves
    /// the user's unsaved hand-written draft when autosave is off.
    docs_had_user_draft: HashSet<DocumentId>,
    /// Any disk-conflict or I/O errors encountered when persisting resolved documents,
    /// drained by the workbench host so conflicts are surfaced rather than swallowed.
    pending_save_errors: Vec<(DocumentId, pica_workspace::WorkspaceError)>,
}

impl InlineReviewStore {
    /// Active inline diff comparison style (`Clean` or `Inline`).
    #[must_use]
    pub(crate) const fn view_mode(&self) -> InlineDiffViewMode {
        self.view_mode
    }

    /// Whether the user is currently holding "Hold for original" in the review dock.
    #[must_use]
    pub(crate) const fn is_peeking_original(&self) -> bool {
        self.peek_original
    }

    /// Toggles hold-to-peek original prose mode, invalidating block render caches.
    pub(crate) fn set_peek_original(&mut self, active: bool) {
        if self.peek_original != active {
            self.peek_original = active;
            self.generation = self.generation.saturating_add(1);
        }
    }

    /// Compact numeric tag of [`Self::view_mode`] and peek state for [`crate::state::HeightEnvStamp`].
    #[must_use]
    pub(crate) const fn view_mode_tag(&self) -> u8 {
        let base = match self.view_mode {
            InlineDiffViewMode::Inline => 0,
            InlineDiffViewMode::Clean => 2,
        };
        base | if self.peek_original { 0x80 } else { 0 }
    }

    /// Switches how pending inline Agent diffs render in the editor canvas.
    pub(crate) fn set_view_mode(&mut self, mode: InlineDiffViewMode) {
        if self.view_mode != mode {
            self.view_mode = mode;
            self.generation = self.generation.saturating_add(1);
        }
    }

    pub(crate) fn is_source_mode(&self, target: ReviewNavTarget) -> bool {
        self.view_prefs.is_source_mode(target)
    }

    pub(crate) fn toggle_source_mode(&mut self, target: ReviewNavTarget) {
        self.view_prefs.toggle_source_mode(target);
        self.generation = self.generation.saturating_add(1);
    }

    pub(crate) fn is_compare_expanded(&self, target: ReviewNavTarget) -> bool {
        self.view_prefs.is_compare_expanded(target)
    }

    pub(crate) fn toggle_compare_expanded(&mut self, target: ReviewNavTarget) {
        self.view_prefs.toggle_compare_expanded(target);
        self.generation = self.generation.saturating_add(1);
    }

    pub(crate) fn is_overflow_expanded(&self, target: ReviewNavTarget) -> bool {
        self.view_prefs.is_overflow_expanded(target)
    }

    pub(crate) fn toggle_overflow(&mut self, target: ReviewNavTarget) {
        self.view_prefs.toggle_overflow(target);
        self.generation = self.generation.saturating_add(1);
    }

    /// Compact per-card view-preference hash for fine-grained block memoization (#599 L3).
    #[must_use]
    pub(crate) fn target_view_sig(&self, target: ReviewNavTarget) -> u64 {
        self.view_prefs.target_sig(target)
    }

    /// Monotonic generation bumped on every hunk record, accept, or discard.
    #[must_use]
    pub(crate) const fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether `id` has pending in-memory Agent hunks awaiting review.
    #[must_use]
    pub(crate) fn has_pending_for(&self, id: DocumentId) -> bool {
        self.docs_pending_save.contains(&id) || self.hunks.iter().any(|h| h.document == id)
    }

    /// Number of pending inline Agent hunks currently tracked for `id`.
    #[must_use]
    pub(crate) fn pending_count_for(&self, id: DocumentId) -> usize {
        self.hunks.iter().filter(|h| h.document == id).count()
    }

    /// Total number of pending hunks across all files.
    #[must_use]
    pub(crate) fn total_count(&self) -> usize {
        self.hunks.len()
    }

    /// Whether there are any pending inline hunks.
    #[must_use]
    pub(crate) fn has_any_pending(&self) -> bool {
        !self.hunks.is_empty()
    }

    /// Currently focused/navigated hunk ID, if any.
    #[must_use]
    pub(crate) const fn active_hunk_id(&self) -> Option<u64> {
        self.active_hunk_id
    }

    /// Currently focused/navigated staged file operation ID, if any.
    #[must_use]
    pub(crate) const fn active_proposal_id(&self) -> Option<u64> {
        match self.active_proposal_target {
            Some(ReviewNavTarget::ProposalFile(id)) => Some(id),
            _ => None,
        }
    }

    /// Clears navigation focus if a resolved file op was selected.
    pub(crate) fn note_proposal_resolved(&mut self, proposal_id: Option<u64>) {
        let should_clear = match (self.active_proposal_target, proposal_id) {
            (Some(_), None) => true,
            (Some(ReviewNavTarget::ProposalFile(pid)), Some(target)) => pid == target,
            _ => false,
        };
        if should_clear {
            self.active_proposal_target = None;
            self.nav_cursor_visited = false;
        }
        self.view_prefs.clear_proposal(proposal_id);
        self.generation = self.generation.saturating_add(1);
    }

    /// Handles a manual human edit inside `doc_id`:
    /// - Any pending hunk whose tracked range was directly edited by the user
    ///   converges automatically (taken over as normal human prose, `#585 §5.3`).
    /// - Untouched hunks elsewhere in the document stay intact with synced ranges
    ///   and mark `docs_had_user_draft` so reverting them never overwrites user edits.
    pub(crate) fn note_user_edit_in_pane(
        &mut self,
        doc_id: DocumentId,
        doc: Option<&mut DocumentSession>,
        pane_id: Option<pica_editor::PaneId>,
    ) {
        let edited_range = doc
            .as_deref()
            .and_then(|d| Some(d.pane(pane_id?)?.selections().primary().range()));
        self.note_user_edit_inner(doc_id, doc, edited_range);
    }

    /// Drains any post-review disk save errors (such as `WorkspaceError::DiskChanged`)
    /// so the UI host can surface conflict banners and error toasts cleanly.
    pub(crate) fn take_save_errors(&mut self) -> Vec<(DocumentId, pica_workspace::WorkspaceError)> {
        std::mem::take(&mut self.pending_save_errors)
    }

    /// Records every non-noop edit from a committed [`AgentChange`], coalescing
    /// nested or enclosing re-edits from the same Agent on the same document so
    /// repeated rewrites collapse into one clean diff hunk.
    pub(crate) fn record_change(&mut self, workspace: &mut WorkspaceSession, change: &AgentChange) {
        if change.edits.is_empty() {
            return;
        }
        let had_existing_for_doc = self.hunks.iter().any(|h| h.document == change.document);
        if !had_existing_for_doc {
            if change.was_dirty_before {
                self.docs_had_user_draft.insert(change.document);
            } else {
                self.docs_had_user_draft.remove(&change.document);
            }
        } else if change.was_dirty_before && !change.in_memory_only {
            self.docs_had_user_draft.remove(&change.document);
        }
        let Some(doc) = workspace.document_mut(change.document) else {
            return;
        };
        let client_attr = match change.client() {
            Some(raw) => AgentAttribution::from_client(raw),
            None => AgentAttribution::unknown(),
        };
        let client = client_attr.display_name;
        let recorded_any = merge::record_change_coalesced(
            &mut self.hunks,
            &mut self.next_id,
            &mut self.active_hunk_id,
            doc,
            change,
            &client,
        );
        if recorded_any {
            if change.in_memory_only {
                self.docs_pending_save.insert(change.document);
            }
            self.generation = self.generation.saturating_add(1);
            self.inserted_ranges_cache.borrow_mut().clear();
            if self.active_hunk_id.is_none() {
                self.active_hunk_id = self.hunks.first().map(|h| h.id);
            }
            self.nav_cursor_visited = self.active_hunk_id.is_some();
        }
    }

    /// Releases tracks for a document that is being closed or reloaded from disk (#599 G6).
    pub(crate) fn clear_document(&mut self, workspace: &mut WorkspaceSession, doc_id: DocumentId) {
        let before = self.hunks.len();
        let mut remaining = Vec::with_capacity(self.hunks.len());
        for hunk in self.hunks.drain(..) {
            if hunk.document == doc_id {
                if let Some(doc) = workspace.document_mut(doc_id) {
                    doc.untrack(hunk.track);
                }
                if self.active_hunk_id == Some(hunk.id) {
                    self.active_hunk_id = None;
                }
            } else {
                remaining.push(hunk);
            }
        }
        self.hunks = remaining;
        self.docs_pending_save.remove(&doc_id);
        self.docs_had_user_draft.remove(&doc_id);
        self.inserted_ranges_cache
            .borrow_mut()
            .retain(|k, _| k.doc_id != doc_id);
        if self.hunks.len() != before {
            self.generation = self.generation.saturating_add(1);
            if self.active_hunk_id.is_none() {
                self.active_hunk_id = self.hunks.first().map(|h| h.id);
            }
        }
        if !self.has_any_pending() {
            self.peek_original = false;
        }
    }

    /// Returns live mapped hunks for `doc_id` sorted in document offset order.
    #[must_use]
    pub(crate) fn snapshots_for_doc(
        &self,
        doc_id: DocumentId,
        document: &DocumentSession,
    ) -> Vec<InlineHunkSnapshot> {
        let mut out: Vec<InlineHunkSnapshot> = self
            .hunks
            .iter()
            .filter(|h| h.document == doc_id)
            .filter_map(|h| {
                let range = document.tracked(h.track)?.primary().range();
                let after_text = document.text().slice(range.clone()).into_owned();
                Some(InlineHunkSnapshot {
                    id: h.id,
                    document: h.document,
                    path: h.path.clone(),
                    client: h.client.clone(),
                    range,
                    before_text: h.before_text.clone(),
                    after_text,
                    unsaved_in_memory: document.saved_revision() < h.revision,
                })
            })
            .collect();
        out.sort_by_key(|h| (h.range.start, h.range.end, h.id));
        out
    }

    /// Returns all live pending hunks across the workspace, sorted by path then offset.
    #[must_use]
    pub(crate) fn all_snapshots(&self, workspace: &WorkspaceSession) -> Vec<InlineHunkSnapshot> {
        let mut out: Vec<InlineHunkSnapshot> = self
            .hunks
            .iter()
            .filter_map(|h| {
                let doc = workspace.document(h.document)?;
                let range = doc.tracked(h.track)?.primary().range();
                let after_text = doc.text().slice(range.clone()).into_owned();
                Some(InlineHunkSnapshot {
                    id: h.id,
                    document: h.document,
                    path: workspace
                        .document_path(h.document)
                        .cloned()
                        .unwrap_or_else(|| h.path.clone()),
                    client: h.client.clone(),
                    range,
                    before_text: h.before_text.clone(),
                    after_text,
                    unsaved_in_memory: doc.saved_revision() < h.revision,
                })
            })
            .collect();
        out.sort_by(|a, b| {
            a.path
                .as_str()
                .cmp(b.path.as_str())
                .then_with(|| a.range.start.cmp(&b.range.start))
                .then_with(|| a.id.cmp(&b.id))
        });
        out
    }

    /// Builds the compact multi-file summary of pending inline hunks.
    #[must_use]
    pub(crate) fn summary(
        &self,
        workspace: &WorkspaceSession,
        active_doc: Option<DocumentId>,
    ) -> InlineReviewSummary {
        let mut by_doc: BTreeMap<DocumentId, (WorkspacePath, usize)> = BTreeMap::new();
        let mut clients_seen: HashSet<&str> = HashSet::new();
        let mut clients = Vec::new();
        let mut active_doc_hunks = 0_usize;

        for hunk in &self.hunks {
            if workspace.document(hunk.document).is_none() {
                continue;
            }
            if active_doc == Some(hunk.document) {
                active_doc_hunks += 1;
            }
            if clients_seen.insert(hunk.client.as_str()) {
                clients.push(hunk.client.clone());
            }
            let entry = by_doc.entry(hunk.document).or_insert_with(|| {
                let path = workspace
                    .document_path(hunk.document)
                    .cloned()
                    .unwrap_or_else(|| hunk.path.clone());
                (path, 0)
            });
            entry.1 += 1;
        }
        let total_hunks: usize = by_doc.values().map(|(_, count)| *count).sum();
        let mut files: Vec<(DocumentId, WorkspacePath, usize)> = by_doc
            .into_iter()
            .map(|(id, (path, count))| (id, path, count))
            .collect();
        files.sort_by(|a, b| a.1.as_str().cmp(b.1.as_str()));

        InlineReviewSummary {
            total_hunks,
            total_files: files.len(),
            active_doc_hunks,
            clients,
            files,
        }
    }
}

pub(crate) mod adaptive;
pub(crate) mod block_diff;
mod diff_cache;
mod inline_atoms;
mod merge;
mod proposals;
mod resolution;

pub(crate) use adaptive::{AdaptiveDiffStrategy, UnifiedFileChangeEntry, classify_adaptive_diff};
pub(crate) use proposals::{StagedFileProposalDetail, clamp_offset_range, staged_file_proposals};

#[cfg(test)]
#[path = "agent_inline_review/merge_prop_tests.rs"]
mod merge_proptests;

#[cfg(test)]
#[path = "agent_inline_review_tests.rs"]
mod tests;
