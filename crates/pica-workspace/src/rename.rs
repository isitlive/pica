//! CST-based reference edits for file and directory renames.

use crate::atomic::write_atomic;
use crate::error::WorkspaceError;
use crate::index::index_document_with_cancel;
use crate::path::WorkspacePath;
use crate::registry::file_id;
use crate::scan::{ScanCancel, ScanProgress};
use crate::session::{DocumentId, WorkspaceSession, shown};
use crate::snapshot::WorkspaceSnapshot;
use crate::uri::encode_markdown_path;
use pica_buffer::{Revision, Rope, TextEdit, Timestamp, Transaction, TransactionOrigin};
use pica_editor::SessionError;
use std::collections::BTreeSet;

/// The edits needed in one referencing document.
#[derive(Clone, Debug)]
pub struct ReferenceUpdate {
    /// Document path before the rename.
    pub path: WorkspacePath,
    /// Non-overlapping edits in pre-rename buffer coordinates.
    pub edits: Vec<TextEdit>,
    /// Open-document revision captured by the plan.
    pub revision: Option<Revision>,
    pub(crate) id: Option<DocumentId>,
    pub(crate) original_bytes: Option<Vec<u8>>,
    pub(crate) updated_bytes: Vec<u8>,
    original_text: Rope,
}

impl ReferenceUpdate {
    /// The open document and revision captured together in this rename plan.
    #[must_use]
    pub fn document_revision(&self) -> Option<(DocumentId, Revision)> {
        self.id.zip(self.revision)
    }

    /// The exact on-disk baseline for a disk-only document, including its BOM.
    #[must_use]
    pub fn original_disk_bytes(&self) -> Option<&[u8]> {
        self.original_bytes.as_deref()
    }

    /// Exact immutable source text captured with the plan, for both open and
    /// disk-only documents. Cloning the returned rope shares its storage.
    #[must_use]
    pub fn original_text(&self) -> &Rope {
        &self.original_text
    }
}

impl PartialEq for ReferenceUpdate {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.edits == other.edits
            && self.revision == other.revision
            && self.id == other.id
            && self.original_bytes == other.original_bytes
            && self.updated_bytes == other.updated_bytes
            && self.original_text.len() == other.original_text.len()
            && self
                .original_text
                .chunks()
                .flat_map(str::bytes)
                .eq(other.original_text.chunks().flat_map(str::bytes))
    }
}

impl Eq for ReferenceUpdate {}

/// A complete, revision-pinned reference-update plan for one rename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameReferences {
    /// Entry before the rename.
    pub from: WorkspacePath,
    /// Entry after the rename.
    pub to: WorkspacePath,
    updates: Vec<ReferenceUpdate>,
    moved_documents: Vec<DocumentId>,
    skipped: Vec<WorkspacePath>,
    incomplete_allowed: bool,
    /// Set only on the remainder of a partially applied plan: the entry has
    /// already been renamed and only these updates are left.
    resumed: bool,
}

impl RenameReferences {
    /// Documents whose destinations change.
    #[must_use]
    pub fn updates(&self) -> &[ReferenceUpdate] {
        &self.updates
    }

