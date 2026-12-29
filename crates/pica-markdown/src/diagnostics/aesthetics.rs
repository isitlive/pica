//! Aesthetic visual-contrast diagnostics (`VML004`) and workspace-defined
//! custom regex rules (`VML005`) over the lossless CST.

use std::ops::Range;

use pica_buffer::{BufferOffset, TextEdit, TextSource};
use regex::RegexBuilder;

use super::config::{
    AestheticsOptions, CustomLintScope, LintConfig, LintLevel, MAX_CUSTOM_REGEX_SIZE_BYTES,
};
use super::{CodeAction, CodeActionKind, Diagnostic, DiagnosticCode};
use crate::red::{RedElement, RedNode};
use crate::syntax_kind::{SyntaxKind, TokenKind};
use crate::tree::SyntaxTree;

/// Maximum findings emitted per single custom regex rule in one document.
const MAX_MATCHES_PER_CUSTOM_RULE: usize = 200;

/// Runs `VML004` (weighted emphasis-density / visual-contrast check) across prose paragraphs.
pub(super) fn analyse_aesthetics<S: TextSource + ?Sized>(
    tree: &SyntaxTree,
    source: &S,
    config: &LintConfig,
    out: &mut Vec<Diagnostic>,
    cancelled: &dyn Fn() -> bool,
) {
    let level = config.rules.emphasis_contrast;
    if level == LintLevel::Off {
        return;
    }
    let opts = &config.aesthetics;
    let mut doc_total_chars = 0usize;
    let mut doc_weighted = 0.0f64;
    let mut qualifying_paragraphs = 0usize;
    let mut first_block_span: Option<Range<BufferOffset>> = None;

    let mut stack = vec![tree.root()];
    while let Some(node) = stack.pop() {
        if cancelled() {
            return;
        }
        match node.kind() {
            SyntaxKind::FencedCodeBlock
            | SyntaxKind::IndentedCodeBlock
            | SyntaxKind::MathBlock
            | SyntaxKind::Frontmatter
            | SyntaxKind::HtmlBlock
            | SyntaxKind::Table => continue,
            SyntaxKind::Heading => {
                if first_block_span.is_none() {
                    first_block_span = Some(node.range());
                }
                continue;
            }
            SyntaxKind::Paragraph => {
                if first_block_span.is_none() {
                    first_block_span = Some(node.range());
                }
                let mut total_chars = 0usize;
                let mut weighted = 0.0f64;
                for child in node.child_nodes() {
                    if child.kind() == SyntaxKind::InlineContent {
                        let resolved = tree.inline(source, &child);
                        measure_inline(
                            source,
                            &resolved,
                            0.0,
                            opts,
                            &mut total_chars,
                            &mut weighted,
                        );
                    }
                }
                if total_chars >= opts.min_paragraph_chars {
                    qualifying_paragraphs += 1;
                    doc_total_chars = doc_total_chars.saturating_add(total_chars);
                    doc_weighted += weighted;

                    let ratio = weighted / total_chars as f64;
                    if ratio > opts.max_paragraph_emphasis_ratio {
                        let ratio_pct = (ratio * 100.0).round() as u32;
                        let limit_pct = (opts.max_paragraph_emphasis_ratio * 100.0).round() as u32;
                        let contrast_pct =
                            ((1.0 - ratio.min(1.0)).clamp(0.0, 1.0) * 100.0).round() as u32;
                        let span = node.range();
                        let owning = owning_block(tree, span.clone());
                        let mut diag = Diagnostic::new(
                            DiagnosticCode::Vml004,
                            span,
                            owning,
                            vec![
                                ("ratio".to_owned(), ratio_pct.to_string()),
                                ("limit".to_owned(), limit_pct.to_string()),
                                ("contrast".to_owned(), contrast_pct.to_string()),
                            ],
                            format!(
                                "Over-emphasized paragraph (weighted {ratio_pct}% > {limit_pct}%, contrast {contrast_pct}%)"
                            ),
                        );
                        diag.severity = level.severity();
                        out.push(diag);
                    }
                }
            }
            _ => {
                let children: Vec<_> = node.child_nodes().collect();
                for child in children.into_iter().rev() {
                    stack.push(child);
                }
            }
        }
    }

    if qualifying_paragraphs >= 2 && doc_total_chars >= opts.min_document_chars {
        let doc_ratio = doc_weighted / doc_total_chars as f64;
        if doc_ratio > opts.max_document_emphasis_ratio {
            let ratio_pct = (doc_ratio * 100.0).round() as u32;
            let limit_pct = (opts.max_document_emphasis_ratio * 100.0).round() as u32;
            let contrast_pct = ((1.0 - doc_ratio.min(1.0)).clamp(0.0, 1.0) * 100.0).round() as u32;
            let span = first_block_span.unwrap_or_else(|| tree.root().range());
            let owning = owning_block(tree, span.clone());
            let mut diag = Diagnostic::new(
                DiagnosticCode::Vml004,
                span,
                owning,
                vec![
                    ("ratio".to_owned(), ratio_pct.to_string()),
                    ("limit".to_owned(), limit_pct.to_string()),
                    ("contrast".to_owned(), contrast_pct.to_string()),
                ],
                format!(
                    "Document-wide emphasis density is too high (weighted {ratio_pct}% > {limit_pct}%, contrast {contrast_pct}%)"
                ),
            );
            diag.severity = level.severity();
            out.push(diag);
        }
    }
}

