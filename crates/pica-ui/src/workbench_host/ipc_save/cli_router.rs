//! Top-level CLI/IPC control-plane router, zero-redraw read-only probes, and
//! desktop-authoritative 3-mode write policy enforcement (#730).

use std::path::Path;

use pica_mcp::WriteMode;
use pica_settings::McpWriteMode;
use rune::Tx;

use super::cli_ui::{
    cli_ui_audit, cli_ui_changes_list, cli_ui_close_tab, cli_ui_focus, cli_ui_open,
    cli_ui_projection, cli_ui_reload_settings, cli_ui_save,
};
use super::save_effects::{
    canonical_path_lossy, drain_live_workspace_effects, sync_live_editor_context,
};
use super::{CliResult, active_doc_projection, active_surface_slug, cli_err, opt_bool};
use crate::ipc_mcp_host::{SingleInstanceHost, map_write_mode};
use crate::state::WorkbenchState;
use crate::workbench_host::{flush_session_now, open_recent_path};

/// Returns `true` when `command` is a strictly read-only status/inspection
/// probe that can execute from `&WorkbenchState` inside
/// `AppHandle::update_if(|s, _| { ...; false })` with **zero extra UI redraws**.
#[must_use]
pub(crate) fn is_zero_redraw_probe_command(command: &str) -> bool {
    matches!(
        command,
        "ui_status" | "daemon_status" | "ui_audit" | "ui_changes_list" | "daemon_events"
    )
}

/// Computes a redacted read-only status snapshot purely from `&WorkbenchState`
/// without mutating UI state or triggering any redraw.
#[must_use]
pub(crate) fn read_only_status_snapshot(
    state: &WorkbenchState,
    window_key: &str,
) -> serde_json::Value {
    let raw = cli_ui_status_value(state, window_key);
    pica_ipc::redact_sensitive_json(&raw)
}

/// Executes a strictly read-only probe command from `&WorkbenchState` (zero redraws).
pub(crate) fn handle_zero_redraw_probe(
    state: &WorkbenchState,
    window_key: &str,
    workspace_hint: Option<&Path>,
    command: &str,
    args: &serde_json::Value,
) -> CliResult {
    if command == "ui_changes_list" {
        verify_workspace_alignment(state, workspace_hint)?;
    }
    let result = match command {
        "ui_status" | "daemon_status" => Ok(cli_ui_status_value(state, window_key)),
        "ui_audit" => cli_ui_audit(state, window_key),
        "ui_changes_list" => cli_ui_changes_list(state, window_key),
        "daemon_events" => Ok(cli_daemon_events(state, args)),
        other => Err(cli_err(
            "unsupported_probe",
            format!("command `{other}` is not a read-only probe"),
        )),
    };
    result.map(|val| pica_ipc::redact_sensitive_json(&val))
}

fn verify_workspace_alignment(
    state: &WorkbenchState,
    workspace_hint: Option<&Path>,
) -> Result<(), (String, String)> {
    if !state.has_workspace {
        return Err(cli_err(
            "no_workspace",
            "Pica desktop has no workspace open",
        ));
    }
    if let Some(hint) = workspace_hint {
        let active_root = canonical_path_lossy(state.workspace.root());
        let requested = canonical_path_lossy(hint);
        if requested != active_root {
            return Err(cli_err(
                "workspace_mismatch",
                format!(
                    "desktop workspace is {}, requested {}",
                    active_root.display(),
                    requested.display()
                ),
            ));
        }
    }
    Ok(())
}

/// Dispatches a live CLI control-plane command against the running desktop's
/// canonical [`crate::ipc_mcp_host::LiveWorkspace`] and Rune window chrome.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_cli_command(
    state: &mut WorkbenchState,
    window_key: &str,
    workspace_hint: Option<&Path>,
    command: &str,
    args: serde_json::Value,
    client: Option<&str>,
    mode: Option<&str>,
    tx: &mut Tx,
) -> CliResult {
    handle_cli_command_tracked(
        state,
        window_key,
        workspace_hint,
        command,
        args,
        client,
        mode,
        tx,
    )
    .0
}

