//! `doc_read`: the in-memory text of a document, whole, by line range or by
//! heading section.

use std::ops::Range;

use pica_buffer::{BufferOffset, Rope, TextSource};
use pica_markdown::{BlockIndex, BlockRef, BlockRefResolution, SyntaxTree, format_path};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{MAX_READ_BYTES, Tool, ToolContext, ToolKind, parse_args};
use crate::error::{ErrorCode, ToolError, ToolFailure};
use crate::revision::RevisionToken;
use crate::sections::{
    MAX_LISTED_BLOCKS, blocks_owned_json, index_blocks_in_range, is_container_block,
    locate_in_parts,
};

pub(super) struct DocRead;

const fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    path: String,
    line_range: Option<LineRange>,
    section_slug: Option<String>,
    block_ref: Option<String>,
    byte_offset: Option<usize>,
    /// When `false`, skips `BlockIndex` construction and returns `"blocks": []`
    /// (used by plain-text `pica doc read` where block metadata is discarded).
    #[serde(default = "default_true")]
    include_blocks: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LineRange {
    pub(super) start: u64,
    pub(super) end: u64,
}

impl Tool for DocRead {
    fn name(&self) -> &'static str {
        "doc_read"
    }

    fn kind(&self) -> ToolKind {
        ToolKind::Read
    }

    fn call(&self, ctx: &mut ToolContext<'_>, args: Value) -> Result<Value, ToolError> {
        let parsed: Args = parse_args(args)?;
        validate_args(&parsed)?;
        let opened = ctx.gate.open(&parsed.path)?;
        let document = ctx.gate.session(opened.id)?;
        execute_doc_read_parts(
            opened.path.as_str(),
            opened.revision,
            document.is_dirty(),
            document.text(),
            document.syntax(),
            &parsed,
        )
    }
}

/// Validates and runs `doc_read` against an already-captured `(Rope, SyntaxTree)`
/// snapshot (used by both live off-thread reads and `DocRead::call`).
pub(crate) fn run_doc_read_snapshot(
    path: &str,
    revision: RevisionToken,
    dirty: bool,
    text: &Rope,
    syntax: &SyntaxTree,
    args: Value,
) -> Result<Value, ToolError> {
    let parsed: Args = parse_args(args)?;
    validate_args(&parsed)?;
    execute_doc_read_parts(path, revision, dirty, text, syntax, &parsed)
}

fn validate_args(args: &Args) -> Result<(), ToolError> {
    let selector_count = usize::from(args.line_range.is_some())
        + usize::from(args.section_slug.is_some())
        + usize::from(args.block_ref.is_some());
    if selector_count > 1 {
        return Err(ToolError::InvalidParams(
            "section_slug, line_range, and block_ref are mutually exclusive".to_owned(),
        ));
    }
    if let Some(range) = &args.line_range {
        if range.start == 0 || range.end == 0 {
            return Err(ToolError::InvalidParams("lines are 1-based".to_owned()));
        }
        if range.start > range.end {
            return Err(ToolFailure::new(
                ErrorCode::InvalidArgument,
                "line_range.start is after line_range.end",
            )
            .into());
        }
    }
    Ok(())
}

