//! Core error, cache, and per-window state types for the Rune workbench.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::ops::Range;

use pica_buffer::BufferOffset;
use pica_editor::{PaneId, ProjectionPolicy, SessionError};
use pica_workbench::WorkspacePane;
use pica_workspace::{DocumentId, WorkspaceError, WorkspacePath, WorkspaceSession};

use super::block_layout::VirtualHeightTable;
use crate::find::FindPanel;
use crate::search_host::SearchHost;

/// A workspace operation that the Rune workbench could not complete.
#[derive(Debug)]
pub enum WorkbenchError {
    /// The workspace rejected or failed the operation.
    Workspace(WorkspaceError),
    /// The document session rejected an edit or history operation.
    Session(SessionError),
    /// The resolved workspace path does not name a Markdown document.
    NotMarkdown {
        /// The normalized workspace-relative path.
        path: WorkspacePath,
    },
    /// A host-side operation failed without a domain error.
    Host(String),
    /// Closing would discard unsaved edits.
    UnsavedChanges {
        /// The normalized workspace-relative path.
        path: WorkspacePath,
    },
}

impl fmt::Display for WorkbenchError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Workspace(error) => error.fmt(formatter),
            Self::Session(error) => error.fmt(formatter),
            Self::NotMarkdown { path } => {
                write!(formatter, "not a Markdown document: {path}")
            }
            Self::Host(message) => formatter.write_str(message),
            Self::UnsavedChanges { path } => {
                write!(formatter, "save changes before closing: {path}")
            }
        }
    }
}

impl Error for WorkbenchError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Workspace(error) => Some(error),
            Self::Session(error) => Some(error),
            Self::NotMarkdown { .. } | Self::Host(_) | Self::UnsavedChanges { .. } => None,
        }
    }
}

impl From<WorkspaceError> for WorkbenchError {
    fn from(error: WorkspaceError) -> Self {
        Self::Workspace(error)
    }
}

impl From<SessionError> for WorkbenchError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

/// Ephemeral IME composition for one active pane.
pub(super) struct Composition {
    pub(super) document: DocumentId,
    pub(super) pane: PaneId,
    pub(super) text: String,
    pub(super) cursor: Option<(usize, usize)>,
    pub(super) caret_byte: usize,
    pub(super) clauses: Vec<rune::Clause>,
}

/// Revision-bound document CST metadata (`FootnoteIndex` + display-math numbering)
/// cached across cursor moves, selection drags, and scroll frames whenever `revision`
/// is unchanged.
#[derive(Clone)]
pub(crate) struct CachedDocMetadata {
    pub(crate) footnotes: std::rc::Rc<pica_markdown::FootnoteIndex>,
    pub(crate) math_block_numbers: std::rc::Rc<std::collections::BTreeMap<usize, String>>,
    pub(crate) math_num_sig: u64,
    pub(crate) custom_syntax_sig: u64,
    pub(crate) compiled_custom_syntax: std::rc::Rc<pica_markdown::CompiledSyntaxRules>,
    pub(crate) custom_blocks: std::rc::Rc<Vec<pica_markdown::CustomBlockMatch>>,
    pub(crate) protected_ranges: std::rc::Rc<Vec<Range<usize>>>,
    pub(crate) html_details_blocks: std::rc::Rc<Vec<crate::view::HtmlDetailsBlock>>,
    pub(crate) heading_sections: std::rc::Rc<Vec<crate::section_fold::HeadingSection>>,
}

/// Maximum projected `BlockSnapshot` entries retained inside one virtualized
/// [`CachedSnapshot::block_cache`]; scrolling past this bound evicts the blocks
/// farthest from the active viewport so large documents stay memory-bounded.
pub(crate) const MAX_BLOCK_CACHE_ENTRIES: usize = 256;

/// Target size after trimming [`CachedSnapshot::block_cache`] to keep eviction
/// amortized across continuous scrolling.
pub(super) const BLOCK_CACHE_TRIM_TARGET: usize = 192;

