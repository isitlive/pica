//! Authoritative overlay z-order table, blocking-input check, and Escape /
//! palette key routing for Pica windows.

use pica_workbench::plugins::ids as plugin_ids;
use pica_workbench::write_gate::HostWriteContext;
use pica_workspace::DocumentId;

use super::{ActiveModalLayer, ActivePopoverLayer};
use crate::state::WindowState;
use crate::workbench_chrome::effective_surface;
use crate::workbench_host::ActiveSurface;

/// Every floating overlay, popover, drawer, and modal managed by Pica windows,
/// ordered strictly from highest to lowest visual z-order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub(crate) enum OverlayKind {
    TabOverflow = 0,
    TabContextMenu = 1,
    PluginApprovalModal = 2,
    UnsavedPrompt = 3,
    DiscardRecoveryConfirm = 4,
    CodeLangPopover = 5,
    LocationSiblings = 6,
    MoveToWorkspaceModal = 7,
    HistoryModal = 8,
    GlossaryBrowser = 9,
    DefinitionPopover = 10,
    SpellPopover = 11,
    QuickFixPopover = 12,
    NotificationCenter = 13,
    PublishWizard = 14,
    PublishRemoveConfirm = 15,
    GitHubDialog = 16,
    FeishuModal = 17,
    ComparisonDialog = 18,
    SiteExport = 19,
    SiteVisibility = 20,
    FilesDialog = 21,
    SyntaxStudioGuard = 22,
    ExportDrawer = 23,
    QuickOpen = 24,
    CommandPalette = 25,
    FileMenu = 26,
    FindBar = 27,
    SettingsOverlay = 28,
    SyntaxStudioOverlay = 29,
    RichBlockEditor = 30,
    SlashMenu = 31,
    BookmarksPopover = 32,
    ReviewChangesList = 33,
    ProjectionMenu = 34,
    TableMenu = 35,
    MenubarMenu = 36,
    PublishCenter = 37,
}

impl OverlayKind {
    /// All overlay variants in strict highest-to-lowest z-order.
    pub(crate) const ALL_BY_Z_DESC: [Self; 38] = [
        Self::TabOverflow,
        Self::TabContextMenu,
        Self::PluginApprovalModal,
        Self::UnsavedPrompt,
        Self::DiscardRecoveryConfirm,
        Self::SiteVisibility,
        Self::CodeLangPopover,
        Self::LocationSiblings,
        Self::BookmarksPopover,
        Self::MoveToWorkspaceModal,
        Self::HistoryModal,
        Self::GlossaryBrowser,
        Self::DefinitionPopover,
        Self::SpellPopover,
        Self::QuickFixPopover,
        Self::SlashMenu,
        Self::NotificationCenter,
        Self::ReviewChangesList,
        Self::ProjectionMenu,
        Self::TableMenu,
        Self::MenubarMenu,
        Self::PublishWizard,
        Self::PublishRemoveConfirm,
        Self::PublishCenter,
        Self::GitHubDialog,
        Self::FeishuModal,
        Self::ComparisonDialog,
        Self::SiteExport,
        Self::FilesDialog,
        Self::SyntaxStudioGuard,
        Self::RichBlockEditor,
        Self::ExportDrawer,
        Self::QuickOpen,
        Self::CommandPalette,
        Self::FileMenu,
        Self::FindBar,
        Self::SettingsOverlay,
        Self::SyntaxStudioOverlay,
    ];

