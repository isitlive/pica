//! Unified single-truth [`LiveWorkspace`] (one canonical `WorkspaceSession` +
//! live control-plane engine), multi-window disjoint workspace pool, and Unix
//! single-instance + CLI control-plane IPC host (`pica-ipc`).

use pica_agent::{AgentServer, ServerConfig, WriteMode};
use pica_ipc::{ClientKind, Endpoint, IpcClient, Request, Response, SingleInstance};
use pica_settings::AgentWriteMode;
use pica_workspace::{WorkspaceConfig, WorkspaceError, WorkspaceSession};
use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "ipc_agent_host_tests.rs"]
mod tests;

/// Single canonical workspace host uniting [`WorkspaceSession`] (editor Rope,
/// lossless CST, open documents, undo history) and the live control-plane engine
/// (`AgentServer` command dispatcher + proposal store) over ONE `WorkspaceSession`.
///
/// Derefs directly to [`WorkspaceSession`] so every UI/editor call site works
/// against the exact same live documents that CLI control-plane commands read
/// and mutate.
pub struct LiveWorkspace {
    server: AgentServer,
}

impl LiveWorkspace {
    /// Opens a workspace root wrapped in a live-enabled control-plane server.
    pub(crate) fn open(
        root: &Path,
        config: WorkspaceConfig,
        write_mode: WriteMode,
    ) -> Result<Self, WorkspaceError> {
        let session = WorkspaceSession::open(root, config)?;
        Ok(Self::from_session(session, write_mode))
    }

    /// Opens an unwatched placeholder workspace (for the Welcome launcher screen) without
    /// allocating an OS recursive file watcher on a temporary directory.
    pub(crate) fn open_unwatched(
        root: &Path,
        config: WorkspaceConfig,
        write_mode: WriteMode,
    ) -> Result<Self, WorkspaceError> {
        let session = WorkspaceSession::open_unwatched(root, config)?;
        Ok(Self::from_session(session, write_mode))
    }

    /// Wraps an already-opened [`WorkspaceSession`] in a live control-plane server.
    #[must_use]
    pub(crate) fn from_session(session: WorkspaceSession, write_mode: WriteMode) -> Self {
        let server_cfg = ServerConfig {
            mode: write_mode,
            defer_auto_apply_save: true,
            ..ServerConfig::default()
        };
        let mut server = AgentServer::new(session, server_cfg);
        server.enable_live();
        Self { server }
    }

    /// Read access to the underlying control-plane engine.
    #[must_use]
    pub(crate) fn agent(&self) -> &AgentServer {
        &self.server
    }

    /// Mutable access to the underlying control-plane engine (sharing the exact
    /// same `WorkspaceSession` as the Rune editor).
    #[must_use]
    pub(crate) fn agent_mut(&mut self) -> &mut AgentServer {
        &mut self.server
    }
}

impl Deref for LiveWorkspace {
    type Target = WorkspaceSession;

    fn deref(&self) -> &Self::Target {
        self.server.workspace()
    }
}

impl DerefMut for LiveWorkspace {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.server.workspace_mut()
    }
}

/// Maps `pica_settings::AgentWriteMode` to `pica_agent::WriteMode`.
#[must_use]
pub(crate) fn map_write_mode(mode: AgentWriteMode) -> WriteMode {
    match mode {
        AgentWriteMode::ReadOnly => WriteMode::ReadOnly,
        AgentWriteMode::Review => WriteMode::Review,
        AgentWriteMode::Auto => WriteMode::Auto,
    }
}

/// Maximum concurrent IPC peer worker threads allowed per desktop instance.
const MAX_CONCURRENT_IPC_PEERS: usize = 32;

/// Incoming IPC event accepted by the background IPC host thread.
pub(crate) enum IpcEvent {
    /// Focus the existing desktop instance.
    Activate,
    /// Open a folder or file path in the matching window or switch workspace.
    OpenPath(PathBuf),
    /// Structured CLI control-plane command awaiting a response via `reply_tx`.
    CliCommand {
        /// Optional workspace path to verify against the open desktop workspace.
        workspace: Option<PathBuf>,
        /// Registered command name (e.g. `ui_status`, `doc_read`, `doc_edit_section`).
        command: String,
        /// Structured JSON arguments object.
        args: serde_json::Value,
        /// Caller identifier shown in Agent highlights / review history.
        client: Option<String>,
        /// Optional client write-mode tag (desktop enforces its own `read-only` / `review` / `auto` setting).
        mode: Option<String>,
        /// One-shot channel delivering the computed [`Response`] back to the socket worker thread.
        reply_tx: SyncSender<Response>,
    },
}

