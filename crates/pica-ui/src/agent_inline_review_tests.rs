#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;

use pica_agent::{AgentServer, ServerConfig, WriteMode};
use pica_settings::AgentWriteMode;
use pica_workspace::{WorkspaceConfig, WorkspaceSession};
use serde_json::json;
use tempfile::tempdir;

use super::*;

fn setup_live(files: &[(&str, &str)]) -> (tempfile::TempDir, AgentServer) {
    let dir = tempdir().unwrap();
    for (rel, body) in files {
        let full = dir.path().join(rel);
        if let Some(parent) = full.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(full, body).unwrap();
    }
    let session = WorkspaceSession::open(dir.path(), WorkspaceConfig::default()).unwrap();
    let mut agent_srv = AgentServer::new(
        session,
        ServerConfig {
            mode: WriteMode::Review,
            ..ServerConfig::default()
        },
    );
    agent_srv.enable_live();
    (dir, agent_srv)
}

#[test]
fn twenty_sequential_edits_track_keep_one_revert_one_and_revert_all_cleanly() {
    let mut initial = String::from("# Batch\n\n");
    for i in 1..=20 {
        initial.push_str(&format!("段落 {i} 旧内容。\n\n"));
    }
    let (dir, mut agent_srv) = setup_live(&[("doc.md", &initial)]);
    let mut store = InlineReviewStore::default();

    let read = agent_srv
        .execute_command("claude", "doc_read", json!({ "path": "doc.md" }), None)
        .unwrap();
    let mut rev = read["revision"].as_u64().unwrap();

    for i in 1..=20 {
        let rel = agent_srv.workspace().resolve("doc.md").unwrap();
        let id = agent_srv.workspace().find_open(&rel).unwrap();
        let text = agent_srv
            .workspace()
            .document(id)
            .unwrap()
            .text()
            .to_string();
        let old = format!("段落 {i} 旧内容。");
        let new = format!("段落 {i} 新内容🙂。");
        let start = text.find(&old).unwrap();
        let end = start + old.len();
        let out = agent_srv
            .execute_command(
                "claude",
                "doc_apply_edits",
                json!({
                    "path": "doc.md",
                    "expected_revision": rev,
                    "edits": [{"range": {"start": start, "end": end}, "replacement": new}]
                }),
                None,
            )
            .unwrap();
        rev = out["revision"].as_u64().unwrap();
        for change in agent_srv.take_agent_changes() {
            store.record_change(agent_srv.workspace_mut(), &change);
        }
    }

    let rel = agent_srv.workspace().resolve("doc.md").unwrap();
    let doc_id = agent_srv.workspace().find_open(&rel).unwrap();
    let snaps = store.snapshots_for_doc(doc_id, agent_srv.workspace().document(doc_id).unwrap());
    assert_eq!(snaps.len(), 20);
    assert_eq!(snaps[0].before_text, "段落 1 旧内容。");
    assert_eq!(snaps[0].after_text, "段落 1 新内容🙂。");

    // Keep hunk #1 in place; revert hunk #2 in place; other 18 stay intact!
    let keep_id = snaps[0].id;
    let revert_id = snaps[1].id;
    assert_eq!(
        store.keep_hunk(agent_srv.workspace_mut(), keep_id),
        Some(doc_id)
    );
    assert_eq!(
        store
            .revert_hunk(
                agent_srv.workspace_mut(),
                revert_id,
                Timestamp::from_millis(10)
            )
            .unwrap(),
        Some(doc_id)
    );
    assert_eq!(store.total_count(), 18);
    let mid_text = agent_srv
        .workspace()
        .document(doc_id)
        .unwrap()
        .text()
        .to_string();
    assert!(mid_text.contains("段落 1 新内容🙂。"));
    assert!(mid_text.contains("段落 2 旧内容。"));
    assert!(mid_text.contains("段落 20 新内容🙂。"));

    // Revert All reverts the remaining 18 hunks atomically in one click!
    let reverted = store
        .revert_all(agent_srv.workspace_mut(), Timestamp::from_millis(20))
        .unwrap();
    assert_eq!(reverted, 18);
    assert!(!store.has_any_pending());
    let final_text = agent_srv
        .workspace()
        .document(doc_id)
        .unwrap()
        .text()
        .to_string();
    assert!(final_text.contains("段落 1 新内容🙂。")); // kept hunk survives!
    assert!(final_text.contains("段落 2 旧内容。"));
    assert!(final_text.contains("段落 20 旧内容。"));
    assert!(!final_text.contains("段落 20 新内容🙂。"));
    // Disk now matches kept state (only paragraph 1 changed).
    let disk = fs::read_to_string(dir.path().join("doc.md")).unwrap();
    assert_eq!(disk, final_text);
}

#[test]
fn repeated_agent_rewrites_on_same_region_coalesce_into_single_hunk() {
    let (_dir, mut agent_srv) = setup_live(&[("notes.md", "# Title\n\nOriginal sentence.\n")]);
    let mut store = InlineReviewStore::default();
    let read = agent_srv
        .execute_command("agent", "doc_read", json!({ "path": "notes.md" }), None)
        .unwrap();
    let rev1 = read["revision"].as_u64().unwrap();

    // Edit 1: Original -> Draft one
    let out1 = agent_srv
        .execute_command(
            "agent",
            "doc_apply_edits",
            json!({
                "path": "notes.md",
                "expected_revision": rev1,
                "edits": [{"range": {"start": 9, "end": 27}, "replacement": "Draft one text."}]
            }),
            None,
        )
        .unwrap();
    for c in agent_srv.take_agent_changes() {
        store.record_change(agent_srv.workspace_mut(), &c);
    }

    // Edit 2: Encloses Draft one -> Final polished
    let rev2 = out1["revision"].as_u64().unwrap();
    let _out2 = agent_srv
        .execute_command(
            "agent",
            "doc_apply_edits",
            json!({
                "path": "notes.md",
                "expected_revision": rev2,
                "edits": [{"range": {"start": 9, "end": 24}, "replacement": "Final polished."}]
            }),
            None,
        )
        .unwrap();
    for c in agent_srv.take_agent_changes() {
        store.record_change(agent_srv.workspace_mut(), &c);
    }

    let rel = agent_srv.workspace().resolve("notes.md").unwrap();
    let doc_id = agent_srv.workspace().find_open(&rel).unwrap();
    let snaps = store.snapshots_for_doc(doc_id, agent_srv.workspace().document(doc_id).unwrap());
    assert_eq!(
        snaps.len(),
        1,
        "overlapping rewrites must coalesce into 1 hunk"
    );
    assert_eq!(snaps[0].before_text, "Original sentence.");
    assert_eq!(snaps[0].after_text, "Final polished.");

    // One-click revert restores exact original pre-Agent text!
    store
        .revert_all(agent_srv.workspace_mut(), Timestamp::from_millis(5))
        .unwrap();
    assert_eq!(
        agent_srv
            .workspace()
            .document(doc_id)
            .unwrap()
            .text()
            .to_string(),
        "# Title\n\nOriginal sentence.\n"
    );
}

