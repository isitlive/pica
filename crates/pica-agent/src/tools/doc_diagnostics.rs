//! `doc_diagnostics`: the diagnostics of a document with their quick fixes,
//! `block_ref` anchors, `can_auto_fix` flags, and structured `suggested_edit`s.

use pica_buffer::Rope;
use pica_markdown::{BlockIndex, DiagnosticSet, SyntaxTree};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Tool, ToolContext, ToolKind, parse_args};
use crate::error::ToolError;
use crate::revision::RevisionToken;
use crate::verify_support::{
    enrich_diagnostic_json, matches_filters, parse_severity, resolve_block_ref_tracked_parts,
};

pub(super) struct DocDiagnostics;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    path: String,
    #[serde(default)]
    block_ref: Option<String>,
    #[serde(default)]
    rules: Option<Vec<String>>,
    #[serde(default)]
    severity: Option<String>,
}

impl Tool for DocDiagnostics {
    fn name(&self) -> &'static str {
        "doc_diagnostics"
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Read
    }

    fn call(&self, ctx: &mut ToolContext<'_>, args: Value) -> Result<Value, ToolError> {
        let parsed: Args = parse_args(args)?;
        let min_severity = parsed
            .severity
            .as_deref()
            .map(parse_severity)
            .transpose()
            .map_err(ToolError::InvalidParams)?;
        let rules = parsed.rules.unwrap_or_default();

        let opened = ctx.gate.open(&parsed.path)?;
        let set = ctx.gate.diagnostics(opened.id)?;
        let document = ctx.gate.session(opened.id)?;
        format_doc_diagnostics_parts(
            opened.path.as_str(),
            opened.revision,
            document.text(),
            document.syntax(),
            &set,
            parsed.block_ref.as_deref(),
            &rules,
            min_severity,
        )
    }
}

/// Validates `args` and formats diagnostics from detached `(Rope, SyntaxTree, DiagnosticSet)`.
pub(crate) fn run_doc_diagnostics_parts(
    path: &str,
    revision: RevisionToken,
    text: &Rope,
    syntax: &SyntaxTree,
    set: &DiagnosticSet,
    args: Value,
) -> Result<Value, ToolError> {
    let parsed: Args = parse_args(args)?;
    let min_severity = parsed
        .severity
        .as_deref()
        .map(parse_severity)
        .transpose()
        .map_err(ToolError::InvalidParams)?;
    let rules = parsed.rules.unwrap_or_default();
    format_doc_diagnostics_parts(
        path,
        revision,
        text,
        syntax,
        set,
        parsed.block_ref.as_deref(),
        &rules,
        min_severity,
    )
}

#[allow(clippy::too_many_arguments)]
fn format_doc_diagnostics_parts(
    path: &str,
    revision: RevisionToken,
    text: &Rope,
    syntax: &SyntaxTree,
    set: &DiagnosticSet,
    block_ref: Option<&str>,
    rules: &[String],
    min_severity: Option<pica_markdown::DiagnosticSeverity>,
) -> Result<Value, ToolError> {
    let (block_span, resolved_ref) = if let Some(raw_ref) = block_ref {
        let (block, _) = resolve_block_ref_tracked_parts(syntax, text, raw_ref)?;
        (Some(block.range), Some(block.block_ref))
    } else {
        (None, None)
    };
    let mut blocks: Option<BlockIndex> = None;
    let mut items = Vec::with_capacity(set.len());
    for diagnostic in set {
        if !matches_filters(diagnostic, block_span.as_ref(), rules, min_severity) {
            continue;
        }
        let block_index = blocks.get_or_insert_with(|| BlockIndex::build(syntax, text));
        items.push(enrich_diagnostic_json(
            Some(path),
            text,
            block_index,
            diagnostic,
        ));
    }
    let mut payload = json!({
        "path": path,
        "revision": revision.get(),
        "diagnostics": items,
    });
    if let Some(br) = resolved_ref
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("block_ref".to_owned(), json!(br));
    }
    Ok(payload)
}
