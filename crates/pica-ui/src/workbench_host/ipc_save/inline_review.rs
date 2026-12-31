//! Inline Agent review accept/discard actions, pending file-op approval,
//! hunk navigation, and cross-window state sync (#730).

use pica_workspace::{DocumentId, WorkspaceError};
use rune::Tx;

use crate::agent_inline_review::{InlineDiffViewMode, ReviewNavTarget};
use crate::state::{WindowHost as _, WorkbenchState};
use crate::workbench_host::open_workspace_path_for_reveal;

/// Canonical cleanup hook invoked whenever a document's `DocumentSession::tracked`
/// table is invalidated (disk reload via `replace_from_disk`, document close, etc.)
/// so no zombie review bars or 5-second ghost highlights ever survive (#599 G2/G6/T3).
pub(crate) fn invalidate_tracked_dependents(state: &mut WorkbenchState, doc_id: DocumentId) {
    state
        .app
        .inline_review
        .clear_document(&mut state.workspace, doc_id);
    for window in state.windows.values_mut() {
        let doc = state.workspace.document_mut(doc_id);
        window.sub.agent_decorations.clear_for_doc(doc_id, doc);
    }
}

pub(in crate::workbench_host) fn sync_windows_after_inline_review(
    state: &mut WorkbenchState,
    touched: &[DocumentId],
) {
    let save_errors = state.app.inline_review.take_save_errors();
    for window in state.windows.values_mut() {
        for &doc_id in touched {
            let doc = state.workspace.document_mut(doc_id);
            window.sub.agent_decorations.clear_for_doc(doc_id, doc);
        }
        window.sub.files_panel.sync_open_documents(&state.workspace);
        for &doc_id in touched {
            window
                .sub
                .problems
                .notify_document_changed(Some(doc_id), &state.workspace);
        }
        for (doc_id, err) in &save_errors {
            if matches!(err, WorkspaceError::DiskChanged { .. }) {
                window.sub.autosave.mark_conflict(*doc_id);
            }
        }
    }
    for (doc_id, err) in &save_errors {
        let message = state
            .workspace
            .document_path(*doc_id)
            .map_or_else(|| err.to_string(), |p| format!("{}: {err}", p.as_str()));
        state.app.record_runtime_error(
            pica_workbench::RuntimeErrorSeverity::Error,
            "review_save",
            message,
        );
    }
}

enum InlineReviewScope<'a> {
    Hunks(&'a [u64]),
    File(DocumentId),
    All,
}

fn apply_inline_review(
    state: &mut WorkbenchState,
    scope: InlineReviewScope<'_>,
    keep: bool,
) -> Result<usize, String> {
    let (count, touched) = match scope {
        InlineReviewScope::Hunks(ids) => {
            let mut order = ids.to_vec();
            if !keep {
                order.sort_unstable_by(|a, b| b.cmp(a));
            }
            let mut count = 0_usize;
            let mut touched = Vec::new();
            for id in order {
                let doc = if keep {
                    state.app.inline_review.keep_hunk(&mut state.workspace, id)
                } else {
                    let ts = state.next_timestamp();
                    state
                        .app
                        .inline_review
                        .revert_hunk(&mut state.workspace, id, ts)?
                };
                if let Some(doc_id) = doc {
                    count += 1;
                    if !touched.contains(&doc_id) {
                        touched.push(doc_id);
                    }
                }
            }
            (count, touched)
        }
        InlineReviewScope::File(doc_id) => {
            let count = if keep {
                state
                    .app
                    .inline_review
                    .keep_file(&mut state.workspace, doc_id)
            } else {
                let ts = state.next_timestamp();
                state
                    .app
                    .inline_review
                    .revert_file(&mut state.workspace, doc_id, ts)?
            };
            (count, vec![doc_id])
        }
        InlineReviewScope::All => {
            let docs: Vec<DocumentId> = state
                .app
                .inline_review
                .summary(&state.workspace, None)
                .files
                .into_iter()
                .map(|(id, _, _)| id)
                .collect();
            let count = if keep {
                state.app.inline_review.keep_all(&mut state.workspace)
            } else {
                let ts = state.next_timestamp();
                state
                    .app
                    .inline_review
                    .revert_all(&mut state.workspace, ts)?
            };
            (count, docs)
        }
    };
    if count > 0 {
        sync_windows_after_inline_review(state, &touched);
    }
    Ok(count)
}

/// Accepts one or more inline Agent hunks by ID, persisting approved edits when a
/// document has no remaining unconfirmed hunks.
pub(crate) fn inline_review_keep_hunks(state: &mut WorkbenchState, ids: &[u64]) -> usize {
    apply_inline_review(state, InlineReviewScope::Hunks(ids), true).unwrap_or(0)
}

/// Reverts one or more inline Agent hunks by ID in reverse chronological order.
pub(crate) fn inline_review_revert_hunks(
    state: &mut WorkbenchState,
    ids: &[u64],
) -> Result<usize, String> {
    apply_inline_review(state, InlineReviewScope::Hunks(ids), false)
}

