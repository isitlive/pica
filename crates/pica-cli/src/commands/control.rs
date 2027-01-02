//! Live desktop control-plane and headless semantic document commands.
//!
//! Commands talk to the running Pica desktop over its current-user Unix socket
//! (`pica-ipc`) first so edits land directly in the live editor's canonical
//! `Rope` / lossless CST. When no desktop holds the requested workspace (and
//! `--live` is not set), document commands fall back cleanly to headless disk
//! execution over the same `WorkspaceSession` + `pica-agent` semantic engine.

use std::fs;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use pica_agent::{AgentServer, BatchOperation, ErrorCode, ServerConfig, WriteMode};
use pica_buffer::{BufferMetadata, BufferOffset, TextSource as _};
use pica_ipc::{Endpoint, IpcClient, IpcError};
use pica_workspace::{WorkspaceConfig, WorkspaceSession};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::cli::{
    CallArgs, ControlConnArgs, DocAction, DocArgs, MetadataAction, StatusArgs, UiAction, UiArgs,
};
use crate::commands::Outcome;
pub(crate) use crate::commands::control_verify::emit_stale_ref_value;
use crate::commands::control_verify::{
    DocEditGuards, build_edit_range, doc_edits_payload_with_guards, emit_stale_ref,
    emit_verify_failed, parse_verify_failed_payload,
};
use crate::error::CliError;
use crate::output::write_json_pretty;

#[derive(Default)]
struct JsonArgs(Map<String, Value>);

impl JsonArgs {
    fn set(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0.insert(key.to_owned(), value.into());
        self
    }

    fn opt_str(mut self, key: &str, value: Option<&String>) -> Self {
        if let Some(val) = value {
            self.0.insert(key.to_owned(), Value::String(val.clone()));
        }
        self
    }

    fn opt_json<T: serde::Serialize>(mut self, key: &str, value: Option<&T>) -> Self {
        if let Some(val) = value {
            self.0.insert(key.to_owned(), json!(val));
        }
        self
    }

    fn flag(mut self, key: &str, enabled: bool) -> Self {
        if enabled {
            self.0.insert(key.to_owned(), Value::Bool(true));
        }
        self
    }

    fn build(self) -> Value {
        Value::Object(self.0)
    }
}

fn doc_edits_payload(path: &str, revision: Option<u64>, edits: Value, dry_run: bool) -> Value {
    doc_edits_payload_with_guards(
        path,
        revision,
        edits,
        DocEditGuards {
            dry_run,
            format_level: 1,
            ..DocEditGuards::default()
        },
    )
}

fn doc_block_ref_edits_payload(
    path: &str,
    revision: Option<u64>,
    edits: Value,
    dry_run: bool,
) -> Value {
    doc_edits_payload_with_guards(
        path,
        revision,
        edits,
        DocEditGuards {
            dry_run,
            format_level: 1,
            omit_null_revision: true,
            ..DocEditGuards::default()
        },
    )
}

fn edits_all_use_block_ref(edits: &Value) -> bool {
    edits.as_array().is_some_and(|items| {
        !items.is_empty()
            && items
                .iter()
                .all(|item| item.get("block_ref").and_then(Value::as_str).is_some())
    })
}

enum ControlDispatchError {
    StaleRef(Value),
    VerifyFailed(Value),
    Cli(CliError),
}

impl From<CliError> for ControlDispatchError {
    fn from(error: CliError) -> Self {
        Self::Cli(error)
    }
}

pub(crate) enum LiveDispatchError {
    Offline(IpcError),
    Remote {
        code: String,
        message: String,
        hint: Option<String>,
    },
}

pub(crate) fn resolve_endpoint(ipc_dir: Option<&Path>) -> Result<Endpoint, CliError> {
    if let Some(dir) = ipc_dir {
        return Ok(Endpoint::new(dir.to_path_buf()));
    }
    if let Some(env_dir) = std::env::var_os("PICA_IPC_DIR")
        && !env_dir.is_empty()
    {
        return Ok(Endpoint::new(PathBuf::from(env_dir)));
    }
    Endpoint::user().map_err(CliError::Ipc)
}