    /// Maps blocking modal variants to [`ActiveModalLayer`].
    #[must_use]
    pub(crate) const fn as_modal(self) -> Option<ActiveModalLayer> {
        Some(match self {
            Self::PluginApprovalModal => ActiveModalLayer::PluginApproval,
            Self::UnsavedPrompt => ActiveModalLayer::UnsavedPrompt,
            Self::DiscardRecoveryConfirm => ActiveModalLayer::DiscardRecovery,
            Self::SiteVisibility => ActiveModalLayer::SiteVisibility,
            Self::MoveToWorkspaceModal => ActiveModalLayer::MoveToWorkspace,
            Self::HistoryModal => ActiveModalLayer::LocalHistory,
            Self::GlossaryBrowser => ActiveModalLayer::GlossaryBrowser,
            Self::PublishWizard => ActiveModalLayer::PublishWizard,
            Self::PublishRemoveConfirm => ActiveModalLayer::PublishRemoveConfirm,
            Self::PublishCenter => ActiveModalLayer::PublishCenter,
            Self::GitHubDialog => ActiveModalLayer::GitHubDialog,
            Self::FeishuModal => ActiveModalLayer::FeishuModal,
            Self::ComparisonDialog => ActiveModalLayer::Comparison,
            Self::SiteExport => ActiveModalLayer::SiteExport,
            Self::FilesDialog => ActiveModalLayer::FilesDialog,
            Self::SyntaxStudioGuard => ActiveModalLayer::SyntaxStudioGuard,
            Self::RichBlockEditor => ActiveModalLayer::RichBlockEditor,
            Self::ExportDrawer => ActiveModalLayer::ExportDrawer,
            Self::QuickOpen => ActiveModalLayer::QuickOpen,
            Self::CommandPalette => ActiveModalLayer::CommandPalette,
            _ => return None,
        })
    }

    /// Maps anchored popover/menu variants to [`ActivePopoverLayer`].
    #[must_use]
    pub(crate) const fn as_popover(self) -> Option<ActivePopoverLayer> {
        Some(match self {
            Self::TabOverflow => ActivePopoverLayer::TabOverflow,
            Self::TabContextMenu => ActivePopoverLayer::TabContextMenu,
            Self::CodeLangPopover => ActivePopoverLayer::CodeLang,
            Self::LocationSiblings => ActivePopoverLayer::LocationSiblings,
            Self::BookmarksPopover => ActivePopoverLayer::Bookmarks,
            Self::DefinitionPopover => ActivePopoverLayer::Definition,
            Self::SpellPopover => ActivePopoverLayer::Spell,
            Self::QuickFixPopover => ActivePopoverLayer::QuickFix,
            Self::SlashMenu => ActivePopoverLayer::SlashMenu,
            Self::NotificationCenter => ActivePopoverLayer::NotificationCenter,
            Self::ReviewChangesList => ActivePopoverLayer::ReviewChangesList,
            Self::ProjectionMenu => ActivePopoverLayer::ProjectionMenu,
            Self::TableMenu => ActivePopoverLayer::TableMenu,
            Self::MenubarMenu => ActivePopoverLayer::MenubarMenu,
            Self::FileMenu => ActivePopoverLayer::FileMenu,
            _ => return None,
        })
    }

    /// Whether mounting this overlay blocks background editor keyboard, paste,
    /// IME, and mutating plugin commits.
    #[must_use]
    pub(crate) const fn blocks_editor_input(self) -> bool {
        matches!(
            self,
            Self::PluginApprovalModal
                | Self::UnsavedPrompt
                | Self::DiscardRecoveryConfirm
                | Self::MoveToWorkspaceModal
                | Self::HistoryModal
                | Self::GlossaryBrowser
                | Self::PublishWizard
                | Self::PublishRemoveConfirm
                | Self::PublishCenter
                | Self::GitHubDialog
                | Self::FeishuModal
                | Self::ComparisonDialog
                | Self::SiteExport
                | Self::SiteVisibility
                | Self::FilesDialog
                | Self::RichBlockEditor
                | Self::ExportDrawer
                | Self::QuickOpen
                | Self::CommandPalette
                | Self::SettingsOverlay
                | Self::SyntaxStudioOverlay
        )
    }

    const fn bit(self) -> u64 {
        1u64 << (self as u8)
    }
}

/// Compact zero-allocation bitset of overlays currently mounted on one window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct ActiveOverlaySet(u64);

impl ActiveOverlaySet {
    #[must_use]
    pub(crate) const fn empty() -> Self {
        Self(0)
    }

