//! The document gate: the one way a tool or resource reaches a document.
//!
//! Every doc tool goes through [`DocGate::open`] (or [`DocGate::open_expecting`]
//! for writes), enforcing workspace sandboxing, disk reconciliation, and
//! optimistic revision checking.

use std::sync::Arc;

use pica_buffer::TextEdit;
use pica_editor::DocumentSession;
use pica_export::{BundledEnvironment, ExportEnvironment};
use pica_markdown::DiagnosticSet;
use pica_workspace::{DiskState, DocumentId, WorkspacePath, WorkspaceSession};

use crate::cache::DocumentCache;
use crate::error::{ErrorCode, ToolFailure};
use crate::proposal::ProposalAction;
use crate::revision::{RevisionLedger, RevisionToken};

/// What a tool may use to reach documents.
pub(crate) struct DocGate<'a> {
    pub(crate) workspace: &'a mut WorkspaceSession,
    pub(crate) ledger: &'a mut RevisionLedger,
    pub(crate) cache: &'a mut DocumentCache,
    /// Lazily initialized bundled export runtime used only by `doc_export`.
    export: &'a mut Option<Arc<dyn ExportEnvironment>>,
}

impl<'a> DocGate<'a> {
    pub(crate) fn new(
        workspace: &'a mut WorkspaceSession,
        ledger: &'a mut RevisionLedger,
        cache: &'a mut DocumentCache,
        export: &'a mut Option<Arc<dyn ExportEnvironment>>,
    ) -> Self {
        Self {
            workspace,
            ledger,
            cache,
            export,
        }
    }

    /// Lazily initializes and returns the export environment for `doc_export`.
    pub(crate) fn export_environment(&mut self) -> Arc<dyn ExportEnvironment> {
        Arc::clone(
            self.export
                .get_or_insert_with(|| Arc::new(BundledEnvironment::installed())),
        )
    }
}

/// A document that passed the gate.
#[derive(Debug)]
pub(crate) struct Opened {
    /// The resolved path.
    pub(crate) path: WorkspacePath,
    /// The open document.
    pub(crate) id: DocumentId,
    /// Its current revision token.
    pub(crate) revision: RevisionToken,
}

impl DocGate<'_> {
    /// Opens the Markdown document at `input`, enforcing sandbox and disk reconciliation.
    pub(crate) fn open(&mut self, input: &str) -> Result<Opened, ToolFailure> {
        let path = self.workspace.resolve(input)?;
        if !path.is_markdown() {
            return Err(ToolFailure::new(
                ErrorCode::InvalidPath,
                format!("not a Markdown file (.md, .markdown): {path}"),
            ));
        }
        if !self.workspace.is_listed(&path)? {
            return Err(not_found(&path));
        }
        let open_count_before = self.workspace.open_documents().count();
        let already_open_by_path = self.workspace.find_open(&path).is_some();
        let opened = self.workspace.open_document(&path)?;
        let freshly_opened =
            !already_open_by_path && self.workspace.open_documents().count() > open_count_before;
        // Skip `reconcile_with_disk` when the document was just opened fresh
        // from disk microseconds earlier, eliminating redundant stat/canonicalize
        // syscalls while still reconciling already-open docs and symlink/hardlink aliases.
        let id = if freshly_opened {
            self.cache.track(opened);
            opened
        } else {
            match self.workspace.reconcile_with_disk(opened)? {
                DiskState::Unchanged => opened,
                DiskState::Reloaded(fresh) => {
                    self.cache.replace(opened, fresh);
                    fresh
                }
                DiskState::Diverged => {
                    return Err(ToolFailure::new(
                        ErrorCode::DiskConflict,
                        format!(
                            "{path} changed on disk while the editor holds unsaved changes; \
                             the user has to resolve this first"
                        ),
                    ));
                }
            }
        };
        self.cache.touch(id);
        let revision = self.current_token(id)?;
        Ok(Opened { path, id, revision })
    }

    /// Opens `input` and verifies that its current revision token matches `expected`.
    pub(crate) fn open_expecting(
        &mut self,
        input: &str,
        expected: RevisionToken,
    ) -> Result<Opened, ToolFailure> {
        let opened = self.open(input)?;
        if opened.revision == expected {
            return Ok(opened);
        }
        Err(revision_conflict(opened.revision))
    }

    /// The session behind an id the gate returned.
    pub(crate) fn session(&self, id: DocumentId) -> Result<&DocumentSession, ToolFailure> {
        self.workspace.document(id).ok_or_else(missing_document)
    }

    /// Structural, semantic, embedded-language, resource and configured lint diagnostics.
    pub(crate) fn diagnostics(&self, id: DocumentId) -> Result<DiagnosticSet, ToolFailure> {
        self.session(id)?;
        Ok(self.workspace.diagnostics_with_resources(id))
    }

    /// Validates `edits` against `opened`'s current text and builds a `ProposalAction::Edits`.
    pub(crate) fn edits_action(
        &self,
        opened: &Opened,
        edits: Vec<TextEdit>,
    ) -> Result<ProposalAction, ToolFailure> {
        self.session(opened.id)?.text().validate_edits(&edits)?;
        Ok(ProposalAction::Edits {
            path: opened.path.clone(),
            base_revision: opened.revision,
            edits,
        })
    }

    /// Checks that a Markdown file may be created at, or renamed to, `path`.
    pub(crate) fn check_new_target(&self, path: &WorkspacePath) -> Result<(), ToolFailure> {
        if !path.is_markdown() {
            return Err(ToolFailure::new(
                ErrorCode::InvalidArgument,
                format!("only Markdown paths (.md, .markdown) are allowed: {path}"),
            ));
        }
        if !self.workspace.is_listed(path)? {
            return Err(ToolFailure::new(
                ErrorCode::InvalidPath,
                format!("{path} is hidden or ignored by the workspace and cannot be used"),
            ));
        }
        Ok(())
    }

    /// Checks that `path`, the source of a rename, is a listed Markdown file.
    pub(crate) fn check_existing_source(&self, path: &WorkspacePath) -> Result<(), ToolFailure> {
        if !path.is_markdown() {
            return Err(ToolFailure::new(
                ErrorCode::InvalidArgument,
                format!("only Markdown paths (.md, .markdown) are allowed: {path}"),
            ));
        }
        if !self.workspace.is_listed(path)? {
            return Err(not_found(path));
        }
        Ok(())
    }

    fn current_token(&mut self, id: DocumentId) -> Result<RevisionToken, ToolFailure> {
        let revision = self.session(id)?.revision();
        Ok(self.ledger.token(id, revision))
    }
}

fn not_found(path: &WorkspacePath) -> ToolFailure {
    ToolFailure::new(ErrorCode::NotFound, format!("not found: {path}"))
}

/// The failure of a stale `expected_revision`.
pub(crate) fn revision_conflict(current: RevisionToken) -> ToolFailure {
    ToolFailure::new(
        ErrorCode::RevisionConflict,
        "the document changed since expected_revision; re-read it and retry",
    )
    .with("current_revision", current.get())
}

/// The failure of a document id that no longer resolves.
pub(crate) fn missing_document() -> ToolFailure {
    ToolFailure::new(ErrorCode::Internal, "an open document vanished")
}