pub(crate) fn canonical_dir(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_desktop_genuinely_absent(ipc_dir: Option<&Path>, err: &IpcError) -> bool {
    if let Ok(endpoint) = resolve_endpoint(ipc_dir)
        && endpoint.is_primary_running()
    {
        return false;
    }
    match err {
        IpcError::Io(io_err) => !matches!(
            io_err.kind(),
            std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
        ),
        IpcError::Unsupported => true,
        IpcError::Protocol(_)
        | IpcError::FrameTooLarge { .. }
        | IpcError::VersionMismatch { .. }
        | IpcError::Remote { .. } => false,
    }
}

/// Reusable persistent live IPC client session that keeps ONE authenticated
/// socket connection open across multi-file CLI loops (`check --live`,
/// `format --live`) and persistent NDJSON RPC (`pica call --stdio`).
pub(crate) struct LiveClientSession {
    endpoint: Endpoint,
    default_workspace: Option<PathBuf>,
    client_name: String,
    require_live: bool,
    client: Option<IpcClient>,
}

impl LiveClientSession {
    pub(crate) fn new(
        conn: &ControlConnArgs,
        default_workspace: Option<PathBuf>,
    ) -> Result<Self, CliError> {
        if conn.headless {
            return Err(CliError::Usage(
                "live IPC session cannot run with --headless".to_owned(),
            ));
        }
        let endpoint = resolve_endpoint(conn.ipc_dir.as_deref())?;
        Ok(Self {
            endpoint,
            default_workspace,
            client_name: conn.effective_client(),
            require_live: conn.live,
            client: None,
        })
    }

    fn is_reconnectable_close(err: &IpcError) -> bool {
        match err {
            IpcError::Io(io_err) => matches!(
                io_err.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::UnexpectedEof
            ),
            IpcError::Protocol(msg) => msg.contains("host closed"),
            _ => false,
        }
    }

    pub(crate) fn send(
        &mut self,
        workspace: Option<PathBuf>,
        command: &str,
        args: Value,
    ) -> Result<Value, LiveDispatchError> {
        let reused = self.client.is_some();
        let client = match self.client.as_mut() {
            Some(existing) => existing,
            None => match IpcClient::connect_cli(&self.endpoint, self.default_workspace.clone()) {
                Ok(connected) => self.client.insert(connected),
                Err(IpcError::Remote {
                    code,
                    message,
                    hint,
                }) => {
                    return Err(LiveDispatchError::Remote {
                        code,
                        message,
                        hint,
                    });
                }
                Err(other) => return Err(LiveDispatchError::Offline(other)),
            },
        };
        match client.send_command(
            workspace.clone(),
            command,
            args.clone(),
            Some(self.client_name.clone()),
            None,
        ) {
            Ok(data) => Ok(data),
            Err(IpcError::Remote {
                code,
                message,
                hint,
            }) => Err(LiveDispatchError::Remote {
                code,
                message,
                hint,
            }),
            Err(err) if reused && Self::is_reconnectable_close(&err) => {
                // Reconnect once if a previous peer closed the socket (e.g. legacy
                // single-request mock or desktop restart).
                self.client = None;
                let connected =
                    match IpcClient::connect_cli(&self.endpoint, self.default_workspace.clone()) {
                        Ok(c) => self.client.insert(c),
                        Err(IpcError::Remote {
                            code,
                            message,
                            hint,
                        }) => {
                            return Err(LiveDispatchError::Remote {
                                code,
                                message,
                                hint,
                            });
                        }
                        Err(other) => return Err(LiveDispatchError::Offline(other)),
                    };
                match connected.send_command(
                    workspace,
                    command,
                    args,
                    Some(self.client_name.clone()),
                    None,
                ) {
                    Ok(data) => Ok(data),
                    Err(IpcError::Remote {
                        code,
                        message,
                        hint,
                    }) => Err(LiveDispatchError::Remote {
                        code,
                        message,
                        hint,
                    }),
                    Err(other) => {
                        self.client = None;
                        Err(LiveDispatchError::Offline(other))
                    }
                }
            }
            Err(other) => {
                self.client = None;
                Err(LiveDispatchError::Offline(other))
            }
        }
    }

    pub(crate) fn dispatch_live_only(
        &mut self,
        workspace: Option<PathBuf>,
        command: &str,
        args: Value,
    ) -> Result<Value, CliError> {
        match self.send(workspace, command, args) {
            Ok(data) => Ok(data),
            Err(LiveDispatchError::Offline(err)) => {
                if self.require_live {
                    Err(CliError::Ipc(err))
                } else {
                    Err(CliError::Usage(format!(
                        "Pica desktop is not running ({err}); open Pica desktop to use `{command}`"
                    )))
                }
            }
            Err(LiveDispatchError::Remote { code, message, .. }) => {
                Err(CliError::CommandFailed { code, message })
            }
        }
    }
}

pub(crate) fn send_live_command(
    ipc_dir: Option<&Path>,
    workspace: Option<PathBuf>,
    command: &str,
    args: Value,
    client_name: Option<&str>,
) -> Result<Value, LiveDispatchError> {
    let endpoint = resolve_endpoint(ipc_dir).map_err(|err| LiveDispatchError::Remote {
        code: "ipc_endpoint".to_owned(),
        message: err.to_string(),
        hint: None,
    })?;
    match IpcClient::command(
        &endpoint,
        workspace,
        command,
        args,
        client_name.map(str::to_owned),
        None,
    ) {
        Ok(data) => Ok(data),
        Err(IpcError::Remote {
            code,
            message,
            hint,
        }) => Err(LiveDispatchError::Remote {
            code,
            message,
            hint,
        }),
        Err(other) => Err(LiveDispatchError::Offline(other)),
    }
}

fn map_tool_failure(failure: pica_agent::ToolFailure) -> ControlDispatchError {
    if failure.code == ErrorCode::StaleRef {
        ControlDispatchError::StaleRef(failure.to_value())
    } else if failure.code == ErrorCode::VerifyFailed {
        ControlDispatchError::VerifyFailed(failure.to_value())
    } else {
        ControlDispatchError::Cli(CliError::CommandFailed {
            code: failure.code.as_str().to_owned(),
            message: failure.message,
        })
    }
}

fn run_headless_command(
    conn: &ControlConnArgs,
    command: &str,
    mut args: Value,
) -> Result<Value, ControlDispatchError> {
    let session = WorkspaceSession::open_unwatched(&conn.workspace, WorkspaceConfig::default())
        .map_err(CliError::from)?;
    let mode = WriteMode::Auto;
    let config = ServerConfig {
        mode,
        ..ServerConfig::default()
    };
    let client = conn.effective_client();
    let mut server = AgentServer::new(session, config);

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
            .execute_batch(&client, operations, dry_run, atomic, Some(mode))
            .map_err(map_tool_failure);
    }

    // In one-shot headless mode, when a write command omitted `--revision`,
    // resolve the document's freshly opened revision directly without running
    // a wasted full `doc_read` (no BlockIndex / Rope slice / JSON build).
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
        .execute_command(&client, command, args, Some(mode))
        .map_err(map_tool_failure)
}

