//! Ephemeral tempdir Mock Test Suite (`pica op test` / `pica op mock`) so
//! Agents and developers can verify skills, 3-mode Agent review routing,
//! optimistic revision locking, and custom multi-step plans without ever
//! modifying real user files on disk.

use std::io::{BufRead, Write};
use std::path::Path;

use pica_agent::{AgentServer, ErrorCode, ProposalId, ServerConfig, WriteMode};
use pica_workspace::{WorkspaceConfig, WorkspaceSession};
use serde_json::json;

use crate::cli::OpTestSuite;
use crate::commands::Outcome;
use crate::error::CliError;
use crate::output::write_json_pretty;

/// Outcome of one mock verification case.
struct CaseResult {
    name: &'static str,
    suite: &'static str,
    passed: bool,
    detail: String,
}

impl CaseResult {
    fn ok(name: &'static str, suite: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            suite,
            passed: true,
            detail: detail.into(),
        }
    }

    fn fail(name: &'static str, suite: &'static str, detail: impl Into<String>) -> Self {
        Self {
            name,
            suite,
            passed: false,
            detail: detail.into(),
        }
    }
}

/// Runs either a custom declarative JSON mock scenario or the built-in suite.
pub(super) fn run(
    suite: OpTestSuite,
    scenario: Option<&Path>,
    as_json: bool,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<Outcome, CliError> {
    if let Some(path) = scenario {
        return super::op_scenario::run_custom_scenario(path, as_json, input, output);
    }

    let mut results = Vec::new();
    let run_all = suite == OpTestSuite::All;
    if run_all || suite == OpTestSuite::Skill {
        results.push(case_skill_contract());
    }
    if run_all || suite == OpTestSuite::Review {
        results.push(case_review_mode_draft_isolation());
        results.push(case_review_mode_file_ops_staged());
        results.push(case_revision_conflict_rejects_stale_edit());
        results.push(case_read_only_and_auto_modes());
    }

    let passed = results.iter().filter(|r| r.passed).count();
    let failed = results.len() - passed;
    let all_ok = failed == 0;

    if as_json {
        let payload = json!({
            "ok": all_ok,
            "mock_sandbox": true,
            "real_files_touched": false,
            "passed": passed,
            "failed": failed,
            "total": results.len(),
            "cases": results.iter().map(|r| json!({
                "name": r.name,
                "suite": r.suite,
                "passed": r.passed,
                "detail": r.detail,
            })).collect::<Vec<_>>(),
        });
        write_json_pretty(output, &payload)?;
    } else {
        writeln!(
            output,
            "Pica Ephemeral Mock Suite: {passed}/{} passed (zero real files touched)",
            results.len()
        )
        .map_err(|err| CliError::io("writing mock report", err))?;
        for r in &results {
            let mark = if r.passed { "PASS" } else { "FAIL" };
            writeln!(output, "  [{mark}] ({}) {} — {}", r.suite, r.name, r.detail)
                .map_err(|err| CliError::io("writing mock case", err))?;
        }
    }

    Ok(if all_ok {
        Outcome::Success
    } else {
        Outcome::Problems
    })
}

pub(super) fn open_ephemeral_server(
    files: &[(&str, &str)],
    mode: WriteMode,
) -> Result<(tempfile::TempDir, AgentServer), String> {
    let dir = tempfile::tempdir().map_err(|e| format!("tempdir failed: {e}"))?;
    for (rel, body) in files {
        let full = dir.path().join(rel);
        if let Some(parent) = full.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("mkdir failed: {e}"))?;
        }
        std::fs::write(&full, body).map_err(|e| format!("write fixture failed: {e}"))?;
    }
    let root = dir
        .path()
        .canonicalize()
        .map_err(|e| format!("canonicalize failed: {e}"))?;
    let ws = WorkspaceSession::open(&root, WorkspaceConfig::default())
        .map_err(|e| format!("open workspace failed: {e}"))?;
    let mut srv = AgentServer::new(
        ws,
        ServerConfig {
            mode,
            ..ServerConfig::default()
        },
    );
    srv.enable_live();
    Ok((dir, srv))
}

