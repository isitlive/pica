//! End-to-end UI tests for Agent Review & Artifact History (#730 / #505 / #425):
//! - Named Agent attribution (`Claude Code`, `Codex`) without collision banner noise
//! - Active-document scoped review decisions & handwritten draft preservation
//! - `#425` Artifact desktop history, virtualized diff, monotonic restore
//! - Desktop-authoritative 3-tier Agent mode (`Read-only | Review | Auto`)
//! - Bilingual EN/ZH + Light/Dark + Narrow `layout_audit` (0 violations).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use pica_settings::{Language, McpWriteMode};
use pica_workspace::{ArtifactRecordInput, ArtifactStore, WorkspaceConfig, WorkspaceSession};
use serde_json::json;

use crate::commands::CommandEffect;
use crate::i18n::{ENGLISH, SIMPLIFIED_CHINESE, ScopedTestLocale, with_test_locale};
use crate::layout_audit::{audit_runtime, settle_math_and_layout};
use crate::local_history::artifacts::{
    ARTIFACT_DIFF_KEY, ARTIFACT_PAGE_KEY, ArtifactCommand, ArtifactDiffCompareTarget,
};
use crate::state::MAIN_WINDOW_KEY;
use crate::status_chrome::STATUS_BOTTOM_DOCK_KEY;
use crate::test_support::{TestRuntime, TestWorkbench};
use crate::workbench_host::{
    ActiveSurface, dispatch_artifact_command, dispatch_command_effect, handle_cli_command,
    open_workspace_path,
};

fn all_texts(rt: &TestRuntime) -> Vec<String> {
    rt.elements().into_iter().filter_map(|e| e.text).collect()
}

fn has_text(rt: &TestRuntime, needle: &str) -> bool {
    all_texts(rt).iter().any(|t| t.contains(needle))
}

fn cli_cmd(
    rt: &mut TestRuntime,
    cmd: &str,
    args: serde_json::Value,
    client: Option<&str>,
    mode: Option<&str>,
) -> Result<serde_json::Value, (String, String)> {
    let ws = rt.state.workspace.root().to_path_buf();
    let mut res = Err(("unrun".to_owned(), "not executed".to_owned()));
    rt.update(|state, tx| {
        res = handle_cli_command(
            state,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            cmd,
            args,
            client,
            mode,
            tx,
        );
    });
    rt.settle_all();
    res
}

fn doc_rev(rt: &mut TestRuntime, path: &str, client: &str) -> u64 {
    cli_cmd(rt, "doc_read", json!({ "path": path }), Some(client), None).unwrap()["revision"]
        .as_u64()
        .unwrap()
}

fn edit_doc(
    rt: &mut TestRuntime,
    path: &str,
    client: &str,
    mode: Option<&str>,
    span: (usize, usize),
    replacement: &str,
) -> Result<serde_json::Value, (String, String)> {
    let rev = doc_rev(rt, path, client);
    let args = json!({
        "path": path,
        "expected_revision": rev,
        "edits": [{"range": {"start": span.0, "end": span.1}, "replacement": replacement}]
    });
    cli_cmd(rt, "doc_apply_edits", args, Some(client), mode)
}

fn enter_locale(rt: &mut TestRuntime, lang: Language) -> ScopedTestLocale {
    let tag = if lang == Language::SimplifiedChinese {
        SIMPLIFIED_CHINESE
    } else {
        ENGLISH
    };
    let guard = with_test_locale(tag);
    rt.update(|s, _| {
        if let Some(w) = s.windows.get_mut(MAIN_WINDOW_KEY) {
            w.settings_panel.set_language(lang);
            let _ = w.settings_panel.save();
            w.snapshot_cache.borrow_mut().clear();
        }
        s.app.locale.apply(lang);
    });
    settle_math_and_layout(rt);
    guard
}

fn run_effect(rt: &mut TestRuntime, effect: CommandEffect) {
    rt.update(|s, tx| dispatch_command_effect(s, MAIN_WINDOW_KEY, effect, tx));
    settle_math_and_layout(rt);
}

fn run_artifact(rt: &mut TestRuntime, cmd: ArtifactCommand) {
    rt.update(|s, tx| dispatch_artifact_command(s, MAIN_WINDOW_KEY, cmd, tx));
    settle_math_and_layout(rt);
}

