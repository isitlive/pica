//! End-to-end CLI regression tests for Issue #506 Part 2:
//! - Debug / automated Profile Safety Guard blocks CLI commands targeting default user
//!   config/data directories without overrides (`PICA_CONFIG_DIR`/`PICA_DATA_DIR`) or
//!   explicit opt-in (`PICA_ALLOW_USER_DATA=1`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::process::Command;

#[test]
fn cli_profile_guard_blocks_default_user_config_in_debug_and_allows_isolated_or_opt_in() {
    let pica_bin = env!("CARGO_BIN_EXE_pica");
    let fake_home = tempfile::tempdir().unwrap();

    // 1. `pica style get` and `pica plugins list` targeting default user config dir fail cleanly.
    for argv in [&["style", "get"][..], &["plugins", "list"][..]] {
        let out = Command::new(pica_bin)
            .args(argv)
            .env("HOME", fake_home.path())
            .env("XDG_CONFIG_HOME", fake_home.path().join(".config"))
            .env("XDG_DATA_HOME", fake_home.path().join(".local/share"))
            .env_remove("PICA_DATA_DIR")
            .env_remove("PICA_CONFIG_DIR")
            .env_remove("PICA_ALLOW_USER_DATA")
            .output()
            .expect("spawn pica");
        assert!(
            !out.status.success(),
            "expected profile guard refusal for {argv:?}"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains("PICA_DATA_DIR"), "{stderr}");
        assert!(stderr.contains("PICA_CONFIG_DIR"), "{stderr}");
        assert!(stderr.contains("PICA_ALLOW_USER_DATA=1"), "{stderr}");
    }

    // 2. Setting PICA_CONFIG_DIR allows `pica style get --json`.
    let iso_cfg = tempfile::tempdir().unwrap();
    let ok_iso = Command::new(pica_bin)
        .args(["style", "--json", "get"])
        .env("HOME", fake_home.path())
        .env("PICA_CONFIG_DIR", iso_cfg.path())
        .env_remove("PICA_DATA_DIR")
        .env_remove("PICA_ALLOW_USER_DATA")
        .output()
        .expect("spawn isolated pica");
    assert!(
        ok_iso.status.success(),
        "isolated PICA_CONFIG_DIR should pass: stderr={}",
        String::from_utf8_lossy(&ok_iso.stderr)
    );

    // 3. Explicit PICA_ALLOW_USER_DATA=1 allows access cleanly.
    let ok_optin = Command::new(pica_bin)
        .args(["style", "--json", "get"])
        .env("HOME", fake_home.path())
        .env("XDG_CONFIG_HOME", fake_home.path().join(".config"))
        .env_remove("PICA_DATA_DIR")
        .env_remove("PICA_CONFIG_DIR")
        .env("PICA_ALLOW_USER_DATA", "1")
        .output()
        .expect("spawn opt-in pica");
    assert!(
        ok_optin.status.success(),
        "PICA_ALLOW_USER_DATA=1 should pass: stderr={}",
        String::from_utf8_lossy(&ok_optin.stderr)
    );
}
