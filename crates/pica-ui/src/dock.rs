//! Multi-pane workbench layout powered by `rune_kit::DockLayout` / `Dock`,
//! `rune_kit::TabStrip`, and `pica_workbench::{TabStrip, History, ClosedStack}`.
//!
//! Supports up to [`MAX_PANES`] (4) resizable split panes, all 7 GPUI `PaneTab`
//! variants (including singleton window-level pages), per-pane temporary preview
//! tabs, drag-to-split & tab reorder, tab digit switching (`Mod+1..9`), reopen
//! closed tab (`Mod+Shift+T`), and browser-style Back/Forward navigation.

use pica_editor::{PaneId, ProjectionPolicy};
use pica_workbench::{
    CLOSED_CAP, ClosedStack, HISTORY_CAP, History, Place, TabStrip as CoreTabStrip,
};
use pica_workspace::{DocumentId, WorkspacePath};
use rune_kit::{DockAxis, DockEdge, DockLayout, DockNode, DockPath};
use std::collections::BTreeMap;

/// Maximum simultaneous editor panes in one workbench window (matches GPUI).
pub(crate) const MAX_PANES: usize = 4;

/// Stable identifier of one split pane inside a window's [`DockLayout`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct PaneSlotId(pub u64);

impl PaneSlotId {
    /// Element key prefix for this pane.
    #[must_use]
    pub(crate) fn key(self) -> String {
        format!("pane-{}", self.0)
    }
}

/// Lightweight `Copy` tab handle stored inside [`pica_workbench::TabStrip`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct TabHandle(pub u64);

/// Every tab kind supported in a workbench pane (documents, viewers, and folder gallery).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PaneTab {
    /// Open Markdown or plain-source UTF-8 text document.
    Document(DocumentId),
    /// Read-only PDF viewer tab (`pdf_reader` plugin).
    Pdf(WorkspacePath),
    /// Standalone read-only image / audio / video / binary resource (`media_preview` plugin).
    Resource(WorkspacePath),
    /// Window-level singleton Folder Browser page.
    Folders,
}

impl PaneTab {
    /// Whether only one tab of this kind may exist across all panes of a window.
    #[must_use]
    pub(crate) fn is_singleton(&self) -> bool {
        matches!(self, Self::Folders)
    }

    /// Stable string ID for `rune_kit::TabStrip` identity.
    #[must_use]
    pub(crate) fn tab_key(&self) -> String {
        match self {
            Self::Document(id) => format!("doc:{id:?}"),
            Self::Pdf(path) => format!("pdf:{}", path.as_str()),
            Self::Resource(path) => format!("res:{}", path.as_str()),
            Self::Folders => "page:folders".to_owned(),
        }
    }
}

/// Where a temporary preview tab or navigation jump originated, powering the
/// Document Location bar's Smart Return button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ReturnOrigin {
    /// Return to the tab that was active before previewing.
    Tab(PaneTab),
    /// Return to the Folder Browser at a specific folder.
    Folder {
        /// Folder path.
        folder: String,
    },
}

/// Navigation history entry stored in [`pica_workbench::History`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NavPlace {
    /// A Markdown or text file at a UTF-8 buffer offset.
    Document {
        /// Workspace-relative path (rewritten on rename).
        path: String,
        /// Byte offset.
        offset: usize,
    },
    /// A PDF document at a 1-based page.
    Pdf {
        /// Workspace-relative path.
        path: String,
        /// 1-based page number.
        page: usize,
    },
    /// A standalone resource file.
    Resource {
        /// Workspace-relative path.
        path: String,
    },
    /// The Folder Browser viewing a specific workspace-relative directory (`""` = root, #544).
    Folder {
        /// Normalized workspace-relative directory path (`""` = root).
        folder: String,
    },
}

impl Place for NavPlace {
    fn same_place(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Document {
                    path: a,
                    offset: oa,
                },
                Self::Document {
                    path: b,
                    offset: ob,
                },
            ) => a == b && oa.abs_diff(*ob) < 64,
            (Self::Pdf { path: a, page: pa }, Self::Pdf { path: b, page: pb }) => {
                a == b && pa == pb
            }
            (Self::Resource { path: a }, Self::Resource { path: b }) => a == b,
            (Self::Folder { folder: a }, Self::Folder { folder: b }) => a == b,
            _ => false,
        }
    }
}