/// Cached semantic document projection keyed by `(document, revision, policy, reveal)`
/// so chrome repaints and unrelated state updates skip redundant CST projection.
/// For large virtualized documents (> 64 blocks), `snapshot` stays `None` and
/// blocks are projected lazily through `viewport` + `block_cache`.
pub(crate) struct CachedSnapshot {
    pub(crate) id: DocumentId,
    pub(crate) revision: u64,
    pub(crate) syntax: pica_markdown::SyntaxTree,
    pub(crate) policy: ProjectionPolicy,
    pub(crate) reveal: Vec<Range<BufferOffset>>,
    /// Whether this document revision contains any oversized (> 64 KiB) block
    /// whose rendered preview window depends on the active caret position.
    pub(crate) has_oversized: bool,
    /// Caret offset used to center oversized block preview windows in `snapshot`.
    pub(crate) oversized_caret: Option<BufferOffset>,
    pub(crate) snapshot: Option<crate::document::DocumentSnapshot>,
    pub(crate) viewport: pica_editor::ViewportProjection,
    pub(crate) block_cache: std::cell::RefCell<
        std::collections::HashMap<usize, std::sync::Arc<crate::document::BlockSnapshot>>,
    >,
    /// Exact [`crate::document::BlockSnapshot`] rendered on the last presented
    /// frame for each oversized top-level block (shared across virtualized and
    /// non-virtualized views so pointer hit-testing decodes the exact window).
    pub(crate) rendered_oversized: std::cell::RefCell<
        std::collections::HashMap<usize, std::sync::Arc<crate::document::BlockSnapshot>>,
    >,
    pub(crate) doc_meta: std::cell::RefCell<Option<CachedDocMetadata>>,
    /// Includes negative results for malformed headers. Never retain the full metadata map.
    pub(crate) frontmatter:
        std::cell::OnceCell<Option<std::rc::Rc<crate::rich_islands::FrontmatterCard>>>,
}

impl CachedSnapshot {
    /// Inserts a projected virtual block snapshot, evicting the blocks farthest from
    /// `index` whenever the cache reaches [`MAX_BLOCK_CACHE_ENTRIES`].
    pub(crate) fn insert_block(
        &self,
        index: usize,
        block: std::sync::Arc<crate::document::BlockSnapshot>,
    ) {
        let mut cache = self.block_cache.borrow_mut();
        if cache.len() >= MAX_BLOCK_CACHE_ENTRIES && !cache.contains_key(&index) {
            let evict_count = cache.len().saturating_sub(BLOCK_CACHE_TRIM_TARGET) + 1;
            let mut by_distance: Vec<(usize, usize)> =
                cache.keys().map(|&k| (k.abs_diff(index), k)).collect();
            by_distance.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
            for (_, key) in by_distance.into_iter().take(evict_count) {
                cache.remove(&key);
            }
        }
        cache.insert(index, block);
    }
}

/// Visual affinity of the primary caret at a soft-wrap boundary.
///
/// On a soft-wrapped paragraph, the end of visual line `k` and the start of
/// visual line `k + 1` share the same [`BufferOffset`]. `Upstream` keeps the
/// caret visually attached to the end of line `k` (e.g. after pressing
/// `Cmd+Right` / `End`), while `Downstream` (default) attaches to line `k + 1`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaretAffinity {
    #[default]
    Downstream,
    Upstream,
}

/// Scoped caret affinity metadata bound to one exact `(document, pane, revision, head)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CaretAffinityState {
    pub affinity: CaretAffinity,
    pub document: DocumentId,
    pub pane: PaneId,
    pub revision: pica_buffer::Revision,
    pub head: BufferOffset,
    /// Measured window-y midpoint of the visual line when `affinity == Upstream`.
    pub upstream_row_y: f32,
    /// Horizontal offset (points) from leaf left edge to trailing edge for
    /// non-space (`wrap_anywhere`) soft-wrap carets.
    pub upstream_right_dx: f32,
}

/// Active tab inside the right-side collapsible inspector rail (`Outline | Bookmarks`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum RightInspectorTab {
    #[default]
    Outline,
    Bookmarks,
}

