//! Persistent NDJSON RPC loop (`pica call --stdio`) keeping ONE persistent
//! `IpcClient` connection (or ONE headless `AgentServer`) across all requests.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use pica_agent::{AgentServer, BatchOperation, ServerConfig, WriteMode};
use pica_workspace::{WorkspaceConfig, WorkspaceSession};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::{
    ControlDispatchError, LiveClientSession, LiveDispatchError, canonical_dir,
    is_desktop_genuinely_absent, map_remote_control_error, map_tool_failure,
};
use crate::cli::CallArgs;
use crate::commands::Outcome;
use crate::error::CliError;

#[derive(Deserialize)]
struct StdioRpcRequest {
    #[serde(default)]
    id: Option<Value>,
    command: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    workspace: Option<PathBuf>,
    #[serde(default)]
    dry_run: bool,
    #[serde(default)]
    atomic: bool,
}

/// Persistent NDJSON RPC loop (`pica call --stdio`) keeping ONE persistent
/// `IpcClient` connection (or ONE headless `AgentServer`) across all requests.
pub(super) fn run_call_stdio(
    args: &CallArgs,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<Outcome, CliError> {
    let default_ws = canonical_dir(&args.conn.workspace);
    let client_name = args.conn.effective_client();
    let mut live_session = if args.conn.headless {
        None
    } else {
        LiveClientSession::new(&args.conn, Some(default_ws.clone())).ok()
    };
    let mut headless_server: Option<(PathBuf, AgentServer)> = None;

    let mut line = String::new();
    loop {
        line.clear();
        let bytes = input
            .read_line(&mut line)
            .map_err(|e| CliError::io("reading stdio RPC request", e))?;
        if bytes == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: StdioRpcRequest = match serde_json::from_str(trimmed) {
            Ok(req) => req,
            Err(err) => {
                let resp = json!({
                    "ok": false,
                    "error": {
                        "code": "INVALID_JSON",
                        "message": err.to_string(),
                    }
                });
                write_ndjson_line(output, &resp)?;
                continue;
            }
        };

        let mut payload_map = match req.args {
            Value::Null => Map::new(),
            Value::Object(map) => map,
            _ => {
                let resp = stdio_error_envelope(
                    req.id.as_ref(),
                    "INVALID_ARGUMENT",
                    "args must be a JSON object",
                    None,
                );
                write_ndjson_line(output, &resp)?;
                continue;
            }
        };
        if req.dry_run || args.dry_run {
            payload_map.insert("dry_run".to_owned(), Value::Bool(true));
        }
        if req.atomic || args.atomic {
            payload_map.insert("atomic".to_owned(), Value::Bool(true));
        }
        let payload = Value::Object(payload_map);
        let req_ws = req
            .workspace
            .as_deref()
            .map(canonical_dir)
            .unwrap_or_else(|| default_ws.clone());
        let is_live_only = req.command.starts_with("ui_") || req.command.starts_with("editor_");
        let live_hint = if is_live_only
            && matches!(
                req.command.as_str(),
                "ui_status" | "ui_open" | "ui_focus" | "ui_audit" | "ui_reload_settings"
            ) {
            None
        } else {
            Some(req_ws.clone())
        };

        let outcome: Result<Value, ControlDispatchError> = if !args.conn.headless {
            if let Some(session) = live_session.as_mut() {
                match session.send(live_hint, &req.command, payload.clone()) {
                    Ok(data) => Ok(data),
                    Err(LiveDispatchError::Remote {
                        code,
                        message,
                        hint,
                    }) => {
                        if !is_live_only
                            && !args.conn.live
                            && matches!(code.as_str(), "workspace_mismatch" | "no_workspace")
                        {
                            run_persistent_headless(
                                &mut headless_server,
                                &req_ws,
                                &client_name,
                                &req.command,
                                payload,
                            )
                        } else {
                            Err(map_remote_control_error(code, message, hint))
                        }
                    }
                    Err(LiveDispatchError::Offline(err)) => {
                        if is_live_only
                            || args.conn.live
                            || !is_desktop_genuinely_absent(args.conn.ipc_dir.as_deref(), &err)
                        {
                            Err(ControlDispatchError::Cli(CliError::Ipc(err)))
                        } else {
                            run_persistent_headless(
                                &mut headless_server,
                                &req_ws,
                                &client_name,
                                &req.command,
                                payload,
                            )
                        }
                    }
                }
            } else if is_live_only || args.conn.live {
                Err(ControlDispatchError::Cli(CliError::Usage(
                    "live desktop IPC endpoint unavailable".to_owned(),
                )))
            } else {
                run_persistent_headless(
                    &mut headless_server,
                    &req_ws,
                    &client_name,
                    &req.command,
                    payload,
                )
            }
        } else if is_live_only {
            Err(ControlDispatchError::Cli(CliError::Usage(format!(
                "`{}` requires a running Pica desktop and cannot run with --headless",
                req.command
            ))))
        } else {
            run_persistent_headless(
                &mut headless_server,
                &req_ws,
                &client_name,
                &req.command,
                payload,
            )
        };

        let response = match outcome {
            Ok(data) => {
                let mut map = Map::new();
                if let Some(id) = req.id {
                    map.insert("id".to_owned(), id);
                }
                map.insert("ok".to_owned(), Value::Bool(true));
                map.insert("data".to_owned(), data);
                Value::Object(map)
            }
            Err(ControlDispatchError::StaleRef(stale)) => {
                stdio_error_envelope(req.id.as_ref(), "STALE_REF", "stale block_ref", Some(stale))
            }
            Err(ControlDispatchError::VerifyFailed(verify)) => stdio_error_envelope(
                req.id.as_ref(),
                "VERIFY_FAILED",
                "verification failed",
                Some(verify),
            ),
            Err(ControlDispatchError::Cli(err)) => {
                stdio_error_envelope(req.id.as_ref(), err.code(), &err.one_line(), None)
            }
        };
        write_ndjson_line(output, &response)?;
    }
    Ok(Outcome::Success)
}

fn run_persistent_headless(
    cache: &mut Option<(PathBuf, AgentServer)>,
    ws: &Path,
    client: &str,
    command: &str,
    mut args: Value,
) -> Result<Value, ControlDispatchError> {
    let needs_open = cache.as_ref().is_none_or(|(root, _)| root != ws);
    if needs_open {
        let session = WorkspaceSession::open_unwatched(ws, WorkspaceConfig::default())
            .map_err(CliError::from)?;
        let server = AgentServer::new(
            session,
            ServerConfig {
                mode: WriteMode::Auto,
                ..ServerConfig::default()
            },
        );
        *cache = Some((ws.to_path_buf(), server));
    }
    let Some((_, server)) = cache.as_mut() else {
        return Err(ControlDispatchError::Cli(CliError::Usage(
            "failed to initialize headless server".to_owned(),
        )));
    };
    if command == "pica_guide" {
        let target = args
            .get("command")
            .and_then(Value::as_str)
            .map(str::to_owned);
        return server
            .command_guide(target.as_deref())
            .map_err(map_tool_failure);
    }
    if command == "pica_batch" {
        let dry_run = args
            .get("dry_run")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let atomic = args.get("atomic").and_then(Value::as_bool).unwrap_or(true);
        let ops_val = args.get("operations").cloned().unwrap_or(Value::Null);
        let operations: Vec<BatchOperation> = serde_json::from_value(ops_val).map_err(|err| {
            ControlDispatchError::Cli(CliError::Usage(format!(
                "invalid pica_batch operations: {err}"
            )))
        })?;
        return server
            .execute_batch(client, operations, dry_run, atomic, Some(WriteMode::Auto))
            .map_err(map_tool_failure);
    }
    if let Some(obj) = args.as_object_mut()
        && obj.get("expected_revision").is_some_and(Value::is_null)
        && let Some(path) = obj.get("path").and_then(Value::as_str).map(str::to_owned)
    {
        let rev = server
            .current_revision_token(&path)
            .map_err(map_tool_failure)?;
        obj.insert("expected_revision".to_owned(), json!(rev.get()));
    }
    server
        .execute_command(client, command, args, Some(WriteMode::Auto))
        .map_err(map_tool_failure)
}

fn stdio_error_envelope(
    id: Option<&Value>,
    code: &str,
    message: &str,
    details: Option<Value>,
) -> Value {
    let mut err_obj = Map::new();
    err_obj.insert("code".to_owned(), Value::String(code.to_owned()));
    err_obj.insert("message".to_owned(), Value::String(message.to_owned()));
    if let Some(detail) = details {
        err_obj.insert("details".to_owned(), detail);
    }
    let mut map = Map::new();
    if let Some(id_val) = id {
        map.insert("id".to_owned(), id_val.clone());
    }
    map.insert("ok".to_owned(), Value::Bool(false));
    map.insert("error".to_owned(), Value::Object(err_obj));
    Value::Object(map)
}

fn write_ndjson_line(output: &mut dyn Write, value: &Value) -> Result<(), CliError> {
    serde_json::to_writer(&mut *output, value)
        .map_err(|e| CliError::io("serializing NDJSON response", std::io::Error::other(e)))?;
    output
        .write_all(b"\n")
        .and_then(|()| output.flush())
        .map_err(|e| CliError::io("writing NDJSON response", e))
}
