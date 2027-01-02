//! Crate-private queries over the concrete syntax tree, shared by the
//! commands, the display map and the table view: the node chain at an
//! offset, the resolved inline content around a range, and the marker
//! structure of headings and list items.

use pica_buffer::{BufferOffset, Rope, TextSource};
use pica_markdown::{RedElement, RedNode, SyntaxKind, SyntaxTree, TokenKind};
use std::ops::Range;

/// Returns `true` for the leaf block kinds: blocks that hold text or code and
/// have no block children.
pub(crate) fn is_leaf_block(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::BlankLines
            | SyntaxKind::Paragraph
            | SyntaxKind::Heading
            | SyntaxKind::ThematicBreak
            | SyntaxKind::FencedCodeBlock
            | SyntaxKind::IndentedCodeBlock
            | SyntaxKind::MathBlock
            | SyntaxKind::HtmlBlock
            | SyntaxKind::LinkReferenceDefinition
            | SyntaxKind::Frontmatter
            | SyntaxKind::Table
    )
}

/// Returns `true` when a top-level block of `kind` can be or contain a `Table`.
pub(crate) fn can_contain_table(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::Table
            | SyntaxKind::BlockQuote
            | SyntaxKind::Callout
            | SyntaxKind::List
            | SyntaxKind::ListItem
            | SyntaxKind::FootnoteDefinition
    )
}

/// Returns the source range of the single `TableCell` containing `range`
/// (boundaries included), without constructing a full [`crate::TableView`].
///
/// Mirrors `TableView::at` + `cell_at` + `cell_source_range` exactly, but runs
/// in O(depth + row_columns) and exits in O(log blocks) when the top-level
/// block cannot contain a table.
pub(crate) fn table_cell_at(
    tree: &SyntaxTree,
    range: &Range<BufferOffset>,
) -> Option<Range<BufferOffset>> {
    let top_kind = tree
        .top_level_index_at(range.start)
        .and_then(|idx| tree.top_level_kind(idx))?;
    if !can_contain_table(top_kind) {
        return None;
    }
    let chain = node_chain_at(tree, range.start);
    let table_pos = chain
        .iter()
        .position(|node| node.kind() == SyntaxKind::Table)?;
    let table = &chain[table_pos];
    // Verify the table has at least a header row and a delimiter row (same
    // validity check as `TableView::new`), inspecting only the first rows.
    let mut has_delimiter = false;
    let mut row_count = 0usize;
    for child in table.child_nodes() {
        match child.kind() {
            SyntaxKind::TableHeaderRow | SyntaxKind::TableBodyRow => {
                row_count += 1;
            }
            SyntaxKind::TableDelimiterRow => {
                row_count += 1;
                has_delimiter = true;
            }
            _ => {}
        }
        if has_delimiter && row_count >= 2 {
            break;
        }
    }
    if !has_delimiter || row_count < 2 {
        return None;
    }
    let row = chain.get(table_pos + 1)?;
    if !matches!(
        row.kind(),
        SyntaxKind::TableHeaderRow | SyntaxKind::TableBodyRow
    ) {
        return None;
    }
    // Check if the chain already descended directly into a `TableCell`.
    if let Some(cell) = chain.get(table_pos + 2)
        && cell.kind() == SyntaxKind::TableCell
    {
        let cell_range = cell.range();
        return (cell_range.start <= range.start && range.end <= cell_range.end)
            .then_some(cell_range);
    }
    // Caret may sit right at `cell.end` (before a pipe or line ending), where
    // half-open `node_chain_at` stops at the row. Scan only this row's cells.
    let cell = row
        .child_nodes()
        .filter(|child| child.kind() == SyntaxKind::TableCell)
        .find(|cell| range.start <= cell.range().end)?;
    let cell_range = cell.range();
    (cell_range.start <= range.start && range.end <= cell_range.end).then_some(cell_range)
}

/// Returns `true` for the container kinds whose lines carry a prefix.
pub(crate) fn is_container(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::BlockQuote | SyntaxKind::Callout | SyntaxKind::ListItem
    )
}

