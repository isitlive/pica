//! Fast-path top-level `block_ref` lookup avoiding full-document hashing on `1m_long` files.

use std::sync::Arc;

use pica_buffer::TextSource;

use crate::block_ref::{
    BlockIndex, BlockRef, IndexedBlock, MAX_EXCERPT_CHARS, block_kind_name,
    compute_block_fingerprint, summarize_excerpt,
};
use crate::cst::text_without_prefixes;
use crate::tree::SyntaxTree;

impl BlockIndex {
    /// Fast-path top-level resolution for a single `#N~xxxx` reference on large
    /// documents: seeks directly to the targeted addressable top-level block in
    /// `O(log N)` via the persistent `AddressableBlockIndex` summary, avoiding
    /// scanning or hashing every other block in a 1M-char document.
    /// Returns `None` if the block moved, is nested, or is stale (caller should
    /// fall back to [`BlockIndex::build`]).
    #[must_use]
    pub fn try_resolve_top_level_exact(
        tree: &SyntaxTree,
        source: &(impl TextSource + ?Sized),
        reference: &BlockRef,
    ) -> Option<IndexedBlock> {
        if reference.path.len() != 1 {
            return None;
        }
        let target_ordinal = reference.path[0];
        let (index, start, green) = tree.top_level_addressable(target_ordinal)?;
        let kind = green.kind();
        let node = tree.top_level_red_from_green(Arc::clone(green), start, index, true);
        let kind_name = block_kind_name(kind);
        let raw = text_without_prefixes(source, &node);
        let fingerprint = compute_block_fingerprint(kind_name, &raw);
        if fingerprint != reference.fingerprint {
            return None;
        }
        Some(IndexedBlock {
            path: vec![target_ordinal],
            block_ref: format!("#{target_ordinal}~{fingerprint}"),
            fingerprint,
            kind,
            kind_name,
            range: node.range(),
            depth: 0,
            excerpt: summarize_excerpt(&raw, MAX_EXCERPT_CHARS),
        })
    }
}
