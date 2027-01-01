//! Write modes (`read-only`, `review`, `auto`) and pending file operation approvals (#730).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::common::{Fixture, fixture};
use pica_agent::{AgentError, ProposalAction, ProposalOutcome, WriteMode};
use serde_json::{Value, json};

fn write_calls() -> Vec<(&'static str, Value)> {
    vec![
        (
            "doc_apply_edits",
            json!({ "path": "a.md", "expected_revision": 1,
                    "edits": [{ "range": { "start": 0, "end": 1 }, "replacement": "X" }] }),
        ),
        ("doc_create", json!({ "path": "new.md", "content": "hi" })),
        (
            "doc_rename",
            json!({ "from_path": "a.md", "to_path": "b.md" }),
        ),
    ]
}

fn root_listing(f: &Fixture) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(&f.root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn read_only_rejects_every_write_tool() {
    let mut f = fixture(WriteMode::ReadOnly, &[("a.md", b"abc")]);
    let available = f.server.available_commands();
    for writer in [
        "doc_apply_edits",
        "doc_apply_lint_fixes",
        "doc_apply_quickfix",
        "doc_create",
        "doc_edit_section",
        "doc_edit_table",
        "doc_export",
        "doc_rename",
        "doc_update_frontmatter",
        "workspace_apply_safe_fixes",
    ] {
        assert!(available.contains(&writer), "missing command {writer}");
    }

    let mut calls = write_calls();
    calls.push((
        "doc_edit_section",
        json!({ "path": "a.md", "expected_revision": 0, "section_slug": "x",
                "mode": "append", "markdown": "t" }),
    ));
    calls.push((
        "doc_apply_quickfix",
        json!({ "path": "a.md", "expected_revision": 0, "diagnostic_code": "VMD001",
                "span": { "start": 0, "end": 1 }, "action_kind": "close_fence_at_end" }),
    ));
    calls.push((
        "doc_edit_table",
        json!({ "path": "a.md", "expected_revision": 0, "table_index": 0,
                "op": { "type": "delete_row", "row": 1 } }),
    ));
    calls.push((
        "doc_apply_lint_fixes",
        json!({ "path": "a.md", "expected_revision": 0 }),
    ));
    calls.push((
        "doc_update_frontmatter",
        json!({ "path": "a.md", "expected_revision": 0, "patch": { "title": "x" } }),
    ));
    calls.push((
        "workspace_apply_safe_fixes",
        json!({ "files": [{ "path": "a.md", "expected_revision": 0 }] }),
    ));
    calls.push((
        "doc_export",
        json!({ "path": "a.md", "format": "html", "output_path": "a.html" }),
    ));
    for (name, args) in calls {
        let reply = f.fail(name, args);
        assert_eq!(reply.code(), "WRITE_FORBIDDEN", "{name}");
    }
    assert_eq!(root_listing(&f), ["a.md"]);
    assert_eq!(f.read("a.md"), b"abc");
    assert_eq!(f.server.proposals().count(), 0);
    assert_eq!(f.server.mode(), WriteMode::ReadOnly);
}

#[test]
fn review_is_the_default_mode() {
    assert_eq!(WriteMode::default(), WriteMode::Review);
    assert_eq!(pica_agent::ServerConfig::default().mode, WriteMode::Review);
    assert_eq!(WriteMode::parse("read-only"), Some(WriteMode::ReadOnly));
    assert_eq!(WriteMode::parse("review"), Some(WriteMode::Review));
    assert_eq!(WriteMode::parse("auto"), Some(WriteMode::Auto));
    assert_eq!(WriteMode::parse("review-required"), None);
    assert_eq!(WriteMode::parse("inline-review"), None);
    assert_eq!(WriteMode::parse("auto-apply"), None);
}

#[test]
fn review_applies_text_in_memory_and_stages_file_operations() {
    let mut f = fixture(WriteMode::Review, &[("a.md", b"abc")]);
    f.server.enable_live();
    let rev = f.revision("a.md");
    let edit_reply = f.ok(
        "doc_apply_edits",
        json!({
            "path": "a.md",
            "expected_revision": rev,
            "edits": [{ "range": { "start": 0, "end": 1 }, "replacement": "X" }],
        }),
    );
    assert_eq!(edit_reply["status"], "applied");
    assert_eq!(edit_reply["inline_review"], true);
    assert_eq!(edit_reply["saved"], false);
    assert_eq!(f.text("a.md"), "Xbc");
    assert_eq!(
        f.read("a.md"),
        b"abc",
        "disk stays untouched in review mode"
    );

    let create = f.ok("doc_create", write_calls()[1].1.clone());
    let rename = f.ok("doc_rename", write_calls()[2].1.clone());
    assert_eq!(create["status"], "pending_review");
    assert_eq!(create["kind"], "create");
    assert_eq!(rename["status"], "pending_review");
    assert_eq!(rename["kind"], "rename");
    assert_eq!(root_listing(&f), ["a.md"]);

    let proposals: Vec<_> = f.server.proposals().cloned().collect();
    assert_eq!(proposals.len(), 2);
    assert!(proposals.iter().all(|p| p.client == "test-agent"));
    assert!(
        matches!(&proposals[0].action, ProposalAction::Create { content, .. } if content == "hi")
    );
    let path = f.server.workspace().resolve("a.md").unwrap();
    assert!(matches!(&proposals[1].action, ProposalAction::Rename { from, .. } if *from == path));

    // Allow create, then allow rename.
    assert!(matches!(
        f.accept(proposals[0].id).unwrap(),
        ProposalOutcome::Created { .. }
    ));
    assert_eq!(f.read("new.md"), b"hi");
    assert!(matches!(
        f.accept(proposals[1].id).unwrap(),
        ProposalOutcome::Renamed { .. }
    ));
    assert!(f.root.join("b.md").exists());
    assert_eq!(f.server.proposals().count(), 0);
    assert_eq!(
        f.accept(proposals[0].id).unwrap_err(),
        AgentError::ProposalNotFound(proposals[0].id)
    );
}

#[test]
fn rejecting_pending_file_op_drops_it_without_touching_disk() {
    let mut f = fixture(WriteMode::Review, &[("a.md", b"abc")]);
    let reply = f.ok("doc_create", json!({ "path": "new.md", "content": "hi" }));
    let id = pica_agent::ProposalId::new(reply["proposal_id"].as_u64().unwrap());
    f.server.reject_proposal(id).unwrap();
    assert_eq!(f.server.proposals().count(), 0);
    assert!(!f.root.join("new.md").exists());
    assert_eq!(
        f.server.reject_proposal(id).unwrap_err(),
        AgentError::ProposalNotFound(id)
    );
}

#[test]
fn auto_mode_applies_and_saves_everything_immediately() {
    let mut f = fixture(WriteMode::Auto, &[("a.md", b"abc")]);
    let rev = f.revision("a.md");
    let edited = f.ok(
        "doc_apply_edits",
        json!({
            "path": "a.md",
            "expected_revision": rev,
            "edits": [{ "range": { "start": 0, "end": 1 }, "replacement": "X" }],
        }),
    );
    assert_eq!(edited["status"], "applied");
    assert_eq!(edited["saved"], true);
    assert_eq!(f.read("a.md"), b"Xbc");

    let created = f.ok("doc_create", json!({ "path": "new.md", "content": "hi" }));
    assert_eq!(created["status"], "applied");
    assert_eq!(f.read("new.md"), b"hi");

    let renamed = f.ok(
        "doc_rename",
        json!({ "from_path": "a.md", "to_path": "b.md" }),
    );
    assert_eq!(renamed["status"], "applied");
    assert_eq!(f.read("b.md"), b"Xbc");
    assert_eq!(f.server.proposals().count(), 0);
}

#[test]
fn dry_run_validates_without_mutating_state_even_in_read_only() {
    let mut f = fixture(WriteMode::ReadOnly, &[("a.md", b"abc")]);
    let rev = f.revision("a.md");
    let preview = f.ok(
        "doc_apply_edits",
        json!({
            "path": "a.md",
            "expected_revision": rev,
            "edits": [{ "range": { "start": 0, "end": 1 }, "replacement": "X" }],
            "dry_run": true,
        }),
    );
    assert_eq!(preview["dry_run"], true);
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["edit_count"], 1);
    assert_eq!(f.text("a.md"), "abc");
    assert_eq!(f.server.proposals().count(), 0);
}
