//! Canonical lossless CST tag extraction (YAML/TOML frontmatter `tags`/`tag`
//! fields plus inline `#tag` tokens outside code, math, HTML, links, and escapes).

use pica_buffer::TextSource;
use serde_json::Value;

use crate::frontmatter::Frontmatter;
use crate::{RedElement, RedNode, SyntaxKind, SyntaxTree, TokenKind};

/// Tags extracted from a single Markdown document via its lossless CST.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocumentTags {
    /// Tags declared in leading YAML/TOML frontmatter (`tags` / `tag`).
    pub frontmatter: Vec<String>,
    /// Inline `#tag` tokens parsed from CST inline content.
    pub inline: Vec<String>,
}

/// Extracts frontmatter tags and CST inline `#tag` tokens from one parsed document.
#[must_use]
pub fn extract_document_tags(
    tree: &SyntaxTree,
    source: &(impl TextSource + ?Sized),
) -> DocumentTags {
    let mut out = DocumentTags::default();

    if let Some(first) = tree.root().child_nodes().next()
        && let Some(fm) = Frontmatter::read(source, &first)
        && let Some(meta) = fm.metadata()
    {
        for (key, value) in &meta {
            if key.eq_ignore_ascii_case("tags") || key.eq_ignore_ascii_case("tag") {
                extract_frontmatter_tag_value(value, &mut out.frontmatter);
            }
        }
    }

    for block in tree.root().child_nodes() {
        collect_inline_tags_in_node(source, tree, &block, &mut out.inline);
    }

    out
}

/// Normalizes a user- or frontmatter-supplied tag string while preserving original case.
#[must_use]
pub fn normalize_tag(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_start_matches('#').trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return None;
    }
    let collapsed: String = trimmed.split_whitespace().collect::<Vec<_>>().join(" ");
    (!collapsed.is_empty()).then_some(collapsed)
}

fn extract_frontmatter_tag_value(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(raw) => {
            for part in raw.split([',', ';']) {
                if let Some(tag) = normalize_tag(part) {
                    out.push(tag);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                if let Some(raw) = item.as_str()
                    && let Some(tag) = normalize_tag(raw)
                {
                    out.push(tag);
                }
            }
        }
        _ => {}
    }
}

fn collect_inline_tags_in_node(
    source: &(impl TextSource + ?Sized),
    tree: &SyntaxTree,
    node: &RedNode,
    out: &mut Vec<String>,
) {
    match node.kind() {
        SyntaxKind::Frontmatter
        | SyntaxKind::FencedCodeBlock
        | SyntaxKind::IndentedCodeBlock
        | SyntaxKind::MathBlock
        | SyntaxKind::HtmlBlock
        | SyntaxKind::LinkReferenceDefinition
        | SyntaxKind::CodeSpan
        | SyntaxKind::InlineMath
        | SyntaxKind::Link
        | SyntaxKind::Image
        | SyntaxKind::Autolink
        | SyntaxKind::InlineHtml
        | SyntaxKind::Escape
        | SyntaxKind::FootnoteRef
        | SyntaxKind::HeadingMarker => return,
        SyntaxKind::InlineContent => {
            let resolved = tree.inline(source, node);
            collect_inline_tags_in_resolved(source, &resolved, out);
            return;
        }
        _ => {}
    }
    for child in node.child_nodes() {
        collect_inline_tags_in_node(source, tree, &child, out);
    }
}

fn collect_inline_tags_in_resolved(
    source: &(impl TextSource + ?Sized),
    node: &RedNode,
    out: &mut Vec<String>,
) {
    match node.kind() {
        SyntaxKind::CodeSpan
        | SyntaxKind::InlineMath
        | SyntaxKind::Link
        | SyntaxKind::Image
        | SyntaxKind::Autolink
        | SyntaxKind::InlineHtml
        | SyntaxKind::Escape
        | SyntaxKind::FootnoteRef => return,
        _ => {}
    }

    let children: Vec<RedElement> = node.children().collect();
    let mut i = 0;
    while i < children.len() {
        match &children[i] {
            RedElement::Node(child_node) => {
                collect_inline_tags_in_resolved(source, child_node, out);
                i += 1;
            }
            RedElement::Token(token) if token.kind() == TokenKind::HashRun => {
                let hash_slice = source.slice(token.range());
                if hash_slice.as_ref() == "#" && precedes_tag_boundary(source, &children, i) {
                    let mut tag = String::new();
                    let mut expected_start = token.range().end;
                    let mut j = i + 1;
                    while j < children.len() {
                        let RedElement::Token(next_tok) = &children[j] else {
                            break;
                        };
                        if next_tok.range().start != expected_start
                            || !matches!(
                                next_tok.kind(),
                                TokenKind::Text
                                    | TokenKind::HyphenRun
                                    | TokenKind::UnderscoreRun
                                    | TokenKind::OtherPunct
                            )
                        {
                            break;
                        }
                        let piece = source.slice(next_tok.range());
                        let mut valid_len = 0_usize;
                        let mut stopped_early = false;
                        for ch in piece.chars() {
                            if ch.is_alphanumeric() || matches!(ch, '-' | '_' | '/') {
                                valid_len += ch.len_utf8();
                            } else {
                                stopped_early = true;
                                break;
                            }
                        }
                        if valid_len == 0 {
                            break;
                        }
                        tag.push_str(&piece[..valid_len]);
                        expected_start = next_tok.range().end;
                        j += 1;
                        if stopped_early {
                            break;
                        }
                    }
                    let cleaned = tag.trim_end_matches(['/', '-', '_']);
                    if !cleaned.is_empty()
                        && !cleaned.starts_with('/')
                        && cleaned.len() <= 128
                        && cleaned.chars().any(char::is_alphabetic)
                    {
                        out.push(cleaned.to_owned());
                    }
                    i = j;
                } else {
                    i += 1;
                }
            }
            RedElement::Token(_) => i += 1,
        }
    }
}

fn precedes_tag_boundary(
    source: &(impl TextSource + ?Sized),
    siblings: &[RedElement],
    index: usize,
) -> bool {
    if index == 0 {
        return true;
    }
    match &siblings[index - 1] {
        RedElement::Node(prev) => matches!(
            prev.kind(),
            SyntaxKind::SoftBreak | SyntaxKind::HardBreak | SyntaxKind::OpenDelim
        ),
        RedElement::Token(prev) => match prev.kind() {
            TokenKind::Whitespace
            | TokenKind::LineEnding
            | TokenKind::OpenParen
            | TokenKind::OpenBracket
            | TokenKind::Pipe => true,
            TokenKind::OtherPunct => source
                .slice(prev.range())
                .chars()
                .next_back()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_' && c != '/'),
            _ => false,
        },
    }
}
