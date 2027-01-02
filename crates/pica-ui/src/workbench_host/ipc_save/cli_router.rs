//! Top-level CLI/IPC control-plane router, zero-redraw read-only probes, and
//! desktop-authoritative 3-mode write policy enforcement (#730).

use std::path::{Path, PathBuf};

use pica_agent::WriteMode;
use pica_agent::snapshot_read::{DocReadSnapshot, PrebuiltWorkspaceDiagnostics, PreparedDocRead};
use pica_markdown::LintConfig;
use pica_settings::AgentWriteMode;
use pica_workspace::{
    LoadedDocument, StagedOpen, WorkspaceConfig, WorkspaceDiagnosticsSnapshot, WorkspacePath,
    WorkspaceSnapshot,
};
use rune::Tx;

use super::cli_ui::{
    cli_ui_audit, cli_ui_changes_list, cli_ui_close_tab, cli_ui_focus, cli_ui_open,
    cli_ui_projection, cli_ui_reload_settings, cli_ui_save,
};
use super::save_effects::{
    canonical_path_lossy, drain_live_workspace_effects, sync_live_editor_context,
};
use super::{CliResult, active_doc_projection, active_surface_slug, cli_err, opt_bool};
use crate::ipc_agent_host::{SingleInstanceHost, map_write_mode};
use crate::state::WorkbenchState;
use crate::workbench_host::flush_session_now;

/// Returns `true` when `command` is a strictly read-only status/inspection
/// probe that can execute from `&WorkbenchState` inside
/// `AppHandle::update_if(|s, _| { ...; false })` with **zero extra UI redraws**.
#[must_use]
pub(crate) fn is_zero_redraw_probe_command(command: &str) -> bool {
    matches!(command, "ui_status" | "ui_audit" | "ui_changes_list")
}

/// Returns `true` when `command` is a read-only semantic document/workspace
/// query that captures an `O(1)` CoW snapshot on the UI thread (`return false`,
/// zero redraws) and executes CST work + JSON serialization off-thread (#31).
#[must_use]
pub(crate) fn is_off_thread_read_command(command: &str) -> bool {
    matches!(
        command,
        "doc_read"
            | "doc_outline"
            | "doc_ast"
            | "doc_diagnostics"
            | "doc_backlinks"
            | "workspace_search_structured"
            | "workspace_tags"
            | "doc_verify"
            | "workspace_diagnostics"
    )
}

/// Returns `true` for status, audit, config, or UI inspection endpoints whose
/// JSON payload should undergo in-place secret redaction. Pure document
/// content, outline, AST, search, diagnostics, and verify payloads are skipped
/// to avoid wasted recursive scans (#32).
#[must_use]
fn needs_json_redaction(command: &str) -> bool {
    matches!(
        command,
        "ui_status"
            | "ui_audit"
            | "ui_changes_list"
            | "ui_reload_settings"
            | "ui_open"
            | "ui_focus"
            | "ui_save"
            | "ui_close_tab"
            | "ui_projection"
            | "pica_guide"
            | "editor_get_context"
    )
}

