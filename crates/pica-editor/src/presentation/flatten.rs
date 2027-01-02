//! Flattening a top-level block into leaves with their container stacks.
//!
//! The walk keeps the open containers in a vector and uses an explicit work
//! stack, so nesting depth costs heap, not call stack.

use super::types::{Container, Leaf, LeafKind, ListMarker, RunStyle, TokenClass};
use super::walk::{Ctx, Span, Walk};
use crate::FoldSource;
use crate::presentation::runs::into_runs;
use pica_buffer::{BufferOffset, Rope, TextSource};
use pica_markdown::cst::footnote_id;
use pica_markdown::{RedElement, RedNode, RedToken, SyntaxKind, SyntaxTree, TokenKind};
use std::ops::Range;

/// The text of tokens from the same syntax tree.
fn tokens_text(text: &Rope, tokens: &[RedToken]) -> String {
    let mut out = String::new();
    for token in tokens {
        out.push_str(&text.slice(token.range()));
    }
    out
}

fn is_block_kind(kind: SyntaxKind) -> bool {
    matches!(
        kind,
        SyntaxKind::BlockQuote
            | SyntaxKind::Callout
            | SyntaxKind::List
            | SyntaxKind::ListItem
            | SyntaxKind::FootnoteDefinition
            | SyntaxKind::Paragraph
            | SyntaxKind::Heading
            | SyntaxKind::FencedCodeBlock
            | SyntaxKind::IndentedCodeBlock
            | SyntaxKind::MathBlock
            | SyntaxKind::HtmlBlock
            | SyntaxKind::ThematicBreak
            | SyntaxKind::Table
            | SyntaxKind::Frontmatter
            | SyntaxKind::LinkReferenceDefinition
            | SyntaxKind::BlankLines
    )
}

/// Compact representation of a non-leaf token (container marker, prefix,
/// checkbox, whitespace, or line ending) collected lazily during the walk.
#[derive(Clone, Debug)]
struct InterToken {
    range: Range<BufferOffset>,
    line_ending: bool,
}

enum Work {
    /// Visits a node; `ordinal` is the number of an item of an ordered list.
    Visit(RedNode, Option<u64>),
    /// Records a direct token of a container.
    Token(InterToken),
    /// The title line of a callout: its header, trailing spans up to its line
    /// ending, and the end offset of that line ending (if any).
    Title(RedNode, Vec<Span>, Option<BufferOffset>),
    /// Leaves the container opened by the node.
    Exit(RedNode),
}

/// Returns the leaves of the top-level `block`, in document order.
pub(super) fn leaves(
    text: &Rope,
    syntax: &SyntaxTree,
    map: &impl FoldSource,
    block: RedNode,
) -> Vec<Leaf> {
    let (flattener, block_range) = flatten(text, syntax, map, block, None);
    flattener.finish(&block_range)
}

/// Returns only the leaves of `block` intersecting `viewport`, in document order.
pub(super) fn leaves_in_range(
    text: &Rope,
    syntax: &SyntaxTree,
    map: &impl FoldSource,
    block: RedNode,
    viewport: Range<BufferOffset>,
) -> Vec<Leaf> {
    let (flattener, block_range) = flatten(text, syntax, map, block, Some(viewport));
    flattener.finish(&block_range)
}

/// Walks the structure of `block`, recording every leaf without styling it.
fn flatten<'a, F: FoldSource>(
    text: &'a Rope,
    syntax: &'a SyntaxTree,
    map: &'a F,
    block: RedNode,
    viewport: Option<Range<BufferOffset>>,
) -> (Flattener<'a, F>, Range<BufferOffset>) {
    let block_range = block.range();
    let mut flattener = Flattener {
        text,
        syntax,
        map,
        viewport,
        inter_tokens: Vec::new(),
        cursor: block_range.start,
        clipped_end: false,
        containers: Vec::new(),
        opened: Vec::new(),
        pending: Vec::new(),
    };
    let mut stack = vec![Work::Visit(block, None)];
    while let Some(work) = stack.pop() {
        match work {
            Work::Visit(node, ordinal) => flattener.visit(node, ordinal, &mut stack),
            Work::Token(token) => {
                if token.range.start < token.range.end && token.range.end > flattener.cursor {
                    flattener.inter_tokens.push(token);
                }
            }
            Work::Title(header, trailing, ending_end) => {
                flattener.title(&header, trailing, ending_end);
            }
            Work::Exit(node) => flattener.exit(&node),
        }
    }
    (flattener, block_range)
}

