//! End-to-end real-input regression tests for the unified floating-card
//! workbench redesign (#706):
//! - Floating Tab List popover with zero layout shift
//! - Unified floating cards (Files / Document / Inspector) with aligned 38pt headers
//!   and Focus Mode symmetric 8pt "paper on a desk" gutters
//! - Local History: no Split mode, fixed dark-mode Callout colors, multi-leaf
//!   Callout + embedded table rendering, and explicit Hold-Original button
//! - Settings → About Runtime Error Log card (only Warning/Error, copy/remove/clear)
//!   and `ui_status` JSON diagnostics payload
//! - Quick Note Activity Bar entry + one-click `← 返回 <workspace>` round trip
//! - Centered Empty Stage + stale recent-note auto-refresh & click self-healing

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use pica_workbench::RuntimeErrorSeverity;

use crate::local_history::HistoryReason;
use crate::state::MAIN_WINDOW_KEY;
use crate::status_chrome::TOP_CENTER_TOAST_KEY;
use crate::test_support::{FRAME_DT, TestWorkbench, has_live_key};
use crate::theme::{CalloutFamily, WorkbenchTheme};

const FOCUS_PAPER_GUTTER: f32 = 8.0;

#[test]
fn floating_tab_list_popover_has_zero_layout_shift_and_switches_or_closes_tabs() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_files(&[
            ("a.md", "# Alpha\n\nBody A.\n"),
            ("b.md", "# Beta\n\nBody B.\n"),
            ("c.md", "# Gamma\n\nBody C.\n"),
        ])
        .open_markdown("a.md")
        .open_markdown("b.md")
        .open_markdown("c.md")
        .boot_strict((1280.0, 820.0), false);
    rt.open_navigation();
    rt.settle();

    assert!(rt.has_key("tab-overflow-btn"));
    assert!(!rt.has_key("tab-overflow-menu"));

    let stage_before = rt.element_rect("document-stage-card");
    let nav_before = rt.element_rect("navigation-column-card");

    // Open the floating Tab List popover via real click.
    rt.click_settle("tab-overflow-btn");
    assert!(rt.has_key("tab-overflow-menu"));
    assert!(rt.has_key("tab-overflow-item-0"));
    assert!(rt.has_key("tab-overflow-item-1"));
    assert!(rt.has_key("tab-overflow-item-2"));

    // Zero layout push: both center document card and left navigation card stay stationary.
    let stage_after = rt.element_rect("document-stage-card");
    let nav_after = rt.element_rect("navigation-column-card");
    for i in 0..4 {
        assert!(
            (stage_after[i] - stage_before[i]).abs() < 0.01,
            "document-stage-card rect[{i}] shifted from {} to {}",
            stage_before[i],
            stage_after[i]
        );
        assert!(
            (nav_after[i] - nav_before[i]).abs() < 0.01,
            "navigation-column-card rect[{i}] shifted from {} to {}",
            nav_before[i],
            nav_after[i]
        );
    }

    // Clicking tab 0 activates a.md and dismisses the popover.
    rt.click_settle("tab-overflow-item-0");
    assert!(!rt.has_key("tab-overflow-menu"));
    assert_eq!(rt.active_text(), "# Alpha\n\nBody A.\n");

    // Re-open popover and click "Close others" -> only active tab remains.
    rt.click_settle("tab-overflow-btn");
    assert!(rt.has_key("tab-deck-close-others"));
    rt.click_settle("tab-deck-close-others");
    assert!(!rt.has_key("tab-overflow-menu"));
    let tab_count = rt
        .main_win()
        .sub
        .dock
        .active()
        .map(|p| p.tab_count())
        .unwrap_or(0);
    assert_eq!(tab_count, 1);
}

