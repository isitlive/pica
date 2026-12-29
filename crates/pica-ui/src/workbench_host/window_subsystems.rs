//! Per-window workbench subsystems struct owned inside [`crate::state::WindowState`].

use super::{
    ActiveSurface, EmptyStageNote, MoveToWorkspaceModal, PendingTabRestore, PreparedSessionRestore,
    SavedDocScroll, SiblingTitlesPayload, SidebarTab, UnsavedPrompt, WindowSessionMode,
    pending_open,
};
use crate::agent_inline_review::CollisionUiState;
use crate::async_slot::{TaskSlot, WakerSlot};
use crate::bookmarks::BookmarksPopoverState;
use crate::comments_panel::CommentsPanelState;
use crate::comparison::ComparisonDialog;
use crate::definitions::DefinitionPopover;
use crate::dock::{DockPane, PaneSlotId, PaneTab, ReturnOrigin, WindowDock};
use crate::editor_decorations::{AgentDecorationStore, QuickFixPopover};
use crate::export_panel::ExportPanel;
use crate::feishu_panel::FeishuHostState;
use crate::files_panel::FilesPanel;
use crate::folders::FolderBrowserState;
use crate::glossary_panel::GlossaryBrowserState;
use crate::inbox_panel::{INBOX_SIDEBAR_DEFAULT_W, InboxPanel};
use crate::ipc_mcp_host::LiveWorkspace;
use crate::local_history::{ArtifactHistoryHost, LocalHistoryStore, LocalHistoryUiState};
use crate::media_import::MediaImportHost;
use crate::pdf_viewer::PdfTabState;
use crate::persistence::{
    AutosaveController, RecoveryController, SessionPersistence, StagedOpenHost,
};
use crate::plugin_approval_ui::PluginApprovalModalState;
use crate::plugin_runtime::ExternalPluginRuntime;
#[cfg(feature = "script-plugins")]
use crate::plugin_runtime::bridge::PanelSnapshotContext;
use crate::plugins::PluginTransition;
use crate::problems::ProblemsState;
use crate::publish_panel::{PublishSidebarState, PublishWizardState};
use crate::quick_open::QuickOpen;
use crate::resource_viewer::ResourceTabState;
use crate::rich_islands::media::{MediaRequest, MediaViewports};
use crate::rich_islands::mermaid::MermaidZoomMap;
use crate::rich_islands::table::TableMenuState;
use crate::sidecar_host::SidecarHost;
use crate::site_export::SiteExportFlow;
use crate::site_visibility::SiteVisibilityDialog;
use crate::spell_host::SpellHost;
use crate::status_chrome::{FeishuSyncBadge, NotificationCenterHost, TaskCenterHost, ToastHost};
use crate::sync_panel::SyncPanelState;
use crate::usage_stats::{DocWordStatsCache, WorkspaceStatsHost};
use crate::workbench_host::{
    CodeLanguagePopover, LocationSiblingPopover, TabContextMenuState,
    scan_workspace_recent_markdown_notes,
};
use pica_editor::PaneId;
use pica_markdown::{CustomSyntaxRuleSet, GlossaryEntry};
use pica_publish::Registry as PublishRegistry;
use pica_settings::{SessionState, Settings, WindowFrame, user_data_dir};
use pica_workbench::plugins::ids as plugin_ids;
use pica_workbench::tasks::{TaskKind, TaskToken};
use pica_workspace::{
    BookmarkRecord, DocumentId, GlossaryRecord, RecoveryEntry, WorkspacePath, WorkspaceSession,
};
use rune::Waker;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// Off-thread workspace glossary and custom syntax reload payload.
pub(crate) type GlossaryLoadOutcome = (
    (Vec<GlossaryEntry>, Vec<GlossaryRecord>),
    CustomSyntaxRuleSet,
);

/// Active tab inside the unified resizable bottom workbench dock (`Problems | Agent Review | Activity`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum BottomDockTab {
    #[default]
    Problems,
    AgentReview,
    Activity,
}

/// Filter inside the bottom dock's Activity tab (`All | Alerts | Tasks`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum ActivityFilter {
    #[default]
    All,
    Alerts,
    Tasks,
}

impl ActivityFilter {
    #[must_use]
    pub(crate) const fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Alerts => 1,
            Self::Tasks => 2,
        }
    }

    #[must_use]
    pub(crate) const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Alerts,
            2 => Self::Tasks,
            _ => Self::All,
        }
    }
}

