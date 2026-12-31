//! End-to-end UI tests for Issue `#505`:
//! - Named Agent attribution (`Claude Code`, `Codex`) in inline review & Task Center
//! - Multi-agent collision warning banners in document & review headers
//! - `#425` Artifact desktop history, virtualized diff, monotonic restore, and re-review queuing
//! - Status bar Agent/MCP Read-Only safety switch blocking writes while allowing reads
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
    edit_doc(
        &mut rt,
        "notes.md",
        "Agent",
        Some("inline-review"),
        (0, 5),
        "Changed",
    )
    .unwrap();
    rt.click_settle("agent-inline-next");
    rt.press_cmd('1');
    rt.settle();
    assert_eq!(rt.active_text(), "First");
    review_key(&mut rt, rune::Key::Backspace);
    assert_eq!(rt.state.app.inline_review.total_count(), 1);
    assert_eq!(rt.active_text(), "First");
    assert!(!rt.has_key("agent-inline-revert-current"));
    assert!(!rt.has_key("agent-inline-keep-all"));

    edit_doc(
        &mut rt,
        "draft.md",
        "Agent",
        Some("inline-review"),
        (0, 5),
        "Draft",
    )
    .unwrap();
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
fn current_proposal_decision_advances_only_one_edit_and_reanchors_its_sibling() {
    for accept_first in [true, false] {
        let mut rt = TestWorkbench::new()
            .with_file("plan.md", "one\n\ntwo")
            .open_markdown("plan.md")
            .live()
            .boot_strict((1040., 720.), false);
        let revision = doc_rev(&mut rt, "plan.md", "Agent");
        cli_cmd(
            &mut rt,
            "doc_apply_edits",
            json!({
                "path": "plan.md", "expected_revision": revision,
                "edits": [
                    {"range": {"start": 0, "end": 3}, "replacement": "第一版"},
                    {"range": {"start": 5, "end": 8}, "replacement": "第二版"}
                ]
            }),
            Some("Agent"),
            Some("review-required"),
        )
        .unwrap();
        assert_eq!(rt.state.unified_review_pending_count(rt.main_win()), 2);
        rt.click_settle("agent-inline-next");
        if accept_first {
            rt.click_settle("agent-inline-keep-current");
        } else {
            review_key(&mut rt, rune::Key::Backspace);
        }
        let first = if accept_first { "第一版" } else { "one" };
        assert_eq!(rt.active_text(), format!("{first}\n\ntwo"));
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 1);
        let file = rt
            .state
            .app
            .inline_review
            .unified_file_changes(&rt.state.workspace);
        assert_eq!(file.len(), 1);
        assert_eq!(file[0].first_range.start.get(), first.len() + 2);
        assert_eq!(file[0].change_count, 1);
        assert!(!rt.state.app.inline_review.has_any_pending());
        review_key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.active_text(), format!("{first}\n\n第二版"));
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 0);
        assert!(!rt.has_key("agent-inline-review-bar"));
    }
}

fn ask_about_date(rt: &mut TestRuntime, note: &str) -> u64 {
    let rev = doc_rev(rt, "plan.md", "Editor");
    let result = cli_cmd(
        rt,
        "doc_apply_edits",
        json!({
            "path":"plan.md","expected_revision":rev, "review_note":note,
            "edits":[{"range":{"start":0,"end":3},"replacement":"Fri"}]
        }),
        Some("Editor"),
        Some("review-required"),
    )
    .unwrap();
    rt.settle();
    assert!(
        has_text(rt, note),
        "missing note: {:?} / {:?}",
        all_texts(rt),
        rt.keys_with_prefix("agent-proposal-")
    );
    result["proposal_id"].as_u64().unwrap()
}

