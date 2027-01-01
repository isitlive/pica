//! Pending agent file operations (create / rename / export) held for human approval (#730).

use pica_buffer::TextEdit;
use pica_export::{ExportFormat, ExportTheme};
use pica_workspace::{RenameReferences, WorkspacePath};
use serde_json::{Value, json};

use crate::error::{AgentError, ErrorCode, ToolFailure};
use crate::gate::DocGate;
use crate::revision::RevisionToken;

/// Identifies a pending file operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProposalId(u64);

impl ProposalId {
    /// Wraps a raw identifier used by the local review host.
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// The raw id, as sent to the agent in `proposal_id`.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// An artifact export and the output state it is allowed to replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportAction {
    /// The source Markdown document.
    pub path: WorkspacePath,
    /// The source revision whose in-memory CST and Rope are exported.
    pub base_revision: RevisionToken,
    /// The artifact destination inside the workspace.
    pub output_path: WorkspacePath,
    /// The requested output format.
    pub format: ExportFormat,
    /// The generated resource theme.
    pub theme: ExportTheme,
    /// SHA-256 of the exact existing output bytes, or `None` for create-new.
    pub expected_output_fingerprint: Option<String>,
}

/// One validated write operation prepared by a tool.
///
/// In `WriteMode::Review`, [`Self::Edits`] apply directly into live memory for
/// inline Accept/Discard review, whereas file-level operations (`Create`,
/// `Rename`, `Export`) are queued in [`ProposalStore`] for explicit Allow/Deny.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalAction {
    /// Replace ranges of an existing document in the coordinates of `base_revision`.
    Edits {
        /// The document.
        path: WorkspacePath,
        /// The revision token the edits were written against.
        base_revision: RevisionToken,
        /// The edits, sorted and non-overlapping.
        edits: Vec<TextEdit>,
    },
    /// Create a new Markdown file; an existing one is never replaced this way.
    Create {
        /// Where to create it.
        path: WorkspacePath,
        /// The file content.
        content: String,
    },
    /// Export one source revision, replacing only the fingerprinted artifact.
    Export(ExportAction),
    /// Move a Markdown file.
    Rename {
        /// The current path.
        from: WorkspacePath,
        /// The new path.
        to: WorkspacePath,
        /// Complete CST reference plan when link updating was requested.
        references: Option<RenameReferences>,
    },
}

impl ProposalAction {
    /// Whether this action references `path` (used to avoid evicting open documents).
    pub(crate) fn touches(&self, path: &WorkspacePath) -> bool {
        match self {
            Self::Edits { path: target, .. } | Self::Create { path: target, .. } => target == path,
            Self::Export(action) => action.path == *path || action.output_path == *path,
            Self::Rename {
                from,
                to,
                references,
            } => {
                from == path
                    || to == path
                    || references.as_ref().is_some_and(|plan| {
                        plan.updates().iter().any(|update| {
                            update.path == *path
                                || update.path.rebase(from, to).as_ref() == Some(path)
                        })
                    })
            }
        }
    }
}

/// A file-level write request waiting for the user to allow or deny it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingAgentProposal {
    /// The pending operation's id.
    pub id: ProposalId,
    /// The agent client that requested it.
    pub client: String,
    /// What it will do once allowed.
    pub action: ProposalAction,
}

/// What an applied write did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProposalOutcome {
    /// The edits were committed. The commit stands even when saving failed:
    /// then the document is dirty in memory and `save_error` says why.
    Edited {
        /// The edited document.
        path: WorkspacePath,
        /// The revision token after the commit.
        revision: RevisionToken,
        /// Whether the edit reached disk. A draft or deferred save returns false
        /// without a save error.
        saved: bool,
        /// Why a save attempt failed, when applicable.
        save_error: Option<ToolFailure>,
    },
    /// The file was created.
    Created {
        /// The new file.
        path: WorkspacePath,
    },
    /// The artifact was exported and published.
    Exported {
        /// The source document.
        path: WorkspacePath,
        /// The exported source revision.
        revision: RevisionToken,
        /// The published artifact.
        output_path: WorkspacePath,
        /// The artifact format.
        format: ExportFormat,
        /// The generated resource theme.
        theme: ExportTheme,
        /// The probed Pandoc version.
        pandoc_version: String,
        /// Published byte length.
        bytes: u64,
    },
    /// The file was moved.
    Renamed {
        /// The old path.
        from: WorkspacePath,
        /// The new path.
        to: WorkspacePath,
        /// Every planned referencing document, with its own result.
        updates: Vec<RenameUpdateOutcome>,
        /// The updates that failed after the move, as a plan that does not
        /// rename again. `None` when everything landed.
        remaining: Option<RenameReferences>,
        /// The pending operation holding `remaining`, once it was queued for
        /// review.
        retry: Option<ProposalId>,
    },
}

/// The committed and saved state of one referencing document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameUpdateOutcome {
    /// Its path after the rename.
    pub path: WorkspacePath,
    /// Its new opaque revision token, or `None` for a disk-only document.
    pub revision: Option<RevisionToken>,
    /// Why saving failed; a successful commit is not rolled back.
    pub save_error: Option<ToolFailure>,
    /// Why the update was not applied; the document is unchanged then.
    pub apply_error: Option<ToolFailure>,
}

impl RenameUpdateOutcome {
    fn to_value(&self) -> Value {
        let mut value = json!({
            "path": self.path.as_str(),
            "revision": self.revision.map(RevisionToken::get),
            "applied": self.apply_error.is_none(),
            "saved": self.apply_error.is_none() && self.save_error.is_none(),
        });
        if let Some(object) = value.as_object_mut() {
            for (key, error) in [
                ("apply_error", &self.apply_error),
                ("save_error", &self.save_error),
            ] {
                if let Some(error) = error {
                    object.insert(
                        key.to_owned(),
                        json!({ "code": error.code.as_str(), "message": error.message }),
                    );
                }
            }
        }
        value
    }
}