/// Per-window full-parity workbench subsystems owned inside [`crate::state::WindowState`].
pub(crate) struct WindowSubsystems {
    /// Active Activity Bar sidebar tab.
    pub(crate) sidebar_tab: SidebarTab,
    /// Whether the left sidebar content area is collapsed.
    pub(crate) sidebar_collapsed: bool,
    /// Current sidebar width in logical pixels.
    pub(crate) sidebar_width: f32,
    /// Active main-pane surface.
    pub(crate) active_surface: ActiveSurface,
    /// Multi-pane dock layout (`rune_kit::DockLayout`), preview tabs, history, and closed stack.
    pub(crate) dock: WindowDock,
    /// Fuzzy Quick Open overlay (`Mod+P`).
    pub(crate) quick_open: QuickOpen,
    /// Full hierarchical Files tree with lazy expand, DnD, context menu, CRUD, and site marks.
    pub(crate) files_panel: FilesPanel,
    /// Lightweight virtualized Quick Note Inbox sidebar list.
    pub(crate) inbox_panel: InboxPanel,
    /// Whether the Quick Note Inbox sidebar is collapsed.
    pub(crate) inbox_sidebar_collapsed: bool,
    /// Current logical width of the Quick Note Inbox sidebar.
    pub(crate) inbox_sidebar_width: f32,
    /// Gallery / List Folder Browser.
    pub(crate) folder_browser: FolderBrowserState,
    /// Open read-only virtualized PDF tabs keyed by `(pane_slot, workspace_path)` so split
    /// panes keep independent viewport, page, zoom, Find, scroll, and visibility state.
    pub(crate) pdf_tabs: BTreeMap<(PaneSlotId, WorkspacePath), PdfTabState>,
    /// Open read-only image / audio / video / binary resource tabs keyed by `(pane_slot, path)`
    /// so split panes keep independent viewport, zoom, visibility, and playback state (#549).
    pub(crate) resource_tabs: BTreeMap<(PaneSlotId, WorkspacePath), ResourceTabState>,
    /// Workspace Problems & QuickFix page.
    pub(crate) problems: ProblemsState,
    /// `#425` Artifact revision history, diff & restore panel.
    pub(crate) artifacts: ArtifactHistoryHost,
    pub(crate) problems_drawer_open: bool,
    /// Active tab inside the unified bottom workbench dock.
    pub(crate) bottom_dock_tab: BottomDockTab,
    /// Active filter inside the bottom dock's Activity tab.
    pub(crate) bottom_dock_activity_filter: ActivityFilter,
    /// Whether the bottom workbench dock is temporarily expanded to tall reading height.
    pub(crate) bottom_dock_expanded: bool,
    /// Content-addressed Backup & Sync sidebar panel (`pica-sync`).
    pub(crate) sync_panel: SyncPanelState,
    /// Static Site Publish sidebar panel.
    pub(crate) publish_sidebar: PublishSidebarState,
    /// 5-step Schema-Driven Publish Website wizard.
    pub(crate) publish_wizard: PublishWizardState,
    /// Single-document Pandoc/Typst Export dialog.
    pub(crate) export_panel: ExportPanel,
    /// Per-page Site Visibility manager dialog.
    pub(crate) site_visibility: SiteVisibilityDialog,
    /// Multi-stage Static Site Export flow.
    pub(crate) site_export: SiteExportFlow,
    /// Feishu / Lark online document sync host & modals.
    pub(crate) feishu: FeishuHostState,
    /// Unified background task registry & floating popover.
    pub(crate) tasks: TaskCenterHost,
    /// Floating toast notification stack (`rune_kit::ToastStack`).
    pub(crate) toasts: ToastHost,
    /// Persistent Notification Center (`Mod+Shift+N`).
    pub(crate) notifications: NotificationCenterHost,
    /// Idle & focus-change autosave controller.
    pub(crate) autosave: AutosaveController,
    /// Debounced crash-recovery draft writer.
    pub(crate) recovery: RecoveryController,
    /// Workspace session restore & `AppState` recents controller.
    pub(crate) session_persistence: SessionPersistence,
    /// Disk conflict & crash recovery comparison dialog (`DiffView`).
    pub(crate) comparison: ComparisonDialog,
    /// Background media import pipeline (clipboard image, picker, OS file drop).
    pub(crate) media_import: MediaImportHost,
    /// Transient 5-second Agent edit highlight store.
    pub(crate) agent_decorations: AgentDecorationStore,
    /// Offline & OS-native spellcheck / grammar host and anchored QuickFix popover.
    pub(crate) spell: SpellHost,
    /// Active floating popover owned directly by this window (mutually exclusive).
    pub(crate) active_popover: Option<ActivePopover>,
    /// Per-document ephemeral UI state (folds, frontmatter disclosure, save errors, bookmarks).
    pub(crate) doc_ephemeral: BTreeMap<DocumentId, DocEphemeralState>,
    /// Workspace-scoped human local history snapshots (deduplicated open/save/manual).
    pub(crate) local_history: LocalHistoryStore,
    /// Transient modal state for the Local History Timeline & Three-View Diff overlay.
    pub(crate) history_ui: LocalHistoryUiState,
    /// Bounded counters for the active note, its selection and recently used tabs.
    pub(crate) doc_word_stats: DocWordStatsCache,
    /// Rune clock of the last media scan, shared with the deferred wake deadline.
    pub(crate) last_media_sync_at: Option<f64>,
    /// Non-blocking background workspace corpus, media, and disk-size scanner.
    pub(crate) workspace_stats: WorkspaceStatsHost,
    /// True once the user explicitly dismissed the scattered-media consolidation suggestion banner.
    pub(crate) scattered_media_banner_dismissed: bool,
    /// Cached workspace + global glossary entries loaded from `.pica-glossary/` & `.pica-glossary.md`.
    pub(crate) workspace_glossary: Vec<GlossaryEntry>,
    /// Cached workspace-local custom syntax rules parsed from `.pica-syntax.toml`.
    pub(crate) workspace_custom_syntax: CustomSyntaxRuleSet,
    /// Inline `/` slash block-insert command palette (IME-safe, caret-anchored).
    pub(crate) slash_menu: crate::slash_menu::SlashMenuState,
    /// Full vault records powering the Glossary Vault browser & quick actions.
    pub(crate) workspace_glossary_records: Vec<GlossaryRecord>,
    /// Monotonic epoch bumped whenever `workspace_glossary` reloads or mutates.
    pub(crate) glossary_epoch: u64,
    /// Interactive Glossary Vault browser modal state.
    pub(crate) glossary_browser: GlossaryBrowserState,
    /// Floating interactive 2D table menu state.
    pub(crate) table_menu: TableMenuState,
    /// Per-diagram Mermaid zoom/pan state map.
    pub(crate) mermaid_zoom: MermaidZoomMap,
    /// Z-axis in-app floating draft editor for atomic rich blocks (Math, Mermaid, Code, Image).
    pub(crate) rich_editor: crate::rich_editor::RichBlockEditorState,
    /// Currently open top-level menu in the cross-platform in-window menubar.
    pub(crate) open_menu: Option<String>,
    /// Currently open nested submenu inside the cross-platform in-window menubar.
    pub(crate) open_submenu: Option<String>,
    /// Latest measured window viewport width (for compact chrome breakpoints).
    pub(crate) viewport_width: f32,
    /// Actual content height, including maximized and transient windows which
    /// never update the persisted window frame.
    pub(crate) viewport_height: f32,
    /// Smart return origin for the Document Location bar.
    pub(crate) return_origin: Option<ReturnOrigin>,
    /// Optional waker copy for tabs created lazily (PDF / Resource).
    pub(crate) waker: Option<Waker>,
    /// Shared waker slot feeding all generation-fenced window background [`TaskSlot`]s.
    pub(crate) waker_slot: WakerSlot,
    /// Deferred startup session loaded from disk and restored in `App::on_ready`
    /// after Frame 1 with `tx.instant()`.
    pub(crate) pending_startup_session: Option<SessionState>,
    /// Generation-fenced background pre-loader for startup session restore.
    pub(crate) session_restore_slot: TaskSlot<PreparedSessionRestore>,
    /// Cached Feishu link badge updated in `poll_all` (zero disk I/O in `view()`).
    pub(crate) cached_feishu_status: Option<FeishuSyncBadge>,
    /// Media requests and mounted rows are scoped to the viewing window.
    pub(crate) last_media_sync: Option<Vec<MediaRequest>>,
    pub(crate) media_viewports: MediaViewports,
    /// Last `(doc_id, theme_epoch, scale_bits)` whose document-wide
    /// background LaTeX CST pre-warm was scheduled.
    pub(crate) last_math_warmup: Option<(DocumentId, u64, u32)>,
    /// Last `(doc_id, revision, start_bucket)` prefetched from `on_visible_rows`.
    pub(crate) last_math_prefetch: Option<(DocumentId, u64, usize)>,
    /// Last observed first visible virtual row index (used to bias prefetch in scroll direction).
    pub(crate) last_visible_row_start: usize,
    /// Saved per-(pane, document) scroll anchors captured via `Tx::read_anchor`
    /// right before switching away from a document tab.
    pub(crate) saved_doc_scroll_anchors: HashMap<(PaneSlotId, DocumentId), SavedDocScroll>,
    /// Last Rune clock timestamp when a periodic mid-scroll math batch committed.
    pub(crate) last_scroll_commit_at: f64,
    /// Whether deferred post-first-frame startup (`on_app_ready`) has already run.
    pub(crate) startup_ready_done: bool,
    /// Background staged-open runner for large Markdown files (≥ 128 KiB).
    pub(crate) staged_open: StagedOpenHost,
    /// Navigation intent belonging to the current interactive open only.
    pub(in crate::workbench_host) pending_open: Option<pending_open::PendingOpen>,
    /// Per-generation Task Center tokens for queued staged opens (e.g. session restore).
    pub(crate) staged_open_tokens: BTreeMap<u64, TaskToken>,
    /// Pending session-restore view states keyed by [`StagedOpenHost`] generation;
    /// applied strictly after the matching document finishes attaching.
    pub(crate) pending_tab_restores: BTreeMap<u64, PendingTabRestore>,
    /// Monotonic counter bumped on explicit user tab/pane switches so late-finishing
    /// async session restores never hijack focus after user navigation.
    pub(crate) restore_nav_gen: u64,
    /// Live cancellable Task Center tokens keyed by subsystem [`TaskKind`].
    pub(crate) tracked_tasks: Vec<(TaskKind, TaskToken)>,
    /// Non-Markdown file passed on the CLI to open once the app is ready.
    pub(crate) pending_initial_file: Option<String>,
    /// Active Save / Don't Save / Cancel modal prompt.
    pub(crate) unsaved_prompt: Option<UnsavedPrompt>,
    /// Active crash-recovery draft awaiting Discard confirmation.
    pub(crate) discard_recovery_confirm: Option<RecoveryEntry>,
    /// Multi-agent collision banner dismissal, toast dedup, and real-time expiry tracking (#535).
    pub(crate) collision_ui: CollisionUiState,
    /// Last watcher degradation reason surfaced to Notification Center / Toast.
    pub(crate) watch_degraded_reported: Option<String>,
    /// Debounced OS window-frame save deadline & rectangle (full Workbench only).
    pub(crate) pending_frame_save: Option<(Instant, WindowFrame)>,
    /// Debounced Notebook window-size save deadline & `(width, height)` (Quick Note / Single-File).
    pub(crate) pending_notebook_size_save: Option<(Instant, (f32, f32))>,
    /// Currently dragged tab (`(source_slot, tab)`), if a tab drag is in progress.
    pub(crate) dragging_tab: Option<(PaneSlotId, PaneTab)>,
    /// True while replaying a `GoBack` / `GoForward` navigation so `open_workspace_path`
    /// does not overwrite or truncate the forward history stack.
    pub(crate) navigating_history: bool,
    /// Current window session mode (`Workspace`, `SingleFile`, or `QuickNote`).
    pub(crate) session_mode: WindowSessionMode,
    /// Active Move-to-Workspace modal dialog state, if open.
    pub(crate) move_to_workspace_modal: Option<MoveToWorkspaceModal>,
    /// Live filter input on the Workspace Launcher screen.
    pub(crate) launcher_filter: rune::TextEdit,
    /// Currently highlighted row index in the keyboard-first Workspace Launcher list.
    pub(crate) launcher_selected: usize,
    /// Last observed trimmed filter text on the Launcher so edits reset selection to index 0.
    pub(crate) launcher_last_filter: String,
    /// Cached up-to-5 recently modified Markdown notes shown on the Empty Workspace Stage.
    pub(crate) empty_stage_recent_notes: Vec<EmptyStageNote>,
    /// Generation-fenced background loader for Empty Workspace Stage recent notes.
    pub(crate) empty_stage_slot: TaskSlot<Vec<EmptyStageNote>>,
    /// Generation-fenced background loader for `location_siblings` titles.
    pub(crate) location_siblings_titles_slot: TaskSlot<SiblingTitlesPayload>,
    /// Off-thread path existence cache for Welcome & Move-to-Workspace launchers (zero `stat()` in `view()`).
    pub(crate) path_exists_cache: BTreeMap<PathBuf, bool>,
    /// Generation-fenced background loader for path-existence probe batches.
    pub(crate) path_probe_slot: TaskSlot<BTreeMap<PathBuf, bool>>,
    /// Last hashed input signature of probed recent/pinned launcher paths.
    pub(crate) last_path_probe_sig: u64,
    /// Last hashed signature passed to `TrayHost::sync` (zero every-frame tray syncs).
    pub(crate) last_tray_sig: u64,
    /// Workspace root remembered for off-thread `.pica-glossary/` reloads.
    pub(crate) glossary_root: PathBuf,
    /// Optional global glossary vault directory from settings.
    pub(crate) glossary_global_dir: Option<PathBuf>,
    /// Generation-fenced background loader for workspace glossary + `.pica-syntax.toml` rules.
    pub(crate) glossary_slot: TaskSlot<GlossaryLoadOutcome>,
    /// Per-window workspace sidecar coordinator (disabled outside `Workspace` mode).
    pub(crate) sidecar: SidecarHost,
    /// Per-window UI state for the W3C Comments right-dock sidebar.
    pub(crate) comments_panel: CommentsPanelState,
    /// Transient live width preview while dragging a table column divider `(table_key, col_idx, width_pt)`.
    pub(crate) table_resize_preview: Option<(String, usize, f32)>,
    /// Dormant-first external `rune-psychoscript` plugin runtime (`0` VMs at startup).
    pub(crate) external_plugins: ExternalPluginRuntime,
    /// Active `DecisionCard` + `SettleGuard` high-risk plugin approval modal, if open.
    pub(crate) plugin_approval_modal: Option<PluginApprovalModalState>,
    /// Most recent Rune frame clock observed during `poll_all` (seconds).
    pub(crate) last_clock_secs: f64,
    /// Last `(doc_id, revision)` synced into external panel plugins (zero disk I/O in `view()`).
    #[cfg(feature = "script-plugins")]
    pub(crate) last_plugin_panel_doc_sig: Option<(DocumentId, u64)>,
    /// One-shot flag requesting verbatim plain-text paste (`Mod+Shift+V`) on the next clipboard callback.
    pub(crate) pending_plain_paste: bool,
}