/// UI-local state for one native window over the shared workspace.
pub(crate) struct WindowState {
    pub(crate) pane: WorkspacePane,
    pub(crate) find: FindPanel,
    pub(crate) comparison: Option<crate::workbench_host::comparison::Pair>,
    pub(crate) search_hit: Option<crate::workbench_host::comparison::SearchHit>,
    pub(crate) file_menu_open: bool,
    pub(crate) search_prev_sidebar: Option<(bool, crate::workbench_host::SidebarTab)>,
    pub(crate) launcher_digits: bool,
    pub(crate) menu_expanded: bool,
    pub(crate) focus_writing: bool,
    pub(crate) syntax_studio_return_to_settings: bool,
    pub(crate) vertical_goal: Option<crate::editor_motion::VerticalGoalState>,
    /// The remembered visual column of consecutive Up/Down presses, scoped by
    /// document, pane, projection, revision, layout geometry, and primary head
    /// so switching tabs, splits, projections, or typography never reuses an
    /// incompatible x coordinate.
    pub(crate) visual_goal: Option<crate::editor_motion::VisualGoal>,
    /// Active soft-wrap caret visual affinity (`Upstream` on wrapped `LineEnd`).
    pub(crate) caret_affinity: Option<CaretAffinityState>,
    /// Tracks an in-flight 2-frame visual vertical motion and queues rapid
    /// consecutive `Up`/`Down` presses so key repeats never race or drop.
    pub(crate) visual_motion_queue: crate::editor_motion::VisualMotionQueue,
    pub(super) composition: Option<Composition>,
    /// Observed input language, engine, and keyboard modifiers.
    pub(crate) input_modality: crate::input_modality::InputModalityTracker,
    /// Last input mode without preedit, used to arm the switch indicator.
    pub(crate) last_observed_modality: Option<crate::input_modality::CaretModality>,
    /// Rune clock deadline until which `ImeIndicatorMode::OnSwitch` remains visible (#582).
    pub(crate) ime_indicator_visible_until: Option<f64>,
    /// Animate just the floating badge, independently of the text and caret blink.
    pub(crate) ime_badge_scale: rune::Live<f32>,
    ime_badge_switched_at: Option<f64>,
    /// Set when Pica cancels an active IME composition internally (blur, tab/split switch, Esc)
    /// so a stale `Ime::Commit` flushed later by Rune's `AppComposition` is ignored once.
    pub(crate) ime_cancelled_waiting_reset: bool,
    /// Pointer stamp for the IBus XIM preedit guard, isolated per window.
    pub(crate) ibus_preedit: Option<crate::input::IbusPreeditGuard>,
    pub(crate) next_window: u64,
    /// This window's search/outline tasks and their background scheduling.
    pub(crate) search_host: SearchHost,
    /// This window's settings draft; the shared session holds at most one
    /// preview and this window's drop releases only its own.
    pub(crate) settings_panel: crate::settings::SettingsPanel,
    /// The drag anchor of an in-progress pointer selection: `Some` only
    /// between a primary press that hit a document leaf and the next press.
    /// The anchor itself lives in the pane's selection; this is the
    /// drag-active marker that keeps a drag starting on empty paper from
    /// extending a stale selection.
    pub(crate) pointer_anchor: Option<pica_buffer::BufferOffset>,
    /// True while a primary pointer press inside the editor surface is held down
    /// (cleared on `Phase::Up`, pointer cancel, blur, or keyboard input).
    pub(crate) pointer_pressing: bool,
    /// Monotonic generation bumped on every primary press inside the editor so
    /// delayed async pick reads from a released click cannot arm a stale drag.
    pub(crate) pointer_press_gen: u64,
    /// Frozen syntax reveal ranges held from `pointer_down` until `pointer_up`
    /// so starting or extending a drag selection never expands Markdown syntax
    /// or shifts glyphs mid-gesture.
    pub(crate) pointer_reveal_frozen: Option<Vec<Range<BufferOffset>>>,
    /// Multi-click selection granularity for double/triple-click + drag (#550).
    pub(crate) pointer_select_mode: crate::pointer_autoscroll::PointerSelectMode,
    /// Active pointer-captured drag auto-scroll state (#546).
    pub(crate) pointer_drag_scroll: Option<crate::pointer_autoscroll::PointerDragScroll>,
    /// Tracks recent primary press time, window position, and multi-click count (1..=3).
    pub(crate) last_pointer_press: Option<(std::time::Instant, [f32; 2], u8)>,
    /// Whether the OS window hosting this workbench currently has focus.
    pub(crate) window_focused: bool,
    /// Last observed OS Reduce Motion preference (controls animated raster image pause, #545).
    pub(crate) system_reduced_motion: std::cell::Cell<bool>,
    /// Stack of element keys to restore focus to when transient overlays cancel (#542).
    pub(crate) overlay_return_focus: Vec<String>,
    /// Whether the main editor surface currently has keyboard focus (for caret hiding/blink).
    pub(crate) editor_focused: bool,
    /// Rune clock timestamp of the last caret activity (typing, navigation, click, focus).
    pub(crate) caret_activity_at: f64,
    /// Current caret blink phase (`true` = visible; always `true` in headless mode).
    pub(crate) caret_blink_visible: bool,
    /// Live GPU fill color for `EDITOR_CARET` so blinking updates without rebuilding `view()`.
    pub(crate) caret_fill: rune::Live<rune::Color>,
    /// Whether `EDITOR_CARET` is currently visible inside the scroll viewport (`El::on_visible`).
    pub(crate) caret_onscreen: std::rc::Rc<std::cell::Cell<bool>>,
    /// Measured window rect `[x, y, w, h]` of the document scroll viewport for drag autoscroll and paging.
    pub(crate) editor_scroll_rect: Option<[f32; 4]>,
    /// Current vertical scroll offset of `"document-scroll"` for drag autoscroll.
    pub(crate) editor_scroll_y: std::rc::Rc<std::cell::Cell<f32>>,
    /// Monotonic counter bumped by `on_scroll_offset` whenever the document scroll
    /// moves, letting `poll_all` coalesce background island commits until scrolling settles.
    pub(crate) scroll_tick: std::rc::Rc<std::cell::Cell<u64>>,
    /// Last `scroll_tick` observed by `poll_all`.
    pub(crate) last_polled_scroll_tick: u64,
    /// Rune clock timestamp after which scrolling is considered settled (`now >= scroll_settle_at`).
    pub(crate) scroll_settle_at: f64,
    /// Whether the pointer is hovering a link while `Mod` (Cmd/Ctrl) is held.
    pub(crate) mod_hovering_link: bool,
    /// Index of the last `F6`-focused embedded media player in the active document.
    pub(crate) media_player_focus_index: Option<usize>,
    /// Display scale factor reported by Rune (`tx.scale()`), used for HiDPI math rasterization.
    pub(crate) display_scale: f32,
    /// Last `cx.system_dark()` observed during `view()`, so pointer hit-testing resolves
    /// the exact same inline-math theme cache key as the rendered frame.
    pub(crate) last_system_dark: std::cell::Cell<bool>,
    /// Last `cx.is_full_screen()` observed during `view()`, preventing window-profile
    /// transitions or debounced geometry saves from shrinking/centering a macOS fullscreen window.
    pub(crate) last_full_screen: std::cell::Cell<bool>,
    /// Deferred `(target_size, optional_focus_key)` waiting for an async macOS
    /// full-screen exit to finish before resizing and centering the windowed frame.
    pub(crate) pending_post_fullscreen_frame: Option<((f32, f32), Option<&'static str>)>,
    /// Whether the right-side collapsible inspector rail (`Outline | Comments`) is open.
    pub(crate) outline_inspector_open: bool,
    /// Active tab inside the right-side collapsible inspector rail.
    pub(crate) right_inspector_tab: RightInspectorTab,
    /// User-resizable width in points of the right-side Outline inspector rail.
    pub(crate) outline_inspector_width: f32,
    /// Live Taffy width driving left sidebar resize at 120fps without `view()` rebuilds.
    pub(crate) sidebar_width_live: rune::Live<f32>,
    /// Live Taffy width driving Quick Note Inbox sidebar resize at 120fps without `view()` rebuilds.
    pub(crate) inbox_width_live: rune::Live<f32>,
    /// Live Taffy width driving right Outline inspector resize at 120fps without `view()` rebuilds.
    pub(crate) outline_width_live: rune::Live<f32>,
    /// User-resizable height in points of the unified bottom workbench dock.
    pub(crate) bottom_dock_height: f32,
    /// Live Taffy height driving bottom workbench dock resize at 120fps without `view()` rebuilds.
    pub(crate) bottom_dock_height_live: rune::Live<f32>,
    /// Last OS window title sent via `tx.set_title(...)` to avoid redundant platform calls.
    pub(crate) last_window_title: String,
    /// Last recorded window dimensions `[width, height]` for debounced `AppState` window frame saves.
    pub(crate) last_window_size: Option<[f32; 2]>,
    /// Current native OS window sizing profile (`Launcher` / `Notebook` / `Workbench`).
    pub(crate) window_size_profile: crate::window::WindowSizeProfile,
    /// Last window-policy transition recorded for headless regression tests.
    #[cfg(test)]
    pub(crate) last_window_policy_transition: Option<crate::window::WindowPolicyTransition>,
    /// Tracks the last code block copied via its one-click header button
    /// `(document_id, revision, code_start, copied_until_clock)` for brief feedback.
    pub(crate) copied_code_block: Option<(DocumentId, pica_buffer::Revision, BufferOffset, f64)>,
    /// Transient live width preview while dragging an inline image's resize handle
    /// `(document_id, node_range, live_width_pt)`.
    pub(crate) image_resize_preview:
        Option<(DocumentId, std::ops::Range<pica_buffer::BufferOffset>, f32)>,
    /// Independent Syntax Studio canonical draft and UI state.
    pub(crate) syntax_studio: crate::syntax_studio::SyntaxStudioState,
    /// Pane numbers are assigned independently by each document. Keep a
    /// separate projection for each visible document and editor pane.
    pub(crate) snapshot_cache: RefCell<BTreeMap<(DocumentId, PaneId), CachedSnapshot>>,
    /// Number of non-virtualized snapshot cache misses (for regression testing).
    pub(crate) snapshot_rebuild_count: std::cell::Cell<u64>,
    /// Total top-level blocks re-projected on non-virtualized cache misses.
    pub(crate) snapshot_blocks_rebuilt: std::cell::Cell<u64>,
    /// Measured virtual block heights fed back from `El::on_layout_any` (`tx.live_only()`).
    pub(crate) virtual_height_table: std::rc::Rc<std::cell::RefCell<VirtualHeightTable>>,
    /// Full-parity workbench subsystems (Files, Folders, PDF, Resource, Problems,
    /// Review, Git, Publish, Export, Site, Feishu, Tasks, Toasts, Persistence, Dock).
    pub(crate) sub: Box<crate::workbench_host::WindowSubsystems>,
}

impl WindowState {
    /// The native window can survive a complete workspace/launcher rebuild.
    /// Layout only fires for a changed rectangle, so keep the last measurement
    /// when the new content starts in that same rectangle.
    pub(crate) fn update_viewport(&mut self, width: f32, height: f32) -> bool {
        let width_changed = (self.sub.viewport_width - width).abs() > 0.5;
        let height_changed = (self.sub.viewport_height - height).abs() > 0.5;
        if self.sub.viewport_width >= 720.0 && width < 720.0 {
            if self.sub.session_mode.is_quick_note() {
                self.sub.inbox_sidebar_collapsed = true;
            } else if !self.is_search_open() {
                self.sub.sidebar_collapsed = true;
            }
        }
        self.sub.viewport_width = width;
        self.sub.viewport_height = height;
        width_changed || height_changed
    }