#[test]
fn unified_floating_cards_align_headers_and_focus_mode_keeps_symmetric_gutters() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("doc.md", "# Title\n\n## Section 1\n\nHello world.\n")
        .open_markdown("doc.md")
        .boot_strict((1360.0, 840.0), false);
    rt.open_navigation();
    if !rt.main_win().outline_inspector_open {
        rt.click_settle(crate::window::INSPECTOR_TOGGLE_KEY);
    }
    rt.settle();

    // Activity Bar is streamlined to 4 top items and has no Command Palette button.
    assert!(rt.has_key("activity-files"));
    assert!(rt.has_key("activity-search"));
    assert!(rt.has_key("activity-quick-note"));
    assert!(rt.has_key("activity-focus"));
    assert!(!rt.has_key("activity-commands"));

    // Right inspector has only Outline | Bookmarks (no Comments tab).
    assert!(rt.has_key("desk-outline"));
    assert!(rt.has_key("inspector-tab-bookmarks"));
    assert!(!rt.has_key("inspector-tab-comments"));

    // Left Files card, center Document card, and right Inspector card share one
    // horizontal 38pt top header baseline.
    let files_hdr = rt.element_rect("files-toolbar");
    let doc_hdr = rt.element_rect("document-location-bar");
    let insp_hdr = rt.element_rect("inspector-tab-bar");
    assert!(
        (files_hdr[1] - doc_hdr[1]).abs() <= 1.0 && (insp_hdr[1] - doc_hdr[1]).abs() <= 1.0,
        "header top Y mismatch: files={files_hdr:?}, doc={doc_hdr:?}, inspector={insp_hdr:?}"
    );
    assert!(
        (files_hdr[3] - 38.0).abs() <= 0.5
            && (doc_hdr[3] - 38.0).abs() <= 0.5
            && (insp_hdr[3] - 38.0).abs() <= 0.5,
        "header height mismatch: files={}, doc={}, inspector={}",
        files_hdr[3],
        doc_hdr[3],
        insp_hdr[3]
    );

    // Focus Mode ("paper on a desk"): hides chrome and keeps uniform 8pt gutters.
    rt.click_settle("activity-focus");
    assert!(!rt.has_key("navigation-column-card"));
    assert!(!rt.has_key("inspector-tab-bar"));
    assert!(!rt.has_key(crate::status_chrome::STATUS_BAR_KEY));
    let focus_card = rt.element_rect("document-stage-card");
    let right_gutter = 1360.0 - (focus_card[0] + focus_card[2]);
    let bottom_gutter = 840.0 - (focus_card[1] + focus_card[3]);
    assert!(
        (focus_card[0] - FOCUS_PAPER_GUTTER).abs() <= 1.0,
        "left focus gutter should be {FOCUS_PAPER_GUTTER}pt, got {}",
        focus_card[0]
    );
    assert!(
        (right_gutter - FOCUS_PAPER_GUTTER).abs() <= 1.0,
        "right focus gutter should be {FOCUS_PAPER_GUTTER}pt, got {right_gutter}"
    );
    assert!(
        (bottom_gutter - FOCUS_PAPER_GUTTER).abs() <= 1.0,
        "bottom focus gutter should be {FOCUS_PAPER_GUTTER}pt, got {bottom_gutter}"
    );
}

