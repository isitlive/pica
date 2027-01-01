//! Unit & real-input UI integration tests for OS / macOS TCC system permissions,
//! build-signature update detection, standalone Startup Permissions Page, and
//! `Settings -> Permissions`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pica_settings::{AgentWriteMode, AppState};

use super::{OnboardingReason, PermissionStatus, SystemSettingsPane, evaluate_startup_onboarding};
use crate::settings_sections::SettingsSection;
use crate::state::MAIN_WINDOW_KEY;
use crate::test_support::TestWorkbench;

#[test]
fn startup_onboarding_policy_triggers_on_macos_first_launch_update_or_lost_workspace() {
    // Non-macOS, isolated, and headless runs never block startup automatically.
    assert_eq!(
        evaluate_startup_onboarding(false, false, false, None, "v1.6.0:100:500", false),
        None
    );
    assert_eq!(
        evaluate_startup_onboarding(true, true, false, None, "v1.6.0:100:500", false),
        None
    );
    assert_eq!(
        evaluate_startup_onboarding(true, false, true, None, "v1.6.0:100:500", false),
        None
    );

    // macOS first launch -> FirstLaunch.
    assert_eq!(
        evaluate_startup_onboarding(true, false, false, None, "v1.6.0:100:500", false),
        Some(OnboardingReason::FirstLaunch)
    );
    // Same verified signature + accessible workspaces -> silent normal launch.
    assert_eq!(
        evaluate_startup_onboarding(
            true,
            false,
            false,
            Some("v1.6.0:100:500"),
            "v1.6.0:100:500",
            false,
        ),
        None
    );
    // Ad-hoc unsigned update changes mtime/size/version -> AppUpdated!
    assert_eq!(
        evaluate_startup_onboarding(
            true,
            false,
            false,
            Some("v1.6.0:100:500"),
            "v1.6.1:200:512",
            false,
        ),
        Some(OnboardingReason::AppUpdated)
    );
    // Lost workspace folder access takes top priority even with matching signature.
    assert_eq!(
        evaluate_startup_onboarding(
            true,
            false,
            false,
            Some("v1.6.0:100:500"),
            "v1.6.0:100:500",
            true,
        ),
        Some(OnboardingReason::WorkspaceAccessLost)
    );
}

#[test]
fn app_state_persists_permissions_verified_signature_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("state.toml");
    let mut state = AppState::default();
    assert_eq!(state.permissions_verified_signature(), None);

    state.set_permissions_verified_signature(Some("v1.6.0:12345:67890".to_owned()));
    state.save(&path).unwrap();

    let reloaded = AppState::load(&path);
    assert_eq!(
        reloaded.permissions_verified_signature(),
        Some("v1.6.0:12345:67890")
    );
}

