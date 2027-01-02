//! The walk over the blocks of a document that dispatches to the analysers.

use std::cell::Cell;
use std::sync::Arc;

use pica_buffer::sum_tree::SumTree;
use pica_buffer::{Bias, BufferOffset, TextSource};

use super::cache::{
    BlockAnalysis, BlockDiagEntry, DiagBlockIndex, NewlineStyle, rebased_diagnostic,
};
use super::facts::{
    Ctx, Definition, FACT_FENCES, FACT_FOLD_MARKERS, FACT_FOOTNOTES, FACT_HEADINGS, FACT_LINKS,
    Facts, key_of,
};
use super::{Diagnostic, agent_doc_rules, agent_rules, duplicates, html, inline, table, unclosed};
use crate::cst::{child_of_kind, footnote_id, text_without_prefixes};
use crate::green::GreenNode;
use crate::red::RedNode;
use crate::syntax_kind::SyntaxKind;
use crate::tree::SyntaxTree;

/// Returns `true` for top-level blocks that can never produce any structural
/// diagnostic or document-level fact.
#[inline]
const fn is_structurally_inert(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::BlankLines | SyntaxKind::ThematicBreak | SyntaxKind::IndentedCodeBlock
    )
}

/// Runs every analyser over the document (incrementally via the persistent
/// `SumTree<BlockDiagEntry>` cache when derived from a cached ancestor) and
/// returns the diagnostics in no particular order.
pub(super) fn analyse_document<S: TextSource + ?Sized>(
    tree: &SyntaxTree,
    source: &S,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<Diagnostic>> {
    let first_line_ending = tree.first_line_ending(source);
    let newline = NewlineStyle::of(first_line_ending);
    let block_count = tree.top_level_count();
    let cache = tree.diagnostic_cache();

    let blocks = if let Some((mut prev_blocks, change)) = cache.structural_base(tree, newline) {
        let mut restart = change.new.start;
        while restart > 0 && !tree.top_level_clean(restart).unwrap_or(false) {
            restart -= 1;
        }
        let mut restart_offset = tree
            .top_level_range(restart)
            .map_or(BufferOffset::ZERO, |r| r.start);

        let mut replacement = Vec::with_capacity(change.new.len());
        for (index, start, green) in tree
            .top_level_greens_from(change.new.start)
            .take(change.new.len())
        {
            if cancelled() {
                return None;
            }
            if tree.top_level_clean(index).unwrap_or(false) {
                restart = index;
                restart_offset = start;
            }
            let entry = analyse_top_level_block(
                tree,
                source,
                first_line_ending,
                index,
                start,
                green,
                restart,
                restart_offset,
                cancelled,
            )?;
            replacement.push(entry);
        }
        prev_blocks.splice(
            DiagBlockIndex(change.old.start)..DiagBlockIndex(change.old.end),
            Bias::Right,
            replacement,
        );
        let misses = change.new.len() as u64;
        let hits = block_count.saturating_sub(change.new.len()) as u64;
        cache.store_structural(tree, newline, prev_blocks.clone(), hits, misses);
        prev_blocks
    } else {
        let mut restart = 0;
        let mut restart_offset = BufferOffset::ZERO;
        let mut entries = Vec::with_capacity(block_count);
        for (index, start, green) in tree.top_level_greens_from(0) {
            if cancelled() {
                return None;
            }
            if tree.top_level_clean(index).unwrap_or(false) {
                restart = index;
                restart_offset = start;
            }
            let entry = analyse_top_level_block(
                tree,
                source,
                first_line_ending,
                index,
                start,
                green,
                restart,
                restart_offset,
                cancelled,
            )?;
            entries.push(entry);
        }
        let built: SumTree<BlockDiagEntry> = entries.into_iter().collect();
        cache.store_structural(tree, newline, built.clone(), 0, block_count as u64);
        built
    };

    if cancelled() {
        return None;
    }

    let summary = *blocks.summary();
    let mut out = Vec::with_capacity(summary.diag_count as usize);
    let mut facts = Facts::default();
    if summary.diag_count > 0 || summary.fact_mask != 0 {
        let mut aborted = false;
        let mut visited = 0_usize;
        blocks.visit_matching(
            |s| s.diag_count > 0 || s.fact_mask != 0,
            &mut |prefix, entry| {
                if aborted {
                    return;
                }
                visited += 1;
                if visited & 0xFF == 0 && cancelled() {
                    aborted = true;
                    return;
                }
                let Some(payload) = &entry.payload else {
                    return;
                };
                let delta = prefix.text_len as isize;
                for diag in &payload.diagnostics {
                    out.push(rebased_diagnostic(diag, delta));
                }
                if payload.fact_mask != 0 {
                    facts.extend_rebased(&payload.facts, delta);
                }
            },
        );
        if aborted || cancelled() {
            return None;
        }
    }

    if summary.fact_mask & (FACT_LINKS | FACT_FOOTNOTES) != 0 {
        duplicates::analyse(&facts, &mut out);
    }
    if summary.fact_mask & (FACT_FENCES | FACT_FOLD_MARKERS | FACT_HEADINGS) != 0 {
        let ends_with_eol = if summary.fact_mask & FACT_FOLD_MARKERS != 0 {
            document_ends_with_eol(tree)
        } else {
            true
        };
        agent_doc_rules::analyse_document_facts(
            source,
            first_line_ending,
            ends_with_eol,
            &facts,
            &mut out,
        );
    }
    (!cancelled()).then_some(out)
}

#[allow(clippy::too_many_arguments)]
fn analyse_top_level_block<S: TextSource + ?Sized>(
    tree: &SyntaxTree,
    source: &S,
    first_line_ending: Option<&'static str>,
    index: usize,
    start: BufferOffset,
    green: &Arc<GreenNode>,
    restart: usize,
    restart_offset: BufferOffset,
    cancelled: &dyn Fn() -> bool,
) -> Option<BlockDiagEntry> {
    let text_len = green.text_len();
    if is_structurally_inert(green.kind()) {
        return Some(BlockDiagEntry::empty(text_len));
    }
    let block = tree.top_level_red_from_green(Arc::clone(green), start, index, false);
    let owning = start..start + text_len as usize;
    let ctx = Ctx {
        tree,
        source,
        owning,
        first_line_ending,
        inline_fix_restart: restart,
        inline_fix_restart_offset: restart_offset,
        inline_fix_block_budget: Cell::new(inline::BLOCK_VERIFY_BUDGET),
    };
    let mut analysis = BlockAnalysis::default();
    if !walk_block(
        &ctx,
        block,
        &mut analysis.diagnostics,
        &mut analysis.facts,
        cancelled,
    ) {
        return None;
    }
    Some(BlockDiagEntry::from_analysis(text_len, start, analysis))
}

fn document_ends_with_eol(tree: &SyntaxTree) -> bool {
    let Some(last_index) = tree.top_level_count().checked_sub(1) else {
        return true;
    };
    let Some(last_green) = tree.top_level_green(last_index) else {
        return true;
    };
    last_green
        .last_token()
        .is_some_and(|tok| tok.kind == crate::syntax_kind::TokenKind::LineEnding)
}

/// Visits the nodes of one top-level block in document order. Literal
/// blocks (code, math, frontmatter, HTML) are analysed as a whole and never
/// entered, so nothing is derived from their bodies.
fn walk_block<S: TextSource + ?Sized>(
    ctx: &Ctx<'_, S>,
    block: RedNode,
    out: &mut Vec<Diagnostic>,
    facts: &mut Facts,
    cancelled: &dyn Fn() -> bool,
) -> bool {
    let mut stack = vec![block];
    while let Some(node) = stack.pop() {
        if cancelled() {
            return false;
        }
        match node.kind() {
            SyntaxKind::FencedCodeBlock => {
                out.extend(unclosed::analyse(ctx, &node));
                agent_doc_rules::record_fence(ctx, &node, facts);
                continue;
            }
            SyntaxKind::MathBlock | SyntaxKind::Frontmatter => {
                out.extend(unclosed::analyse(ctx, &node));
                continue;
            }
            SyntaxKind::HtmlBlock => {
                out.extend(html::analyse_node(ctx, &node));
                agent_doc_rules::record_html_fold_markers(ctx, &node, facts);
                continue;
            }
            SyntaxKind::Paragraph => {
                agent_doc_rules::record_directive_fold_markers(ctx, &node, facts);
            }
            SyntaxKind::Heading => {
                if node
                    .parent()
                    .is_some_and(|parent| parent.kind() == SyntaxKind::Document)
                {
                    agent_doc_rules::record_heading(ctx, &node, facts);
                }
            }
            SyntaxKind::InlineContent => {
                inline::analyse(ctx, &node, out, facts);
                continue;
            }
            SyntaxKind::LinkReferenceDefinition => {
                record_link_definition(ctx, &node, facts);
                agent_rules::analyse_link_def_destination(ctx, &node, out);
                continue;
            }
            SyntaxKind::FootnoteDefinition => record_footnote_definition(ctx, &node, facts),
            SyntaxKind::Table => out.extend(table::analyse(ctx, &node)),
            _ => {}
        }
        let children: Vec<RedNode> = node.child_nodes().collect();
        stack.extend(children.into_iter().rev());
    }
    !cancelled()
}

fn record_link_definition<S: TextSource + ?Sized>(
    ctx: &Ctx<'_, S>,
    node: &RedNode,
    facts: &mut Facts,
) {
    let Some(label_node) = child_of_kind(node, SyntaxKind::RefLabel) else {
        return;
    };
    let text = text_without_prefixes(ctx.source, &label_node);
    let label = text
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(&text);
    if let Some(key) = key_of(label) {
        facts.links.push(Definition {
            key,
            label: label.to_owned(),
            span: label_node.range(),
            owning: ctx.owning.clone(),
        });
    }
}

fn record_footnote_definition<S: TextSource + ?Sized>(
    ctx: &Ctx<'_, S>,
    node: &RedNode,
    facts: &mut Facts,
) {
    let Some(marker) = child_of_kind(node, SyntaxKind::FootnoteMarker) else {
        return;
    };
    let Some(id) = footnote_id(ctx.source, &marker) else {
        return;
    };
    if let Some(key) = key_of(&id) {
        facts.footnotes.push(Definition {
            key,
            label: id,
            span: marker.range(),
            owning: ctx.owning.clone(),
        });
    }
}