fn measure_inline<S: TextSource + ?Sized>(
    source: &S,
    node: &RedNode,
    active_weight: f64,
    opts: &AestheticsOptions,
    total_chars: &mut usize,
    weighted: &mut f64,
) {
    let next_weight = match node.kind() {
        SyntaxKind::OpenDelim
        | SyntaxKind::CloseDelim
        | SyntaxKind::OpenMathDelim
        | SyntaxKind::CloseMathDelim
        | SyntaxKind::Destination
        | SyntaxKind::Title
        | SyntaxKind::InlineHtml
        | SyntaxKind::InlineMath
        | SyntaxKind::Image
        | SyntaxKind::FootnoteRef => return,
        SyntaxKind::Strong => active_weight.max(opts.strong_weight),
        SyntaxKind::Highlight => active_weight.max(opts.highlight_weight),
        SyntaxKind::Emphasis => active_weight.max(opts.emphasis_weight),
        SyntaxKind::CodeSpan => active_weight.max(opts.code_span_weight),
        _ => active_weight,
    };

    for child in node.children() {
        match child {
            RedElement::Node(sub) => {
                measure_inline(source, &sub, next_weight, opts, total_chars, weighted);
            }
            RedElement::Token(tok) => {
                if matches!(
                    tok.kind(),
                    TokenKind::Whitespace | TokenKind::LineEnding | TokenKind::ByteOrderMark
                ) {
                    continue;
                }
                let text = source.slice(tok.range());
                let count = text.chars().filter(|c| !c.is_whitespace()).count();
                *total_chars = total_chars.saturating_add(count);
                if next_weight > 0.0 {
                    *weighted += count as f64 * next_weight;
                }
            }
        }
    }
}

/// Runs all enabled `[[custom_rules]]` regex checks from `.pica-lint.toml` (`VML005`).
pub(super) fn analyse_custom_rules<S: TextSource + ?Sized>(
    tree: &SyntaxTree,
    source: &S,
    config: &LintConfig,
    out: &mut Vec<Diagnostic>,
    cancelled: &dyn Fn() -> bool,
) {
    if config.custom_rules.is_empty() {
        return;
    }
    let active_rules: Vec<_> = config
        .custom_rules
        .iter()
        .filter(|rule| rule.severity != LintLevel::Off)
        .collect();
    if active_rules.is_empty() {
        return;
    }

    for rule in active_rules {
        if cancelled() {
            return;
        }
        let Ok(re) = RegexBuilder::new(&rule.pattern)
            .size_limit(MAX_CUSTOM_REGEX_SIZE_BYTES)
            .build()
        else {
            continue;
        };
        let ranges = collect_scope_ranges(tree, source, rule.scope, cancelled);
        let mut emitted = 0usize;
        for range in ranges {
            if cancelled() || emitted >= MAX_MATCHES_PER_CUSTOM_RULE {
                break;
            }
            let slice = source.slice(range.clone());
            let text = slice.as_ref();
            for caps in re.captures_iter(text) {
                if emitted >= MAX_MATCHES_PER_CUSTOM_RULE {
                    break;
                }
                let Some(m) = caps.get(0) else {
                    continue;
                };
                if m.start() == m.end() {
                    continue;
                }
                let match_start = BufferOffset::new(range.start.get() + m.start());
                let match_end = BufferOffset::new(range.start.get() + m.end());
                let span = match_start..match_end;
                let owning = owning_block(tree, span.clone());
                let mut diag = Diagnostic::new(
                    DiagnosticCode::Vml005,
                    span.clone(),
                    owning,
                    vec![
                        ("id".to_owned(), rule.id.clone()),
                        ("message".to_owned(), rule.message.clone()),
                    ],
                    format!("[{}] {}", rule.id, rule.message),
                )
                .with_rule_id(rule.id.clone())
                .with_severity(rule.severity.severity());

                if let Some(replacement_tpl) = &rule.replacement {
                    let mut expanded = String::new();
                    caps.expand(replacement_tpl, &mut expanded);
                    diag.fixes.push(CodeAction {
                        kind: CodeActionKind::ApplyCustomRuleFix,
                        fallback_title: format!("Apply custom rule `{}` fix", rule.id),
                        is_preferred: true,
                        edits: vec![TextEdit::replace(span, expanded)],
                    });
                }

                out.push(diag);
                emitted += 1;
            }
        }
    }
}