struct RunningIpcWorker {
    endpoint: Endpoint,
    shutdown: Arc<AtomicBool>,
    has_queued: Arc<AtomicBool>,
    waker: Arc<Mutex<Option<rune::Waker>>>,
    app_handle: Arc<Mutex<Option<rune::AppHandle<crate::state::WorkbenchState>>>>,
    rx: Mutex<Receiver<IpcEvent>>,
    acceptor: Option<JoinHandle<()>>,
}

/// Single-instance & CLI control-plane IPC listener (`pica-ipc`).
///
/// Runs all socket `accept`, `handshake`, `receive`, and `respond` I/O off the
/// Rune UI main thread. Read-only probes dispatch directly through Rune's
/// `AppHandle::update_if(|s, _| { ...; false })` with zero extra UI redraws.
pub(crate) struct SingleInstanceHost {
    worker: Option<RunningIpcWorker>,
}

impl Default for SingleInstanceHost {
    fn default() -> Self {
        Self::disabled()
    }
}

impl Drop for SingleInstanceHost {
    fn drop(&mut self) {
        let Some(mut worker) = self.worker.take() else {
            return;
        };
        worker.shutdown.store(true, Ordering::Release);
        worker.endpoint.wake();
        if let Some(handle) = worker.acceptor.take() {
            let _ = handle.join();
        }
    }
}

impl SingleInstanceHost {
    /// Disabled host (used in tests that do not bind a user socket).
    #[must_use]
    pub(crate) fn disabled() -> Self {
        Self { worker: None }
    }

    fn spawn_from_listener(listener: SingleInstance) -> Self {
        let endpoint = listener.endpoint().clone();
        let _ = listener.set_nonblocking(false);
        let shutdown = Arc::new(AtomicBool::new(false));
        let has_queued = Arc::new(AtomicBool::new(false));
        let waker: Arc<Mutex<Option<rune::Waker>>> = Arc::new(Mutex::new(None));
        let app_handle: Arc<Mutex<Option<rune::AppHandle<crate::state::WorkbenchState>>>> =
            Arc::new(Mutex::new(None));
        let (tx, rx) = mpsc::channel::<IpcEvent>();

        let bridge = DesktopRpcBridge {
            tx: tx.clone(),
            waker: Arc::clone(&waker),
            has_queued: Arc::clone(&has_queued),
            shutdown: Arc::clone(&shutdown),
            app_handle: Arc::clone(&app_handle),
            coalesced: CoalescedIpcQueue::default(),
        };

        let shutdown_bg = Arc::clone(&shutdown);
        let active_peers = Arc::new(AtomicUsize::new(0));

        let acceptor = thread::Builder::new()
            .name("pica-ipc-accept".to_owned())
            .spawn(move || {
                while !shutdown_bg.load(Ordering::Acquire) {
                    let pending = match listener.accept_blocking() {
                        Ok(p) => p,
                        Err(_) => {
                            if shutdown_bg.load(Ordering::Acquire) {
                                break;
                            }
                            thread::sleep(Duration::from_millis(20));
                            continue;
                        }
                    };
                    if shutdown_bg.load(Ordering::Acquire) {
                        break;
                    }
                    let prev = active_peers.fetch_add(1, Ordering::AcqRel);
                    if prev >= MAX_CONCURRENT_IPC_PEERS {
                        active_peers.fetch_sub(1, Ordering::AcqRel);
                        drop(pending);
                        continue;
                    }
                    let bridge_peer = bridge.clone();
                    let peers_ref = Arc::clone(&active_peers);
                    let _ = thread::Builder::new()
                        .name("pica-ipc-peer".to_owned())
                        .spawn(move || {
                            handle_ipc_peer(pending, &bridge_peer);
                            peers_ref.fetch_sub(1, Ordering::AcqRel);
                        });
                }
                // `listener` drops here, releasing `desktop.sock` & `desktop.lock` cleanly.
                drop(listener);
            })
            .ok();

        Self {
            worker: Some(RunningIpcWorker {
                endpoint,
                shutdown,
                has_queued,
                waker,
                app_handle,
                rx: Mutex::new(rx),
                acceptor,
            }),
        }
    }

