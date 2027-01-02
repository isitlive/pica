//! `doc_verify`: unified verification gate combining Markdown structural/lint
//! checks, LaTeX, Mermaid, local broken links, custom syntax conflicts, and
//! CST formatting checks against live or disk-backed workspace documents.

use std::collections::HashSet;
use std::path::Path;

use pica_buffer::BufferMetadata;
use pica_editor::DocumentSession;
use pica_markdown::LintConfig;
use pica_workspace::{
    AnalysisSnapshot, WorkspaceConfig, WorkspaceDiagnosticsCancel, WorkspaceDiagnosticsSnapshot,
    WorkspacePath, WorkspaceSnapshot,
};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Tool, ToolContext, ToolKind, parse_args};
use crate::error::{ErrorCode, ToolError, ToolFailure};
use crate::verify_support::{
    DocumentVerifyReport, VerifyCategoryCounts, VerifyDocOptions, check_workspace_syntax_conflicts,
    parse_format_level, resolve_block_ref, verify_one_document, verify_scanned_files_parallel,
};

pub(super) struct DocVerify;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Args {
    #[serde(default)]
    pub(crate) path: Option<String>,
    #[serde(default)]
    pub(crate) paths: Option<Vec<String>>,
    #[serde(default)]
    pub(crate) block_ref: Option<String>,
    #[serde(default)]
    pub(crate) format_level: Option<u8>,
    #[serde(default)]
    pub(crate) check_format: Option<bool>,
}

impl Tool for DocVerify {
    fn name(&self) -> &'static str {
        "doc_verify"
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Read
    }

    fn call(&self, ctx: &mut ToolContext<'_>, args: Value) -> Result<Value, ToolError> {
        let args: Args = parse_args(args)?;
        let level_num = args.format_level.unwrap_or(1);
        let format_level = parse_format_level(level_num).map_err(ToolError::InvalidParams)?;
        let check_format = args.check_format.unwrap_or(true);

        let mut target_paths: Vec<WorkspacePath> = Vec::new();
        if let Some(ref single) = args.path {
            target_paths.push(ctx.gate.workspace.resolve(single)?);
        }
        if let Some(ref list) = args.paths {
            for raw in list {
                target_paths.push(ctx.gate.workspace.resolve(raw)?);
            }
        }
        let whole_workspace = target_paths.is_empty();
        target_paths.sort();
        target_paths.dedup();

        if args.block_ref.is_some() && (whole_workspace || target_paths.len() != 1) {
            return Err(ToolError::InvalidParams(
                "block_ref requires exactly one target path".to_owned(),
            ));
        }

        // Single-file (or `--block-ref`) path: direct single-document verification.
        if !whole_workspace && target_paths.len() == 1 {
            let rel = &target_paths[0];
            let syntax = check_workspace_syntax_conflicts(ctx.gate.workspace.root());
            let opened = ctx.gate.open(rel.as_str())?;
            let set = ctx.gate.diagnostics(opened.id)?;
            let doc = ctx.gate.session(opened.id)?;
            let (block_span, scoped_ref) = if let Some(ref raw_ref) = args.block_ref {
                let block = resolve_block_ref(doc, raw_ref)?;
                (Some(block.range), Some(block.block_ref))
            } else {
                (None, None)
            };
            let report = verify_one_document(
                rel.as_str(),
                ctx.gate.workspace.lint_config(),
                doc,
                &set,
                VerifyDocOptions {
                    block_span: block_span.as_ref(),
                    scoped_block_ref: scoped_ref,
                    format_level,
                    check_format,
                },
            );
            return Ok(build_verify_payload(
                level_num,
                check_format,
                &syntax,
                vec![report],
            ));
        }

        // Multi-file or whole-workspace verification: route through the parallel
        // `diagnostics_snapshot().scan()` pipeline instead of serial `gate.open`.
        let diag_snap = ctx.gate.workspace.diagnostics_snapshot();
        let ws_snap = ctx.gate.workspace.snapshot();
        let root = ctx.gate.workspace.root().to_path_buf();
        let lint = ctx.gate.workspace.lint_config().clone();
        let config = *ctx.gate.workspace.config();
        run_doc_verify_snapshot_resolved(
            &diag_snap,
            &ws_snap,
            &root,
            &lint,
            config,
            if whole_workspace {
                None
            } else {
                Some(target_paths)
            },
            None,
            level_num,
            format_level,
            check_format,
        )
    }
}

