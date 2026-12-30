//! Cross-platform OS & macOS TCC permissions probing, update-signature tracking,
//! startup permission onboarding, and deep links into System Settings.
//!
//! Because Pica distributes ad-hoc signed macOS builds without a paid Apple
//! Developer certificate, every update changes the executable's code-directory
//! hash (CDHash) and causes macOS TCC to invalidate previous folder / Full Disk
//! Access / Keychain grants. This module:
//! - Detects first launch, executable updates (`version:mtime:size` signature
//!   drift), and lost workspace directory access.
//! - Probes Full Disk Access, Keychain reachability, and workspace/standard
//!   folders safely off the UI thread (`TaskSlot`, zero `unsafe`).
//! - Never triggers macOS TCC popups passively; folder prompts fire only when
//!   the user explicitly clicks a Request button.

mod view;

pub(crate) use self::view::{
    ICON_PERMISSIONS, PermissionsViewActions, permissions_onboarding_view,
    system_permissions_cards_view as view_cards,
};

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::async_slot::{TaskSlot, WakerSlot};

/// Current status of a system permission check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PermissionStatus {
    /// Confirmed readable / reachable by the current build.
    Granted,
    /// Access was denied by the OS (`PermissionDenied` / not enabled in TCC).
    Denied,
    /// Not yet prompted/checked passively (e.g. macOS TCC folder before user request).
    #[default]
    NotChecked,
    /// Target folder or service is absent on this machine.
    Unavailable,
}

/// Kind of protected folder tracked in the Permissions checklist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum FolderTargetKind {
    Desktop,
    Documents,
    Downloads,
    RecentWorkspace,
}

/// One directory entry in the Files & Folders permission checklist.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FolderPermissionItem {
    pub id: String,
    pub kind: FolderTargetKind,
    pub label: String,
    pub path: PathBuf,
    pub status: PermissionStatus,
}

/// Allowlisted macOS System Settings panes Pica can open directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SystemSettingsPane {
    FilesAndFolders,
    FullDiskAccess,
    KeychainAccess,
}

/// Why the standalone Startup Permissions Page was opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnboardingReason {
    FirstLaunch,
    AppUpdated,
    WorkspaceAccessLost,
    ManualReview,
}

/// Immutable probe snapshot displayed by both the Startup Permissions Page and
/// `Settings -> Permissions`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PermissionsSnapshot {
    pub folders: Vec<FolderPermissionItem>,
    pub full_disk_access: PermissionStatus,
    pub keychain: PermissionStatus,
    pub probed_once: bool,
}

impl PermissionsSnapshot {
    /// Returns `true` if all checked/existing folder entries are granted (or FDA is granted).
    #[must_use]
    pub(crate) fn folders_ready(&self) -> bool {
        if self.full_disk_access == PermissionStatus::Granted {
            return true;
        }
        let existing = self
            .folders
            .iter()
            .filter(|f| f.status != PermissionStatus::Unavailable)
            .collect::<Vec<_>>();
        !existing.is_empty()
            && existing
                .iter()
                .all(|f| f.status == PermissionStatus::Granted)
    }
}

/// Window-owned controller for system permissions state, off-thread probes, and
/// the standalone startup permissions page.
pub(crate) struct PermissionsHost {
    pub onboarding_open: bool,
    pub onboarding_reason: Option<OnboardingReason>,
    pub build_signature: String,
    pub app_bundle_path: Option<PathBuf>,
    pub snapshot: PermissionsSnapshot,
    pub checking: bool,
    pub status_notice: Option<String>,
    pub last_opened_pane: Option<SystemSettingsPane>,
    /// Tracks standard folders that have already been explicitly probed in this
    /// session so subsequent passive refreshes can re-read them without prompting.
    explicitly_probed_folders: BTreeSet<String>,
    probe_slot: TaskSlot<PermissionsSnapshot>,
}

impl PermissionsHost {
    /// Creates a new permissions host bound to the window's shared [`WakerSlot`].
    #[must_use]
    pub(crate) fn new(waker: WakerSlot) -> Self {
        Self {
            onboarding_open: false,
            onboarding_reason: None,
            build_signature: current_build_signature(),
            app_bundle_path: current_app_bundle_path(),
            snapshot: PermissionsSnapshot::default(),
            checking: false,
            status_notice: None,
            last_opened_pane: None,
            explicitly_probed_folders: BTreeSet::new(),
            probe_slot: TaskSlot::with_waker(waker),
        }
    }