    /// Whether no indexed destination needs changing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.updates.is_empty()
    }

    /// Visible Markdown files the planning scan could not read or decode.
    /// Their references, if any, are not part of this plan.
    #[must_use]
    pub fn skipped(&self) -> &[WorkspacePath] {
        &self.skipped
    }

    /// Whether every visible Markdown file was scanned.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.skipped.is_empty()
    }

    /// Whether applying an incomplete plan was explicitly accepted.
    #[must_use]
    pub fn incomplete_allowed(&self) -> bool {
        self.incomplete_allowed
    }

    /// Explicitly accepts applying this plan although [`Self::skipped`] files
    /// could not be scanned; without it an incomplete plan is refused.
    #[must_use]
    pub fn allow_incomplete(mut self) -> Self {
        self.incomplete_allowed = true;
        self
    }

    /// Whether this is the remainder of a partially applied plan.
    #[must_use]
    pub fn is_resumed(&self) -> bool {
        self.resumed
    }

    /// Builds a plan while streaming a fresh snapshot; unaffected source text
    /// is dropped immediately instead of being retained by the public index.
    fn plan(
        from: &WorkspacePath,
        to: &WorkspacePath,
        snapshot: &WorkspaceSnapshot,
        cancel: &ScanCancel,
        progress: impl FnMut(ScanProgress),
    ) -> Result<Self, WorkspaceError> {
        let mut updates = Vec::new();
        let mut failure = None;
        let skipped = snapshot.scan_with_progress(Some(from), cancel, progress, |source| {
            let Some(document) = index_document_with_cancel(snapshot, &source, cancel) else {
                return false;
            };
            let new_source = document
                .path()
                .rebase(from, to)
                .unwrap_or_else(|| document.path().clone());
            let mut edits = Vec::new();
            for link in document.links() {
                if cancel.is_cancelled() {
                    return false;
                }
                let new_target = match (&link.target, link.status) {
                    (Some(old_target), _) => Some(
                        old_target
                            .rebase(from, to)
                            .unwrap_or_else(|| old_target.clone()),
                    ),
                    // `WorkspacePath` is never empty, so a valid `None` target
                    // denotes the workspace root directory. It stays put even
                    // when the source document moves.
                    (None, crate::LinkStatus::Valid) => None,
                    (None, _) => continue,
                };
                if new_source == *document.path() && new_target == link.target {
                    continue;
                }
                let relative = new_source.relative_path_to(new_target.as_ref());
                let replacement = format!("{}{}", encode_markdown_path(&relative), link.raw_suffix);
                if replacement != link.raw {
                    edits.push(TextEdit::replace(link.edit_span.clone(), replacement));
                }
            }
            if edits.is_empty() {
                return true;
            }
            edits.sort_by_key(|edit| edit.range.start);
            let mut updated = source.text.clone();
            // Validate edit ordering and UTF-8 boundaries before any rename or
            // write; a malformed plan is an error, never a skipped fallback.
            if let Err(error) = updated.apply_edits(&edits) {
                failure = Some(WorkspaceError::Edit {
                    path: shown(document.path()),
                    reason: error.to_string(),
                });
                return false;
            }
            let updated_bytes = if source.id.is_some() {
                Vec::new()
            } else {
                source.metadata.encode(&updated)
            };
            updates.push(ReferenceUpdate {
                path: document.path().clone(),
                edits,
                revision: document.revision(),
                id: source.id,
                original_bytes: source.original_bytes,
                updated_bytes,
                original_text: source.text.clone(),
            });
            true
        });
        if cancel.is_cancelled() {
            return Err(WorkspaceError::Cancelled);
        }
        if let Some(error) = failure {
            return Err(error);
        }
        Ok(Self {
            from: from.clone(),
            to: to.clone(),
            updates,
            moved_documents: Vec::new(),
            skipped,
            incomplete_allowed: false,
            resumed: false,
        })
    }
}

impl WorkspaceSession {
    /// Plans exact CST `Destination` updates without changing the file system.
    /// Only real entries are indexed for reference updates; moving a symlink
    /// does not move its target and therefore produces no reference edits.
    ///
    /// # Errors
    ///
    /// Returns the side-effect-free [`WorkspaceSession::check_rename`] errors.
    pub fn plan_rename_references(
        &self,
        from: &WorkspacePath,
        to: &WorkspacePath,
    ) -> Result<RenameReferences, WorkspaceError> {
        self.check_rename(from, to)?;
        self.snapshot()
            .plan_rename_references(from, to, &ScanCancel::new(), |_| {})
    }
}

impl WorkspaceSnapshot {
    /// Scans for references to update, with cancellation and file progress.
    /// The workspace must validate the rename again before applying the plan.
    ///
    /// # Errors
    ///
    /// Returns cancellation or invalid reference-edit errors.
    pub fn plan_rename_references(
        &self,
        from: &WorkspacePath,
        to: &WorkspacePath,
        cancel: &ScanCancel,
        progress: impl FnMut(ScanProgress),
    ) -> Result<RenameReferences, WorkspaceError> {
        let mut plan = RenameReferences::plan(from, to, self, cancel, progress)?;
        if std::fs::symlink_metadata(crate::sandbox::join_workspace_rel(
            &self.root,
            from.as_str(),
        ))
        .is_ok_and(|metadata| metadata.file_type().is_symlink())
        {
            plan.updates.clear();
            plan.skipped.clear();
        }
        Ok(plan)
    }
}

fn session_error(path: &WorkspacePath, error: SessionError) -> WorkspaceError {
    match error {
        SessionError::RevisionConflict { expected, current } => WorkspaceError::RevisionConflict {
            path: shown(path),
            expected,
            current,
        },
        other => WorkspaceError::Edit {
            path: shown(path),
            reason: other.to_string(),
        },
    }
}

// ── apply.rs ─────────────────────────────────────────────────────────────────
// Applying a reference plan and reporting exactly what happened per file.
//
// A rename is not a cross-file transaction. Once the entry has moved, every
// referencing document is attempted independently; a failure is recorded, not
// hidden, and the unapplied remainder is handed back as a resumable plan.