/// Keeps all inline Agent hunks in `doc_id`.
pub(crate) fn inline_review_keep_file(state: &mut WorkbenchState, doc_id: DocumentId) -> usize {
    apply_inline_review(state, InlineReviewScope::File(doc_id), true).unwrap_or(0)
}

/// Reverts all inline Agent hunks in `doc_id`.
pub(crate) fn inline_review_revert_file(
    state: &mut WorkbenchState,
    doc_id: DocumentId,
) -> Result<usize, String> {
    apply_inline_review(state, InlineReviewScope::File(doc_id), false)
}

/// Keeps all pending inline Agent hunks across the entire workspace.
pub(crate) fn inline_review_keep_all(state: &mut WorkbenchState) -> usize {
    apply_inline_review(state, InlineReviewScope::All, true).unwrap_or(0)
}

/// Reverts all pending inline Agent hunks across the entire workspace in one action.
pub(crate) fn inline_review_revert_all(state: &mut WorkbenchState) -> Result<usize, String> {
    apply_inline_review(state, InlineReviewScope::All, false)
}

/// Allows or rejects one pending file-level operation (`Create` / `Rename` / `Export`).
pub(crate) fn inline_review_decide_proposal(
    state: &mut WorkbenchState,
    window_key: &str,
    proposal_id: u64,
    accept: bool,
    tx: &mut Tx,
) -> bool {
    let target_id = pica_mcp::ProposalId::new(proposal_id);
    let outcome: Result<(), String> = if accept {
        state
            .workspace
            .mcp_mut()
            .accept_proposal(target_id)
            .map(|_| ())
            .map_err(|err| err.to_string())
    } else {
        state
            .workspace
            .mcp_mut()
            .reject_proposal(target_id)
            .map_err(|err| err.to_string())
    };
    match outcome {
        Ok(()) => {
            tx.instant();
            state
                .app
                .inline_review
                .note_proposal_resolved(Some(proposal_id));
            if let Some(doc_id) = state.active_doc_id(window_key) {
                for window in state.windows.values_mut() {
                    let doc = state.workspace.document_mut(doc_id);
                    window.sub.agent_decorations.clear_for_doc(doc_id, doc);
                }
            }
            super::save_effects::drain_live_workspace_effects_with_review(
                state, window_key, tx, false,
            );
            for window in state.windows.values_mut() {
                window.sub.files_panel.sync_open_documents(&state.workspace);
            }
            true
        }
        Err(err) => {
            let label = crate::i18n::tr(if accept {
                "review.allow_file_op"
            } else {
                "review.reject_file_op"
            });
            state.toast_warning(window_key, format!("{label}: {err}"), tx);
            false
        }
    }
}

pub(crate) fn inline_review_toggle_source_mode(
    state: &mut WorkbenchState,
    target: ReviewNavTarget,
) {
    state.app.inline_review.toggle_source_mode(target);
}

pub(crate) fn inline_review_toggle_overflow(state: &mut WorkbenchState, target: ReviewNavTarget) {
    state.app.inline_review.toggle_overflow(target);
}