#[test]
fn editorial_word_and_cjk_diff_pinpoints_exact_changed_segments() {
    let zh = diff_editorial_tokens(
        "我们可以支持高精度的排版引擎",
        "我们支持高精度且零重叠的排版引擎",
    );
    assert_eq!(
        zh,
        vec![
            DiffOp::Equal("我们".to_owned()),
            DiffOp::Delete("可以".to_owned()),
            DiffOp::Equal("支持高精度".to_owned()),
            DiffOp::Insert("且零重叠".to_owned()),
            DiffOp::Equal("的排版引擎".to_owned()),
        ]
    );

    let en = diff_editorial_tokens("The quick brown fox jumps", "The fast brown fox leaps");
    assert_eq!(
        en,
        vec![
            DiffOp::Equal("The ".to_owned()),
            DiffOp::Delete("quick".to_owned()),
            DiffOp::Insert("fast".to_owned()),
            DiffOp::Equal(" brown fox ".to_owned()),
            DiffOp::Delete("jumps".to_owned()),
            DiffOp::Insert("leaps".to_owned()),
        ]
    );
}

#[test]
fn reverting_agent_hunk_never_force_saves_preexisting_user_draft_and_surfaces_conflicts() {
    let (dir, mut agent_srv) = setup_live(&[("notes.md", "# Title\n\nBody.\n")]);
    let mut store = InlineReviewStore::default();

    // Open the document and simulate an unsaved user draft edit before Agent touches it.
    let rel = agent_srv.workspace().resolve("notes.md").unwrap();
    let doc_id = agent_srv.workspace_mut().open_document(&rel).unwrap();
    {
        let doc = agent_srv.workspace_mut().document_mut(doc_id).unwrap();
        let rev = doc.revision();
        let user_tx = Transaction::new(vec![TextEdit::insert(
            BufferOffset::new(0),
            "DRAFT HEADER\n",
        )])
        .with_origin(TransactionOrigin::User)
        .with_undo_policy(UndoPolicy::Boundary);
        doc.commit(None, &user_tx, Some(rev), Timestamp::from_millis(10))
            .unwrap();
        assert!(doc.is_dirty());
    }

    // Agent edits in Review (`in_memory_only`) mode while user draft is still unsaved.
    let read = agent_srv
        .execute_command("agent", "doc_read", json!({ "path": "notes.md" }), None)
        .unwrap();
    let rev1 = read["revision"].as_u64().unwrap();
    agent_srv
        .execute_command(
            "agent",
            "doc_apply_edits",
            json!({
                "path": "notes.md",
                "expected_revision": rev1,
                "edits": [{"range": {"start": 22, "end": 27}, "replacement": "Agent body."}]
            }),
            Some(pica_agent::WriteMode::Review),
        )
        .unwrap();
    for c in agent_srv.take_agent_changes() {
        assert!(c.was_dirty_before);
        store.record_change(agent_srv.workspace_mut(), &c);
    }

    // User reverts Agent hunk: disk MUST NOT be overwritten with the unsaved "DRAFT HEADER"!
    store
        .revert_file(
            agent_srv.workspace_mut(),
            doc_id,
            Timestamp::from_millis(20),
        )
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).unwrap(),
        "# Title\n\nBody.\n",
        "reverting Agent edit must never silently write user's unsaved draft to disk"
    );
    assert!(agent_srv.workspace().document(doc_id).unwrap().is_dirty());
    assert_eq!(
        agent_srv
            .workspace()
            .document(doc_id)
            .unwrap()
            .text()
            .to_string(),
        "DRAFT HEADER\n# Title\n\nBody.\n"
    );

    // Save cleanly, apply another Review edit, mutate disk externally, and click Keep:
    // `take_save_errors()` must capture the `DiskChanged` conflict rather than swallowing it!
    agent_srv.workspace_mut().save_document(doc_id).unwrap();
    let read2 = agent_srv
        .execute_command("agent", "doc_read", json!({ "path": "notes.md" }), None)
        .unwrap();
    let rev2 = read2["revision"].as_u64().unwrap();
    agent_srv
        .execute_command(
            "agent",
            "doc_apply_edits",
            json!({
                "path": "notes.md",
                "expected_revision": rev2,
                "edits": [{"range": {"start": 0, "end": 12}, "replacement": "CLEAN HEADER"}]
            }),
            Some(pica_agent::WriteMode::Review),
        )
        .unwrap();
    for c in agent_srv.take_agent_changes() {
        assert!(!c.was_dirty_before);
        store.record_change(agent_srv.workspace_mut(), &c);
    }
    std::fs::write(dir.path().join("notes.md"), "EXTERNAL DISK EDIT\n").unwrap();
    assert_eq!(store.keep_file(agent_srv.workspace_mut(), doc_id), 1);
    let errs = store.take_save_errors();
    assert_eq!(errs.len(), 1);
    assert!(matches!(
        errs[0].1,
        pica_workspace::WorkspaceError::DiskChanged { .. }
    ));
}

#[test]
fn review_prev_next_scrolls_and_centers_offscreen_hunks_even_when_unfocused() {
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    // Tall virtualized document (> 64 top-level blocks) with offscreen targets
    // at middle (block ~45) and near the bottom (block ~85).
    let mut md = String::from("# Long Review Doc\n\n");
    for i in 1..=85 {
        if i == 42 {
            md.push_str("## Mid Target\n\nOriginal middle paragraph.\n\n## Middle Spacer\n\n");
        } else if i == 80 {
            md.push_str("## Bottom Target\n\nOriginal bottom paragraph.\n\n## Tail Spacer\n\n");
        } else {
            md.push_str(&format!(
                "Spacer paragraph #{i}: keeps review targets strictly offscreen below the initial viewport.\n\n"
            ));
        }
    }

    let mut rt = TestWorkbench::new()
        .with_file("long.md", &md)
        .enable_all_plugins()
        .open_markdown("long.md")
        .live()
        .boot_strict((1200.0, 720.0), false);
    let ws = rt.state.workspace.root().to_path_buf();

    // Explicitly blur editor so `EDITOR_CARET` is NOT mounted before clicking `↓`.
    rt.main_win_mut().editor_focused = false;
    rt.invalidate();
    rt.settle();
    assert!(
        rt.find(crate::view::EDITOR_CARET).is_none(),
        "precondition: editor starts unfocused with no mounted caret"
    );
    assert!(
        rt.main_win().editor_scroll_y.get() < 5.0,
        "precondition: viewport starts at top"
    );

    rt.update(|s, tx| {
        let rev0 = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_read",
            json!({"path": "long.md"}),
            Some("claude"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        let res1 = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_edit_section",
            json!({
                "path": "long.md",
                "expected_revision": rev0,
                "section_slug": "mid-target",
                "mode": "replace",
                "markdown": "Updated middle paragraph by Claude.",
            }),
            Some("Claude Code"),
            None,
            tx,
        )
        .unwrap();
        let rev1 = res1["revision"].as_u64().unwrap();
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_edit_section",
            json!({
                "path": "long.md",
                "expected_revision": rev1,
                "section_slug": "bottom-target",
                "mode": "replace",
                "markdown": "Updated bottom paragraph by Codex.",
            }),
            Some("Codex"),
            None,
            tx,
        )
        .unwrap();
    });
    rt.main_win_mut().editor_focused = false;
    rt.invalidate();
    rt.settle();
    assert_eq!(rt.state.app.inline_review.total_count(), 2);
    // Hunk #1 is active immediately so the counter matches the highlighted card (`1/2`),
    // and the first `↓` click advances directly to `2/2` (bottom hunk) even while unfocused.
    assert_eq!(
        rt.element("agent-inline-nav-counter").text.as_deref(),
        Some("1/2")
    );

    let scroll_rect = rt.element_rect("document-scroll");

    // Click `↓` #1: jumps & scrolls down to bottom hunk (2/2) even when unfocused.
    rt.click("agent-inline-next");
    for _ in 0..120 {
        if !rt.frame(1.0 / 60.0) {
            break;
        }
    }
    let y_bot = rt.main_win().editor_scroll_y.get();
    assert!(
        y_bot > 700.0,
        "clicking ↓ while unfocused must scroll viewport down to offscreen bottom hunk, got scroll_y={y_bot}"
    );
    assert_eq!(
        rt.element("agent-inline-nav-counter").text.as_deref(),
        Some("2/2")
    );
    let bot_card = rt
        .elements()
        .into_iter()
        .find(|e| {
            e.key
                .as_deref()
                .is_some_and(|k| k.starts_with("agent-hunk-card-"))
        })
        .expect("bottom hunk card must be mounted in viewport after ↓");
    assert!(
        bot_card.rect[1] + bot_card.rect[3] >= scroll_rect[1]
            && bot_card.rect[1] <= scroll_rect[1] + scroll_rect[3],
        "bottom hunk card must be visible inside document-scroll: card={:?}, vp={scroll_rect:?}",
        bot_card.rect
    );

    // Click `↑`: jumps back up to middle hunk (1/2) and mounts it inside the viewport.
    rt.click("agent-inline-prev");
    for _ in 0..120 {
        if !rt.frame(1.0 / 60.0) {
            break;
        }
    }
    let y_mid = rt.main_win().editor_scroll_y.get();
    assert!(
        y_mid > 400.0 && y_bot > y_mid + 300.0,
        "clicking ↑ must scroll back up to middle hunk: y_mid={y_mid}, y_bot={y_bot}"
    );
    assert_eq!(
        rt.element("agent-inline-nav-counter").text.as_deref(),
        Some("1/2")
    );

    // Click `↓` again: wraps back to bottom hunk (2/2).
    rt.click("agent-inline-next");
    for _ in 0..120 {
        if !rt.frame(1.0 / 60.0) {
            break;
        }
    }
    let y_again = rt.main_win().editor_scroll_y.get();
    assert!(
        (y_again - y_bot).abs() < 150.0,
        "clicking ↓ must return to bottom hunk: y_bot={y_bot}, y_again={y_again}"
    );
    assert_eq!(
        rt.element("agent-inline-nav-counter").text.as_deref(),
        Some("2/2")
    );
}