/// Like [`handle_cli_command`], returning `(result, ui_mutated)` so read-only
/// probes return `false` to `AppHandle::update_if` / `poll` and trigger zero
/// extra UI redraws.
#[allow(clippy::too_many_arguments)]
pub(crate) fn handle_cli_command_tracked(
    state: &mut WorkbenchState,
    window_key: &str,
    workspace_hint: Option<&Path>,
    command: &str,
    args: serde_json::Value,
    client: Option<&str>,
    mode: Option<&str>,
    tx: &mut Tx,
) -> (CliResult, bool) {
    if is_zero_redraw_probe_command(command) {
        return (
            handle_zero_redraw_probe(state, window_key, workspace_hint, command, &args),
            false,
        );
    }

    match command {
        "daemon_stop" | "ui_quit" | "shutdown" | "stop" => {
            flush_session_now(state, window_key);
            crate::window::quit_app(state, tx);
            return (
                Ok(serde_json::json!({
                    "stopped": true,
                    "pid": std::process::id(),
                    "host_mode": state.app.host_mode.as_str(),
                })),
                false,
            );
        }
        "daemon_warm" => {
            return cli_daemon_warm(state, window_key, workspace_hint, tx);
        }
        _ => {}
    }

    if !matches!(
        command,
        "ui_status"
            | "daemon_status"
            | "daemon_events"
            | "ui_open"
            | "ui_focus"
            | "ui_audit"
            | "ui_reload_settings"
    ) && let Err(err) = verify_workspace_alignment(state, workspace_hint)
    {
        return (Err(err), false);
    }

    // Desktop strictly owns write permissions. Clients cannot escalate mode or
    // invoke removed self-approval/CoW commands.
    let desktop_mode = state.applied_settings(window_key).mcp.write_mode;
    let client_read_only = mode.map(str::trim).is_some_and(|raw| {
        raw.eq_ignore_ascii_case("read-only") || raw.eq_ignore_ascii_case("read_only")
    });
    if let Some(raw) = mode.map(str::trim).filter(|s| !s.is_empty())
        && !client_read_only
        && !raw.eq_ignore_ascii_case(write_mode_slug(desktop_mode))
    {
        return (
            Err(cli_err(
                "write_forbidden",
                format!(
                    "desktop controls Agent write mode (currently `{}`); client override `{raw}` is not permitted",
                    write_mode_slug(desktop_mode)
                ),
            )),
            false,
        );
    }

    let effective_mode = if client_read_only {
        WriteMode::ReadOnly
    } else {
        map_write_mode(desktop_mode)
    };

    if matches!(
        command,
        "ui_changes_keep"
            | "ui_changes_revert"
            | "ui_conflict_resolve"
            | "ui_cow_merge"
            | "ui_cow_discard"
            | "ui_proposal_list"
            | "ui_proposal_show"
            | "ui_proposal_accept"
            | "ui_proposal_reject"
    ) {
        return (
            Err(cli_err(
                "unsupported_command",
                format!(
                    "`{command}` has been removed; human review decisions happen directly in Pica desktop"
                ),
            )),
            false,
        );
    }

    // Block CLI `ui_save` / force-close in read-only mode, and never let CLI
    // `ui_save` flush unreviewed inline drafts while `review` mode is active.
    let force_close = command == "ui_close_tab" && opt_bool(&args, "force");
    if (command == "ui_save" || force_close) && effective_mode == WriteMode::ReadOnly {
        return (
            Err(cli_err(
                "write_forbidden",
                format!("{command} is blocked while Pica is in read-only mode"),
            )),
            false,
        );
    }
    if command == "ui_save"
        && effective_mode == WriteMode::Review
        && state.app.inline_review.has_any_pending()
    {
        return (
            Err(cli_err(
                "write_forbidden",
                "ui_save cannot flush pending Agent drafts in review mode; accept changes in Pica desktop",
            )),
            false,
        );
    }

    let (result, ui_mutated) = match command {
        "ui_open" => (
            cli_ui_open(state, window_key, workspace_hint, &args, tx),
            true,
        ),
        "ui_focus" => (cli_ui_focus(state, window_key, &args, tx), true),
        "ui_save" => (cli_ui_save(state, window_key, &args), true),
        "ui_close_tab" => (cli_ui_close_tab(state, window_key, &args), true),
        "ui_projection" => (cli_ui_projection(state, window_key, &args), true),
        "ui_reload_settings" => (cli_ui_reload_settings(state, &args, tx), true),
        other => {
            cli_mcp_command_tracked(state, window_key, other, args, client, effective_mode, tx)
        }
    };
    (
        result.map(|val| pica_ipc::redact_sensitive_json(&val)),
        ui_mutated,
    )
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

fn cli_mcp_command_tracked(
    state: &mut WorkbenchState,
    window_key: &str,
    command: &str,
    args: serde_json::Value,
    client: Option<&str>,
    effective: WriteMode,
    tx: &mut Tx,
) -> (CliResult, bool) {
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

    let caller = client.unwrap_or("pica-cli");
    let before_proposals = state.workspace.mcp().proposals().count();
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
        state.workspace.mcp_mut().execute_batch(
            caller,
            operations,
            dry_run,
            atomic,
            Some(effective),
        )
    } else {
        state
            .workspace
            .mcp_mut()
            .execute_command(caller, command, args, Some(effective))
    };
    let ui_mutated = drain_live_workspace_effects(state, window_key, tx);
    let after_proposals = state.workspace.mcp().proposals().count();
    let proposals_changed = after_proposals != before_proposals;
    if proposals_changed {
        state.publish_host_event(
            "review_updated",
            serde_json::json!({
                "pending_proposals": after_proposals,
                "inline_changes": state.app.inline_review.total_count(),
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
        ui_mutated || proposals_changed,
    )
}

const fn write_mode_slug(mode: McpWriteMode) -> &'static str {
    match mode {
        McpWriteMode::ReadOnly => "read-only",
        McpWriteMode::Review => "review",
        McpWriteMode::Auto => "auto",
    }
}

fn cli_daemon_events(state: &WorkbenchState, args: &serde_json::Value) -> serde_json::Value {
    let since = args
        .get("since")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let events: Vec<serde_json::Value> = state
        .app
        .desktop_events
        .iter()
        .filter(|(seq, _)| *seq > since)
        .map(|(_, payload)| payload.clone())
        .collect();
    serde_json::json!({
        "events": events,
        "latest_seq": state.app.latest_event_seq,
    })
}

fn cli_daemon_warm(
    state: &mut WorkbenchState,
    window_key: &str,
    workspace_hint: Option<&Path>,
    tx: &mut Tx,
) -> (CliResult, bool) {
    let Some(target) = workspace_hint else {
        return (
            Err(cli_err(
                "invalid_argument",
                "daemon_warm requires a workspace path",
            )),
            false,
        );
    };
    let mut mutated = false;
    if !state.has_workspace {
        open_recent_path(state, window_key, target, tx);
        mutated = true;
    } else {
        let active_root = canonical_path_lossy(state.workspace.root());
        let requested = canonical_path_lossy(target);
        if requested != active_root {
            return (
                Err(cli_err(
                    "workspace_mismatch",
                    format!(
                        "desktop workspace is {}, requested {}",
                        active_root.display(),
                        requested.display()
                    ),
                )),
                false,
            );
        }
    }
    let mut status = read_only_status_snapshot(state, window_key);
    if let Some(obj) = status.as_object_mut() {
        obj.insert("warmed".to_owned(), serde_json::Value::Bool(true));
    }
    (Ok(status), mutated)
}

fn cli_ui_status_value(state: &WorkbenchState, window_key: &str) -> serde_json::Value {
    let active_root = state
        .has_workspace
        .then(|| state.workspace.root().display().to_string());
    let mut active_surface = "document".to_owned();
    let mut active_doc_path = None;
    let mut active_doc_dirty = false;
    let mut projection = None;
    let mut open_tabs = Vec::new();
    if let Some(window) = state.windows.get(window_key) {
        active_surface = active_surface_slug(&window.sub.active_surface);
        if let Some(doc_id) = window.pane.tabs().active() {
            active_doc_path = state
                .workspace
                .document_path(doc_id)
                .map(|p| p.as_str().to_owned());
            if let Some(doc) = state.workspace.document(doc_id) {
                active_doc_dirty = doc.is_dirty();
                projection = active_doc_projection(state, window, doc_id);
            }
        }
        for id in window.pane.tabs().tabs() {
            if let Some(path) = state.workspace.document_path(*id) {
                let dirty = state
                    .workspace
                    .document(*id)
                    .is_some_and(pica_editor::DocumentSession::is_dirty);
                open_tabs.push(serde_json::json!({ "path": path.as_str(), "dirty": dirty }));
            }
        }
    }
    let settings = state.applied_settings(window_key);
    let write_mode = write_mode_slug(settings.mcp.write_mode);
    let mut commands = vec![
        "ui_status",
        "daemon_status",
        "daemon_warm",
        "daemon_events",
        "daemon_stop",
        "ui_quit",
        "ui_audit",
        "ui_reload_settings",
        "ui_changes_list",
        "ui_open",
        "ui_focus",
        "ui_save",
        "ui_close_tab",
        "ui_projection",
        "pica_batch",
        "pica_guide",
    ];
    commands.extend(state.workspace.mcp().available_commands());
    let workspaces: Vec<String> = active_root.iter().cloned().collect();
    let cached_documents = state.workspace.open_documents().count();
    let usage = procwatch::memory_usage();
    let history_bytes: usize = state
        .windows
        .values()
        .map(|w| w.sub.local_history.cached_body_bytes())
        .sum();
    let sync_panel_snapshots_count: usize = state
        .windows
        .values()
        .map(|w| w.sub.sync_panel.cached_snapshot_count())
        .sum();
    let sync_panel_snapshots_bytes: usize = state
        .windows
        .values()
        .map(|w| w.sub.sync_panel.cached_snapshot_bytes())
        .sum();
    let open_documents_bytes: usize = state
        .workspace
        .open_documents()
        .filter_map(|(id, _)| state.workspace.document(id))
        .map(|doc| {
            doc.text()
                .len()
                .saturating_add(doc.syntax().green_memory_bytes())
        })
        .sum();
    let budget_snap = state.app.islands.budget.snapshot();
    let gpu_stats = rune::ImageCache::gpu_stats();
    let procwatch_gauges: std::collections::BTreeMap<String, i64> = procwatch::gauges()
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
    let http_port = state
        .app
        .single_instance
        .as_ref()
        .and_then(SingleInstanceHost::http_port);
    let http_discovery = state
        .app
        .single_instance
        .as_ref()
        .and_then(SingleInstanceHost::http_discovery_path)
        .map(|p| p.display().to_string());
    let ipc_dir = state
        .app
        .single_instance
        .as_ref()
        .and_then(SingleInstanceHost::ipc_dir)
        .map(|p| p.display().to_string());
    let runtime_error_entries = state.app.runtime_errors.snapshot();
    serde_json::json!({
        "live": true,
        "running": true,
        "shared_desktop_host": true,
        "host_mode": state.app.host_mode.as_str(),
        "window_visible": state.app.main_window_visible,
        "dock_icon_visible": state.app.dock_icon_visible,
        "keep_running_on_close": state.should_keep_running_on_close(),
        "pid": std::process::id(),
        "uptime_secs": state.app.started_at.elapsed().as_secs(),
        "ipc_dir": ipc_dir,
        "http_port": http_port,
        "http_discovery": http_discovery,
        "has_workspace": state.has_workspace,
        "workspace": active_root,
        "workspaces": workspaces,
        "cached_documents": cached_documents,
        "memory": {
            "rss_bytes": usage.resident,
            "anonymous_resident_bytes": usage.anonymous_resident,
            "physical_footprint_bytes": usage.footprint,
            "peak_physical_footprint_bytes": usage.footprint_peak,
            "history_ui_body_bytes": history_bytes,
            "rich_island_cache_bytes": budget_snap.total_bytes,
            "rich_island_limit_bytes": budget_snap.limit_bytes,
            "rich_island_breakdown": {
                "media_bytes": budget_snap.media_bytes,
                "math_bytes": budget_snap.math_bytes,
                "mermaid_bytes": budget_snap.mermaid_bytes,
                "pdf_bytes": budget_snap.pdf_bytes,
                "highlight_bytes": budget_snap.highlight_bytes,
            },
            "sync_panel_snapshots_count": sync_panel_snapshots_count,
            "sync_panel_snapshots_bytes": sync_panel_snapshots_bytes,
            "open_documents_bytes": open_documents_bytes,
            "rune_image_gpu": {
                "resident_bytes": gpu_stats.resident_bytes,
                "volatile_bytes": gpu_stats.volatile_bytes,
                "tail_bytes": gpu_stats.tail_bytes,
                "textures": gpu_stats.textures,
                "unmanaged_bytes": gpu_stats.unmanaged_bytes,
            },
            "procwatch_gauges": procwatch_gauges,
        },
        "active_surface": active_surface,
        "active_document": active_doc_path,
        "active_document_dirty": active_doc_dirty,
        "projection": projection,
        "open_tabs": open_tabs,
        "inline_changes": state.app.inline_review.total_count(),
        "pending_proposals": state.workspace.mcp().proposals().count(),
        "write_mode": write_mode,
        "agent_read_only": write_mode == "read-only",
        "runtime_errors": {
            "count": runtime_error_entries.len(),
            "entries": runtime_error_entries,
        },
        "commands": commands,
    })
}
