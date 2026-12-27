use std::sync::Arc;

use pica_buffer::{Revision, TextEdit, Transaction, TransactionOrigin, UndoPolicy};

use super::telemetry::PluginHostError;

/// Read-only snapshot of a document passed to background plugins.
///
/// Plugins never receive a mutable handle or hold any main-thread lock.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentSnapshot {
    /// Workspace-relative or logical document path.
    pub path: String,
    /// Exact buffer revision from which `text` was captured.
    pub revision: Revision,
    /// Immutable UTF-8 text snapshot shared across worker invocations.
    pub text: Arc<str>,
    /// Optional document title or frontmatter title.
    pub title: Option<String>,
}

impl DocumentSnapshot {
    /// Constructs a new read-only snapshot from any string-like text.
    #[must_use]
    pub fn new(path: impl Into<String>, revision: Revision, text: impl Into<Arc<str>>) -> Self {
        Self {
            path: path.into(),
            revision,
            text: text.into(),
            title: None,
        }
    }
}

/// Structured edit proposal produced by a Layer 1 plugin against a snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginEditProposal {
    /// Originating plugin identifier.
    pub plugin_id: String,
    /// Snapshot revision the edits were computed against.
    pub base_revision: Revision,
    /// Short user-facing description of the proposed edit.
    pub summary: String,
    /// Non-overlapping edits in pre-edit byte coordinates.
    pub edits: Vec<TextEdit>,
}

impl PluginEditProposal {
    /// Checks whether the proposal still matches the document's live revision.
    ///
    /// # Errors
    ///
    /// Returns [`PluginHostError::StaleRevision`] when the document moved on
    /// while the background plugin was running.
    pub fn validate_revision(&self, current: Revision) -> Result<(), PluginHostError> {
        if self.base_revision != current {
            return Err(PluginHostError::StaleRevision {
                plugin_id: self.plugin_id.clone(),
                expected: self.base_revision,
                actual: current,
            });
        }
        Ok(())
    }

    /// Converts this proposal into an atomic [`Transaction`] attributed to
    /// [`TransactionOrigin::Plugin`].
    #[must_use]
    pub fn into_transaction(&self) -> Transaction {
        Transaction::new(self.edits.clone())
            .with_undo_policy(UndoPolicy::Boundary)
            .with_origin(TransactionOrigin::Plugin {
                plugin_id: self.plugin_id.clone(),
            })
    }
}