// ── lifecycle.rs ─────────────────────────────────────────────────────────────────
// Initialization, waker fan-out, visibility syncing, and plugin transitions on [`WindowSubsystems`].

impl WindowSubsystems {
    /// Initializes all per-window subsystems for `workspace` with an explicit [`WindowSessionMode`].
    pub(crate) fn new_with_mode(
        workspace: &WorkspaceSession,
        settings: &Settings,
        isolated: bool,
        auxiliary: bool,
        session_mode: WindowSessionMode,
    ) -> Box<Self> {
        let root = workspace.root().to_path_buf();
        let config = *workspace.config();
        let site_enabled = settings.plugins.enabled(plugin_ids::SITE_PUBLISHING);
        let is_workspace = session_mode.is_workspace();
        let is_quick_note = session_mode.is_quick_note();

        let (recovery, session_persistence, pending_startup_session) = if isolated {
            (
                RecoveryController::disabled(),
                SessionPersistence::in_memory(),
                None,
            )
        } else if !is_workspace {
            // Single-File and Quick Note modes load user recents/pins without
            // restoring unrelated folder sessions or writing workspace session files.
            let data_dir = user_data_dir();
            let recovery = RecoveryController::open_deferred(data_dir.join("recovery"));
            (recovery, SessionPersistence::load_user_welcome(), None)
        } else {
            let data_dir = user_data_dir();
            let recovery = RecoveryController::open_deferred(data_dir.join("recovery"));
            let (session_persistence, session) =
                SessionPersistence::load_user_workspace(&root, auxiliary);
            let pending = (!auxiliary && !session.panes.is_empty()).then_some(session);
            (recovery, session_persistence, pending)
        };

        let show_gitignored = session_persistence.show_gitignored;
        let files_panel = FilesPanel::new_with_gitignore(workspace, site_enabled, show_gitignored);
        let mut folder_browser = if isolated {
            FolderBrowserState::new(workspace)
        } else {
            FolderBrowserState::new_lazy(workspace, show_gitignored)
        };
        folder_browser.set_open_gesture(settings.files.open_gesture);

        let mut problems = ProblemsState::new();
        problems.set_enabled(is_workspace);

        let sync_panel = SyncPanelState::new(&root, isolated || !is_workspace);

        let publish_registry = Arc::new(PublishRegistry::builtin());
        let publish_sidebar = PublishSidebarState::new(root.clone(), config, publish_registry);

        let feishu = if isolated {
            FeishuHostState::with_store_root(root.join(".pica-test-feishu"))
        } else if !is_workspace {
            FeishuHostState::with_store_root(user_data_dir().join("feishu-standalone"))
        } else {
            FeishuHostState::new()
        };

        let initial_glossary_global = settings.glossary.global_dir_path();
        let (initial_glossary_entries, initial_glossary_records) = if is_workspace
            && (isolated || cfg!(test) || rune::is_headless())
        {
            crate::definitions::load_workspace_glossary(&root, initial_glossary_global.as_deref())
        } else {
            (Vec::new(), Vec::new())
        };

        let mut inbox_panel = InboxPanel::new();
        if is_quick_note && (isolated || cfg!(test) || rune::is_headless()) {
            inbox_panel.refresh_sync(&root);
        }

        let sidecar = SidecarHost::new(&root, &session_mode, isolated);
        let artifacts =
            ArtifactHistoryHost::new(root.clone(), isolated || cfg!(test) || rune::is_headless());
        let external_plugins = if isolated || cfg!(test) {
            ExternalPluginRuntime::new_in_memory()
        } else {
            let mut rt = ExternalPluginRuntime::new_persistent();
            rt.discover(
                None,
                is_workspace.then_some(root.as_path()),
                &settings.plugins,
            );
            rt
        };
        #[cfg(feature = "script-plugins")]
        let mut external_plugins = external_plugins;
        #[cfg(feature = "script-plugins")]
        if is_workspace {
            let snap = PanelSnapshotContext {
                workspace_root: Some(root.clone()),
                ..PanelSnapshotContext::default()
            };
            external_plugins.sync_panel_snapshot(snap);
        }
        let waker_slot = WakerSlot::new();
        Box::new(Self {
            sidebar_tab: SidebarTab::Files,
            sidebar_collapsed: if is_workspace {
                settings.layout.sidebar_collapsed
            } else {
                true
            },
            sidebar_width: settings.layout.sidebar_width,
            active_surface: ActiveSurface::Document,
            dock: WindowDock::new(),
            quick_open: QuickOpen::new(),
            files_panel,
            inbox_panel,
            inbox_sidebar_collapsed: !is_quick_note,
            inbox_sidebar_width: INBOX_SIDEBAR_DEFAULT_W,
            folder_browser,
            pdf_tabs: BTreeMap::new(),
            resource_tabs: BTreeMap::new(),
            problems,
            artifacts,
            problems_drawer_open: false,
            bottom_dock_tab: BottomDockTab::Problems,
            bottom_dock_activity_filter: ActivityFilter::All,
            bottom_dock_expanded: false,
            sync_panel,
            publish_sidebar,
            publish_wizard: PublishWizardState::new(),
            export_panel: ExportPanel::new(),
            site_visibility: SiteVisibilityDialog::new(),
            site_export: SiteExportFlow::new(),
            feishu,
            tasks: TaskCenterHost::new(),
            toasts: ToastHost::new(),
            notifications: NotificationCenterHost::new(),
            autosave: AutosaveController::default(),
            recovery,
            session_persistence,
            comparison: ComparisonDialog::new(),
            media_import: MediaImportHost::new(),
            agent_decorations: AgentDecorationStore::default(),
            spell: SpellHost::new(isolated),
            active_popover: None,
            doc_ephemeral: BTreeMap::new(),
            local_history: if session_mode.is_single_file() && !isolated {
                LocalHistoryStore::single_file(&root)
            } else {
                LocalHistoryStore::new(&root, isolated || !is_workspace)
            },
            history_ui: LocalHistoryUiState::default(),
            doc_word_stats: DocWordStatsCache::default(),
            last_media_sync_at: None,
            workspace_stats: WorkspaceStatsHost::new(root.clone()),
            scattered_media_banner_dismissed: !is_workspace,
            workspace_glossary: initial_glossary_entries,
            workspace_glossary_records: initial_glossary_records,
            glossary_epoch: 1,
            glossary_browser: GlossaryBrowserState::default(),
            workspace_custom_syntax: if is_workspace
                && (isolated || cfg!(test) || rune::is_headless())
            {
                crate::custom_syntax::load_workspace_custom_syntax(&root)
            } else {
                CustomSyntaxRuleSet::default()
            },
            slash_menu: crate::slash_menu::SlashMenuState::default(),
            table_menu: TableMenuState::new(),
            mermaid_zoom: MermaidZoomMap::new(),
            rich_editor: crate::rich_editor::RichBlockEditorState::default(),
            open_menu: None,
            open_submenu: None,
            viewport_height: crate::window::NOTEBOOK_DEFAULT_SIZE.1,
            viewport_width: if is_workspace {
                1200.0
            } else {
                crate::window::NOTEBOOK_DEFAULT_SIZE.0
            },
            return_origin: None,
            waker: None,
            pending_startup_session,
            session_restore_slot: TaskSlot::with_waker(waker_slot.clone()),
            cached_feishu_status: None,
            last_media_sync: None,
            media_viewports: Default::default(),
            last_math_warmup: None,
            last_math_prefetch: None,
            last_visible_row_start: 0,
            saved_doc_scroll_anchors: HashMap::new(),
            last_scroll_commit_at: 0.0,
            startup_ready_done: isolated,
            staged_open: StagedOpenHost::new(),
            pending_open: None,
            staged_open_tokens: BTreeMap::new(),
            pending_tab_restores: BTreeMap::new(),
            restore_nav_gen: 0,
            tracked_tasks: Vec::new(),
            last_clock_secs: 0.0,
            pending_initial_file: None,
            unsaved_prompt: None,
            discard_recovery_confirm: None,
            collision_ui: CollisionUiState::default(),
            watch_degraded_reported: None,
            pending_frame_save: None,
            pending_notebook_size_save: None,
            dragging_tab: None,
            navigating_history: false,
            session_mode,
            move_to_workspace_modal: None,
            launcher_filter: rune::TextEdit::default(),
            launcher_selected: 0,
            launcher_last_filter: String::new(),
            empty_stage_recent_notes: if isolated && is_workspace {
                scan_workspace_recent_markdown_notes(&root, 5)
            } else {
                Vec::new()
            },
            empty_stage_slot: TaskSlot::with_waker(waker_slot.clone()),
            location_siblings_titles_slot: TaskSlot::with_waker(waker_slot.clone()),
            path_exists_cache: BTreeMap::new(),
            path_probe_slot: TaskSlot::with_waker(waker_slot.clone()),
            last_path_probe_sig: 0,
            last_tray_sig: 0,
            glossary_root: root,
            glossary_global_dir: initial_glossary_global,
            glossary_slot: TaskSlot::with_waker(waker_slot.clone()),
            waker_slot,
            sidecar,
            comments_panel: CommentsPanelState::default(),
            table_resize_preview: None,
            external_plugins,
            plugin_approval_modal: None,
            #[cfg(feature = "script-plugins")]
            last_plugin_panel_doc_sig: None,
            pending_plain_paste: false,
        })
    }