/// Self-contained `O(1)` CoW snapshot task handed from the UI thread to the IPC
/// worker thread for off-thread read execution (#31).
pub(crate) enum OffThreadReadTask {
    /// Already-open document ready for immediate off-thread execution.
    DocReady {
        command: String,
        snap: Box<DocReadSnapshot>,
        ws_snapshot: Option<WorkspaceSnapshot>,
        args: serde_json::Value,
    },
    /// Unopened document to be read & parsed off-thread via [`StagedOpen::load`].
    DocNeedsLoad {
        command: String,
        staged: StagedOpen,
        ws_snapshot: Option<WorkspaceSnapshot>,
        args: serde_json::Value,
    },
    /// `workspace_search_structured` over an immutable workspace snapshot.
    WorkspaceSearch {
        ws_snapshot: WorkspaceSnapshot,
        root: PathBuf,
        args: serde_json::Value,
    },
    /// `workspace_tags` over an immutable workspace snapshot.
    WorkspaceTags {
        ws_snapshot: WorkspaceSnapshot,
        root: PathBuf,
        args: serde_json::Value,
    },
    /// `doc_verify` over immutable diagnostics + workspace snapshots.
    DocVerify {
        diag_snap: WorkspaceDiagnosticsSnapshot,
        ws_snapshot: WorkspaceSnapshot,
        root: PathBuf,
        lint: LintConfig,
        config: WorkspaceConfig,
        resolved_targets: Option<Vec<WorkspacePath>>,
        args: serde_json::Value,
    },
    /// `workspace_diagnostics` parallel scan + off-thread JSON enrichment.
    WorkspaceDiagnostics {
        diag_snap: WorkspaceDiagnosticsSnapshot,
        ws_snapshot: WorkspaceSnapshot,
        args: serde_json::Value,
    },
}

/// Computes a redacted read-only status snapshot purely from `&WorkbenchState`
/// without mutating UI state or triggering any redraw.
#[cfg(test)]
#[must_use]
pub(crate) fn read_only_status_snapshot(
    state: &WorkbenchState,
    window_key: &str,
) -> serde_json::Value {
    let mut raw = cli_ui_status_value(state, window_key);
    pica_ipc::redact_sensitive_json_in_place(&mut raw);
    raw
}

/// Executes a strictly read-only probe command from `&WorkbenchState` (zero redraws).
pub(crate) fn handle_zero_redraw_probe(
    state: &WorkbenchState,
    window_key: &str,
    workspace_hint: Option<&Path>,
    command: &str,
    _args: &serde_json::Value,
) -> CliResult {
    if command == "ui_changes_list" {
        verify_workspace_alignment(state, workspace_hint)?;
    }
    let result = match command {
        "ui_status" => Ok(cli_ui_status_value(state, window_key)),
        "ui_audit" => cli_ui_audit(state, window_key),
        "ui_changes_list" => cli_ui_changes_list(state, window_key),
        other => Err(cli_err(
            "unsupported_probe",
            format!("command `{other}` is not a read-only probe"),
        )),
    };
    result.map(|mut val| {
        pica_ipc::redact_sensitive_json_in_place(&mut val);
        val
    })
}

fn validate_client_mode(
    state: &WorkbenchState,
    window_key: &str,
    mode: Option<&str>,
) -> Result<WriteMode, (String, String)> {
    let desktop_mode = state.applied_settings(window_key).agent.write_mode;
    let client_read_only = mode.map(str::trim).is_some_and(|raw| {
        raw.eq_ignore_ascii_case("read-only") || raw.eq_ignore_ascii_case("read_only")
    });
    if let Some(raw) = mode.map(str::trim).filter(|s| !s.is_empty())
        && !client_read_only
        && !raw.eq_ignore_ascii_case(write_mode_slug(desktop_mode))
    {
        return Err(cli_err(
            "write_forbidden",
            format!(
                "desktop controls Agent write mode (currently `{}`); client override `{raw}` is not permitted",
                write_mode_slug(desktop_mode)
            ),
        ));
    }
    Ok(if client_read_only {
        WriteMode::ReadOnly
    } else {
        map_write_mode(desktop_mode)
    })
}