    /// Acquires the user single-instance IPC socket, or returns `Err(endpoint)`
    /// if another primary host already holds it.
    pub(crate) fn acquire_user() -> Result<Self, Endpoint> {
        let Ok(endpoint) = Endpoint::user() else {
            return Ok(Self::disabled());
        };
        Self::acquire_endpoint(endpoint)
    }

    /// Acquires an explicit `endpoint` (used by `--ipc-dir` and deterministic tests),
    /// or returns `Err(endpoint)` if another live host already holds it.
    pub(crate) fn acquire_endpoint(endpoint: Endpoint) -> Result<Self, Endpoint> {
        match SingleInstance::acquire(endpoint.clone()) {
            Ok(Some(listener)) => Ok(Self::spawn_from_listener(listener)),
            Ok(None) => Err(endpoint),
            Err(_) => Ok(Self::disabled()),
        }
    }

    /// Acquires an explicit endpoint directory (deterministic tests).
    #[cfg(test)]
    pub(crate) fn acquire_at(dir: PathBuf) -> Result<Option<Self>, pica_ipc::IpcError> {
        let endpoint = Endpoint::new(dir);
        Ok(SingleInstance::acquire(endpoint)?.map(Self::spawn_from_listener))
    }

    /// Installs Rune's [`rune::Waker`] so incoming CLI/secondary-launch connections
    /// wake the UI loop immediately even when all windows are idle.
    pub(crate) fn install_waker(&self, waker: rune::Waker) {
        let Some(worker) = &self.worker else {
            return;
        };
        let wake_now = worker.has_queued.load(Ordering::Acquire);
        if let Ok(mut slot) = worker.waker.lock() {
            *slot = Some(waker.clone());
        }
        if wake_now {
            waker();
        }
    }

    /// Returns the shared `AppHandle` slot so `window::app` can install the
    /// handle immediately after `App::new` (before moving `WorkbenchState` into `init`).
    pub(crate) fn app_handle_slot(
        &self,
    ) -> Option<Arc<Mutex<Option<rune::AppHandle<crate::state::WorkbenchState>>>>> {
        self.worker.as_ref().map(|w| Arc::clone(&w.app_handle))
    }

    /// Directory owning this host's IPC socket.
    #[must_use]
    pub(crate) fn ipc_dir(&self) -> Option<&Path> {
        self.worker.as_ref().map(|w| w.endpoint.directory())
    }

    /// Forwards a secondary CLI launch to the running primary desktop instance.
    pub(crate) fn forward_launch(endpoint: &Endpoint, path: Option<PathBuf>) -> bool {
        let Ok(mut client) = IpcClient::connect(endpoint, ClientKind::Desktop) else {
            return false;
        };
        let req = match path {
            Some(path) => Request::Open { path },
            None => Request::Activate,
        };
        client.request(&req).is_ok()
    }

    /// Drains already-received [`IpcEvent`]s without performing any socket I/O on the UI thread.
    pub(crate) fn poll(&self) -> Vec<IpcEvent> {
        let Some(worker) = &self.worker else {
            return Vec::new();
        };
        worker.has_queued.store(false, Ordering::Release);
        let Ok(rx) = worker.rx.lock() else {
            return Vec::new();
        };
        let mut events = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            events.push(ev);
        }
        events
    }
}

fn notify_ipc_event(
    tx: &Sender<IpcEvent>,
    waker: &Mutex<Option<rune::Waker>>,
    has_queued: &AtomicBool,
    event: IpcEvent,
) -> bool {
    if tx.send(event).is_err() {
        return false;
    }
    has_queued.store(true, Ordering::Release);
    if let Ok(guard) = waker.lock()
        && let Some(ref w) = *guard
    {
        w();
    }
    true
}

