//! Application-wide subsystems shared across all native desktop windows.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use pica_github::{Client as GitHubClient, Endpoints as GitHubEndpoints};
use pica_settings::{AgentWriteMode, Settings, ThemeSetting};
use pica_workbench::plugins::ids as plugin_ids;
use pica_workbench::quit::QuitConfirmation;
use rune::{AppHandle, Waker};

use crate::agent_inline_review::InlineReviewStore;
use crate::github_panel::{GitHubHostState, LiveGitHubService};
use crate::i18n::LocaleHost;
use crate::ipc_agent_host::SingleInstanceHost;
use crate::keybindings::{KeybindingsHost, SharedKeybindings};
use crate::perf_monitor::PerfMonitorHandle;
use crate::persistence::SaveFlow;
use crate::rich_islands::RichIslandHub;
use crate::state::WorkbenchState;
use crate::tray_host::TrayHost;
use crate::usage_stats::AppUsageTracker;

/// Application-wide subsystems shared across all native windows.
pub(crate) struct AppSubsystems {
    /// Active locale state synchronized with `settings.general.language`.
    pub(crate) locale: LocaleHost,
    /// Optional single-instance Unix IPC listener (enabled in desktop runs, `None` in tests).
    pub(crate) single_instance: Option<SingleInstanceHost>,
    /// Shared rich editor islands (RaTeX math, native Mermaid, Tree-sitter highlight, media).
    pub(crate) islands: RichIslandHub,
    /// Shared non-blocking 3-step atomic save runner owned workspace-wide so closing an
    /// auxiliary window never orphans `open.saving == true` (#551).
    pub(crate) save_flow: SaveFlow,
    /// App-wide GitHub OAuth account, device flow, repo creation, and Docs Site publish.
    pub(crate) github: GitHubHostState,
    /// Process-wide shared user keybindings (`keybindings.toml`) synced across windows.
    pub(crate) keybindings: SharedKeybindings,
    /// Rune [`AppHandle`] for dynamic native macOS/Win32 menu bar rebuilds.
    pub(crate) app_handle: Rc<RefCell<Option<AppHandle<WorkbenchState>>>>,
    /// Last native-menu state fingerprint pushed through [`AppHandle::set_menu`].
    pub(crate) last_menu_signature: Option<u64>,
    /// macOS 2-second double-`Cmd+Q` quit confirmation state.
    pub(crate) quit_confirmation: QuitConfirmation<String>,
    /// Last custom `(sans, mono)` font family pair pushed via `Tx::set_font_families`.
    pub(crate) last_font_families: Option<(String, String)>,
    /// Plan A: live in-memory Agent changeset store for inline Keep/Undo review.
    pub(crate) inline_review: InlineReviewStore,
    /// Last non-read-only Agent write mode remembered when engaging the Agent Read-Only Safety Lock.
    pub(crate) last_writable_agent_mode: AgentWriteMode,
    /// Local-only persistent usage duration, daily open frequency, and lifetime line/word tracker.
    pub(crate) usage_tracker: AppUsageTracker,
    /// Last `pending_review_attention` rendered to the macOS Dock / taskbar icon.
    pub(crate) last_app_icon_state: Option<bool>,
    /// Last OS color scheme pushed via [`AppHandle::set_color_scheme`].
    pub(crate) last_color_scheme: Option<ThemeSetting>,
    /// Native OS menu bar / system tray host for Quick Note & Workspace switching.
    pub(crate) tray: TrayHost,
    /// Opt-in live Rune frame & cache performance monitor (`PICA_PERF_MONITOR` / command).
    pub(crate) perf_monitor: PerfMonitorHandle,
    /// Flag set by Rune's `App::on_ready` hook after the first frame is submitted.
    pub(crate) first_frame_ready: Arc<AtomicBool>,
    /// Monotonic counter bumped by `App::on_displays` whenever monitors or scaling change.
    pub(crate) displays_epoch: Arc<AtomicU64>,
    /// Keep-alive token for Rune's thread-rest cache reclamation hook.
    pub(crate) _rest_hook_token: Option<Arc<RichIslandHub>>,
    /// CLI-requested close-window keep-alive (`--keep-running`).
    pub(crate) force_keep_running: bool,
    /// Whether the primary GUI window is currently shown (false when hidden on close).
    pub(crate) main_window_visible: bool,
    /// Logical macOS Dock icon visibility (`false` while idling in tray/keep-alive mode).
    pub(crate) dock_icon_visible: bool,
    /// Number of `App::on_reopen` events handled by this live host.
    pub(crate) reopen_count: u64,
    /// Process/host startup timestamp for status telemetry.
    pub(crate) started_at: Instant,
    /// Process-wide monotonically bumped theme/style epoch driving island cache invalidation.
    pub(crate) theme_epoch: u64,
    /// Last resolved `(dark, settings_rev)` hash pushed into `islands.sync_theme_epoch`.
    pub(crate) last_theme_key: Option<u64>,
    /// Bounded session log of real `Warning` / `Error` runtime diagnostics (surfaced in Settings & IPC).
    pub(crate) runtime_errors: pica_workbench::RuntimeErrorLog,
}

