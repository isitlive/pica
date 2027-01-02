//! Style lints over the existing lossless CST, plus their explicit fix plan.

use std::cmp::Reverse;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

use pica_buffer::sum_tree::SumTree;
use pica_buffer::{Bias, BufferOffset, TextEdit, TextSource};

use super::cache::{BlockLintEntry, LintBlockIndex, rebased_diagnostic};
use super::config::{LintConfig, LintLevel};
use super::{CodeAction, CodeActionKind, Diagnostic, DiagnosticCode, DiagnosticSet};
use crate::green::{ChildRef, GreenNode};
use crate::red::{RedNode, RedToken};
use crate::syntax_kind::{SyntaxKind, TokenKind};
use crate::tree::SyntaxTree;

/// Runs enabled lint rules incrementally via the persistent `SumTree` lint
/// cache without changing the structural diagnostics.
pub(super) fn analyse<S: TextSource + ?Sized>(
    tree: &SyntaxTree,
    source: &S,
    config: &LintConfig,
    cancelled: &dyn Fn() -> bool,
) -> Vec<Diagnostic> {
    if config.rules.all_off() && config.custom_rules.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if !config.rules.all_off() {
        let document_end = tree.root().range().end;
        let cache = tree.diagnostic_cache();
        let blocks = if let Some((mut prev_blocks, change)) =
            cache.lint_base(tree, config.rules, config.options)
        {
            let new_count = tree.top_level_count();
            let mut old_start = change.old.start;
            let mut new_start = change.new.start;
            let new_end = change.new.end;
            // If trailing blocks were deleted leaving an unchanged block at
            // EOF, re-check it in case its trailing whitespace status changed.
            if new_end == new_count && new_start == new_end && new_end > 0 && old_start > 0 {
                old_start -= 1;
                new_start -= 1;
            }
            let mut replacement = Vec::with_capacity(new_end.saturating_sub(new_start));
            for (index, start, green) in tree
                .top_level_greens_from(new_start)
                .take(new_end.saturating_sub(new_start))
            {
                if cancelled() {
                    return Vec::new();
                }
                let Some(entry) = analyse_top_level_block(
                    tree,
                    source,
                    config,
                    index,
                    start,
                    green,
                    document_end,
                    cancelled,
                ) else {
                    return Vec::new();
                };
                replacement.push(entry);
            }
            prev_blocks.splice(
                LintBlockIndex(old_start)..LintBlockIndex(change.old.end),
                Bias::Right,
                replacement,
            );
            cache.store_lint(tree, config.rules, config.options, prev_blocks.clone());
            prev_blocks
        } else {
            let block_count = tree.top_level_count();
            let mut entries = Vec::with_capacity(block_count);
            for (index, start, green) in tree.top_level_greens_from(0) {
                if cancelled() {
                    return Vec::new();
                }
                let Some(entry) = analyse_top_level_block(
                    tree,
                    source,
                    config,
                    index,
                    start,
                    green,
                    document_end,
                    cancelled,
                ) else {
                    return Vec::new();
                };
                entries.push(entry);
            }
            let built: SumTree<BlockLintEntry> = entries.into_iter().collect();
            cache.store_lint(tree, config.rules, config.options, built.clone());
            built
        };

        if cancelled() {
            return Vec::new();
        }
        let summary = *blocks.summary();
        if summary.diag_count > 0 {
            out.reserve(summary.diag_count as usize);
            let mut aborted = false;
            let mut visited = 0_usize;
            blocks.visit_matching(|s| s.diag_count > 0, &mut |prefix, entry| {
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
            });
            if aborted || cancelled() {
                return Vec::new();
            }
        }
        if config.rules.mixed_list_markers != LintLevel::Off && summary.has_adjacent_ul {
            collect_top_level_list_runs(&blocks, config.rules.mixed_list_markers, &mut out);
        }
    }
    super::custom_rules::analyse_custom_rules(tree, source, config, &mut out, cancelled);
    out
}