    /// Reads the cached existence flag for a recent/pinned workspace or file path without
    /// touching the filesystem on the UI thread (defaults to `true` while an initial async
    /// probe is still in flight).
    #[must_use]
    pub(crate) fn cached_path_exists(&self, path: &Path) -> bool {
        self.path_exists_cache
            .get(path)
            .copied()
            .unwrap_or_else(|| {
                if cfg!(test) || rune::is_headless() {
                    path.exists()
                } else {
                    true
                }
            })
    }

    pub(crate) fn reload_glossary_now(&mut self, root: &Path, global_dir: Option<&Path>) {
        self.glossary_root = root.to_path_buf();
        self.glossary_global_dir = global_dir.map(Path::to_path_buf);
        let (entries, records) = crate::definitions::load_workspace_glossary(root, global_dir);
        self.workspace_glossary = entries;
        self.workspace_glossary_records = records;
        self.glossary_epoch = self.glossary_epoch.wrapping_add(1);
    }

    pub(crate) fn schedule_glossary_reload(&mut self, root: PathBuf, global_dir: Option<PathBuf>) {
        self.glossary_root = root.clone();
        self.glossary_global_dir = global_dir.clone();
        if cfg!(test) || rune::is_headless() || self.waker.is_none() {
            let (entries, records) =
                crate::definitions::load_workspace_glossary(&root, global_dir.as_deref());
            self.workspace_glossary = entries;
            self.workspace_glossary_records = records;
            self.glossary_epoch = self.glossary_epoch.wrapping_add(1);
            self.workspace_custom_syntax =
                crate::custom_syntax::load_workspace_custom_syntax(&root);
            return;
        }
        let _ = self.glossary_slot.spawn("pica-glossary-load", move || {
            let loaded = crate::definitions::load_workspace_glossary(&root, global_dir.as_deref());
            let syntax = crate::custom_syntax::load_workspace_custom_syntax(&root);
            (loaded, syntax)
        });
    }