/// Returns the innermost nodes containing `offset`, outermost first. The
/// first one is the top-level block. The end of the document belongs to the
/// last node that ends there.
pub(crate) fn node_chain_at(tree: &SyntaxTree, offset: BufferOffset) -> Vec<RedNode> {
    let Some(top) = tree.top_level_block_at(offset) else {
        return Vec::new();
    };
    let mut chain = vec![top];
    while let Some(current) = chain.last() {
        let end = current.range().end;
        let next = current
            .child_nodes()
            .find(|child| {
                let range = child.range();
                range.start <= offset && offset < range.end
            })
            .or_else(|| {
                (offset == end)
                    .then(|| current.child_nodes().last())
                    .flatten()
                    .filter(|child| child.range().end == offset)
            });
        match next {
            Some(node) => chain.push(node),
            None => break,
        }
    }
    chain
}

/// Returns the resolved `InlineContent` node that contains `range`
/// (boundaries included), or `None` when the range is not inside one inline
/// content. A caret in the trailing whitespace of a paragraph or heading
/// line, which the syntax tree keeps outside the inline content, counts as
/// inside the content that precedes it.
pub(crate) fn inline_content_containing(
    tree: &SyntaxTree,
    text: &impl TextSource,
    range: &Range<BufferOffset>,
) -> Option<RedNode> {
    let mut pending = vec![tree.top_level_block_at(range.start)?];
    let mut trailing = None;
    while let Some(node) = pending.pop() {
        let node_range = node.range();
        if node_range.start > range.start || node_range.end < range.end {
            continue;
        }
        match node.kind() {
            SyntaxKind::InlineContent => return Some(tree.inline(text, &node)),
            SyntaxKind::Paragraph | SyntaxKind::Heading if range.is_empty() => {
                trailing = node
                    .child_nodes()
                    .filter(|child| child.kind() == SyntaxKind::InlineContent)
                    .find(|child| child.range().end <= range.start);
            }
            _ => {}
        }
        pending.extend(node.child_nodes());
    }
    let content = trailing?;
    // Only whitespace may separate the content from the caret.
    let gap = text.slice(content.range().end..range.start);
    gap.chars()
        .all(|c| c.is_whitespace() && c != '\n' && c != '\r')
        .then(|| tree.inline(text, &content))
}

// ── heading.rs ─────────────────────────────────────────────────────────────────
// The parts of a heading that commands act on.

/// The marker structure of an ATX or setext `Heading`.
#[derive(Clone, Debug)]
pub(crate) struct HeadingParts {
    /// The opening `#` run of an ATX heading; `None` for a setext heading.
    pub(crate) open: Option<Range<BufferOffset>>,
    /// Where the heading text starts: after the opening marker and the
    /// whitespace following it (for a setext heading, the heading start).
    pub(crate) content_start: BufferOffset,
    /// The `InlineContent` range, if the heading has text.
    pub(crate) inline: Option<Range<BufferOffset>>,
    /// An ATX closing `#` run together with the whitespace before it.
    pub(crate) close: Option<Range<BufferOffset>>,
    /// The setext underline marker.
    pub(crate) underline: Option<Range<BufferOffset>>,
}

impl HeadingParts {
    /// Reads the markers of `heading`.
    pub(crate) fn of(heading: &RedNode) -> Self {
        let children: Vec<RedElement> = heading.children().collect();
        let inline = children.iter().find_map(|child| match child {
            RedElement::Node(node) if node.kind() == SyntaxKind::InlineContent => {
                Some(node.range())
            }
            _ => None,
        });
        let markers: Vec<(usize, Range<BufferOffset>)> = children
            .iter()
            .enumerate()
            .filter_map(|(index, child)| match child {
                RedElement::Node(node) if node.kind() == SyntaxKind::HeadingMarker => {
                    Some((index, node.range()))
                }
                _ => None,
            })
            .collect();
        let after_text = |marker: &Range<BufferOffset>| {
            inline.as_ref().is_some_and(|text| text.end <= marker.start)
        };
        let start = heading.range().start;
        match markers.as_slice() {
            [(_, marker)] if inline.is_some() && after_text(marker) => Self {
                open: None,
                content_start: start,
                inline,
                close: None,
                underline: Some(marker.clone()),
            },
            [(first_index, first), rest @ ..] => {
                let gap_end = match children.get(first_index + 1) {
                    Some(RedElement::Token(token)) if token.kind() == TokenKind::Whitespace => {
                        token.range().end
                    }
                    _ => first.end,
                };
                let content_start = inline.as_ref().map_or(gap_end, |text| text.start);
                let close = rest.first().map(|(index, marker)| {
                    let before = index
                        .checked_sub(1)
                        .and_then(|before| children.get(before))
                        .filter(|child| {
                            matches!(child, RedElement::Token(token) if token.kind() == TokenKind::Whitespace)
                        })
                        .map_or(marker.start, |child| child.range().start);
                    before..marker.end
                });
                Self {
                    open: Some(first.clone()),
                    content_start,
                    inline,
                    close,
                    underline: None,
                }
            }
            [] => Self {
                open: None,
                content_start: start,
                inline,
                close: None,
                underline: None,
            },
        }
    }
}