#[test]
fn open_editorial_review_highlights_only_inserted_words_and_eliminates_duplicate_rendering() {
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let initial = "# Editorial Diff\n\n我们支持高精度排版引擎。\n\n第二段末尾。\n";
    let mut rt = TestWorkbench::new()
        .with_file("diff.md", initial)
        .enable_all_plugins()
        .open_markdown("diff.md")
        .live()
        .boot_strict((1200.0, 760.0), false);
    let ws = rt.state.workspace.root().to_path_buf();

    let mut rev = 0u64;
    rt.update(|s, tx| {
        rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_read",
            json!({"path": "diff.md"}),
            Some("claude"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
    });
    let doc_id = rt.state.active_doc_id(MAIN_WINDOW_KEY).unwrap();
    let p1_old = "我们支持高精度排版引擎。";
    let p1_new = "我们支持高精度且零抖动排版引擎。";
    let p1_start = initial.find(p1_old).unwrap();
    let p2_end = initial.find("第二段末尾。").unwrap() + "第二段末尾。".len();
    rt.update(|s, tx| {
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_apply_edits",
            json!({
                "path": "diff.md",
                "expected_revision": rev,
                "edits": [
                    { "range": { "start": p1_start, "end": p1_start + p1_old.len() }, "replacement": p1_new },
                    { "range": { "start": p2_end, "end": p2_end }, "replacement": "新增尾巴" }
                ]
            }),
            Some("Claude Code"),
            None,
            tx,
        )
        .unwrap();
    });
    rt.settle();
    rt.click_settle("agent-inline-mode-inline");

    // Word/CJK-level inserted ranges must pinpoint ONLY "且零抖动" and "新增尾巴".
    let doc = rt.state.workspace.document(doc_id).unwrap();
    let snaps = rt.state.app.inline_review.snapshots_for_doc(doc_id, doc);
    let ins_ranges = rt.state.app.inline_review.inserted_buffer_ranges(&snaps);
    let ins_slices: Vec<String> = ins_ranges
        .iter()
        .map(|r| doc.text().slice(r.clone()).into_owned())
        .collect();
    assert_eq!(
        ins_slices,
        vec!["且零抖动".to_owned(), "新增尾巴".to_owned()]
    );

    let flash = rt
        .main_win()
        .sub
        .agent_decorations
        .snapshots_for_doc(doc_id, doc);
    assert!(!flash.is_empty());
    let current_revision = doc.revision().get();
    let visible = rt.state.app.inline_review.visible_highlights(
        doc_id,
        current_revision,
        &snaps,
        flash.clone(),
    );
    assert_eq!(
        visible, ins_ranges,
        "transient paragraph flash masked the exact inserted characters"
    );

    // Pure insertion hunks (zero deletions) must render ZERO `agent-hunk-diff-*` deletion strip!
    assert!(
        rt.keys_with_prefix("agent-hunk-diff-").is_empty(),
        "pure insertions must not mount an empty deleted-text strip"
    );

    // Clean mode returns zero inline word-highlight ranges while keeping framed review cards.
    rt.click_settle("agent-inline-mode-clean");
    assert!(
        rt.state
            .app
            .inline_review
            .inserted_buffer_ranges(&snaps)
            .is_empty()
    );
    assert!(
        rt.state
            .app
            .inline_review
            .visible_highlights(doc_id, current_revision, &snaps, flash)
            .is_empty()
    );
    assert!(!rt.has_key("agent-inline-mode-split"));
}

#[test]
fn multi_block_rendered_visual_diff_math_source_toggle_and_layout_audit() {
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let original_section = concat!(
        "### 2.2 策略梯度定理及其推导\n\n",
        "对贝尔曼期望方程 $v_\\pi(s) = \\sum_a \\pi(a\\mid s) q_\\pi(s,a)$ 求导。\n\n",
        "$$\n\\nabla_\\theta v_\\pi(s) = \\sum_a q_\\pi(s,a) \\nabla_\\theta \\pi(a\\mid s)\n$$\n\n",
        "| 变量 | 含义 |\n| --- | --- |\n| $s$ | 当前状态 |\n",
    );
    let updated_section = concat!(
        "### 2.2 策略梯度定理及其推导\n\n",
        "对动作价值方程 $q_\\pi(s,a) = r(s,a) + \\gamma \\sum_{s'} P(s'\\mid s,a) v_\\pi(s')$ 求导。\n\n",
        "$$\n\\nabla_\\theta v_\\pi(s) = \\sum_a q_\\pi(s,a) \\nabla_\\theta \\pi(a\\mid s) + \\sum_a \\pi(a\\mid s) \\nabla_\\theta q_\\pi(s,a)\n$$\n\n",
        "| 变量 | 含义 |\n| --- | --- |\n| $s$ | 马尔可夫状态 |\n",
    );

    let mut rt = TestWorkbench::new()
        .with_file("pg.md", original_section)
        .open_markdown("pg.md")
        .live()
        .boot((1280.0, 820.0), true);
    let ws = rt.state.workspace.root().to_path_buf();

    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_read",
            json!({ "path": "pg.md" }),
            Some("antigravity"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_apply_edits",
            json!({
                "path": "pg.md",
                "expected_revision": rev,
                "edits": [{
                    "range": { "start": 0, "end": original_section.len() },
                    "replacement": updated_section,
                }],
            }),
            Some("antigravity"),
            None,
            tx,
        )
        .unwrap();
    });
    crate::layout_audit::settle_math_and_layout(&mut rt);

    // Inline + Clean layout audit at wide (1280pt) and narrow (640pt).
    rt.click_settle("agent-inline-mode-inline");
    crate::layout_audit::settle_math_and_layout(&mut rt);
    crate::layout_audit::audit_runtime(&rt).assert_clean("visual-diff inline wide");
    rt.click_settle("agent-inline-mode-clean");
    crate::layout_audit::settle_math_and_layout(&mut rt);
    crate::layout_audit::audit_runtime(&rt).assert_clean("visual-diff clean wide");
    rt.set_viewport((640.0, 820.0), 1.0);
    crate::layout_audit::settle_math_and_layout(&mut rt);
    crate::layout_audit::audit_runtime(&rt).assert_clean("visual-diff clean narrow");
    rt.click_settle("agent-inline-mode-inline");
    crate::layout_audit::settle_math_and_layout(&mut rt);
    crate::layout_audit::audit_runtime(&rt).assert_clean("visual-diff inline narrow");
    rt.set_viewport((1280.0, 820.0), 1.0);
    crate::layout_audit::settle_math_and_layout(&mut rt);

    // Navigate to the display-math hunk and verify source/rendered toggle works cleanly.
    rt.click_settle("agent-inline-next");
    rt.click_settle("agent-inline-next");
    if let Some(toggle_key) = rt
        .keys_with_prefix("agent-hunk-view-toggle-")
        .into_iter()
        .next()
    {
        rt.click_settle(&toggle_key);
        rt.click_settle(&toggle_key);
    }
    assert!(rt.state.app.inline_review.total_count() >= 2);
}

