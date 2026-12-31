//! End-to-end binary regression tests for `pica-desktop`:
//! - Debug / automated Profile Safety Guard refuses real user config/data dirs
//!   unless isolated (`PICA_DATA_DIR`/`PICA_CONFIG_DIR`) or opted in (`PICA_ALLOW_USER_DATA=1`).
//! - `--help` always exits 0 without touching profile directories.
//! - `--self-test` executes durable two-phase authoring + reopen verification cleanly.
//! - Unified CLI dispatch (`--cli` and `pica` symlink `argv[0]`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(_prefix: &str) -> Self {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        #[cfg(unix)]
        let base = {
            let short = Path::new("/tmp");
            if short.is_dir() {
                short.to_path_buf()
            } else {
                std::env::temp_dir()
            }
        };
        #[cfg(not(unix))]
        let base = std::env::temp_dir();
        let dir = base.join(format!("pica-t-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn desktop_help_succeeds_without_profile_env_overrides() {
    let out = Command::new(env!("CARGO_BIN_EXE_pica-desktop"))
        .arg("--help")
        .env_remove("PICA_DATA_DIR")
        .env_remove("PICA_CONFIG_DIR")
        .env_remove("PICA_ALLOW_USER_DATA")
        .output()
        .expect("run pica-desktop --help");
    assert!(
        out.status.success(),
        "expected --help exit 0, stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--keep-running"), "{stderr}");
    assert!(stderr.contains("--self-test"), "{stderr}");
    assert!(!stderr.contains("--serve"), "{stderr}");
    assert!(!stderr.contains("--background"), "{stderr}");
}

#[test]
fn debug_desktop_binary_blocks_default_user_dir_without_isolation_or_opt_in() {
    let fake_home = TempDirGuard::new("pica-guard-home");
    let ipc_dir = TempDirGuard::new("pica-guard-ipc");

    // In debug builds (cargo test), running `pica-desktop` without
    // PICA_DATA_DIR / PICA_CONFIG_DIR / PICA_ALLOW_USER_DATA=1 must fail cleanly.
    let out = Command::new(env!("CARGO_BIN_EXE_pica-desktop"))
        .args(["--ipc-dir"])
        .arg(ipc_dir.path())
        .env("HOME", fake_home.path())
        .env("XDG_CONFIG_HOME", fake_home.path().join(".config"))
        .env("XDG_DATA_HOME", fake_home.path().join(".local/share"))
        .env_remove("PICA_DATA_DIR")
        .env_remove("PICA_CONFIG_DIR")
        .env_remove("PICA_ALLOW_USER_DATA")
        .output()
        .expect("run pica-desktop without isolation");
    assert!(
        !out.status.success(),
        "expected profile guard refusal in debug build"
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("PICA_DATA_DIR"), "{stderr}");
    assert!(stderr.contains("PICA_CONFIG_DIR"), "{stderr}");
    assert!(stderr.contains("PICA_ALLOW_USER_DATA=1"), "{stderr}");
}

#[test]
fn desktop_self_test_two_phase_durable_roundtrip_and_non_empty_refusal() {
    let dir = TempDirGuard::new("pica-self-test-bin");
    let out = Command::new(env!("CARGO_BIN_EXE_pica-desktop"))
        .arg("--self-test")
        .arg(dir.path())
        .env_remove("PICA_DATA_DIR")
        .env_remove("PICA_CONFIG_DIR")
        .env_remove("PICA_ALLOW_USER_DATA")
        .output()
        .expect("run pica-desktop --self-test");
    assert!(
        out.status.success(),
        "expected --self-test exit 0, stdout={}, stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"ok\": true"), "unexpected JSON: {stdout}");
    assert!(
        stdout.contains("author_and_persist") && stdout.contains("reopen_and_verify"),
        "expected both phases in report: {stdout}"
    );
    assert!(
        dir.path().join("文档库 Library").join("note.md").is_file(),
        "expected persisted CJK+space workspace note"
    );

    // Re-running on the same now-non-empty directory must refuse cleanly.
    let second = Command::new(env!("CARGO_BIN_EXE_pica-desktop"))
        .arg("--self-test")
        .arg(dir.path())
        .output()
        .expect("run pica-desktop --self-test on non-empty dir");
    assert!(
        !second.status.success(),
        "expected --self-test to refuse non-empty dir"
    );
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(stderr.contains("non-empty"), "{stderr}");
}

#[test]
fn desktop_unified_cli_dispatch_via_flag_and_argv0_symlink() {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_pica-desktop"));
    let version = env!("CARGO_PKG_VERSION");

    // 1. `--cli --version` dispatches straight into embedded `pica` CLI.
    let out = Command::new(&exe)
        .args(["--cli", "--version"])
        .output()
        .expect("run pica-desktop --cli --version");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("pica {version}")
    );

    // 2. `--cli op test --json` runs the built-in CLI mock suite cleanly.
    let op = Command::new(&exe)
        .args(["--cli", "op", "test", "--json"])
        .output()
        .expect("run pica-desktop --cli op test --json");
    assert!(
        op.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&op.stderr)
    );
    assert!(
        String::from_utf8_lossy(&op.stdout).contains("\"ok\": true"),
        "stdout={}",
        String::from_utf8_lossy(&op.stdout)
    );

    // 3. Unix `pica -> pica-desktop` symlink dispatches via `argv[0]`.
    #[cfg(unix)]
    {
        let dir = TempDirGuard::new("pica-argv0-link");
        let link = dir.path().join("pica");
        std::os::unix::fs::symlink(&exe, &link).expect("create symlink");
        let linked_out = Command::new(&link)
            .arg("--version")
            .output()
            .expect("run symlinked pica --version");
        assert!(
            linked_out.status.success(),
            "stderr={}",
            String::from_utf8_lossy(&linked_out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&linked_out.stdout).trim(),
            format!("pica {version}")
        );
    }
}