#[test]
fn a_review_question_stays_in_the_document_and_preserves_a_handwritten_draft() {
    for dirty in [false, true] {
        let mut rt = TestWorkbench::new()
            .with_file("plan.md", "Wed\n\nDraft.")
            .open_markdown("plan.md")
            .live()
            .boot_strict((800., 700.), dirty);
        let _en = enter_locale(&mut rt, Language::English);
        if dirty {
            rt.place_caret(rt.active_text().len());
            rt.press_key(rune::Key::Text("…".into()));
            rt.settle();
        }
        let note = "The notes say Friday. Which date should we use?";
        let id = ask_about_date(&mut rt, note);
        assert!(has_text(&rt, note));
        assert!(has_text(
            &rt,
            if dirty {
                "Accept in draft"
            } else {
                "Accept and save"
            }
        ));
        assert!(has_text(&rt, "Keep original"));
        assert!(!rt.has_key("agent-inline-keep-current"));
        let list = cli_cmd(&mut rt, "ui_proposal_list", json!({}), None, None).unwrap();
        assert_eq!(list["proposals"][0]["review_note"], note);
        for command in ["ui_proposal_accept", "ui_proposal_reject"] {
            let err = cli_cmd(&mut rt, command, json!({"id":id}), None, None).unwrap_err();
            assert_eq!(err.0, "write_forbidden");
        }
        let hold = rt.element("agent-inline-hold-original");
        let (x, y) = (
            hold.target[0] + hold.target[2] * 0.5,
            hold.target[1] + hold.target[3] * 0.5,
        );
        rt.pointer_down(x, y);
        rt.settle();
        assert!(!has_text(&rt, note));
        rt.pointer_up(x, y);
        rt.settle();
        assert!(has_text(&rt, note));
        rt.click_settle(&format!("agent-proposal-accept-{id}-0"));
        assert_eq!(
            rt.active_text(),
            if dirty {
                "Fri\n\nDraft.…"
            } else {
                "Fri\n\nDraft."
            }
        );
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 0);
        assert!(!has_text(&rt, note));
        assert_eq!(
            fs::read_to_string(rt.root().join("plan.md")).unwrap(),
            if dirty {
                "Wed\n\nDraft."
            } else {
                "Fri\n\nDraft."
            }
        );
        assert_eq!(
            rt.state
                .workspace
                .document(rt.active_doc())
                .unwrap()
                .is_dirty(),
            dirty
        );
    }
}

#[test]
fn proposed_insertions_and_metadata_remain_reviewable_without_a_prose_block() {
    let header = "---\ntitle: Old\n---\n\n";
    for (original, body) in [
        (String::new(), ""),
        (format!("{header}正文。"), "正文。"),
        (format!("{header}{}", "长文。\n\n".repeat(95)), "长文。"),
    ] {
        let mut rt = TestWorkbench::new()
            .with_file("plan.md", &original)
            .open_markdown("plan.md")
            .live()
            .boot_strict((760., 560.), true);
        let revision = doc_rev(&mut rt, "plan.md", "Editor");
        let question = "Confirm this new title?";
        let (command, args) = if original.is_empty() {
            (
                "doc_apply_edits",
                json!({
                    "path":"plan.md","expected_revision":revision,"review_note":question,
                    "edits":[{"range":{"start":0,"end":0},"replacement":"# New"}]
                }),
            )
        } else {
            (
                "doc_update_frontmatter",
                json!({
                    "path":"plan.md","expected_revision":revision,"review_note":question,
                    "patch":{"title":"New"}
                }),
            )
        };
        let result = cli_cmd(
            &mut rt,
            command,
            args,
            Some("Editor"),
            Some("review-required"),
        )
        .unwrap();
        let id = result["proposal_id"].as_u64().unwrap();
        rt.settle();
        assert_eq!(rt.active_text(), original);
        assert!(has_text(&rt, question), "{body}: {:?}", all_texts(&rt));
        audit_runtime(&rt).assert_clean("proposal-without-prose");
        rt.click_settle(&format!("agent-proposal-accept-{id}-0"));
        let text = rt.active_text();
        assert!(
            text.contains("New") && text.contains(body) && !text.contains(question),
            "{text}"
        );
        assert_eq!(fs::read_to_string(rt.root().join("plan.md")).unwrap(), text);
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 0);
    }
}