#[test]
fn local_history_fixes_dark_callout_colors_embedded_table_and_hold_original_button() {
    // 1. Dark-mode callout color unpacking: bg_fill must stay darker than accent ink.
    let dark = WorkbenchTheme::new(true);
    for family in [
        CalloutFamily::Neutral,
        CalloutFamily::Info,
        CalloutFamily::Success,
        CalloutFamily::Warning,
        CalloutFamily::Danger,
    ] {
        let (accent, bg) = dark.callout_colors(family);
        let paper = dark.paper;
        let eff_r = bg.r * bg.a + paper.r * (1.0 - bg.a);
        let eff_g = bg.g * bg.a + paper.g * (1.0 - bg.a);
        let eff_b = bg.b * bg.a + paper.b * (1.0 - bg.a);
        let accent_luma = 0.2126 * accent.r + 0.7152 * accent.g + 0.0722 * accent.b;
        let bg_luma = 0.2126 * eff_r + 0.7152 * eff_g + 0.0722 * eff_b;
        assert!(
            bg_luma < accent_luma,
            "dark callout {family:?} blended bg ({bg_luma}) must be darker than accent ({accent_luma})"
        );
    }

    // 2. Live Local History revision view with multi-leaf Callout + embedded Markdown table.
    let v1 = "# Design\n\n> [!TIP]\n> Old guidance line.\n>\n> | Col A | Col B |\n> | --- | --- |\n> | old1 | old2 |\n\nTail paragraph.\n";
    let v2 = "# Design\n\n> [!TIP]\n> Updated guidance line.\n>\n> | Col A | Col B |\n> | --- | --- |\n> | new1 | old2 |\n\nTail paragraph.\n";

    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("design.md", v2)
        .open_markdown("design.md")
        .live()
        .auto_save(pica_settings::AutoSaveMode::Off)
        .boot_strict((1280.0, 840.0), true);

    let snap_id = rt
        .main_win_mut()
        .sub
        .local_history
        .record("design.md", v1, HistoryReason::Saved)
        .expect("baseline snapshot");
    rt.click_settle("history-open-btn");
    rt.click_settle(&format!("history-snap-{snap_id}"));
    assert!(rt.settle_until(5000, 2, |r| has_live_key(r, "history-review-dock")));

    // Only Snapshot | Revision | Current modes exist; Split is completely gone.
    assert!(rt.has_key("history-mode-snapshot"));
    assert!(rt.has_key("history-mode-inline"));
    assert!(rt.has_key("history-mode-current"));
    assert!(!rt.has_key("history-mode-split"));

    // Embedded Markdown table inside the Callout renders as a table grid, NOT raw pipe syntax.
    let all_texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(
        !all_texts.iter().any(|t| t.contains("| --- | --- |")),
        "raw table delimiter leaked into Local History callout view: {all_texts:?}"
    );
    assert!(all_texts.iter().any(|t| t.contains("Col A")));

    // Explicit Hold-Original button exists and activates while pressed.
    assert!(rt.has_key("history-hold-original"));
    rt.pointer_press_hold_release("history-hold-original", 3, |r| {
        assert_eq!(
            r.main_win().sub.history_ui.detail,
            crate::local_history::Detail::Original
        );
    });
    assert_ne!(
        rt.main_win().sub.history_ui.detail,
        crate::local_history::Detail::Original
    );
}