#[test]
fn issue_585_unified_review_bar_change_list_focus_only_auto_advance_reading_and_human_takeover() {
    use crate::layout_audit::audit_runtime;
    use crate::state::{MAIN_WINDOW_KEY, WindowHost as _};
    use crate::test_support::TestWorkbench;
    use pica_editor::ProjectionPolicy;

    let doc_a = "# Guide\n\n第一段用于验证轻度修改的文中修订效果，保持原始语序与排版。\n\n第二段完全不同的旧文案将被整段重写为全新的架构说明内容。\n";
    let doc_b = "# Notes\n\n另一份文档里的待审段落内容。\n";

    let mut rt = TestWorkbench::new()
        .with_files(&[("a.md", doc_a), ("b.md", doc_b)])
        .open_markdown("a.md")
        .live()
        .boot((1280.0, 820.0), false);

    // 1. Light prose edit + heavy rewrite on a.md, plus 1 edit on b.md.
    rt.apply_agent_inline_edits(
        "claude",
        &[
            ("a.md", "文中修订效果", "智能文中修订效果"),
            (
                "a.md",
                "第二段完全不同的旧文案将被整段重写为全新的架构说明内容。",
                "彻底重写后的架构总结：单行审阅条、零卡片边框与跨文件自动推进全部就位。",
            ),
            ("b.md", "待审段落内容", "已润色段落内容"),
        ],
    );
    rt.settle();

    // Focus-only controls: 2 hunks on a.md, ONLY the active hunk shows action buttons!
    assert_eq!(rt.state.app.inline_review.total_count(), 3);
    assert!(!rt.has_key("agent-inline-keep-all"));
    assert!(!rt.has_key("agent-inline-revert-all"));
    let action_rows = rt.keys_with_prefix("agent-hunk-actions-");
    assert_eq!(
        action_rows.len(),
        1,
        "only the active focused hunk should show action controls, got {action_rows:?}"
    );
    audit_runtime(&rt).assert_clean("issue-585-editorial-light-and-heavy");

    // 2. Clicking pill left trigger (`agent-review-changes-trigger`) opens the unified
    //    bottom `Agent Review` drawer directly (zero 360px popover)!
    rt.click_settle("agent-review-changes-trigger");
    assert!(rt.has_key("problems-drawer"));
    assert!(rt.has_key("bottom-dock-review-change-file-0"));
    assert!(rt.has_key("bottom-dock-review-change-file-1"));
    assert!(rt.has_key("bottom-dock-keep-all"));
    assert!(rt.has_key("bottom-dock-revert-all"));
    audit_runtime(&rt).assert_clean("issue-585-change-list-bottom-drawer");

    // Jump to b.md directly from the bottom Agent Review drawer, then close drawer.
    rt.click_settle("bottom-dock-review-change-file-1");
    rt.click_settle("problems-drawer-close");
    let active_path = rt
        .state
        .active_doc_id(MAIN_WINDOW_KEY)
        .and_then(|id| rt.state.workspace.document_path(id))
        .map(|p| p.as_str().to_owned());
    assert_eq!(active_path.as_deref(), Some("b.md"));

    // 3. Reading-mode decision: switch b.md to Reading projection, then click Discard ->
    //    MUST revert b.md AND auto-advance back to a.md!
    rt.update(|s, _| {
        s.route(MAIN_WINDOW_KEY, |w| {
            w.set_projection(ProjectionPolicy::Reading);
        });
    });
    rt.settle();
    let revert_b = rt
        .keys_with_prefix("agent-hunk-revert-")
        .into_iter()
        .next()
        .expect("discard button must stay enabled in Reading projection");
    rt.click_settle(&revert_b);
    assert_eq!(
        rt.state.app.inline_review.total_count(),
        2,
        "Discard in Reading mode must NOT be silently ignored"
    );
    let b_id = rt
        .state
        .workspace
        .find_open(&rt.state.workspace.resolve("b.md").unwrap())
        .unwrap();
    assert!(
        rt.state
            .workspace
            .document(b_id)
            .unwrap()
            .text()
            .to_string()
            .contains("待审段落内容"),
        "discarded hunk in Reading mode must restore original text"
    );
    let jumped_back = rt
        .state
        .active_doc_id(MAIN_WINDOW_KEY)
        .and_then(|id| rt.state.workspace.document_path(id))
        .map(|p| p.as_str().to_owned());
    assert_eq!(jumped_back.as_deref(), Some("a.md"));

    // 4. Heavy rewrite Compare toggle (`agent-hunk-compare-toggle-*`) in Inline & Clean modes.
    rt.click_settle("agent-inline-mode-inline");
    rt.click_settle("agent-inline-next");
    let cmp_key = rt
        .keys_with_prefix("agent-hunk-compare-toggle-")
        .into_iter()
        .next()
        .expect("Compare original toggle on focused hunk");
    rt.click_settle(&cmp_key);
    audit_runtime(&rt).assert_clean("issue-585-compare-original-expanded");
    rt.click_settle("agent-inline-mode-clean");
    assert!(
        !rt.keys_with_prefix("agent-hunk-actions-").is_empty(),
        "Clean framed review keeps per-hunk controls on the active framed block"
    );
    audit_runtime(&rt).assert_clean("issue-585-clean-preview");
    rt.click_settle("agent-inline-mode-inline");

    // 5. Human-edit takeover: typing directly inside hunk #1 converges ONLY hunk #1.
    let a_id = rt.state.active_doc_id(MAIN_WINDOW_KEY).unwrap();
    rt.update(|s, _| {
        let (h1_start, rev) = {
            let doc = s.workspace.document(a_id).unwrap();
            let snaps = s.app.inline_review.snapshots_for_doc(a_id, doc);
            assert_eq!(snaps.len(), 2);
            (snaps[0].range.start, doc.revision())
        };
        s.route(MAIN_WINDOW_KEY, |w| {
            w.select_buffer_range(h1_start..h1_start, false);
        });
        let pid = s
            .windows
            .get(MAIN_WINDOW_KEY)
            .and_then(|w| w.active_pane_id(a_id));
        let edit_tx = Transaction::new(vec![TextEdit::insert(h1_start, "人工微调")])
            .with_origin(TransactionOrigin::User)
            .with_undo_policy(UndoPolicy::Boundary);
        let doc_mut = s.workspace.document_mut(a_id).unwrap();
        doc_mut
            .commit(pid, &edit_tx, Some(rev), Timestamp::from_millis(99))
            .unwrap();
        s.app
            .inline_review
            .note_user_edit_in_pane(a_id, s.workspace.document_mut(a_id), pid);
    });
    rt.settle();
    assert_eq!(
        rt.state.app.inline_review.total_count(),
        1,
        "editing inside hunk #1 must converge ONLY hunk #1 and keep hunk #2 pending"
    );

    // 6. Keyboard flow: Alt+Enter accepts the remaining hunk and dismisses the review bar!
    rt.update(|s, tx| {
        assert!(
            crate::workbench_host::inline_review_decide_active_and_advance(
                s,
                MAIN_WINDOW_KEY,
                true,
                tx,
            )
        );
    });
    rt.settle();
    assert_eq!(rt.state.app.inline_review.total_count(), 0);
    assert!(!rt.has_key("agent-inline-review-bar"));
}