/// Runs `doc_verify` completely off-thread over an immutable snapshot pair.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_doc_verify_snapshot(
    diag_snap: &WorkspaceDiagnosticsSnapshot,
    ws_snap: &WorkspaceSnapshot,
    root: &Path,
    lint: &LintConfig,
    config: WorkspaceConfig,
    resolved_targets: Option<Vec<WorkspacePath>>,
    args: Value,
) -> Result<Value, ToolError> {
    let args: Args = parse_args(args)?;
    let level_num = args.format_level.unwrap_or(1);
    let format_level = parse_format_level(level_num).map_err(ToolError::InvalidParams)?;
    let check_format = args.check_format.unwrap_or(true);
    if args.block_ref.is_some()
        && resolved_targets
            .as_ref()
            .is_none_or(|targets| targets.len() != 1)
    {
        return Err(ToolError::InvalidParams(
            "block_ref requires exactly one target path".to_owned(),
        ));
    }
    run_doc_verify_snapshot_resolved(
        diag_snap,
        ws_snap,
        root,
        lint,
        config,
        resolved_targets,
        args.block_ref.as_deref(),
        level_num,
        format_level,
        check_format,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_doc_verify_snapshot_resolved(
    diag_snap: &WorkspaceDiagnosticsSnapshot,
    ws_snap: &WorkspaceSnapshot,
    root: &Path,
    lint: &LintConfig,
    config: WorkspaceConfig,
    resolved_targets: Option<Vec<WorkspacePath>>,
    block_ref: Option<&str>,
    level_num: u8,
    format_level: pica_editor::format::FormatLevel,
    check_format: bool,
) -> Result<Value, ToolError> {
    let syntax = check_workspace_syntax_conflicts(root);

    // Single explicit file fast path: analyze only that file instead of scanning the workspace.
    if let Some(ref targets) = resolved_targets
        && targets.len() == 1
    {
        let rel = &targets[0];
        if !rel.is_markdown() {
            return Err(ToolFailure::new(
                ErrorCode::InvalidPath,
                format!("not a Markdown file (.md, .markdown): {rel}"),
            )
            .into());
        }
        let Some((rope, tree)) = ws_snap.parsed_document(rel) else {
            return Err(ToolFailure::new(ErrorCode::NotFound, format!("not found: {rel}")).into());
        };
        let async_diags = AnalysisSnapshot::for_trial(
            root.to_path_buf(),
            config,
            rel.clone(),
            pica_buffer::Revision::default(),
            rope.clone(),
            tree,
        )
        .check_with_lints(lint);
        let doc = DocumentSession::new(rope, BufferMetadata::default(), config.dialect);
        let (block_span, scoped_ref) = if let Some(raw_ref) = block_ref {
            let block = resolve_block_ref(&doc, raw_ref)?;
            (Some(block.range), Some(block.block_ref))
        } else {
            (None, None)
        };
        let report = verify_one_document(
            rel.as_str(),
            lint,
            &doc,
            &async_diags.diagnostics,
            VerifyDocOptions {
                block_span: block_span.as_ref(),
                scoped_block_ref: scoped_ref,
                format_level,
                check_format,
            },
        );
        return Ok(build_verify_payload(
            level_num,
            check_format,
            &syntax,
            vec![report],
        ));
    }

    let scan_report = diag_snap.scan(&WorkspaceDiagnosticsCancel::new());
    let selected: Vec<&pica_workspace::WorkspaceDiagnosticFile> =
        if let Some(ref targets) = resolved_targets {
            let filter: HashSet<&WorkspacePath> = targets.iter().collect();
            let matched: Vec<_> = scan_report
                .files
                .iter()
                .filter(|f| filter.contains(&f.path))
                .collect();
            if matched.len() < targets.len() {
                // Report missing/non-markdown target cleanly if one was requested explicitly.
                for target in targets {
                    if !target.is_markdown() {
                        return Err(ToolFailure::new(
                            ErrorCode::InvalidPath,
                            format!("not a Markdown file (.md, .markdown): {target}"),
                        )
                        .into());
                    }
                    if !matched.iter().any(|f| f.path == *target) {
                        return Err(ToolFailure::new(
                            ErrorCode::NotFound,
                            format!("not found: {target}"),
                        )
                        .into());
                    }
                }
            }
            matched
        } else {
            scan_report.files.iter().collect()
        };

    let reports = verify_scanned_files_parallel(
        ws_snap,
        lint,
        config.dialect,
        &selected,
        format_level,
        check_format,
    );
    Ok(build_verify_payload(
        level_num,
        check_format,
        &syntax,
        reports,
    ))
}

fn build_verify_payload(
    level_num: u8,
    check_format: bool,
    syntax: &crate::verify_support::SyntaxConflictSummary,
    reports: Vec<DocumentVerifyReport>,
) -> Value {
    let mut total_counts = VerifyCategoryCounts::default();
    let mut files_needing_format = 0usize;
    let mut file_reports: Vec<Value> = Vec::with_capacity(reports.len());

    for report in reports {
        total_counts.add(report.counts);
        if report.needs_format {
            files_needing_format += 1;
        }
        file_reports.push(report.to_json());
    }

    let ok = total_counts.blocking_total() == 0
        && !syntax.has_errors
        && (!check_format || files_needing_format == 0);

    json!({
        "ok": ok,
        "format_level": level_num,
        "check_format": check_format,
        "summary": {
            "files_checked": file_reports.len(),
            "markdown_errors": total_counts.markdown_errors,
            "lint_warnings": total_counts.lint_warnings,
            "latex_errors": total_counts.latex_errors,
            "mermaid_errors": total_counts.mermaid_errors,
            "broken_links": total_counts.broken_links,
            "malformed_tables": total_counts.malformed_tables,
            "blocking_errors": total_counts.blocking_total(),
            "syntax_conflicts": syntax.conflicts.len(),
            "syntax_has_errors": syntax.has_errors,
            "files_needing_format": files_needing_format,
        },
        "syntax_parse_error": syntax.parse_error,
        "syntax_conflicts": syntax.conflicts,
        "files": file_reports,
    })
}
