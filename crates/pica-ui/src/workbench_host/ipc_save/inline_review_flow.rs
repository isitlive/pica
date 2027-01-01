//! Streaming Agent review flow helpers (#730):
//! - Focus / escape navigation control,
//! - Auto-advance to the next remaining change (same file or cross-file) after
//!   accepting/discarding any hunk or pending file operation,
//! - Keyboard-driven single-item Accept (`Alt+Enter`) / Discard (`Alt+Backspace`),
//! - Unified single-click global and per-file Accept / Discard from the bottom
//!   `Agent Review` drawer.

use std::ops::Range;

use pica_buffer::BufferOffset;
use pica_workspace::{DocumentId, WorkspacePath};
use rune::Tx;

use crate::agent_inline_review::ReviewNavTarget;
use crate::state::WorkbenchState;
use crate::workbench_host::open_workspace_path_for_reveal;

use super::inline_review::{
    inline_review_decide_all_proposals, inline_review_decide_proposal, inline_review_keep_all,
    inline_review_keep_file, inline_review_keep_hunks, inline_review_revert_all,
    inline_review_revert_file, inline_review_revert_hunks, reveal_review_destination,
};

/// Focuses one review target in-place (e.g. clicking an inactive pending block).
pub(crate) fn inline_review_focus_target(state: &mut WorkbenchState, target: ReviewNavTarget) {
    state.app.inline_review.focus_target(target);
}

/// Toggles the per-block "Compare original" expansion (`HeavyRewriteClean` or
/// on-demand comparison on light prose edits).
pub(crate) fn inline_review_toggle_compare_expanded(
    state: &mut WorkbenchState,
    target: ReviewNavTarget,
) {
    state.app.inline_review.toggle_compare_expanded(target);
}

/// Exits review navigation focus (`Esc`) while preserving all pending items
/// and returning keyboard focus to the active editor (#585 §5.2).
pub(crate) fn inline_review_exit_nav_focus(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) -> bool {
    let exited = state.app.inline_review.exit_nav_focus();
    if exited {
        tx.instant();
        tx.focus(state.active_editor_key(window_key), false);
    }
    exited
}

/// Smoothly advances focus and viewport scroll to the next remaining pending
/// review item after a decision, crossing into the next pending file when the
/// current document is complete, or returning focus to the editor when `0`
/// pending items remain (#585 §5.1).
pub(crate) fn inline_review_advance_after_decision(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) -> bool {
    let active_doc = state.active_doc_id(window_key);
    let Some(dest) = state
        .app
        .inline_review
        .advance_to_next_remaining(&state.workspace, active_doc)
    else {
        state.app.inline_review.set_peek_original(false);
        tx.focus(state.active_editor_key(window_key), false);
        return false;
    };
    jump_to_destination(state, window_key, dest, tx)
}

