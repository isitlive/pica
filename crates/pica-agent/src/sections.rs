//! Heading sections derived from the document outline: the single place that
//! decides where a section starts and ends (docs §5.2).

use std::ops::Range;

use pica_buffer::{BufferOffset, Rope};
use pica_editor::DocumentSession;
use pica_markdown::cst::text_without_prefixes;
use pica_markdown::{
    BlockIndex, BlockRefResolution, IndexedBlock, MAX_EXCERPT_CHARS, OutlineItem, RedNode,
    SyntaxKind, SyntaxTree, block_kind_name, compute_block_fingerprint, format_path, outline,
    summarize_excerpt,
};
use serde_json::{Value, json};

use crate::error::{ErrorCode, ToolFailure};
use crate::revision::RevisionToken;

/// The most slugs listed in a `SECTION_NOT_FOUND` failure.
const MAX_LISTED_SLUGS: usize = 50;

/// Maximum number of block entries serialized in one `doc_read` or `doc_outline` payload.
pub(crate) const MAX_LISTED_BLOCKS: usize = 512;

/// One `block_ref` that was auto-tracked to a new structural path after a move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TrackedBlockRef {
    /// Original reference supplied by the caller.
    pub(crate) requested: String,
    /// Updated reference at the block's current structural path.
    pub(crate) resolved: String,
}

impl TrackedBlockRef {
    pub(crate) fn to_value(&self) -> Value {
        json!({
            "requested": self.requested,
            "resolved": self.resolved,
        })
    }
}

/// The extent of one heading's section.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    /// From the heading's start to the start of the next heading of the same
    /// or a higher level, or to the end of the document.
    pub range: Range<BufferOffset>,
    /// The end of the heading itself (its line ending included): where the
    /// section's body starts.
    pub heading_end: BufferOffset,
}

/// Computes the section of every heading; the result is index-aligned with
/// `items`.
///
/// A section contains the sections of its deeper headings. `document_end` is
/// the end of the last section.
#[must_use]
pub fn sections(items: &[OutlineItem], document_end: BufferOffset) -> Vec<Section> {
    let mut ends = vec![document_end; items.len()];
    // Headings whose section is still open, as (index, level).
    let mut open: Vec<(usize, u8)> = Vec::new();
    for (index, item) in items.iter().enumerate() {
        while let Some(&(top, level)) = open.last() {
            if level < item.level {
                break;
            }
            if let Some(end) = ends.get_mut(top) {
                *end = item.range.start;
            }
            open.pop();
        }
        open.push((index, item.level));
    }
    items
        .iter()
        .zip(ends)
        .map(|(item, end)| Section {
            range: item.range.start..end,
            heading_end: item.range.end,
        })
        .collect()
}

/// Finds the section whose heading has `slug`.
///
/// # Errors
///
/// Returns [`ErrorCode::SectionNotFound`], listing up to 50 existing slugs.
pub(crate) fn locate(document: &DocumentSession, slug: &str) -> Result<Section, ToolFailure> {
    locate_in_parts(document.syntax(), document.text(), slug)
}

/// Finds the section whose heading has `slug` from detached `(syntax, text)`.
pub(crate) fn locate_in_parts(
    syntax: &SyntaxTree,
    text: &Rope,
    slug: &str,
) -> Result<Section, ToolFailure> {
    let items = outline(syntax, text);
    let all = sections(&items, text.end());
    items
        .iter()
        .zip(all)
        .find(|(item, _)| item.slug == slug)
        .map(|(_, section)| section)
        .ok_or_else(|| {
            let available: Vec<&str> = items
                .iter()
                .take(MAX_LISTED_SLUGS)
                .map(|item| item.slug.as_str())
                .collect();
            ToolFailure::new(
                ErrorCode::SectionNotFound,
                format!("no section has the slug {slug:?}"),
            )
            .with("available_slugs", json!(available))
        })
}

/// A byte range as the JSON object `{start, end}`.
pub(crate) fn range_json(range: &Range<BufferOffset>) -> Value {
    json!({ "start": range.start.get(), "end": range.end.get() })
}

/// The 1-based line of `offset` in `text`.
pub(crate) fn line_of_rope(text: &Rope, offset: BufferOffset) -> u64 {
    u64::from(text.offset_to_point(offset).row).saturating_add(1)
}