#[test]
fn a_five_byte_time_edit_keeps_the_table_in_review_mode() {
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let before = "# 渡口\n\n| 船次 | 抵达 |\n| --- | --- |\n| 早班 | 06:15 |\n| 午班 | 12:15 |\n\n保留船票。\n";
    let start = before.find("06:15").unwrap();
    let mut rt = TestWorkbench::new()
        .with_file("time.md", before)
        .open_markdown("time.md")
        .live()
        .boot_strict((1200., 760.), false);
    let root = rt.state.workspace.root().to_path_buf();
    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_read",
            json!({"path": "time.md"}),
            Some("Pica Demo"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_apply_edits",
            json!({
                "path": "time.md", "expected_revision": rev,
                "edits": [{"range": {"start": start, "end": start + 5}, "replacement": "06:20"}]
            }),
            Some("Pica Demo"),
            None,
            tx,
        )
        .unwrap();
    });
    rt.settle();
    rt.click_settle("agent-inline-mode-inline");
    assert!(rt.has_text("06:15 → 06:20") && rt.has_text("12:15"));
    assert!(!rt.has_text(&crate::i18n::tr("review.heavy_rewrite_note")));
    assert_eq!(fs::read_to_string(root.join("time.md")).unwrap(), before);
    let after = before.replace("06:15", "06:20");
    assert_eq!(rt.active_text(), after);
    let toggle = rt.keys_with_prefix("agent-hunk-view-toggle-")[0].clone();
    rt.click_settle(&toggle);
    assert!(!rt.has_text("06:15 → 06:20"));
    rt.click_settle(&toggle);
    assert!(rt.has_text("06:15 → 06:20"));
    let keep = rt.keys_with_prefix("agent-hunk-keep-")[0].clone();
    rt.click_settle(&keep);
    assert_eq!(rt.active_text(), after);
    assert!(rt.state.undo());
    assert_eq!(rt.active_text(), before);
}

#[test]
fn floating_review_dock_causes_zero_top_shift_and_hold_original_peeks_pre_agent_prose() {
    use crate::layout_audit::audit_runtime;
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let before = "# Notes\n\nOriginal crisp paragraph before agent edits.\n";
    let mut rt = TestWorkbench::new()
        .with_file("note.md", before)
        .open_markdown("note.md")
        .live()
        .boot_strict((1200.0, 760.0), false);

    let editor_y_before = rt.element(crate::view::EDITOR_KEY).rect[1];
    assert!(!rt.has_key("agent-inline-review-bar"));

    let root = rt.state.workspace.root().to_path_buf();
    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_read",
            json!({"path": "note.md"}),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        let start = before.find("Original").unwrap();
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_apply_edits",
            json!({
                "path": "note.md",
                "expected_revision": rev,
                "edits": [{
                    "range": {"start": start, "end": start + "Original crisp paragraph before agent edits.".len()},
                    "replacement": "Revised clear paragraph after agent edits."
                }]
            }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap();
    });
    rt.settle();

    // 1. Floating bottom-centered review pill causes ZERO top shift on the document editor.
    let editor_y_after = rt.element(crate::view::EDITOR_KEY).rect[1];
    assert!(
        (editor_y_after - editor_y_before).abs() < 0.5,
        "editor top shifted from {editor_y_before} to {editor_y_after} when review dock mounted"
    );
    let bar_bounds = rt.element("agent-inline-review-bar").rect;
    assert!(
        bar_bounds[1] > 600.0,
        "review dock should float near the bottom of the document pane, got y={}",
        bar_bounds[1]
    );
    assert!(rt.has_key("agent-inline-hold-original"));
    assert!(!rt.has_key("agent-inline-keep-current"));
    assert!(!rt.has_key("agent-inline-revert-current"));
    assert!(!rt.keys_with_prefix("agent-hunk-keep-").is_empty());
    assert!(!rt.keys_with_prefix("agent-hunk-revert-").is_empty());
    assert!(rt.has_text("Revised clear paragraph"));
    audit_runtime(&rt).assert_clean("floating-review-dock-inline");

    // 2. Holding `agent-inline-hold-original` temporarily shows clean pre-Agent prose.
    let hold_target = rt.element("agent-inline-hold-original").target;
    let hx = hold_target[0] + hold_target[2] * 0.5;
    let hy = hold_target[1] + hold_target[3] * 0.5;
    rt.pointer_down(hx, hy);
    rt.settle();
    assert!(rt.state.app.inline_review.is_peeking_original());
    assert!(rt.has_text("Original crisp paragraph before agent edits."));
    assert!(!rt.has_text("Revised clear paragraph"));

    rt.pointer_up(hx, hy);
    rt.settle();
    assert!(!rt.state.app.inline_review.is_peeking_original());
    assert!(rt.has_text("Revised clear paragraph"));

    // 3. Unified status-bar Bottom Dock button opens the Bottom Workbench Dock
    //    directly on the Agent Review tab with the 3-tier mode switcher.
    rt.click_settle(crate::status_chrome::STATUS_BOTTOM_DOCK_KEY);
    assert!(rt.has_key("problems-drawer"));
    assert!(rt.has_key("agent-perm-readonly"));
    assert!(rt.has_key("agent-perm-review"));
    assert!(rt.has_key("agent-perm-auto"));
    assert!(rt.has_key("bottom-dock-review-change-file-0"));
    audit_runtime(&rt).assert_clean("unified-agent-center-bottom-dock");
}