fn handle_ipc_peer(pending: pica_ipc::PendingConnection, bridge: &DesktopRpcBridge) {
    let Ok(mut conn) = pending.handshake() else {
        return;
    };
    let kind = conn.kind();
    let handshake_ws = conn.workspace().map(Path::to_path_buf);

    while !bridge.shutdown.load(Ordering::Acquire) {
        let Ok(Some(req)) = conn.receive() else {
            break;
        };
        match (kind, req) {
            (_, Request::Activate) => {
                let _ = conn.respond(&Response::Opened);
                if let Some(handle) = bridge.cloned_app_handle() {
                    handle.update_if(|state, tx| {
                        state.ensure_primary_window_visible(tx);
                        true
                    });
                } else if !notify_ipc_event(
                    &bridge.tx,
                    &bridge.waker,
                    &bridge.has_queued,
                    IpcEvent::Activate,
                ) {
                    break;
                }
            }
            (_, Request::Open { path }) => {
                let _ = conn.respond(&Response::Opened);
                if let Some(handle) = bridge.cloned_app_handle() {
                    handle.update_if(move |state, tx| {
                        let target_key = state.focused_or_main_window_key();
                        crate::workbench_host::open_recent_path(state, &target_key, &path, tx);
                        state.focus_or_show_window(&target_key, tx);
                        true
                    });
                } else if !notify_ipc_event(
                    &bridge.tx,
                    &bridge.waker,
                    &bridge.has_queued,
                    IpcEvent::OpenPath(path),
                ) {
                    break;
                }
            }
            (ClientKind::Desktop, Request::Command { .. }) => {
                let _ = conn.respond(&Response::error(
                    "invalid_request",
                    "desktop connection only accepts activate/open requests",
                ));
            }
            (
                ClientKind::Cli,
                Request::Command {
                    workspace,
                    command,
                    args,
                    client,
                    mode,
                },
            ) => {
                let is_quit = matches!(command.as_str(), "ui_quit" | "shutdown" | "stop");
                let response = bridge.dispatch_command(
                    workspace.or_else(|| handshake_ws.clone()),
                    command,
                    args,
                    client,
                    mode,
                );
                if conn.respond(&response).is_err() || is_quit {
                    break;
                }
            }
        }
    }
}

// ── batch.rs ─────────────────────────────────────────────────────────────────
// Frame-coalesced IPC command batching for desktop live control-plane writes (#599 L1).
//
// Concurrent mutating IPC commands arriving from up to 32 peer threads enqueue
// into one shared FIFO queue; a single scheduled `AppHandle::update_if` drains
// the entire burst in order, applies `tx.instant()` once, and dispatches every
// caller's individual `Response` with one Rune frame commit instead of N.

pub(crate) struct PendingMutatingCmd {
    pub workspace: Option<PathBuf>,
    pub command: String,
    pub args: serde_json::Value,
    pub client: Option<String>,
    pub mode: Option<String>,
    pub reply_tx: SyncSender<Response>,
}

/// Shared coalescing queue attached to [`DesktopRpcBridge`].
#[derive(Clone, Default)]
pub(crate) struct CoalescedIpcQueue {
    queue: Arc<Mutex<VecDeque<PendingMutatingCmd>>>,
    scheduled: Arc<AtomicBool>,
}

impl CoalescedIpcQueue {
    /// Enqueues `cmd` without scheduling an `AppHandle` callback (used by unit tests
    /// that drive `drain_on_ui_thread` directly on a headless `Runtime`).
    #[cfg(test)]
    pub(crate) fn enqueue_for_test(&self, cmd: PendingMutatingCmd) {
        if let Ok(mut guard) = self.queue.lock() {
            guard.push_back(cmd);
        }
    }

    /// Enqueues `cmd` and schedules ONE `AppHandle::update_if` drain if none is
    /// already pending so concurrent peer commands coalesce into a single UI frame.
    fn enqueue_and_schedule(
        &self,
        handle: &rune::AppHandle<crate::state::WorkbenchState>,
        cmd: PendingMutatingCmd,
    ) {
        if let Ok(mut guard) = self.queue.lock() {
            guard.push_back(cmd);
        }
        if !self.scheduled.swap(true, Ordering::AcqRel) {
            let batcher = self.clone();
            handle.update_if(move |state, tx| batcher.drain_on_ui_thread(state, tx));
        }
    }