/// Where the inline spans of a leaf come from.
enum Body {
    /// Spans that were cheap to compute when the leaf was recorded.
    Spans(Vec<Span>),
    /// A block node walked only if its leaf's runs are asked for.
    Node {
        node: RedNode,
        base: RunStyle,
        resolve_inline: bool,
    },
}

/// A leaf whose runs are not computed yet: the last leaf of a block also
/// takes the bytes after its content, which are only known at the end.
struct Pending {
    content_range: Range<BufferOffset>,
    kind: LeafKind,
    containers: Vec<Container>,
    /// Where the container markers between the previous leaf and this one lie.
    lead: Range<BufferOffset>,
    body: Body,
}

struct OpenContainer {
    pending_at_open: usize,
    skipped_child: bool,
}

struct Flattener<'a, F> {
    text: &'a Rope,
    syntax: &'a SyntaxTree,
    map: &'a F,
    viewport: Option<Range<BufferOffset>>,
    /// Non-leaf tokens collected in document order during container traversal.
    inter_tokens: Vec<InterToken>,
    /// Where the previous leaf (or skipped prefix subtree) ended.
    cursor: BufferOffset,
    /// Set when viewport slicing stopped before the end of the block.
    clipped_end: bool,
    containers: Vec<Container>,
    /// For each open container, how many leaves existed when it opened and
    /// whether viewport slicing skipped any child block inside it.
    opened: Vec<OpenContainer>,
    pending: Vec<Pending>,
}