    pub(crate) fn set(&mut self, kind: OverlayKind, active: bool) {
        if active {
            self.0 |= kind.bit();
        } else {
            self.0 &= !kind.bit();
        }
    }

    #[must_use]
    pub(crate) const fn is_active(self, kind: OverlayKind) -> bool {
        (self.0 & kind.bit()) != 0
    }

    #[must_use]
    pub(crate) fn first_modal(self) -> Option<ActiveModalLayer> {
        OverlayKind::ALL_BY_Z_DESC
            .into_iter()
            .find_map(|kind| self.is_active(kind).then(|| kind.as_modal()).flatten())
    }

    #[must_use]
    pub(crate) fn first_popover(self) -> Option<ActivePopoverLayer> {
        OverlayKind::ALL_BY_Z_DESC
            .into_iter()
            .find_map(|kind| self.is_active(kind).then(|| kind.as_popover()).flatten())
    }

    #[must_use]
    pub(crate) fn blocks_editor_input(self) -> bool {
        if self.0 == 0 {
            return false;
        }
        OverlayKind::ALL_BY_Z_DESC
            .iter()
            .any(|&kind| self.is_active(kind) && kind.blocks_editor_input())
    }
}

/// Normalized palette/quick-open shortcut intent extracted from a host key event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OverlayPaletteShortcut {
    #[default]
    None,
    Dismiss,
    SwitchToPalette,
    SwitchToQuickOpen,
}

/// Key input snapshot fed to [`resolve_overlay_key`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OverlayKeyInput {
    pub is_escape: bool,
    pub is_plain_escape: bool,
    pub has_global_mod: bool,
    pub text_focused: bool,
    pub key_repeat: bool,
    pub move_ws_choosing_target: bool,
    pub export_format_picker_open: bool,
    pub export_pending_overwrite: bool,
    pub palette_shortcut: OverlayPaletteShortcut,
}

/// Authoritative routing outcome produced by [`resolve_overlay_key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OverlayKeyResolution {
    PassThrough,
    DelegateToMountedOverlay,
    CloseOverlay {
        kind: OverlayKind,
        restore_focus: bool,
    },
    CloseMoveWorkspaceTargetPicker,
    CancelExportOverwrite,
    SwitchQuickOpenToPalette,
    SwitchPaletteToQuickOpen,
    ConsumeNoop,
}

