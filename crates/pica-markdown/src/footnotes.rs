//! Lossless CST extraction for Markdown footnote definitions (`[^id]: ...`).

use std::collections::HashMap;
use std::ops::Range;

use pica_buffer::{BufferOffset, TextSource};

use crate::cst::{child_of_kind, footnote_id, text_without_prefixes};
use crate::red::RedNode;
use crate::refs::normalize_label;
use crate::syntax_kind::SyntaxKind;
use crate::tree::SyntaxTree;

/// One extracted CST `SyntaxKind::FootnoteDefinition` ready for hover preview & jump.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FootnoteDef {
    /// Raw footnote identifier as written (e.g. `"1"` or `"note"`).
    pub id: String,
    /// Normalised identifier matching `ReferenceIndex` lookup.
    pub normalized_id: String,
    /// 1-based footnote number when assigned by the document's reference index.
    pub number: Option<u32>,
    /// Exact byte range of the footnote definition block.
    pub range: Range<BufferOffset>,
    /// Clean body Markdown with leading `[^id]:` marker and continuation indents removed.
    pub body_markdown: String,
}

/// Complete document-level footnote definition index.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FootnoteIndex {
    /// Map from normalised footnote label -> extracted footnote definition.
    pub footnotes: HashMap<String, FootnoteDef>,
}

impl FootnoteIndex {
    /// Extracts all `SyntaxKind::FootnoteDefinition` blocks from `tree`.
    #[must_use]
    pub fn extract(tree: &SyntaxTree, source: &(impl TextSource + ?Sized)) -> Self {
        let mut footnotes = HashMap::new();
        if !tree.references().footnotes().is_empty() {
            collect_footnotes_recursive(tree, source, &tree.root(), &mut footnotes);
        }
        Self { footnotes }
    }

    /// Looks up a footnote definition by raw or normalised label.
    #[must_use]
    pub fn footnote(&self, label: &str) -> Option<&FootnoteDef> {
        self.footnotes.get(&normalize_label(label))
    }

    /// Returns `true` when there are no footnote definitions.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.footnotes.is_empty()
    }
}

fn collect_footnotes_recursive(
    tree: &SyntaxTree,
    source: &(impl TextSource + ?Sized),
    parent: &RedNode,
    out: &mut HashMap<String, FootnoteDef>,
) {
    for node in parent.child_nodes() {
        match node.kind() {
            SyntaxKind::FootnoteDefinition => {
                if let Some(raw_id) = footnote_id(source, &node) {
                    let norm = normalize_label(&raw_id);
                    out.entry(norm.clone()).or_insert_with(|| {
                        let number = tree.references().footnote(&raw_id).map(|e| e.number);
                        let body = extract_footnote_body(source, &node);
                        FootnoteDef {
                            id: raw_id,
                            normalized_id: norm,
                            number,
                            range: node.range(),
                            body_markdown: body,
                        }
                    });
                }
                collect_footnotes_recursive(tree, source, &node, out);
            }
            SyntaxKind::BlockQuote
            | SyntaxKind::Callout
            | SyntaxKind::List
            | SyntaxKind::ListItem => {
                collect_footnotes_recursive(tree, source, &node, out);
            }
            _ => {}
        }
    }
}

fn extract_footnote_body(source: &(impl TextSource + ?Sized), node: &RedNode) -> String {
    let mut parts = Vec::new();
    for child in node.child_nodes() {
        if matches!(
            child.kind(),
            SyntaxKind::FootnoteMarker | SyntaxKind::ContainerPrefix
        ) {
            continue;
        }
        let chunk = text_without_prefixes(source, &child);
        let trimmed = chunk.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_owned());
        }
    }
    if !parts.is_empty() {
        return parts.join("\n\n");
    }
    // Fallback for single-line definitions without nested paragraph children.
    let marker_end = child_of_kind(node, SyntaxKind::FootnoteMarker)
        .map_or(node.range().start, |m| m.range().end);
    source.slice(marker_end..node.range().end).trim().to_owned()
}