fn collect_scope_ranges<S: TextSource + ?Sized>(
    tree: &SyntaxTree,
    source: &S,
    scope: CustomLintScope,
    cancelled: &dyn Fn() -> bool,
) -> Vec<Range<BufferOffset>> {
    if scope == CustomLintScope::Raw {
        let r = tree.root().range();
        return if r.start < r.end { vec![r] } else { Vec::new() };
    }
    let mut ranges = Vec::new();
    let mut stack = vec![tree.root()];
    while let Some(node) = stack.pop() {
        if cancelled() {
            return ranges;
        }
        match (scope, node.kind()) {
            (CustomLintScope::Heading, SyntaxKind::Heading) => {
                for child in node.child_nodes() {
                    if child.kind() == SyntaxKind::InlineContent {
                        ranges.push(child.range());
                    }
                }
                continue;
            }
            (CustomLintScope::Code, SyntaxKind::CodeBody) => {
                ranges.push(node.range());
                continue;
            }
            (CustomLintScope::Code, SyntaxKind::InlineContent) => {
                let resolved = tree.inline(source, &node);
                collect_inline_kind(&resolved, SyntaxKind::CodeSpan, &mut ranges);
                continue;
            }
            (CustomLintScope::Math, SyntaxKind::MathBody) => {
                ranges.push(node.range());
                continue;
            }
            (CustomLintScope::Math, SyntaxKind::InlineContent) => {
                let resolved = tree.inline(source, &node);
                collect_inline_kind(&resolved, SyntaxKind::MathBody, &mut ranges);
                continue;
            }
            (
                CustomLintScope::Prose,
                SyntaxKind::FencedCodeBlock
                | SyntaxKind::IndentedCodeBlock
                | SyntaxKind::MathBlock
                | SyntaxKind::Frontmatter
                | SyntaxKind::HtmlBlock,
            ) => continue,
            (CustomLintScope::Prose, SyntaxKind::InlineContent) => {
                let resolved = tree.inline(source, &node);
                collect_prose_spans(&resolved, &mut ranges);
                continue;
            }
            _ => {}
        }
        let children: Vec<_> = node.child_nodes().collect();
        for child in children.into_iter().rev() {
            stack.push(child);
        }
    }
    merge_adjacent_ranges(ranges)
}

fn collect_inline_kind(node: &RedNode, want: SyntaxKind, out: &mut Vec<Range<BufferOffset>>) {
    if node.kind() == want {
        out.push(node.range());
        return;
    }
    for child in node.child_nodes() {
        collect_inline_kind(&child, want, out);
    }
}

fn collect_prose_spans(node: &RedNode, out: &mut Vec<Range<BufferOffset>>) {
    match node.kind() {
        SyntaxKind::CodeSpan
        | SyntaxKind::InlineMath
        | SyntaxKind::InlineHtml
        | SyntaxKind::Destination
        | SyntaxKind::Title
        | SyntaxKind::OpenDelim
        | SyntaxKind::CloseDelim => return,
        _ => {}
    }
    for child in node.children() {
        match child {
            RedElement::Node(sub) => collect_prose_spans(&sub, out),
            RedElement::Token(tok) => {
                if tok.kind() != TokenKind::ByteOrderMark {
                    out.push(tok.range());
                }
            }
        }
    }
}

fn merge_adjacent_ranges(mut ranges: Vec<Range<BufferOffset>>) -> Vec<Range<BufferOffset>> {
    ranges.sort_by_key(|r| (r.start, r.end));
    let mut merged: Vec<Range<BufferOffset>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if range.start >= range.end {
            continue;
        }
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            if range.end > last.end {
                last.end = range.end;
            }
            continue;
        }
        merged.push(range);
    }
    merged
}

fn owning_block(tree: &SyntaxTree, span: Range<BufferOffset>) -> Range<BufferOffset> {
    tree.top_level_index_at(span.start)
        .and_then(|index| tree.top_level_range(index))
        .unwrap_or(span)
}