    /// Evaluates startup onboarding purely from build signature before the native
    /// OS window is created so macOS opens directly at the roomy Permissions
    /// window size (`860×700`) without flashing at the compact `560×500` Launcher size.
    pub(crate) fn precheck_startup_onboarding_before_window(
        &mut self,
        isolated: bool,
        saved_signature: Option<&str>,
    ) -> bool {
        let headless = rune::is_headless() || cfg!(test);
        let is_macos = cfg!(target_os = "macos");
        let Some(reason) = evaluate_startup_onboarding(
            is_macos,
            isolated,
            headless,
            saved_signature,
            &self.build_signature,
            false,
        ) else {
            return false;
        };
        self.onboarding_open = true;
        self.onboarding_reason = Some(reason);
        self.status_notice = None;
        true
    }

    /// Evaluates startup onboarding conditions and opens the standalone startup
    /// permissions page when required (macOS first launch, after app/signature
    /// update, or when an existing workspace lost access).
    pub(crate) fn evaluate_and_maybe_open_on_startup(
        &mut self,
        isolated: bool,
        saved_signature: Option<&str>,
        workspace_roots: Vec<PathBuf>,
    ) -> bool {
        let headless = rune::is_headless() || cfg!(test);
        let is_macos = cfg!(target_os = "macos");
        // Only probe workspace roots before onboarding when the build signature
        // is already verified (daily launch); on first launch or after an
        // unsigned update we already open the Startup Permissions Page, so avoid
        // triggering surprise macOS TCC popups before the page renders.
        let already_verified = saved_signature == Some(self.build_signature.as_str());
        let any_ws_denied = is_macos
            && !isolated
            && !headless
            && already_verified
            && workspace_roots
                .iter()
                .any(|p| probe_dir_read(p) == PermissionStatus::Denied);
        let Some(reason) = evaluate_startup_onboarding(
            is_macos,
            isolated,
            headless,
            saved_signature,
            &self.build_signature,
            any_ws_denied,
        ) else {
            return false;
        };
        self.open_onboarding(reason, workspace_roots, isolated);
        true
    }

    /// Opens the standalone Startup Permissions Page and refreshes passive status.
    pub(crate) fn open_onboarding(
        &mut self,
        reason: OnboardingReason,
        workspace_roots: Vec<PathBuf>,
        isolated: bool,
    ) {
        self.onboarding_open = true;
        self.onboarding_reason = Some(reason);
        self.status_notice = None;
        self.refresh_passive(workspace_roots, isolated);
    }

    /// Closes the standalone Startup Permissions Page without touching settings.
    pub(crate) fn close_onboarding(&mut self) {
        self.onboarding_open = false;
    }

    /// Starts a non-intrusive passive status check (off-thread in desktop runs,
    /// synchronous in isolated/test runs). Never triggers macOS TCC prompts for
    /// untouched standard folders.
    pub(crate) fn refresh_passive(&mut self, workspace_roots: Vec<PathBuf>, isolated: bool) {
        let probed_ids = self.explicitly_probed_folders.clone();
        if isolated || cfg!(test) || rune::is_headless() {
            self.snapshot = run_probe(workspace_roots, ProbeMode::Passive { probed_ids }, true);
            self.checking = false;
            return;
        }
        self.checking = self.probe_slot.spawn("pica-permissions-probe", move || {
            run_probe(workspace_roots, ProbeMode::Passive { probed_ids }, false)
        });
    }

    /// Explicitly probes one folder (`std::fs::read_dir`) to trigger macOS's native
    /// TCC Allow prompt if undetermined, or confirm `Granted`/`Denied`.
    pub(crate) fn request_folder(
        &mut self,
        folder_id: String,
        workspace_roots: Vec<PathBuf>,
        isolated: bool,
    ) {
        self.explicitly_probed_folders.insert(folder_id.clone());
        self.status_notice = None;
        let probed_ids = self.explicitly_probed_folders.clone();
        if isolated || cfg!(test) || rune::is_headless() {
            self.snapshot = run_probe(
                workspace_roots,
                ProbeMode::RequestOne {
                    target_id: folder_id,
                    probed_ids,
                },
                true,
            );
            self.checking = false;
            return;
        }
        self.checking = self.probe_slot.spawn("pica-permissions-request", move || {
            run_probe(
                workspace_roots,
                ProbeMode::RequestOne {
                    target_id: folder_id,
                    probed_ids,
                },
                false,
            )
        });
    }

    /// Explicitly probes all common macOS folders (`Desktop`, `Documents`,
    /// `Downloads`, and known recent workspaces) in sequence.
    pub(crate) fn request_all_folders(&mut self, workspace_roots: Vec<PathBuf>, isolated: bool) {
        for id in ["desktop", "documents", "downloads"] {
            self.explicitly_probed_folders.insert(id.to_owned());
        }
        self.status_notice = None;
        if isolated || cfg!(test) || rune::is_headless() {
            self.snapshot = run_probe(workspace_roots, ProbeMode::RequestAll, true);
            self.checking = false;
            return;
        }
        self.checking = self
            .probe_slot
            .spawn("pica-permissions-request-all", move || {
                run_probe(workspace_roots, ProbeMode::RequestAll, false)
            });
    }

