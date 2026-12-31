//! Range-only metadata about Agent transactions that actually committed.

use std::ops::Range;

use pica_buffer::{BufferOffset, Revision, TextEdit, TransactionOrigin};
use pica_editor::DocumentChange;
use pica_workspace::{DocumentId, WorkspacePath};

use crate::error::ToolFailure;

/// The before and after coordinates (and exact mutated slice text) of one edit
/// in a committed Agent transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEditRange {
    /// The replaced range in the transaction's pre-edit coordinates.
    pub before: Range<BufferOffset>,
    /// The inserted range after every edit in the same transaction was applied.
    /// This is empty for a deletion and marks the deletion's position.
    pub after: Range<BufferOffset>,
    /// Exact pre-edit UTF-8 text replaced by this edit (empty for pure insertions).
    pub before_text: String,
    /// Exact post-edit UTF-8 text inserted by this edit (empty for pure deletions).
    pub after_text: String,
}

/// One open-document transaction committed by an Agent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentChange {
    /// The shared open document that changed.
    pub document: DocumentId,
    /// Its workspace path after the operation (relevant to renames).
    pub path: WorkspacePath,
    /// The document revision immediately after this transaction.
    pub revision: Revision,
    /// The actual transaction origin, including the client display name.
    pub origin: TransactionOrigin,
    /// Exact range & diff slice metadata for every non-noop edit, in transaction order.
    pub edits: Vec<AgentEditRange>,
    /// Whether the committed revision was saved to disk immediately.
    pub saved: bool,
    /// Whether this edit was applied in-memory-only awaiting inline Accept/Discard review.
    pub in_memory_only: bool,
    /// Whether the target buffer already had unsaved user edits before this Agent transaction.
    pub was_dirty_before: bool,
    /// A visible post-commit save failure. The transaction remains in memory.
    pub save_error: Option<String>,
}

impl AgentChange {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn committed_with_saved(
        document: DocumentId,
        path: WorkspacePath,
        change: &DocumentChange,
        edits: &[TextEdit],
        before_slices: Vec<String>,
        in_memory_only: bool,
        saved: bool,
        was_dirty_before: bool,
        save_error: Option<String>,
    ) -> Self {
        Self {
            document,
            path,
            revision: change.revision,
            origin: change.origin.clone(),
            edits: edit_ranges(edits, before_slices),
            saved,
            in_memory_only,
            was_dirty_before,
            save_error,
        }
    }

    pub(crate) fn renamed(
        document: DocumentId,
        path: WorkspacePath,
        revision: Revision,
        origin: TransactionOrigin,
        edits: &[TextEdit],
        before_slices: Vec<String>,
        save_error: Option<String>,
    ) -> Self {
        Self {
            document,
            path,
            revision,
            origin,
            edits: edit_ranges(edits, before_slices),
            saved: save_error.is_none(),
            in_memory_only: false,
            was_dirty_before: false,
            save_error,
        }
    }

    /// The originating client name, or `None` for a non-Agent origin.
    #[must_use]
    pub fn client(&self) -> Option<&str> {
        match &self.origin {
            TransactionOrigin::Agent { client } => Some(client),
            TransactionOrigin::User | TransactionOrigin::Plugin { .. } => None,
        }
    }
}

/// Computes pre- and post-transaction coordinates for a sorted, non-overlapping
/// edit batch.
pub(crate) fn edit_ranges(edits: &[TextEdit], before_slices: Vec<String>) -> Vec<AgentEditRange> {
    let mut delta: isize = 0;
    let mut out = Vec::with_capacity(edits.len());
    for (idx, edit) in edits.iter().enumerate() {
        let before = edit.range.clone();
        let before_text = before_slices.get(idx).cloned().unwrap_or_default();
        let after_start = shift(before.start, delta);
        let after_end = BufferOffset::new(after_start.get().saturating_add(edit.replacement.len()));
        let removed = before.end.get().saturating_sub(before.start.get()) as isize;
        let inserted = edit.replacement.len() as isize;
        delta += inserted - removed;
        if before.start == before.end && edit.replacement.is_empty() {
            continue;
        }
        out.push(AgentEditRange {
            before,
            after: after_start..after_end,
            before_text,
            after_text: edit.replacement.clone(),
        });
    }
    out
}

fn shift(offset: BufferOffset, delta: isize) -> BufferOffset {
    let shifted = (offset.get() as isize + delta).max(0) as usize;
    BufferOffset::new(shifted)
}

pub(crate) fn save_error(failure: Option<&ToolFailure>) -> Option<String> {
    failure.map(|f| format!("{}: {}", f.code, f.message))
}