pub(crate) fn dispatch_live_only(
    conn: &ControlConnArgs,
    workspace_hint: Option<PathBuf>,
    command: &str,
    args: Value,
) -> Result<Value, CliError> {
    if conn.headless {
        return Err(CliError::Usage(format!(
            "`{command}` requires a running Pica desktop and cannot run with --headless"
        )));
    }
    let client = conn.effective_client();
    match send_live_command(
        conn.ipc_dir.as_deref(),
        workspace_hint,
        command,
        args,
        Some(&client),
    ) {
        Ok(data) => Ok(data),
        Err(LiveDispatchError::Offline(err)) => {
            if conn.live {
                Err(CliError::Ipc(err))
            } else {
                Err(CliError::Usage(format!(
                    "Pica desktop is not running ({err}); open Pica desktop to use `{command}`"
                )))
            }
        }
        Err(LiveDispatchError::Remote { code, message, .. }) => {
            Err(CliError::CommandFailed { code, message })
        }
    }
}

fn dispatch_live_or_headless_detailed(
    conn: &ControlConnArgs,
    command: &str,
    args: Value,
) -> Result<(Value, bool), ControlDispatchError> {
    if conn.headless {
        let data = run_headless_command(conn, command, args)?;
        return Ok((data, false));
    }
    let client = conn.effective_client();
    let missing_live_revision = args
        .as_object()
        .is_some_and(|obj| obj.get("expected_revision").is_some_and(Value::is_null));
    let ws = canonical_dir(&conn.workspace);
    if missing_live_revision {
        // Check if desktop is holding this workspace; if so, require explicit --revision
        // so live edits never silently bypass optimistic concurrency.
        match send_live_command(
            conn.ipc_dir.as_deref(),
            None,
            "ui_status",
            json!({}),
            Some(&client),
        ) {
            Ok(status)
                if status
                    .get("workspace")
                    .and_then(Value::as_str)
                    .is_some_and(|live_ws| canonical_dir(Path::new(live_ws)) == ws) =>
            {
                return Err(ControlDispatchError::Cli(CliError::Usage(format!(
                    "`{command}` against a live desktop requires --revision <REV> from `pica doc read --json`"
                ))));
            }
            Ok(_) if conn.live => {
                return Err(ControlDispatchError::Cli(CliError::Usage(format!(
                    "`{command}` with --live requires --revision <REV> from `pica doc read --json`"
                ))));
            }
            Err(LiveDispatchError::Offline(err)) => {
                if conn.live || !is_desktop_genuinely_absent(conn.ipc_dir.as_deref(), &err) {
                    return Err(ControlDispatchError::Cli(CliError::Ipc(err)));
                }
                return Ok((run_headless_command(conn, command, args)?, false));
            }
            _ => {
                return Ok((run_headless_command(conn, command, args)?, false));
            }
        }
    }
    match send_live_command(
        conn.ipc_dir.as_deref(),
        Some(ws),
        command,
        args.clone(),
        Some(&client),
    ) {
        Ok(data) => Ok((data, true)),
        Err(LiveDispatchError::Offline(err)) => {
            if conn.live || !is_desktop_genuinely_absent(conn.ipc_dir.as_deref(), &err) {
                Err(ControlDispatchError::Cli(CliError::Ipc(err)))
            } else {
                Ok((run_headless_command(conn, command, args)?, false))
            }
        }
        Err(LiveDispatchError::Remote {
            code,
            message,
            hint,
        }) => {
            if !conn.live && matches!(code.as_str(), "workspace_mismatch" | "no_workspace") {
                Ok((run_headless_command(conn, command, args)?, false))
            } else {
                Err(map_remote_control_error(code, message, hint))
            }
        }
    }
}

fn map_remote_control_error(
    code: String,
    message: String,
    hint: Option<String>,
) -> ControlDispatchError {
    if code == "STALE_REF" {
        let fallback = json!({ "code": "STALE_REF", "stale_ref": true, "message": message });
        ControlDispatchError::StaleRef(
            hint.as_deref()
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .filter(Value::is_object)
                .unwrap_or(fallback),
        )
    } else if code == "VERIFY_FAILED" {
        ControlDispatchError::VerifyFailed(parse_verify_failed_payload(
            hint.as_deref().unwrap_or(&message),
        ))
    } else {
        ControlDispatchError::Cli(CliError::CommandFailed { code, message })
    }
}