impl ProposalOutcome {
    /// The tool result for an applied write.
    pub(crate) fn to_value(&self) -> Value {
        match self {
            Self::Edited {
                path,
                revision,
                saved,
                save_error,
            } => {
                let mut value = json!({
                    "status": "applied",
                    "path": path.as_str(),
                    "revision": revision.get(),
                    "saved": saved,
                });
                if let (Some(error), Some(object)) = (save_error, value.as_object_mut()) {
                    object.insert(
                        "save_error".to_owned(),
                        json!({ "code": error.code.as_str(), "message": error.message }),
                    );
                }
                value
            }
            Self::Created { path } => json!({ "status": "applied", "path": path.as_str() }),
            Self::Exported {
                path,
                revision,
                output_path,
                format,
                theme,
                pandoc_version,
                bytes,
            } => json!({
                "status": "exported",
                "path": path.as_str(),
                "revision": revision.get(),
                "output_path": output_path.as_str(),
                "format": format.as_pandoc_writer(),
                "theme": match theme {
                    ExportTheme::Light => "light",
                    ExportTheme::Dark => "dark",
                },
                "pandoc_version": pandoc_version,
                "bytes": bytes,
            }),
            Self::Renamed {
                from,
                to,
                updates,
                remaining,
                retry,
            } => {
                let status = if remaining.is_some() {
                    "partial_applied"
                } else {
                    "applied"
                };
                let mut value =
                    json!({ "status": status, "from": from.as_str(), "to": to.as_str() });
                if let (Some(retry), Some(object)) = (retry, value.as_object_mut()) {
                    object.insert("retry_proposal_id".to_owned(), json!(retry.get()));
                }
                if !updates.is_empty()
                    && let Some(object) = value.as_object_mut()
                {
                    object.insert(
                        "updated_documents".to_owned(),
                        updates.iter().map(RenameUpdateOutcome::to_value).collect(),
                    );
                }
                value
            }
        }
    }
}

/// Pending file operations awaiting explicit Allow / Deny in the desktop UI.
#[derive(Debug)]
pub(crate) struct ProposalStore {
    next: u64,
    limit: usize,
    pending: Vec<PendingAgentProposal>,
    generation: u64,
}

impl ProposalStore {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            next: 0,
            limit,
            pending: Vec::new(),
            generation: 0,
        }
    }

    pub(crate) fn add(
        &mut self,
        client: &str,
        action: ProposalAction,
    ) -> Result<ProposalId, ToolFailure> {
        if self.pending.len() >= self.limit {
            return Err(ToolFailure::new(
                ErrorCode::TooManyProposals,
                format!(
                    "{} file operations are pending review; wait for the user to allow or deny some",
                    self.pending.len()
                ),
            ));
        }
        let id = ProposalId(self.next);
        self.next = self.next.saturating_add(1);
        self.pending.push(PendingAgentProposal {
            id,
            client: client.to_owned(),
            action,
        });
        self.generation = self.generation.wrapping_add(1);
        Ok(id)
    }

    pub(crate) fn accept(
        &mut self,
        gate: &mut DocGate<'_>,
        id: ProposalId,
        changes: &mut Vec<crate::AgentChange>,
    ) -> Result<ProposalOutcome, AgentError> {
        self.accept_with(gate, id, |gate, proposal| {
            crate::policy::apply(gate, &proposal.client, &proposal.action, changes)
        })
    }

    pub(crate) fn accept_with(
        &mut self,
        gate: &mut DocGate<'_>,
        id: ProposalId,
        apply: impl FnOnce(
            &mut DocGate<'_>,
            &PendingAgentProposal,
        ) -> Result<ProposalOutcome, ToolFailure>,
    ) -> Result<ProposalOutcome, AgentError> {
        let proposal = self.get(id).ok_or(AgentError::ProposalNotFound(id))?;
        let mut outcome = apply(gate, proposal)?;
        if let Some(proposal) = self.remove(id) {
            self.queue_rename_remainder(&proposal.client, &mut outcome);
        }
        self.generation = self.generation.wrapping_add(1);
        Ok(outcome)
    }

    /// A partially applied rename has already moved the file; queue only its failed link updates.
    fn queue_rename_remainder(&mut self, client: &str, outcome: &mut ProposalOutcome) {
        let ProposalOutcome::Renamed {
            from,
            to,
            remaining: Some(plan),
            retry,
            ..
        } = outcome
        else {
            return;
        };
        let action = ProposalAction::Rename {
            from: from.clone(),
            to: to.clone(),
            references: Some(plan.clone()),
        };
        *retry = self.add(client, action).ok();
    }

    pub(crate) fn reject(&mut self, id: ProposalId) -> Result<(), AgentError> {
        self.remove(id).ok_or(AgentError::ProposalNotFound(id))?;
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &PendingAgentProposal> + '_ {
        self.pending.iter()
    }

    pub(crate) fn get(&self, id: ProposalId) -> Option<&PendingAgentProposal> {
        self.pending.iter().find(|proposal| proposal.id == id)
    }

    /// Removes pending operations created during an aborted atomic batch.
    pub(crate) fn discard_pending(&mut self, ids: &[ProposalId]) {
        let mut changed = false;
        for &id in ids {
            if self.remove(id).is_some() {
                changed = true;
            }
        }
        if changed {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn remove(&mut self, id: ProposalId) -> Option<PendingAgentProposal> {
        let index = self.pending.iter().position(|proposal| proposal.id == id)?;
        Some(self.pending.remove(index))
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}