#[test]
fn a_question_cannot_replace_newer_text_or_block_the_next_keystroke() {
    for clear in [false, true] {
        let mut rt = TestWorkbench::new()
            .with_file("plan.md", "Wed\n\nDraft.")
            .auto_save(pica_settings::AutoSaveMode::Off)
            .open_markdown("plan.md")
            .live()
            .boot_strict((640., 420.), false);
        let _en = enter_locale(&mut rt, Language::English);
        let id = ask_about_date(&mut rt, "Wednesday or Friday?");
        rt.focus_editor();
        if clear {
            rt.press_cmd('a');
            rt.press_key(rune::Key::Backspace);
        } else {
            rt.place_caret(rt.active_text().len());
            rt.press_key(rune::Key::Text("修改".into()));
        }
        rt.settle();
        assert!(!rt.has_key(&format!("agent-proposal-accept-{id}-0")));
        let current = rt.active_text();
        review_key(&mut rt, rune::Key::Enter);
        assert_eq!(rt.active_text(), current);
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 1);
        assert_eq!(
            fs::read_to_string(rt.root().join("plan.md")).unwrap(),
            "Wed\n\nDraft."
        );
        assert!(
            rt.has_key(&format!("agent-proposal-stale-{id}-0")),
            "{clear} {:?}",
            all_texts(&rt)
        );
        audit_runtime(&rt).assert_clean("stale-question");
        if clear {
            rt.click_settle(&format!("agent-proposal-reject-{id}-0"));
        } else {
            review_key(&mut rt, rune::Key::Backspace);
        }
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 0);
        assert_eq!(rt.active_text(), current);
        rt.press_key(rune::Key::Text("!".into()));
        assert_eq!(rt.active_text(), format!("{current}!"));
    }
}

#[test]
fn dismissing_an_outdated_question_while_writing_does_not_jump_to_a_routine_edit() {
    for shortcut in [true, false] {
        let mut rt = TestWorkbench::new()
            .with_file("plan.md", "Wed\n\nDraft.\n\nEnd.")
            .auto_save(pica_settings::AutoSaveMode::Off)
            .open_markdown("plan.md")
            .live()
            .boot_strict((640., 420.), false);
        let _en = enter_locale(&mut rt, Language::English);
        edit_doc(
            &mut rt,
            "plan.md",
            "Editor",
            Some("inline-review"),
            (5, 10),
            "Plan",
        )
        .unwrap();
        let id = ask_about_date(&mut rt, "Wednesday or Friday?");
        rt.focus_editor();
        rt.place_caret(rt.active_text().len());
        rt.press_key(rune::Key::Text("甲".into()));
        rt.settle();
        assert!(has_text(&rt, "2 changes · 1 outdated"));
        audit_runtime(&rt).assert_clean("mixed-outdated");
        if shortcut {
            review_key(&mut rt, rune::Key::Backspace);
        } else {
            rt.click_settle(&format!("agent-proposal-reject-{id}-0"));
        }
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 0);
        assert_eq!(rt.state.app.inline_review.total_count(), 1);
        rt.press_key(rune::Key::Text("乙".into()));
        assert_eq!(rt.active_text(), "Wed\n\nPlan.\n\nEnd.甲乙");
    }
}

#[test]
fn mixed_questions_keep_actions_in_reach_at_the_minimum_window_size() {
    for (lang, dark) in [
        (Language::SimplifiedChinese, false),
        (Language::English, true),
    ] {
        let mut rt = TestWorkbench::new()
            .with_file("plan.md", "Wed\n\nDraft.")
            .open_markdown("plan.md")
            .live()
            .boot_strict((640., 420.), dark);
        let _locale = enter_locale(&mut rt, lang);
        edit_doc(
            &mut rt,
            "plan.md",
            "Editor",
            Some("inline-review"),
            (5, 10),
            "Plan",
        )
        .unwrap();
        let id = ask_about_date(&mut rt, &"日期有歧义，请确认。".repeat(10));
        rt.settle();
        audit_runtime(&rt).assert_clean("mixed-question-min-width");
        let accept = format!("agent-proposal-accept-{id}-0");
        let reject = format!("agent-proposal-reject-{id}-0");
        for key in [
            accept.as_str(),
            reject.as_str(),
            "agent-review-changes-trigger",
            "agent-inline-next",
            "agent-inline-hold-original",
        ] {
            let [x, y, w, h] = rt.element(key).rect;
            assert!(
                x >= 0. && x + w <= 641. && y >= 0. && y + h <= 421.,
                "{key} {x},{y} {w}x{h}"
            );
        }
        rt.click_settle("agent-review-changes-trigger");
        audit_runtime(&rt).assert_clean("mixed-question-min-width-popover");
        rt.press_key(rune::Key::Escape);
        rt.settle();
        rt.click_settle(STATUS_BOTTOM_DOCK_KEY);
        audit_runtime(&rt).assert_clean("mixed-question-min-width-dock");
        assert!(rt.has_key(&format!("bottom-dock-question-{id}")));
    }
}