fn execute_doc_read_parts(
    path: &str,
    revision: RevisionToken,
    dirty: bool,
    text: &Rope,
    syntax: &SyntaxTree,
    args: &Args,
) -> Result<Value, ToolError> {
    let mut resolved_ref: Option<String> = None;
    let mut tracked_from: Option<String> = None;
    let mut exact_leaf_block = None;
    let range = if let Some(raw_ref) = &args.block_ref {
        let parsed_ref = BlockRef::parse(raw_ref)
            .map_err(|err| ToolFailure::new(ErrorCode::InvalidArgument, err.message))?;
        if let Some(exact) = BlockIndex::try_resolve_top_level_exact(syntax, text, &parsed_ref) {
            resolved_ref = Some(exact.block_ref.clone());
            let r = exact.range.clone();
            if !is_container_block(exact.kind) {
                exact_leaf_block = Some(exact);
            }
            r
        } else {
            let block_index = BlockIndex::build(syntax, text);
            match block_index.resolve(&parsed_ref) {
                BlockRefResolution::Exact(block) => {
                    resolved_ref = Some(block.block_ref.clone());
                    let r = block.range.clone();
                    if !is_container_block(block.kind) {
                        exact_leaf_block = Some(block.clone());
                    }
                    r
                }
                BlockRefResolution::Moved { block, from_path } => {
                    resolved_ref = Some(block.block_ref.clone());
                    tracked_from = Some(format!(
                        "#{}~{}",
                        format_path(&from_path),
                        block.fingerprint
                    ));
                    let r = block.range.clone();
                    if !is_container_block(block.kind) {
                        exact_leaf_block = Some(block.clone());
                    }
                    r
                }
                BlockRefResolution::Stale(stale) => {
                    return Err(ToolFailure::stale_ref(stale).into());
                }
            }
        }
    } else {
        match (&args.section_slug, &args.line_range) {
            (Some(slug), _) => locate_in_parts(syntax, text, slug)?.range,
            (None, None) => BufferOffset::ZERO..text.end(),
            (None, Some(lines)) => line_bytes(text, lines),
        }
    };
    let (range, truncated) = page(text, range, args.byte_offset)?;
    let (blocks, blocks_truncated) = if !args.include_blocks {
        (Vec::new(), false)
    } else if let Some(leaf) = exact_leaf_block
        && leaf.range.start < range.end
        && leaf.range.end > range.start
    {
        (blocks_owned_json(text, &[leaf]), false)
    } else {
        let (overlapping, blocks_trunc) =
            index_blocks_in_range(syntax, text, &range, MAX_LISTED_BLOCKS);
        (blocks_owned_json(text, &overlapping), blocks_trunc)
    };
    let mut response = json!({
        "path": path,
        "revision": revision.get(),
        "dirty": dirty,
        "text": text.slice(range.clone()),
        "range": { "start": range.start.get(), "end": range.end.get() },
        "total_lines": text.line_count(),
        "truncated": truncated,
        "next_offset": truncated.then(|| range.end.get()),
        "blocks": blocks,
    });
    if let Some(obj) = response.as_object_mut() {
        if let Some(block_ref) = resolved_ref {
            obj.insert("block_ref".to_owned(), Value::String(block_ref));
        }
        if let Some(from) = tracked_from {
            obj.insert("tracked_from".to_owned(), Value::String(from));
        }
        if blocks_truncated {
            obj.insert("blocks_truncated".to_owned(), Value::Bool(true));
        }
    }
    Ok(response)
}

/// The page of `range` to return: it starts at `offset` when given and holds at
/// most [`MAX_READ_BYTES`], ending on a character boundary. The flag says
/// whether more of `range` follows.
fn page(
    text: &Rope,
    range: Range<BufferOffset>,
    offset: Option<usize>,
) -> Result<(Range<BufferOffset>, bool), ToolFailure> {
    let start = match offset {
        None => range.start,
        Some(offset) => {
            let start = BufferOffset::new(offset);
            if start < range.start || start > range.end || !text.is_char_boundary(start) {
                return Err(ToolFailure::new(
                    ErrorCode::InvalidArgument,
                    "byte_offset is outside the requested range or inside a character",
                ));
            }
            start
        }
    };
    if BufferOffset::range_len(&(start..range.end)) <= MAX_READ_BYTES {
        return Ok((start..range.end, false));
    }
    let mut end = start + MAX_READ_BYTES;
    while end > start && !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    Ok((start..end, true))
}

/// The bytes of lines `start..=end` (1-based), terminators included, clamped
/// to the document.
pub(super) fn line_bytes(text: &Rope, lines: &LineRange) -> Range<BufferOffset> {
    let row_start = |row: u64| {
        u32::try_from(row)
            .ok()
            .and_then(|row| text.line_range(row))
            .map(|range| range.start)
    };
    let Some(start) = row_start(lines.start.saturating_sub(1)) else {
        return text.end()..text.end();
    };
    let end = row_start(lines.end).unwrap_or_else(|| text.end());
    start..end
}