fn case_skill_contract() -> CaseResult {
    let md = super::op::render_skill_markdown();
    let version = env!("CARGO_PKG_VERSION");
    if !md.starts_with("---\nname: pica\n") || !md.contains(&format!("version: {version}")) {
        return CaseResult::fail(
            "skill_contract_matches_live_registry",
            "skill",
            "SKILL.md frontmatter or version header mismatch",
        );
    }
    let catalog = pica_agent::command_catalog_json();
    let live_names: Vec<&str> = catalog["commands"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["name"].as_str())
        .collect();
    for required in [
        "doc_read",
        "doc_outline",
        "doc_edit_section",
        "doc_apply_edits",
        "doc_edit_table",
        "doc_update_frontmatter",
        "doc_create",
        "doc_rename",
        "workspace_search",
    ] {
        if !live_names.contains(&required) || !md.contains(required) {
            return CaseResult::fail(
                "skill_contract_matches_live_registry",
                "skill",
                format!("command `{required}` missing from skill or live catalog"),
            );
        }
    }
    for retired in ["cow_begin", "cow_merge", "proposal_get"] {
        if live_names.contains(&retired) {
            return CaseResult::fail(
                "skill_contract_matches_live_registry",
                "skill",
                format!("retired command `{retired}` still present in live catalog"),
            );
        }
    }
    CaseResult::ok(
        "skill_contract_matches_live_registry",
        "skill",
        format!(
            "v{version} frontmatter and {} live commands verified",
            live_names.len()
        ),
    )
}

fn case_review_mode_draft_isolation() -> CaseResult {
    let initial = "# Draft\n\n## Intro\n\nOriginal intro.\n";
    let (dir, mut srv) = match open_ephemeral_server(&[("draft.md", initial)], WriteMode::Review) {
        Ok(pair) => pair,
        Err(e) => return CaseResult::fail("review_mode_draft_isolation", "review", e),
    };
    let rev = match srv.execute_command("claude", "doc_read", json!({"path": "draft.md"}), None) {
        Ok(v) => v["revision"].as_u64().unwrap_or(0),
        Err(e) => return CaseResult::fail("review_mode_draft_isolation", "review", e.message),
    };
    let edited = srv.execute_command(
        "Claude Code",
        "doc_edit_section",
        json!({
            "path": "draft.md",
            "expected_revision": rev,
            "section_slug": "intro",
            "mode": "replace",
            "markdown": "## Intro\n\nUpdated in live draft."
        }),
        None,
    );
    let ok_response = matches!(
        &edited,
        Ok(v) if v["status"] == "applied" && v["saved"] == false && v["inline_review"] == true
    );
    if !ok_response {
        return CaseResult::fail(
            "review_mode_draft_isolation",
            "review",
            format!("unexpected review-mode edit response: {edited:?}"),
        );
    }
    let disk_now = std::fs::read_to_string(dir.path().join("draft.md")).unwrap_or_default();
    let live_now = srv
        .execute_command("human", "doc_read", json!({"path": "draft.md"}), None)
        .ok()
        .and_then(|v| v["text"].as_str().map(str::to_owned))
        .unwrap_or_default();
    if disk_now != initial || !live_now.contains("Updated in live draft.") {
        return CaseResult::fail(
            "review_mode_draft_isolation",
            "review",
            "review-mode edit leaked to disk or did not update live draft",
        );
    }
    CaseResult::ok(
        "review_mode_draft_isolation",
        "review",
        "routine text edit landed in live memory draft with disk untouched",
    )
}

fn case_review_mode_file_ops_staged() -> CaseResult {
    let initial = "# Notes\n\nBody.\n";
    let (dir, mut srv) = match open_ephemeral_server(&[("notes.md", initial)], WriteMode::Review) {
        Ok(pair) => pair,
        Err(e) => return CaseResult::fail("review_mode_file_ops_staged", "review", e),
    };
    let created = srv.execute_command(
        "Claude Code",
        "doc_create",
        json!({"path": "new.md", "content": "# New\n"}),
        None,
    );
    let create_id = match &created {
        Ok(v) if v["status"] == "pending_review" => v["proposal_id"].as_u64(),
        other => {
            return CaseResult::fail(
                "review_mode_file_ops_staged",
                "review",
                format!("expected doc_create to stage as pending_review, got {other:?}"),
            );
        }
    };
    let renamed = srv.execute_command(
        "Claude Code",
        "doc_rename",
        json!({"from_path": "notes.md", "to_path": "renamed.md"}),
        None,
    );
    let rename_id = match &renamed {
        Ok(v) if v["status"] == "pending_review" => v["proposal_id"].as_u64(),
        other => {
            return CaseResult::fail(
                "review_mode_file_ops_staged",
                "review",
                format!("expected doc_rename to stage as pending_review, got {other:?}"),
            );
        }
    };
    if dir.path().join("new.md").exists() || dir.path().join("renamed.md").exists() {
        return CaseResult::fail(
            "review_mode_file_ops_staged",
            "review",
            "staged file operations wrote to disk before user approval",
        );
    }
    if let Some(id) = create_id
        && let Err(err) = srv.accept_proposal(ProposalId::new(id))
    {
        return CaseResult::fail("review_mode_file_ops_staged", "review", err.to_string());
    }
    if let Some(id) = rename_id
        && let Err(err) = srv.reject_proposal(ProposalId::new(id))
    {
        return CaseResult::fail("review_mode_file_ops_staged", "review", err.to_string());
    }
    if !dir.path().join("new.md").exists() || dir.path().join("renamed.md").exists() {
        return CaseResult::fail(
            "review_mode_file_ops_staged",
            "review",
            "accept/reject did not produce expected disk state",
        );
    }
    CaseResult::ok(
        "review_mode_file_ops_staged",
        "review",
        "doc_create and doc_rename staged cleanly and respected Allow/Reject decisions",
    )
}