    pub(super) fn new(
        workspace: &WorkspaceSession,
        key: &str,
        settings: crate::settings::SharedSettings,
        keybindings: crate::keybindings::SharedKeybindings,
        isolated: bool,
        auxiliary: bool,
    ) -> Result<Self, WorkbenchError> {
        Self::new_with_mode(
            workspace,
            key,
            settings,
            keybindings,
            isolated,
            auxiliary,
            crate::workbench_host::WindowSessionMode::Workspace,
        )
    }

    /// Whether the workspace search panel is currently visible in the sidebar.
    #[must_use]
    pub(crate) fn is_search_open(&self) -> bool {
        !self.sub.sidebar_collapsed
            && self.sub.sidebar_tab == crate::workbench_host::SidebarTab::Search
    }

    /// Shows or hides workspace search via the single `(sidebar_collapsed, sidebar_tab)` source.
    pub(crate) fn set_search_open(&mut self, open: bool) {
        if open {
            self.sub.sidebar_collapsed = false;
            self.sub.sidebar_tab = crate::workbench_host::SidebarTab::Search;
        } else if self.sub.sidebar_tab == crate::workbench_host::SidebarTab::Search {
            self.sub.sidebar_collapsed = true;
        }
    }

    pub(crate) fn push_toast_error(&mut self, msg: String) {
        let now = self.sub.toasts.last_clock();
        self.sub.toasts.push_error(msg, now, None);
    }

