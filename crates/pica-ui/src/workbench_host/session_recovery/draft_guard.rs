//! Save prompts for drafts that are not part of a Markdown buffer.
use super::super::{
    DocumentId, PaneTab, PendingDirtyAction, UnsavedContent, UnsavedPrompt, WorkbenchState,
};
use crate::state::{MAIN_WINDOW_KEY, WindowState};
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

fn closes_tab(w: &WindowState, action: &PendingDirtyAction, tab: &PaneTab) -> bool {
    use PendingDirtyAction as A;
    let slot = match action {
        A::CloseDocument(id) if tab == &PaneTab::Document(*id) => w.sub.dock.active_pane,
        A::ClosePaneTab { slot, tab: closing } if tab == closing => *slot,
        A::CloseManyTabs { slot, tabs } if tabs.contains(tab) => *slot,
        A::ClosePane(slot) if w.sub.dock.panes.get(slot).is_some_and(|p| p.contains(tab)) => *slot,
        _ => return false,
    };
    !w.sub
        .dock
        .panes
        .iter()
        .any(|(&other, pane)| other != slot && pane.contains(tab))
}

/// Closing one of several views keeps the window's composer. A session
/// replacement loses every affected window's drafts, including inactive tabs.
pub(crate) fn guard_drafts(
    state: &mut WorkbenchState,
    key: &str,
    action: &PendingDirtyAction,
    tx: &mut Tx,
) -> bool {
    use PendingDirtyAction as A;
    let local_tabs = matches!(
        action,
        A::CloseDocument(_) | A::ClosePaneTab { .. } | A::CloseManyTabs { .. } | A::ClosePane(_)
    );
    let local_only = local_tabs || matches!(action, A::CloseWindow) && key != MAIN_WINDOW_KEY;
    let mut documents: Vec<DocumentId> = vec![];
    let mut studio = None;
    for (owner, w) in &state.windows {
        if local_only && owner != key {
            continue;
        }
        if w.syntax_studio.is_dirty()
            && (!local_tabs || closes_tab(w, action, &PaneTab::SyntaxStudio))
        {
            studio = Some(owner.clone());
            break;
        }
        let sub = &w.sub;
        let active = sub.sidecar.active().map(|a| a.doc_id);
        for &id in w.pane.tabs().tabs() {
            if sub.comments_panel.has_draft_for(id, active)
                && (!local_tabs || closes_tab(w, action, &PaneTab::Document(id)))
                && !documents.contains(&id)
            {
                documents.push(id);
            }
        }
    }
    let content = if let Some(owner) = studio {
        documents.clear();
        UnsavedContent::SyntaxStudio { owner }
    } else if !documents.is_empty() {
        UnsavedContent::Comments
    } else {
        return false;
    };
    mount_unsaved(
        state,
        key,
        UnsavedPrompt {
            content,
            documents,
            action: action.clone(),
        },
        tx,
    );
    true
}