#[test]
fn multi_block_insertion_splits_into_granular_hunks_and_bottom_dock_resizes_and_switches_tabs() {
    use crate::layout_audit::audit_runtime;
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let before = "# Intro\n\nExisting paragraph.\n";
    let mut rt = TestWorkbench::new()
        .unwatched()
        .with_file("granular.md", before)
        .enable_all_plugins()
        .open_markdown("granular.md")
        .live()
        .boot_strict((1280.0, 820.0), true);
    let root = rt.state.workspace.root().to_path_buf();
    let insertion = "\nAdded paragraph one.\n\n| Col A | Col B |\n| --- | --- |\n| 1 | 2 |\n\nAdded paragraph two.\n";

    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_read",
            json!({"path": "granular.md"}),
            Some("pica-cli"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_apply_edits",
            json!({
                "path": "granular.md",
                "expected_revision": rev,
                "edits": [{"range": {"start": before.len(), "end": before.len()}, "replacement": insertion}]
            }),
            Some("pica-cli"),
            None,
            tx,
        )
        .unwrap();
    });
    rt.settle();

    // 1. Multi-block pure insertion splits cleanly into 3 independent hunks.
    //    Floating pill omits batch/current buttons when > 1 change; per-hunk controls live on active hunk card!
    assert_eq!(rt.state.app.inline_review.total_count(), 3);
    assert!(!rt.has_key("agent-inline-keep-all"));
    assert!(!rt.has_key("agent-inline-revert-all"));
    assert!(!rt.has_key("agent-inline-keep-current"));

    // Accept hunk #1 via its hunk button, discard hunk #2 (table), leaving hunk #3 pending.
    let keep_h1 = rt.keys_with_prefix("agent-hunk-keep-")[0].clone();
    rt.click_settle(&keep_h1);
    assert_eq!(rt.state.app.inline_review.total_count(), 2);
    let revert_h2 = rt.keys_with_prefix("agent-hunk-revert-")[0].clone();
    rt.click_settle(&revert_h2);
    assert_eq!(rt.state.app.inline_review.total_count(), 1);
    // Single change remaining -> per-hunk `放弃 / 采纳` stay consistently on the active card
    // (never jumping to the floating pill!).
    assert!(!rt.has_key("agent-inline-revert-current"));
    assert!(!rt.has_key("agent-inline-keep-current"));
    assert!(!rt.keys_with_prefix("agent-hunk-keep-").is_empty());
    assert!(!rt.keys_with_prefix("agent-hunk-revert-").is_empty());
    let body_now = rt.active_text();
    assert!(body_now.contains("Added paragraph one."));
    assert!(!body_now.contains("| Col A | Col B |"));
    assert!(body_now.contains("Added paragraph two."));

    // 2. Unified 2-tab bottom dock opens, switches tabs, expands/restores, and resizes cleanly.
    rt.click_settle(crate::status_chrome::STATUS_BOTTOM_DOCK_KEY);
    assert!(rt.has_key("problems-drawer"));
    let h_default = rt.element_rect("problems-drawer")[3];
    rt.click_settle("bottom-dock-expand");
    let h_expanded = rt.element_rect("problems-drawer")[3];
    assert!(
        h_expanded > h_default + 40.0,
        "expand must increase dock height: default={h_default}, expanded={h_expanded}"
    );
    rt.click_settle("bottom-dock-expand");
    let h_restored = rt.element_rect("problems-drawer")[3];
    assert!((h_restored - h_default).abs() < 2.0);

    // Drag vertical resize handle upward to grow the dock.
    let handle = rt.element_rect("bottom-dock-resize-handle");
    let hx = handle[0] + handle[2] * 0.5;
    let hy = handle[1] + handle[3] * 0.5;
    rt.pointer_down(hx, hy);
    rt.pointer_move(hx, hy - 80.0);
    rt.pointer_up(hx, hy - 80.0);
    rt.settle();
    let h_dragged = rt.element_rect("problems-drawer")[3];
    assert!(
        h_dragged > h_default + 50.0,
        "dragging handle up must grow dock: default={h_default}, dragged={h_dragged}"
    );

    // Switch between both dock tabs cleanly (Problems | Agent Review) + 1-click status-bar popover switching.
    rt.click_settle("bottom-dock-tab-problems");
    assert!(rt.has_key(crate::problems::PROBLEMS_PAGE_KEY));
    assert!(!rt.has_key("bottom-dock-tab-activity"));
    rt.click_settle("bottom-dock-tab-review");
    assert!(rt.has_key("agent-perm-review"));
    rt.click_settle("projection-control");
    assert!(rt.has_key("projection-menu"));
    rt.click_settle("status-word-count");
    assert!(rt.has_key("stats-popover"));
    assert!(!rt.has_key("projection-menu"));
    rt.click_settle("projection-control");
    assert!(rt.has_key("projection-menu"));
    assert!(!rt.has_key("stats-popover"));
    audit_runtime(&rt).assert_clean("unified-2-tab-dock-and-1-click-status-bar");
}

#[test]
fn multi_block_section_replace_splits_into_per_block_hunks_and_reverts_losslessly() {
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let original = concat!(
        "# MCTS\n\n",
        "## Example\n\n",
        "Unvisited actions must be expanded first.\n\n",
        "## Notes\n\n",
        "Tail paragraph stays untouched.\n",
    );
    let mut rt = TestWorkbench::new()
        .with_file("mcts.md", original)
        .open_markdown("mcts.md")
        .live()
        .boot_strict((1280.0, 820.0), false);
    let ws = rt.state.workspace.root().to_path_buf();

    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_read",
            json!({"path": "mcts.md"}),
            Some("pica-cli"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        let replacement = concat!(
            "Unvisited actions ($N(s,a)=0$) must be expanded first.\n\n",
            "Worked example comparing action A and action B:\n\n",
            "| Action | Mean | Visits |\n| --- | --- | --- |\n| A | 0.70 | 90 |\n| B | 0.50 | 10 |\n\n",
            "Therefore UCT chooses action B on this round.",
        );
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_edit_section",
            json!({
                "path": "mcts.md",
                "expected_revision": rev,
                "section_slug": "example",
                "mode": "replace",
                "markdown": replacement,
            }),
            Some("pica-cli"),
            None,
            tx,
        )
        .unwrap();
    });
    rt.settle();

    // 1 modified paragraph + 3 newly added blocks = 4 independent hunks!
    assert_eq!(
        rt.state.app.inline_review.total_count(),
        4,
        "section replace modifying 1 block and inserting 3 blocks must split into 4 granular hunks"
    );
    // Starts active at 1/4 (modified para); two `↓` clicks step to 2/4 (intro para) -> 3/4 (table).
    assert_eq!(
        rt.element("agent-inline-nav-counter").text.as_deref(),
        Some("1/4")
    );
    rt.click_settle("agent-inline-next"); // 2/4 (intro para)
    rt.click_settle("agent-inline-next"); // 3/4 (table)
    let revert_table = rt.keys_with_prefix("agent-hunk-revert-")[0].clone();
    rt.click_settle(&revert_table);
    let mid = rt.active_text();
    assert!(mid.contains("Unvisited actions ($N(s,a)=0$)"));
    assert!(mid.contains("Worked example comparing action A"));
    assert!(!mid.contains("| Action | Mean | Visits |"));
    assert!(mid.contains("Therefore UCT chooses action B"));
    assert_eq!(rt.state.app.inline_review.total_count(), 3);

    // Open bottom drawer via pill trigger and click global Discard All -> exact original bytes restored!
    rt.click_settle("agent-review-changes-trigger");
    rt.click_settle("bottom-dock-revert-all");
    assert_eq!(rt.active_text(), original);
    assert_eq!(rt.state.app.inline_review.total_count(), 0);
}