    pub(crate) fn push_toast_warning(&mut self, msg: String) {
        let now = self.sub.toasts.last_clock();
        self.sub.toasts.push_warning(msg, now, None);
    }

    pub(super) fn new_with_mode(
        workspace: &WorkspaceSession,
        key: &str,
        settings: crate::settings::SharedSettings,
        keybindings: crate::keybindings::SharedKeybindings,
        isolated: bool,
        auxiliary: bool,
        mode: crate::workbench_host::WindowSessionMode,
    ) -> Result<Self, WorkbenchError> {
        let applied = settings.borrow().applied_snapshot();
        let is_workspace = mode.is_workspace();
        let sub = crate::workbench_host::WindowSubsystems::new_with_mode(
            workspace, &applied, isolated, auxiliary, mode,
        );
        let syntax_studio =
            crate::syntax_studio::SyntaxStudioState::new(&applied, &sub.workspace_custom_syntax);
        Ok(Self {
            pane: WorkspacePane::new(),
            find: FindPanel::new(),
            vertical_goal: None,
            visual_goal: None,
            caret_affinity: None,
            visual_motion_queue: crate::editor_motion::VisualMotionQueue::default(),
            composition: None,
            input_modality: crate::input_modality::InputModalityTracker::new(),
            last_observed_modality: None,
            ime_indicator_visible_until: None,
            ime_badge_scale: rune::Live::new(1.0),
            ime_badge_switched_at: None,
            ime_cancelled_waiting_reset: false,
            ibus_preedit: crate::input::IbusPreeditGuard::for_session(),
            next_window: 1,
            search_host: SearchHost::new(),
            settings_panel: crate::settings::SettingsPanel::new_with_keybindings(
                key,
                settings,
                keybindings,
            ),
            pointer_anchor: None,
            pointer_pressing: false,
            pointer_press_gen: 0,
            pointer_reveal_frozen: None,
            pointer_select_mode: crate::pointer_autoscroll::PointerSelectMode::Char,
            pointer_drag_scroll: None,
            last_pointer_press: None,
            window_focused: true,
            system_reduced_motion: std::cell::Cell::new(false),
            overlay_return_focus: Vec::new(),
            editor_focused: true,
            caret_activity_at: 0.0,
            caret_blink_visible: true,
            caret_fill: rune::Live::new(crate::theme::WorkbenchTheme::new(false).accent),
            caret_onscreen: std::rc::Rc::new(std::cell::Cell::new(true)),
            editor_scroll_rect: None,
            editor_scroll_y: std::rc::Rc::new(std::cell::Cell::new(0.0)),
            scroll_tick: std::rc::Rc::new(std::cell::Cell::new(0)),
            last_polled_scroll_tick: 0,
            scroll_settle_at: 0.0,
            mod_hovering_link: false,
            media_player_focus_index: None,
            display_scale: 1.0,
            last_system_dark: std::cell::Cell::new(false),
            last_full_screen: std::cell::Cell::new(false),
            pending_post_fullscreen_frame: None,
            outline_inspector_open: is_workspace,
            right_inspector_tab: RightInspectorTab::Outline,
            comparison: None,
            search_hit: None,
            file_menu_open: false,
            search_prev_sidebar: None,
            launcher_digits: false,
            menu_expanded: false,
            focus_writing: false,
            syntax_studio_return_to_settings: false,
            outline_inspector_width: crate::workbench_chrome::OUTLINE_INSPECTOR_DEFAULT_W,
            sidebar_width_live: rune::Live::new(applied.layout.sidebar_width.clamp(
                pica_settings::SIDEBAR_WIDTH_MIN,
                pica_settings::SIDEBAR_WIDTH_MAX,
            )),
            inbox_width_live: rune::Live::new(crate::inbox_panel::INBOX_SIDEBAR_DEFAULT_W),
            outline_width_live: rune::Live::new(
                crate::workbench_chrome::OUTLINE_INSPECTOR_DEFAULT_W,
            ),
            bottom_dock_height: crate::workbench_chrome::BOTTOM_DOCK_DEFAULT_H,
            bottom_dock_height_live: rune::Live::new(
                crate::workbench_chrome::BOTTOM_DOCK_DEFAULT_H,
            ),
            last_window_title: String::new(),
            last_window_size: None,
            window_size_profile: if is_workspace {
                crate::window::WindowSizeProfile::Workbench
            } else {
                crate::window::WindowSizeProfile::Notebook
            },
            #[cfg(test)]
            last_window_policy_transition: None,
            copied_code_block: None,
            image_resize_preview: None,
            syntax_studio,
            snapshot_cache: RefCell::new(BTreeMap::new()),
            snapshot_rebuild_count: std::cell::Cell::new(0),
            snapshot_blocks_rebuilt: std::cell::Cell::new(0),
            virtual_height_table: std::rc::Rc::new(std::cell::RefCell::new(
                VirtualHeightTable::default(),
            )),
            sub,
        })
    }