    /// Installs the Rune [`Waker`] into every background host owned by this window.
    pub(crate) fn install_waker(&mut self, waker: Waker) {
        macro_rules! fan_out_waker {
            ($w:expr; $($field:expr => $method:ident),* $(,)?) => {
                $( $field.$method($w.clone()); )*
            };
        }
        self.waker = Some(waker.clone());
        self.waker_slot.install(waker.clone());
        self.files_panel.install_waker(waker.clone());
        self.inbox_panel.install_waker(waker.clone());
        if self.session_mode.is_quick_note() && !(cfg!(test) || rune::is_headless()) {
            self.inbox_panel.refresh_async(self.glossary_root.clone());
        }
        if self.session_mode.is_workspace() && !(cfg!(test) || rune::is_headless()) {
            self.schedule_glossary_reload(
                self.glossary_root.clone(),
                self.glossary_global_dir.clone(),
            );
        }
        fan_out_waker!(waker;
            self.session_persistence => install_waker,
            self.quick_open => install_waker,
            self.folder_browser => install_waker,
            self.problems => install_waker,
            self.artifacts => install_waker,
            self.sync_panel => install_waker,
            self.publish_sidebar => install_waker,
            self.publish_wizard => install_waker,
            self.export_panel => install_waker,
            self.site_export => install_waker,
            self.site_visibility => install_waker,
            self.feishu => install_waker,
            self.comparison => install_waker,
            self.local_history => install_waker,
            self.recovery => start_async_scan,
            self.staged_open => install_waker,
            self.media_import => install_waker,
            self.doc_word_stats => install_waker,
            self.workspace_stats => install_waker,
            self.sidecar => install_waker,
        );
        for pdf in self.pdf_tabs.values_mut() {
            pdf.install_waker(waker.clone());
        }
        for res in self.resource_tabs.values_mut() {
            res.install_waker(waker.clone());
        }
    }