    /// Opens an allowlisted macOS System Settings privacy pane (or Keychain Access).
    pub(crate) fn open_system_settings(&mut self, pane: SystemSettingsPane) -> Result<(), String> {
        self.last_opened_pane = Some(pane);
        if cfg!(test) || rune::is_headless() {
            return Ok(());
        }
        open_system_settings_os(pane)
    }

    /// Drains any completed background permission probe.
    pub(crate) fn poll(&mut self) -> bool {
        if let Some(next) = self.probe_slot.poll() {
            self.snapshot = next;
            self.checking = false;
            return true;
        }
        false
    }
}

/// Pure decision function governing whether the standalone Startup Permissions
/// Page should automatically open on app launch.
#[must_use]
pub(crate) fn evaluate_startup_onboarding(
    is_macos: bool,
    isolated: bool,
    headless: bool,
    saved_signature: Option<&str>,
    current_signature: &str,
    any_workspace_denied: bool,
) -> Option<OnboardingReason> {
    if !is_macos || isolated || headless {
        return None;
    }
    if any_workspace_denied {
        return Some(OnboardingReason::WorkspaceAccessLost);
    }
    match saved_signature {
        None => Some(OnboardingReason::FirstLaunch),
        Some(prev) if prev != current_signature => Some(OnboardingReason::AppUpdated),
        Some(_) => None,
    }
}

/// Computes a lightweight signature of the running binary (`vX.Y.Z:mtime:size`)
/// so ad-hoc macOS rebuilds/updates are reliably detected without hashing the
/// whole executable at startup.
#[must_use]
pub(crate) fn current_build_signature() -> String {
    let version = env!("CARGO_PKG_VERSION");
    let Ok(exe) = std::env::current_exe() else {
        return format!("v{version}");
    };
    let Ok(meta) = std::fs::metadata(&exe) else {
        return format!("v{version}");
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    format!("v{version}:{mtime}:{}", meta.len())
}

/// Resolves the enclosing `Pica.app` bundle path on macOS (or falls back to the
/// running executable path) for one-click "Show in Finder".
#[must_use]
pub(crate) fn current_app_bundle_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    for ancestor in exe.ancestors() {
        if ancestor
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("app"))
        {
            return Some(ancestor.to_path_buf());
        }
    }
    Some(exe)
}

#[derive(Clone, Debug)]
enum ProbeMode {
    Passive {
        probed_ids: BTreeSet<String>,
    },
    RequestOne {
        target_id: String,
        probed_ids: BTreeSet<String>,
    },
    RequestAll,
}

fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("USERPROFILE").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME").map(PathBuf::from)
    }
}

/// Formats a directory path concisely for the permissions list by abbreviating
/// the user's home directory prefix as `~`.
pub(super) fn compact_display_path(path: &Path) -> String {
    if let Some(home) = user_home_dir()
        && let Ok(rel) = path.strip_prefix(&home)
    {
        if rel.as_os_str().is_empty() {
            return "~".to_owned();
        }
        return format!("~/{}", rel.display());
    }
    path.display().to_string()
}

fn probe_dir_read(path: &Path) -> PermissionStatus {
    match std::fs::read_dir(path) {
        Ok(_) => PermissionStatus::Granted,
        Err(err) if err.kind() == ErrorKind::PermissionDenied => PermissionStatus::Denied,
        Err(err) if err.kind() == ErrorKind::NotFound => PermissionStatus::Unavailable,
        Err(_) => PermissionStatus::Denied,
    }
}

/// Non-intrusively probes macOS Full Disk Access without triggering any OS popup.
/// Opening protected TCC / Safari database paths succeeds iff FDA is granted.
fn probe_full_disk_access(home: Option<&Path>, skip_os_probe: bool) -> PermissionStatus {
    if !cfg!(target_os = "macos") {
        return PermissionStatus::Unavailable;
    }
    if skip_os_probe {
        return PermissionStatus::NotChecked;
    }
    let Some(home) = home else {
        return PermissionStatus::NotChecked;
    };
    let probes = [
        home.join("Library/Application Support/com.apple.TCC/TCC.db"),
        home.join("Library/Safari/Bookmarks.plist"),
        PathBuf::from("/Library/Application Support/com.apple.TCC/TCC.db"),
    ];
    let mut saw_denied = false;
    for candidate in probes {
        match std::fs::File::open(&candidate) {
            Ok(_) => return PermissionStatus::Granted,
            Err(err) if err.kind() == ErrorKind::PermissionDenied => saw_denied = true,
            Err(_) => {}
        }
    }
    if saw_denied {
        PermissionStatus::Denied
    } else {
        PermissionStatus::NotChecked
    }
}