    /// Clears any active pointer press/drag selection gesture and releases
    /// frozen syntax reveal ranges.
    pub(crate) fn clear_pointer_gesture(&mut self) {
        self.pointer_pressing = false;
        self.pointer_anchor = None;
        self.pointer_reveal_frozen = None;
        self.pointer_select_mode = crate::pointer_autoscroll::PointerSelectMode::Char;
        self.pointer_drag_scroll = None;
    }

    /// Cancels any active drag gesture AND invalidates any in-flight async
    /// pointer pick-read (`elements_at` / gap-snap / `text_offset_at`) so
    /// subsequent keyboard input, blur, or outside presses can never be
    /// overwritten by a stale click callback.
    pub(crate) fn cancel_pending_pointer_hits(&mut self) {
        self.clear_pointer_gesture();
        self.pointer_press_gen = self.pointer_press_gen.wrapping_add(1);
    }

    /// Document currently holding an active IME preedit, if any.
    pub(crate) fn composition_doc(&self) -> Option<DocumentId> {
        self.composition.as_ref().map(|c| c.document)
    }

    /// Resolved caret input-method modality for this window.
    #[must_use]
    pub(crate) fn caret_modality(&self) -> crate::input_modality::CaretModality {
        self.input_modality
            .modality(self.composition.as_ref().map(|c| c.text.as_str()))
    }

