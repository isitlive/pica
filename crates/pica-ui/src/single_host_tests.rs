//! Regression tests for Pica's desktop single-instance host:
//! - CLI argument parsing (`--keep-running`, `--ipc-dir`, `--help`, `--self-test`)
//! - Keep-running-on-close & `on_reopen` lifecycle + macOS Dock icon transitions
//! - Zero-redraw read-only state probes over local IPC via `AppHandle::update_if(|s, _| { ...; false })`
//! - Monotonic credential/secret redaction (`"[redacted]"`) across status responses

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::ffi::OsString;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use pica_ipc::{Endpoint, IpcClient, redact_sensitive_json};
use rune::{Env, Tx};
use serde_json::json;

use crate::ipc_agent_host::SingleInstanceHost;
use crate::state::{MAIN_WINDOW_KEY, WorkbenchRead as _, WorkbenchState};
use crate::test_support::{FRAME_DT, TestWorkbench};
use crate::window::{WORKBENCH_DEFAULT_SIZE, app, primary_window_closed, reopen_request};
use crate::workbench_host::read_only_status_snapshot;

/// Drives a headless Rune `Runtime` in a loop until a background IPC worker
/// finishes and delivers its result, guaranteeing `AppHandle::update_if` runs on
/// the UI thread without deadlocking.
fn drive_until<T: Send + 'static>(
    rt: &mut rune::Runtime<WorkbenchState>,
    rx: &mpsc::Receiver<T>,
    timeout: Duration,
) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(val) = rx.try_recv() {
            return val;
        }
        assert!(
            Instant::now() < deadline,
            "timed out driving headless runtime for IPC response"
        );
        rt.frame(FRAME_DT);
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn parse_args_supports_keep_running_and_ipc_dir() {
    assert!(!crate::should_prewarm_gpu(&[OsString::from("--help")]));
    assert!(!crate::should_prewarm_gpu(&[
        OsString::from("--self-test"),
        OsString::from("/tmp/self-test"),
    ]));
    assert!(!crate::should_prewarm_gpu(&[
        OsString::from("/tmp/notes"),
        OsString::from("--"),
        OsString::from("--tree"),
        OsString::from("/tmp/tree.json"),
    ]));
    assert!(crate::should_prewarm_gpu(&[OsString::from("/tmp/notes")]));

    let keep = crate::parse_args([
        OsString::from("--keep-running"),
        OsString::from("--ipc-dir"),
        OsString::from("/tmp/pica-ipc"),
        OsString::from("/tmp/notes"),
    ])
    .unwrap()
    .unwrap();
    assert!(keep.keep_running);
    assert_eq!(
        keep.ipc_dir.as_deref(),
        Some(std::path::Path::new("/tmp/pica-ipc"))
    );
    assert_eq!(
        keep.path.as_deref(),
        Some(std::path::Path::new("/tmp/notes"))
    );

    let eq_dir = crate::parse_args([OsString::from("--ipc-dir=/tmp/eq-ipc")])
        .unwrap()
        .unwrap();
    assert_eq!(
        eq_dir.ipc_dir.as_deref(),
        Some(std::path::Path::new("/tmp/eq-ipc"))
    );

    // Retired flags (`--serve`, `--background`) and unknown flags before `--` are rejected cleanly.
    assert!(crate::parse_args([OsString::from("--serve")]).is_err());
    assert!(crate::parse_args([OsString::from("--background")]).is_err());
    assert!(crate::parse_args([OsString::from("--unknown-flag")]).is_err());
}