/// Routes a key event through active overlays in strict reverse visual z-order
/// matching `mount_overlays`.
#[must_use]
pub(crate) fn resolve_overlay_key(
    overlays: ActiveOverlaySet,
    input: OverlayKeyInput,
) -> OverlayKeyResolution {
    if let Some(kind) = first_active(
        overlays,
        &[OverlayKind::TabOverflow, OverlayKind::TabContextMenu],
    ) {
        return anchored_popover_rule(kind, input, false);
    }

    if first_active(
        overlays,
        &[
            OverlayKind::PluginApprovalModal,
            OverlayKind::UnsavedPrompt,
            OverlayKind::DiscardRecoveryConfirm,
        ],
    )
    .is_some()
    {
        return OverlayKeyResolution::DelegateToMountedOverlay;
    }

    if overlays.is_active(OverlayKind::CodeLangPopover) {
        return anchored_popover_rule(OverlayKind::CodeLangPopover, input, true);
    }
    if overlays.is_active(OverlayKind::LocationSiblings) {
        return anchored_popover_rule(OverlayKind::LocationSiblings, input, false);
    }
    if overlays.is_active(OverlayKind::BookmarksPopover) {
        return anchored_popover_rule(OverlayKind::BookmarksPopover, input, true);
    }

    if let Some(kind) = first_active(
        overlays,
        &[
            OverlayKind::MoveToWorkspaceModal,
            OverlayKind::HistoryModal,
            OverlayKind::GlossaryBrowser,
        ],
    ) {
        if input.is_escape {
            if kind == OverlayKind::MoveToWorkspaceModal && input.move_ws_choosing_target {
                return OverlayKeyResolution::CloseMoveWorkspaceTargetPicker;
            }
            return OverlayKeyResolution::CloseOverlay {
                kind,
                restore_focus: true,
            };
        }
        return OverlayKeyResolution::DelegateToMountedOverlay;
    }

    if let Some(kind) = first_active(
        overlays,
        &[
            OverlayKind::DefinitionPopover,
            OverlayKind::SpellPopover,
            OverlayKind::QuickFixPopover,
            OverlayKind::SlashMenu,
        ],
    ) {
        return anchored_popover_rule(kind, input, false);
    }

    if overlays.is_active(OverlayKind::NotificationCenter) {
        return anchored_popover_rule(OverlayKind::NotificationCenter, input, true);
    }

    if let Some(kind) = first_active(
        overlays,
        &[
            OverlayKind::ReviewChangesList,
            OverlayKind::ProjectionMenu,
            OverlayKind::TableMenu,
        ],
    ) {
        return anchored_popover_rule(kind, input, false);
    }

    if overlays.is_active(OverlayKind::MenubarMenu) {
        return OverlayKeyResolution::PassThrough;
    }

    if first_active(
        overlays,
        &[
            OverlayKind::SiteVisibility,
            OverlayKind::PublishWizard,
            OverlayKind::PublishRemoveConfirm,
            OverlayKind::GitHubDialog,
            OverlayKind::FeishuModal,
            OverlayKind::ComparisonDialog,
            OverlayKind::SiteExport,
            OverlayKind::FilesDialog,
        ],
    )
    .is_some()
    {
        return OverlayKeyResolution::DelegateToMountedOverlay;
    }
    if overlays.is_active(OverlayKind::PublishCenter) {
        return if input.is_escape {
            OverlayKeyResolution::CloseOverlay {
                kind: OverlayKind::PublishCenter,
                restore_focus: true,
            }
        } else {
            OverlayKeyResolution::DelegateToMountedOverlay
        };
    }
    if overlays.is_active(OverlayKind::SyntaxStudioGuard) {
        return if input.is_escape {
            OverlayKeyResolution::CloseOverlay {
                kind: OverlayKind::SyntaxStudioGuard,
                restore_focus: false,
            }
        } else {
            OverlayKeyResolution::DelegateToMountedOverlay
        };
    }
    if overlays.is_active(OverlayKind::RichBlockEditor) {
        return if input.is_escape {
            OverlayKeyResolution::CloseOverlay {
                kind: OverlayKind::RichBlockEditor,
                restore_focus: true,
            }
        } else {
            OverlayKeyResolution::DelegateToMountedOverlay
        };
    }

    if overlays.is_active(OverlayKind::ExportDrawer) {
        if input.is_escape {
            if input.export_format_picker_open {
                return OverlayKeyResolution::DelegateToMountedOverlay;
            }
            if input.export_pending_overwrite {
                return OverlayKeyResolution::CancelExportOverwrite;
            }
            return OverlayKeyResolution::CloseOverlay {
                kind: OverlayKind::ExportDrawer,
                restore_focus: true,
            };
        }
        return OverlayKeyResolution::DelegateToMountedOverlay;
    }

    if let Some(kind) = first_active(
        overlays,
        &[OverlayKind::QuickOpen, OverlayKind::CommandPalette],
    ) {
        return match input.palette_shortcut {
            OverlayPaletteShortcut::Dismiss => {
                if input.key_repeat {
                    OverlayKeyResolution::ConsumeNoop
                } else {
                    OverlayKeyResolution::CloseOverlay {
                        kind,
                        restore_focus: true,
                    }
                }
            }
            OverlayPaletteShortcut::SwitchToPalette => {
                if input.key_repeat {
                    OverlayKeyResolution::ConsumeNoop
                } else {
                    OverlayKeyResolution::SwitchQuickOpenToPalette
                }
            }
            OverlayPaletteShortcut::SwitchToQuickOpen => {
                if input.key_repeat {
                    OverlayKeyResolution::ConsumeNoop
                } else {
                    OverlayKeyResolution::SwitchPaletteToQuickOpen
                }
            }
            OverlayPaletteShortcut::None => OverlayKeyResolution::DelegateToMountedOverlay,
        };
    }

    if overlays.is_active(OverlayKind::FileMenu) {
        return anchored_popover_rule(OverlayKind::FileMenu, input, false);
    }

    if overlays.is_active(OverlayKind::FindBar) && input.is_plain_escape && !input.text_focused {
        return OverlayKeyResolution::CloseOverlay {
            kind: OverlayKind::FindBar,
            restore_focus: true,
        };
    }

    OverlayKeyResolution::PassThrough
}

