//! Block presentation: what a canvas draws for one top-level block.
//!
//! [`present_block`] flattens a block into *leaves* (paragraphs, headings,
//! code blocks, ...), each with the stack of containers it sits in and its
//! display text split into styled [`Run`]s. It answers *what* to draw, never
//! how many pixels. The text visible in a leaf is its buffer text without
//! the folds of the [`FoldSource`]; styles come from the resolved inline
//! tree. The cost is proportional to the size of the one block.

mod flatten;
mod link;
mod runs;
mod types;
mod walk;

use std::ops::Range;

use pica_buffer::{BufferOffset, Rope};
use pica_markdown::SyntaxTree;

pub use types::{
    BlockPresentation, Container, Leaf, LeafKind, LinkTarget, ListMarker, Run, RunStyle, TokenClass,
};

use crate::FoldSource;

/// Presents the top-level block with index `block` of `syntax`, whose text is
/// `text`, under the folds of `map`; `None` when `block` is out of range.
///
/// The leaves are contiguous and cover the block; the runs of every leaf tile
/// its text without the folds in it and without its last visible line ending. `map` should be built from the same `text`
/// and `syntax`; under [`ProjectionPolicy::RawSource`](crate::ProjectionPolicy)
/// it has no folds and every byte is visible.
#[must_use]
pub fn present_block(
    text: &Rope,
    syntax: &SyntaxTree,
    map: &impl FoldSource,
    block: usize,
) -> Option<BlockPresentation> {
    let node = syntax.top_level_block(block)?;
    let range = node.range();
    let leaves = flatten::leaves(text, syntax, map, node);
    Some(BlockPresentation { range, leaves })
}

/// Presents only the leaves of top-level `block` that intersect `viewport`,
/// skipping offscreen subtrees of huge blocks (such as a 50,000-item list) in
/// O(viewport) styled leaves.
///
/// Every returned leaf has the same `range`, `content_range`, `kind`,
/// `containers` and `runs` as in [`present_block`]. Returns `None` when
/// `block` is out of range.
#[must_use]
pub fn present_block_range(
    text: &Rope,
    syntax: &SyntaxTree,
    map: &impl FoldSource,
    block: usize,
    viewport: Range<BufferOffset>,
) -> Option<BlockPresentation> {
    let node = syntax.top_level_block(block)?;
    let range = node.range();
    if viewport.end <= range.start || viewport.start >= range.end {
        return Some(BlockPresentation {
            range,
            leaves: Vec::new(),
        });
    }
    let leaves = if viewport.start <= range.start && viewport.end >= range.end {
        flatten::leaves(text, syntax, map, node)
    } else {
        flatten::leaves_in_range(text, syntax, map, node, viewport)
    };
    Some(BlockPresentation { range, leaves })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProjectionPolicy, ViewportProjection};
    use pica_markdown::DialectFlags;

    #[test]
    fn present_block_range_matches_full_presentation_slices() {
        let mut src = String::new();
        for i in 1..=25 {
            src.push_str(&format!(
                "{i}. 项目 {i} **粗体** [链接](a.md) `code`\n\n    second paragraph {i}\n"
            ));
        }
        let rope = Rope::from(src.as_str());
        let tree = SyntaxTree::parse(&rope.reader(), DialectFlags::pica());
        let map = ViewportProjection::new(&rope, &tree, ProjectionPolicy::LiveWysiwyg, &[], None);
        let full = present_block(&rope, &tree, &map, 0).expect("full block");
        assert!(full.leaves.len() >= 50);

        for (raw_start, raw_end) in [
            (0, 40),
            (100, 350),
            (src.len() / 2, src.len() / 2 + 200),
            (src.len() - 120, src.len()),
        ] {
            let start = src.floor_char_boundary(raw_start);
            let end = src.ceil_char_boundary(raw_end.min(src.len()));
            let vp = BufferOffset::new(start)..BufferOffset::new(end);
            let sliced = present_block_range(&rope, &tree, &map, 0, vp.clone()).expect("slice");
            let expected: Vec<Leaf> = full
                .leaves
                .iter()
                .filter(|leaf| leaf.range.end > vp.start && leaf.range.start < vp.end)
                .cloned()
                .collect();
            assert_eq!(
                sliced.leaves, expected,
                "mismatch for viewport {start}..{end}"
            );
        }
    }
}