impl<F: FoldSource> Flattener<'_, F> {
    fn mark_skipped_before_viewport(&mut self, child_end: BufferOffset) {
        self.cursor = self.cursor.max(child_end);
        for container in &mut self.containers {
            match container {
                Container::ListItem { first, .. } | Container::Footnote { first, .. } => {
                    *first = false;
                }
                Container::Quote | Container::Callout { .. } => {}
            }
        }
        for open in &mut self.opened {
            open.skipped_child = true;
        }
    }

    fn visit(&mut self, node: RedNode, ordinal: Option<u64>, stack: &mut Vec<Work>) {
        match node.kind() {
            SyntaxKind::BlockQuote => self.open(node, Container::Quote, stack),
            SyntaxKind::Callout => {
                self.flush_lines(node.range().start);
                let (kind, fold) = self.callout_kind_and_fold(&node);
                let range = node.range();
                let elements: Vec<RedElement> = node.children().collect();
                self.containers
                    .push(Container::Callout { kind, range, fold });
                self.opened.push(OpenContainer {
                    pending_at_open: self.pending.len(),
                    skipped_child: false,
                });
                stack.push(Work::Exit(node));

                // Identify the CalloutHeader and its trailing whitespace + line ending
                // in forward order so viewport slicing and token ownership stay exact.
                let mut forward_work: Vec<Work> = Vec::with_capacity(elements.len());
                let mut idx = 0;
                while idx < elements.len() {
                    let element = &elements[idx];
                    match element {
                        RedElement::Node(child) if child.kind() == SyntaxKind::CalloutHeader => {
                            let mut trailing = Vec::new();
                            let mut ending_end = None;
                            let mut next_idx = idx + 1;
                            while let Some(RedElement::Token(token)) = elements.get(next_idx) {
                                if token.kind() == TokenKind::Whitespace {
                                    let r = token.range();
                                    if r.start < r.end {
                                        trailing.push(Span {
                                            range: r,
                                            style: RunStyle::SYNTAX,
                                            class: TokenClass::Marker,
                                            link: None,
                                            line_ending: false,
                                            footnote_node_start: None,
                                        });
                                    }
                                    next_idx += 1;
                                } else if token.kind() == TokenKind::LineEnding {
                                    let r = token.range();
                                    ending_end = Some(r.end);
                                    if r.start < r.end {
                                        trailing.push(Span {
                                            range: r,
                                            style: RunStyle::SYNTAX,
                                            class: TokenClass::Marker,
                                            link: None,
                                            line_ending: true,
                                            footnote_node_start: None,
                                        });
                                    }
                                    next_idx += 1;
                                    break;
                                } else {
                                    break;
                                }
                            }
                            let title_end = ending_end.unwrap_or_else(|| child.range().end);
                            if ending_end.is_none() {
                                // Only attach trailing whitespace when a line ending followed.
                                trailing.clear();
                                next_idx = idx + 1;
                            }
                            if let Some(vp) = &self.viewport {
                                if title_end <= vp.start {
                                    self.mark_skipped_before_viewport(title_end);
                                    idx = next_idx;
                                    continue;
                                }
                                if child.range().start >= vp.end {
                                    self.clipped_end = true;
                                    if let Some(open) = self.opened.last_mut() {
                                        open.skipped_child = true;
                                    }
                                    break;
                                }
                            }
                            forward_work.push(Work::Title(child.clone(), trailing, ending_end));
                            idx = next_idx;
                        }
                        RedElement::Node(child) => {
                            let child_range = child.range();
                            if let Some(vp) = &self.viewport {
                                if is_block_kind(child.kind()) && child_range.end <= vp.start {
                                    self.mark_skipped_before_viewport(child_range.end);
                                    idx += 1;
                                    continue;
                                }
                                if child_range.start >= vp.end {
                                    self.clipped_end = true;
                                    if let Some(open) = self.opened.last_mut() {
                                        open.skipped_child = true;
                                    }
                                    break;
                                }
                            }
                            forward_work.push(Work::Visit(child.clone(), None));
                            idx += 1;
                        }
                        RedElement::Token(token) => {
                            let r = token.range();
                            if let Some(vp) = &self.viewport
                                && r.start >= vp.end
                            {
                                self.clipped_end = true;
                                break;
                            }
                            if r.start < r.end {
                                forward_work.push(Work::Token(InterToken {
                                    range: r,
                                    line_ending: token.kind() == TokenKind::LineEnding,
                                }));
                            }
                            idx += 1;
                        }
                    }
                }
                stack.extend(forward_work.into_iter().rev());
            }
            SyntaxKind::List => self.visit_list(&node, stack),
            SyntaxKind::ListItem => {
                let marker = self.list_marker(&node, ordinal);
                self.open(
                    node,
                    Container::ListItem {
                        marker,
                        first: true,
                    },
                    stack,
                );
            }
            SyntaxKind::FootnoteDefinition => {
                let id = footnote_id(self.text, &node).unwrap_or_default();
                self.open(node, Container::Footnote { id, first: true }, stack);
            }
            SyntaxKind::Paragraph => self.leaf(&node, LeafKind::Paragraph, RunStyle::empty(), true),
            SyntaxKind::Heading => {
                let level = heading_level(&node);
                self.leaf(&node, LeafKind::Heading { level }, RunStyle::empty(), true);
            }
            SyntaxKind::FencedCodeBlock => {
                let language = self.language(&node);
                self.leaf(
                    &node,
                    LeafKind::CodeBlock { language },
                    RunStyle::CODE,
                    false,
                );
            }
            SyntaxKind::IndentedCodeBlock => {
                let kind = LeafKind::CodeBlock { language: None };
                self.leaf(&node, kind, RunStyle::CODE, false);
            }
            SyntaxKind::MathBlock => self.leaf(&node, LeafKind::MathBlock, RunStyle::MATH, false),
            SyntaxKind::HtmlBlock => self.leaf(&node, LeafKind::HtmlBlock, RunStyle::HTML, false),
            SyntaxKind::ThematicBreak => {
                self.leaf(&node, LeafKind::ThematicBreak, RunStyle::empty(), false);
            }
            SyntaxKind::Table => self.leaf(&node, LeafKind::Table, RunStyle::empty(), true),
            SyntaxKind::Frontmatter => {
                self.leaf(&node, LeafKind::Frontmatter, RunStyle::empty(), false);
            }
            SyntaxKind::LinkReferenceDefinition => {
                self.leaf(&node, LeafKind::Definition, RunStyle::empty(), false);
            }
            SyntaxKind::BlankLines => self.leaf(&node, LeafKind::Blank, RunStyle::empty(), false),
            // Markers, prefixes and checkboxes are not blocks, but their tokens
            // belong to the container lead/tail around neighbouring leaves.
            _ => self.collect_marker_tokens(&node),
        }
    }

    fn collect_marker_tokens(&mut self, root: &RedNode) {
        let mut stack = vec![RedElement::Node(root.clone())];
        while let Some(element) = stack.pop() {
            match element {
                RedElement::Token(token) => {
                    let range = token.range();
                    if range.start < range.end && range.end > self.cursor {
                        self.inter_tokens.push(InterToken {
                            range,
                            line_ending: token.kind() == TokenKind::LineEnding,
                        });
                    }
                }
                RedElement::Node(node) => {
                    let children: Vec<RedElement> = node.children().collect();
                    stack.extend(children.into_iter().rev());
                }
            }
        }
    }

    /// Opens `container` for the children of `node`.
    fn open(&mut self, node: RedNode, container: Container, stack: &mut Vec<Work>) {
        self.flush_lines(node.range().start);
        self.containers.push(container);
        self.opened.push(OpenContainer {
            pending_at_open: self.pending.len(),
            skipped_child: false,
        });
        let mut forward_work = Vec::new();
        for element in node.children() {
            match element {
                RedElement::Node(child) => {
                    let child_range = child.range();
                    if let Some(vp) = &self.viewport {
                        if is_block_kind(child.kind()) && child_range.end <= vp.start {
                            self.mark_skipped_before_viewport(child_range.end);
                            continue;
                        }
                        if child_range.start >= vp.end {
                            self.clipped_end = true;
                            if let Some(open) = self.opened.last_mut() {
                                open.skipped_child = true;
                            }
                            break;
                        }
                    }
                    forward_work.push(Work::Visit(child, None));
                }
                RedElement::Token(token) => {
                    let r = token.range();
                    if let Some(vp) = &self.viewport
                        && r.start >= vp.end
                    {
                        self.clipped_end = true;
                        break;
                    }
                    if r.start < r.end {
                        forward_work.push(Work::Token(InterToken {
                            range: r,
                            line_ending: token.kind() == TokenKind::LineEnding,
                        }));
                    }
                }
            }
        }
        stack.push(Work::Exit(node));
        stack.extend(forward_work.into_iter().rev());
    }

    /// Visits the items of a list, numbering them when the list is ordered.
    fn visit_list(&mut self, list: &RedNode, stack: &mut Vec<Work>) {
        let mut start_known = false;
        let mut start: Option<u64> = None;
        let mut items = 0_u64;
        let mut work = Vec::new();
        for element in list.children() {
            match element {
                RedElement::Node(child) => {
                    let ordinal = if child.kind() == SyntaxKind::ListItem {
                        if !start_known {
                            start = self.item_number(&child);
                            start_known = true;
                        }
                        let ordinal = start.map(|s| s.saturating_add(items));
                        items = items.saturating_add(1);
                        ordinal
                    } else {
                        None
                    };
                    let child_range = child.range();
                    if let Some(vp) = &self.viewport {
                        if is_block_kind(child.kind()) && child_range.end <= vp.start {
                            self.mark_skipped_before_viewport(child_range.end);
                            continue;
                        }
                        if child_range.start >= vp.end {
                            self.clipped_end = true;
                            if let Some(open) = self.opened.last_mut() {
                                open.skipped_child = true;
                            }
                            break;
                        }
                    }
                    work.push(Work::Visit(child, ordinal));
                }
                RedElement::Token(token) => {
                    let r = token.range();
                    if let Some(vp) = &self.viewport
                        && r.start >= vp.end
                    {
                        self.clipped_end = true;
                        break;
                    }
                    if r.start < r.end {
                        work.push(Work::Token(InterToken {
                            range: r,
                            line_ending: token.kind() == TokenKind::LineEnding,
                        }));
                    }
                }
            }
        }
        stack.extend(work.into_iter().rev());
    }

    /// The number written in the marker of an ordered item; `None` for a
    /// bullet.
    fn item_number(&self, item: &RedNode) -> Option<u64> {
        let marker = item
            .child_nodes()
            .find(|child| child.kind() == SyntaxKind::ListMarker)?;
        let digits = marker.children().find_map(|element| match element {
            RedElement::Token(token) if token.kind() == TokenKind::Text => Some(token),
            _ => None,
        })?;
        Some(
            self.text
                .slice(digits.range())
                .parse::<u64>()
                .unwrap_or_default(),
        )
    }

    fn list_marker(&self, item: &RedNode, ordinal: Option<u64>) -> ListMarker {
        let checkbox = item
            .child_nodes()
            .find(|child| child.kind() == SyntaxKind::TaskCheckbox);
        match (checkbox, ordinal) {
            (Some(checkbox), _) => ListMarker::Task {
                checked: checkbox.children().any(
                    |element| matches!(element, RedElement::Token(t) if t.kind() == TokenKind::Text),
                ),
                at: checkbox.range().start,
            },
            (None, Some(number)) => ListMarker::Ordered {
                number,
                delimiter: self.item_delimiter(item),
            },
            (None, None) => ListMarker::Bullet,
        }
    }

    /// The delimiter character of an ordered list item (`.` or `)`).
    fn item_delimiter(&self, item: &RedNode) -> char {
        let Some(marker) = item
            .child_nodes()
            .find(|child| child.kind() == SyntaxKind::ListMarker)
        else {
            return '.';
        };
        let slice = self.text.slice(marker.range());
        if slice.ends_with(')') { ')' } else { '.' }
    }

    /// The lowercased type of a callout from `[!TYPE]` plus its optional fold
    /// modifier (`-` -> `Some(true)` collapsed by default, `+` -> `Some(false)`
    /// expanded by default).
    fn callout_kind_and_fold(&self, callout: &RedNode) -> (String, Option<bool>) {
        let Some(header) = callout
            .child_nodes()
            .find(|child| child.kind() == SyntaxKind::CalloutHeader)
        else {
            return (String::new(), None);
        };
        let raw_tokens: Vec<RedToken> = header
            .children()
            .filter_map(|element| match element {
                RedElement::Token(token) => Some(token),
                RedElement::Node(_) => None,
            })
            .collect();
        let tokens: Vec<RedToken> = raw_tokens
            .iter()
            .skip_while(|token| token.kind() != TokenKind::Bang)
            .skip(1)
            .take_while(|token| token.kind() != TokenKind::CloseBracket)
            .cloned()
            .collect();
        let kind = tokens_text(self.text, &tokens).to_lowercase();
        let fold = raw_tokens
            .iter()
            .position(|token| token.kind() == TokenKind::CloseBracket)
            .and_then(|idx| raw_tokens.get(idx + 1))
            .and_then(|after| match self.text.slice(after.range()).as_ref() {
                "-" => Some(true),
                "+" => Some(false),
                _ => None,
            });
        (kind, fold)
    }

    /// The first word of a fenced block's info string.
    fn language(&self, block: &RedNode) -> Option<String> {
        let info = block
            .child_nodes()
            .find(|child| child.kind() == SyntaxKind::InfoString)?;
        let tokens: Vec<RedToken> = info
            .descendant_tokens()
            .into_iter()
            .take_while(|token| token.kind() != TokenKind::Whitespace)
            .collect();
        let word = tokens_text(self.text, &tokens);
        (!word.is_empty()).then_some(word)
    }

    /// Leaves a container; one that never held a leaf gets an empty one so
    /// its bullet has a line to sit on and its markers belong to a leaf.
    fn exit(&mut self, node: &RedNode) {
        let unfilled = self
            .opened
            .pop()
            .is_some_and(|open| !open.skipped_child && open.pending_at_open == self.pending.len());
        if unfilled {
            let ending = node.children().find_map(|element| match element {
                RedElement::Token(token) if token.kind() == TokenKind::LineEnding => {
                    Some(token.range())
                }
                _ => None,
            });
            let end = node.range().end;
            match ending {
                Some(ending) => self.blank_line(ending),
                None => self.record(end..end, LeafKind::Blank, Body::Spans(Vec::new())),
            }
        }
        self.containers.pop();
    }

    /// Records an empty line, including any container markers ahead of its
    /// line ending.
    fn blank_line(&mut self, ending: Range<BufferOffset>) {
        let span = Span {
            range: ending.clone(),
            style: RunStyle::SYNTAX,
            class: TokenClass::Marker,
            link: None,
            line_ending: true,
            footnote_node_start: None,
        };
        self.record(ending, LeafKind::Blank, Body::Spans(vec![span]));
    }

    /// Gives every line between the previous leaf and `until` that holds no
    /// leaf of its own (the opening line of a container whose first child
    /// starts later) a leaf in the containers open at that line, so
    /// each line that starts a container maps to a distinct leaf.
    fn flush_lines(&mut self, until: BufferOffset) {
        if self.cursor >= until || self.inter_tokens.is_empty() {
            return;
        }
        let first = self
            .inter_tokens
            .partition_point(|token| token.range.start < self.cursor);
        let endings: Vec<Range<BufferOffset>> = self
            .inter_tokens
            .iter()
            .skip(first)
            .take_while(|token| token.range.end <= until)
            .filter(|token| token.line_ending && token.range.start < token.range.end)
            .map(|token| token.range.clone())
            .collect();
        for ending in endings {
            self.blank_line(ending);
        }
    }

    /// Presents the title line of a callout as a dedicated leaf: the header,
    /// the whitespace after it and the line ending. The marker and optional
    /// custom title remain separate ranges so the canvas can synthesize a
    /// default title without replacing or reparsing inline source.
    fn title(&mut self, header: &RedNode, trailing: Vec<Span>, ending_end: Option<BufferOffset>) {
        let walk = Walk {
            text: self.text,
            syntax: self.syntax,
            base: RunStyle::empty(),
            resolve_inline: true,
        };
        let title = header
            .child_nodes()
            .find(|child| child.kind() == SyntaxKind::InlineContent)
            .map(|title| title.range());
        let marker = header.range().start
            ..title
                .as_ref()
                .map_or_else(|| header.range().end, |title| title.start);
        let mut spans = walk.spans(vec![RedElement::Node(header.clone())]);
        let mut range = header.range();
        if let Some(end) = ending_end {
            range.end = end;
            spans.extend(trailing);
        }
        self.push_leaf(
            range,
            LeafKind::CalloutTitle { marker, title },
            Body::Spans(spans),
        );
    }

    /// Presents a leaf block node.
    fn leaf(&mut self, node: &RedNode, kind: LeafKind, base: RunStyle, resolve_inline: bool) {
        let body = Body::Node {
            node: node.clone(),
            base,
            resolve_inline,
        };
        self.push_leaf(node.range(), kind, body);
    }

    /// Records a leaf after the empty lines before it.
    fn push_leaf(&mut self, content_range: Range<BufferOffset>, kind: LeafKind, body: Body) {
        self.flush_lines(content_range.start);
        self.record(content_range, kind, body);
    }

    /// Records a leaf in the current containers and marks them as no longer
    /// waiting for their first leaf.
    fn record(&mut self, content_range: Range<BufferOffset>, kind: LeafKind, body: Body) {
        let containers = self.containers.clone();
        for container in &mut self.containers {
            match container {
                Container::ListItem { first, .. } | Container::Footnote { first, .. } => {
                    *first = false;
                }
                Container::Quote | Container::Callout { .. } => {}
            }
        }
        let lead = self.cursor..content_range.start;
        let kind = if matches!(kind, LeafKind::Blank)
            && !containers.is_empty()
            && self
                .text
                .chunks_in_range(lead.start..content_range.end)
                .any(|chunk| !chunk.trim().is_empty())
        {
            LeafKind::ContainerLine
        } else {
            kind
        };
        self.cursor = content_range.end;
        self.pending.push(Pending {
            content_range,
            kind,
            containers,
            lead,
            body,
        });
    }

    /// Appends the non-leaf tokens in `range` (container markers, checkboxes
    /// and the whitespace around them, all syntax) into `out`.
    fn push_marker_spans(&self, range: &Range<BufferOffset>, out: &mut Vec<Span>) {
        if range.start >= range.end || self.inter_tokens.is_empty() {
            return;
        }
        let first = self
            .inter_tokens
            .partition_point(|token| token.range.start < range.start);
        for token in &self.inter_tokens[first..] {
            if token.range.end > range.end {
                break;
            }
            if token.range.start < token.range.end {
                out.push(Span {
                    range: token.range.clone(),
                    style: RunStyle::SYNTAX,
                    class: TokenClass::Marker,
                    link: None,
                    line_ending: token.line_ending,
                    footnote_node_start: None,
                });
            }
        }
    }
}