/// Snapshot of a closed tab for `Mod+Shift+T` (`ClosedStack`).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ClosedTab {
    /// Original pane slot (falls back to active pane if closed).
    pub pane: PaneSlotId,
    /// Cursor, mode and scroll, or a resource position. Never retains a document.
    pub tab: pica_settings::TabSession,
}

/// Complete multi-pane dock controller for one Rune window.
#[derive(Clone, Debug)]
pub(crate) struct WindowDock {
    next_id: u64,
    /// `rune-kit` dock tree storing pane splits and resizable split ratios.
    pub layout: DockLayout<PaneSlotId>,
    /// Per-pane tabs and editor attachments.
    pub panes: BTreeMap<PaneSlotId, DockPane>,
    /// Currently focused pane.
    pub active_pane: PaneSlotId,
    /// Browser-style navigation history across panes.
    pub history: History<NavPlace>,
    /// Recently closed tabs stack (`Mod+Shift+T`).
    pub closed: ClosedStack<ClosedTab>,
}

impl Default for WindowDock {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowDock {
    /// Creates a window dock starting with one primary pane (`PaneSlotId(1)`).
    #[must_use]
    pub(crate) fn new() -> Self {
        let root = PaneSlotId(1);
        let mut panes = BTreeMap::new();
        panes.insert(root, DockPane::new());
        Self {
            next_id: 2,
            layout: DockLayout::single(root),
            panes,
            active_pane: root,
            history: History::new(HISTORY_CAP),
            closed: ClosedStack::new(CLOSED_CAP),
        }
    }

    /// Ordered pane IDs as laid out in the dock tree.
    #[must_use]
    pub(crate) fn pane_order(&self) -> Vec<PaneSlotId> {
        self.layout.panes().into_iter().copied().collect()
    }

    /// Number of open panes.
    #[must_use]
    pub(crate) fn pane_count(&self) -> usize {
        self.panes.len()
    }

    /// Whether splitting into an additional pane is allowed (`< MAX_PANES`).
    #[must_use]
    pub(crate) fn can_split(&self) -> bool {
        self.panes.len() < MAX_PANES
    }

    pub(crate) fn can_split_active(&self) -> bool {
        self.can_split() && self.active_tab().is_some_and(|tab| !tab.is_singleton())
    }

    /// Active pane read handle.
    #[must_use]
    pub(crate) fn active(&self) -> Option<&DockPane> {
        self.panes.get(&self.active_pane)
    }

    /// Active pane mutable handle.
    #[must_use]
    pub(crate) fn active_mut(&mut self) -> Option<&mut DockPane> {
        self.panes.get_mut(&self.active_pane)
    }

    /// Active tab of the focused pane.
    #[must_use]
    pub(crate) fn active_tab(&self) -> Option<&PaneTab> {
        self.active().and_then(DockPane::active_tab)
    }

    /// Returns the pane slot already hosting `tab`, preferring `active_pane` if present
    /// and otherwise scanning remaining panes in deterministic layout order.
    #[must_use]
    pub(crate) fn pane_containing(&self, tab: &PaneTab) -> Option<PaneSlotId> {
        if self.active().is_some_and(|pane| pane.contains(tab)) {
            return Some(self.active_pane);
        }
        self.pane_order().into_iter().find(|&slot| {
            slot != self.active_pane && self.panes.get(&slot).is_some_and(|pane| pane.contains(tab))
        })
    }

    /// Splits `target` on `edge` (default Right) if under [`MAX_PANES`], focusing
    /// and returning the new [`PaneSlotId`].
    pub(crate) fn split_pane(&mut self, target: PaneSlotId, edge: DockEdge) -> Option<PaneSlotId> {
        if !self.can_split() || !self.panes.contains_key(&target) {
            return None;
        }
        let id = PaneSlotId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        self.panes.insert(id, DockPane::new());
        let _ = self.layout.dock_at_leaf(id, &target, edge, 0.5);
        self.balance_new_split(id);
        self.active_pane = id;
        Some(id)
    }

    /// Closes `target` pane when more than one pane exists, returning its tabs.
    pub(crate) fn close_pane(&mut self, target: PaneSlotId) -> Option<DockPane> {
        if self.panes.len() <= 1 || !self.panes.contains_key(&target) {
            return None;
        }
        let removed = self.panes.remove(&target)?;
        let _ = self.layout.remove(&target);
        if self.active_pane == target
            && let Some(&next) = self.layout.panes().first()
        {
            self.active_pane = *next;
        }
        Some(removed)
    }