    /// Returns whether the in-app IME & Caps Lock indicator should currently render
    /// under the user's configured [`pica_settings::ImeIndicatorMode`] (#582).
    /// Always returns `false` when Pica's window or editor surface is unfocused.
    #[must_use]
    pub(crate) fn ime_indicator_visible(&self, now: f64) -> bool {
        if !self.window_focused || !self.editor_focused {
            return false;
        }
        match self
            .settings_panel
            .applied_settings()
            .editor
            .ime_indicator_mode
        {
            pica_settings::ImeIndicatorMode::Off => false,
            pica_settings::ImeIndicatorMode::Always => true,
            pica_settings::ImeIndicatorMode::OnSwitch => self
                .ime_indicator_visible_until
                .is_some_and(|until| now < until),
        }
    }

    /// The first keystroke releases the badge from its current scale.
    pub(crate) fn release_ime_badge(&mut self) {
        if self.ime_badge_switched_at.take().is_some() {
            self.ime_badge_scale.set(1.0);
        }
    }

    /// Tracks input source, language and case transitions for `ImeIndicatorMode::OnSwitch` (~2.5s window)
    /// and schedules wakeups for clean auto-hide (#582).
    pub(crate) fn sync_ime_indicator_transient(
        &mut self,
        now: f64,
        tx: Option<&mut rune::Tx>,
    ) -> bool {
        const ON_SWITCH_VISIBLE_SECS: f64 = 2.5;
        // Beginning or updating a preedit is not a mode switch. A host
        // confirming a previously inferred mode is meaningful to the user.
        let sig = self.input_modality.modality(None);
        let mut changed = false;
        if let Some(prev) = self.last_observed_modality.replace(sig)
            && prev != sig
            && self.window_focused
            && self.editor_focused
        {
            let editor = &self.settings_panel.applied_settings().editor;
            if editor.ime_indicator_mode == pica_settings::ImeIndicatorMode::OnSwitch {
                self.ime_indicator_visible_until = Some(now + ON_SWITCH_VISIBLE_SECS);
            }
            if prev.language != sig.language || prev.method != sig.method {
                if !sig.inferred
                    && sig.language != crate::input_modality::InputLanguage::Unknown
                    && self.composition.is_none()
                    && !self.system_reduced_motion.get()
                    && editor.ime_indicator_mode != pica_settings::ImeIndicatorMode::Off
                    && editor.ime_indicator_position == pica_settings::ImeIndicatorPosition::Caret
                {
                    self.ime_badge_switched_at = Some(now);
                } else {
                    self.release_ime_badge();
                }
            }
            changed = true;
        }
        let mut tx = tx;
        if let Some(start) = self.ime_badge_switched_at {
            // Allow an OnSwitch badge one frame to mount at its resting size.
            // Rune handles interpolation without invalidating document layout.
            let grow = start + 0.016;
            let release = start + 0.35;
            if now >= release
                || !self.ime_indicator_visible(now)
                || self.system_reduced_motion.get()
            {
                self.release_ime_badge();
            } else {
                if now >= grow {
                    self.ime_badge_scale.set(1.35);
                }
                if let Some(t) = tx.as_deref_mut() {
                    t.wake_at(if now < grow { grow } else { release });
                }
            }
        }
        if let Some(until) = self.ime_indicator_visible_until {
            if !self.window_focused || !self.editor_focused || now >= until {
                self.ime_indicator_visible_until = None;
                changed = true;
            } else if let Some(t) = tx
                && self
                    .settings_panel
                    .applied_settings()
                    .editor
                    .ime_indicator_mode
                    == pica_settings::ImeIndicatorMode::OnSwitch
            {
                t.wake_at(until);
            }
        }
        changed
    }

