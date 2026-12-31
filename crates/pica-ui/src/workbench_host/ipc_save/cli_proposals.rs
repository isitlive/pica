//! Proposal review CLI handlers (`ui_proposal_*`) and MCP command dispatch with `G5` safety gates.

use pica_mcp::{ProposalId, WriteMode};
use rune::Tx;

use super::save_effects::{
    drain_live_workspace_effects, serialize_manifest, serialize_proposal_outcome,
    sync_live_editor_context,
};
use super::{CliResult, cli_err, opt_bool, opt_str, req_u64};
use crate::ipc_mcp_host::{map_write_mode, parse_write_mode_override};
use crate::state::WorkbenchState;

pub(super) fn cli_ui_proposal_list(state: &mut WorkbenchState) -> CliResult {
    let manifests = state.workspace.mcp_mut().review_manifests();
    let items: Vec<_> = manifests.iter().map(serialize_manifest).collect();
    Ok(serde_json::json!({ "count": items.len(), "proposals": items }))
}

pub(super) fn cli_ui_proposal_show(
    state: &mut WorkbenchState,
    args: &serde_json::Value,
) -> CliResult {
    let id = req_u64(args, "id", "ui_proposal_show")?;
    let cursor = opt_str(args, "cursor");
    let page = state
        .workspace
        .mcp_mut()
        .review_preview_page(ProposalId::new(id), cursor)
        .map_err(|err| cli_err("proposal_error", err.to_string()))?;
    let hunks: Vec<_> = page
        .hunks
        .iter()
        .map(|h| {
            serde_json::json!({
                "edit_index": h.edit_index,
                "path": h.path,
                "start": h.start.get(),
                "before": h.before,
                "after": h.after,
                "before_complete": h.before_complete,
                "after_complete": h.after_complete,
            })
        })
        .collect();
    Ok(serde_json::json!({
        "manifest": serialize_manifest(&page.manifest),
        "hunks": hunks,
        "next_cursor": page.next_cursor,
    }))
}

fn cli_decision_id(
    state: &WorkbenchState,
    args: &serde_json::Value,
    command: &str,
) -> Result<u64, (String, String)> {
    let id = req_u64(args, "id", command)?;
    if state
        .workspace
        .mcp()
        .proposals()
        .any(|p| p.id.get() == id && p.review_note.is_some())
    {
        return Err(cli_err(
            "write_forbidden",
            "This proposal asks for a human decision. Review it in the document.",
        ));
    }
    Ok(id)
}

pub(super) fn cli_ui_proposal_accept(
    state: &mut WorkbenchState,
    window_key: &str,
    args: &serde_json::Value,
    tx: &mut Tx,
) -> CliResult {
    let id = cli_decision_id(state, args, "ui_proposal_accept")?;
    let proposal_id = ProposalId::new(id);
    let plan_hash = match opt_str(args, "plan_hash") {
        Some(h) => h.to_owned(),
        None => state
            .workspace
            .mcp_mut()
            .review_manifests()
            .into_iter()
            .find(|m| m.id == proposal_id)
            .map(|m| m.plan_hash)
            .ok_or_else(|| cli_err("not_found", format!("proposal {id} not found")))?,
    };
    let outcome = state
        .workspace
        .mcp_mut()
        .accept_proposal(proposal_id, &plan_hash)
        .map_err(|err| cli_err("proposal_error", err.to_string()))?;
    drain_live_workspace_effects(state, window_key, tx);
    let pending = state.workspace.mcp().proposals().count();
    state.publish_host_event(
        "proposal_accepted",
        serde_json::json!({
            "proposal_id": id,
            "pending_proposals": pending,
        }),
    );
    Ok(serde_json::json!({
        "accepted": id,
        "outcome": serialize_proposal_outcome(&outcome),
    }))
}

pub(super) fn cli_ui_proposal_reject(
    state: &mut WorkbenchState,
    window_key: &str,
    args: &serde_json::Value,
    tx: &mut Tx,
) -> CliResult {
    let id = cli_decision_id(state, args, "ui_proposal_reject")?;
    state
        .workspace
        .mcp_mut()
        .reject_proposal(ProposalId::new(id))
        .map_err(|err| cli_err("proposal_error", err.to_string()))?;
    drain_live_workspace_effects(state, window_key, tx);
    let pending = state.workspace.mcp().proposals().count();
    state.publish_host_event(
        "proposal_rejected",
        serde_json::json!({
            "proposal_id": id,
            "pending_proposals": pending,
        }),
    );
    Ok(serde_json::json!({ "rejected": id }))
}