/// The result of updating one referencing document.
#[derive(Debug)]
pub struct ReferenceResult {
    /// The document's path after the rename.
    pub path: WorkspacePath,
    /// Why this document was not updated; `None` means it is up to date.
    pub error: Option<WorkspaceError>,
}

/// What [`WorkspaceSession::apply_rename_references_report`] did. The entry
/// has been renamed whenever a report exists.
#[derive(Debug)]
pub struct RenameReport {
    /// Open documents that moved or were edited, so hosts can invalidate views.
    pub changed: Vec<DocumentId>,
    /// One result per planned reference update, in plan order.
    pub files: Vec<ReferenceResult>,
    /// The updates that failed, as a plan that skips the rename. Applying it
    /// is idempotent: updates that already landed are not repeated.
    pub remaining: Option<RenameReferences>,
}

impl RenameReport {
    /// Whether the rename happened but some reference updates did not.
    #[must_use]
    pub fn is_partial(&self) -> bool {
        self.remaining.is_some()
    }

    /// The first failure, for callers that only want an all-or-error answer.
    fn into_result(self) -> Result<Vec<DocumentId>, WorkspaceError> {
        match self.files.into_iter().find_map(|file| file.error) {
            Some(error) => Err(error),
            None => Ok(self.changed),
        }
    }
}

impl WorkspaceSession {
    /// Renames an entry and applies a previously computed reference plan.
    /// Open documents keep their ids and receive one undoable user
    /// `Transaction`; disk-only documents are atomically replaced with their
    /// original BOM and line endings. The returned ids include moved or edited
    /// open documents so UI hosts can invalidate their views.
    ///
    /// All known revisions and disk bytes are checked before the rename. This
    /// is not a cross-file transaction: an I/O failure after the rename can
    /// leave earlier updates applied and is returned rather than hidden; use
    /// [`WorkspaceSession::apply_rename_references_report`] for the per-file
    /// state.
    ///
    /// # Errors
    ///
    /// Returns rename, revision-conflict, external-disk-change, sandbox and I/O
    /// errors, and [`WorkspaceError::IncompleteRenamePlan`] for an unaccepted
    /// incomplete plan. A late error does not imply that earlier changes were
    /// rolled back.
    pub fn apply_rename_references(
        &mut self,
        plan: RenameReferences,
    ) -> Result<Vec<DocumentId>, WorkspaceError> {
        self.apply_rename_references_with_origin(plan, TransactionOrigin::User)
    }

    /// Applies a reference plan with an explicit transaction origin. Agent CLI uses
    /// this to make every open-document edit an attributed, undoable agent step.
    ///
    /// # Errors
    ///
    /// Has the same preflight and non-transactional multi-file semantics as
    /// [`WorkspaceSession::apply_rename_references`].
    pub fn apply_rename_references_with_origin(
        &mut self,
        plan: RenameReferences,
        origin: TransactionOrigin,
    ) -> Result<Vec<DocumentId>, WorkspaceError> {
        self.apply_rename_references_report(plan, origin)?
            .into_result()
    }

    /// Applies a plan and reports every referencing document's outcome.
    /// Preflight failures change nothing and are returned as `Err`. After the
    /// entry has moved, each update failure is recorded in the report and the
    /// rest are still applied; the failed updates come back as
    /// [`RenameReport::remaining`], which can be applied again without
    /// renaming twice or rewriting a document that already holds the update.
    ///
    /// # Errors
    ///
    /// Returns [`WorkspaceError::IncompleteRenamePlan`] for an incomplete plan
    /// that was not accepted with [`RenameReferences::allow_incomplete`], and
    /// the rename and preflight errors of [`WorkspaceSession::check_rename`].
    pub fn apply_rename_references_report(
        &mut self,
        mut plan: RenameReferences,
        origin: TransactionOrigin,
    ) -> Result<RenameReport, WorkspaceError> {
        if !plan.is_complete() && !plan.incomplete_allowed {
            return Err(WorkspaceError::IncompleteRenamePlan {
                skipped: plan.skipped.iter().map(shown).collect(),
            });
        }
        if plan.resumed {
            std::fs::symlink_metadata(self.absolute(&plan.to))
                .map_err(|error| WorkspaceError::from_io(shown(&plan.to), error))?;
        } else {
            self.check_rename(&plan.from, &plan.to)?;
        }
        self.preflight_references(&plan)?;
        if !plan.resumed {
            plan.moved_documents = self
                .registry
                .iter()
                .filter_map(|(id, document)| document.path.rebase(&plan.from, &plan.to).map(|_| id))
                .collect();
            self.rename(&plan.from, &plan.to)?;
        }

        let RenameReferences {
            from,
            to,
            updates,
            moved_documents,
            skipped,
            incomplete_allowed,
            ..
        } = plan;
        let mut changed: BTreeSet<DocumentId> = moved_documents.into_iter().collect();
        let mut files = Vec::with_capacity(updates.len());
        let mut failed = Vec::new();
        for update in updates {
            let path = update
                .path
                .rebase(&from, &to)
                .unwrap_or_else(|| update.path.clone());
            match self.apply_update(&update, &path, &origin) {
                Ok(id) => {
                    changed.extend(id);
                    files.push(ReferenceResult { path, error: None });
                }
                Err(error) => {
                    files.push(ReferenceResult {
                        path,
                        error: Some(error),
                    });
                    failed.push(update);
                }
            }
        }
        let remaining = (!failed.is_empty()).then(|| RenameReferences {
            from,
            to,
            updates: failed,
            moved_documents: Vec::new(),
            skipped,
            incomplete_allowed,
            resumed: true,
        });
        Ok(RenameReport {
            changed: changed.into_iter().collect(),
            files,
            remaining,
        })
    }

