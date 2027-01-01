//! Read-only projection of pending file-level operations (`Create` / `Rename` / `Export`)
//! staged in `review` mode for approval inside the bottom `Agent Review` drawer (#730).

use std::ops::Range;

use pica_agent::ProposalAction;
use pica_buffer::BufferOffset;
use pica_editor::DocumentSession;
use pica_workbench::review_engine::AgentAttribution;
use pica_workspace::WorkspacePath;

use crate::ipc_agent_host::LiveWorkspace;

use super::{ReviewNavDestination, ReviewNavTarget};

/// Structured audit metadata for one staged file-level operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum StagedFileProposalDetail {
    Create {
        content: String,
        line_count: usize,
        byte_len: usize,
    },
    Rename {
        updated_ref_files: usize,
    },
    Export {
        format: String,
        dark_theme: bool,
        overwrite: bool,
    },
}

/// Immutable per-frame snapshot of one pending file-level operation
/// (`Create` / `Rename` / `Export`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StagedFileProposalSnapshot {
    pub proposal_id: u64,
    pub client: String,
    pub kind: &'static str,
    pub summary: String,
    /// Existing workspace file to jump to (`None` for brand-new `Create`).
    pub jump_path: Option<WorkspacePath>,
    /// Rich kind-specific details shown for pre-approval auditing.
    pub detail: StagedFileProposalDetail,
}

/// Keep anchors on UTF-8 boundaries, including when a document is reopened.
#[must_use]
pub(crate) fn clamp_offset_range(
    document: &DocumentSession,
    range: Range<BufferOffset>,
) -> Range<BufferOffset> {
    let text = document.text();
    let start = text.clip_offset(range.start, pica_buffer::Bias::Left);
    start
        ..text
            .clip_offset(range.end, pica_buffer::Bias::Right)
            .max(start)
}

/// Snapshots every pending file-level operation (`Create`, `Rename`, `Export`)
/// across the workspace for approval in the bottom `Agent Review` drawer.
#[must_use]
pub(crate) fn staged_file_proposals(workspace: &LiveWorkspace) -> Vec<StagedFileProposalSnapshot> {
    let mut out = Vec::new();
    for proposal in workspace.agent().proposals() {
        let client = AgentAttribution::from_client(&proposal.client).display_name;
        match &proposal.action {
            ProposalAction::Edits { .. } => {}
            ProposalAction::Create { path, content } => {
                let line_count = if content.is_empty() {
                    0
                } else {
                    content.lines().count()
                };
                out.push(StagedFileProposalSnapshot {
                    proposal_id: proposal.id.get(),
                    client,
                    kind: "create",
                    summary: format!("+ {}", path.as_str()),
                    jump_path: None,
                    detail: StagedFileProposalDetail::Create {
                        content: content.clone(),
                        line_count,
                        byte_len: content.len(),
                    },
                });
            }
            ProposalAction::Rename {
                from,
                to,
                references,
            } => {
                out.push(StagedFileProposalSnapshot {
                    proposal_id: proposal.id.get(),
                    client,
                    kind: "rename",
                    summary: format!("{} → {}", from.as_str(), to.as_str()),
                    jump_path: Some(from.clone()),
                    detail: StagedFileProposalDetail::Rename {
                        updated_ref_files: references.as_ref().map_or(0, |r| r.updates().len()),
                    },
                });
            }
            ProposalAction::Export(action) => {
                out.push(StagedFileProposalSnapshot {
                    proposal_id: proposal.id.get(),
                    client,
                    kind: "export",
                    summary: format!("{} → {}", action.path.as_str(), action.output_path.as_str()),
                    jump_path: Some(action.path.clone()),
                    detail: StagedFileProposalDetail::Export {
                        format: action.format.as_pandoc_writer().to_ascii_uppercase(),
                        dark_theme: matches!(action.theme, pica_export::ExportTheme::Dark),
                        overwrite: action.expected_output_fingerprint.is_some(),
                    },
                });
            }
        }
    }
    out.sort_by_key(|p| p.proposal_id);
    out
}

/// Collects navigation destinations for pending file-level operations.
pub(super) fn collect_proposal_nav_entries(workspace: &LiveWorkspace) -> Vec<ReviewNavDestination> {
    let mut out = Vec::new();
    for proposal in workspace.agent().proposals() {
        let pid = proposal.id.get();
        match &proposal.action {
            ProposalAction::Edits { .. } => {}
            ProposalAction::Rename { from, .. } => {
                out.push(ReviewNavDestination {
                    target: ReviewNavTarget::ProposalFile(pid),
                    document: workspace.find_open(from),
                    path: from.clone(),
                    range: BufferOffset::ZERO..BufferOffset::ZERO,
                });
            }
            ProposalAction::Export(action) => {
                out.push(ReviewNavDestination {
                    target: ReviewNavTarget::ProposalFile(pid),
                    document: workspace.find_open(&action.path),
                    path: action.path.clone(),
                    range: BufferOffset::ZERO..BufferOffset::ZERO,
                });
            }
            ProposalAction::Create { path, .. } => {
                out.push(ReviewNavDestination {
                    target: ReviewNavTarget::ProposalFile(pid),
                    document: None,
                    path: path.clone(),
                    range: BufferOffset::ZERO..BufferOffset::ZERO,
                });
            }
        }
    }
    out
}