    /// Synchronizes visibility gates when switching sidebar tabs or surfaces.
    pub(crate) fn sync_visibility(&mut self, workspace: &mut LiveWorkspace) {
        let folder_visible = self.active_surface == ActiveSurface::FolderBrowser;
        self.folder_browser.set_visible(folder_visible);
        let problems_visible = self.problems_drawer_open;
        self.problems.set_visible(problems_visible, workspace);
        let artifacts_visible = self.history_ui.open;
        let artifact_live = artifacts_visible
            .then(|| {
                let target = self.artifacts.selected_target_path()?;
                let rel = workspace.resolve(target).ok()?;
                let doc_id = workspace.find_open(&rel)?;
                Some(workspace.document(doc_id)?.text().to_string())
            })
            .flatten();
        self.artifacts.set_visible(artifacts_visible, artifact_live);
        let settings_open = false;
        for ((slot, path), pdf) in &mut self.pdf_tabs {
            let mounted = !settings_open
                && self
                    .dock
                    .panes
                    .get(slot)
                    .and_then(DockPane::active_tab)
                    .is_some_and(|tab| matches!(tab, PaneTab::Pdf(p) if p == path));
            pdf.set_visible(mounted);
        }
        for ((slot, path), res) in &mut self.resource_tabs {
            let mounted = !settings_open
                && self
                    .dock
                    .panes
                    .get(slot)
                    .and_then(DockPane::active_tab)
                    .is_some_and(|tab| matches!(tab, PaneTab::Resource(p) if p == path));
            res.set_visible(mounted);
        }
    }