fn case_revision_conflict_rejects_stale_edit() -> CaseResult {
    let initial = "# Spec\n\n## Intro\n\nOld.\n";
    let (_dir, mut srv) = match open_ephemeral_server(&[("spec.md", initial)], WriteMode::Review) {
        Ok(pair) => pair,
        Err(e) => return CaseResult::fail("revision_conflict_rejects_stale_edit", "review", e),
    };
    let r0 = srv
        .execute_command("a", "doc_read", json!({"path": "spec.md"}), None)
        .ok()
        .and_then(|v| v["revision"].as_u64())
        .unwrap_or(0);
    let _ = srv.execute_command(
        "Claude Code",
        "doc_edit_section",
        json!({
            "path": "spec.md",
            "expected_revision": r0,
            "section_slug": "intro",
            "mode": "replace",
            "markdown": "## Intro\n\nFirst edit."
        }),
        None,
    );
    let stale = srv.execute_command(
        "Codex",
        "doc_edit_section",
        json!({
            "path": "spec.md",
            "expected_revision": r0,
            "section_slug": "intro",
            "mode": "replace",
            "markdown": "## Intro\n\nStale edit."
        }),
        None,
    );
    if !matches!(&stale, Err(err) if err.code == ErrorCode::RevisionConflict) {
        return CaseResult::fail(
            "revision_conflict_rejects_stale_edit",
            "review",
            format!("expected REVISION_CONFLICT, got {stale:?}"),
        );
    }
    CaseResult::ok(
        "revision_conflict_rejects_stale_edit",
        "review",
        "stale expected_revision cleanly rejected with REVISION_CONFLICT",
    )
}

fn case_read_only_and_auto_modes() -> CaseResult {
    let initial = "# Doc\n\nHello.\n";
    let (_ro_dir, mut ro_srv) =
        match open_ephemeral_server(&[("doc.md", initial)], WriteMode::ReadOnly) {
            Ok(pair) => pair,
            Err(e) => return CaseResult::fail("read_only_and_auto_modes", "review", e),
        };
    let ro_create = ro_srv.execute_command(
        "agent",
        "doc_create",
        json!({"path": "blocked.md", "content": "nope"}),
        None,
    );
    if !matches!(&ro_create, Err(err) if err.code == ErrorCode::WriteForbidden) {
        return CaseResult::fail(
            "read_only_and_auto_modes",
            "review",
            format!("expected WriteForbidden in read-only mode, got {ro_create:?}"),
        );
    }

    let (auto_dir, mut auto_srv) =
        match open_ephemeral_server(&[("doc.md", initial)], WriteMode::Auto) {
            Ok(pair) => pair,
            Err(e) => return CaseResult::fail("read_only_and_auto_modes", "review", e),
        };
    let auto_create = auto_srv.execute_command(
        "agent",
        "doc_create",
        json!({"path": "created.md", "content": "# Created\n"}),
        None,
    );
    if !matches!(&auto_create, Ok(v) if v["status"] == "applied")
        || !auto_dir.path().join("created.md").exists()
    {
        return CaseResult::fail(
            "read_only_and_auto_modes",
            "review",
            format!("expected immediate save in auto mode, got {auto_create:?}"),
        );
    }
    CaseResult::ok(
        "read_only_and_auto_modes",
        "review",
        "read-only blocked writes cleanly; auto saved immediately",
    )
}