    pub(crate) fn drain_on_ui_thread(
        &self,
        state: &mut crate::state::WorkbenchState,
        tx: &mut rune::Tx,
    ) -> bool {
        let mut any_mutated = false;
        let mut processed_any = false;
        loop {
            let batch: Vec<PendingMutatingCmd> = {
                let Ok(mut guard) = self.queue.lock() else {
                    self.scheduled.store(false, Ordering::Release);
                    break;
                };
                if guard.is_empty() {
                    self.scheduled.store(false, Ordering::Release);
                    break;
                }
                guard.drain(..).collect()
            };
            if batch.is_empty() {
                continue;
            }
            processed_any = true;
            let target_key = state.focused_or_main_window_key();
            for item in batch {
                let (result, ui_mutated) = crate::workbench_host::handle_cli_command_tracked(
                    state,
                    &target_key,
                    item.workspace.as_deref(),
                    &item.command,
                    item.args,
                    item.client.as_deref(),
                    item.mode.as_deref(),
                    tx,
                );
                any_mutated |= ui_mutated;
                let response = match result {
                    Ok(data) => Response::CommandResult { data },
                    Err((code, message)) => Response::error(code, message),
                };
                let _ = item.reply_tx.send(response);
            }
        }
        if processed_any {
            #[cfg(test)]
            crate::perf_monitor::whitebox::inc_ipc_coalesced_batch();
        }
        if any_mutated {
            tx.instant();
            #[cfg(test)]
            crate::perf_monitor::whitebox::inc_ipc_frame_commit();
        }
        any_mutated
    }
}

// ── rpc_bridge.rs ─────────────────────────────────────────────────────────────────
// RPC bridge translating local IPC requests into zero-redraw read-only
// `AppHandle::update_if` probes or coalesced mutating commands.

#[derive(Clone)]
struct DesktopRpcBridge {
    tx: Sender<IpcEvent>,
    waker: Arc<Mutex<Option<rune::Waker>>>,
    has_queued: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    app_handle: Arc<Mutex<Option<rune::AppHandle<crate::state::WorkbenchState>>>>,
    coalesced: CoalescedIpcQueue,
}

impl DesktopRpcBridge {
    fn cloned_app_handle(&self) -> Option<rune::AppHandle<crate::state::WorkbenchState>> {
        self.app_handle.lock().ok().and_then(|slot| slot.clone())
    }

    fn dispatch_command(
        &self,
        workspace: Option<PathBuf>,
        command: String,
        args: serde_json::Value,
        client: Option<String>,
        mode: Option<String>,
    ) -> Response {
        if let Some(handle) = self.cloned_app_handle() {
            if crate::workbench_host::is_zero_redraw_probe_command(&command) {
                let (reply_tx, reply_rx) = mpsc::sync_channel::<Response>(1);
                handle.update_if(move |state, _tx| {
                    let target_key = state.focused_or_main_window_key();
                    let result = crate::workbench_host::handle_zero_redraw_probe(
                        state,
                        &target_key,
                        workspace.as_deref(),
                        &command,
                        &args,
                    );
                    let response = match result {
                        Ok(data) => Response::CommandResult { data },
                        Err((code, message)) => Response::error(code, message),
                    };
                    let _ = reply_tx.send(response);
                    // Read-only probe: strictly zero view rebuilds and zero extra draws.
                    false
                });
                return recv_with_shutdown(&reply_rx, &self.shutdown, Duration::from_secs(180))
                    .unwrap_or_else(|| {
                        Response::error(
                            "timeout",
                            "desktop UI timed out processing control-plane request",
                        )
                    });
            }

            if crate::workbench_host::is_off_thread_read_command(&command) {
                return self.dispatch_off_thread_read(&handle, workspace, command, args, mode);
            }

            let (reply_tx, reply_rx) = mpsc::sync_channel::<Response>(1);
            self.coalesced.enqueue_and_schedule(
                &handle,
                PendingMutatingCmd {
                    workspace,
                    command,
                    args,
                    client,
                    mode,
                    reply_tx,
                },
            );
            return recv_with_shutdown(&reply_rx, &self.shutdown, Duration::from_secs(180))
                .unwrap_or_else(|| {
                    Response::error(
                        "timeout",
                        "desktop UI timed out processing control-plane request",
                    )
                });
        }

        self.dispatch_via_poll_channel(
            workspace,
            command,
            args,
            client,
            mode,
            Duration::from_secs(180),
        )
    }