pub(super) fn jump_to_destination(
    state: &mut WorkbenchState,
    window_key: &str,
    dest: crate::agent_inline_review::ReviewNavDestination,
    tx: &mut Tx,
) -> bool {
    if matches!(dest.target, ReviewNavTarget::ProposalFile(_)) {
        state.with_window_ctx(window_key, |ctx| {
            ctx.window.sub.problems_drawer_open = true;
            ctx.window.sub.bottom_dock_tab = crate::workbench_host::BottomDockTab::AgentReview;
            let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
            ctx.window.bottom_dock_height_live.set(h);
            ctx.window.sub.sync_visibility(ctx.workspace);
        });
        let is_create = matches!(dest.target, ReviewNavTarget::ProposalFile(pid) if state.workspace.agent().proposals().any(|p| p.id.get() == pid && matches!(p.action, pica_agent::ProposalAction::Create { .. })));
        if is_create {
            return true;
        }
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

/// Accepts (`采纳`) one or more hunks and automatically advances to the next pending item.
pub(crate) fn inline_review_keep_hunks_and_advance(
    state: &mut WorkbenchState,
    window_key: &str,
    ids: &[u64],
    tx: &mut Tx,
) -> usize {
    let count = inline_review_keep_hunks(state, ids);
    if count > 0 {
        tx.instant();
        let _ = inline_review_advance_after_decision(state, window_key, tx);
    }
    count
}

/// Discards (`放弃`) one or more hunks and automatically advances to the next pending item.
pub(crate) fn inline_review_revert_hunks_and_advance(
    state: &mut WorkbenchState,
    window_key: &str,
    ids: &[u64],
    tx: &mut Tx,
) -> Result<usize, String> {
    let count = inline_review_revert_hunks(state, ids)?;
    if count > 0 {
        tx.instant();
        let _ = inline_review_advance_after_decision(state, window_key, tx);
    }
    Ok(count)
}

/// Decides one pending file operation (`Create` / `Rename` / `Export`) and advances.
pub(crate) fn inline_review_decide_proposal_and_advance(
    state: &mut WorkbenchState,
    window_key: &str,
    proposal_id: u64,
    accept: bool,
    tx: &mut Tx,
) -> bool {
    let ok = inline_review_decide_proposal(state, window_key, proposal_id, accept, tx);
    if ok {
        let _ = inline_review_advance_after_decision(state, window_key, tx);
    }
    ok
}

/// Keyboard shortcut handler (`Alt+Enter` = accept, `Alt+Backspace` = discard):
/// decides the currently active review hunk in the active document and auto-advances.
pub(crate) fn inline_review_decide_active_and_advance(
    state: &mut WorkbenchState,
    window_key: &str,
    accept: bool,
    tx: &mut Tx,
) -> bool {
    let Some(doc) = state.active_doc_id(window_key) else {
        return false;
    };
    let Some(target) = state
        .app
        .inline_review
        .navigation(&state.workspace, doc)
        .current
    else {
        return false;
    };
    match target {
        ReviewNavTarget::Hunk(id) => {
            if accept {
                inline_review_keep_hunks_and_advance(state, window_key, &[id], tx) > 0
            } else {
                inline_review_revert_hunks_and_advance(state, window_key, &[id], tx).unwrap_or(0)
                    > 0
            }
        }
        // File operations require explicit Allow/Reject in the bottom Agent Review drawer.
        ReviewNavTarget::ProposalFile(_) => false,
    }
}

/// Unified global `全部采纳` (`accept = true`) / `全部放弃` (`accept = false`)
/// covering all pending inline hunks AND all pending file operations.
pub(crate) fn inline_review_decide_all_unified(
    state: &mut WorkbenchState,
    window_key: &str,
    accept: bool,
    tx: &mut Tx,
) {
    tx.instant();
    if accept {
        let _ = inline_review_keep_all(state);
    } else {
        let _ = inline_review_revert_all(state);
    }
    if state.workspace.agent().proposals().next().is_some() {
        let _ = inline_review_decide_all_proposals(state, window_key, accept, tx);
    }
    state.app.inline_review.set_peek_original(false);
}

/// Unified per-file `采纳此文件` / `放弃此文件` triggered from the bottom drawer.
pub(crate) fn inline_review_decide_file_unified(
    state: &mut WorkbenchState,
    window_key: &str,
    doc_id: Option<DocumentId>,
    accept: bool,
    tx: &mut Tx,
) {
    tx.instant();
    if let Some(id) = doc_id {
        if accept {
            let _ = inline_review_keep_file(state, id);
        } else {
            let _ = inline_review_revert_file(state, id);
        }
    }
    let _ = inline_review_advance_after_decision(state, window_key, tx);
}

/// Jumps directly to a file or hunk selected from the bottom `Agent Review` drawer,
/// opening its tab and focusing its target without closing the drawer.
pub(crate) fn inline_review_jump_to_file(
    state: &mut WorkbenchState,
    window_key: &str,
    path: WorkspacePath,
    doc_id: Option<DocumentId>,
    first_target: ReviewNavTarget,
    first_range: Range<BufferOffset>,
    tx: &mut Tx,
) {
    tx.instant();
    state.app.inline_review.focus_target(first_target);
    let dest = crate::agent_inline_review::ReviewNavDestination {
        target: first_target,
        document: doc_id,
        path,
        range: first_range,
    };
    let _ = jump_to_destination(state, window_key, dest, tx);
}