fn read_text_payload(
    inline: Option<&str>,
    file: Option<&Path>,
    use_stdin: bool,
    input: &mut dyn BufRead,
    flag_hint: &str,
) -> Result<String, CliError> {
    use std::io::Read as _;
    let max_bytes = pica_ipc::MAX_MESSAGE_BYTES;
    if let Some(text) = inline {
        if text.len() > max_bytes {
            return Err(CliError::Usage(format!(
                "input payload exceeds the {max_bytes}-byte limit"
            )));
        }
        return Ok(text.to_owned());
    }
    if let Some(path) = file {
        let mut f = fs::File::open(path)
            .map_err(|source| CliError::io(format!("reading {}", path.display()), source))?;
        let mut bytes = Vec::new();
        (&mut f)
            .take(max_bytes as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|source| CliError::io(format!("reading {}", path.display()), source))?;
        if bytes.len() > max_bytes {
            return Err(CliError::Usage(format!(
                "{} exceeds the {max_bytes}-byte payload limit",
                path.display()
            )));
        }
        return String::from_utf8(bytes).map_err(|err| {
            CliError::io(
                format!("decoding UTF-8 in {}", path.display()),
                std::io::Error::new(std::io::ErrorKind::InvalidData, err),
            )
        });
    }
    if use_stdin {
        let mut bytes = Vec::new();
        input
            .take(max_bytes as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|source| CliError::io("reading stdin", source))?;
        if bytes.len() > max_bytes {
            return Err(CliError::Usage(format!(
                "stdin payload exceeds the {max_bytes}-byte limit"
            )));
        }
        return String::from_utf8(bytes).map_err(|err| {
            CliError::io(
                "decoding UTF-8 from stdin",
                std::io::Error::new(std::io::ErrorKind::InvalidData, err),
            )
        });
    }
    Err(CliError::Usage(format!(
        "provide {flag_hint}, --*-file, or --stdin"
    )))
}

/// Best-effort live desktop notification after `pica style` / `pica plugins`
/// persists `settings.toml`. Sends an empty payload so the desktop reloads the
/// canonical file from disk without serializing or shipping TOML twice.
pub(crate) fn notify_settings_reloaded(ipc_dir: Option<&Path>) -> bool {
    send_live_command(
        ipc_dir,
        None,
        "ui_reload_settings",
        json!({}),
        Some("pica-cli"),
    )
    .is_ok()
}