#[test]
fn routine_batch_actions_keep_explicit_questions_pending() {
    for keep in [true, false] {
        let mut rt = TestWorkbench::new()
            .with_file("plan.md", "Wed\n\nDraft.")
            .open_markdown("plan.md")
            .live()
            .boot_strict((1120., 790.), !keep);
        let _en = enter_locale(&mut rt, Language::English);
        edit_doc(
            &mut rt,
            "plan.md",
            "Editor",
            Some("inline-review"),
            (5, 10),
            "Plan",
        )
        .unwrap();
        let note = "正文写周三，会议记录写周五。请确认日期。";
        let id = ask_about_date(&mut rt, note);
        assert!(rt.has_key(&format!("agent-proposal-accept-{id}-0")));
        assert!(!rt.has_key_prefix("agent-hunk-actions-"));
        assert!(!rt.has_key("agent-inline-keep-current"));
        rt.click_settle(STATUS_BOTTOM_DOCK_KEY);
        assert!(rt.has_key(&format!("bottom-dock-question-{id}")));
        assert!(!rt.has_key("bottom-dock-review-file-keep-0"));
        rt.click_settle("agent-review-changes-trigger");
        assert!(!rt.has_key("agent-review-change-file-accept-0"));
        assert!(has_text(&rt, "Keep edits"));
        audit_runtime(&rt).assert_clean("mixed-question-popover-dock");
        rt.click_settle(if keep {
            "agent-center-keep-all"
        } else {
            "agent-center-revert-all"
        });
        assert_eq!(rt.state.app.inline_review.total_count(), 0);
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 1);
        assert_eq!(
            rt.active_text(),
            if keep {
                "Wed\n\nPlan."
            } else {
                "Wed\n\nDraft."
            }
        );
        assert!(!rt.has_key("bottom-dock-keep-all"));
        assert!(has_text(&rt, note));
        rt.click_settle(&format!("bottom-dock-question-{id}"));
        rt.click_settle(&format!("agent-proposal-reject-{id}-0"));
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 0);
        assert!(!rt.has_key("agent-inline-review-bar"));
    }
}

#[test]
fn deferred_auto_apply_includes_a_clean_concurrent_merge_in_the_last_save() {
    let mut rt = TestWorkbench::new()
        .with_file("doc.md", "Alpha\n\nBeta\n")
        .open_markdown("doc.md")
        .boot_strict((900., 700.), false);
    let rev = doc_rev(&mut rt, "doc.md", "Agent");
    rt.state.app.save_flow.set_write_delay_ms(75);
    let mut last = rev;
    for (agent, start, end, replacement) in [("A", 0, 5, "One"), ("B", 7, 11, "Two")] {
        let result = cli_cmd(
            &mut rt, "doc_apply_edits",
            json!({"path":"doc.md","expected_revision":rev,"edits":[{"range":{"start":start,"end":end},"replacement":replacement}]}),
            Some(agent), Some("auto-apply"),
        ).unwrap();
        assert_eq!(result["saved"], false);
        assert_eq!(result["save_pending"], true);
        last = result["revision"].as_u64().unwrap();
        if agent == "B" {
            assert_eq!(result["status"], "cow_auto_merged");
        }
    }
    let doc = rt.active_doc();
    assert!(rt.settle_until(3000, 2, |rt| {
        !rt.state.app.save_flow.is_saving(doc)
            && !rt.state.workspace.document(doc).unwrap().is_dirty()
    }));
    let readback = cli_cmd(&mut rt, "doc_read", json!({"path":"doc.md"}), None, None).unwrap();
    assert_eq!(readback["dirty"], false);
    assert_eq!(readback["revision"], last);
    assert_eq!(readback["text"], "One\n\nTwo\n");
    assert_eq!(
        fs::read_to_string(rt.root().join("doc.md")).unwrap(),
        "One\n\nTwo\n"
    );
}

