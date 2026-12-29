//! Save prompts for drafts that are not part of a Markdown buffer.
use super::super::{PendingDirtyAction, UnsavedContent, UnsavedPrompt, WorkbenchState};
use crate::state::MAIN_WINDOW_KEY;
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

/// Guards unsaved Syntax Studio edits before session-wide navigation or exit.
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