/// Captures an `O(1)` CoW snapshot on the UI thread (zero redraws, zero disk
/// reads, zero CST parsing, zero JSON serialization) for one of the 9
/// off-thread read-only semantic commands (#31).
pub(crate) fn capture_off_thread_read(
    state: &mut WorkbenchState,
    window_key: &str,
    workspace_hint: Option<&Path>,
    command: &str,
    args: serde_json::Value,
    mode: Option<&str>,
) -> Result<OffThreadReadTask, (String, String)> {
    verify_workspace_alignment(state, workspace_hint)?;
    let _ = validate_client_mode(state, window_key, mode)?;

    match command {
        "workspace_search_structured" => Ok(OffThreadReadTask::WorkspaceSearch {
            ws_snapshot: state.workspace.snapshot(),
            root: state.workspace.root().to_path_buf(),
            args,
        }),
        "workspace_tags" => Ok(OffThreadReadTask::WorkspaceTags {
            ws_snapshot: state.workspace.snapshot(),
            root: state.workspace.root().to_path_buf(),
            args,
        }),
        "workspace_diagnostics" => Ok(OffThreadReadTask::WorkspaceDiagnostics {
            diag_snap: state.workspace.diagnostics_snapshot(),
            ws_snapshot: state.workspace.snapshot(),
            args,
        }),
        "doc_verify" => {
            let mut targets = Vec::new();
            if let Some(single) = args.get("path").and_then(serde_json::Value::as_str) {
                let resolved = state
                    .workspace
                    .resolve(single)
                    .map_err(|err| cli_err("INVALID_PATH", err.to_string()))?;
                targets.push(resolved);
            }
            if let Some(list) = args.get("paths").and_then(serde_json::Value::as_array) {
                for item in list {
                    let Some(raw) = item.as_str() else {
                        return Err(cli_err(
                            "INVALID_ARGUMENT",
                            "paths must contain strings".to_owned(),
                        ));
                    };
                    let resolved = state
                        .workspace
                        .resolve(raw)
                        .map_err(|err| cli_err("INVALID_PATH", err.to_string()))?;
                    targets.push(resolved);
                }
            }
            let resolved_targets = if targets.is_empty() {
                None
            } else {
                targets.sort();
                targets.dedup();
                Some(targets)
            };
            Ok(OffThreadReadTask::DocVerify {
                diag_snap: state.workspace.diagnostics_snapshot(),
                ws_snapshot: state.workspace.snapshot(),
                root: state.workspace.root().to_path_buf(),
                lint: state.workspace.lint_config().clone(),
                config: *state.workspace.config(),
                resolved_targets,
                args,
            })
        }
        "doc_read" | "doc_outline" | "doc_ast" | "doc_diagnostics" | "doc_backlinks" => {
            let raw_path = args
                .get("path")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    cli_err(
                        "INVALID_ARGUMENT",
                        format!("`{command}` requires a string `path` argument"),
                    )
                })?;
            let ws_snapshot = (command == "doc_backlinks").then(|| state.workspace.snapshot());
            match state
                .workspace
                .agent_mut()
                .prepare_doc_read_snapshot(raw_path)
            {
                Ok(PreparedDocRead::Ready(snap)) => Ok(OffThreadReadTask::DocReady {
                    command: command.to_owned(),
                    snap,
                    ws_snapshot,
                    args,
                }),
                Ok(PreparedDocRead::NeedsLoad(staged)) => Ok(OffThreadReadTask::DocNeedsLoad {
                    command: command.to_owned(),
                    staged,
                    ws_snapshot,
                    args,
                }),
                Err(failure) => Err((failure.code.as_str().to_owned(), failure.message)),
            }
        }
        other => Err(cli_err(
            "unsupported_command",
            format!("command `{other}` is not an off-thread read"),
        )),
    }
}

/// Registers an off-thread loaded document into `LiveWorkspace` in `O(1)` and
/// returns its CoW [`DocReadSnapshot`].
pub(crate) fn finish_staged_off_thread_doc(
    state: &mut WorkbenchState,
    loaded: LoadedDocument,
) -> Result<DocReadSnapshot, (String, String)> {
    state
        .workspace
        .agent_mut()
        .finish_staged_doc_snapshot(loaded)
        .map_err(|failure| (failure.code.as_str().to_owned(), failure.message))
}