#[test]
fn single_change_actions_match_the_saved_revision_even_after_a_manual_save() {
    for mode in ["inline-review", "auto-apply"] {
        let mut rt = TestWorkbench::new()
            .with_file("note.md", "one\n\ntwo")
            .open_markdown("note.md")
            .live()
            .boot_strict((1120., 720.), false);
        let _en = enter_locale(&mut rt, Language::English);
        let path = rt.root().join("note.md");
        let reply = edit_doc(&mut rt, "note.md", "Agent", Some(mode), (0, 3), "first").unwrap();
        assert_eq!(reply["saved"], false);
        assert_eq!(
            reply["save_pending"].as_bool().unwrap_or(false),
            mode == "auto-apply"
        );
        rt.settle();
        assert!(rt.has_key("agent-inline-keep-current"), "{mode}");
        assert!(!rt.has_key("agent-inline-keep-all"));
        assert!(!rt.has_key_prefix("agent-hunk-keep-"));
        assert!(!rt.has_key("agent-inline-nav-counter"));
        if mode == "inline-review" {
            assert!(has_text(&rt, "1 unsaved change"));
            assert!(has_text(&rt, "Accept and save"));
            assert_eq!(fs::read_to_string(&path).unwrap(), "one\n\ntwo");
            rt.press_cmd('s');
        }
        assert!(rt.settle_until(3_000, 2, |rt| {
            rt.elements()
                .iter()
                .any(|e| e.text.as_deref() == Some("1 saved change"))
        }));
        assert_eq!(fs::read_to_string(&path).unwrap(), "first\n\ntwo");
        let readback = cli_cmd(
            &mut rt,
            "doc_read",
            json!({"path":"note.md"}),
            Some("Agent"),
            None,
        )
        .unwrap();
        assert_eq!(readback["revision"], reply["revision"]);
        assert_eq!(readback["dirty"], false);
        assert!(has_text(&rt, "Mark reviewed"));
        assert!(!has_text(&rt, "Accept and save"));
        assert!(
            !rt.state
                .app
                .inline_review
                .all_snapshots(&rt.state.workspace)[0]
                .unsaved_in_memory
        );
        rt.click_settle("agent-inline-keep-current");
        assert!(!rt.has_key("agent-inline-review-bar"));
        assert_eq!(fs::read_to_string(path).unwrap(), "first\n\ntwo");
    }
}

