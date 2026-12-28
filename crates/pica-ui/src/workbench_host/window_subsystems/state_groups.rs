//! Grouped per-window popover and per-document ephemeral state owned by [`WindowSubsystems`].

use pica_editor::PaneId;
use pica_workspace::{BookmarkRecord, DocumentId};

use super::WindowSubsystems;
use crate::bookmarks::BookmarksPopoverState;
use crate::definitions::DefinitionPopover;
use crate::dock::PaneSlotId;
use crate::editor_decorations::QuickFixPopover;
use crate::workbench_host::{CodeLanguagePopover, LocationSiblingPopover, TabContextMenuState};

/// Single active floating popover owned directly by [`WindowSubsystems`].
///
/// Mutually exclusive by construction: opening one replaces any prior popover
/// and closes subsystem-owned transient popovers (`slash_menu`, `spell`,
/// `notifications`, `table_menu`, and in-window menubar dropdowns).
pub(crate) enum ActivePopover {
    TabOverflow(PaneSlotId),
    TabContextMenu(TabContextMenuState),
    CodeLang(Box<CodeLanguagePopover>),
    LocationSiblings(LocationSiblingPopover),
    Bookmarks(BookmarksPopoverState),
    ImageProps(Box<crate::image_popover::ImagePropsPopover>),
    Stats,
    Definition(DefinitionPopover),
    QuickFix(QuickFixPopover),
    ProjectionMenu {
        doc_id: DocumentId,
        pane_slot: Option<PaneSlotId>,
    },
    ReviewChangesList,
}

/// Ephemeral per-document UI state automatically purged when a document closes.
#[derive(Clone, Debug, Default)]
pub(crate) struct DocEphemeralState {
    /// Only explicit metadata disclosures expand, independently in split panes.
    pub(crate) expanded_frontmatter: std::collections::BTreeSet<PaneId>,
    /// Document glossary block indices currently expanded in Live/Reading view.
    pub(crate) expanded_glossary_blocks: std::collections::BTreeSet<usize>,
    /// Custom collapsible block start indices toggled by the user.
    pub(crate) toggled_custom_blocks: std::collections::BTreeSet<usize>,
    /// Collapsible callout block indices toggled by the user.
    pub(crate) toggled_callouts: std::collections::BTreeSet<usize>,
    /// Collapsible HTML `<details>` block start indices toggled by the user.
    pub(crate) toggled_details_blocks: std::collections::BTreeSet<usize>,
    /// Collapsible heading section block indices toggled ephemerally.
    pub(crate) toggled_heading_sections: std::collections::BTreeSet<usize>,
    /// Ephemeral code-block soft-wrap overrides outside Workspace mode.
    pub(crate) ephemeral_code_wrap: std::collections::BTreeSet<(usize, usize)>,
    /// Ephemeral code-block fold overrides outside Workspace mode.
    pub(crate) ephemeral_folded_code: std::collections::BTreeSet<(usize, usize)>,
    /// Ephemeral line bookmarks when `.pica-meta` sidecar is disabled.
    pub(crate) ephemeral_bookmarks: Vec<BookmarkRecord>,
    /// Most recently added or jumped-to bookmark ID for quick jump-back indicator.
    pub(crate) last_bookmark_id: Option<String>,
    /// Last save failure message shown in Document Location bar with Retry.
    pub(crate) save_error: Option<String>,
    /// Whether the top Disk Conflict banner was explicitly hidden by the user.
    pub(crate) conflict_hidden: bool,
    /// Whether the backing path is currently missing on disk (moved or deleted).
    pub(crate) missing_on_disk: bool,
    /// Last save completion timestamp on Rune's monotonic clock (seconds).
    pub(crate) last_saved_at: Option<f64>,
}

impl WindowSubsystems {
    /// Replaces the active popover and dismisses subsystem-owned transient popovers.
    pub(crate) fn set_popover(&mut self, popover: ActivePopover) {
        self.close_transient_popovers();
        self.active_popover = Some(popover);
    }

    pub(crate) fn clear_popover(&mut self) {
        self.active_popover = None;
    }

    pub(crate) fn tab_overflow_open(&self) -> Option<PaneSlotId> {
        match &self.active_popover {
            Some(ActivePopover::TabOverflow(slot)) => Some(*slot),
            _ => None,
        }
    }

    pub(crate) fn tab_context_menu(&self) -> Option<&TabContextMenuState> {
        match &self.active_popover {
            Some(ActivePopover::TabContextMenu(menu)) => Some(menu),
            _ => None,
        }
    }

    pub(crate) fn code_lang_popover(&self) -> Option<&CodeLanguagePopover> {
        match &self.active_popover {
            Some(ActivePopover::CodeLang(pop)) => Some(pop.as_ref()),
            _ => None,
        }
    }

    pub(crate) fn code_lang_popover_mut(&mut self) -> Option<&mut CodeLanguagePopover> {
        match &mut self.active_popover {
            Some(ActivePopover::CodeLang(pop)) => Some(pop.as_mut()),
            _ => None,
        }
    }