#[test]
fn keep_running_close_and_reopen_preserve_live_host_state() {
    let (_temp, mut state) = TestWorkbench::new()
        .with_file("notes.md", "# Live Keep-Alive 🙂\n\nBody.\n")
        .auto_save(pica_settings::AutoSaveMode::Off)
        .open_markdown("notes.md")
        .into_state();

    state.app.force_keep_running = true;

    let mut rt = app(state).headless_runtime(WORKBENCH_DEFAULT_SIZE, Env::new(true, 1.0));
    rt.frame(0.0);

    assert!(rt.state.app.main_window_visible);
    assert!(rt.state.app.dock_icon_visible);
    assert!(rt.state.should_keep_running_on_close());
    let doc_id = rt.state.active_document().unwrap();
    assert!(rt.state.insert_text("草稿 "));

    // 1. Closing the last window hides Dock icon & keeps the live host & buffers intact.
    rt.update(|state, tx| {
        primary_window_closed(state, tx);
    });
    assert_eq!(
        rt.shell_request, None,
        "keep-alive close must NOT request Shell::Quit"
    );
    assert!(!rt.state.app.main_window_visible);
    assert!(!rt.state.app.dock_icon_visible);
    assert_eq!(
        rt.state.document_text(doc_id).as_deref(),
        Some("草稿 # Live Keep-Alive 🙂\n\nBody.\n"),
        "closing window in keep-alive mode must preserve live DocumentSession"
    );

    // 2. Reopening from Dock / Spotlight / secondary launch restores window & Dock icon.
    let mut reopen_tx = Tx::default();
    assert!(reopen_request(&mut rt.state, false, &mut reopen_tx));
    assert!(rt.state.app.main_window_visible);
    assert!(rt.state.app.dock_icon_visible);
    assert_eq!(rt.state.app.reopen_count, 1);
    assert_eq!(
        rt.state.document_text(doc_id).as_deref(),
        Some("草稿 # Live Keep-Alive 🙂\n\nBody.\n")
    );

    // 3. Disabling keep-alive on close causes primary_window_closed to request Shell::Quit.
    rt.state.app.force_keep_running = false;
    assert!(!rt.state.should_keep_running_on_close());
    rt.update(|state, tx| {
        primary_window_closed(state, tx);
    });
    assert_eq!(
        rt.shell_request,
        Some(rune::Shell::Quit),
        "closing primary window without keep-alive must request Shell::Quit"
    );
}

#[test]
fn read_only_ipc_probes_trigger_zero_extra_redraws_and_redact_secrets() {
    let ipc_dir = tempfile::tempdir().unwrap();
    let host = SingleInstanceHost::acquire_at(ipc_dir.path().to_path_buf())
        .unwrap()
        .expect("acquire test single-instance host");

    let (_temp_ws, mut state) = TestWorkbench::new()
        .with_file("hello.md", "# Hello\n\n## Intro\n\nInitial text 中文🙂.\n")
        .unwatched()
        .open_markdown("hello.md")
        .into_state();
    state.app.single_instance = Some(host);

    let mut rt = app(state).headless_runtime(WORKBENCH_DEFAULT_SIZE, Env::new(true, 1.0));
    // Settle initial startup frames so view() reaches rest.
    for _ in 0..4 {
        rt.frame(FRAME_DT);
    }
    let commits_before_probes = rt.stats.commits;

    let ep = Endpoint::new(ipc_dir.path().to_path_buf());
    let (probe_tx, probe_rx) = mpsc::channel();
    let ep_for_thread = ep.clone();
    let probe_worker = thread::spawn(move || {
        let ipc_status = IpcClient::command(
            &ep_for_thread,
            None,
            "ui_status",
            json!({}),
            Some("probe-test".to_owned()),
            None,
        )
        .expect("IPC ui_status");
        let ipc_audit = IpcClient::command(
            &ep_for_thread,
            None,
            "ui_audit",
            json!({}),
            Some("probe-test".to_owned()),
            None,
        )
        .expect("IPC ui_audit");
        probe_tx.send((ipc_status, ipc_audit)).unwrap();
    });

    let (ipc_status, ipc_audit) = drive_until(&mut rt, &probe_rx, Duration::from_secs(5));
    probe_worker.join().unwrap();

    assert_eq!(ipc_status["live"], true);
    assert_eq!(ipc_status["active_document"], "hello.md");
    assert!(ipc_audit.is_object());

    // Pump one more idle frame and verify ZERO extra UI redraws occurred!
    rt.frame(FRAME_DT);
    assert_eq!(
        rt.stats.commits, commits_before_probes,
        "read-only IPC status probes must cause 0 extra UI redraws"
    );

    // Verify monotonic redaction helper on synthetic sensitive payloads merged with status.
    let mut synthetic = read_only_status_snapshot(&rt.state, MAIN_WINDOW_KEY);
    synthetic["auth_token"] = json!("secret-bearer-token-999");
    synthetic["nested"] = json!({ "apiKey": "sk-secret", "password": "pw", "safe": "ok" });
    let redacted = redact_sensitive_json(&synthetic);
    assert_eq!(redacted["auth_token"], "[redacted]");
    assert_eq!(redacted["nested"]["apiKey"], "[redacted]");
    assert_eq!(redacted["nested"]["password"], "[redacted]");
    assert_eq!(redacted["nested"]["safe"], "ok");
}