    /// Executes a read-only semantic command by capturing an `O(1)` CoW snapshot
    /// on the Rune UI thread (`return false`, zero redraws) and running all disk
    /// I/O, CST traversal, diagnostics, and JSON serialization here on the IPC
    /// peer worker thread (#31, fixes `C-9`).
    fn dispatch_off_thread_read(
        &self,
        handle: &rune::AppHandle<crate::state::WorkbenchState>,
        workspace: Option<PathBuf>,
        command: String,
        args: serde_json::Value,
        mode: Option<String>,
    ) -> Response {
        use crate::workbench_host::OffThreadReadTask;

        let (cap_tx, cap_rx) = mpsc::sync_channel::<Result<OffThreadReadTask, (String, String)>>(1);
        handle.update_if(move |state, _tx| {
            let target_key = state.focused_or_main_window_key();
            let res = crate::workbench_host::capture_off_thread_read(
                state,
                &target_key,
                workspace.as_deref(),
                &command,
                args,
                mode.as_deref(),
            );
            let _ = cap_tx.send(res);
            // Strictly read-only CoW snapshot capture: zero view rebuilds, zero redraws.
            false
        });
        let captured = match recv_with_shutdown(&cap_rx, &self.shutdown, Duration::from_secs(30)) {
            Some(Ok(task)) => task,
            Some(Err((code, message))) => return Response::error(code, message),
            None => {
                return Response::error(
                    "timeout",
                    "desktop UI timed out capturing read-only workspace snapshot",
                );
            }
        };

        match captured {
            OffThreadReadTask::DocReady {
                command,
                snap,
                ws_snapshot,
                args,
            } => run_off_thread_doc_command(&command, &snap, ws_snapshot.as_ref(), args),
            OffThreadReadTask::DocNeedsLoad {
                command,
                staged,
                ws_snapshot,
                args,
            } => {
                let loaded = match staged.load() {
                    Ok(doc) => doc,
                    Err(err) => {
                        let failure = pica_agent::ToolFailure::from(err);
                        return failure_to_response(failure);
                    }
                };
                let (fin_tx, fin_rx) = mpsc::sync_channel::<
                    Result<pica_agent::snapshot_read::DocReadSnapshot, (String, String)>,
                >(1);
                handle.update_if(move |state, _tx| {
                    let res = crate::workbench_host::finish_staged_off_thread_doc(state, loaded);
                    let _ = fin_tx.send(res);
                    false
                });
                let snap =
                    match recv_with_shutdown(&fin_rx, &self.shutdown, Duration::from_secs(30)) {
                        Some(Ok(snap)) => snap,
                        Some(Err((code, message))) => return Response::error(code, message),
                        None => {
                            return Response::error(
                                "timeout",
                                "desktop UI timed out registering staged document",
                            );
                        }
                    };
                run_off_thread_doc_command(&command, &snap, ws_snapshot.as_ref(), args)
            }
            OffThreadReadTask::WorkspaceSearch {
                ws_snapshot,
                root,
                args,
            } => match pica_agent::snapshot_read::exec_workspace_search_structured(
                &ws_snapshot,
                &root,
                args,
            ) {
                Ok(data) => Response::CommandResult { data },
                Err(failure) => failure_to_response(failure),
            },
            OffThreadReadTask::WorkspaceTags {
                ws_snapshot,
                root,
                args,
            } => match pica_agent::snapshot_read::exec_workspace_tags(&ws_snapshot, &root, args) {
                Ok(data) => Response::CommandResult { data },
                Err(failure) => failure_to_response(failure),
            },
            OffThreadReadTask::DocVerify {
                diag_snap,
                ws_snapshot,
                root,
                lint,
                config,
                resolved_targets,
                args,
            } => match pica_agent::snapshot_read::exec_doc_verify(
                &diag_snap,
                &ws_snapshot,
                &root,
                &lint,
                config,
                resolved_targets,
                args,
            ) {
                Ok(data) => Response::CommandResult { data },
                Err(failure) => failure_to_response(failure),
            },
            OffThreadReadTask::WorkspaceDiagnostics {
                diag_snap,
                ws_snapshot,
                args,
            } => {
                let prebuilt =
                    match pica_agent::snapshot_read::scan_workspace_diagnostics_off_thread(
                        &diag_snap,
                        &ws_snapshot,
                        args,
                    ) {
                        Ok(pre) => pre,
                        Err(failure) => return failure_to_response(failure),
                    };
                let (fin_tx, fin_rx) =
                    mpsc::sync_channel::<Result<serde_json::Value, (String, String)>>(1);
                handle.update_if(move |state, _tx| {
                    let res = crate::workbench_host::finalize_off_thread_workspace_diagnostics(
                        state, prebuilt,
                    );
                    let _ = fin_tx.send(res);
                    false
                });
                match recv_with_shutdown(&fin_rx, &self.shutdown, Duration::from_secs(30)) {
                    Some(Ok(data)) => Response::CommandResult { data },
                    Some(Err((code, message))) => Response::error(code, message),
                    None => Response::error(
                        "timeout",
                        "desktop UI timed out finalizing workspace diagnostics",
                    ),
                }
            }
        }
    }