// ── item.rs ─────────────────────────────────────────────────────────────────
// The parts of a list item that commands act on.

/// The marker region of a `ListItem`, read from its children.
#[derive(Clone, Debug)]
pub(crate) struct ItemParts {
    /// The `ListMarker` node's range.
    pub(crate) marker: Range<BufferOffset>,
    /// The end of the whitespace after the marker (the content column of the
    /// item); equals `marker.end` when there is none.
    pub(crate) gap_end: BufferOffset,
    /// The `TaskCheckbox` range of a task item.
    pub(crate) checkbox: Option<Range<BufferOffset>>,
    /// Where the item's text starts: after the marker, the gap, the checkbox
    /// and the whitespace that follows it.
    pub(crate) content_start: BufferOffset,
}

impl ItemParts {
    /// Reads the marker region of `item`, or `None` for a node without a
    /// list marker.
    pub(crate) fn of(item: &RedNode) -> Option<Self> {
        let mut children = item.children().skip_while(
            |child| !matches!(child, RedElement::Node(node) if node.kind() == SyntaxKind::ListMarker),
        );
        let marker = children.next()?.range();
        let mut gap_end = marker.end;
        let mut checkbox = None;
        let mut content_start = marker.end;
        let mut rest = children.peekable();
        if let Some(RedElement::Token(token)) = rest.peek()
            && token.kind() == TokenKind::Whitespace
        {
            gap_end = token.range().end;
            content_start = gap_end;
            rest.next();
        }
        if let Some(RedElement::Node(node)) = rest.peek()
            && node.kind() == SyntaxKind::TaskCheckbox
        {
            let range = node.range();
            content_start = range.end;
            checkbox = Some(range);
            rest.next();
            // The whitespace after the checkbox opens the paragraph.
            if let Some(RedElement::Node(paragraph)) = rest.next()
                && let Some(RedElement::Token(space)) = paragraph.children().next()
                && space.kind() == TokenKind::Whitespace
            {
                content_start = space.range().end;
            }
        }
        Some(Self {
            marker,
            gap_end,
            checkbox,
            content_start,
        })
    }

    /// Whether the item has no body after its markers. A literal bare
    /// checkbox is also accepted for dialects without task list recognition.
    pub(crate) fn is_empty(&self, item: &RedNode, text: &Rope) -> bool {
        let mut blocks = item.child_nodes().filter(|child| {
            !matches!(
                child.kind(),
                SyntaxKind::ListMarker
                    | SyntaxKind::TaskCheckbox
                    | SyntaxKind::BlankLines
                    | SyntaxKind::ContainerPrefix
            )
        });
        match (blocks.next(), blocks.next()) {
            (None, _) => true,
            (Some(block), None) => {
                block.kind() == SyntaxKind::Paragraph
                    && block
                        .child_nodes()
                        .find(|child| child.kind() == SyntaxKind::InlineContent)
                        .is_none_or(|content| {
                            content.range().is_empty() || is_bare_checkbox(&content, text)
                        })
            }
            _ => false,
        }
    }

    /// Returns the item's first block node: the paragraph, heading or nested
    /// block that follows the marker region.
    pub(crate) fn first_block(item: &RedNode) -> Option<RedNode> {
        item.child_nodes().find(|child| {
            !matches!(
                child.kind(),
                SyntaxKind::ListMarker | SyntaxKind::TaskCheckbox | SyntaxKind::ContainerPrefix
            )
        })
    }
}

/// Returns `true` when `content` is exactly `[ ]`, `[x]` or `[X]`.
fn is_bare_checkbox(content: &RedNode, text: &Rope) -> bool {
    let tokens = content.descendant_tokens();
    match tokens.as_slice() {
        [open, mid, close] => {
            open.kind() == TokenKind::OpenBracket
                && close.kind() == TokenKind::CloseBracket
                && match mid.kind() {
                    TokenKind::Whitespace => true,
                    TokenKind::Text => matches!(text.slice(mid.range()).as_ref(), "x" | "X"),
                    _ => false,
                }
        }
        _ => false,
    }
}