    /// Whether a blocking modal, drawer, palette, or settings/studio overlay currently
    /// prevents editor keyboard, paste, or IME input from mutating background documents.
    ///
    /// Delegated directly to the single-source `G2` state graph (`#563`).
    #[must_use]
    pub(crate) fn has_blocking_overlay(&self) -> bool {
        self.overlay_set(false).blocks_editor_input()
    }

    /// Resolves the active [`DocumentId`] in the focused split pane, falling back
    /// to `self.pane.tabs().active()` for single-pane callers.
    #[must_use]
    pub(crate) fn active_document_id(&self) -> Option<DocumentId> {
        match self.sub.dock.active_tab() {
            Some(crate::dock::PaneTab::Document(id)) => Some(*id),
            Some(_) => None,
            None => self.pane.tabs().active(),
        }
    }

    /// Resolves the independent [`PaneId`] for `id` in the focused split pane,
    /// falling back to `self.pane.pane(id)` for legacy single-pane callers.
    #[must_use]
    pub(crate) fn active_pane_id(&self, id: DocumentId) -> Option<PaneId> {
        self.sub
            .dock
            .active()
            .and_then(|p| p.editor_panes.get(&id).copied())
            .or_else(|| self.pane.pane(id))
    }

    /// Resolves the independent [`PaneId`] for `id` inside a specific split slot `slot`.
    #[must_use]
    pub(crate) fn pane_id_for_slot(
        &self,
        slot: Option<crate::dock::PaneSlotId>,
        id: DocumentId,
    ) -> Option<PaneId> {
        slot.and_then(|s| self.sub.dock.panes.get(&s))
            .and_then(|p| p.editor_panes.get(&id).copied())
            .or_else(|| self.active_pane_id(id))
    }

    /// Detaches any extra split-pane `PaneId`s owned by `self.sub.dock` (outside `self.pane`).
    pub(crate) fn detach_extra_split_panes(&mut self, workspace: &mut WorkspaceSession) {
        for dock_pane in self.sub.dock.panes.values_mut() {
            let entries: Vec<(DocumentId, PaneId)> = dock_pane
                .editor_panes
                .iter()
                .map(|(&doc, &pane)| (doc, pane))
                .collect();
            dock_pane.editor_panes.clear();
            for (doc_id, pane_id) in entries {
                if self.pane.pane(doc_id) == Some(pane_id) {
                    continue;
                }
                if let Some(doc) = workspace.document_mut(doc_id) {
                    doc.detach_pane(pane_id);
                    if doc.pane_ids().next().is_none() {
                        drop(workspace.close_document(doc_id));
                    }
                }
            }
        }
    }
}