    /// Next slot in visual order for keyboard navigation.
    pub(crate) fn next_pane(&self) -> Option<PaneSlotId> {
        let order = self.pane_order();
        if order.len() <= 1 {
            return None;
        }
        let pos = order.iter().position(|&id| id == self.active_pane)?;
        Some(order[(pos + 1) % order.len()])
    }

    /// Updates a split ratio inside `rune_kit::DockLayout`.
    pub(crate) fn set_split_ratio(&mut self, path: &DockPath, ratio: f32) {
        self.layout.set_ratio_in(path.branches(), ratio, 0.15, 0.85);
    }

    /// Opens a singleton window-level page (`Settings`/`Problems`/`Folders`),
    /// activating it in whichever pane already hosts it or opening in `active_pane`.
    pub(crate) fn open_singleton(&mut self, page: PaneTab) {
        if !page.is_singleton() {
            return;
        }
        for (&slot, pane) in &mut self.panes {
            if let Some(handle) = pane.handle_of(&page) {
                pane.strip.activate(handle);
                self.active_pane = slot;
                return;
            }
        }
        if let Some(pane) = self.active_mut() {
            pane.open_tab(page, false, None);
        }
    }

    /// Closes a singleton page wherever it lives across all panes.
    pub(crate) fn close_singleton(&mut self, page: &PaneTab) -> bool {
        let mut closed = false;
        for pane in self.panes.values_mut() {
            closed |= pane.close_tab(page);
        }
        closed
    }

    /// Moves a tab from `from_pane` into `to_pane`.
    pub(crate) fn move_tab(
        &mut self,
        tab: PaneTab,
        from_pane: PaneSlotId,
        to_pane: PaneSlotId,
    ) -> bool {
        // Validate both ends before taking the source out of its strip. A
        // document present in both panes has two independent editor handles.
        if from_pane == to_pane
            || self
                .panes
                .get(&to_pane)
                .is_none_or(|dest| dest.contains(&tab))
        {
            return false;
        }
        let Some(source) = self.panes.get_mut(&from_pane) else {
            return false;
        };
        if !source.contains(&tab) {
            return false;
        }
        let editor_pane_id = if let PaneTab::Document(id) = tab {
            source.editor_panes.remove(&id)
        } else {
            None
        };
        let proj = if let PaneTab::Document(id) = tab {
            source.projections.remove(&id)
        } else {
            None
        };
        source.close_tab(&tab);

        if let Some(dest) = self.panes.get_mut(&to_pane) {
            if let (PaneTab::Document(id), Some(ep)) = (&tab, editor_pane_id) {
                dest.editor_panes.insert(*id, ep);
            }
            if let (PaneTab::Document(id), Some(p)) = (&tab, proj) {
                dest.projections.insert(*id, p);
            }
            dest.open_tab(tab, false, None);
            self.active_pane = to_pane;
            true
        } else {
            false
        }
    }