fn first_active(overlays: ActiveOverlaySet, candidates: &[OverlayKind]) -> Option<OverlayKind> {
    candidates.iter().copied().find(|&k| overlays.is_active(k))
}

fn anchored_popover_rule(
    kind: OverlayKind,
    input: OverlayKeyInput,
    restore_focus: bool,
) -> OverlayKeyResolution {
    if input.is_plain_escape {
        OverlayKeyResolution::CloseOverlay {
            kind,
            restore_focus,
        }
    } else if input.has_global_mod {
        OverlayKeyResolution::DelegateToMountedOverlay
    } else {
        OverlayKeyResolution::PassThrough
    }
}

impl WindowState {
    /// Projects all overlays on this window into [`ActiveOverlaySet`].
    ///
    /// When `guard_visibility` is `true`, applies plugin-enablement, active-surface,
    /// and document-availability guards used by visual layer arbitration.
    #[must_use]
    pub(crate) fn compute_overlay_set(
        &self,
        github_dialog_active: bool,
        guard_visibility: bool,
        doc_available: impl Fn(DocumentId) -> bool,
    ) -> ActiveOverlaySet {
        let sub = &self.sub;
        let plugins = &self.settings_panel.applied_settings().plugins;
        let doc_surface = !guard_visibility || effective_surface(self) == ActiveSurface::Document;
        let active_doc = self.active_document_id();

        let mut set = ActiveOverlaySet::empty();
        set.set(OverlayKind::TabOverflow, sub.tab_overflow_open().is_some());
        set.set(
            OverlayKind::TabContextMenu,
            sub.tab_context_menu().is_some(),
        );
        set.set(
            OverlayKind::PluginApprovalModal,
            sub.plugin_approval_modal.is_some(),
        );
        set.set(OverlayKind::UnsavedPrompt, sub.unsaved_prompt.is_some());
        set.set(
            OverlayKind::DiscardRecoveryConfirm,
            sub.discard_recovery_confirm.is_some(),
        );
        set.set(
            OverlayKind::CodeLangPopover,
            sub.code_lang_popover().is_some(),
        );
        set.set(
            OverlayKind::LocationSiblings,
            sub.location_siblings().is_some(),
        );
        set.set(
            OverlayKind::BookmarksPopover,
            doc_surface && sub.bookmarks_popover().is_some(),
        );
        set.set(
            OverlayKind::MoveToWorkspaceModal,
            sub.move_to_workspace_modal.is_some(),
        );
        set.set(
            OverlayKind::HistoryModal,
            sub.history_ui.open && (!guard_visibility || active_doc.is_some_and(doc_available)),
        );
        set.set(OverlayKind::GlossaryBrowser, sub.glossary_browser.open);
        set.set(
            OverlayKind::DefinitionPopover,
            doc_surface
                && sub.definition_popover().is_some_and(|popover| {
                    !guard_visibility || popover.doc_id.is_none_or(|d| active_doc == Some(d))
                }),
        );
        set.set(
            OverlayKind::SpellPopover,
            doc_surface
                && sub
                    .spell
                    .popover()
                    .is_some_and(|popover| !guard_visibility || active_doc == Some(popover.doc_id)),
        );
        set.set(
            OverlayKind::QuickFixPopover,
            doc_surface
                && sub.quickfix_popover().is_some_and(|popover| {
                    !guard_visibility
                        || (active_doc == Some(popover.doc_id)
                            && sub.problems.active_doc_id() == Some(popover.doc_id)
                            && sub
                                .problems
                                .active_rows()
                                .get(popover.diagnostic_index)
                                .is_some())
                }),
        );
        set.set(
            OverlayKind::SlashMenu,
            doc_surface && sub.slash_menu.is_open(),
        );
        set.set(OverlayKind::NotificationCenter, sub.notifications.is_open());
        set.set(
            OverlayKind::ReviewChangesList,
            doc_surface && sub.review_changes_menu_open(),
        );
        set.set(
            OverlayKind::ProjectionMenu,
            doc_surface && sub.projection_menu().is_some(),
        );
        set.set(OverlayKind::TableMenu, doc_surface && sub.table_menu.open);
        set.set(OverlayKind::MenubarMenu, sub.open_menu.is_some());
        set.set(
            OverlayKind::PublishWizard,
            (!guard_visibility || plugins.enabled(plugin_ids::SITE_PUBLISHING))
                && sub.publish_wizard.is_open(),
        );
        set.set(
            OverlayKind::PublishRemoveConfirm,
            sub.publish_sidebar.confirming_remove(),
        );
        set.set(
            OverlayKind::PublishCenter,
            (!guard_visibility || plugins.enabled(plugin_ids::SITE_PUBLISHING))
                && sub.publish_sidebar.is_open(),
        );
        set.set(
            OverlayKind::GitHubDialog,
            (!guard_visibility || plugins.enabled(plugin_ids::GITHUB)) && github_dialog_active,
        );
        set.set(
            OverlayKind::FeishuModal,
            (!guard_visibility || plugins.enabled(plugin_ids::FEISHU))
                && sub.feishu.modal().is_some(),
        );
        set.set(OverlayKind::ComparisonDialog, sub.comparison.is_open());
        set.set(OverlayKind::SiteExport, sub.site_export.is_active());
        set.set(OverlayKind::SiteVisibility, sub.site_visibility.is_open());
        set.set(
            OverlayKind::FilesDialog,
            sub.files_panel.has_active_dialog(),
        );
        set.set(
            OverlayKind::SyntaxStudioGuard,
            self.syntax_studio.pending_guard.is_some(),
        );
        set.set(OverlayKind::RichBlockEditor, sub.rich_editor.is_open());
        set.set(OverlayKind::ExportDrawer, sub.export_panel.is_open());
        set.set(OverlayKind::QuickOpen, sub.quick_open.is_open());
        set.set(OverlayKind::CommandPalette, self.palette.is_open());
        set.set(
            OverlayKind::FileMenu,
            self.file_menu_open
                && (!guard_visibility || (sub.session_mode.is_single_file() && doc_surface)),
        );
        set.set(OverlayKind::FindBar, self.find.is_open());
        set.set(OverlayKind::SettingsOverlay, self.settings_panel.is_open());
        set.set(
            OverlayKind::SyntaxStudioOverlay,
            self.syntax_studio.is_open(),
        );
        set
    }

    /// Projects all mounted overlays on this window into [`ActiveOverlaySet`].
    #[must_use]
    pub(crate) fn overlay_set(&self, github_dialog_active: bool) -> ActiveOverlaySet {
        self.compute_overlay_set(github_dialog_active, false, |_| true)
    }

    /// Captures the unified write-gate context for this window.
    #[must_use]
    pub(crate) fn host_write_context(
        &self,
        surface_is_document: bool,
        projection_read_only: bool,
        github_dialog_active: bool,
    ) -> HostWriteContext {
        HostWriteContext {
            surface_is_document,
            projection_read_only,
            blocking_overlay_active: self.overlay_set(github_dialog_active).blocks_editor_input(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn site_visibility_outranks_parent_publish_and_export_modals() {
        let z = |target| {
            OverlayKind::ALL_BY_Z_DESC
                .iter()
                .position(|&k| k == target)
                .unwrap_or(usize::MAX)
        };
        assert!(z(OverlayKind::SiteVisibility) < z(OverlayKind::PublishWizard));
        assert!(z(OverlayKind::SiteVisibility) < z(OverlayKind::SiteExport));
    }
}