/// Runs `pica status`.
pub fn run_status(args: &StatusArgs, output: &mut dyn Write) -> Result<Outcome, CliError> {
    match send_live_command(
        args.ipc.ipc_dir.as_deref(),
        None,
        "ui_status",
        json!({}),
        Some("pica-cli"),
    ) {
        Ok(data) => {
            if args.ipc.json {
                write_json_pretty(output, &data)?;
            } else {
                let ws = data
                    .get("workspace")
                    .and_then(Value::as_str)
                    .unwrap_or("(welcome)");
                let doc = data
                    .get("active_document")
                    .and_then(Value::as_str)
                    .unwrap_or("(none)");
                let dirty = data
                    .get("active_document_dirty")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let proj = data
                    .get("projection")
                    .and_then(Value::as_str)
                    .unwrap_or("-");
                let proposals = data
                    .get("pending_proposals")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let runtime_errors = data
                    .get("runtime_errors")
                    .and_then(|v| v.get("count"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let mode = data
                    .get("write_mode")
                    .and_then(Value::as_str)
                    .unwrap_or("review");
                writeln!(output, "status: live").map_err(|e| CliError::io("writing output", e))?;
                writeln!(output, "workspace: {ws}")
                    .map_err(|e| CliError::io("writing output", e))?;
                writeln!(
                    output,
                    "active_document: {doc}{}",
                    if dirty { " (modified)" } else { "" }
                )
                .map_err(|e| CliError::io("writing output", e))?;
                writeln!(output, "projection: {proj}")
                    .map_err(|e| CliError::io("writing output", e))?;
                writeln!(output, "write_mode: {mode}")
                    .map_err(|e| CliError::io("writing output", e))?;
                writeln!(output, "pending_proposals: {proposals}")
                    .map_err(|e| CliError::io("writing output", e))?;
                if runtime_errors > 0 {
                    writeln!(output, "runtime_errors: {runtime_errors}")
                        .map_err(|e| CliError::io("writing output", e))?;
                }
            }
            Ok(Outcome::Success)
        }
        Err(LiveDispatchError::Offline(_)) => {
            let ws = canonical_dir(&args.workspace);
            let offline = json!({
                "live": false,
                "workspace": ws.display().to_string(),
            });
            if args.ipc.json {
                write_json_pretty(output, &offline)?;
            } else {
                writeln!(output, "status: offline (desktop not running)")
                    .map_err(|e| CliError::io("writing output", e))?;
                writeln!(output, "workspace: {}", ws.display())
                    .map_err(|e| CliError::io("writing output", e))?;
            }
            Ok(Outcome::Success)
        }
        Err(LiveDispatchError::Remote { code, message, .. }) => {
            Err(CliError::CommandFailed { code, message })
        }
    }
}

/// Runs `pica ui <ACTION>`.
pub fn run_ui(args: &UiArgs, output: &mut dyn Write) -> Result<Outcome, CliError> {
    let ws = canonical_dir(&args.conn.workspace);
    let (command, payload, hint) = match &args.action {
        UiAction::Focus { path } => (
            "ui_focus",
            JsonArgs::default().opt_str("path", path.as_ref()).build(),
            None,
        ),
        UiAction::Save { path, all } => (
            "ui_save",
            JsonArgs::default()
                .flag("all", *all)
                .opt_str("path", path.as_ref())
                .build(),
            Some(ws),
        ),
        UiAction::Close { path, force } => (
            "ui_close_tab",
            JsonArgs::default()
                .flag("force", *force)
                .opt_str("path", path.as_ref())
                .build(),
            Some(ws),
        ),
        UiAction::Projection { mode } => {
            ("ui_projection", json!({ "mode": mode.as_str() }), Some(ws))
        }
        UiAction::Context => ("editor_get_context", json!({}), Some(ws)),
        UiAction::Audit => ("ui_audit", json!({}), None),
        UiAction::Changes => ("ui_changes_list", json!({}), Some(ws)),
        UiAction::Reveal {
            path,
            section,
            offset,
        } => (
            "editor_reveal",
            JsonArgs::default()
                .set("path", path.as_str())
                .opt_str("section_slug", section.as_ref())
                .opt_json("offset", offset.as_ref())
                .build(),
            Some(ws),
        ),
    };
    let data = dispatch_live_only(&args.conn, hint, command, payload)?;
    write_json_pretty(output, &data)?;
    Ok(Outcome::Success)
}

/// Runs `pica doc <ACTION>`.
pub fn run_doc(
    args: &DocArgs,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<Outcome, CliError> {
    let (command, payload) = match &args.action {
        DocAction::List { dir } => (
            "workspace_list",
            JsonArgs::default().opt_str("dir", dir.as_ref()).build(),
        ),
        DocAction::Tags { limit, prefix } => (
            "workspace_tags",
            JsonArgs::default()
                .opt_json("limit", limit.as_ref())
                .opt_str("prefix", prefix.as_ref())
                .build(),
        ),
        DocAction::Context {
            path,
            section,
            line,
            window,
            embed_images,
        } => (
            "doc_context",
            JsonArgs::default()
                .opt_str("path", path.as_ref())
                .opt_str("section_slug", section.as_ref())
                .opt_json("line", line.as_ref())
                .opt_json("window", window.as_ref())
                .flag("embed_images", *embed_images)
                .build(),
        ),
        DocAction::Metadata(meta) => match &meta.action {
            MetadataAction::Suggest { path, max_tags } => (
                "doc_metadata_suggest",
                JsonArgs::default()
                    .set("path", path.as_str())
                    .opt_json("max_tags", max_tags.as_ref())
                    .build(),
            ),
            MetadataAction::Get { path } => ("doc_frontmatter", json!({ "path": path })),
        },
        DocAction::Read {
            path,
            section,
            block_ref,
            start_line,
            end_line,
            multimodal,
            embed_images,
        } => {
            // Fast path for headless plain-text `pica doc read` without `--section`
            // or `--block-ref`: skips CST parsing, BlockIndex, AgentServer, and JSON.
            if !args.conn.json
                && !*multimodal
                && !*embed_images
                && section.is_none()
                && block_ref.is_none()
                && (args.conn.headless || (!args.conn.live && !desktop_running_for(&args.conn)))
            {
                return run_headless_plain_read(
                    &args.conn.workspace,
                    path,
                    *start_line,
                    *end_line,
                    output,
                );
            }
            let mut builder = JsonArgs::default()
                .set("path", path.as_str())
                .opt_str("section_slug", section.as_ref())
                .opt_str("block_ref", block_ref.as_ref());
            if let (Some(start), Some(end)) = (start_line, end_line) {
                builder = builder.set("line_range", json!({ "start": start, "end": end }));
            }
            if *multimodal || *embed_images {
                (
                    "doc_read_multimodal",
                    builder.flag("embed_images", *embed_images).build(),
                )
            } else {
                if !args.conn.json {
                    builder = builder.set("include_blocks", false);
                }
                ("doc_read", builder.build())
            }
        }
        DocAction::Search {
            query,
            regex,
            case_sensitive,
            whole_word,
            limit,
        } => (
            "workspace_search_structured",
            JsonArgs::default()
                .set("query", query.as_str())
                .flag("regex", *regex)
                .flag("case_sensitive", *case_sensitive)
                .flag("whole_word", *whole_word)
                .opt_json("limit", limit.as_ref())
                .build(),
        ),
        DocAction::Outline { path } => ("doc_outline", json!({ "path": path })),
        DocAction::Ast { path } => ("doc_ast", json!({ "path": path })),
        DocAction::Frontmatter { path } => ("doc_frontmatter", json!({ "path": path })),
        DocAction::Backlinks { path } => ("doc_backlinks", json!({ "path": path })),
        DocAction::Diagnostics { path } => ("doc_diagnostics", json!({ "path": path })),
        DocAction::Create {
            path,
            content,
            content_file,
            stdin,
            overwrite,
            revision,
            dry_run,
        } => {
            let body = read_text_payload(
                content.as_deref(),
                content_file.as_deref(),
                *stdin,
                input,
                "--content",
            )?;
            (
                "doc_create",
                JsonArgs::default()
                    .set("path", path.as_str())
                    .set("content", body)
                    .flag("overwrite", *overwrite)
                    .opt_json("expected_revision", revision.as_ref())
                    .flag("dry_run", *dry_run)
                    .build(),
            )
        }
        DocAction::Apply {
            path,
            revision,
            edits_json,
            edits_file,
            stdin,
            format_touched,
            format_level,
            verify,
            dry_run,
        } => {
            let raw_json = read_text_payload(
                edits_json.as_deref(),
                edits_file.as_deref(),
                *stdin,
                input,
                "--edits-json",
            )?;
            let edits: Value = serde_json::from_str(&raw_json).map_err(|err| {
                CliError::Usage(format!("edits payload must be a JSON array: {err}"))
            })?;
            let omit_rev = revision.is_none() && edits_all_use_block_ref(&edits);
            let payload = doc_edits_payload_with_guards(
                path,
                *revision,
                edits,
                DocEditGuards {
                    dry_run: *dry_run,
                    format_touched: *format_touched,
                    format_level: *format_level,
                    verify: *verify,
                    omit_null_revision: omit_rev,
                },
            );
            ("doc_apply_edits", payload)
        }
        DocAction::Edit {
            path,
            revision,
            edits_json,
            format_touched,
            format_level,
            verify,
            dry_run,
        } => {
            let edits: Value = serde_json::from_str(edits_json).map_err(|err| {
                CliError::Usage(format!("--edits-json must be a JSON array: {err}"))
            })?;
            let omit_rev = revision.is_none() && edits_all_use_block_ref(&edits);
            let payload = doc_edits_payload_with_guards(
                path,
                *revision,
                edits,
                DocEditGuards {
                    dry_run: *dry_run,
                    format_touched: *format_touched,
                    format_level: *format_level,
                    verify: *verify,
                    omit_null_revision: omit_rev,
                },
            );
            ("doc_apply_edits", payload)
        }
        DocAction::Insert {
            path,
            revision,
            offset,
            line,
            block_ref,
            before,
            payload,
            dry_run,
        } => {
            let body = read_text_payload(
                payload.text.as_deref(),
                payload.text_file.as_deref(),
                payload.stdin,
                input,
                "--text",
            )?;
            if let Some(br) = block_ref {
                let pos = if *before { "before" } else { "after" };
                (
                    "doc_apply_edits",
                    doc_block_ref_edits_payload(
                        path,
                        *revision,
                        json!([{ "block_ref": br, "position": pos, "replacement": body }]),
                        *dry_run,
                    ),
                )
            } else {
                let range = if let Some(off) = offset {
                    json!({ "start": off, "end": off })
                } else if let Some(l) = line {
                    if *l == 0 {
                        return Err(CliError::Usage("--line is 1-based".to_owned()));
                    }
                    json!({
                        "start": { "line": l, "column": 0 },
                        "end": { "line": l, "column": 0 },
                    })
                } else {
                    return Err(CliError::Usage(
                        "provide --offset <BYTE>, --line <N>, or --block-ref <REF> for `pica doc insert`"
                            .to_owned(),
                    ));
                };
                (
                    "doc_apply_edits",
                    doc_edits_payload(
                        path,
                        *revision,
                        json!([{ "range": range, "replacement": body }]),
                        *dry_run,
                    ),
                )
            }
        }
        DocAction::Replace {
            path,
            revision,
            range,
            payload,
            dry_run,
        } => {
            let body = read_text_payload(
                payload.text.as_deref(),
                payload.text_file.as_deref(),
                payload.stdin,
                input,
                "--text",
            )?;
            if let Some(br) = &range.block_ref {
                (
                    "doc_apply_edits",
                    doc_block_ref_edits_payload(
                        path,
                        *revision,
                        json!([{ "block_ref": br, "position": "replace", "replacement": body }]),
                        *dry_run,
                    ),
                )
            } else {
                let range_val = build_edit_range(range, "replace")?;
                (
                    "doc_apply_edits",
                    doc_edits_payload(
                        path,
                        *revision,
                        json!([{ "range": range_val, "replacement": body }]),
                        *dry_run,
                    ),
                )
            }
        }
        DocAction::Delete {
            path,
            revision,
            range,
            dry_run,
        } => {
            if let Some(br) = &range.block_ref {
                (
                    "doc_apply_edits",
                    doc_block_ref_edits_payload(
                        path,
                        *revision,
                        json!([{ "block_ref": br, "position": "delete" }]),
                        *dry_run,
                    ),
                )
            } else {
                let range_val = build_edit_range(range, "delete")?;
                (
                    "doc_apply_edits",
                    doc_edits_payload(
                        path,
                        *revision,
                        json!([{ "range": range_val, "replacement": "" }]),
                        *dry_run,
                    ),
                )
            }
        }
        DocAction::EditSection {
            path,
            revision,
            section,
            block_ref,
            op,
            markdown,
            markdown_file,
            stdin,
            dry_run,
        } => {
            let body = read_text_payload(
                markdown.as_deref(),
                markdown_file.as_deref(),
                *stdin,
                input,
                "--markdown",
            )?;
            let mut builder = JsonArgs::default()
                .set("path", path.as_str())
                .set("mode", op.as_str())
                .set("markdown", body)
                .flag("dry_run", *dry_run);
            if let Some(br) = block_ref {
                builder = builder.set("block_ref", br.as_str());
                if let Some(rev) = revision {
                    builder = builder.set("expected_revision", *rev);
                }
            } else if let Some(sec) = section {
                builder = builder
                    .set("section_slug", sec.as_str())
                    .set("expected_revision", json!(revision));
            } else {
                return Err(CliError::Usage(
                    "provide --section <SLUG> or --block-ref <REF> for `pica doc edit-section`"
                        .to_owned(),
                ));
            }
            ("doc_edit_section", builder.build())
        }
        DocAction::SetFrontmatter {
            path,
            revision,
            title,
            summary,
            slug,
            tags,
            patch_json,
            remove_keys,
            dry_run,
        } => {
            let mut patch: Map<String, Value> = match patch_json {
                Some(raw) => serde_json::from_str(raw).map_err(|err| {
                    CliError::Usage(format!("--patch-json must be a JSON object: {err}"))
                })?,
                None => Map::new(),
            };
            if let Some(t) = title {
                patch.insert("title".to_owned(), Value::String(t.clone()));
            }
            if let Some(s) = summary {
                patch.insert("summary".to_owned(), Value::String(s.clone()));
            }
            if let Some(sl) = slug {
                patch.insert("slug".to_owned(), Value::String(sl.clone()));
            }
            if !tags.is_empty() {
                let normalized: Vec<Value> = tags
                    .iter()
                    .map(|raw| raw.trim().trim_start_matches('#').trim())
                    .filter(|s| !s.is_empty())
                    .map(|s| Value::String(s.to_owned()))
                    .collect();
                patch.insert("tags".to_owned(), Value::Array(normalized));
            }
            (
                "doc_update_frontmatter",
                JsonArgs::default()
                    .set("path", path.as_str())
                    .set("expected_revision", json!(revision))
                    .set("patch", Value::Object(patch))
                    .set("remove_keys", json!(remove_keys))
                    .flag("dry_run", *dry_run)
                    .build(),
            )
        }
        DocAction::Fix {
            path,
            revision,
            dry_run,
        } => (
            "doc_apply_lint_fixes",
            JsonArgs::default()
                .set("path", path.as_str())
                .set("expected_revision", json!(revision))
                .flag("dry_run", *dry_run)
                .build(),
        ),
        DocAction::Rename {
            from,
            to,
            no_update_links,
            allow_incomplete,
            dry_run,
        } => (
            "doc_rename",
            JsonArgs::default()
                .set("from_path", from.as_str())
                .set("to_path", to.as_str())
                .set("update_links", !no_update_links)
                .set("allow_incomplete", *allow_incomplete)
                .flag("dry_run", *dry_run)
                .build(),
        ),
    };

    let (data, _live) = match dispatch_live_or_headless_detailed(&args.conn, command, payload) {
        Ok(res) => res,
        Err(ControlDispatchError::StaleRef(stale)) => {
            return emit_stale_ref(&stale, args.conn.json, output);
        }
        Err(ControlDispatchError::VerifyFailed(verify_err)) => {
            return emit_verify_failed(&verify_err, args.conn.json, output);
        }
        Err(ControlDispatchError::Cli(err)) => return Err(err),
    };
    if args.conn.json {
        write_json_pretty(output, &data)?;
        return Ok(Outcome::Success);
    }

    match &args.action {
        DocAction::Read { .. } => {
            if let Some(content) = data.get("text").and_then(Value::as_str) {
                output
                    .write_all(content.as_bytes())
                    .map_err(|e| CliError::io("writing output", e))?;
                if !content.ends_with('\n') {
                    writeln!(output).map_err(|e| CliError::io("writing output", e))?;
                }
            } else {
                write_json_pretty(output, &data)?;
            }
        }
        DocAction::List { .. } => {
            if let Some(entries) = data.get("entries").and_then(Value::as_array) {
                for entry in entries {
                    let kind = entry.get("kind").and_then(Value::as_str).unwrap_or("file");
                    let path = entry.get("path").and_then(Value::as_str).unwrap_or("");
                    let suffix = if kind == "dir" || kind == "directory" {
                        "/"
                    } else {
                        ""
                    };
                    writeln!(output, "{path}{suffix}")
                        .map_err(|e| CliError::io("writing output", e))?;
                }
            } else {
                write_json_pretty(output, &data)?;
            }
        }
        DocAction::Tags { .. } => {
            if let Some(tags) = data.get("tags").and_then(Value::as_array) {
                if tags.is_empty() {
                    writeln!(output, "no tags found")
                        .map_err(|e| CliError::io("writing output", e))?;
                } else {
                    for entry in tags {
                        let tag = entry.get("tag").and_then(Value::as_str).unwrap_or("");
                        let count = entry.get("count").and_then(Value::as_u64).unwrap_or(0);
                        let docs = entry
                            .get("document_count")
                            .and_then(Value::as_u64)
                            .unwrap_or(0);
                        writeln!(output, "#{tag}  ({count} uses across {docs} docs)")
                            .map_err(|e| CliError::io("writing output", e))?;
                    }
                }
            } else {
                write_json_pretty(output, &data)?;
            }
        }
        DocAction::Outline { .. } => {
            if let Some(headings) = data.get("headings").and_then(Value::as_array) {
                for heading in headings {
                    let level = heading.get("level").and_then(Value::as_u64).unwrap_or(1) as usize;
                    let title = heading
                        .get("title")
                        .or_else(|| heading.get("text"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let slug = heading.get("slug").and_then(Value::as_str).unwrap_or("");
                    let hashes = "#".repeat(level.clamp(1, 6));
                    if let Some(block_ref) = heading.get("block_ref").and_then(Value::as_str) {
                        writeln!(output, "{hashes} {title}  [{slug}]  {block_ref}")
                            .map_err(|e| CliError::io("writing output", e))?;
                    } else {
                        writeln!(output, "{hashes} {title}  [{slug}]")
                            .map_err(|e| CliError::io("writing output", e))?;
                    }
                }
            } else {
                write_json_pretty(output, &data)?;
            }
        }
        _ => write_json_pretty(output, &data)?,
    }
    Ok(Outcome::Success)
}

fn desktop_running_for(conn: &ControlConnArgs) -> bool {
    resolve_endpoint(conn.ipc_dir.as_deref()).is_ok_and(|ep| ep.is_primary_running())
}

/// Zero-CST, zero-`BlockIndex`, zero-JSON plain-text fast path for headless
/// `pica doc read <PATH> [--start-line N --end-line M]`.
fn run_headless_plain_read(
    workspace: &Path,
    raw_path: &str,
    start_line: Option<u64>,
    end_line: Option<u64>,
    output: &mut dyn Write,
) -> Result<Outcome, CliError> {
    if let (Some(start), Some(end)) = (start_line, end_line) {
        if start == 0 || end == 0 {
            return Err(CliError::CommandFailed {
                code: "INVALID_ARGUMENT".to_owned(),
                message: "lines are 1-based".to_owned(),
            });
        }
        if start > end {
            return Err(CliError::CommandFailed {
                code: "INVALID_ARGUMENT".to_owned(),
                message: "line_range.start is after line_range.end".to_owned(),
            });
        }
    }
    let session = WorkspaceSession::open_unwatched(workspace, WorkspaceConfig::default())?;
    let path = session.resolve(raw_path)?;
    if !path.is_markdown() {
        return Err(CliError::CommandFailed {
            code: "INVALID_PATH".to_owned(),
            message: format!("not a Markdown file (.md, .markdown): {path}"),
        });
    }
    if !session.is_listed(&path)? {
        return Err(CliError::CommandFailed {
            code: "NOT_FOUND".to_owned(),
            message: format!("not found: {path}"),
        });
    }
    let abs = session.absolute(&path);
    let raw = fs::read(&abs).map_err(|source| CliError::io(format!("reading {path}"), source))?;
    let (rope, _meta) =
        BufferMetadata::decode(&raw).map_err(|source| CliError::Decode { path: abs, source })?;
    let range = if let (Some(start), Some(end)) = (start_line, end_line) {
        let row_start = |row: u64| {
            u32::try_from(row)
                .ok()
                .and_then(|r| rope.line_range(r))
                .map(|r| r.start)
        };
        match row_start(start.saturating_sub(1)) {
            None => rope.end()..rope.end(),
            Some(s) => {
                let e = row_start(end).unwrap_or_else(|| rope.end());
                s..e
            }
        }
    } else {
        BufferOffset::ZERO..rope.end()
    };
    const MAX_READ_BYTES: usize = 1 << 20;
    let end = if BufferOffset::range_len(&range) <= MAX_READ_BYTES {
        range.end
    } else {
        let mut cut = range.start + MAX_READ_BYTES;
        while cut > range.start && !rope.is_char_boundary(cut) {
            cut = cut.saturating_sub(1);
        }
        cut
    };
    let slice = rope.slice(range.start..end);
    output
        .write_all(slice.as_bytes())
        .map_err(|e| CliError::io("writing output", e))?;
    if !slice.ends_with('\n') {
        writeln!(output).map_err(|e| CliError::io("writing output", e))?;
    }
    Ok(Outcome::Success)
}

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
fn run_call_stdio(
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

/// Runs `pica call <COMMAND>` or persistent NDJSON `pica call --stdio`.
pub fn run_call(
    args: &CallArgs,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> Result<Outcome, CliError> {
    if args.stdio {
        return run_call_stdio(args, input, output);
    }
    let command = args.command.as_deref().ok_or_else(|| {
        CliError::Usage("provide a <COMMAND> name or pass `--stdio` for NDJSON RPC".to_owned())
    })?;
    let mut obj: Map<String, Value> = match &args.args_json {
        Some(raw) => serde_json::from_str(raw)
            .map_err(|err| CliError::Usage(format!("--args-json must be a JSON object: {err}")))?,
        None => Map::new(),
    };
    if args.dry_run {
        obj.insert("dry_run".to_owned(), Value::Bool(true));
    }
    if args.atomic {
        obj.insert("atomic".to_owned(), Value::Bool(true));
    }
    let payload = Value::Object(obj);
    let is_live_only = command.starts_with("ui_") || command.starts_with("editor_");
    let data = if is_live_only {
        let hint = if matches!(
            command,
            "ui_status" | "ui_open" | "ui_focus" | "ui_audit" | "ui_reload_settings"
        ) {
            None
        } else {
            Some(canonical_dir(&args.conn.workspace))
        };
        dispatch_live_only(&args.conn, hint, command, payload)?
    } else {
        match dispatch_live_or_headless_detailed(&args.conn, command, payload) {
            Ok((data, _)) => data,
            Err(ControlDispatchError::StaleRef(stale)) => {
                return emit_stale_ref(&stale, true, output);
            }
            Err(ControlDispatchError::VerifyFailed(verify_err)) => {
                return emit_verify_failed(&verify_err, true, output);
            }
            Err(ControlDispatchError::Cli(err)) => return Err(err),
        }
    };
    write_json_pretty(output, &data)?;
    Ok(Outcome::Success)
}