    /// Rewrites all matching or descendant workspace paths across panes, return origins,
    /// navigation history, and the closed-tab stack after a file or folder rename.
    pub(crate) fn rebase_path(
        &mut self,
        workspace: &pica_workspace::WorkspaceSession,
        from: &str,
        to: &str,
    ) {
        let rewrite_str = |raw: &str| -> Option<String> {
            if raw == from {
                Some(to.to_owned())
            } else {
                raw.strip_prefix(from)
                    .and_then(|s| s.strip_prefix('/'))
                    .map(|rest| format!("{to}/{rest}"))
            }
        };

        for pane in self.panes.values_mut() {
            for tab in pane.entries.values_mut() {
                match tab {
                    PaneTab::Pdf(p) | PaneTab::Resource(p) => {
                        if let Some(updated) = rewrite_str(p.as_str())
                            && let Ok(resolved) = workspace.resolve(&updated)
                        {
                            *p = resolved;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(origin) = &mut pane.return_origin {
                match origin {
                    ReturnOrigin::Tab(PaneTab::Pdf(p) | PaneTab::Resource(p)) => {
                        if let Some(updated) = rewrite_str(p.as_str())
                            && let Ok(resolved) = workspace.resolve(&updated)
                        {
                            *p = resolved;
                        }
                    }
                    ReturnOrigin::Folder { folder } => {
                        if let Some(updated) = rewrite_str(folder) {
                            *folder = updated;
                        }
                    }
                    _ => {}
                }
            }
        }

        self.history.edit_places(|place| match place {
            NavPlace::Document { path, .. }
            | NavPlace::Pdf { path, .. }
            | NavPlace::Resource { path } => {
                if let Some(updated) = rewrite_str(path) {
                    *path = updated;
                }
            }
            NavPlace::Folder { folder } => {
                if !folder.is_empty()
                    && let Some(updated) = rewrite_str(folder)
                {
                    *folder = updated;
                }
            }
        });

        self.closed.edit_items(|closed| {
            if let Some(updated) = rewrite_str(&closed.tab.path) {
                closed.tab.path = updated;
            }
        });
    }
}

// ── geometry.rs ─────────────────────────────────────────────────────────────────
// Nested splits can contain multiple columns on either side of a divider.
// Resolve their minimum widths before building any pane or its toolbar.

type Node = DockNode<PaneSlotId>;
pub(crate) const MIN_COLUMN: f32 = 240.;
pub(crate) const DIVIDER: f32 = 1.;

pub(crate) fn minimum_width(columns: usize) -> f32 {
    columns as f32 * MIN_COLUMN + columns.saturating_sub(1) as f32 * DIVIDER
}

// A hypothetical second leaf lets every entry point test a split without
// moving focus, closing previews or touching document attachments.
fn columns(node: &Node, splitting: Option<PaneSlotId>) -> usize {
    match node {
        DockNode::Leaf(slot) => 1 + usize::from(Some(*slot) == splitting),
        DockNode::Split {
            axis,
            first,
            second,
            ..
        } => {
            let (a, b) = (columns(first, splitting), columns(second, splitting));
            match axis {
                DockAxis::Horizontal => a + b,
                DockAxis::Vertical => a.max(b),
            }
        }
    }
}

// Redistribute previously even columns along the branch that gained a pane.
// Preserve ratios the user changed and leave other branches alone.
fn balance(node: &mut Node, added: PaneSlotId) -> (usize, usize) {
    match node {
        DockNode::Leaf(slot) => (usize::from(*slot != added), 1),
        DockNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (before_a, a) = balance(first, added);
            let (before_b, b) = balance(second, added);
            if *axis == DockAxis::Vertical {
                return (before_a.max(before_b), a.max(b));
            }
            let before = before_a + before_b;
            if before > 1
                && before != a + b
                && (*ratio - before_a as f32 / before as f32).abs() < 0.001
            {
                *ratio = a as f32 / (a + b) as f32;
            }
            (before, a + b)
        }
    }
}

fn widths(axis: DockAxis, width: f32, ratio: f32, first: &Node, second: &Node) -> (f32, f32) {
    if axis == DockAxis::Vertical {
        return (width, width);
    }
    let space = width - DIVIDER;
    let left = minimum_width(columns(first, None));
    let right = minimum_width(columns(second, None));
    let a = (space * ratio).max(left).min(space - right);
    (a, space - a)
}

fn fit(node: &mut Node, width: f32) {
    if let DockNode::Split {
        axis,
        ratio,
        first,
        second,
    } = node
    {
        let (a, b) = widths(*axis, width, *ratio, first, second);
        if *axis == DockAxis::Horizontal {
            *ratio = a / (a + b);
        }
        fit(first, a);
        fit(second, b);
    }
}

fn slot_width(node: &Node, slot: PaneSlotId, width: f32) -> Option<f32> {
    match node {
        DockNode::Leaf(id) => (*id == slot).then_some(width),
        DockNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (a, b) = widths(*axis, width, *ratio, first, second);
            slot_width(first, slot, a).or_else(|| slot_width(second, slot, b))
        }
    }
}

impl WindowDock {
    pub(crate) fn columns(&self) -> usize {
        self.layout.root().map_or(1, |n| columns(n, None))
    }

    pub(crate) fn width_after_split(&self, slot: PaneSlotId) -> f32 {
        minimum_width(self.layout.root().map_or(2, |n| columns(n, Some(slot))))
    }

    fn balance_new_split(&mut self, added: PaneSlotId) {
        if let Some(mut root) = self.layout.root().cloned() {
            balance(&mut root, added);
            self.layout = DockLayout::from_root(Some(root));
        }
    }

    /// Keep the user's ratios intact across temporary resizes and panel changes.
    pub(crate) fn fitted_layout(&self, width: f32) -> DockLayout<PaneSlotId> {
        let mut root = self.layout.root().cloned();
        if let Some(n) = root.as_mut() {
            fit(n, width.max(minimum_width(self.columns())));
        }
        DockLayout::from_root(root)
    }

    pub(crate) fn slot_width(&self, slot: Option<PaneSlotId>, width: f32) -> f32 {
        let w = width.max(minimum_width(self.columns()));
        self.layout
            .root()
            .and_then(|node| slot_width(node, slot.unwrap_or(self.active_pane), w))
            .unwrap_or(w)
    }
}

// ── pane.rs ─────────────────────────────────────────────────────────────────
// One split pane owns its tab order, temporary preview and editor attachments.

/// Per-pane open tab state, attached `pica_editor::PaneId`s, and preview tracking.
#[derive(Clone, Debug)]
pub(crate) struct DockPane {
    next_tab: u64,
    /// Ordered tab handles managed by `pica_workbench::TabStrip`.
    pub strip: CoreTabStrip<TabHandle>,
    /// Handle-to-tab payload mapping.
    entries: BTreeMap<TabHandle, PaneTab>,
    /// Attached `pica-editor` pane ID per open document tab in this pane.
    pub editor_panes: BTreeMap<DocumentId, PaneId>,
    /// Optional single temporary preview tab handle in this pane (italic title).
    pub preview_tab: Option<TabHandle>,
    /// Where to return from the active tab/preview.
    pub return_origin: Option<ReturnOrigin>,
    /// Per-document projection overrides inside this pane.
    pub projections: BTreeMap<DocumentId, ProjectionPolicy>,
    /// Per-pane vertical scroll offset (independent across split panes).
    pub scroll_y: std::rc::Rc<std::cell::Cell<f32>>,
    /// Per-pane last measured scroll viewport `[x, y, w, h]`.
    pub scroll_rect: std::rc::Rc<std::cell::Cell<Option<[f32; 4]>>>,
    /// Per-pane last observed mounted visible virtual row range (#549).
    pub last_visible_row_range: Option<std::ops::Range<usize>>,
}

impl Default for DockPane {
    fn default() -> Self {
        Self::new()
    }
}

impl DockPane {
    /// Creates an empty pane.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            next_tab: 1,
            strip: CoreTabStrip::new(),
            entries: BTreeMap::new(),
            editor_panes: BTreeMap::new(),
            preview_tab: None,
            return_origin: None,
            projections: BTreeMap::new(),
            scroll_y: std::rc::Rc::new(std::cell::Cell::new(0.0)),
            scroll_rect: std::rc::Rc::new(std::cell::Cell::new(None)),
            last_visible_row_range: None,
        }
    }

