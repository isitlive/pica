//! Event metadata describes actual Agent commits, never inferred user edits.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::common::{Fixture, fixture};
use pica_agent::{ProposalId, WriteMode};
use pica_buffer::{BufferOffset, TransactionOrigin};
use serde_json::{Value, json};

fn apply(f: &mut Fixture, path: &str, revision: u64, edits: Value) -> Value {
    f.ok(
        "doc_apply_edits",
        json!({"path":path,"expected_revision":revision,"edits":edits}),
    )
}

#[test]
fn auto_mode_reports_the_real_client_and_post_transaction_utf8_ranges() {
    let mut f = fixture(WriteMode::Auto, &[("a.md", "a你🙂b\n".as_bytes())]);
    f.server.enable_live();
    let revision = f.revision("a.md");
    let outcome = apply(
        &mut f,
        "a.md",
        revision,
        json!([
            {"range":{"start":0,"end":1},"replacement":""},
            {"range":{"start":1,"end":8},"replacement":"好🙂"},
            {"range":{"start":9,"end":9},"replacement":"!"}
        ]),
    );
    assert_eq!(outcome["saved"], true);
    assert_eq!(f.text("a.md"), "好🙂b!\n");

    let changes = f.server.take_agent_changes();
    assert_eq!(changes.len(), 1);
    let change = &changes[0];
    assert_eq!(change.client(), Some("test-agent"));
    assert_eq!(change.path.as_str(), "a.md");
    let path = f.server.workspace().resolve("a.md").unwrap();
    let document = f.server.workspace().find_open(&path).unwrap();
    assert_eq!(
        change.revision,
        f.server.workspace().document(document).unwrap().revision()
    );
    assert!(change.saved);
    assert!(!change.in_memory_only);
    assert_eq!(change.save_error, None);
    assert_eq!(change.edits.len(), 3);
    assert_eq!(
        change.edits[0].after,
        BufferOffset::ZERO..BufferOffset::ZERO
    );
    assert_eq!(
        change.edits[1].before,
        BufferOffset::new(1)..BufferOffset::new(8)
    );
    assert_eq!(
        change.edits[1].after,
        BufferOffset::ZERO..BufferOffset::new(7)
    );
    assert_eq!(
        change.edits[2].after,
        BufferOffset::new(8)..BufferOffset::new(9)
    );
    assert!(matches!(
        change.origin,
        TransactionOrigin::Agent { ref client } if client == "test-agent"
    ));
}

#[test]
fn headless_and_noop_writes_do_not_retain_desktop_activity() {
    let mut f = fixture(WriteMode::Auto, &[("a.md", b"abc")]);
    let revision = f.revision("a.md");
    apply(
        &mut f,
        "a.md",
        revision,
        json!([{"range":{"start":0,"end":0},"replacement":"x"}]),
    );
    assert!(f.server.take_agent_changes().is_empty());

    f.server.enable_live();
    let revision = f.revision("a.md");
    apply(
        &mut f,
        "a.md",
        revision,
        json!([{"range":{"start":0,"end":0},"replacement":""}]),
    );
    assert!(f.server.take_agent_changes().is_empty());
    let stale = f.fail(
        "doc_apply_edits",
        json!({"path":"a.md","expected_revision":0,"edits":[
            {"range":{"start":0,"end":0},"replacement":"bad"}
        ]}),
    );
    assert_eq!(stale.code(), "REVISION_CONFLICT");
    assert!(f.server.take_agent_changes().is_empty());
}

#[test]
fn rename_reports_each_open_referencing_document_with_its_own_ranges() {
    let mut f = fixture(
        WriteMode::Auto,
        &[
            ("t.md", b"# target\n"),
            ("a.md", "你[t](t.md)🙂\n".as_bytes()),
            ("b.md", b"[t](t.md)\n"),
        ],
    );
    f.server.enable_live();
    f.revision("a.md");
    f.revision("b.md");
    let outcome = f.ok(
        "doc_rename",
        json!({"from_path":"t.md","to_path":"新.md","update_links":true}),
    );
    assert_eq!(outcome["updated_documents"].as_array().unwrap().len(), 2);
    let mut changes = f.server.take_agent_changes();
    changes.sort_by(|left, right| left.path.as_str().cmp(right.path.as_str()));
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0].path.as_str(), "a.md");
    assert_eq!(changes[0].client(), Some("test-agent"));
    assert_eq!(
        changes[0].edits[0].after,
        BufferOffset::new(7)..BufferOffset::new(13)
    );
    assert_eq!(changes[1].path.as_str(), "b.md");
    assert_eq!(
        changes[1].edits[0].after,
        BufferOffset::new(4)..BufferOffset::new(10)
    );
    assert_eq!(f.text("a.md"), "你[t](新.md)🙂\n");
    assert_eq!(f.text("b.md"), "[t](新.md)\n");
}

#[test]
fn review_mode_applies_20_sequential_edits_in_memory_and_gates_create_and_rename() {
    let mut initial = String::from("# Batch Test\n\n");
    for i in 1..=20 {
        initial.push_str(&format!("Paragraph {i} old text.\n\n"));
    }
    let mut f = fixture(WriteMode::Review, &[("batch.md", initial.as_bytes())]);
    f.server.enable_live();

    let mut rev = f.revision("batch.md");
    for i in 1..=20 {
        let needle = format!("Paragraph {i} old text.");
        let replacement = format!("Paragraph {i} refined text.");
        let cur = f.text("batch.md");
        let start = cur.find(&needle).unwrap();
        let end = start + needle.len();
        let out = apply(
            &mut f,
            "batch.md",
            rev,
            json!([{"range":{"start":start,"end":end},"replacement":replacement}]),
        );
        assert_eq!(out["status"], "applied");
        assert_eq!(out["inline_review"], true);
        assert_eq!(out["saved"], false);
        rev = out["revision"].as_u64().unwrap();
    }

    let live_text = f.text("batch.md");
    assert!(live_text.contains("Paragraph 1 refined text."));
    assert!(live_text.contains("Paragraph 20 refined text."));
    assert!(!live_text.contains("old text."));
    let disk_text = std::fs::read_to_string(f.root.join("batch.md")).unwrap();
    assert_eq!(
        disk_text, initial,
        "Review mode must keep edits in memory until human accepts or saves"
    );

    let changes = f.server.take_agent_changes();
    assert_eq!(changes.len(), 20);
    assert!(changes.iter().all(|c| c.in_memory_only && !c.saved));
    assert_eq!(changes[0].edits[0].before_text, "Paragraph 1 old text.");
    assert_eq!(changes[0].edits[0].after_text, "Paragraph 1 refined text.");

    // Both create and rename gate through pending file operations in Review mode (#730).
    let created = f.ok("doc_create", json!({"path":"new.md","content":"# New\n"}));
    assert_eq!(created["status"], "pending_review");
    assert_eq!(created["kind"], "create");
    let create_id = ProposalId::new(created["proposal_id"].as_u64().unwrap());
    assert!(!f.root.join("new.md").exists());
    f.accept(create_id).unwrap();
    assert_eq!(f.read("new.md"), b"# New\n");

    let rename = f.ok(
        "doc_rename",
        json!({"from_path":"batch.md","to_path":"moved.md","update_links":true}),
    );
    assert_eq!(rename["status"], "pending_review");
    assert_eq!(rename["kind"], "rename");
}