/// Locates a heading section by self-verifying `block_ref`.
///
/// # Errors
///
/// Returns [`ErrorCode::InvalidArgument`] for malformed references or non-heading
/// targets, or [`ErrorCode::StaleRef`] when the block changed or moved ambiguously.
pub(crate) fn locate_by_block_ref(
    document: &DocumentSession,
    raw_ref: &str,
) -> Result<(Section, Option<TrackedBlockRef>), ToolFailure> {
    let index = BlockIndex::build(document.syntax(), document.text());
    let resolution = index
        .resolve_str(raw_ref)
        .map_err(|err| ToolFailure::new(ErrorCode::InvalidArgument, err.message))?;
    let (block, tracked) = match resolution {
        BlockRefResolution::Exact(block) => (block, None),
        BlockRefResolution::Moved { block, from_path } => (
            block,
            Some(TrackedBlockRef {
                requested: format!("#{}~{}", format_path(&from_path), block.fingerprint),
                resolved: block.block_ref.clone(),
            }),
        ),
        BlockRefResolution::Stale(stale) => return Err(ToolFailure::stale_ref(stale)),
    };
    if block.kind != SyntaxKind::Heading {
        return Err(ToolFailure::new(
            ErrorCode::InvalidArgument,
            format!(
                "block_ref {} targets a {}, not a heading; use doc_apply_edits for non-heading blocks",
                block.block_ref, block.kind_name
            ),
        ));
    }
    let items = outline(document.syntax(), document.text());
    let all = sections(&items, document.text().end());
    let section = items
        .iter()
        .zip(all)
        .find(|(item, _)| item.range == block.range)
        .map(|(_, section)| section)
        .ok_or_else(|| {
            ToolFailure::new(
                ErrorCode::SectionNotFound,
                format!(
                    "heading {} is nested inside a container and is not a top-level section",
                    block.block_ref
                ),
            )
        })?;
    Ok((section, tracked))
}

pub(crate) const fn is_addressable_block(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::Frontmatter
            | SyntaxKind::Heading
            | SyntaxKind::Paragraph
            | SyntaxKind::ThematicBreak
            | SyntaxKind::FencedCodeBlock
            | SyntaxKind::IndentedCodeBlock
            | SyntaxKind::MathBlock
            | SyntaxKind::HtmlBlock
            | SyntaxKind::LinkReferenceDefinition
            | SyntaxKind::Table
            | SyntaxKind::BlockQuote
            | SyntaxKind::Callout
            | SyntaxKind::List
            | SyntaxKind::ListItem
            | SyntaxKind::FootnoteDefinition
    )
}

pub(crate) const fn is_container_block(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::BlockQuote
            | SyntaxKind::Callout
            | SyntaxKind::List
            | SyntaxKind::ListItem
            | SyntaxKind::FootnoteDefinition
    )
}

/// Indexes ONLY the addressable CST blocks overlapping `range`, stopping as
/// soon as `max_blocks + 1` overlapping blocks have been collected (or the
/// cursor passes `range.end`).
///
/// Uses [`SyntaxTree::top_level_spans_from`] to skip non-overlapping top-level
/// blocks without constructing red nodes or hashing their content.
pub(crate) fn index_blocks_in_range(
    syntax: &SyntaxTree,
    text: &Rope,
    range: &Range<BufferOffset>,
    max_blocks: usize,
) -> (Vec<IndexedBlock>, bool) {
    if range.start >= range.end {
        return (Vec::new(), false);
    }
    let mut out = Vec::new();
    let mut truncated = false;
    let mut top_ordinal = 0usize;

    for (top_idx, (kind, span)) in syntax.top_level_spans_from(0).enumerate() {
        if !is_addressable_block(kind) {
            continue;
        }
        top_ordinal += 1;
        if span.end <= range.start {
            continue;
        }
        if span.start >= range.end {
            break;
        }
        let Some(top_node) = syntax.top_level_block(top_idx) else {
            continue;
        };
        let mut stack: Vec<(RedNode, Vec<usize>)> = vec![(top_node, vec![top_ordinal])];
        while let Some((node, path)) = stack.pop() {
            let node_range = node.range();
            if node_range.end <= range.start || node_range.start >= range.end {
                continue;
            }
            if out.len() >= max_blocks {
                truncated = true;
                return (out, truncated);
            }
            let node_kind = node.kind();
            let kind_name = block_kind_name(node_kind);
            let raw = text_without_prefixes(text, &node);
            let fingerprint = compute_block_fingerprint(kind_name, &raw);
            let block_ref = format!("#{}~{fingerprint}", format_path(&path));
            let excerpt = summarize_excerpt(&raw, MAX_EXCERPT_CHARS);
            let depth = path.len().saturating_sub(1);
            out.push(IndexedBlock {
                path: path.clone(),
                block_ref,
                fingerprint,
                kind: node_kind,
                kind_name,
                range: node_range,
                depth,
                excerpt,
            });

            if is_container_block(node_kind) {
                let nested: Vec<RedNode> = node
                    .child_nodes()
                    .filter(|child| is_addressable_block(child.kind()))
                    .collect();
                for (child_idx, child) in nested.into_iter().enumerate().rev() {
                    let mut child_path = Vec::with_capacity(path.len() + 1);
                    child_path.extend_from_slice(&path);
                    child_path.push(child_idx + 1);
                    stack.push((child, child_path));
                }
            }
        }
    }

    (out, truncated)
}