    fn alloc_handle(&mut self) -> TabHandle {
        let id = TabHandle(self.next_tab);
        self.next_tab = self.next_tab.saturating_add(1);
        id
    }

    /// Finds the handle for `tab`, if open in this pane.
    #[must_use]
    pub(crate) fn handle_of(&self, tab: &PaneTab) -> Option<TabHandle> {
        self.entries
            .iter()
            .find_map(|(&handle, item)| (item == tab).then_some(handle))
    }

    /// Ordered open tabs in display order.
    #[must_use]
    pub(crate) fn ordered_tabs(&self) -> Vec<(TabHandle, &PaneTab)> {
        self.iter_tabs().collect()
    }

    pub(crate) fn tab_count(&self) -> usize {
        self.strip.tabs().len()
    }

    pub(crate) fn iter_tabs(&self) -> impl Iterator<Item = (TabHandle, &PaneTab)> {
        self.strip
            .tabs()
            .iter()
            .filter_map(|&h| self.entries.get(&h).map(|t| (h, t)))
    }

    /// Active tab of this pane, if any.
    #[must_use]
    pub(crate) fn active_tab(&self) -> Option<&PaneTab> {
        self.strip.active().and_then(|h| self.entries.get(&h))
    }

    /// Whether `tab` is open in this pane.
    #[must_use]
    pub(crate) fn contains(&self, tab: &PaneTab) -> bool {
        self.handle_of(tab).is_some()
    }