    pub(crate) fn location_siblings(&self) -> Option<&LocationSiblingPopover> {
        match &self.active_popover {
            Some(ActivePopover::LocationSiblings(pop)) => Some(pop),
            _ => None,
        }
    }

    pub(crate) fn location_siblings_mut(&mut self) -> Option<&mut LocationSiblingPopover> {
        match &mut self.active_popover {
            Some(ActivePopover::LocationSiblings(pop)) => Some(pop),
            _ => None,
        }
    }

    pub(crate) fn bookmarks_popover(&self) -> Option<&BookmarksPopoverState> {
        match &self.active_popover {
            Some(ActivePopover::Bookmarks(pop)) => Some(pop),
            _ => None,
        }
    }

    pub(crate) fn bookmarks_popover_mut(&mut self) -> Option<&mut BookmarksPopoverState> {
        match &mut self.active_popover {
            Some(ActivePopover::Bookmarks(pop)) => Some(pop),
            _ => None,
        }
    }

    pub(crate) fn image_props_popover(&self) -> Option<&crate::image_popover::ImagePropsPopover> {
        match &self.active_popover {
            Some(ActivePopover::ImageProps(pop)) => Some(pop.as_ref()),
            _ => None,
        }
    }

    pub(crate) fn image_props_popover_mut(
        &mut self,
    ) -> Option<&mut crate::image_popover::ImagePropsPopover> {
        match &mut self.active_popover {
            Some(ActivePopover::ImageProps(pop)) => Some(pop.as_mut()),
            _ => None,
        }
    }

    pub(crate) fn stats_popover_open(&self) -> bool {
        matches!(self.active_popover, Some(ActivePopover::Stats))
    }

    pub(crate) fn clear_popover_take(&mut self) -> Option<ActivePopover> {
        self.active_popover.take()
    }

    pub(crate) fn definition_popover(&self) -> Option<&DefinitionPopover> {
        match &self.active_popover {
            Some(ActivePopover::Definition(pop)) => Some(pop),
            _ => None,
        }
    }

    pub(crate) fn definition_popover_mut(&mut self) -> Option<&mut DefinitionPopover> {
        match &mut self.active_popover {
            Some(ActivePopover::Definition(pop)) => Some(pop),
            _ => None,
        }
    }

    pub(crate) fn quickfix_popover(&self) -> Option<&QuickFixPopover> {
        match &self.active_popover {
            Some(ActivePopover::QuickFix(pop)) => Some(pop),
            _ => None,
        }
    }

    pub(crate) fn projection_menu(&self) -> Option<(DocumentId, Option<PaneSlotId>)> {
        match self.active_popover {
            Some(ActivePopover::ProjectionMenu { doc_id, pane_slot }) => Some((doc_id, pane_slot)),
            _ => None,
        }
    }

    pub(crate) fn review_changes_menu_open(&self) -> bool {
        matches!(self.active_popover, Some(ActivePopover::ReviewChangesList))
    }

    pub(crate) fn doc_ephemeral(&self, id: DocumentId) -> Option<&DocEphemeralState> {
        self.doc_ephemeral.get(&id)
    }

    pub(crate) fn doc_ephemeral_mut(&mut self, id: DocumentId) -> &mut DocEphemeralState {
        self.doc_ephemeral.entry(id).or_default()
    }

    pub(crate) fn purge_doc_ephemeral(&mut self, id: DocumentId) {
        self.doc_ephemeral.remove(&id);
    }

    pub(crate) fn has_save_error(&self, id: DocumentId) -> bool {
        self.doc_ephemeral
            .get(&id)
            .is_some_and(|e| e.save_error.is_some())
    }

    pub(crate) fn save_error(&self, id: DocumentId) -> Option<&str> {
        self.doc_ephemeral
            .get(&id)
            .and_then(|e| e.save_error.as_deref())
    }

    pub(crate) fn is_conflict_hidden(&self, id: DocumentId) -> bool {
        self.doc_ephemeral
            .get(&id)
            .is_some_and(|e| e.conflict_hidden)
    }

    pub(crate) fn is_missing_on_disk(&self, id: DocumentId) -> bool {
        self.doc_ephemeral
            .get(&id)
            .is_some_and(|e| e.missing_on_disk)
    }

    pub(crate) fn last_saved_at(&self, id: DocumentId) -> Option<f64> {
        self.doc_ephemeral.get(&id).and_then(|e| e.last_saved_at)
    }

    pub(crate) fn clear_save_status(&mut self, id: DocumentId) {
        if let Some(eph) = self.doc_ephemeral.get_mut(&id) {
            eph.save_error = None;
            eph.conflict_hidden = false;
            eph.missing_on_disk = false;
        }
    }

    pub(crate) fn clear_conflict_and_missing(&mut self, id: DocumentId) {
        if let Some(eph) = self.doc_ephemeral.get_mut(&id) {
            eph.conflict_hidden = false;
            eph.missing_on_disk = false;
        }
    }
}