impl AppSubsystems {
    /// Initializes application-wide subsystems.
    pub(crate) fn new(
        settings: &Settings,
        isolated: bool,
        single_instance: Option<SingleInstanceHost>,
    ) -> Self {
        let locale = if isolated {
            LocaleHost::isolated(settings.general.language)
        } else {
            LocaleHost::new(settings.general.language)
        };

        let github = if isolated {
            let mut gh = GitHubHostState::new(Arc::new(LiveGitHubService::memory_only(
                GitHubClient::new(GitHubEndpoints::github()),
                None,
            )));
            gh.set_github_manager_enabled(settings.plugins.enabled(plugin_ids::GITHUB));
            gh
        } else {
            let mut gh = GitHubHostState::production();
            gh.set_site_publishing_enabled(settings.plugins.enabled(plugin_ids::SITE_PUBLISHING));
            gh.set_github_manager_enabled(settings.plugins.enabled(plugin_ids::GITHUB));
            gh
        };
        let single_instance = if isolated {
            single_instance
        } else {
            single_instance.or_else(|| SingleInstanceHost::acquire_user().ok())
        };
        let keybindings = if isolated {
            KeybindingsHost::shared_in_memory()
        } else {
            KeybindingsHost::shared_user()
        };

        Self {
            locale,
            single_instance,
            islands: RichIslandHub::new(),
            save_flow: SaveFlow::new(),
            github,
            keybindings,
            app_handle: Rc::new(RefCell::new(None)),
            last_menu_signature: None,
            quit_confirmation: QuitConfirmation::default(),
            last_font_families: None,
            inline_review: InlineReviewStore::default(),
            last_writable_agent_mode: match settings.agent.write_mode {
                AgentWriteMode::ReadOnly => AgentWriteMode::Review,
                other => other,
            },
            usage_tracker: AppUsageTracker::load(isolated),
            last_app_icon_state: None,
            last_color_scheme: None,
            tray: TrayHost::new(),
            perf_monitor: PerfMonitorHandle::from_env(isolated),
            first_frame_ready: Arc::new(AtomicBool::new(false)),
            displays_epoch: Arc::new(AtomicU64::new(1)),
            _rest_hook_token: None,
            force_keep_running: false,
            main_window_visible: true,
            dock_icon_visible: true,
            reopen_count: 0,
            started_at: Instant::now(),
            theme_epoch: 1,
            last_theme_key: None,
            runtime_errors: pica_workbench::RuntimeErrorLog::new(),
        }
    }

    /// Records a real session `Warning` or `Error` into [`Self::runtime_errors`]
    /// with wall-clock Unix milliseconds (or `0` in deterministic tests).
    pub(crate) fn record_runtime_error(
        &mut self,
        severity: pica_workbench::RuntimeErrorSeverity,
        source: impl Into<String>,
        message: impl Into<String>,
    ) {
        let ts = if cfg!(test) {
            0
        } else {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0_u64, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        };
        self.runtime_errors.record(severity, source, message, ts);
    }

    /// Installs the Rune [`Waker`] into app-level background hosts.
    pub(crate) fn install_waker(&mut self, waker: Waker) {
        if let Some(ref ipc) = self.single_instance {
            ipc.install_waker(waker.clone());
        }
        self.islands.install_waker(waker.clone());
        self.save_flow.install_waker(waker.clone());
        self.github.install_waker(waker.clone());
        self.tray.install_waker(waker);
    }
}