#[test]
fn settings_permissions_section_reaches_onboarding_page_and_syncs_agent_lock() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("note.md", "# Note\n")
        .open_markdown("note.md")
        .boot_strict((1280.0, 840.0), false);
    rt.settle();

    // Open Settings -> Permissions via real clicks.
    rt.click_settle("activity-settings");
    assert!(rt.has_key("settings-nav-permissions"));
    rt.click_settle("settings-nav-permissions");

    assert_eq!(
        rt.main_win().settings_panel.effective_section(),
        Some(SettingsSection::Permissions)
    );
    assert!(rt.has_key("settings-card-permissions"));
    assert!(rt.has_key("settings-group-permissions-system"));
    assert!(rt.has_key("settings-group-permissions-app"));
    assert!(rt.has_key("settings-permissions-request-all-folders"));
    assert!(rt.has_key("settings-permissions-open-onboarding"));
    assert!(rt.main_win().sub.permissions.snapshot.probed_once);

    // Settings -> Permissions shows the current Agent write mode summary and links
    // directly to the dedicated Settings -> Agent section (#740).
    rt.with_tx(|_, tx| tx.scroll_into_view("settings-permissions-open-agent"));
    rt.settle();
    assert!(!rt.has_key("settings-permissions-agent-limit"));
    assert!(rt.has_key("settings-permissions-agent-summary"));
    rt.click_settle("settings-permissions-open-agent");
    assert_eq!(
        rt.main_win().settings_panel.effective_section(),
        Some(SettingsSection::Agent)
    );
    assert!(rt.has_key("settings-card-agent"));
    assert!(rt.has_key("settings-group-agent-mode"));
    assert!(rt.has_key("settings-group-agent-connect"));
    assert!(rt.has_key("settings-agent-copy-skill"));
    assert!(rt.has_key("settings-agent-copy-capabilities"));
    assert!(rt.has_key("settings-agent-copy-status"));

    // All three write modes (`ReadOnly`, `Review`, `Auto`) are directly controllable
    // from Settings -> Agent and sync immediately to applied settings.
    for (index, expected) in [
        (0, AgentWriteMode::ReadOnly),
        (2, AgentWriteMode::Auto),
        (1, AgentWriteMode::Review),
    ] {
        rt.click_settle(&format!("settings-agent-write-mode/segment{index}"));
        let policy = &rt.state.applied_settings(MAIN_WINDOW_KEY).agent;
        assert_eq!(policy.write_mode, expected);
    }

    // Clicking a setup command copy button records instant copied feedback.
    rt.click_settle("settings-agent-copy-skill");
    assert!(rt.has_key("settings-agent-copied-skill"));

    // Return to Settings -> Permissions to verify onboarding flow.
    rt.click_settle("settings-nav-permissions");
    assert_eq!(
        rt.main_win().settings_panel.effective_section(),
        Some(SettingsSection::Permissions)
    );

    // Third-party plugin permissions row is removed from Settings -> Permissions.
    assert!(!rt.has_key("settings-permissions-plugins-row"));
    assert!(!rt.has_key("settings-permissions-manage-plugins"));

    // Launch the standalone Startup Permissions Page from Settings -> Permissions.
    rt.with_tx(|_, tx| tx.scroll_into_view("settings-permissions-open-onboarding"));
    rt.settle();
    rt.click_settle("settings-permissions-open-onboarding");
    assert!(rt.main_win().sub.permissions.onboarding_open);
    assert!(rt.has_key("permissions-onboarding-page"));
    assert!(rt.has_key("permissions-onboarding-card"));
    assert!(rt.has_key("permissions-onboarding-continue"));
    assert!(rt.has_key("permissions-onboarding-skip"));

    // Request common folders works smoothly without crashing.
    rt.click_settle("permissions-onboarding-request-all-folders");
    assert!(rt.main_win().sub.permissions.snapshot.probed_once);
    assert!(
        rt.main_win()
            .sub
            .permissions
            .snapshot
            .folders
            .iter()
            .any(|f| f.status == PermissionStatus::Granted)
    );

    // Recording System Settings deep link works safely in headless mode.
    rt.main_win_mut()
        .sub
        .permissions
        .open_system_settings(SystemSettingsPane::FullDiskAccess)
        .unwrap();
    assert_eq!(
        rt.main_win().sub.permissions.last_opened_pane,
        Some(SystemSettingsPane::FullDiskAccess)
    );

    // Clicking "Continue to Pica" closes the standalone page and persists the build signature.
    let expected_sig = rt.main_win().sub.permissions.build_signature.clone();
    rt.click_settle("permissions-onboarding-continue");
    assert!(!rt.main_win().sub.permissions.onboarding_open);
    assert!(!rt.has_key("permissions-onboarding-page"));
    assert_eq!(
        rt.main_win()
            .sub
            .session_persistence
            .app_state
            .permissions_verified_signature(),
        Some(expected_sig.as_str())
    );
}

#[test]
fn startup_permissions_from_launcher_expands_window_and_restores_on_finish() {
    let state = crate::state::WorkbenchState::open_welcome_for_tests().unwrap();
    let mut rt = crate::test_support::TestRuntime::from_state(
        state,
        crate::window::LAUNCHER_WINDOW_SIZE,
        false,
    );
    rt.settle();
    assert_eq!(
        rt.main_win().window_size_profile,
        crate::window::WindowSizeProfile::Launcher
    );

    // Opening the Startup Permissions Page from Launcher expands to the roomy
    // Permissions window size instead of staying trapped in 560x500.
    rt.with_tx(|s, tx| {
        crate::workbench_host::open_permissions_onboarding(
            s,
            MAIN_WINDOW_KEY,
            OnboardingReason::AppUpdated,
            tx,
        );
    });
    rt.settle();
    assert!(rt.main_win().sub.permissions.onboarding_open);
    assert_eq!(
        rt.main_win().window_size_profile,
        crate::window::WindowSizeProfile::Permissions
    );
    let open_tr = rt
        .main_win()
        .last_window_policy_transition
        .expect("opening permissions from launcher must trigger a window-size transition");
    assert_eq!(open_tr.from, crate::window::WindowSizeProfile::Launcher);
    assert_eq!(open_tr.to, crate::window::WindowSizeProfile::Permissions);
    assert_eq!(open_tr.target_size, crate::window::PERMISSIONS_WINDOW_SIZE);

    // Completing onboarding restores the compact Launcher window cleanly.
    rt.click_settle("permissions-onboarding-continue");
    assert!(!rt.main_win().sub.permissions.onboarding_open);
    assert_eq!(
        rt.main_win().window_size_profile,
        crate::window::WindowSizeProfile::Launcher
    );
    let close_tr = rt
        .main_win()
        .last_window_policy_transition
        .expect("closing permissions back to launcher must restore launcher size");
    assert_eq!(close_tr.from, crate::window::WindowSizeProfile::Permissions);
    assert_eq!(close_tr.to, crate::window::WindowSizeProfile::Launcher);
    assert_eq!(close_tr.target_size, crate::window::LAUNCHER_WINDOW_SIZE);
}
