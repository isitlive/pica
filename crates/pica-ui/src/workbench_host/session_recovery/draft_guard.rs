//! Save and review guards for pending Agent changes and drafts outside Markdown buffers.
use super::super::mode_dock::is_document_last_pane_if_slot_closed;
use super::super::{PendingDirtyAction, UnsavedContent, UnsavedPrompt, WorkbenchState};
use crate::dock::PaneTab;
use crate::state::MAIN_WINDOW_KEY;
use pica_workspace::DocumentId;
use rune::Tx;

pub(crate) fn mount_unsaved(
    state: &mut WorkbenchState,
    key: &str,
    prompt: UnsavedPrompt,
    tx: &mut Tx,
) {
    state.with_window_ctx(key, |ctx| {
        ctx.prepare_modal_mount(
            crate::ui_layers::ActiveModalLayer::UnsavedPrompt,
            ctx.window.sub.unsaved_prompt.is_some(),
            Some(tx),
        );
        ctx.window.sub.unsaved_prompt = Some(prompt);
        tx.focus_when_shown("unsaved-prompt-cancel", true);
    });
}

pub(super) fn document_scope(
    state: &WorkbenchState,
    key: &str,
    action: &PendingDirtyAction,
) -> (Vec<DocumentId>, bool) {
    use PendingDirtyAction as A;
    match action {
        A::CloseDocument(id) => {
            let is_last = state
                .workspace
                .document(*id)
                .is_none_or(|doc| doc.pane_ids().count() <= 1);
            (if is_last { vec![*id] } else { Vec::new() }, false)
        }
        A::ClosePaneTab { slot, tab } => match tab {
            PaneTab::Document(id)
                if is_document_last_pane_if_slot_closed(state, key, *slot, *id) =>
            {
                (vec![*id], false)
            }
            _ => (Vec::new(), false),
        },
        A::CloseManyTabs { slot, tabs } => {
            let mut docs = Vec::new();
            for tab in tabs {
                if let PaneTab::Document(id) = tab
                    && is_document_last_pane_if_slot_closed(state, key, *slot, *id)
                    && !docs.contains(id)
                {
                    docs.push(*id);
                }
            }
            (docs, false)
        }
        A::ClosePane(slot) => {
            let docs = state
                .with_window(key, |w| {
                    w.sub.dock.panes.get(slot).map(|pane| {
                        pane.all_tabs()
                            .into_iter()
                            .filter_map(|tab| match tab {
                                PaneTab::Document(id)
                                    if is_document_last_pane_if_slot_closed(
                                        state, key, *slot, id,
                                    ) =>
                                {
                                    Some(id)
                                }
                                _ => None,
                            })
                            .collect()
                    })
                })
                .flatten()
                .unwrap_or_default();
            (docs, false)
        }
        A::CloseWindow if key != MAIN_WINDOW_KEY => {
            let docs = state
                .with_window(key, |w| {
                    w.pane
                        .tabs()
                        .tabs()
                        .iter()
                        .copied()
                        .filter(|&id| state.doc_only_in_window(key, id))
                        .collect()
                })
                .unwrap_or_default();
            (docs, false)
        }
        A::CloseWindow
        | A::SwitchWorkspace { .. }
        | A::OpenSingleFile { .. }
        | A::StartQuickNote
        | A::OpenInboxNote { .. }
        | A::ShowLauncher
        | A::QuitApp => (
            state.workspace.open_documents().map(|(id, _)| id).collect(),
            true,
        ),
    }
}

/// Guards pending Agent reviews (inline hunks + staged file ops) and unsaved
/// Syntax Studio edits before any destructive tab close, workspace switch, or exit.
pub(crate) fn guard_drafts(
    state: &mut WorkbenchState,
    key: &str,
    action: &PendingDirtyAction,
    tx: &mut Tx,
) -> bool {
    let (candidates, is_workspace_wide) = document_scope(state, key, action);
    let pending_docs: Vec<DocumentId> = candidates
        .into_iter()
        .filter(|&id| state.app.inline_review.has_pending_for(id))
        .collect();
    let hunk_count: usize = pending_docs
        .iter()
        .map(|&id| state.app.inline_review.pending_count_for(id))
        .sum();
    let file_op_count = if is_workspace_wide {
        state.workspace.agent().proposals().count()
    } else {
        0
    };
    if hunk_count > 0 || file_op_count > 0 {
        mount_unsaved(
            state,
            key,
            UnsavedPrompt {
                content: UnsavedContent::PendingAgentReview {
                    hunk_count,
                    file_op_count,
                    include_proposals: is_workspace_wide,
                },
                documents: pending_docs,
                action: action.clone(),
            },
            tx,
        );
        return true;
    }

    use PendingDirtyAction as A;
    let local_tabs = matches!(
        action,
        A::CloseDocument(_) | A::ClosePaneTab { .. } | A::CloseManyTabs { .. } | A::ClosePane(_)
    );
    if local_tabs {
        return false;
    }
    let local_only = matches!(action, A::CloseWindow) && key != MAIN_WINDOW_KEY;
    let mut studio = None;
    for (owner, w) in &state.windows {
        if local_only && owner != key {
            continue;
        }
        if w.syntax_studio.is_dirty() {
            studio = Some(owner.clone());
            break;
        }
    }
    let Some(owner) = studio else {
        return false;
    };
    mount_unsaved(
        state,
        key,
        UnsavedPrompt {
            content: UnsavedContent::SyntaxStudio { owner },
            documents: Vec::new(),
            action: action.clone(),
        },
        tx,
    );
    true
}
