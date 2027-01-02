//! Off-thread CoW snapshot execution for read-only live semantic commands (#31).
//!
//! Capturing a [`DocReadSnapshot`], [`WorkspaceSnapshot`], or
//! [`WorkspaceDiagnosticsSnapshot`] on the Rune UI thread takes `O(1)` time
//! (CoW `Rope` + `SyntaxTree` clones, zero disk I/O, zero parsing, zero JSON
//! serialization) and returns `false` from `AppHandle::update_if` so zero extra
//! UI frames are drawn. All query execution, CST indexing, Pandoc AST conversion,
//! diagnostics, and JSON serialization run off-thread on the IPC worker thread.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use pica_buffer::{Revision, Rope};
use pica_markdown::{BlockIndex, LintConfig, SyntaxTree};
use pica_workspace::{
    AnalysisSnapshot, DiskState, DocumentId, LoadedDocument, OpenStart, StagedOpen,
    WorkspaceConfig, WorkspaceDiagnosticFile, WorkspaceDiagnosticReport,
    WorkspaceDiagnosticsCancel, WorkspaceDiagnosticsSnapshot, WorkspacePath, WorkspaceSnapshot,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::{ErrorCode, ToolError, ToolFailure};
use crate::gate::DocGate;
use crate::revision::RevisionToken;
use crate::sections::outline_value_from_parts;
use crate::server::AgentServer;
use crate::tools::doc_diagnostics::run_doc_diagnostics_parts;
use crate::tools::doc_read::run_doc_read_snapshot;
use crate::tools::doc_verify::run_doc_verify_snapshot;
use crate::tools::workspace_diagnostics::{self, publish_report};
use crate::tools::workspace_search_structured::run_workspace_search_structured_snapshot;
use crate::tools::workspace_tags::run_workspace_tags_snapshot;
use crate::verify_support::enrich_diagnostic_json;
use crate::views::{ast_value_from_parts, backlinks_value};

/// Immutable `O(1)` CoW snapshot of a single open document plus workspace
/// metadata, `Send` across threads for off-thread read execution.
#[derive(Clone, Debug)]
pub struct DocReadSnapshot {
    /// Canonical workspace-relative path.
    pub path: WorkspacePath,
    /// Stable server-wide revision token allocated in `AgentServer::ledger`.
    pub revision: RevisionToken,
    /// Underlying editor session revision.
    pub doc_revision: Revision,
    /// Whether the document has unsaved edits in memory.
    pub dirty: bool,
    /// CoW immutable document text.
    pub text: Rope,
    /// CoW immutable lossless CST.
    pub syntax: SyntaxTree,
    /// Workspace root path.
    pub workspace_root: PathBuf,
    /// Workspace configuration (dialect, ignore rules).
    pub workspace_config: WorkspaceConfig,
    /// Active workspace lint configuration.
    pub lint: LintConfig,
}

/// Outcome of preparing a single-document read on the UI thread.
pub enum PreparedDocRead {
    /// Document was already open; CoW snapshot is immediately ready for off-thread execution.
    Ready(Box<DocReadSnapshot>),
    /// Document is not yet open; load & parse it off-thread via [`StagedOpen::load`]
    /// and then call [`AgentServer::finish_staged_doc_snapshot`].
    NeedsLoad(StagedOpen),
}

/// Pre-enriched diagnostics for one problem file computed off-thread during
/// `workspace_diagnostics`, waiting only for `O(1)` UI-thread revision verification.
pub struct PrebuiltDiagnosticFile {
    file: WorkspaceDiagnosticFile,
    enriched_diagnostics: Vec<Value>,
}

/// Whole-workspace diagnostics scan + off-thread JSON enrichment awaiting
/// `O(1)` revision token binding on the UI thread.
pub struct PrebuiltWorkspaceDiagnostics {
    report: WorkspaceDiagnosticReport,
    prebuilt: Vec<(WorkspacePath, PrebuiltDiagnosticFile)>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathOnlyArgs {
    #[serde(rename = "path")]
    _path: String,
}

fn map_tool_error(error: ToolError) -> ToolFailure {
    match error {
        ToolError::Failed(failure) => failure,
        ToolError::InvalidParams(message) => ToolFailure::new(ErrorCode::InvalidArgument, message),
    }
}

impl AgentServer {
    /// Prepares a single-document read on the UI thread without performing any
    /// disk read or CST parse on the UI thread.
    ///
    /// If the document is already open in memory, captures an `O(1)` CoW
    /// [`DocReadSnapshot`]. Otherwise returns [`PreparedDocRead::NeedsLoad`] so
    /// the IPC worker thread can read & parse the file off-thread.
    ///
    /// # Errors
    ///
    /// Returns [`ToolFailure`] on invalid/unlisted/non-Markdown paths or disk conflicts.
    pub fn prepare_doc_read_snapshot(
        &mut self,
        raw_path: &str,
    ) -> Result<PreparedDocRead, ToolFailure> {
        let path = self.workspace.resolve(raw_path)?;
        if !path.is_markdown() {
            return Err(ToolFailure::new(
                ErrorCode::InvalidPath,
                format!("not a Markdown file (.md, .markdown): {path}"),
            ));
        }
        if !self.workspace.is_listed(&path)? {
            return Err(ToolFailure::new(
                ErrorCode::NotFound,
                format!("not found: {path}"),
            ));
        }
        if let Some(id) = self.workspace.find_open(&path) {
            let snap = self.capture_open_doc_snapshot(path, id)?;
            return Ok(PreparedDocRead::Ready(Box::new(snap)));
        }
        match self.workspace.begin_open(&path)? {
            OpenStart::Ready(id) => {
                let snap = self.capture_open_doc_snapshot(path, id)?;
                Ok(PreparedDocRead::Ready(Box::new(snap)))
            }
            OpenStart::Load(staged) => Ok(PreparedDocRead::NeedsLoad(staged)),
        }
    }

    /// Registers a document loaded off-thread via [`StagedOpen::load`] into
    /// `WorkspaceSession` + `DocumentCache` + `RevisionLedger` in `O(1)` and
    /// captures its CoW [`DocReadSnapshot`].
    ///
    /// # Errors
    ///
    /// Returns [`ToolFailure`] if the file vanished or changed while loading.
    pub fn finish_staged_doc_snapshot(
        &mut self,
        loaded: LoadedDocument,
    ) -> Result<DocReadSnapshot, ToolFailure> {
        let open_count_before = self.workspace.open_documents().count();
        let id = self.workspace.finish_open(loaded)?;
        let freshly_added = self.workspace.open_documents().count() > open_count_before;
        if freshly_added {
            self.cache.track(id);
        }
        self.cache.touch(id);
        let path = self
            .workspace
            .document_path(id)
            .cloned()
            .ok_or_else(crate::gate::missing_document)?;
        let snap = self.build_snapshot_from_id(path, id)?;
        self.tidy();
        Ok(snap)
    }

    fn capture_open_doc_snapshot(
        &mut self,
        path: WorkspacePath,
        id: DocumentId,
    ) -> Result<DocReadSnapshot, ToolFailure> {
        let final_id = match self.workspace.reconcile_with_disk(id)? {
            DiskState::Unchanged => id,
            DiskState::Reloaded(fresh) => {
                self.cache.replace(id, fresh);
                fresh
            }
            DiskState::Diverged => {
                return Err(ToolFailure::new(
                    ErrorCode::DiskConflict,
                    format!(
                        "{path} changed on disk while the editor holds unsaved changes; \
                         the user has to resolve this first"
                    ),
                ));
            }
        };
        self.cache.touch(final_id);
        self.build_snapshot_from_id(path, final_id)
    }

    fn build_snapshot_from_id(
        &mut self,
        path: WorkspacePath,
        id: DocumentId,
    ) -> Result<DocReadSnapshot, ToolFailure> {
        let doc = self
            .workspace
            .document(id)
            .ok_or_else(crate::gate::missing_document)?;
        let doc_revision = doc.revision();
        let dirty = doc.is_dirty();
        let text = doc.text().clone();
        let syntax = doc.syntax().clone();
        let workspace_root = self.workspace.root().to_path_buf();
        let workspace_config = *self.workspace.config();
        let lint = self.workspace.lint_config().clone();
        let revision = self.ledger.token(id, doc_revision);
        Ok(DocReadSnapshot {
            path,
            revision,
            doc_revision,
            dirty,
            text,
            syntax,
            workspace_root,
            workspace_config,
            lint,
        })
    }

    /// Finalizes a [`PrebuiltWorkspaceDiagnostics`] scan on the UI thread in
    /// `O(problem_files)` time, assigning live revision tokens without
    /// rebuilding `BlockIndex` or re-enriching diagnostics on the UI thread.
    ///
    /// # Errors
    ///
    /// Returns [`ToolFailure`] only on unexpected internal errors.
    pub fn finalize_workspace_diagnostics(
        &mut self,
        prebuilt: PrebuiltWorkspaceDiagnostics,
    ) -> Result<Value, ToolFailure> {
        let mut prebuilt_map: std::collections::HashMap<WorkspacePath, PrebuiltDiagnosticFile> =
            prebuilt.prebuilt.into_iter().collect();
        let mut gate = DocGate::new(
            &mut self.workspace,
            &mut self.ledger,
            &mut self.cache,
            &mut self.export,
        );

        let mut files = Vec::new();
        let mut stale = Vec::new();
        let mut errors = Vec::new();
        let mut problem_count = 0_u64;
        let scanned_files = prebuilt.report.files.len();

        for file in prebuilt.report.files {
            if file.diagnostics.is_empty() {
                if let Some(id) = file.document {
                    match gate.workspace.document(id) {
                        Some(document) if document.revision() == file.revision => {}
                        Some(document) => {
                            let revision = gate.ledger.token(id, document.revision()).get();
                            stale.push(json!({
                                "path": file.path.as_str(),
                                "code": ErrorCode::RevisionConflict.as_str(),
                                "message": "the source changed after the background scan; scan again",
                                "current_revision": revision,
                            }));
                        }
                        None => stale.push(json!({
                            "path": file.path.as_str(),
                            "code": ErrorCode::RevisionConflict.as_str(),
                            "message": "the source changed after the background scan; scan again",
                            "current_revision": Value::Null,
                        })),
                    }
                }
                continue;
            }

            if let Some(pre) = prebuilt_map.remove(&file.path) {
                match gate.open(file.path.as_str()) {
                    Ok(opened) => {
                        let same = gate.session(opened.id).is_ok_and(|document| {
                            document.revision() == pre.file.revision
                                && pre.file.source.same_content(&document.to_bytes())
                        });
                        if same {
                            let count =
                                u64::try_from(pre.file.diagnostics.len()).unwrap_or(u64::MAX);
                            problem_count += count;
                            files.push(json!({
                                "path": opened.path.as_str(),
                                "revision": opened.revision.get(),
                                "diagnostics": pre.enriched_diagnostics,
                                "has_safe_fixes": pre.file.has_safe_fixes(),
                            }));
                        } else {
                            stale.push(json!({
                                "path": file.path.as_str(),
                                "code": ErrorCode::RevisionConflict.as_str(),
                                "message": "the source changed after the background scan; scan again",
                                "current_revision": opened.revision.get(),
                            }));
                        }
                    }
                    Err(failure) => {
                        errors.push(json!({
                            "path": file.path.as_str(),
                            "code": failure.code.as_str(),
                            "message": failure.message,
                        }));
                    }
                }
            } else {
                // Fallback if snapshot could not enrich this file off-thread.
                let fallback_report = WorkspaceDiagnosticReport {
                    files: vec![file],
                    skipped: Vec::new(),
                    cancelled: false,
                };
                if let Ok(val) = publish_report(&mut gate, fallback_report, &BTreeSet::new()) {
                    if let Some(arr) = val.get("files").and_then(Value::as_array) {
                        files.extend(arr.iter().cloned());
                    }
                    if let Some(arr) = val.get("stale").and_then(Value::as_array) {
                        stale.extend(arr.iter().cloned());
                    }
                    if let Some(arr) = val.get("errors").and_then(Value::as_array) {
                        errors.extend(arr.iter().cloned());
                    }
                    problem_count += val
                        .get("problem_count")
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                }
            }
        }
        self.tidy();

        let complete = !prebuilt.report.cancelled
            && prebuilt.report.skipped.is_empty()
            && stale.is_empty()
            && errors.is_empty();
        let skipped: Vec<&str> = prebuilt
            .report
            .skipped
            .iter()
            .map(WorkspacePath::as_str)
            .collect();
        Ok(json!({
            "files": files,
            "problem_count": problem_count,
            "scanned_files": scanned_files,
            "skipped": skipped,
            "stale": stale,
            "errors": errors,
            "cancelled": prebuilt.report.cancelled,
            "complete": complete,
        }))
    }
}

/// Executes `doc_read` off-thread over a captured [`DocReadSnapshot`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid arguments or stale `block_ref`.
pub fn exec_doc_read(snap: &DocReadSnapshot, args: Value) -> Result<Value, ToolFailure> {
    run_doc_read_snapshot(
        snap.path.as_str(),
        snap.revision,
        snap.dirty,
        &snap.text,
        &snap.syntax,
        args,
    )
    .map_err(map_tool_error)
}

/// Executes `doc_outline` off-thread over a captured [`DocReadSnapshot`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid arguments.
pub fn exec_doc_outline(snap: &DocReadSnapshot, args: Value) -> Result<Value, ToolFailure> {
    let _: PathOnlyArgs = serde_json::from_value(args)
        .map_err(|err| ToolFailure::new(ErrorCode::InvalidArgument, err.to_string()))?;
    Ok(outline_value_from_parts(
        snap.path.as_str(),
        snap.revision,
        &snap.text,
        &snap.syntax,
    ))
}

/// Executes `doc_ast` off-thread over a captured [`DocReadSnapshot`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid arguments.
pub fn exec_doc_ast(snap: &DocReadSnapshot, args: Value) -> Result<Value, ToolFailure> {
    let _: PathOnlyArgs = serde_json::from_value(args)
        .map_err(|err| ToolFailure::new(ErrorCode::InvalidArgument, err.to_string()))?;
    Ok(ast_value_from_parts(
        &snap.path,
        snap.revision,
        &snap.text,
        &snap.syntax,
    ))
}

/// Executes `doc_diagnostics` off-thread over a captured [`DocReadSnapshot`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid arguments or stale `block_ref`.
pub fn exec_doc_diagnostics(snap: &DocReadSnapshot, args: Value) -> Result<Value, ToolFailure> {
    let async_diags = AnalysisSnapshot::for_trial(
        snap.workspace_root.clone(),
        snap.workspace_config,
        snap.path.clone(),
        snap.doc_revision,
        snap.text.clone(),
        snap.syntax.clone(),
    )
    .check_with_lints(&snap.lint);
    run_doc_diagnostics_parts(
        snap.path.as_str(),
        snap.revision,
        &snap.text,
        &snap.syntax,
        &async_diags.diagnostics,
        args,
    )
    .map_err(map_tool_error)
}

/// Executes `doc_backlinks` off-thread over a captured [`DocReadSnapshot`] +
/// [`WorkspaceSnapshot`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid arguments.
pub fn exec_doc_backlinks(
    snap: &DocReadSnapshot,
    ws_snapshot: &WorkspaceSnapshot,
    args: Value,
) -> Result<Value, ToolFailure> {
    let _: PathOnlyArgs = serde_json::from_value(args)
        .map_err(|err| ToolFailure::new(ErrorCode::InvalidArgument, err.to_string()))?;
    let index = ws_snapshot.index();
    Ok(backlinks_value(&snap.path, snap.revision, &index))
}

/// Executes `workspace_search_structured` off-thread over a captured [`WorkspaceSnapshot`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid query or regex arguments.
pub fn exec_workspace_search_structured(
    ws_snapshot: &WorkspaceSnapshot,
    workspace_root: &Path,
    args: Value,
) -> Result<Value, ToolFailure> {
    run_workspace_search_structured_snapshot(ws_snapshot, workspace_root, args)
        .map_err(map_tool_error)
}

/// Executes `workspace_tags` off-thread over a captured [`WorkspaceSnapshot`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid arguments.
pub fn exec_workspace_tags(
    ws_snapshot: &WorkspaceSnapshot,
    workspace_root: &Path,
    args: Value,
) -> Result<Value, ToolFailure> {
    run_workspace_tags_snapshot(ws_snapshot, workspace_root, args).map_err(map_tool_error)
}

/// Executes `doc_verify` off-thread over captured [`WorkspaceDiagnosticsSnapshot`] +
/// [`WorkspaceSnapshot`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid arguments, missing path, or stale `block_ref`.
#[allow(clippy::too_many_arguments)]
pub fn exec_doc_verify(
    diag_snap: &WorkspaceDiagnosticsSnapshot,
    ws_snap: &WorkspaceSnapshot,
    workspace_root: &Path,
    lint: &LintConfig,
    config: WorkspaceConfig,
    resolved_targets: Option<Vec<WorkspacePath>>,
    args: Value,
) -> Result<Value, ToolFailure> {
    run_doc_verify_snapshot(
        diag_snap,
        ws_snap,
        workspace_root,
        lint,
        config,
        resolved_targets,
        args,
    )
    .map_err(map_tool_error)
}

/// Runs the parallel `workspace_diagnostics` scan and pre-enriches diagnostics
/// JSON off-thread, ready for `O(1)` revision binding via
/// [`AgentServer::finalize_workspace_diagnostics`].
///
/// # Errors
///
/// Returns [`ToolFailure`] on invalid arguments.
pub fn scan_workspace_diagnostics_off_thread(
    diag_snap: &WorkspaceDiagnosticsSnapshot,
    ws_snap: &WorkspaceSnapshot,
    args: Value,
) -> Result<PrebuiltWorkspaceDiagnostics, ToolFailure> {
    workspace_diagnostics::validate_args(args).map_err(map_tool_error)?;
    let report = diag_snap.scan(&WorkspaceDiagnosticsCancel::new());
    let mut prebuilt = Vec::new();
    for file in &report.files {
        if file.diagnostics.is_empty() {
            continue;
        }
        if let Some((rope, syntax)) = ws_snap.parsed_document(&file.path) {
            let blocks = BlockIndex::build(&syntax, &rope);
            let enriched: Vec<Value> = file
                .diagnostics
                .iter()
                .map(|diag| enrich_diagnostic_json(Some(file.path.as_str()), &rope, &blocks, diag))
                .collect();
            prebuilt.push((
                file.path.clone(),
                PrebuiltDiagnosticFile {
                    file: file.clone(),
                    enriched_diagnostics: enriched,
                },
            ));
        }
    }
    Ok(PrebuiltWorkspaceDiagnostics { report, prebuilt })
}