/// Allows or rejects every pending file-level operation (`Create` / `Rename` / `Export`).
pub(crate) fn inline_review_decide_all_proposals(
    state: &mut WorkbenchState,
    window_key: &str,
    accept: bool,
    tx: &mut Tx,
) -> usize {
    let ids: Vec<pica_mcp::ProposalId> = state.workspace.mcp().proposals().map(|p| p.id).collect();
    let mut handled = 0usize;
    let mut first_err: Option<String> = None;
    for id in ids {
        let res = if accept {
            state
                .workspace
                .mcp_mut()
                .accept_proposal(id)
                .map(|_| ())
                .map_err(|err| err.to_string())
        } else {
            state
                .workspace
                .mcp_mut()
                .reject_proposal(id)
                .map_err(|err| err.to_string())
        };
        match res {
            Ok(()) => handled += 1,
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    if handled > 0 {
        tx.instant();
        state.app.inline_review.note_proposal_resolved(None);
        if let Some(doc_id) = state.active_doc_id(window_key) {
            for window in state.windows.values_mut() {
                let doc = state.workspace.document_mut(doc_id);
                window.sub.agent_decorations.clear_for_doc(doc_id, doc);
            }
        }
        for window in state.windows.values_mut() {
            window.sub.files_panel.sync_open_documents(&state.workspace);
        }
    }
    super::save_effects::drain_live_workspace_effects_with_review(state, window_key, tx, false);
    if let Some(err) = first_err {
        let label = crate::i18n::tr(if accept {
            "review.inline_keep_all"
        } else {
            "review.inline_revert_all"
        });
        state.toast_warning(window_key, format!("{label}: {err}"), tx);
    }
    handled
}

fn block_anchor_first_hunk_id(
    state: &WorkbenchState,
    doc_id: DocumentId,
    target: ReviewNavTarget,
    range: &std::ops::Range<pica_buffer::BufferOffset>,
) -> Option<u64> {
    let ReviewNavTarget::Hunk(_) = target else {
        return None;
    };
    let doc = state.workspace.document(doc_id)?;
    let anchor = crate::view::range_anchor_block(doc, range);
    state
        .app
        .inline_review
        .snapshots_for_doc(doc_id, doc)
        .into_iter()
        .find(|h| crate::view::range_anchor_block(doc, &h.range) == anchor)
        .map(|h| h.id)
}

pub(super) fn reveal_review_destination(
    state: &mut WorkbenchState,
    window_key: &str,
    dest: crate::agent_inline_review::ReviewNavDestination,
    tx: &mut Tx,
) {
    let clock = tx.clock();
    let active_doc = dest.document.or_else(|| state.active_doc_id(window_key));
    let clamped_range = active_doc
        .and_then(|id| state.workspace.document(id))
        .map_or_else(
            || dest.range.clone(),
            |doc| crate::agent_inline_review::clamp_offset_range(doc, dest.range.clone()),
        );
    let offset = clamped_range.start;
    let editable = state
        .route(window_key, |w| {
            w.select_buffer_range(offset..offset, false);
            let is_ro = w
                .active_document()
                .and_then(|id| {
                    let pid = w.window.active_pane_id(id)?;
                    w.workspace
                        .document(id)?
                        .pane(pid)
                        .map(|p| p.projection().is_read_only())
                })
                .unwrap_or(false);
            if !is_ro {
                w.window.editor_focused = true;
                w.touch_caret(clock);
            }
            !is_ro
        })
        .unwrap_or(false);
    if editable {
        tx.focus(state.active_editor_key(window_key), false);
    }
    let first_hunk_id = active_doc
        .and_then(|doc_id| block_anchor_first_hunk_id(state, doc_id, dest.target, &clamped_range));
    crate::view::scroll_to_review_target(
        state,
        window_key,
        Some((dest.target, clamped_range)),
        first_hunk_id,
        tx,
    );
}

/// Jumps to the next (`forward = true`) or previous pending inline Agent hunk
/// or file operation, opening its document tab when navigating across multiple files.
pub(crate) fn inline_review_navigate(
    state: &mut WorkbenchState,
    window_key: &str,
    forward: bool,
    tx: &mut Tx,
) -> bool {
    let active_doc = state.active_doc_id(window_key);
    let Some(dest) = state
        .app
        .inline_review
        .navigate(&state.workspace, active_doc, forward)
    else {
        return false;
    };
    let is_create_proposal = matches!(dest.target, ReviewNavTarget::ProposalFile(pid) if state.workspace.mcp().proposals().any(|p| p.id.get() == pid && matches!(p.action, pica_mcp::ProposalAction::Create { .. })));
    if is_create_proposal {
        state.with_window_ctx(window_key, |ctx| {
            ctx.window.sub.problems_drawer_open = true;
            ctx.window.sub.bottom_dock_tab = crate::workbench_host::BottomDockTab::AgentReview;
            let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
            ctx.window.bottom_dock_height_live.set(h);
            ctx.window.sub.sync_visibility(ctx.workspace);
        });
        return true;
    }
    let already_showing = dest.document.is_some()
        && state.with_window(window_key, |w| {
            w.sub.active_surface == crate::workbench_host::ActiveSurface::Document
                && w.active_document_id() == dest.document
        }) == Some(true);
    if already_showing {
        reveal_review_destination(state, window_key, dest, tx);
        return true;
    }
    let path = dest.path.clone();
    open_workspace_path_for_reveal(
        state,
        window_key,
        path.as_str(),
        tx,
        move |state, window_key, tx| {
            reveal_review_destination(state, window_key, dest, tx);
        },
    )
    .is_ok()
}

/// Switches the inline diff presentation mode (`Clean` / `Inline`) and
/// centers the active changed hunk in the middle of the viewport.
pub(crate) fn inline_review_set_mode_and_center(
    state: &mut WorkbenchState,
    window_key: &str,
    mode: InlineDiffViewMode,
    tx: &mut Tx,
) {
    state.app.inline_review.set_view_mode(mode);
    let Some(doc_id) = state
        .with_window(window_key, |w| w.active_document_id())
        .flatten()
    else {
        return;
    };
    if let Some((hunk_id, range)) = state
        .app
        .inline_review
        .active_hunk_in_doc(&state.workspace, doc_id)
    {
        let target = ReviewNavTarget::Hunk(hunk_id);
        let first_hunk_id = block_anchor_first_hunk_id(state, doc_id, target, &range);
        crate::view::scroll_to_review_target(
            state,
            window_key,
            Some((target, range)),
            first_hunk_id,
            tx,
        );
    }
}