#[test]
fn review_mode_stages_file_ops_for_bottom_drawer_approval_and_auto_mode_saves_without_queue() {
    use crate::layout_audit::audit_runtime;
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let mut rt = TestWorkbench::new()
        .with_file("guide.md", "# Guide\n\nInitial body.\n")
        .open_markdown("guide.md")
        .live()
        .boot_strict((1200.0, 780.0), false);
    let ws = rt.state.workspace.root().to_path_buf();

    // 1. Default `review` mode stages `doc_create` and `doc_rename` without touching disk yet.
    let mut create_id = 0u64;
    let mut rename_id = 0u64;
    rt.update(|s, tx| {
        let created = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_create",
            json!({ "path": "notes/new.md", "content": "# New\n\nHello.\n" }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap();
        assert_eq!(created["status"], "pending_review");
        create_id = created["proposal_id"].as_u64().unwrap();

        let renamed = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_rename",
            json!({ "from_path": "guide.md", "to_path": "handbook.md" }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap();
        assert_eq!(renamed["status"], "pending_review");
        rename_id = renamed["proposal_id"].as_u64().unwrap();
    });
    rt.settle();
    assert!(!ws.join("notes/new.md").exists());
    assert!(ws.join("guide.md").exists());
    assert!(rt.has_key("agent-inline-review-bar"));

    // Open bottom Agent Review drawer via pill trigger -> both staged file ops appear cleanly.
    rt.click_settle("agent-review-changes-trigger");
    assert!(rt.has_key(&format!("bottom-dock-proposal-{create_id}")));
    assert!(rt.has_key(&format!("bottom-dock-proposal-{rename_id}")));
    audit_runtime(&rt).assert_clean("review-mode-staged-file-ops");

    // Reject rename, allow create -> disk reflects exact decisions and review bar disappears!
    rt.click_settle(&format!("bottom-dock-proposal-reject-{rename_id}"));
    assert!(ws.join("guide.md").exists());
    assert!(!ws.join("handbook.md").exists());
    rt.click_settle(&format!("bottom-dock-proposal-accept-{create_id}"));
    assert!(ws.join("notes/new.md").exists());
    assert_eq!(rt.state.workspace.agent().proposals().count(), 0);
    assert!(!rt.has_key("agent-inline-review-bar"));

    // 2. Switch to `auto` mode via bottom drawer switcher -> edits and creates apply & save
    //    immediately with ZERO review queue and ZERO review bar!
    rt.click_settle("agent-perm-auto");
    assert_eq!(
        rt.state.applied_settings(MAIN_WINDOW_KEY).agent.write_mode,
        AgentWriteMode::Auto
    );
    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_read",
            json!({ "path": "guide.md" }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        let edit_res = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_apply_edits",
            json!({
                "path": "guide.md",
                "expected_revision": rev,
                "edits": [{ "range": { "start": 9, "end": 22 }, "replacement": "Auto applied." }]
            }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap();
        assert_eq!(edit_res["status"], "applied");
        let create_res = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(ws.as_path()),
            "doc_create",
            json!({ "path": "auto.md", "content": "# Auto\n" }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap();
        assert_eq!(create_res["status"], "applied");
    });
    assert!(rt.settle_until(3_000, 2, |rt| {
        fs::read_to_string(rt.state.workspace.root().join("guide.md"))
            .map(|s| s.contains("Auto applied."))
            .unwrap_or(false)
    }));
    assert!(ws.join("auto.md").exists());
    assert_eq!(rt.state.app.inline_review.total_count(), 0);
    assert_eq!(rt.state.workspace.agent().proposals().count(), 0);
    assert!(!rt.has_key("agent-inline-review-bar"));
}

#[test]
fn bottom_review_drawer_works_in_single_file_session_without_problems_tab() {
    use crate::layout_audit::audit_runtime;
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;

    let mut rt = TestWorkbench::new()
        .with_file("solo.md", "# Solo\n\nSingle file note.\n")
        .open_markdown("solo.md")
        .live()
        .boot_strict((1080.0, 720.0), false);
    rt.main_win_mut().sub.session_mode = crate::workbench_host::WindowSessionMode::SingleFile {
        file_rel: "solo.md".to_owned(),
    };
    rt.invalidate();
    rt.settle();

    rt.click_settle(crate::status_chrome::STATUS_AGENT_KEY);
    assert!(rt.has_key("problems-drawer"));
    assert!(!rt.has_key("bottom-dock-tab-problems"));
    assert!(rt.has_key("bottom-dock-tab-review"));
    assert!(rt.has_key("agent-perm-readonly"));
    assert!(rt.has_key("agent-perm-review"));
    assert!(rt.has_key("agent-perm-auto"));
    audit_runtime(&rt).assert_clean("single-file-bottom-review-drawer");

    rt.click_settle("agent-perm-readonly");
    assert_eq!(
        rt.state.applied_settings(MAIN_WINDOW_KEY).agent.write_mode,
        AgentWriteMode::ReadOnly
    );
    rt.click_settle("agent-perm-review");
    assert_eq!(
        rt.state.applied_settings(MAIN_WINDOW_KEY).agent.write_mode,
        AgentWriteMode::Review
    );
}

#[test]
fn p0_save_autosave_and_close_guards_never_silently_persist_pending_agent_edits() {
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::{
        PendingDirtyAction, UnsavedContent, handle_cli_command, request_dirty_guarded_action,
    };

    let original = "# Guarded\n\nFirst paragraph.\n\nSecond paragraph.\n";
    let mut rt = TestWorkbench::new()
        .with_file("guarded.md", original)
        .open_markdown("guarded.md")
        .live()
        .boot_strict((1200.0, 760.0), false);
    let root = rt.state.workspace.root().to_path_buf();
    let doc_id = rt.active_doc();
    let start = original.find("First paragraph.").unwrap();

    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_read",
            json!({"path": "guarded.md"}),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_apply_edits",
            json!({
                "path": "guarded.md",
                "expected_revision": rev,
                "edits": [{"range": {"start": start, "end": start + "First paragraph.".len()}, "replacement": "Revised first paragraph."}]
            }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap();
    });
    rt.settle();

    // 1. Status bar shows PendingReview (NOT misleading Unsaved), and Cmd+S is blocked with toast.
    assert!(rt.has_text(&crate::i18n::tr_fmt!("save_state.pending_review", count => 1)));
    rt.update(|s, tx| {
        crate::workbench_host::save_active_document_with_feedback(s, MAIN_WINDOW_KEY, tx);
    });
    rt.settle();
    assert_eq!(
        fs::read_to_string(root.join("guarded.md")).unwrap(),
        original
    );
    assert!(rt.main_win().sub.toasts.latest().is_some());

    // Backup and sync must not implicitly accept a pending edit during their save-all step.
    for command in [
        crate::commands::CommandId::BackupNow,
        crate::commands::CommandId::SyncNow,
    ] {
        rt.with_tx(|s, tx| {
            crate::workbench_chrome::actions::run(s, MAIN_WINDOW_KEY, command, tx);
        });
        rt.settle();
        assert_eq!(
            fs::read_to_string(root.join("guarded.md")).unwrap(),
            original
        );
        assert!(rt.state.app.inline_review.has_pending_for(doc_id));
        assert!(rt.main_win().sub.sync_panel.snapshots().is_empty());
    }

    // 2. Typing in another paragraph does NOT arm AfterDelay autosave while the Agent hunk is pending.
    rt.place_caret(rt.active_text().len());
    rt.press_key(rune::Key::Text("!".into()));
    rt.settle();
    assert!(
        !rt.main_win().sub.autosave.has_pending(doc_id),
        "autosave must remain paused while unreviewed Agent hunks exist on the document"
    );
    assert_eq!(
        fs::read_to_string(root.join("guarded.md")).unwrap(),
        original
    );

    // 3. Switching write mode while pending items exist emits an info toast clarifying scope.
    rt.update(|s, tx| {
        crate::workbench_host::set_agent_write_mode(s, MAIN_WINDOW_KEY, AgentWriteMode::Auto, tx);
    });
    rt.settle();
    assert!(
        rt.main_win()
            .sub
            .toasts
            .latest()
            .is_some_and(|t| t.title.contains("1"))
    );

    // 4. Closing tab under default AfterDelay autosave NEVER silently saves; opens PendingAgentReview prompt.
    let mut closed = true;
    rt.update(|s, tx| {
        closed = request_dirty_guarded_action(
            s,
            MAIN_WINDOW_KEY,
            PendingDirtyAction::CloseDocument(doc_id),
            tx,
        );
    });
    assert!(!closed);
    rt.settle();
    crate::layout_audit::audit_runtime(&rt).assert_clean("p0-pending-review-close-guard");
    assert_eq!(
        fs::read_to_string(root.join("guarded.md")).unwrap(),
        original
    );
    assert!(matches!(
        rt.main_win()
            .sub
            .unsaved_prompt
            .as_ref()
            .map(|p| &p.content),
        Some(UnsavedContent::PendingAgentReview {
            hunk_count: 1,
            file_op_count: 0,
            ..
        })
    ));

    // Choosing "Review" dismisses the modal and opens the bottom Agent Review drawer.
    rt.click_settle("unsaved-prompt-save");
    assert!(rt.main_win().sub.unsaved_prompt.is_none());
    assert!(rt.has_key("problems-drawer"));
    assert_eq!(
        fs::read_to_string(root.join("guarded.md")).unwrap(),
        original
    );

    // Re-trigger close and choose "Discard all & close" -> reverts the Agent edit while
    // preserving the user's own manual edit (`!`) — unreviewed Agent text NEVER reaches disk!
    rt.update(|s, tx| {
        request_dirty_guarded_action(
            s,
            MAIN_WINDOW_KEY,
            PendingDirtyAction::CloseDocument(doc_id),
            tx,
        );
    });
    rt.settle();
    rt.click_settle("unsaved-prompt-dont-save");
    assert_eq!(rt.state.app.inline_review.total_count(), 0);
    let on_disk = fs::read_to_string(root.join("guarded.md")).unwrap();
    assert!(!on_disk.contains("Revised first paragraph."));
    assert_eq!(on_disk, format!("{original}!"));
}

#[test]
fn p1_clean_mode_compare_and_source_toggle_and_readonly_keyboard_review() {
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let original = "# Table\n\n| Key | Val |\n| --- | --- |\n| A | old |\n";
    let start = original.find("old").unwrap();
    let mut rt = TestWorkbench::new()
        .with_file("table.md", original)
        .open_markdown("table.md")
        .live()
        .boot_strict((1200.0, 760.0), false);
    let root = rt.state.workspace.root().to_path_buf();

    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_read",
            json!({"path": "table.md"}),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_apply_edits",
            json!({
                "path": "table.md",
                "expected_revision": rev,
                "edits": [{"range": {"start": start, "end": start + 3}, "replacement": "new"}]
            }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap();
    });
    rt.settle();

    // Default Clean mode: no dead `Source` toggle until `Compare original` is expanded.
    assert!(rt.keys_with_prefix("agent-hunk-view-toggle-").is_empty());
    let cmp = rt.keys_with_prefix("agent-hunk-compare-toggle-")[0].clone();
    rt.click_settle(&cmp);
    // Expanding comparison in Clean mode shows the Before strip AND unlocks the working Source toggle.
    assert!(rt.has_text(&crate::i18n::tr("review.inline_before_label")));
    crate::layout_audit::audit_runtime(&rt).assert_clean("p1-clean-mode-compare-expanded");
    let src = rt.keys_with_prefix("agent-hunk-view-toggle-")[0].clone();
    rt.click_settle(&src);
    assert!(rt.has_text(&crate::i18n::tr("review.view_rendered")));
    crate::layout_audit::audit_runtime(&rt).assert_clean("p1-clean-mode-compare-source");

    // Switch active document to ReadOnly projection: Alt+Enter still accepts the active hunk!
    rt.update(|s, tx| {
        let _ = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "ui_projection",
            json!({"mode": "read_only"}),
            Some("pica-cli"),
            None,
            tx,
        );
    });
    rt.settle();
    let mut alt_enter = rune::KeyEvent::from(rune::Key::Enter);
    alt_enter.mods.alt = true;
    rt.press(alt_enter);
    rt.settle();
    assert_eq!(rt.state.app.inline_review.total_count(), 0);
    assert!(
        fs::read_to_string(root.join("table.md"))
            .unwrap()
            .contains("| A | new |")
    );
}