    fn dispatch_via_poll_channel(
        &self,
        workspace: Option<PathBuf>,
        command: String,
        args: serde_json::Value,
        client: Option<String>,
        mode: Option<String>,
        timeout: Duration,
    ) -> Response {
        let (reply_tx, reply_rx) = mpsc::sync_channel::<Response>(1);
        let sent = notify_ipc_event(
            &self.tx,
            &self.waker,
            &self.has_queued,
            IpcEvent::CliCommand {
                workspace,
                command,
                args,
                client,
                mode,
                reply_tx,
            },
        );
        if !sent {
            return Response::error("shutting_down", "desktop host is shutting down");
        }
        recv_with_shutdown(&reply_rx, &self.shutdown, timeout).unwrap_or_else(|| {
            Response::error("timeout", "desktop UI timed out processing IPC request")
        })
    }
}

fn run_off_thread_doc_command(
    command: &str,
    snap: &pica_agent::snapshot_read::DocReadSnapshot,
    ws_snapshot: Option<&pica_workspace::WorkspaceSnapshot>,
    args: serde_json::Value,
) -> Response {
    let outcome = match command {
        "doc_read" => pica_agent::snapshot_read::exec_doc_read(snap, args),
        "doc_outline" => pica_agent::snapshot_read::exec_doc_outline(snap, args),
        "doc_ast" => pica_agent::snapshot_read::exec_doc_ast(snap, args),
        "doc_diagnostics" => pica_agent::snapshot_read::exec_doc_diagnostics(snap, args),
        "doc_backlinks" => match ws_snapshot {
            Some(ws) => pica_agent::snapshot_read::exec_doc_backlinks(snap, ws, args),
            None => Err(pica_agent::ToolFailure::new(
                pica_agent::ErrorCode::Internal,
                "missing workspace snapshot for doc_backlinks",
            )),
        },
        other => Err(pica_agent::ToolFailure::new(
            pica_agent::ErrorCode::InvalidArgument,
            format!("unsupported off-thread doc command: {other}"),
        )),
    };
    match outcome {
        Ok(data) => Response::CommandResult { data },
        Err(failure) => failure_to_response(failure),
    }
}

fn failure_to_response(failure: pica_agent::ToolFailure) -> Response {
    let code = failure.code.as_str().to_owned();
    if failure.code == pica_agent::ErrorCode::StaleRef {
        Response::error_with_hint(
            code,
            failure.message.clone(),
            failure.to_value().to_string(),
        )
    } else if failure.code == pica_agent::ErrorCode::VerifyFailed {
        Response::error(code, failure.to_value().to_string())
    } else {
        Response::error(code, failure.message)
    }
}

fn recv_with_shutdown<T>(
    rx: &mpsc::Receiver<T>,
    shutdown: &AtomicBool,
    timeout: Duration,
) -> Option<T> {
    let deadline = Instant::now() + timeout;
    loop {
        if shutdown.load(Ordering::Acquire) {
            return None;
        }
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        let slice = (deadline - now).min(Duration::from_millis(25));
        match rx.recv_timeout(slice) {
            Ok(val) => return Some(val),
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return None,
        }
    }
}