/// The desktop mode normally supplies a default. A hard read-only lock or an
/// opted-in ceiling also restricts explicit overrides and direct side effects.
/// Preflight each batch member, including non-atomic batches, before execution.
fn check_cli_write(
    server: &pica_mcp::McpServer,
    policy: &pica_settings::McpSettings,
    effective: WriteMode,
    command: &str,
    args: &serde_json::Value,
) -> Result<(), (String, String)> {
    if opt_bool(args, "dry_run") || !server.command_can_write(command) {
        return Ok(());
    }
    let desktop = map_write_mode(policy.write_mode);
    let reason = if desktop == WriteMode::ReadOnly || effective == WriteMode::ReadOnly {
        "read-only mode is active"
    } else if !policy.cli_mode_limited() {
        return Ok(());
    } else if effective == WriteMode::AutoApply
        || (desktop == WriteMode::ReviewRequired && effective == WriteMode::InlineReview)
    {
        "the requested mode exceeds the desktop limit. Omit --mode or use --mode review-required"
    } else if command == "doc_create" && effective == WriteMode::InlineReview {
        "creating a file would save it immediately. Use --mode review-required"
    } else if matches!(command, "doc_export" | "cow_merge" | "cow_discard") {
        "this action requires a local decision under the desktop limit"
    } else {
        return Ok(());
    };
    Err(cli_err(
        "write_forbidden",
        format!("{command} blocked because {reason}"),
    ))
}

fn command_needs_live_editor_context(command: &str, args: &serde_json::Value) -> bool {
    if matches!(command, "editor_get_context" | "doc_context") {
        return true;
    }
    if command == "pica_batch" {
        return args
            .get("operations")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|ops| {
                ops.iter().any(|op| {
                    op.get("command")
                        .and_then(serde_json::Value::as_str)
                        .is_some_and(|c| matches!(c, "editor_get_context" | "doc_context"))
                })
            });
    }
    false
}

pub(super) fn cli_mcp_command_tracked(
    state: &mut WorkbenchState,
    window_key: &str,
    command: &str,
    args: serde_json::Value,
    client: Option<&str>,
    mode: Option<&str>,
    tx: &mut Tx,
) -> (CliResult, bool) {
    // Only capture full outline & nearby media when the caller actually requests
    // editor context, avoiding O(doc) outline scans and sync image disk I/O on
    // every Agent edit command (#599 L4).
    if command_needs_live_editor_context(command, &args) {
        sync_live_editor_context(state, window_key);
    }
    if command == "pica_guide" {
        let target = args
            .get("command")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        let res = state
            .workspace
            .mcp()
            .command_guide(target.as_deref())
            .map_err(|failure| (failure.code.as_str().to_owned(), failure.message));
        return (res, false);
    }
    let mode_override = match mode {
        Some(raw) => match parse_write_mode_override(raw) {
            Some(parsed) => Some(parsed),
            None => {
                return (
                    Err(cli_err(
                        "invalid_mode",
                        format!(
                            "unknown write mode `{raw}` (expected read-only, inline-review, review-required, or auto-apply)"
                        ),
                    )),
                    false,
                );
            }
        },
        None => None,
    };
    let settings = state.applied_settings(window_key);
    let policy = &settings.mcp;
    let effective = mode_override.unwrap_or_else(|| map_write_mode(policy.write_mode));
    let check_write = |command: &str, args: &serde_json::Value| {
        check_cli_write(state.workspace.mcp(), policy, effective, command, args)
    };
    let caller = client.unwrap_or("pica-cli");
    let before_proposals = state.workspace.mcp().proposals().count();
    let before_cow = state.workspace.mcp().cow_branch_count();
    let outcome = if command == "pica_batch" {
        let dry_run = opt_bool(&args, "dry_run");
        let atomic = args
            .get("atomic")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        let ops_val = args
            .get("operations")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let operations: Vec<pica_mcp::BatchOperation> = match serde_json::from_value(ops_val) {
            Ok(ops) => ops,
            Err(err) => {
                return (
                    Err(cli_err(
                        "invalid_argument",
                        format!("invalid pica_batch operations: {err}"),
                    )),
                    false,
                );
            }
        };
        if !dry_run
            && let Err(err) = operations
                .iter()
                .try_for_each(|op| check_write(&op.command, &op.args))
        {
            return (Err(err), false);
        }
        state.workspace.mcp_mut().execute_batch(
            caller,
            operations,
            dry_run,
            atomic,
            Some(effective),
        )
    } else {
        if let Err(err) = check_write(command, &args) {
            return (Err(err), false);
        }
        state
            .workspace
            .mcp_mut()
            .execute_command(caller, command, args, Some(effective))
    };
    let ui_mutated = drain_live_workspace_effects(state, window_key, tx);
    let after_proposals = state.workspace.mcp().proposals().count();
    let after_cow = state.workspace.mcp().cow_branch_count();
    let proposals_changed = after_proposals != before_proposals;
    let cow_changed = after_cow != before_cow || command.starts_with("cow_");
    if proposals_changed {
        state
            .app
            .inline_review
            .sync_proposal_tracks(&mut state.workspace);
        if let Some(doc) = state.active_doc_id(window_key) {
            state
                .app
                .inline_review
                .prefer_question(&state.workspace, doc);
        }
    }
    if proposals_changed || cow_changed {
        state.publish_host_event(
            "review_updated",
            serde_json::json!({
                "pending_proposals": after_proposals,
                "inline_changes": state.app.inline_review.total_count(),
                "inline_conflicts": state.app.inline_review.total_conflicts(),
                "cow_branches": after_cow,
            }),
        );
    }
    (
        outcome.map_err(|failure| {
            let code = failure.code.as_str().to_owned();
            let msg = if failure.code == pica_mcp::ErrorCode::VerifyFailed {
                failure.to_value().to_string()
            } else {
                failure.message
            };
            (code, msg)
        }),
        ui_mutated || proposals_changed || cow_changed,
    )
}