    /// Applies a committed [`PluginTransition`] to every per-window host.
    pub(crate) fn apply_plugin_transition(
        &mut self,
        transition: &PluginTransition,
        settings: &Settings,
        workspace: &mut LiveWorkspace,
        isolated: bool,
    ) {
        for &plugin_id in &transition.disabled {
            self.tasks.retire_plugin(plugin_id);
        }
        if transition.is_disabled(plugin_ids::SITE_PUBLISHING) {
            self.site_export.retire();
            self.site_visibility.close();
            self.publish_wizard.cancel_and_close();
            self.publish_sidebar.close();
        } else if transition.is_enabled(plugin_ids::SITE_PUBLISHING) {
            self.site_export.activate();
        }
        if transition.is_disabled(plugin_ids::FEISHU) {
            self.feishu.disable_plugin();
        } else if transition.is_enabled(plugin_ids::FEISHU) {
            if isolated {
                self.feishu.reload_links(workspace);
            } else {
                self.feishu.reload_links_async(workspace);
            }
        }
        self.files_panel.sync_from_session(
            workspace,
            settings.plugins.enabled(plugin_ids::SITE_PUBLISHING),
        );
        self.sync_visibility(workspace);
    }
}

// ── state_groups.rs ─────────────────────────────────────────────────────────────────
// Grouped per-window popover and per-document ephemeral state owned by [`WindowSubsystems`].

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
    ActivityCenter,
    AgentCenter {
        /// When true, anchor above the in-editor review pill; otherwise above the status bar Agent pill.
        anchor_review_bar: bool,
    },
    Definition(DefinitionPopover),
    QuickFix(QuickFixPopover),
    ProjectionMenu {
        doc_id: DocumentId,
        pane_slot: Option<PaneSlotId>,
    },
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

    pub(crate) fn activity_center_open(&self) -> bool {
        matches!(self.active_popover, Some(ActivePopover::ActivityCenter))
    }

    pub(crate) fn agent_center_open(&self) -> bool {
        matches!(self.active_popover, Some(ActivePopover::AgentCenter { .. }))
    }

    pub(crate) fn agent_center_anchor_review_bar(&self) -> bool {
        matches!(
            self.active_popover,
            Some(ActivePopover::AgentCenter {
                anchor_review_bar: true
            })
        )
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
