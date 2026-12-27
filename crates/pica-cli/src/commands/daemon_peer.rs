//! Daemon socket acceptor loop and bounded per-peer command handler threads.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use pica_ipc::{ClientKind, HostRequest, Request, Response, SingleInstance};

use crate::error::CliError;

const MAX_CONCURRENT_PEERS: usize = 64;

struct PeerGuard(Arc<AtomicUsize>);

impl Drop for PeerGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) fn spawn_daemon_acceptor(
    listener: SingleInstance,
    tx_accept: mpsc::Sender<HostRequest>,
    shutdown_bg: Arc<AtomicBool>,
) -> Result<thread::JoinHandle<()>, CliError> {
    let active_peers = Arc::new(AtomicUsize::new(0));
    thread::Builder::new()
        .name("pica-daemon-accept".to_owned())
        .spawn(move || {
            while !shutdown_bg.load(Ordering::Acquire) {
                let pending = match listener.accept_blocking() {
                    Ok(pending) => pending,
                    Err(_) => {
                        if shutdown_bg.load(Ordering::Acquire) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(15));
                        continue;
                    }
                };
                if shutdown_bg.load(Ordering::Acquire) {
                    break;
                }
                if active_peers.load(Ordering::Acquire) >= MAX_CONCURRENT_PEERS {
                    drop(pending);
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
                active_peers.fetch_add(1, Ordering::AcqRel);
                let active_peer = Arc::clone(&active_peers);
                let tx_peer = tx_accept.clone();
                let shutdown_peer = Arc::clone(&shutdown_bg);
                let spawned = thread::Builder::new()
                    .name("pica-daemon-peer".to_owned())
                    .spawn(move || {
                        let _guard = PeerGuard(active_peer);
                        handle_daemon_peer(pending, &tx_peer, &shutdown_peer);
                    });
                if spawned.is_err() {
                    active_peers.fetch_sub(1, Ordering::AcqRel);
                }
            }
            drop(listener);
        })
        .map_err(|err| CliError::io("spawning daemon acceptor thread", err))
}

fn handle_daemon_peer(
    pending: pica_ipc::PendingConnection,
    tx: &mpsc::Sender<HostRequest>,
    shutdown: &Arc<AtomicBool>,
) {
    let Ok(mut conn) = pending.handshake() else {
        return;
    };
    let kind = conn.kind();
    let handshake_ws = conn.workspace().map(Path::to_path_buf);

    while !shutdown.load(Ordering::Acquire) {
        let Ok(Some(req)) = conn.receive() else {
            break;
        };
        match (kind, req) {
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
                let is_stop = matches!(command.as_str(), "daemon_stop" | "shutdown" | "stop");
                let (reply_tx, reply_rx) = mpsc::sync_channel::<Response>(1);
                if tx
                    .send(HostRequest {
                        workspace: workspace.or_else(|| handshake_ws.clone()),
                        command,
                        args,
                        client: client.unwrap_or_else(|| "pica-cli".to_owned()),
                        mode,
                        scope: None,
                        reply_tx,
                    })
                    .is_err()
                {
                    break;
                }
                match reply_rx.recv_timeout(Duration::from_secs(180)) {
                    Ok(response) => {
                        if conn.respond(&response).is_err() || is_stop {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = conn.respond(&Response::error(
                            "timeout",
                            "daemon timed out processing request",
                        ));
                        break;
                    }
                }
            }
            _ => {
                let _ = conn.respond(&Response::error(
                    "invalid_request",
                    "daemon only accepts CLI control-plane commands",
                ));
            }
        }
    }
}