fn probe_keychain(skip_os_probe: bool) -> PermissionStatus {
    if skip_os_probe {
        return PermissionStatus::NotChecked;
    }
    if pica_github::KeychainStore::reachable() {
        PermissionStatus::Granted
    } else {
        PermissionStatus::Denied
    }
}

fn run_probe(
    workspace_roots: Vec<PathBuf>,
    mode: ProbeMode,
    skip_os_probe: bool,
) -> PermissionsSnapshot {
    let home = user_home_dir();
    let full_disk_access = probe_full_disk_access(home.as_deref(), skip_os_probe);
    let keychain = probe_keychain(skip_os_probe);

    let mut folders = Vec::new();
    let mut seen_paths: BTreeSet<PathBuf> = BTreeSet::new();

    if let Some(ref home_dir) = home {
        for (id, kind, sub, label_key) in [
            (
                "desktop",
                FolderTargetKind::Desktop,
                "Desktop",
                "permissions.folder_desktop",
            ),
            (
                "documents",
                FolderTargetKind::Documents,
                "Documents",
                "permissions.folder_documents",
            ),
            (
                "downloads",
                FolderTargetKind::Downloads,
                "Downloads",
                "permissions.folder_downloads",
            ),
        ] {
            let path = home_dir.join(sub);
            seen_paths.insert(path.clone());
            let should_probe = match &mode {
                ProbeMode::RequestAll => true,
                ProbeMode::RequestOne {
                    target_id,
                    probed_ids,
                } => target_id == id || probed_ids.contains(id) || !cfg!(target_os = "macos"),
                ProbeMode::Passive { probed_ids } => {
                    probed_ids.contains(id) || !cfg!(target_os = "macos")
                }
            };
            let status = if skip_os_probe || full_disk_access == PermissionStatus::Granted {
                if path.exists() {
                    PermissionStatus::Granted
                } else {
                    PermissionStatus::Unavailable
                }
            } else if should_probe {
                probe_dir_read(&path)
            } else if !path.exists() {
                PermissionStatus::Unavailable
            } else {
                PermissionStatus::NotChecked
            };
            folders.push(FolderPermissionItem {
                id: id.to_owned(),
                kind,
                label: crate::i18n::tr(label_key),
                path,
                status,
            });
        }
    }

    for (idx, root) in workspace_roots.into_iter().take(4).enumerate() {
        if !seen_paths.insert(root.clone()) {
            continue;
        }
        let id = format!("workspace-{idx}");
        let name = root
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_owned)
            .unwrap_or_else(|| root.display().to_string());
        let tcc_parent_id = if cfg!(target_os = "macos") {
            home.as_ref().and_then(|h| {
                [
                    ("desktop", "Desktop"),
                    ("documents", "Documents"),
                    ("downloads", "Downloads"),
                ]
                .into_iter()
                .find_map(|(pid, sub)| root.starts_with(h.join(sub)).then_some(pid))
            })
        } else {
            None
        };
        let should_probe = match &mode {
            ProbeMode::RequestAll => true,
            ProbeMode::RequestOne {
                target_id,
                probed_ids,
            } => {
                target_id == &id
                    || probed_ids.contains(&id)
                    || tcc_parent_id.is_none_or(|pid| target_id == pid || probed_ids.contains(pid))
            }
            ProbeMode::Passive { probed_ids } => {
                probed_ids.contains(&id) || tcc_parent_id.is_none_or(|pid| probed_ids.contains(pid))
            }
        };
        let status = if full_disk_access == PermissionStatus::Granted && root.exists() {
            PermissionStatus::Granted
        } else if should_probe {
            probe_dir_read(&root)
        } else if !root.exists() {
            PermissionStatus::Unavailable
        } else {
            PermissionStatus::NotChecked
        };
        folders.push(FolderPermissionItem {
            id,
            kind: FolderTargetKind::RecentWorkspace,
            label: name,
            path: root,
            status,
        });
    }

    PermissionsSnapshot {
        folders,
        full_disk_access,
        keychain,
        probed_once: true,
    }
}

#[cfg(target_os = "macos")]
fn open_system_settings_os(pane: SystemSettingsPane) -> Result<(), String> {
    let mut cmd = std::process::Command::new("/usr/bin/open");
    match pane {
        SystemSettingsPane::FilesAndFolders => {
            cmd.arg(
                "x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders",
            );
        }
        SystemSettingsPane::FullDiskAccess => {
            cmd.arg("x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles");
        }
        SystemSettingsPane::KeychainAccess => {
            cmd.args(["-a", "Keychain Access"]);
        }
    }
    cmd.spawn().map(|_| ()).map_err(|err| err.to_string())
}

#[cfg(not(target_os = "macos"))]
fn open_system_settings_os(_pane: SystemSettingsPane) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
#[path = "../permissions_tests.rs"]
mod tests;