fn seed_two_rev_artifact(root: &Path) {
    let docs_dir = root.join("docs");
    fs::create_dir_all(&docs_dir).unwrap();
    let v1 = "# Spec\n\nInitial version line one.\nStable tail.\n";
    let v2 = "# Spec\n\nUpdated version line two.\nAdded section.\nStable tail.\n";
    fs::write(docs_dir.join("spec.md"), v1).unwrap();
    let rel = WorkspaceSession::open(root, WorkspaceConfig::default())
        .unwrap()
        .resolve("docs/spec.md")
        .unwrap();
    let store = ArtifactStore::new(root);
    for text in [v1, v2] {
        fs::write(docs_dir.join("spec.md"), text).unwrap();
        store
            .record_publish(&ArtifactRecordInput {
                id: "spec-doc",
                path: &rel,
                template: "rfc",
                title: "Architecture Spec",
                content: text,
            })
            .unwrap();
    }
}

fn review_key(rt: &mut TestRuntime, key: rune::Key) {
    rt.press(rune::KeyEvent {
        key,
        mods: rune::Mods {
            alt: true,
            ..rune::Mods::default()
        },
    });
    rt.settle();
}

#[test]
fn current_decision_uses_the_active_document_and_leaves_other_files_untouched() {
    let mut rt = TestWorkbench::new()
        .with_file("draft.md", "First")
        .with_file("notes.md", "Other")
        .open_markdown("draft.md")
        .open_markdown("notes.md")
        .live()
        .boot_strict((1000., 720.), true);
    edit_doc(&mut rt, "notes.md", "Agent", None, (0, 5), "Changed").unwrap();
    rt.click_settle("agent-inline-next");
    rt.press_cmd('1');
    rt.settle();
    assert_eq!(rt.active_text(), "First");
    review_key(&mut rt, rune::Key::Backspace);
    assert_eq!(rt.state.app.inline_review.total_count(), 1);
    assert_eq!(rt.active_text(), "First");
    assert!(!rt.has_key("agent-inline-revert-current"));
    assert!(!rt.has_key("agent-inline-keep-all"));

    edit_doc(&mut rt, "draft.md", "Agent", None, (0, 5), "Draft").unwrap();
    rt.focus_editor();
    rt.press_cmd('f');
    rt.settle();
    review_key(&mut rt, rune::Key::Backspace);
    assert_eq!(rt.state.app.inline_review.total_count(), 2);
    rt.press_key(rune::Key::Escape);
    rt.settle();
    review_key(&mut rt, rune::Key::Enter);
    assert_eq!(rt.state.app.inline_review.total_count(), 1);
    assert_eq!(
        fs::read_to_string(rt.root().join("draft.md")).unwrap(),
        "Draft"
    );
    assert_eq!(
        fs::read_to_string(rt.root().join("notes.md")).unwrap(),
        "Other"
    );
    assert_eq!(rt.active_text(), "Changed");
}