/// Finalizes an off-thread `workspace_diagnostics` scan on the UI thread in
/// `O(problem_files)` time.
pub(crate) fn finalize_off_thread_workspace_diagnostics(
    state: &mut WorkbenchState,
    prebuilt: PrebuiltWorkspaceDiagnostics,
) -> CliResult {
    state
        .workspace
        .agent_mut()
        .finalize_workspace_diagnostics(prebuilt)
        .map_err(|failure| (failure.code.as_str().to_owned(), failure.message))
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
/// canonical [`crate::ipc_agent_host::LiveWorkspace`] and Rune window chrome.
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

    if matches!(command, "ui_quit" | "shutdown" | "stop") {
        flush_session_now(state, window_key);
        crate::window::quit_app(state, tx);
        return (
            Ok(serde_json::json!({
                "stopped": true,
                "pid": std::process::id(),
            })),
            false,
        );
    }

    if !matches!(
        command,
        "ui_status" | "ui_open" | "ui_focus" | "ui_audit" | "ui_reload_settings"
    ) && let Err(err) = verify_workspace_alignment(state, workspace_hint)
    {
        return (Err(err), false);
    }

    // Desktop strictly owns write permissions. Clients cannot escalate mode or
    // invoke removed self-approval/CoW commands.
    let effective_mode = match validate_client_mode(state, window_key, mode) {
        Ok(effective) => effective,
        Err(err) => return (Err(err), false),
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
            cli_agent_command_tracked(state, window_key, other, args, client, effective_mode, tx)
        }
    };
    let result = if needs_json_redaction(command) {
        result.map(|mut val| {
            pica_ipc::redact_sensitive_json_in_place(&mut val);
            val
        })
    } else {
        result
    };
    (result, ui_mutated)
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

fn cli_agent_command_tracked(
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
            .agent()
            .command_guide(target.as_deref())
            .map_err(|failure| (failure.code.as_str().to_owned(), failure.message));
        return (res, false);
    }

    let caller = client.unwrap_or("pica-cli");
    let before_proposals = state.workspace.agent().proposals().count();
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
        let operations: Vec<pica_agent::BatchOperation> = match serde_json::from_value(ops_val) {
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
        state.workspace.agent_mut().execute_batch(
            caller,
            operations,
            dry_run,
            atomic,
            Some(effective),
        )
    } else {
        state
            .workspace
            .agent_mut()
            .execute_command(caller, command, args, Some(effective))
    };
    let ui_mutated = drain_live_workspace_effects(state, window_key, tx);
    let after_proposals = state.workspace.agent().proposals().count();
    let proposals_changed = after_proposals != before_proposals;
    (
        outcome.map_err(|failure| {
            let code = failure.code.as_str().to_owned();
            let msg = if failure.code == pica_agent::ErrorCode::VerifyFailed {
                failure.to_value().to_string()
            } else {
                failure.message
            };
            (code, msg)
        }),
        ui_mutated || proposals_changed,
    )
}

const fn write_mode_slug(mode: AgentWriteMode) -> &'static str {
    match mode {
        AgentWriteMode::ReadOnly => "read-only",
        AgentWriteMode::Review => "review",
        AgentWriteMode::Auto => "auto",
    }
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
    let write_mode = write_mode_slug(settings.agent.write_mode);
    let mut commands = vec![
        "ui_status",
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
    commands.extend(state.workspace.agent().available_commands());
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
        "window_visible": state.app.main_window_visible,
        "dock_icon_visible": state.app.dock_icon_visible,
        "keep_running_on_close": state.should_keep_running_on_close(),
        "pid": std::process::id(),
        "uptime_secs": state.app.started_at.elapsed().as_secs(),
        "ipc_dir": ipc_dir,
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
        "pending_proposals": state.workspace.agent().proposals().count(),
        "write_mode": write_mode,
        "agent_read_only": write_mode == "read-only",
        "runtime_errors": {
            "count": runtime_error_entries.len(),
            "entries": runtime_error_entries,
        },
        "commands": commands,
    })
}
