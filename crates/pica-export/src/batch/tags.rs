//! Lossless CST tag extraction delegating to `pica_markdown::tags`
//! for batch export `--tag` filtering.

use std::collections::HashSet;

use pica_buffer::Rope;
use pica_markdown::SyntaxTree;

/// Extracts all lowercased frontmatter (`tags` / `tag`) and CST inline `#tag`
/// values from a parsed note without matching inside code blocks, math, or HTML.
#[must_use]
pub(crate) fn extract_note_tags_lower(tree: &SyntaxTree, rope: &Rope) -> HashSet<String> {
    let doc = pica_markdown::tags::extract_document_tags(tree, rope);
    doc.frontmatter
        .into_iter()
        .chain(doc.inline)
        .map(|tag| tag.to_lowercase())
        .collect()
}

/// Normalizes a user- or frontmatter-supplied tag string to lowercase.
#[must_use]
pub(crate) fn normalize_tag_lower(raw: &str) -> Option<String> {
    pica_markdown::tags::normalize_tag(raw).map(|tag| tag.to_lowercase())
}