    /// Plans and applies reference updates for a file or directory rename.
    ///
    /// # Errors
    ///
    /// See [`WorkspaceSession::plan_rename_references`] and
    /// [`WorkspaceSession::apply_rename_references`].
    pub fn rename_with_references(
        &mut self,
        from: &WorkspacePath,
        to: &WorkspacePath,
    ) -> Result<Vec<DocumentId>, WorkspaceError> {
        let plan = self.plan_rename_references(from, to)?;
        self.apply_rename_references(plan)
    }

    /// Updates one document at its post-rename `path`. Returns the id of an
    /// open document that was edited; `None` for a disk-only document.
    fn apply_update(
        &mut self,
        update: &ReferenceUpdate,
        path: &WorkspacePath,
        origin: &TransactionOrigin,
    ) -> Result<Option<DocumentId>, WorkspaceError> {
        if let Some(id) = update.id {
            let document = self
                .registry
                .get_mut(id)
                .ok_or(WorkspaceError::UnknownDocument(id))?;
            document
                .session
                .commit(
                    None,
                    &Transaction::new(update.edits.clone()).with_origin(origin.clone()),
                    update.revision,
                    Timestamp::default(),
                )
                .map_err(|error| session_error(path, error))?;
            self.diagnostics_cache.invalidate_path(path);
            return Ok(Some(id));
        }
        let real = self.checked_real(path)?;
        let bytes =
            std::fs::read(&real).map_err(|error| WorkspaceError::from_io(shown(path), error))?;
        if bytes == update.updated_bytes {
            return Ok(None);
        }
        if update.original_bytes.as_deref() != Some(bytes.as_slice()) {
            return Err(WorkspaceError::DiskChanged { path: shown(path) });
        }
        write_atomic(&real, &update.updated_bytes)?;
        Ok(None)
    }

    fn preflight_references(&self, plan: &RenameReferences) -> Result<(), WorkspaceError> {
        for update in &plan.updates {
            if let Some(id) = update.id {
                let document = self
                    .registry
                    .get(id)
                    .ok_or(WorkspaceError::UnknownDocument(id))?;
                let current = document.session.revision();
                if Some(current) != update.revision {
                    return Err(WorkspaceError::RevisionConflict {
                        path: shown(&update.path),
                        expected: update.revision.unwrap_or_default(),
                        current,
                    });
                }
            } else {
                let path = if plan.resumed {
                    update
                        .path
                        .rebase(&plan.from, &plan.to)
                        .unwrap_or_else(|| update.path.clone())
                } else {
                    update.path.clone()
                };
                let real = self.checked_real(&path)?;
                let metadata = std::fs::metadata(&real)
                    .map_err(|error| WorkspaceError::from_io(shown(&path), error))?;
                if self.registry.lookup(&real, file_id(&metadata)).is_some() {
                    return Err(WorkspaceError::DocumentOpen { path: shown(&path) });
                }
                let bytes = std::fs::read(&real)
                    .map_err(|error| WorkspaceError::from_io(shown(&path), error))?;
                if bytes == update.updated_bytes {
                    continue;
                }
                if metadata.permissions().readonly() {
                    return Err(WorkspaceError::ReadOnly { path: shown(&path) });
                }
                if update.original_bytes.as_deref() != Some(bytes.as_slice()) {
                    return Err(WorkspaceError::DiskChanged { path: shown(&path) });
                }
            }
        }
        Ok(())
    }
}