#[test]
fn deciding_one_agent_edit_never_saves_a_separate_handwritten_draft() {
    for (mode, keep) in [("inline-review", true), ("auto-apply", false)] {
        let mut rt = TestWorkbench::new()
            .with_file("note.md", "one\n\ntwo")
            .open_markdown("note.md")
            .live()
            .boot_strict((960., 660.), true);
        let _en = enter_locale(&mut rt, Language::English);
        let path = rt.root().join("note.md");
        edit_doc(&mut rt, "note.md", "Agent", Some(mode), (0, 3), "first").unwrap();
        if !keep {
            assert!(rt.settle_until(3_000, 2, |rt| {
                rt.elements()
                    .iter()
                    .any(|e| e.text.as_deref() == Some("1 saved change"))
            }));
        }
        let saved = fs::read_to_string(&path).unwrap();
        rt.place_caret(rt.active_text().len());
        rt.press_key(rune::Key::Text("…".into()));
        rt.settle();
        assert!(!has_text(&rt, "Accept and save"));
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
fn named_agent_attribution_inline_review_task_center_and_collision_banner() {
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
        Some("inline-review"),
        (9, 25),
        "Alpha updated.",
    )
    .unwrap();
    settle_math_and_layout(&mut rt);

    // Floating bottom-centered Review Dock + named attribution on active hunk.
    // Routine inline Agent edits must NOT spam Task Center history.
    assert!(rt.has_key("agent-inline-review-bar"));
    assert!(rt.has_key("agent-review-changes-trigger"));
    assert!(has_text(&rt, "1 unsaved change"));
    assert!(has_text(&rt, "Accept and save"));
    assert!(has_text(&rt, "Claude Code"));
    assert!(rt.state.app.runtime_errors.is_empty());
    assert!(!rt.has_key("agent-collision-banner"));

    // Second distinct agent ("codex") edits a disjoint span on the same doc ->
    // CoW/inline review merges cleanly with ZERO noisy collision banner!
    edit_doc(
        &mut rt,
        "CLAUDE.md",
        "codex",
        Some("inline-review"),
        (25, 40),
        "Beta by Codex.",
    )
    .unwrap();
    settle_math_and_layout(&mut rt);

    assert!(!rt.has_key("agent-collision-banner"));
    assert!(has_text(&rt, "2 changes"));

    let _zh = enter_locale(&mut rt, Language::SimplifiedChinese);
    assert!(has_text(&rt, "2 处改动"));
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

    // Compare against live file -> virtual diff updates.
    run_artifact(
        &mut rt,
        ArtifactCommand::SetCompareTarget(ArtifactDiffCompareTarget::LiveFile),
    );
    assert_eq!(
        rt.main_win().sub.artifacts.compare_target,
        ArtifactDiffCompareTarget::LiveFile
    );
    assert!(rt.main_win().sub.artifacts.diff.row_count() > 0);

    // Select v1 and Restore -> monotonic v3, open Rope buffer matches v1 via undoable tx.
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
    // Mod+Z cleanly undoes the open-document artifact restore.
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
fn connected_cli_limit_checks_each_batch_member_and_reserves_local_decisions() {
    for (mode, slug) in [
        (McpWriteMode::ReviewRequired, "review-required"),
        (McpWriteMode::InlineReview, "inline-review"),
    ] {
        let mut rt = TestWorkbench::new()
            .with_settings(move |s| {
                s.mcp.write_mode = mode;
                s.mcp.limit_cli_mode = true;
            })
            .with_file("doc.md", "Alpha beta.\n")
            .open_markdown("doc.md")
            .boot_strict((1200., 800.), false);
        let _en = enter_locale(&mut rt, Language::English);
        let status = cli_cmd(&mut rt, "ui_status", json!({}), None, None).unwrap();
        assert_eq!(status["cli_mode_limit"], slug);
        run_effect(&mut rt, CommandEffect::ToggleAgentReadOnly);
        run_effect(&mut rt, CommandEffect::ToggleAgentReadOnly);
        assert_eq!(
            rt.state.applied_settings(MAIN_WINDOW_KEY).mcp.write_mode,
            mode
        );

        let rev = doc_rev(&mut rt, "doc.md", "Agent");
        let args = json!({"path":"doc.md", "expected_revision":rev, "edits":[{"range":{"start":0, "end":5},"replacement":"Delta"}]});
        for requested in ["auto-apply", "auto", "read_only"] {
            let err = cli_cmd(
                &mut rt,
                "doc_apply_edits",
                args.clone(),
                Some("Agent"),
                Some(requested),
            )
            .unwrap_err();
            assert_eq!(err.0, "write_forbidden");
        }
        if mode == McpWriteMode::ReviewRequired {
            let err = cli_cmd(
                &mut rt,
                "doc_apply_edits",
                args.clone(),
                Some("Agent"),
                Some("inline_review"),
            )
            .unwrap_err();
            assert_eq!(err.0, "write_forbidden");
        } else {
            let err = cli_cmd(
                &mut rt,
                "doc_create",
                json!({"path":"new.md","content":"new"}),
                None,
                None,
            )
            .unwrap_err();
            assert_eq!(err.0, "write_forbidden");
        }
        let batch = json!({"atomic":false,"operations":[
            {"command":"doc_apply_edits","args":args},
            {"command":"doc_export","args":{}}
        ]});
        let err = cli_cmd(&mut rt, "pica_batch", batch, Some("Agent"), None).unwrap_err();
        assert_eq!(err.0, "write_forbidden");
        assert_eq!(doc_rev(&mut rt, "doc.md", "Agent"), rev);
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 0);
        let dry = json!({"dry_run":true,"operations":[{"command":"doc_apply_edits","args":args}]});
        assert!(
            cli_cmd(
                &mut rt,
                "pica_batch",
                dry,
                Some("Agent"),
                Some("auto-apply")
            )
            .is_ok()
        );
        assert_eq!(doc_rev(&mut rt, "doc.md", "Agent"), rev);

        let proposal = cli_cmd(
            &mut rt,
            "doc_apply_edits",
            args,
            Some("Agent"),
            Some("review-required"),
        )
        .unwrap();
        let id = proposal["proposal_id"].as_u64().unwrap();
        for action in ["ui_proposal_accept", "ui_proposal_reject", "ui_save"] {
            let err = cli_cmd(&mut rt, action, json!({"id":id}), None, None).unwrap_err();
            assert_eq!(err.0, "write_forbidden");
        }
        assert_eq!(rt.state.workspace.mcp().proposals().count(), 1);
        assert_eq!(
            fs::read_to_string(rt.state.workspace.root().join("doc.md")).unwrap(),
            "Alpha beta.\n"
        );
        assert!(cli_cmd(&mut rt, "ui_proposal_show", json!({"id":id}), None, None).is_ok());
        assert!(!rt.state.workspace.root().join("new.md").exists());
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
    assert_eq!(status["cli_mode_limit"], "read-only");
    for action in [
        "ui_save",
        "ui_changes_keep",
        "ui_changes_revert",
        "ui_conflict_resolve",
        "ui_proposal_accept",
        "ui_proposal_reject",
        "ui_cow_merge",
        "ui_cow_discard",
        "cow_begin",
        "cow_merge",
        "cow_discard",
        "ui_close_tab",
    ] {
        let err = cli_cmd(
            &mut rt,
            action,
            json!({"force":true}),
            None,
            Some("auto-apply"),
        )
        .unwrap_err();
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

    // Mutating Agent/MCP commands are rejected even with `--mode auto-apply` override!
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
    ] {
        let err = cli_cmd(&mut rt, cmd, args, Some(client), Some("auto-apply")).unwrap_err();
        assert_eq!(err.0, "write_forbidden");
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

    // Unlock via command -> restores InlineReview and writes succeed again.
    run_effect(&mut rt, CommandEffect::ToggleAgentReadOnly);
    assert_eq!(
        rt.state.applied_settings(MAIN_WINDOW_KEY).mcp.write_mode,
        McpWriteMode::InlineReview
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
            Some("inline-review"),
            (9, 20),
            "Line alpha 2.",
        )
        .unwrap();
        edit_doc(
            &mut rt,
            "CLAUDE.md",
            "codex",
            Some("inline-review"),
            (24, 34),
            "Line beta 2.",
        )
        .unwrap();
        edit_doc(
            &mut rt,
            "CLAUDE.md",
            "claude-code",
            Some("review-required"),
            (0, 7),
            "# Rules!",
        )
        .unwrap();
        rt.click_settle(STATUS_BOTTOM_DOCK_KEY);
        rt.click_settle("bottom-dock-tab-review");
        rt.click_settle("agent-perm-readonly");
        rt.click_settle("problems-drawer-close");
        settle_math_and_layout(&mut rt);

        assert!(
            rt.has_key("agent-inline-review-bar")
                && rt.has_key("agent-review-changes-trigger")
                && !rt.has_key("agent-inline-keep-all")
                && !rt.has_key("agent-inline-revert-all")
                && !rt.has_key("agent-collision-banner")
        );
        audit_runtime(&rt).assert_clean(&format!("{label}-inline-collision-locked"));
        rt.click_settle("agent-review-changes-trigger");
        assert!(rt.has_key("agent-center-keep-all"));
        assert!(rt.has_key("agent-center-revert-all"));
        rt.press_key(rune::Key::Escape);
        rt.settle();
        // Unified review: while inline hunks OR staged proposals exist, OpenReview
        // stays inside the live editor and navigates directly to the target card.
        run_effect(&mut rt, CommandEffect::OpenReview);
        assert_eq!(rt.main_win().sub.active_surface, ActiveSurface::Document);
        rt.update(|s, _| {
            let _ = crate::workbench_host::inline_review_keep_all(s);
        });
        settle_math_and_layout(&mut rt);
        // Staged proposal remains -> still unified inside the live editor with inline card + nav!
        assert!(rt.has_key("agent-inline-review-bar"));
        assert!(rt.has_key("agent-inline-next"));
        assert!(rt.elements().iter().any(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("agent-proposal-card-"))
        }));
        run_effect(&mut rt, CommandEffect::OpenReview);
        assert_eq!(rt.main_win().sub.active_surface, ActiveSurface::Document);
        audit_runtime(&rt).assert_clean(&format!("{label}-unified-inline-proposal"));
        // The remaining proposal has one decision pair beside the text.
        let reject = rt.find_key_prefix("agent-proposal-reject-").unwrap();
        rt.click_settle(&reject);
        settle_math_and_layout(&mut rt);
        run_effect(&mut rt, CommandEffect::OpenReview);
        assert_eq!(rt.main_win().sub.active_surface, ActiveSurface::Document);
        assert!(rt.main_win().sub.toasts.latest().is_some());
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

#[test]
fn concurrent_reads_and_disjoint_cow_edits_never_raise_collision_banner_or_toast() {
    let mut rt = TestWorkbench::new()
        .with_file(
            "notes/example.md",
            "# Example\n\n## Alpha\n\nAlpha body.\n\n## Beta\n\nBeta body.\n",
        )
        .enable_all_plugins()
        .open_markdown("notes/example.md")
        .live()
        .boot_strict((1200.0, 800.0), false);
    let _en = enter_locale(&mut rt, Language::English);

    // 1. Two distinct agents read the same document -> ZERO collision banner and ZERO toast!
    let read1 = rt
        .state
        .workspace
        .mcp_mut()
        .execute_command(
            "claude-code",
            "doc_read",
            json!({ "path": "notes/example.md" }),
            None,
        )
        .unwrap();
    let rev0 = read1["revision"].as_u64().unwrap();
    let read2 = rt
        .state
        .workspace
        .mcp_mut()
        .execute_command(
            "pica-cli",
            "doc_read",
            json!({ "path": "notes/example.md" }),
            None,
        )
        .unwrap();
    assert!(read2.is_object());
    settle_math_and_layout(&mut rt);

    assert!(!rt.has_key("agent-collision-banner"));
    assert!(
        rt.main_win().sub.toasts.latest().is_none(),
        "concurrent doc_read must never raise a collision toast"
    );

    // 2. Two agents edit disjoint sections concurrently from the SAME base revision `rev0`:
    //    CoW 3-way auto-merge succeeds cleanly -> ZERO collision banner, ZERO `concurrent_agents`,
    //    unified inline review bar attributes both agents cleanly!
    let e1 = rt
        .state
        .workspace
        .mcp_mut()
        .execute_command(
            "claude-code",
            "doc_edit_section",
            json!({
                "path": "notes/example.md",
                "expected_revision": rev0,
                "section_slug": "alpha",
                "mode": "replace",
                "markdown": "## Alpha\n\nAlpha by Claude."
            }),
            Some(pica_mcp::WriteMode::InlineReview),
        )
        .unwrap();
    assert!(e1.get("concurrent_agents").is_none());
    let e2 = rt
        .state
        .workspace
        .mcp_mut()
        .execute_command(
            "codex",
            "doc_edit_section",
            json!({
                "path": "notes/example.md",
                "expected_revision": rev0,
                "section_slug": "beta",
                "mode": "replace",
                "markdown": "## Beta\n\nBeta by Codex."
            }),
            Some(pica_mcp::WriteMode::InlineReview),
        )
        .unwrap();
    assert_eq!(e2["status"], "cow_auto_merged");
    assert!(
        e2.get("concurrent_agents").is_none(),
        "clean CoW 3-way auto-merge must not attach concurrent_agents collision warnings"
    );
    rt.update(|s, tx| {
        crate::workbench_host::drain_live_workspace_effects(s, MAIN_WINDOW_KEY, tx);
    });
    settle_math_and_layout(&mut rt);

    assert!(!rt.has_key("agent-collision-banner"));
    assert!(rt.has_key("agent-inline-review-bar"));
    assert_eq!(rt.state.app.inline_review.total_conflicts(), 0);
    assert!(
        !rt.main_win()
            .sub
            .toasts
            .latest()
            .is_some_and(|t| t.title.contains("collision") || t.title.contains("碰撞")),
        "clean multi-agent auto-merge must never raise a collision toast"
    );
}