    /// Opens `tab` permanently (or as temporary preview if `as_preview` is true
    /// and the tab is not already open). Replaces any existing preview tab.
    pub(crate) fn open_tab(
        &mut self,
        tab: PaneTab,
        as_preview: bool,
        origin: Option<ReturnOrigin>,
    ) -> Option<PaneTab> {
        if let Some(existing) = self.handle_of(&tab) {
            self.strip.activate(existing);
            if !as_preview && self.preview_tab == Some(existing) {
                self.preview_tab = None;
            }
            return None;
        }
        let previous_active = self.active_tab().cloned();
        let handle = self.alloc_handle();
        let mut evicted_preview = None;
        if as_preview && !tab.is_singleton() {
            if let Some(old_handle) = self.preview_tab.take() {
                self.entries.insert(handle, tab);
                self.strip.replace(old_handle, handle);
                // Replacement preserves the old position, even if the user
                // had switched to another tab before previewing again.
                self.strip.activate(handle);
                evicted_preview = self.entries.remove(&old_handle);
                if let Some(PaneTab::Document(id)) = &evicted_preview {
                    self.projections.remove(id);
                }
            } else {
                self.entries.insert(handle, tab);
                self.strip.open(handle);
            }
            self.preview_tab = Some(handle);
            self.return_origin = origin.or_else(|| {
                if previous_active == evicted_preview {
                    self.return_origin.take()
                } else {
                    previous_active.map(ReturnOrigin::Tab)
                }
            });
        } else {
            self.entries.insert(handle, tab);
            self.strip.open(handle);
            if origin.is_some() {
                self.return_origin = origin;
            }
        }
        evicted_preview
    }

    /// Inserts a restored permanent `tab` right before `before_tab` (or at the
    /// end when `before_tab` is `None` or not present), preserving the current
    /// active tab unless `make_active` is `true` or this pane had no active tab.
    pub(crate) fn insert_restored_tab(
        &mut self,
        tab: PaneTab,
        before_tab: Option<&PaneTab>,
        make_active: bool,
    ) {
        if let Some(existing) = self.handle_of(&tab) {
            if make_active {
                self.strip.activate(existing);
            }
            if self.preview_tab == Some(existing) {
                self.preview_tab = None;
            }
            return;
        }
        let prev_active = self.strip.active();
        let before_handle = before_tab.and_then(|target| self.handle_of(target));
        let handle = self.alloc_handle();
        self.entries.insert(handle, tab);
        self.strip.open(handle);
        let _ = self.strip.move_before(handle, before_handle);
        if !make_active && let Some(prev) = prev_active {
            self.strip.activate(prev);
        }
    }

    /// Promotes the current preview tab to a permanent tab.
    pub(crate) fn keep_preview(&mut self, tab: &PaneTab) -> bool {
        let Some(handle) = self.handle_of(tab) else {
            return false;
        };
        if self.preview_tab == Some(handle) {
            self.preview_tab = None;
            true
        } else {
            false
        }
    }

    /// Whether `tab` is currently the temporary preview tab of this pane.
    #[must_use]
    pub(crate) fn is_preview(&self, tab: &PaneTab) -> bool {
        self.preview() == Some(tab)
    }

    pub(crate) fn preview(&self) -> Option<&PaneTab> {
        self.preview_tab
            .and_then(|handle| self.entries.get(&handle))
    }

    /// Replace a loading resource in place. Preserve the handle (order,
    /// pin, preview, active tab) and any return link to the old placeholder.
    pub(crate) fn accept_source(&mut self, path: &WorkspacePath, id: DocumentId) {
        let from = PaneTab::Resource(path.clone());
        let to = PaneTab::Document(id);
        if self.return_origin == Some(ReturnOrigin::Tab(from.clone())) {
            self.return_origin = Some(ReturnOrigin::Tab(to.clone()));
        }
        let Some(handle) = self.handle_of(&from) else {
            return;
        };
        if let Some(existing) = self.handle_of(&to) {
            let active = self.strip.active() == Some(handle);
            self.close_tab(&from);
            if active {
                self.strip.activate(existing);
            }
        } else {
            self.entries.insert(handle, to);
        }
    }