#[test]
fn p1_file_op_handoff_opens_drawer_hides_floating_pill_and_previews_create_and_rename() {
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use crate::workbench_host::handle_cli_command;

    let mut rt = TestWorkbench::new()
        .with_files(&[
            ("guide.md", "# Guide\n\nOriginal line.\n"),
            ("index.md", "See [Guide](guide.md).\n"),
        ])
        .open_markdown("guide.md")
        .live()
        .boot_strict((1200.0, 780.0), false);
    let root = rt.state.workspace.root().to_path_buf();

    let mut create_id = 0u64;
    let mut rename_id = 0u64;
    rt.update(|s, tx| {
        let rev = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_read",
            json!({"path": "guide.md"}),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
        handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_apply_edits",
            json!({
                "path": "guide.md",
                "expected_revision": rev,
                "edits": [{"range": {"start": 9, "end": 23}, "replacement": "Updated line."}]
            }),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap();
        create_id = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_create",
            json!({"path": "notes/created.md", "content": "# Created Note\n\nPreview body text.\n"}),
            Some("claude-code"),
            None,
            tx,
        )
        .unwrap()["proposal_id"]
            .as_u64()
            .unwrap();
        rename_id = handle_cli_command(
            s,
            MAIN_WINDOW_KEY,
            Some(&root),
            "doc_rename",
            json!({"from_path": "guide.md", "to_path": "guide-v2.md", "update_links": true}),
            Some("codex"),
            None,
            tx,
        )
        .unwrap()["proposal_id"]
            .as_u64()
            .unwrap();
    });
    rt.settle();

    // Floating bar is visible while drawer is closed, and accepts the lone text hunk via its card.
    assert!(rt.has_key("agent-inline-review-bar"));
    assert!(!rt.has_key("agent-inline-nav-counter")); // 1 text hunk -> `Locate` chip, NOT `1/3`!
    let keep_h1 = rt.keys_with_prefix("agent-hunk-keep-")[0].clone();
    rt.click_settle(&keep_h1);

    // Accepting the last text hunk automatically opens the bottom Agent Review drawer and hides the floating pill!
    assert_eq!(rt.state.app.inline_review.total_count(), 0);
    assert!(rt.has_key("problems-drawer"));
    assert!(!rt.has_key("agent-inline-review-bar"));

    // Create proposal offers expandable content preview + rendered/source toggle!
    rt.click_settle(&format!("bottom-dock-proposal-preview-{create_id}"));
    assert!(rt.has_key(&format!("bottom-dock-proposal-preview-card-{create_id}")));
    assert!(rt.has_text("Preview body text."));
    crate::layout_audit::audit_runtime(&rt).assert_clean("p1-proposal-create-preview-rendered");
    rt.click_settle(&format!("bottom-dock-proposal-source-{create_id}"));
    assert!(rt.has_text("# Created Note"));
    crate::layout_audit::audit_runtime(&rt).assert_clean("p1-proposal-create-preview-source");

    // Rename proposal shows backlink update count and has clickable jump button.
    assert!(rt.has_key(&format!("bottom-dock-proposal-jump-{rename_id}")));
    assert!(rt.has_text(&crate::i18n::tr_fmt!("review.file_op_rename_refs", count => 1)));
}