/// Fast check for `BlankLines` that contain only `LineEnding` tokens (no
/// trailing whitespace) and do not exceed `max_blanks` consecutive lines.
#[inline]
fn fast_blank_lines_clean(green: &GreenNode, max_blanks: usize) -> bool {
    let mut lines = 0_usize;
    for child in green.elements() {
        match child {
            ChildRef::Token(token) if token.kind == TokenKind::LineEnding => {
                lines += 1;
                if lines > max_blanks {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn analyse_top_level_block<S: TextSource + ?Sized>(
    tree: &SyntaxTree,
    source: &S,
    config: &LintConfig,
    index: usize,
    start: BufferOffset,
    green: &Arc<GreenNode>,
    document_end: BufferOffset,
    cancelled: &dyn Fn() -> bool,
) -> Option<BlockLintEntry> {
    let text_len = green.text_len();
    let kind = green.kind();
    if is_literal(kind) {
        return Some(BlockLintEntry::empty(text_len));
    }
    if kind == SyntaxKind::BlankLines {
        let max_blanks = if config.rules.consecutive_blank_lines == LintLevel::Off {
            usize::MAX
        } else {
            config.options.max_consecutive_blank_lines as usize
        };
        if fast_blank_lines_clean(green, max_blanks) {
            return Some(BlockLintEntry::empty(text_len));
        }
    }
    let owning = start..start + text_len as usize;
    let node = tree.top_level_red_from_green(Arc::clone(green), start, index, false);
    let mut diagnostics = Vec::new();
    let top_ul_markers =
        if kind == SyntaxKind::List && config.rules.mixed_list_markers != LintLevel::Off {
            unordered_markers_relative(source, &node, start).unwrap_or_default()
        } else {
            Vec::new()
        };
    visit(
        tree,
        source,
        config,
        node,
        &owning,
        document_end,
        &mut diagnostics,
        cancelled,
    );
    if cancelled() {
        return None;
    }
    Some(BlockLintEntry::from_results(
        text_len,
        start,
        diagnostics,
        top_ul_markers,
    ))
}

#[allow(clippy::too_many_arguments)]
fn visit<S: TextSource + ?Sized>(
    tree: &SyntaxTree,
    source: &S,
    config: &LintConfig,
    node: RedNode,
    owning: &Range<BufferOffset>,
    document_end: BufferOffset,
    out: &mut Vec<Diagnostic>,
    cancelled: &dyn Fn() -> bool,
) {
    if cancelled() {
        return;
    }
    let node = if node.kind() == SyntaxKind::InlineContent {
        // List and blank-line lints inspect blocks. In one inline line only
        // a trailing whitespace token can produce an inline lint.
        if config.rules.trailing_whitespace == LintLevel::Off
            || (node.green().first_line_ending().is_none()
                && node
                    .green()
                    .last_token()
                    .is_none_or(|token| token.kind != TokenKind::Whitespace))
        {
            return;
        }
        tree.inline(source, &node)
    } else {
        node
    };
    let kind = node.kind();
    if is_literal(kind) || kind == SyntaxKind::HardBreak {
        return;
    }
    if can_contain_lists(kind) {
        analyse_list_runs(source, config, &node, owning, out);
    }
    if kind == SyntaxKind::BlankLines {
        analyse_blank_lines(config, &node, owning, out);
    }
    for child in node.children() {
        if cancelled() {
            return;
        }
        match child {
            crate::red::RedElement::Token(token) => {
                analyse_whitespace(source, config, &token, owning, document_end, out);
            }
            crate::red::RedElement::Node(child) => {
                visit(
                    tree,
                    source,
                    config,
                    child,
                    owning,
                    document_end,
                    out,
                    cancelled,
                );
            }
        }
    }
}

/// Only container nodes can directly own child `SyntaxKind::List` nodes.
#[inline]
const fn can_contain_lists(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::BlockQuote
            | SyntaxKind::Callout
            | SyntaxKind::ListItem
            | SyntaxKind::FootnoteDefinition
    )
}

fn is_literal(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::FencedCodeBlock
            | SyntaxKind::IndentedCodeBlock
            | SyntaxKind::CodeSpan
            | SyntaxKind::MathBlock
            | SyntaxKind::InlineMath
            | SyntaxKind::Frontmatter
            | SyntaxKind::HtmlBlock
            | SyntaxKind::InlineHtml
    )
}

fn analyse_whitespace<S: TextSource + ?Sized>(
    source: &S,
    config: &LintConfig,
    token: &RedToken,
    owning: &Range<BufferOffset>,
    document_end: BufferOffset,
    out: &mut Vec<Diagnostic>,
) {
    let level = config.rules.trailing_whitespace;
    if level == LintLevel::Off || token.kind() != TokenKind::Whitespace {
        return;
    }
    let range = token.range();
    let followed_by_ending = matches!(
        source.chunk_at(range.end).as_bytes().first(),
        Some(b'\r' | b'\n')
    );
    if !followed_by_ending && range.end != document_end {
        return;
    }
    // Preserve the mandatory single space after an empty list marker so nested
    // empty items (`1. a\n   - `) do not turn into Setext headings (#487, #620).
    let parent = token.parent();
    if parent.kind() == SyntaxKind::ListItem {
        let children: Vec<crate::red::RedElement> = parent.children().collect();
        if let Some(marker_idx) = children.iter().position(|el| {
            matches!(el, crate::red::RedElement::Node(node) if node.kind() == SyntaxKind::ListMarker)
        }) && let Some(tok_idx) = children.iter().position(|el| el.range() == range)
            && tok_idx == marker_idx + 1
            && children[marker_idx + 1..].iter().all(|el| {
                matches!(
                    el,
                    crate::red::RedElement::Token(t)
                        if matches!(t.kind(), TokenKind::Whitespace | TokenKind::LineEnding)
                )
            })
        {
            let ws_len = range.end.get() - range.start.get();
            if ws_len == 1 && source.slice(range.clone()).as_ref() == " " {
                return;
            }
            let mut diagnostic = finding(
                owning,
                DiagnosticCode::Vml001,
                level,
                range.clone(),
                "Trailing whitespace is not a hard line break",
            );
            diagnostic.fixes.push(CodeAction {
                kind: CodeActionKind::RemoveTrailingWhitespace,
                fallback_title: "Keep a single space after the list marker".to_owned(),
                is_preferred: true,
                edits: vec![TextEdit::replace(range, " ")],
            });
            out.push(diagnostic);
            return;
        }
    }
    let mut diagnostic = finding(
        owning,
        DiagnosticCode::Vml001,
        level,
        range.clone(),
        "Trailing whitespace is not a hard line break",
    );
    diagnostic.fixes.push(CodeAction {
        kind: CodeActionKind::RemoveTrailingWhitespace,
        fallback_title: "Remove trailing whitespace".to_owned(),
        is_preferred: true,
        edits: vec![TextEdit::delete(range)],
    });
    out.push(diagnostic);
}

fn analyse_list_runs<S: TextSource + ?Sized>(
    source: &S,
    config: &LintConfig,
    node: &RedNode,
    owning: &Range<BufferOffset>,
    out: &mut Vec<Diagnostic>,
) {
    if config.rules.mixed_list_markers == LintLevel::Off {
        return;
    }
    let mut run = Vec::new();
    for child in node.child_nodes() {
        if child.kind() == SyntaxKind::List
            && let Some(markers) = unordered_markers(source, &child)
        {
            run.push(markers);
        } else {
            flush_list_run(
                source,
                config.rules.mixed_list_markers,
                owning,
                &mut run,
                out,
            );
        }
    }
    flush_list_run(
        source,
        config.rules.mixed_list_markers,
        owning,
        &mut run,
        out,
    );
}

/// Emits top-level cross-block `VML002` diagnostics for adjacent unordered
/// lists directly from cached `BlockLintEntry` summaries without re-decoding
/// CST blocks or touching `source`.
fn collect_top_level_list_runs(
    blocks: &SumTree<BlockLintEntry>,
    level: LintLevel,
    out: &mut Vec<Diagnostic>,
) {
    let mut run: Vec<(
        BufferOffset,
        Range<BufferOffset>,
        Arc<super::cache::BlockLintPayload>,
    )> = Vec::new();
    let mut last_idx: Option<u32> = None;

    blocks.visit_matching(
        |s| s.has_adjacent_ul || s.starts_with_ul || s.ends_with_ul,
        &mut |prefix, entry| {
            let Some(payload) = &entry.payload else {
                return;
            };
            if payload.top_ul_markers.is_empty() {
                return;
            }
            let idx = prefix.block_count;
            if last_idx.is_none_or(|prev| prev.saturating_add(1) != idx) {
                flush_top_level_list_run(level, &mut run, out);
            }
            let start = BufferOffset::new(prefix.text_len as usize);
            let owning = start..start + entry.text_len as usize;
            run.push((start, owning, Arc::clone(payload)));
            last_idx = Some(idx);
        },
    );
    flush_top_level_list_run(level, &mut run, out);
}

fn marker_byte_str(byte: u8) -> Option<&'static str> {
    match byte {
        b'-' => Some("-"),
        b'*' => Some("*"),
        b'+' => Some("+"),
        _ => None,
    }
}

fn flush_top_level_list_run(
    level: LintLevel,
    run: &mut Vec<(
        BufferOffset,
        Range<BufferOffset>,
        Arc<super::cache::BlockLintPayload>,
    )>,
    out: &mut Vec<Diagnostic>,
) {
    if run.len() < 2 {
        run.clear();
        return;
    }
    let Some(expected_byte) = run
        .first()
        .and_then(|(_, _, payload)| payload.top_ul_markers.first())
        .map(|(_, _, byte)| *byte)
    else {
        run.clear();
        return;
    };
    let Some(expected) = marker_byte_str(expected_byte) else {
        run.clear();
        return;
    };
    let mut is_first = true;
    for (block_start, owning, payload) in run.iter() {
        for &(rel_start, rel_end, found_byte) in &payload.top_ul_markers {
            if is_first {
                is_first = false;
                continue;
            }
            if found_byte == expected_byte {
                continue;
            }
            let Some(found) = marker_byte_str(found_byte) else {
                continue;
            };
            let range = (*block_start + rel_start as usize)..(*block_start + rel_end as usize);
            let mut diagnostic = finding(
                owning,
                DiagnosticCode::Vml002,
                level,
                range.clone(),
                format!("List marker {found:?} differs from {expected:?}"),
            );
            diagnostic.args = vec![
                ("expected".to_owned(), expected.to_owned()),
                ("found".to_owned(), found.to_owned()),
            ];
            diagnostic.fixes.push(CodeAction {
                kind: CodeActionKind::NormalizeListMarker,
                fallback_title: format!("Use {expected:?} for this list"),
                is_preferred: true,
                edits: vec![TextEdit::replace(range, expected)],
            });
            out.push(diagnostic);
        }
    }
    run.clear();
}

/// The direct bullet markers of a top-level unordered list in block-relative
/// byte offsets; `None` for an ordered list.
fn unordered_markers_relative<S: TextSource + ?Sized>(
    source: &S,
    list: &RedNode,
    block_start: BufferOffset,
) -> Option<Vec<(u32, u32, u8)>> {
    let base = block_start.get();
    let mut markers = Vec::new();
    for item in list.child_nodes() {
        if item.kind() != SyntaxKind::ListItem {
            continue;
        }
        let token = item.children().find_map(|child| match child {
            crate::red::RedElement::Node(node) if node.kind() == SyntaxKind::ListMarker => {
                node.children().find_map(|part| match part {
                    crate::red::RedElement::Token(token) => Some(token),
                    crate::red::RedElement::Node(_) => None,
                })
            }
            _ => None,
        });
        if let Some(tok) = token {
            let range = tok.range();
            let byte = match source.slice(range.clone()).as_ref() {
                "-" => b'-',
                "*" => b'*',
                "+" => b'+',
                _ => {
                    if markers.is_empty() {
                        return None;
                    }
                    continue;
                }
            };
            markers.push((
                u32::try_from(range.start.get().saturating_sub(base)).unwrap_or(u32::MAX),
                u32::try_from(range.end.get().saturating_sub(base)).unwrap_or(u32::MAX),
                byte,
            ));
        }
    }
    (!markers.is_empty()).then_some(markers)
}

/// The direct bullet markers of an unordered list; `None` for an ordered list.
fn unordered_markers<S: TextSource + ?Sized>(source: &S, list: &RedNode) -> Option<Vec<RedToken>> {
    let markers: Vec<RedToken> = list
        .child_nodes()
        .filter(|item| item.kind() == SyntaxKind::ListItem)
        .filter_map(|item| {
            item.children().find_map(|child| match child {
                crate::red::RedElement::Node(node) if node.kind() == SyntaxKind::ListMarker => {
                    node.children().find_map(|part| match part {
                        crate::red::RedElement::Token(token) => Some(token),
                        crate::red::RedElement::Node(_) => None,
                    })
                }
                _ => None,
            })
        })
        .collect();
    let first = markers.first()?;
    marker_text(source, first).is_some().then_some(markers)
}

fn marker_text<S: TextSource + ?Sized>(source: &S, marker: &RedToken) -> Option<&'static str> {
    match source.slice(marker.range()).as_ref() {
        "-" => Some("-"),
        "*" => Some("*"),
        "+" => Some("+"),
        _ => None,
    }
}

fn flush_list_run<S: TextSource + ?Sized>(
    source: &S,
    level: LintLevel,
    owning: &Range<BufferOffset>,
    run: &mut Vec<Vec<RedToken>>,
    out: &mut Vec<Diagnostic>,
) {
    if run.len() < 2 {
        run.clear();
        return;
    }
    let Some(expected) = run
        .first()
        .and_then(|markers| markers.first())
        .and_then(|marker| marker_text(source, marker))
    else {
        run.clear();
        return;
    };
    for marker in run.iter().flatten().skip(1) {
        let Some(found) = marker_text(source, marker) else {
            continue;
        };
        if found == expected {
            continue;
        }
        let range = marker.range();
        let mut diagnostic = finding(
            owning,
            DiagnosticCode::Vml002,
            level,
            range.clone(),
            format!("List marker {found:?} differs from {expected:?}"),
        );
        diagnostic.args = vec![
            ("expected".to_owned(), expected.to_owned()),
            ("found".to_owned(), found.to_owned()),
        ];
        diagnostic.fixes.push(CodeAction {
            kind: CodeActionKind::NormalizeListMarker,
            fallback_title: format!("Use {expected:?} for this list"),
            is_preferred: true,
            edits: vec![TextEdit::replace(range, expected)],
        });
        out.push(diagnostic);
    }
    run.clear();
}

fn analyse_blank_lines(
    config: &LintConfig,
    node: &RedNode,
    owning: &Range<BufferOffset>,
    out: &mut Vec<Diagnostic>,
) {
    let level = config.rules.consecutive_blank_lines;
    if level == LintLevel::Off {
        return;
    }
    let maximum = config.options.max_consecutive_blank_lines as usize;
    let mut lines = Vec::new();
    let mut start = node.range().start;
    for token in node.descendant_tokens() {
        if token.kind() == TokenKind::LineEnding {
            lines.push(start..token.range().end);
            start = token.range().end;
        }
    }
    if start < node.range().end {
        lines.push(start..node.range().end);
    }
    if lines.len() <= maximum {
        return;
    }
    let range = lines[maximum].start..node.range().end;
    let actual = lines.len();
    let mut diagnostic = finding(
        owning,
        DiagnosticCode::Vml003,
        level,
        range.clone(),
        format!("{actual} consecutive blank lines exceed the limit of {maximum}"),
    );
    diagnostic.args = vec![
        ("actual".to_owned(), actual.to_string()),
        ("maximum".to_owned(), maximum.to_string()),
    ];
    diagnostic.fixes.push(CodeAction {
        kind: CodeActionKind::CollapseBlankLines,
        fallback_title: format!("Keep at most {maximum} consecutive blank lines"),
        is_preferred: true,
        edits: vec![TextEdit::delete(range)],
    });
    out.push(diagnostic);
}

fn finding(
    owning: &Range<BufferOffset>,
    code: DiagnosticCode,
    level: LintLevel,
    span: Range<BufferOffset>,
    message: impl Into<String>,
) -> Diagnostic {
    let mut diagnostic = Diagnostic::new(code, span, owning.clone(), Vec::new(), message);
    diagnostic.severity = level.severity();
    diagnostic
}

/// The preferred edits for every diagnostic in `set`, as one sorted,
/// non-overlapping transaction. Callers can first filter the set to the action
/// kinds their interaction allows. A whole-line deletion subsumes whitespace
/// deletions inside it; any other overlap is rejected rather than hidden by a
/// fallback.
pub fn preferred_diagnostic_edits(set: &DiagnosticSet) -> Result<Vec<TextEdit>, LintFixError> {
    preferred_edits(set, |_| true)
}

/// The preferred edits for every lint in `set`, as one sorted, non-overlapping
/// transaction.
pub fn preferred_lint_edits(set: &DiagnosticSet) -> Result<Vec<TextEdit>, LintFixError> {
    preferred_edits(set, |diagnostic| diagnostic.code.is_lint())
}

fn preferred_edits(
    set: &DiagnosticSet,
    include: impl Fn(&Diagnostic) -> bool,
) -> Result<Vec<TextEdit>, LintFixError> {
    let mut edits: Vec<TextEdit> = set
        .iter()
        .filter(|diagnostic| include(diagnostic))
        .filter_map(|diagnostic| diagnostic.fixes.iter().find(|fix| fix.is_preferred))
        .flat_map(|fix| fix.edits.clone())
        .collect();
    edits.sort_by_key(|edit| (edit.range.start, Reverse(edit.range.end)));

    let mut out: Vec<TextEdit> = Vec::with_capacity(edits.len());
    for edit in edits {
        if let Some(previous) = out.last_mut() {
            if previous.range == edit.range && previous.replacement == edit.replacement {
                continue;
            }
            if edit.range.start == previous.range.start
                && edit.range.start == edit.range.end
                && previous.replacement.is_empty()
                && !edit.replacement.is_empty()
            {
                // Merge a zero-width insertion at the start of a pure deletion
                // (e.g. `VMD104` padding `" |"` before `VML001` trailing space).
                previous.replacement = edit.replacement;
                continue;
            }
            if edit.range.start < previous.range.end {
                let subsumed = previous.replacement.is_empty()
                    && edit.replacement.is_empty()
                    && edit.range.end <= previous.range.end;
                if subsumed {
                    continue;
                }
                return Err(LintFixError);
            }
        }
        out.push(edit);
    }
    Ok(out)
}

/// The preferred lint fixes cannot form one valid transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LintFixError;

impl fmt::Display for LintFixError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("lint fixes overlap and cannot be applied as one transaction")
    }
}

impl std::error::Error for LintFixError {}