#[test]
fn single_change_stays_in_memory_until_accepted_and_auto_mode_saves_without_queue() {
    // 1. In default `review` mode, a single change stays unsaved in memory until accepted,
    //    and offers direct `Discard / Accept` right on the floating pill.
    {
        let mut rt = TestWorkbench::new()
            .with_file("note.md", "one\n\ntwo")
            .open_markdown("note.md")
            .live()
            .boot_strict((1120., 720.), false);
        let _en = enter_locale(&mut rt, Language::English);
        let path = rt.root().join("note.md");
        let reply = edit_doc(&mut rt, "note.md", "Agent", None, (0, 3), "first").unwrap();
        assert_eq!(reply["saved"], false);
        assert_eq!(reply["inline_review"], true);
        rt.settle();
        assert!(rt.has_key("agent-inline-keep-current"));
        assert!(rt.has_key("agent-inline-revert-current"));
        assert!(!rt.has_key("agent-inline-keep-all"));
        assert!(!rt.has_key_prefix("agent-hunk-keep-"));
        assert!(!rt.has_key("agent-inline-nav-counter"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "one\n\ntwo");

        rt.click_settle("agent-inline-keep-current");
        assert!(!rt.has_key("agent-inline-review-bar"));
        assert_eq!(fs::read_to_string(&path).unwrap(), "first\n\ntwo");
    }

    // 2. In `auto` mode, edits apply and save directly with ZERO review queue.
    {
        let mut rt = TestWorkbench::new()
            .with_settings(|s| s.mcp.write_mode = McpWriteMode::Auto)
            .with_file("note.md", "one\n\ntwo")
            .open_markdown("note.md")
            .live()
            .boot_strict((1120., 720.), false);
        let path = rt.root().join("note.md");
        let reply = edit_doc(&mut rt, "note.md", "Agent", None, (0, 3), "first").unwrap();
        assert_eq!(reply["status"], "applied");
        assert!(rt.settle_until(3_000, 2, |rt| {
            fs::read_to_string(rt.state.workspace.root().join("note.md"))
                .map(|s| s == "first\n\ntwo")
                .unwrap_or(false)
        }));
        assert_eq!(fs::read_to_string(&path).unwrap(), "first\n\ntwo");
        assert_eq!(rt.state.app.inline_review.total_count(), 0);
        assert!(!rt.has_key("agent-inline-review-bar"));
    }
}

#[test]
fn deciding_one_agent_edit_never_saves_a_separate_handwritten_draft() {
    for keep in [true, false] {
        let mut rt = TestWorkbench::new()
            .with_file("note.md", "one\n\ntwo")
            .open_markdown("note.md")
            .live()
            .boot_strict((960., 660.), true);
        let _en = enter_locale(&mut rt, Language::English);
        let path = rt.root().join("note.md");
        edit_doc(&mut rt, "note.md", "Agent", None, (0, 3), "first").unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        rt.place_caret(rt.active_text().len());
        rt.press_key(rune::Key::Text("…".into()));
        rt.settle();
        rt.click_settle(if keep {
            "agent-inline-keep-current"
        } else {
            "agent-inline-revert-current"
        });
        assert_eq!(
            rt.active_text(),
            if keep {
                "first\n\ntwo…"
            } else {
                "one\n\ntwo…"
            }
        );
        assert_eq!(fs::read_to_string(path).unwrap(), saved);
        assert!(
            rt.state
                .workspace
                .document(rt.active_doc())
                .unwrap()
                .is_dirty()
        );
    }
}

#[test]
fn named_agent_attribution_inline_review_without_collision_noise() {
    let mut rt = TestWorkbench::new()
        .with_file(
            "CLAUDE.md",
            "# Guide\n\nAlpha paragraph.\n\nBeta paragraph.\n",
        )
        .enable_all_plugins()
        .open_markdown("CLAUDE.md")
        .live()
        .boot_strict((1200.0, 800.0), false);
    let _en = enter_locale(&mut rt, Language::English);

    edit_doc(
        &mut rt,
        "CLAUDE.md",
        "claude-code",
        None,
        (9, 25),
        "Alpha updated.",
    )
    .unwrap();
    settle_math_and_layout(&mut rt);

    // Floating bottom-centered Review Pill + named attribution on active hunk.
    assert!(rt.has_key("agent-inline-review-bar"));
    assert!(rt.has_key("agent-review-changes-trigger"));
    assert!(has_text(&rt, "Claude Code"));
    assert!(rt.state.app.runtime_errors.is_empty());
    assert!(!rt.has_key("agent-collision-banner"));

    // Second distinct agent ("codex") edits a disjoint span -> zero noisy collision banner.
    edit_doc(
        &mut rt,
        "CLAUDE.md",
        "codex",
        None,
        (25, 40),
        "Beta by Codex.",
    )
    .unwrap();
    settle_math_and_layout(&mut rt);

    assert!(!rt.has_key("agent-collision-banner"));
    assert!(has_text(&rt, "2 changes"));

    let _zh = enter_locale(&mut rt, Language::SimplifiedChinese);
    assert!(has_text(&rt, "2 处改动") || has_text(&rt, "2 处待审"));
    assert!(!rt.has_key("agent-collision-banner"));
}

#[test]
fn artifact_panel_lists_diffs_restores_and_queues_rereview() {
    let wb = TestWorkbench::new()
        .with_file("notes.md", "# Home\n")
        .enable_all_plugins()
        .open_markdown("notes.md");
    seed_two_rev_artifact(wb.root());
    fs::write(
        wb.root().join("docs/spec.md"),
        "# Spec\n\nLive locally edited content.\nStable tail.\n",
    )
    .unwrap();

    let mut rt = wb.boot_strict((1200.0, 800.0), false);
    let _en = enter_locale(&mut rt, Language::English);
    rt.update(|s, tx| {
        let _ = open_workspace_path(s, MAIN_WINDOW_KEY, "docs/spec.md", false, tx);
    });
    settle_math_and_layout(&mut rt);

    rt.open_navigation();
    rt.with_tx(|s, tx| {
        dispatch_command_effect(s, MAIN_WINDOW_KEY, CommandEffect::OpenArtifacts, tx);
    });
    rt.settle();
    assert!(rt.main_win().sub.history_ui.open);
    assert_eq!(
        rt.main_win().sub.history_ui.source_tab,
        crate::local_history::HistorySourceTab::Published
    );
    assert!(rt.has_key(ARTIFACT_PAGE_KEY));
    assert!(rt.has_key(ARTIFACT_DIFF_KEY));

    let summary = &rt.main_win().sub.artifacts.summaries[0];
    assert_eq!(summary.id, "spec-doc");
    assert!(summary.live_differs_from_latest);
    assert_eq!(rt.main_win().sub.artifacts.selected_version, Some(2));
    assert!(rt.main_win().sub.artifacts.diff.row_count() > 0);
    assert!(all_texts(&rt).iter().any(|t| t == "Modified locally"));

    run_artifact(
        &mut rt,
        ArtifactCommand::SetCompareTarget(ArtifactDiffCompareTarget::LiveFile),
    );
    assert_eq!(
        rt.main_win().sub.artifacts.compare_target,
        ArtifactDiffCompareTarget::LiveFile
    );
    assert!(rt.main_win().sub.artifacts.diff.row_count() > 0);

    let prior_live = "# Spec\n\nLive locally edited content.\nStable tail.\n";
    run_artifact(&mut rt, ArtifactCommand::SelectRevision(1));
    run_artifact(&mut rt, ArtifactCommand::RestoreSelected);
    assert_eq!(rt.main_win().sub.artifacts.selected_version, Some(3));
    let expected_v1 = "# Spec\n\nInitial version line one.\nStable tail.\n";
    let rel = rt.state.workspace.resolve("docs/spec.md").unwrap();
    let doc_id = rt.state.workspace.find_open(&rel).unwrap();
    assert_eq!(
        rt.state
            .workspace
            .document(doc_id)
            .unwrap()
            .text()
            .to_string(),
        expected_v1
    );
    assert!(
        rt.state
            .workspace
            .document_mut(doc_id)
            .unwrap()
            .undo(None)
            .is_ok()
    );
    assert_eq!(
        rt.state
            .workspace
            .document(doc_id)
            .unwrap()
            .text()
            .to_string(),
        prior_live
    );
}

#[test]
fn desktop_owns_write_mode_rejects_client_escalation_and_blocks_cli_save_during_review() {
    let mut rt = TestWorkbench::new()
        .with_settings(|s| s.mcp.write_mode = McpWriteMode::Review)
        .with_file("doc.md", "Alpha beta.\n")
        .open_markdown("doc.md")
        .live()
        .boot_strict((1200., 800.), false);
    let _en = enter_locale(&mut rt, Language::English);

    let status = cli_cmd(&mut rt, "ui_status", json!({}), None, None).unwrap();
    assert_eq!(status["write_mode"], "review");
    assert_eq!(status["agent_read_only"], false);

    // Toggle Read-Only on then off -> restores `Review`.
    run_effect(&mut rt, CommandEffect::ToggleAgentReadOnly);
    assert_eq!(
        rt.state.applied_settings(MAIN_WINDOW_KEY).mcp.write_mode,
        McpWriteMode::ReadOnly
    );
    run_effect(&mut rt, CommandEffect::ToggleAgentReadOnly);
    assert_eq!(
        rt.state.applied_settings(MAIN_WINDOW_KEY).mcp.write_mode,
        McpWriteMode::Review
    );

    let rev = doc_rev(&mut rt, "doc.md", "Agent");
    let args = json!({
        "path": "doc.md",
        "expected_revision": rev,
        "edits": [{"range": {"start": 0, "end": 5}, "replacement": "Delta"}]
    });

    // Clients cannot escalate or pass legacy mode overrides (`auto`, `auto-apply`, `review-required`).
    for requested in ["auto", "auto-apply", "review-required", "inline-review"] {
        let err = cli_cmd(
            &mut rt,
            "doc_apply_edits",
            args.clone(),
            Some("Agent"),
            Some(requested),
        )
        .unwrap_err();
        assert_eq!(err.0, "write_forbidden", "{requested}");
    }

    // Narrowing to `read-only` is accepted as a read-only override, which blocks writes cleanly.
    let err = cli_cmd(
        &mut rt,
        "doc_apply_edits",
        args.clone(),
        Some("Agent"),
        Some("read-only"),
    )
    .unwrap_err();
    assert!(err.0.eq_ignore_ascii_case("write_forbidden"), "{err:?}");

    // Normal `review` edit lands in memory, and `ui_save` is blocked while inline drafts are pending!
    let edited = cli_cmd(&mut rt, "doc_apply_edits", args, Some("Agent"), None).unwrap();
    assert_eq!(edited["inline_review"], true);
    let save_err = cli_cmd(&mut rt, "ui_save", json!({}), Some("Agent"), None).unwrap_err();
    assert_eq!(save_err.0, "write_forbidden");
    assert_eq!(
        fs::read_to_string(rt.state.workspace.root().join("doc.md")).unwrap(),
        "Alpha beta.\n"
    );

    // Retired self-approval & CoW commands return `unsupported_command`.
    for retired in [
        "ui_changes_keep",
        "ui_changes_revert",
        "ui_conflict_resolve",
        "ui_cow_merge",
        "ui_cow_discard",
        "ui_proposal_list",
        "ui_proposal_show",
        "ui_proposal_accept",
        "ui_proposal_reject",
    ] {
        let err = cli_cmd(&mut rt, retired, json!({}), None, None).unwrap_err();
        assert_eq!(err.0, "unsupported_command", "{retired}");
    }
}

#[test]
fn agent_read_only_safety_lock_blocks_writes_and_allows_reads() {
    let mut rt = TestWorkbench::new()
        .with_file("doc.md", "# Title\n\nOriginal body.\n")
        .enable_all_plugins()
        .open_markdown("doc.md")
        .boot_strict((1200.0, 800.0), false);
    let _en = enter_locale(&mut rt, Language::English);

    assert!(rt.has_key(STATUS_BOTTOM_DOCK_KEY));
    rt.click_settle(STATUS_BOTTOM_DOCK_KEY);
    assert!(rt.has_key("problems-drawer"));
    rt.click_settle("bottom-dock-tab-review");
    rt.click_settle("agent-perm-readonly");
    assert_eq!(
        rt.state.applied_settings(MAIN_WINDOW_KEY).mcp.write_mode,
        McpWriteMode::ReadOnly
    );
    rt.click_settle("problems-drawer-close");
    assert!(!rt.has_key("problems-drawer"));
    assert!(
        rt.element(STATUS_BOTTOM_DOCK_KEY)
            .label
            .as_deref()
            .is_some_and(|l| l.contains(&crate::i18n::tr("status.agent_ro_locked_short")))
    );
    let status = cli_cmd(&mut rt, "ui_status", json!({}), Some("claude-code"), None).unwrap();
    assert_eq!(status["write_mode"], json!("read-only"));
    assert_eq!(status["agent_read_only"], json!(true));

    for action in ["ui_save", "ui_close_tab"] {
        let err = cli_cmd(&mut rt, action, json!({"force": true}), None, None).unwrap_err();
        assert_eq!(err.0, "write_forbidden", "{action}");
    }
    assert!(cli_cmd(&mut rt, "ui_changes_list", json!({}), None, None).is_ok());

    // Read-only queries succeed while locked.
    let rev = doc_rev(&mut rt, "doc.md", "claude-code");
    for (cmd, args) in [
        ("doc_outline", json!({ "path": "doc.md" })),
        ("workspace_search", json!({ "query": "Original" })),
    ] {
        assert!(cli_cmd(&mut rt, cmd, args, Some("claude-code"), None).is_ok());
    }

    // Mutating Agent/MCP commands and exports are rejected even if client passes `mode: Some("auto")`!
    for (cmd, args, client) in [
        (
            "doc_apply_edits",
            json!({"path": "doc.md", "expected_revision": rev, "edits": [{"range": {"start": 9, "end": 23}, "replacement": "Blocked!"}]}),
            "claude-code",
        ),
        (
            "doc_create",
            json!({ "path": "new.md", "content": "nope" }),
            "codex",
        ),
        (
            "doc_export",
            json!({ "path": "doc.md", "format": "html", "output_path": "out.html" }),
            "claude-code",
        ),
    ] {
        let err = cli_cmd(&mut rt, cmd, args, Some(client), Some("auto")).unwrap_err();
        assert_eq!(err.0, "write_forbidden", "{cmd}");
    }

    let doc_id = rt.active_doc();
    assert_eq!(
        rt.state
            .workspace
            .document(doc_id)
            .unwrap()
            .text()
            .to_string(),
        "# Title\n\nOriginal body.\n"
    );

    // Unlock via command -> restores Review and writes succeed again.
    run_effect(&mut rt, CommandEffect::ToggleAgentReadOnly);
    assert_eq!(
        rt.state.applied_settings(MAIN_WINDOW_KEY).mcp.write_mode,
        McpWriteMode::Review
    );
    assert!(
        edit_doc(
            &mut rt,
            "doc.md",
            "claude-code",
            None,
            (9, 23),
            "Allowed now."
        )
        .is_ok()
    );
}

#[test]
fn bilingual_theme_and_narrow_layout_audit_zero_violations() {
    for (label, lang, size, dark) in [
        ("en-light-wide", Language::English, (1200.0, 800.0), false),
        (
            "zh-dark-narrow",
            Language::SimplifiedChinese,
            (700.0, 620.0),
            true,
        ),
    ] {
        let wb = TestWorkbench::new()
            .with_files(&[
                ("CLAUDE.md", "# Rules\n\nLine alpha.\n\nLine beta.\n"),
                ("notes/a.md", "# Note\n\nBody text.\n"),
            ])
            .enable_all_plugins()
            .open_markdown("CLAUDE.md")
            .live();
        seed_two_rev_artifact(wb.root());
        let mut rt = wb.boot_strict(size, dark);
        let _loc = enter_locale(&mut rt, lang);

        edit_doc(
            &mut rt,
            "CLAUDE.md",
            "claude-code",
            None,
            (9, 20),
            "Line alpha 2.",
        )
        .unwrap();
        edit_doc(
            &mut rt,
            "CLAUDE.md",
            "codex",
            None,
            (24, 34),
            "Line beta 2.",
        )
        .unwrap();
        let staged = cli_cmd(
            &mut rt,
            "doc_create",
            json!({ "path": "notes/staged.md", "content": "# Staged\n" }),
            Some("claude-code"),
            None,
        )
        .unwrap();
        let prop_id = staged["proposal_id"].as_u64().unwrap();

        rt.click_settle(STATUS_BOTTOM_DOCK_KEY);
        rt.click_settle("bottom-dock-tab-review");
        rt.click_settle("agent-perm-readonly");
        rt.click_settle("problems-drawer-close");
        settle_math_and_layout(&mut rt);

        // Floating pill shows trigger + nav, ZERO global batch buttons, ZERO collision banner.
        assert!(
            rt.has_key("agent-inline-review-bar")
                && rt.has_key("agent-review-changes-trigger")
                && !rt.has_key("agent-inline-keep-all")
                && !rt.has_key("agent-inline-revert-all")
                && !rt.has_key("agent-collision-banner")
        );
        audit_runtime(&rt).assert_clean(&format!("{label}-inline-pill-locked"));

        // Clicking pill left trigger opens the bottom Agent Review drawer with both hunks & file op!
        rt.click_settle("agent-review-changes-trigger");
        assert!(rt.has_key("problems-drawer"));
        assert!(rt.has_key("bottom-dock-keep-all"));
        assert!(rt.has_key("bottom-dock-revert-all"));
        assert!(rt.has_key(&format!("bottom-dock-proposal-{prop_id}")));
        audit_runtime(&rt).assert_clean(&format!("{label}-bottom-review-drawer"));
        rt.click_settle("problems-drawer-close");

        // OpenReview stays inside the live editor and opens the bottom Agent Review drawer.
        run_effect(&mut rt, CommandEffect::OpenReview);
        assert_eq!(rt.main_win().sub.active_surface, ActiveSurface::Document);
        assert!(rt.has_key("problems-drawer"));

        // Accept inline hunks, leaving only the staged file op -> drawer rejects cleanly.
        rt.update(|s, _| {
            let _ = crate::workbench_host::inline_review_keep_all(s);
        });
        settle_math_and_layout(&mut rt);
        assert!(rt.has_key("agent-inline-review-bar"));
        rt.click_settle(&format!("bottom-dock-proposal-reject-{prop_id}"));
        rt.click_settle("problems-drawer-close");
        assert!(!rt.has_key("agent-inline-review-bar"));

        run_effect(&mut rt, CommandEffect::OpenArtifacts);
        assert!(rt.has_key(ARTIFACT_PAGE_KEY));
        audit_runtime(&rt).assert_clean(&format!("{label}-artifact-panel"));

        let expected = if lang == Language::SimplifiedChinese {
            SIMPLIFIED_CHINESE
        } else {
            ENGLISH
        };
        assert_eq!(crate::i18n::current_locale(), expected);
    }
}