fn block_to_json(text: &Rope, block: &IndexedBlock) -> Value {
    json!({
        "block_ref": block.block_ref,
        "path": format_path(&block.path),
        "fingerprint": block.fingerprint,
        "kind": block.kind_name,
        "depth": block.depth,
        "range": range_json(&block.range),
        "line": line_of_rope(text, block.range.start),
        "excerpt": block.excerpt,
    })
}

/// Serializes indexed CST blocks as compact JSON objects with `block_ref`, kind,
/// byte range, 1-based line, and excerpt.
pub(crate) fn blocks_slice_json(text: &Rope, blocks: &[IndexedBlock]) -> (Vec<Value>, bool) {
    let truncated = blocks.len() > MAX_LISTED_BLOCKS;
    let items = blocks
        .iter()
        .take(MAX_LISTED_BLOCKS)
        .map(|block| block_to_json(text, block))
        .collect();
    (items, truncated)
}

/// Serializes an already-bounded slice of blocks to JSON.
pub(crate) fn blocks_owned_json(text: &Rope, blocks: &[IndexedBlock]) -> Vec<Value> {
    blocks
        .iter()
        .map(|block| block_to_json(text, block))
        .collect()
}

/// The payload of `doc_outline`.
pub(crate) fn outline_value(
    path: &str,
    revision: RevisionToken,
    document: &DocumentSession,
) -> Value {
    outline_value_from_parts(path, revision, document.text(), document.syntax())
}

/// The payload of `doc_outline` computed directly from an immutable `(Rope, SyntaxTree)`.
///
/// Uses an `O(H + B)` two-pointer merge between sorted `outline()` headings and
/// pre-order `block_index.blocks()` instead of `O(H × B)` `by_range()` linear scans.
pub(crate) fn outline_value_from_parts(
    path: &str,
    revision: RevisionToken,
    text: &Rope,
    syntax: &SyntaxTree,
) -> Value {
    let items = outline(syntax, text);
    let all = sections(&items, text.end());
    let block_index = BlockIndex::build(syntax, text);
    let all_blocks = block_index.blocks();
    let mut block_cursor = 0usize;
    let headings: Vec<Value> = items
        .iter()
        .zip(&all)
        .map(|(item, section)| {
            // `items` and `all_blocks` are both sorted by non-decreasing `range.start`.
            while block_cursor < all_blocks.len()
                && all_blocks[block_cursor].range.start < item.range.start
            {
                block_cursor += 1;
            }
            let mut block_ref = None;
            let mut scan = block_cursor;
            while scan < all_blocks.len() && all_blocks[scan].range.start == item.range.start {
                if all_blocks[scan].range == item.range {
                    block_ref = Some(all_blocks[scan].block_ref.as_str());
                    break;
                }
                scan += 1;
            }
            json!({
                "level": item.level,
                "title": item.title,
                "slug": item.slug,
                "block_ref": block_ref,
                "range": range_json(&item.range),
                "title_range": range_json(&item.title_range),
                "line": line_of_rope(text, item.range.start),
                "section_range": range_json(&section.range),
            })
        })
        .collect();
    let (blocks, blocks_truncated) = blocks_slice_json(text, all_blocks);
    let mut payload = json!({
        "path": path,
        "revision": revision.get(),
        "headings": headings,
        "blocks": blocks,
    });
    if blocks_truncated && let Some(obj) = payload.as_object_mut() {
        obj.insert("blocks_truncated".to_owned(), Value::Bool(true));
    }
    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(level: u8, start: usize, end: usize) -> OutlineItem {
        OutlineItem {
            level,
            range: BufferOffset::new(start)..BufferOffset::new(end),
            title_range: BufferOffset::new(start)..BufferOffset::new(end),
            title: String::new(),
            slug: String::new(),
        }
    }

    #[test]
    fn sections_nest_and_close_on_same_or_higher_level() {
        // h1 -> h3 -> h2 -> h1
        let items = [
            item(1, 0, 5),
            item(3, 10, 15),
            item(2, 20, 25),
            item(1, 30, 35),
        ];
        let ranges: Vec<(usize, usize)> = sections(&items, BufferOffset::new(40))
            .iter()
            .map(|s| (s.range.start.get(), s.range.end.get()))
            .collect();
        assert_eq!(ranges, [(0, 30), (10, 20), (20, 30), (30, 40)]);
    }

    #[test]
    fn no_headings_no_sections() {
        assert!(sections(&[], BufferOffset::new(3)).is_empty());
    }
}