/// The level of a heading from its first marker: the length of an ATX `#`
/// run, `1` for a `=` underline and `2` for a `-` underline.
fn heading_level(heading: &RedNode) -> u8 {
    let marker = heading
        .child_nodes()
        .find(|child| child.kind() == SyntaxKind::HeadingMarker);
    let token = marker.and_then(|marker| {
        marker.children().find_map(|element| match element {
            RedElement::Token(token) => Some(token),
            RedElement::Node(_) => None,
        })
    });
    match token.map(|token| (token.kind(), BufferOffset::range_len(&token.range()))) {
        Some((TokenKind::HashRun, len)) => u8::try_from(len).unwrap_or(6).clamp(1, 6),
        Some((TokenKind::HyphenRun, _)) => 2,
        _ => 1,
    }
}

// ── finish.rs ─────────────────────────────────────────────────────────────────
// Turning the recorded leaves into [`Leaf`]s with runs.

impl<F: FoldSource> Flattener<'_, F> {
    /// Computes the runs of every recorded leaf; the first leaf starts at the
    /// block start, each other leaf where the previous one ended, and the last
    /// one ends at the block end.
    fn finish(mut self, block: &Range<BufferOffset>) -> Vec<Leaf> {
        let count = self.pending.len();
        if count == 0 {
            return Vec::new();
        }
        let last = count - 1;
        let first_start = if self.viewport.is_some() {
            self.pending[0].lead.start
        } else {
            block.start
        };
        let last_end = if self.clipped_end {
            self.pending[last].content_range.end
        } else {
            block.end.max(self.pending[last].content_range.end)
        };
        let tail_range = if self.clipped_end {
            self.cursor..self.cursor
        } else {
            self.cursor..block.end
        };

        // Hoist the fold query once across the active span and sweep a single
        // cursor across sorted leaves instead of locking/seeking per leaf.
        let fold_span = first_start..last_end;
        let all_folds: Vec<Range<BufferOffset>> = self
            .map
            .folds_in(&fold_span)
            .map(|fold| fold.range)
            .collect();
        let mut fold_cursor = 0usize;

        let pending = std::mem::take(&mut self.pending);
        let mut leaves = Vec::with_capacity(count);
        let mut spans_buf: Vec<Span> = Vec::new();
        let mut walk_stack: Vec<(RedElement, Ctx)> = Vec::new();
        let mut start = first_start;
        for (index, item) in pending.into_iter().enumerate() {
            let end = if index == last && !self.clipped_end {
                block.end.max(item.content_range.end)
            } else {
                item.content_range.end
            };
            let range = start..end;
            start = end;

            if let Some(vp) = &self.viewport
                && (range.end <= vp.start || range.start >= vp.end)
            {
                continue;
            }

            while all_folds
                .get(fold_cursor)
                .is_some_and(|fold| fold.end <= range.start)
            {
                fold_cursor += 1;
            }
            let mut fold_end = fold_cursor;
            while all_folds
                .get(fold_end)
                .is_some_and(|fold| fold.start < range.end)
            {
                fold_end += 1;
            }

            spans_buf.clear();
            self.push_marker_spans(&item.lead, &mut spans_buf);
            match item.body {
                Body::Spans(own) => spans_buf.extend(own),
                Body::Node {
                    node,
                    base,
                    resolve_inline,
                } => {
                    let walk = Walk {
                        text: self.text,
                        syntax: self.syntax,
                        base,
                        resolve_inline,
                    };
                    walk.push_spans(RedElement::Node(node), &mut walk_stack, &mut spans_buf);
                }
            }
            if index == last && !self.clipped_end {
                self.push_marker_spans(&tail_range, &mut spans_buf);
            }
            let runs = into_runs(&spans_buf, &all_folds[fold_cursor..fold_end]);
            leaves.push(Leaf {
                range,
                content_range: item.content_range,
                kind: item.kind,
                containers: item.containers,
                runs,
            });
        }
        leaves
    }
}