#[test]
fn settings_about_runtime_errors_card_and_ui_status_report_warnings_and_errors_only() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("note.md", "# Note\n")
        .open_markdown("note.md")
        .boot_strict((1280.0, 840.0), false);

    rt.with_tx(|s, tx| {
        s.toast_info(MAIN_WINDOW_KEY, "harmless info".to_owned(), tx);
        s.toast_success(MAIN_WINDOW_KEY, "harmless success".to_owned(), tx);
        s.toast_warning(MAIN_WINDOW_KEY, "disk warning alpha".to_owned(), tx);
        s.toast_error(MAIN_WINDOW_KEY, "fatal sync error beta".to_owned(), tx);
    });
    rt.settle();

    // Only Warning and Error were recorded into the session ring buffer.
    let snap = rt.state.app.runtime_errors.snapshot();
    assert_eq!(snap.len(), 2);
    assert_eq!(snap[0].severity, RuntimeErrorSeverity::Error);
    assert!(snap[0].message.contains("fatal sync error beta"));
    assert_eq!(snap[1].severity, RuntimeErrorSeverity::Warning);
    assert!(snap[1].message.contains("disk warning alpha"));

    // Agent control plane (`ui_status` JSON) exposes structured `runtime_errors`.
    let status = crate::workbench_host::read_only_status_snapshot(&rt.state, MAIN_WINDOW_KEY);
    assert_eq!(status["runtime_errors"]["count"], 2);
    assert_eq!(
        status["runtime_errors"]["entries"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Open Settings -> About and verify Runtime Error Log card actions.
    rt.click_settle("activity-settings");
    rt.click_settle("settings-nav-about");
    assert!(rt.has_key("settings-runtime-errors-list"));
    assert!(rt.has_key("settings-runtime-errors-copy-all"));
    assert!(rt.has_key("settings-runtime-errors-clear"));

    let first_id = snap[0].id;
    rt.click_settle(&format!("settings-runtime-error-remove-{first_id}"));
    assert_eq!(rt.state.app.runtime_errors.len(), 1);

    rt.click_settle("settings-runtime-errors-clear");
    assert!(rt.state.app.runtime_errors.is_empty());
    assert!(rt.has_key("settings-runtime-errors-empty"));
}

#[test]
fn quick_note_activity_entry_and_return_to_workspace_round_trip() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("hello.md", "# Hello Workspace\n")
        .open_markdown("hello.md")
        .boot_strict((1280.0, 840.0), false);
    rt.settle();

    let orig_root = rt.root();
    assert!(!rt.main_win().sub.session_mode.is_quick_note());

    // Enter Quick Note via the Activity Bar icon.
    rt.click_settle("activity-quick-note");
    assert!(rt.main_win().sub.session_mode.is_quick_note());
    assert_eq!(
        rt.state.previous_workspace.as_deref(),
        Some(orig_root.as_path())
    );
    assert!(rt.has_key("inbox-navigation-card"));
    assert!(rt.has_key("quick-note-return-workspace"));

    // Click one-click `← 返回 <workspace>` button -> returns directly to original workspace.
    rt.click_settle("quick-note-return-workspace");
    assert!(!rt.main_win().sub.session_mode.is_quick_note());
    assert_eq!(rt.root(), orig_root);
    assert!(rt.has_key("activity-quick-note"));
}

#[test]
fn empty_stage_centers_content_and_self_heals_stale_recent_note_on_click() {
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_files(&[("keep.md", "# Keep\n"), ("gone.md", "# Gone Soon\n")])
        .open_markdown("keep.md")
        .boot_strict((1280.0, 840.0), false);
    rt.settle();

    // Close the only open tab to enter the workspace Empty Stage.
    let active_slot = rt.main_win().sub.dock.active_pane;
    let tab_id = rt
        .main_win()
        .sub
        .dock
        .active()
        .and_then(|p| p.active_tab())
        .cloned()
        .expect("active tab");
    rt.with_tx(|s, _tx| {
        crate::workbench_host::close_pane_tab(s, MAIN_WINDOW_KEY, active_slot, &tab_id);
    });
    assert!(rt.settle_until(3000, 10, |r| {
        has_live_key(r, "empty-stage-new-note") && has_live_key(r, "empty-stage-recent-0")
    }));

    // Content card is horizontally centered inside document-stage-card.
    let stage = rt.element_rect("document-stage-card");
    let recent_list = rt.element_rect("empty-stage-recent-list");
    let stage_cx = stage[0] + stage[2] * 0.5;
    let list_cx = recent_list[0] + recent_list[2] * 0.5;
    assert!(
        (stage_cx - list_cx).abs() <= 6.0,
        "empty stage should be centered: stage_cx={stage_cx}, list_cx={list_cx}"
    );

    // Externally delete the first recent file on disk before the user clicks it.
    let target_rel = rt.main_win().sub.empty_stage_recent_notes[0]
        .rel_path
        .clone();
    std::fs::remove_file(rt.root().join(&target_rel)).unwrap();

    // Click the stale item -> Warning Toast appears, runtime_errors records it,
    // and the stale item is immediately removed from the list.
    rt.click_frame("empty-stage-recent-0");
    rt.frame(2.0 * FRAME_DT);
    assert!(rt.has_key(TOP_CENTER_TOAST_KEY));
    assert!(
        !rt.main_win()
            .sub
            .empty_stage_recent_notes
            .iter()
            .any(|n| n.rel_path == target_rel),
        "stale recent note {target_rel:?} should be removed immediately on failed click"
    );
    assert!(!rt.state.app.runtime_errors.is_empty());
}