    /// Closes `tab` in this pane; clears preview flag if it was the preview tab.
    pub(crate) fn close_tab(&mut self, tab: &PaneTab) -> bool {
        let Some(handle) = self.handle_of(tab) else {
            return false;
        };
        if self.preview_tab == Some(handle) {
            self.preview_tab = None;
            self.return_origin = None;
        }
        if let PaneTab::Document(id) = tab {
            self.projections.remove(id);
        }
        self.strip.close(handle);
        self.entries.remove(&handle).is_some()
    }

    /// Reorders `tab` to sit immediately before `before` (or at the end when `None`).
    pub(crate) fn reorder_tab(&mut self, tab: &PaneTab, before: Option<&PaneTab>) -> bool {
        let Some(handle) = self.handle_of(tab) else {
            return false;
        };
        let before_handle = match before {
            Some(target) => match self.handle_of(target) {
                Some(h) => Some(h),
                None => return false,
            },
            None => None,
        };
        self.strip.move_before(handle, before_handle)
    }

    /// Returns all tabs in this pane except `keep` (for "Close Others").
    #[must_use]
    pub(crate) fn tabs_other_than(&self, keep: &PaneTab) -> Vec<PaneTab> {
        self.ordered_tabs()
            .into_iter()
            .filter(|(_, t)| *t != keep)
            .map(|(_, t)| t.clone())
            .collect()
    }

    /// Returns all tabs to the right of `anchor` in display order (for "Close to the Right").
    #[must_use]
    pub(crate) fn tabs_to_right_of(&self, anchor: &PaneTab) -> Vec<PaneTab> {
        let ordered = self.ordered_tabs();
        let Some(pos) = ordered.iter().position(|(_, t)| *t == anchor) else {
            return Vec::new();
        };
        ordered[pos + 1..]
            .iter()
            .map(|(_, t)| (*t).clone())
            .collect()
    }

    /// Returns every open tab in this pane in display order (for "Close All").
    #[must_use]
    pub(crate) fn all_tabs(&self) -> Vec<PaneTab> {
        self.ordered_tabs()
            .into_iter()
            .map(|(_, t)| t.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_or_duplicate_moves_leave_both_panes_intact() {
        let mut dock = WindowDock::new();
        let source = dock.active_pane;
        let tab = PaneTab::Folders;
        dock.active_mut()
            .unwrap()
            .open_tab(tab.clone(), false, None);
        assert!(!dock.move_tab(tab.clone(), source, PaneSlotId(999)));
        let dest = dock.split_pane(source, DockEdge::Right).unwrap();
        dock.active_mut()
            .unwrap()
            .open_tab(tab.clone(), false, None);
        assert!(!dock.move_tab(tab.clone(), source, dest));
        assert_eq!(dock.panes[&source].active_tab(), Some(&tab));
        assert_eq!(dock.panes[&dest].active_tab(), Some(&tab));
    }

    #[test]
    fn enforces_max_four_panes_singleton_uniqueness_and_preview_promotion() {
        let mut dock = WindowDock::new();
        let p1 = dock.active_pane;
        let p2 = dock.split_pane(p1, DockEdge::Right).expect("pane 2");
        let p3 = dock.split_pane(p2, DockEdge::Right).expect("pane 3");
        let p4 = dock.split_pane(p3, DockEdge::Right).expect("pane 4");
        assert_eq!(dock.pane_count(), MAX_PANES);
        assert!(dock.split_pane(p4, DockEdge::Right).is_none());

        dock.open_singleton(PaneTab::Folders);
        assert_eq!(dock.active_tab(), Some(&PaneTab::Folders));
        dock.active_pane = p1;
        dock.open_singleton(PaneTab::Folders);
        assert_eq!(dock.active_pane, p4);

        let dir = tempfile::tempdir().expect("dir");
        let ws = pica_workspace::WorkspaceSession::open(
            dir.path(),
            pica_workspace::WorkspaceConfig::default(),
        )
        .expect("ws");
        let pdf = PaneTab::Pdf(ws.resolve("guide.pdf").expect("pdf"));
        let pane = dock.active_mut().expect("pane");
        pane.open_tab(pdf.clone(), true, None);
        assert!(pane.is_preview(&pdf));
        assert!(pane.keep_preview(&pdf));
        assert!(!pane.is_preview(&pdf));
        assert!(pane.close_tab(&pdf));
    }
}
