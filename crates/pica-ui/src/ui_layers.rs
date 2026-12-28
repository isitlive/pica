//! Single-authority UI overlay layer arbitration for Pica windows.
//!
//! Enforces two structural hierarchy invariants derived directly from
//! [`OverlayKind::ALL_BY_Z_DESC`]:
//! 1. **At most one blocking modal/drawer** renders at a time (`ActiveModalLayer`).
//! 2. **At most one anchored popover/menu** renders at a time (`ActivePopoverLayer`),
//!    and **zero** popovers render whenever any blocking modal is active.

#[path = "ui_layers_keys.rs"]
mod ui_layers_keys;

pub(crate) use self::ui_layers_keys::{
    OverlayKeyInput, OverlayKeyResolution, OverlayKind, OverlayPaletteShortcut, resolve_overlay_key,
};

use crate::state::{WindowState, WorkbenchState};

/// Priority-ordered blocking modal / drawer / confirmation layers.
///
/// Only the highest-priority active variant mounts visually on any frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ActiveModalLayer {
    PluginApproval,
    UnsavedPrompt,
    DiscardRecovery,
    /// Child manager that may launch over `PublishWizard` or `SiteExport`.
    SiteVisibility,
    MoveToWorkspace,
    LocalHistory,
    GlossaryBrowser,
    PublishWizard,
    PublishRemoveConfirm,
    PublishCenter,
    GitHubDialog,
    FeishuModal,
    Comparison,
    SiteExport,
    FilesDialog,
    SyntaxStudioGuard,
    RichBlockEditor,
    AgentDraft,
    ExportDrawer,
    QuickOpen,
    CommandPalette,
}

/// Priority-ordered anchored floating popover / menu layers.
///
/// Suppressed unconditionally whenever [`resolve_active_modal`] is `Some(_)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ActivePopoverLayer {
    TabOverflow,
    TabContextMenu,
    CodeLang,
    LocationSiblings,
    Bookmarks,
    ImageProps,
    Definition,
    Spell,
    QuickFix,
    SlashMenu,
    NotificationCenter,
    TaskCenter,
    StatsPopover,
    ReviewChangesList,
    ProjectionMenu,
    TableMenu,
    MenubarMenu,
    FileMenu,
}

/// Resolves the single active blocking modal layer for `window_key`, if any.
#[must_use]
pub(crate) fn resolve_active_modal(
    state: &WorkbenchState,
    window: &WindowState,
    window_key: &str,
) -> Option<ActiveModalLayer> {
    let github_owns = state.app.github.has_dialog()
        && state
            .app
            .github
            .owns_window(window_key, |k| state.windows.contains_key(k));
    window
        .compute_overlay_set(github_owns, true, |doc_id| {
            state.workspace.document_path(doc_id).is_some()
                && state.workspace.document(doc_id).is_some()
        })
        .first_modal()
}

/// Resolves the single active anchored popover/menu layer for `window_key`.
///
/// Always returns `None` while any [`ActiveModalLayer`] is active so transient
/// popovers never float behind or collide with blocking dialogs.
#[must_use]
pub(crate) fn resolve_active_popover(
    state: &WorkbenchState,
    window: &WindowState,
    window_key: &str,
) -> Option<ActivePopoverLayer> {
    let github_owns = state.app.github.has_dialog()
        && state
            .app
            .github
            .owns_window(window_key, |k| state.windows.contains_key(k));
    let set = window.compute_overlay_set(github_owns, true, |doc_id| {
        state.workspace.document_path(doc_id).is_some()
            && state.workspace.document(doc_id).is_some()
    });
    if set.first_modal().is_some() {
        return None;
    }
    set.first_popover()
}

/// Resolves the single active popover layer using only `&WindowState`, returning
/// `None` if any window-local blocking modal is open.
#[must_use]
pub(crate) fn resolve_window_popover_unblocked(window: &WindowState) -> Option<ActivePopoverLayer> {
    let set = window.compute_overlay_set(false, true, |_| true);
    if set.first_modal().is_some() {
        return None;
    }
    set.first_popover()
}

impl WindowState {
    /// Dismisses every transient floating popover, dropdown, and context menu
    /// owned by this window (`sub` popovers + `file_menu_open`).
    pub(crate) fn dismiss_all_popovers(&mut self) {
        self.sub.close_transient_popovers();
        self.file_menu_open = false;
    }

    /// Dismisses competing transient modals and all popovers before mounting
    /// `keep` (or switching primary surfaces when `keep` is `None`).
    ///
    /// Preserves critical user-consent gates (`UnsavedPrompt`, `DiscardRecovery`,
    /// `PluginApproval`) and parent workflows when launching `SiteVisibility`.
    pub(crate) fn dismiss_competing_transient_modals(&mut self, keep: Option<ActiveModalLayer>) {
        self.dismiss_all_popovers();

        if keep != Some(ActiveModalLayer::CommandPalette) {
            self.palette.close();
        }
        if keep != Some(ActiveModalLayer::QuickOpen) {
            self.sub.quick_open.close();
        }
        if keep != Some(ActiveModalLayer::ExportDrawer) {
            self.sub.export_panel.close();
        }
        if keep != Some(ActiveModalLayer::GlossaryBrowser) {
            self.sub.glossary_browser.close();
        }
        if keep != Some(ActiveModalLayer::LocalHistory) {
            self.sub.history_ui.dismiss();
            self.sub.artifacts.set_visible(false, None);
        }
        if keep != Some(ActiveModalLayer::MoveToWorkspace) {
            self.sub.move_to_workspace_modal = None;
        }
        if keep != Some(ActiveModalLayer::Comparison) {
            self.sub.comparison.close();
        }
        if keep != Some(ActiveModalLayer::SiteVisibility) {
            self.sub.site_visibility.close();
        }
        if keep != Some(ActiveModalLayer::PublishCenter)
            && keep != Some(ActiveModalLayer::PublishRemoveConfirm)
        {
            self.sub.publish_sidebar.close();
        }
        if keep != Some(ActiveModalLayer::RichBlockEditor) {
            self.sub.rich_editor.cancel();
        }
        if keep != Some(ActiveModalLayer::AgentDraft) {
            self.agent_draft = None;
        }
    }
}
