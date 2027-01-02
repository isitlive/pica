//! The immutable green tree.
//!
//! Green nodes store only relative byte lengths and are shared through `Arc`,
//! which is what makes incremental reuse of untouched subtrees `O(1)`. Absolute
//! positions are computed on demand by the red tree.
//! See `docs/markdown-frontend.zh-CN.md` §6.1.

use crate::lru::ByteLru;
use crate::syntax_kind::{SyntaxKind, TokenKind};
use bitflags::bitflags;
use pica_buffer::Bias;
use pica_buffer::sum_tree::{Dimension, Item, SumTree, Summary};
use std::collections::HashMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

const HAS_CUSTOM_FENCE_BIT: u32 = 1 << 31;
const LINE_ENDING_MASK: u32 = !HAS_CUSTOM_FENCE_BIT;
const NO_LINE_ENDING: u32 = LINE_ENDING_MASK;

bitflags! {
    /// Structural facts recorded on a [`GreenNode`] while parsing.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
    pub struct NodeFlags: u16 {
        /// A fenced block reached the end of its container without a closing
        /// fence.
        const MISSING_CLOSE = 1 << 0;
        /// The subtree contains link reference or footnote definitions.
        const HAS_REFERENCES = 1 << 1;
        /// The list is tight (no blank lines between its items).
        const TIGHT_LIST = 1 << 2;
        /// The block may contain a custom block fence (`:::`).
        const HAS_CUSTOM_FENCE = 1 << 3;
    }
}

/// A leaf of the green tree: a token kind and its length, with no text and no
/// absolute position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GreenToken {
    /// What the token is.
    pub kind: TokenKind,
    /// The token length in UTF-8 bytes.
    pub len: u32,
}

impl GreenToken {
    /// Creates a token of `kind` spanning `len` UTF-8 bytes.
    #[must_use]
    pub const fn new(kind: TokenKind, len: u32) -> Self {
        Self { kind, len }
    }
}

/// A child of a [`GreenNode`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum GreenChild {
    /// A shared interior node.
    Node(Arc<GreenNode>),
    /// A leaf token.
    Token(GreenToken),
}

impl GreenChild {
    /// Returns the length of the child in UTF-8 bytes.
    #[must_use]
    pub fn text_len(&self) -> u32 {
        match self {
            Self::Node(node) => node.text_len(),
            Self::Token(token) => token.len,
        }
    }

    /// Returns the interior node, if this child is one.
    #[must_use]
    pub fn as_node(&self) -> Option<&Arc<GreenNode>> {
        match self {
            Self::Node(node) => Some(node),
            Self::Token(_) => None,
        }
    }

    /// Returns the token, if this child is one.
    #[must_use]
    pub fn as_token(&self) -> Option<GreenToken> {
        match self {
            Self::Node(_) => None,
            Self::Token(token) => Some(*token),
        }
    }
}

impl From<GreenToken> for GreenChild {
    fn from(token: GreenToken) -> Self {
        Self::Token(token)
    }
}

impl From<Arc<GreenNode>> for GreenChild {
    fn from(node: Arc<GreenNode>) -> Self {
        Self::Node(node)
    }
}

/// A view that keeps nodes borrowed and tokens small enough to decode inline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ChildRef<'a> {
    Node(&'a Arc<GreenNode>),
    Token(GreenToken),
}

impl ChildRef<'_> {
    pub(crate) fn text_len(self) -> u32 {
        match self {
            Self::Node(node) => node.text_len(),
            Self::Token(token) => token.len,
        }
    }

    pub(crate) fn owned(self) -> GreenChild {
        match self {
            Self::Node(node) => GreenChild::Node(Arc::clone(node)),
            Self::Token(token) => GreenChild::Token(token),
        }
    }
}

impl<'a> From<&'a GreenChild> for ChildRef<'a> {
    fn from(child: &'a GreenChild) -> Self {
        match child {
            GreenChild::Node(node) => Self::Node(node),
            GreenChild::Token(token) => Self::Token(*token),
        }
    }
}

/// Summary used by the persistent top-level child sequence.
///
/// Bit 31 of `first_line_ending_and_flags` stores `HAS_CUSTOM_FENCE_BIT` and
/// bits 0..31 store the relative offset of the first line ending (or
/// `NO_LINE_ENDING`), keeping the summary compact at 16 bytes.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GreenChildSummary {
    pub(crate) text_len: u32,
    pub(crate) count: u32,
    pub(crate) addressable_count: u32,
    first_line_ending_and_flags: u32,
}

impl Default for GreenChildSummary {
    fn default() -> Self {
        Self {
            text_len: 0,
            count: 0,
            addressable_count: 0,
            first_line_ending_and_flags: NO_LINE_ENDING,
        }
    }
}

impl GreenChildSummary {
    #[inline]
    pub(crate) fn first_line_ending(&self) -> Option<u32> {
        let offset = self.first_line_ending_and_flags & LINE_ENDING_MASK;
        (offset != NO_LINE_ENDING).then_some(offset)
    }

    #[inline]
    pub(crate) fn has_custom_fence(&self) -> bool {
        (self.first_line_ending_and_flags & HAS_CUSTOM_FENCE_BIT) != 0
    }
}

impl Summary for GreenChildSummary {
    fn add_summary(&mut self, other: &Self) {
        let self_eol = self.first_line_ending_and_flags & LINE_ENDING_MASK;
        let other_eol = other.first_line_ending_and_flags & LINE_ENDING_MASK;
        let eol = if self_eol == NO_LINE_ENDING && other_eol != NO_LINE_ENDING {
            self.text_len
                .saturating_add(other_eol)
                .min(NO_LINE_ENDING - 1)
        } else {
            self_eol
        };
        let flags = (self.first_line_ending_and_flags | other.first_line_ending_and_flags)
            & HAS_CUSTOM_FENCE_BIT;
        self.first_line_ending_and_flags = eol | flags;
        self.text_len = self.text_len.saturating_add(other.text_len);
        self.count = self.count.saturating_add(other.count);
        self.addressable_count = self
            .addressable_count
            .saturating_add(other.addressable_count);
    }
}

impl Item for GreenChild {
    type Summary = GreenChildSummary;

    fn summary(&self) -> Self::Summary {
        let (first_line_ending, addressable_count, has_custom_fence) = match self {
            GreenChild::Node(node) => (
                node.first_line_ending(),
                u32::from(crate::block_ref::is_addressable_block(node.kind())),
                node.flags().contains(NodeFlags::HAS_CUSTOM_FENCE),
            ),
            GreenChild::Token(token) if token.kind == TokenKind::LineEnding => (Some(0), 0, false),
            GreenChild::Token(_) => (None, 0, false),
        };
        let eol = first_line_ending
            .map_or(NO_LINE_ENDING, |offset| offset.min(NO_LINE_ENDING - 1));
        let flags = if has_custom_fence {
            HAS_CUSTOM_FENCE_BIT
        } else {
            0
        };
        GreenChildSummary {
            text_len: self.text_len(),
            count: 1,
            addressable_count,
            first_line_ending_and_flags: eol | flags,
        }
    }
}

/// A child index in the persistent document sequence.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct GreenChildIndex(pub usize);

impl Dimension<GreenChildSummary> for GreenChildIndex {
    fn accumulate(&mut self, summary: &GreenChildSummary) {
        self.0 = self.0.saturating_add(summary.count as usize);
    }

    fn from_summary(summary: &GreenChildSummary) -> Self {
        Self(summary.count as usize)
    }
}

/// An addressable-block ordinal in the persistent document sequence (skipping
/// non-addressable blocks such as `BlankLines`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct AddressableBlockIndex(pub usize);

impl Dimension<GreenChildSummary> for AddressableBlockIndex {
    fn accumulate(&mut self, summary: &GreenChildSummary) {
        self.0 = self.0.saturating_add(summary.addressable_count as usize);
    }

    fn from_summary(summary: &GreenChildSummary) -> Self {
        Self(summary.addressable_count as usize)
    }
}

/// One entry in the document's persistent block index.
#[derive(Clone, Debug)]
pub(crate) struct BlockMeta {
    pub(crate) child: GreenChild,
}

impl Item for BlockMeta {
    type Summary = GreenChildSummary;

    fn summary(&self) -> Self::Summary {
        self.child.summary()
    }
}

#[derive(Clone, Debug)]
struct DocumentChildren {
    tree: SumTree<BlockMeta>,
    flat: OnceLock<Arc<[GreenChild]>>,
}

#[derive(Clone)]
enum Children {
    Empty,
    One(GreenChild),
    Many(Box<[GreenChild]>),
    Tokens(Box<TokenRun>),
    Block(Box<PackedBlock>),
    Document(Arc<DocumentChildren>),
}

impl Children {
    fn local(&self) -> &[GreenChild] {
        match self {
            Self::Empty | Self::Document(_) => &[],
            Self::One(child) => std::slice::from_ref(child),
            Self::Many(children) => children,
            Self::Tokens(tokens) => tokens.flat(),
            Self::Block(block) => block.flat(),
        }
    }
}

enum ChildrenIter<'a> {
    Slice(std::slice::Iter<'a, GreenChild>),
    Document(pica_buffer::sum_tree::Iter<'a, BlockMeta>),
}

impl<'a> Iterator for ChildrenIter<'a> {
    type Item = &'a GreenChild;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Slice(children) => children.next(),
            Self::Document(children) => children.next().map(|block| &block.child),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Slice(children) => children.size_hint(),
            Self::Document(children) => children.size_hint(),
        }
    }
}

enum ChildRefs<'a> {
    Borrowed(ChildrenIter<'a>),
    Tokens(Tokens<'a>),
}

impl<'a> Iterator for ChildRefs<'a> {
    type Item = ChildRef<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Borrowed(children) => children.next().map(ChildRef::from),
            Self::Tokens(tokens) => tokens.next().map(ChildRef::Token),
        }
    }
}

struct ChildrenDebug<'a>(&'a GreenNode);

impl fmt::Debug for ChildrenDebug<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0
            .with_elements(|children| f.debug_list().entries(children).finish())
    }
}

/// An immutable interior node of the green tree.
///
/// Equality is structural, so two trees built independently from the same
/// text compare equal. That is the property the incremental-equivalence
/// fuzzing relies on.
#[derive(Clone)]
pub struct GreenNode {
    kind: SyntaxKind,
    text_len: u32,
    flags: NodeFlags,
    children: Children,
}

impl fmt::Debug for GreenNode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GreenNode")
            .field("kind", &self.kind)
            .field("text_len", &self.text_len)
            .field("flags", &self.flags)
            .field("children", &ChildrenDebug(self))
            .finish()
    }
}

impl PartialEq for GreenNode {
    fn eq(&self, other: &Self) -> bool {
        if self.kind != other.kind || self.text_len != other.text_len || self.flags != other.flags {
            return false;
        }
        match (&self.children, &other.children) {
            (Children::Block(a), Children::Block(b)) => a.same_records(b),
            (Children::Block(_), _) | (_, Children::Block(_)) => self.with_elements(|left| {
                other.with_elements(|right| {
                    loop {
                        match (left.next(), right.next()) {
                            (Some(a), Some(b)) if a == b => {}
                            (None, None) => return true,
                            _ => return false,
                        }
                    }
                })
            }),
            _ => self.elements().eq(other.elements()),
        }
    }
}

impl Eq for GreenNode {}

impl Hash for GreenNode {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        self.text_len.hash(state);
        self.flags.hash(state);
        self.with_elements(|children| children.for_each(|child| child.hash(state)));
    }
}

impl GreenNode {
    /// Builds a shared node whose length is the sum of its children's lengths.
    ///
    /// A document is limited to `u32::MAX` bytes; lengths saturate beyond it.
    #[must_use]
    pub fn new(kind: SyntaxKind, flags: NodeFlags, children: Vec<GreenChild>) -> Arc<Self> {
        if kind == SyntaxKind::BlankLines
            && flags.is_empty()
            && let Some(interned) = interned_blank_lines(&children)
        {
            return interned;
        }
        let text_len = children
            .iter()
            .fold(0_u32, |len, child| len.saturating_add(child.text_len()));
        let children = match children.len() {
            0 => Children::Empty,
            1 => children
                .into_iter()
                .next()
                .map_or(Children::Empty, Children::One),
            _ => TokenRun::pack(&children).map_or_else(
                || Children::Many(children.into()),
                |tokens| Children::Tokens(Box::new(tokens)),
            ),
        };
        Arc::new(Self {
            kind,
            text_len,
            flags,
            children,
        })
    }

    /// Streams lexer tokens of `text` directly into a compact `GreenNode`
    /// without allocating an intermediate `Vec<GreenChild>`.
    #[must_use]
    pub(crate) fn new_from_tokens(kind: SyntaxKind, flags: NodeFlags, text: &str) -> Arc<Self> {
        let mut iter = crate::lexer::tokenize(text);
        let Some(t0) = iter.next() else {
            return Arc::new(Self {
                kind,
                text_len: 0,
                flags,
                children: Children::Empty,
            });
        };
        let Some(t1) = iter.next() else {
            return Arc::new(Self {
                kind,
                text_len: t0.len,
                flags,
                children: Children::One(GreenChild::Token(t0)),
            });
        };
        let Some(t2) = iter.next() else {
            return Arc::new(Self {
                kind,
                text_len: t0.len.saturating_add(t1.len),
                flags,
                children: Children::Many(Box::new([
                    GreenChild::Token(t0),
                    GreenChild::Token(t1),
                ])),
            });
        };
        let Some(t3) = iter.next() else {
            return Arc::new(Self {
                kind,
                text_len: t0.len.saturating_add(t1.len).saturating_add(t2.len),
                flags,
                children: Children::Many(Box::new([
                    GreenChild::Token(t0),
                    GreenChild::Token(t1),
                    GreenChild::Token(t2),
                ])),
            });
        };
        let mut bytes = Vec::with_capacity((text.len() / 2).max(16));
        let mut text_len = t0
            .len
            .saturating_add(t1.len)
            .saturating_add(t2.len)
            .saturating_add(t3.len);
        write_token(&mut bytes, t0);
        write_token(&mut bytes, t1);
        write_token(&mut bytes, t2);
        write_token(&mut bytes, t3);
        for token in iter {
            text_len = text_len.saturating_add(token.len);
            write_token(&mut bytes, token);
        }
        Arc::new(Self {
            kind,
            text_len,
            flags,
            children: Children::Tokens(Box::new(TokenRun {
                bytes: bytes.into_boxed_slice(),
                flat: OnceLock::new(),
            })),
        })
    }

    /// Builds the document root over the same block index used for seeks.
    pub(crate) fn new_document(tree: SumTree<BlockMeta>) -> Arc<Self> {
        let text_len = tree.summary().text_len;
        Arc::new(Self {
            kind: SyntaxKind::Document,
            text_len,
            flags: NodeFlags::empty(),
            children: Children::Document(Arc::new(DocumentChildren {
                tree,
                flat: OnceLock::new(),
            })),
        })
    }

    pub(crate) fn pack_block_with_buf(node: &mut Arc<Self>, buf: &mut Vec<u8>) {
        if let Some(node) = Arc::get_mut(node)
            && let Some(packed) = PackedBlock::pack_with_buf(node, buf)
        {
            node.children = Children::Block(packed);
        }
    }

    pub(crate) fn expand_block(
        &self,
        cache: Option<&Arc<BlockCache>>,
        retain: bool,
    ) -> Option<Arc<Expansion>> {
        match &self.children {
            Children::Block(block) => Some(block.expand(cache, retain)),
            _ => None,
        }
    }

    fn document(&self) -> Option<&DocumentChildren> {
        match &self.children {
            Children::Document(document) => Some(document),
            _ => None,
        }
    }

    /// Returns the node kind.
    #[must_use]
    pub fn kind(&self) -> SyntaxKind {
        self.kind
    }

    /// Returns the length of the node in UTF-8 bytes.
    #[must_use]
    pub fn text_len(&self) -> u32 {
        self.text_len
    }

    /// Returns the structural flags recorded while parsing.
    #[must_use]
    pub fn flags(&self) -> NodeFlags {
        self.flags
    }

    /// Returns the relative byte offset of the first line-ending token.
    pub(crate) fn first_line_ending(&self) -> Option<u32> {
        if let Some(document) = self.document() {
            return document.tree.summary().first_line_ending();
        }
        if let Children::Block(block) = &self.children {
            return block.first_line_ending();
        }
        let mut base = 0_u32;
        for child in self.elements() {
            let first = match child {
                ChildRef::Node(node) => node.first_line_ending(),
                ChildRef::Token(token) if token.kind == TokenKind::LineEnding => Some(0),
                ChildRef::Token(_) => None,
            };
            if let Some(offset) = first {
                return Some(base.saturating_add(offset));
            }
            base = base.saturating_add(child.text_len());
        }
        None
    }

    pub(crate) fn last_token(&self) -> Option<GreenToken> {
        if let Children::Block(block) = &self.children {
            return block.last_token();
        }
        self.with_elements(|children| match children.last()? {
            ChildRef::Node(node) => node.last_token(),
            ChildRef::Token(token) => Some(token),
        })
    }

    /// Fast, allocation-free conservative heap-byte estimate for LRU caches
    /// (avoids allocating a `HashSet<usize>` per insert).
    pub(crate) fn weight_bytes(&self) -> usize {
        let mut bytes = 2 * size_of::<usize>() + size_of::<Self>();
        match &self.children {
            Children::Empty => {}
            Children::One(GreenChild::Token(_)) => {}
            Children::One(GreenChild::Node(node)) => {
                bytes += node.weight_bytes();
            }
            Children::Many(children) => {
                bytes += size_of_val(&**children);
                for child in children {
                    if let GreenChild::Node(node) = child {
                        bytes += node.weight_bytes();
                    }
                }
            }
            Children::Tokens(tokens) => {
                bytes += tokens.retained_bytes();
            }
            Children::Block(block) => {
                bytes += block.weight_bytes();
            }
            Children::Document(document) => {
                bytes += 2 * size_of::<usize>() + size_of::<DocumentChildren>();
                bytes += document.tree.retained_bytes();
            }
        }
        bytes
    }

    /// Heap bytes retained by this green tree and its persistent root index.
    pub(crate) fn retained_bytes(&self, seen: &mut std::collections::HashSet<usize>) -> usize {
        let at = std::ptr::from_ref(self) as usize;
        if !seen.insert(at) {
            return 0;
        }
        let mut bytes = 2 * size_of::<usize>() + size_of::<Self>();
        if let Some(document) = self.document() {
            bytes += 2 * size_of::<usize>() + size_of::<DocumentChildren>();
            bytes += document.tree.retained_bytes();
            if let Some(flat) = document.flat.get() {
                bytes += (2 * size_of::<usize>()) + flat.len() * size_of::<GreenChild>();
            }
            for block in document.tree.iter() {
                if let GreenChild::Node(node) = &block.child {
                    bytes += node.retained_bytes(seen);
                }
            }
        } else if let Children::Tokens(tokens) = &self.children {
            bytes += tokens.retained_bytes();
        } else if let Children::Block(block) = &self.children {
            bytes += block.retained_bytes(seen);
        } else {
            if let Children::Many(children) = &self.children {
                bytes += size_of_val(&**children);
            }
            for child in self.elements() {
                if let ChildRef::Node(node) = child {
                    bytes += node.retained_bytes(seen);
                }
            }
        }
        bytes
    }

    /// Returns the children in source order.
    ///
    /// A document root, packed block or packed token run materializes a compatibility
    /// slice on first use. Red-tree traversal works directly on compact data.
    #[must_use]
    pub fn children(&self) -> &[GreenChild] {
        if let Some(document) = self.document() {
            return document
                .flat
                .get_or_init(|| {
                    document
                        .tree
                        .iter()
                        .map(|block| block.child.clone())
                        .collect()
                })
                .as_ref();
        }
        self.children.local()
    }

    /// Iterates over borrowed children without flattening a document root.
    /// On a packed block or token run, this materializes the borrowed compatibility
    /// slice, like [`children`](Self::children).
    pub fn children_iter(&self) -> impl Iterator<Item = &GreenChild> + '_ {
        self.borrowed_children()
    }

    fn borrowed_children(&self) -> ChildrenIter<'_> {
        if let Some(document) = self.document() {
            ChildrenIter::Document(document.tree.iter())
        } else {
            ChildrenIter::Slice(self.children.local().iter())
        }
    }

    pub(crate) fn elements(&self) -> impl Iterator<Item = ChildRef<'_>> + '_ {
        match &self.children {
            Children::Tokens(tokens) => ChildRefs::Tokens(tokens.iter()),
            _ => ChildRefs::Borrowed(self.borrowed_children()),
        }
    }

    fn with_elements<R>(
        &self,
        read: impl FnOnce(&mut dyn Iterator<Item = ChildRef<'_>>) -> R,
    ) -> R {
        if let Some(expanded) = self.expand_block(None, false) {
            read(&mut expanded.children.iter().map(ChildRef::from))
        } else {
            read(&mut self.elements())
        }
    }

    pub(crate) fn has_packed_tokens(&self) -> bool {
        matches!(self.children, Children::Tokens(_))
    }

    /// Returns one child. Document children are looked up in the persistent
    /// top-level tree without first flattening the whole document.
    #[must_use]
    pub fn child(&self, index: usize) -> Option<&GreenChild> {
        if let Some(document) = self.document() {
            document
                .tree
                .seek_item(&GreenChildIndex(index), Bias::Right)
                .map(|(_, block)| &block.child)
        } else {
            self.children.local().get(index)
        }
    }
}

fn interned_blank_lines(children: &[GreenChild]) -> Option<Arc<GreenNode>> {
    let count = children.len();
    if !(1..=4).contains(&count) {
        return None;
    }
    let first = children.first()?.as_token()?;
    if first.kind != TokenKind::LineEnding || !(1..=2).contains(&first.len) {
        return None;
    }
    if !children.iter().all(|child| child.as_token() == Some(first)) {
        return None;
    }
    static CACHE: OnceLock<[Arc<GreenNode>; 8]> = OnceLock::new();
    let table = CACHE.get_or_init(|| {
        std::array::from_fn(|slot| {
            let line_len = if slot < 4 { 1_u32 } else { 2_u32 };
            let repeat = (slot % 4) + 1;
            let token = GreenToken::new(TokenKind::LineEnding, line_len);
            let children = if repeat == 1 {
                Children::One(GreenChild::Token(token))
            } else {
                let vec = vec![GreenChild::Token(token); repeat];
                TokenRun::pack(&vec).map_or_else(
                    || Children::Many(vec.into()),
                    |tokens| Children::Tokens(Box::new(tokens)),
                )
            };
            Arc::new(GreenNode {
                kind: SyntaxKind::BlankLines,
                text_len: line_len * (repeat as u32),
                flags: NodeFlags::empty(),
                children,
            })
        })
    });
    let idx = if first.len == 1 { 0 } else { 4 } + (count - 1);
    Some(Arc::clone(&table[idx]))
}

// ── blocks.rs ─────────────────────────────────────────────────────────────────
// Lossless varint-byte records and bounded read-through expansion for completed blocks.

static NEXT_PACKED_BLOCK_ID: AtomicU64 = AtomicU64::new(1);

const CACHE_BYTES: usize = 2 * 1024 * 1024;
const CACHE_ENTRIES: usize = 128;
const MAX_EXPANDED_BYTES: usize = 192 * 1024;
const MAX_DEPTH: usize = 64;
const BLOCK_KIND_MASK: u8 = 0x3F;
const EXTRA_META_BIT: u8 = 0x40;
const TOKEN_RUN_BIT: u8 = 0x80;

const BLOCK_KINDS: [SyntaxKind; SyntaxKind::CloseMathDelim as usize + 1] = {
    use SyntaxKind::*;
    [
        Document,
        BlockQuote,
        Callout,
        CalloutHeader,
        List,
        ListItem,
        FootnoteDefinition,
        BlankLines,
        Paragraph,
        Heading,
        ThematicBreak,
        FencedCodeBlock,
        IndentedCodeBlock,
        MathBlock,
        HtmlBlock,
        LinkReferenceDefinition,
        Frontmatter,
        Table,
        TableHeaderRow,
        TableDelimiterRow,
        TableBodyRow,
        TableCell,
        ContainerPrefix,
        HeadingMarker,
        QuoteMarker,
        ListMarker,
        TaskCheckbox,
        OpenFence,
        CloseFence,
        InfoString,
        CodeBody,
        FrontmatterBody,
        OpenMathFence,
        CloseMathFence,
        MathBody,
        FootnoteMarker,
        FootnoteId,
        RefLabel,
        Destination,
        Title,
        InlineContent,
        Emphasis,
        Strong,
        Strikethrough,
        Highlight,
        Superscript,
        Subscript,
        CodeSpan,
        InlineMath,
        Link,
        Image,
        LinkText,
        Autolink,
        InlineHtml,
        FootnoteRef,
        Escape,
        CharacterReference,
        HardBreak,
        SoftBreak,
        OpenDelim,
        CloseDelim,
        OpenMathDelim,
        CloseMathDelim,
    ]
};
const _: () = assert!(BLOCK_KINDS.len() <= BLOCK_KIND_MASK as usize + 1);

#[derive(Debug)]
pub(crate) struct Expansion {
    pub(crate) children: Box<[GreenChild]>,
}

#[derive(Debug)]
struct BlockCacheInner {
    lru: ByteLru<u64, Arc<Expansion>>,
    live: HashMap<u64, Weak<Expansion>>,
}

#[derive(Debug)]
pub(crate) struct BlockCache(Mutex<BlockCacheInner>);

impl Default for BlockCache {
    fn default() -> Self {
        Self(Mutex::new(BlockCacheInner {
            lru: ByteLru::new(CACHE_BYTES, CACHE_ENTRIES),
            live: HashMap::new(),
        }))
    }
}

impl BlockCache {
    pub(crate) fn expand(
        self: &Arc<Self>,
        block_id: u64,
        bytes: &[u8],
        retain: bool,
    ) -> Arc<Expansion> {
        // Fast conservative weight estimate in O(1) without traversing the decoded tree.
        let weight = ByteLru::<u64, Arc<Expansion>>::weight_with_payload(
            bytes.len().saturating_mul(8) + size_of::<Expansion>() + 2 * size_of::<usize>(),
        );
        {
            let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(existing) = inner.live.get(&block_id).and_then(Weak::upgrade) {
                if retain && inner.lru.get(block_id).is_none() {
                    inner.lru.insert(block_id, Arc::clone(&existing), weight);
                }
                return existing;
            }
        }

        let created = Arc::new(Expansion {
            children: decode(bytes),
        });

        let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(existing) = inner.live.get(&block_id).and_then(Weak::upgrade) {
            if retain && inner.lru.get(block_id).is_none() {
                inner.lru.insert(block_id, Arc::clone(&existing), weight);
            }
            return existing;
        }
        if inner.live.len() >= 1024 {
            inner.live.retain(|_, weak| weak.strong_count() > 0);
        }
        inner.live.insert(block_id, Arc::downgrade(&created));
        if retain {
            inner.lru.insert(block_id, Arc::clone(&created), weight);
        }
        created
    }

    pub(crate) fn resident_bytes(&self) -> usize {
        let inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        inner.lru.bytes()
    }
}

#[derive(Debug)]
struct PackedBlock {
    // Monotonic identity preventing ABA cache aliasing if a dropped PackedBlock's
    // heap address is immediately reused by a freshly parsed block.
    id: u64,
    bytes: Box<[u8]>,
    // Populated only if a caller invokes the compatibility `GreenNode::children()` slice API.
    flat: OnceLock<Arc<Expansion>>,
}

impl Clone for PackedBlock {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            bytes: self.bytes.clone(),
            flat: OnceLock::new(),
        }
    }
}

impl PackedBlock {
    fn pack_with_buf(node: &GreenNode, bytes: &mut Vec<u8>) -> Option<Box<Self>> {
        // Small leaves and giant blocks already have efficient layouts. In
        // particular, seeking within a giant block must not expand it first.
        if !(8..=64 * 1024).contains(&node.text_len)
            || matches!(node.children, Children::Block(_) | Children::Document(_))
            || !node
                .elements()
                .any(|child| matches!(child, ChildRef::Node(_)))
        {
            return None;
        }
        bytes.clear();
        let mut expanded_bytes = 0;
        write_children(node, bytes, 0, &mut expanded_bytes)?;
        let packed_bytes = size_of::<Self>() + bytes.len();
        if packed_bytes >= expanded_bytes {
            return None;
        }
        let id = NEXT_PACKED_BLOCK_ID.fetch_add(1, Ordering::Relaxed);
        Some(Box::new(Self {
            id,
            bytes: Box::from(bytes.as_slice()),
            flat: OnceLock::new(),
        }))
    }

    fn first_line_ending(&self) -> Option<u32> {
        let mut offset = 0_u32;
        scan_first_line_ending(&self.bytes, &mut offset)
    }

    fn last_token(&self) -> Option<GreenToken> {
        scan_last_token(&self.bytes)
    }

    fn weight_bytes(&self) -> usize {
        let mut bytes = size_of::<Self>() + size_of_val(&*self.bytes);
        if let Some(flat) = self.flat.get() {
            bytes += size_of::<Expansion>() + 2 * size_of::<usize>() + size_of_val(&*flat.children);
            for child in &flat.children {
                if let GreenChild::Node(node) = child {
                    bytes += node.weight_bytes();
                }
            }
        }
        bytes
    }

    fn same_records(&self, other: &Self) -> bool {
        self.bytes == other.bytes
    }

    fn expand(&self, cache: Option<&Arc<BlockCache>>, retain: bool) -> Arc<Expansion> {
        if let Some(flat) = self.flat.get() {
            return Arc::clone(flat);
        }
        if let Some(cache) = cache {
            return cache.expand(self.id, &self.bytes, retain);
        }
        Arc::new(Expansion {
            children: decode(&self.bytes),
        })
    }

    fn flat(&self) -> &[GreenChild] {
        let expansion = self.flat.get_or_init(|| self.expand(None, false));
        &expansion.children
    }

    fn retained_bytes(&self, seen: &mut std::collections::HashSet<usize>) -> usize {
        let address = std::ptr::from_ref(self) as usize;
        if !seen.insert(address) {
            return 0;
        }
        let mut bytes = size_of::<Self>() + size_of_val(&*self.bytes);
        if let Some(flat) = self.flat.get() {
            bytes += size_of::<Expansion>() + 2 * size_of::<usize>() + size_of_val(&*flat.children);
            for child in &flat.children {
                if let GreenChild::Node(node) = child {
                    bytes += node.retained_bytes(seen);
                }
            }
        }
        bytes
    }
}

fn scan_last_token(mut bytes: &[u8]) -> Option<GreenToken> {
    loop {
        let mut cursor = bytes.iter();
        let mut last_node: Option<&[u8]> = None;
        let mut last_token: Option<GreenToken> = None;
        while let Some(&head) = cursor.as_slice().first() {
            if head & NODE_BIT != 0 {
                cursor.next()?;
                if head & EXTRA_META_BIT != 0 {
                    cursor.next()?;
                }
                let length = read_varint(&mut cursor)? as usize;
                let (body, rest) = cursor.as_slice().split_at_checked(length)?;
                last_node = Some(body);
                last_token = None;
                cursor = rest.iter();
            } else {
                last_token = Some(read_token(&mut cursor)?);
                last_node = None;
            }
        }
        if let Some(tok) = last_token {
            return Some(tok);
        }
        bytes = last_node?;
    }
}

fn scan_first_line_ending(bytes: &[u8], offset: &mut u32) -> Option<u32> {
    let mut cursor = bytes.iter();
    while let Some(&head) = cursor.as_slice().first() {
        if head & NODE_BIT != 0 {
            cursor.next()?;
            if head & EXTRA_META_BIT != 0 {
                cursor.next()?;
            }
            let length = read_varint(&mut cursor)? as usize;
            let (body, rest) = cursor.as_slice().split_at_checked(length)?;
            if let Some(found) = scan_first_line_ending(body, offset) {
                return Some(found);
            }
            cursor = rest.iter();
        } else {
            let token = read_token(&mut cursor)?;
            if token.kind == TokenKind::LineEnding {
                return Some(*offset);
            }
            *offset = offset.saturating_add(token.len);
        }
    }
    None
}

fn write_children(
    node: &GreenNode,
    out: &mut Vec<u8>,
    depth: usize,
    expanded: &mut usize,
) -> Option<()> {
    if depth > MAX_DEPTH || *expanded > MAX_EXPANDED_BYTES {
        return None;
    }
    match &node.children {
        Children::Many(children) => *expanded += size_of_val(&**children),
        Children::Tokens(tokens) => {
            *expanded += tokens.retained_bytes();
            if *expanded > MAX_EXPANDED_BYTES {
                return None;
            }
            out.extend_from_slice(tokens.bytes());
            return Some(());
        }
        _ => {}
    }
    if *expanded > MAX_EXPANDED_BYTES {
        return None;
    }
    for child in node.elements() {
        match child {
            ChildRef::Token(token) => write_token(out, token),
            ChildRef::Node(child) => {
                let kind = child.kind() as u8;
                let flags = child.flags().bits();
                let is_token_run = child.has_packed_tokens();
                if usize::from(kind) >= BLOCK_KINDS.len() || flags >= u16::from(TOKEN_RUN_BIT) {
                    return None;
                }
                *expanded += size_of::<GreenNode>() + 2 * size_of::<usize>();
                let has_meta = flags != 0 || is_token_run;
                let head = NODE_BIT | kind | if has_meta { EXTRA_META_BIT } else { 0 };
                out.push(head);
                if has_meta {
                    let meta = (flags as u8) | if is_token_run { TOKEN_RUN_BIT } else { 0 };
                    out.push(meta);
                }
                let length_at = out.len();
                out.push(0);
                write_children(child, out, depth + 1, expanded)?;
                let body_len = u32::try_from(out.len() - length_at - 1).ok()?;
                if body_len < 128 {
                    out[length_at] = body_len as u8;
                } else {
                    let mut len_buf = [0_u8; 5];
                    let mut len_count = 0;
                    let mut value = body_len;
                    loop {
                        let mut byte = (value & 0x7F) as u8;
                        value >>= 7;
                        if value != 0 {
                            byte |= 0x80;
                            len_buf[len_count] = byte;
                            len_count += 1;
                        } else {
                            len_buf[len_count] = byte;
                            len_count += 1;
                            break;
                        }
                    }
                    let extra = len_count - 1;
                    let old_end = out.len();
                    out.resize(old_end + extra, 0);
                    out.copy_within((length_at + 1)..old_end, length_at + len_count);
                    out[length_at..length_at + len_count].copy_from_slice(&len_buf[..len_count]);
                }
            }
        }
    }
    Some(())
}

fn decode(bytes: &[u8]) -> Box<[GreenChild]> {
    match read_children(bytes) {
        Some(children) => children.into_boxed_slice(),
        None => {
            debug_assert!(false, "corrupt packed Markdown block");
            Box::new([])
        }
    }
}

fn read_children(bytes: &[u8]) -> Option<Vec<GreenChild>> {
    let mut cursor = bytes.iter();
    let mut children = Vec::new();
    while let Some(&head) = cursor.as_slice().first() {
        if head & NODE_BIT != 0 {
            cursor.next()?;
            let kind = *BLOCK_KINDS.get(usize::from(head & BLOCK_KIND_MASK))?;
            let (flags, is_token_run) = if head & EXTRA_META_BIT != 0 {
                let meta = *cursor.next()?;
                let flags = NodeFlags::from_bits(u16::from(meta & !TOKEN_RUN_BIT))?;
                (flags, meta & TOKEN_RUN_BIT != 0)
            } else {
                (NodeFlags::empty(), false)
            };
            let length = read_varint(&mut cursor)? as usize;
            let (body, rest) = cursor.as_slice().split_at_checked(length)?;
            let node = if is_token_run {
                let tokens = TokenRun::from_bytes(body);
                let text_len = tokens
                    .iter()
                    .fold(0_u32, |len, token| len.saturating_add(token.len));
                Arc::new(GreenNode {
                    kind,
                    flags,
                    text_len,
                    children: Children::Tokens(Box::new(tokens)),
                })
            } else {
                GreenNode::new(kind, flags, read_children(body)?)
            };
            children.push(node.into());
            cursor = rest.iter();
        } else {
            children.push(read_token(&mut cursor)?.into());
        }
    }
    Some(children)
}

// ── tokens.rs ─────────────────────────────────────────────────────────────────
// Dense varint-byte storage for a node whose children are all tokens.

const NODE_BIT: u8 = 0x80;
const KIND_BITS: u32 = 5;
const TOKEN_KIND_MASK: u8 = (1 << KIND_BITS) - 1;

const TOKEN_KINDS: [TokenKind; TokenKind::ByteOrderMark as usize + 1] = {
    use TokenKind::*;
    [
        Whitespace,
        LineEnding,
        Text,
        Backslash,
        HashRun,
        AsteriskRun,
        UnderscoreRun,
        BacktickRun,
        TildeRun,
        DollarRun,
        Caret,
        GreaterThan,
        LessThan,
        OpenBracket,
        CloseBracket,
        OpenParen,
        CloseParen,
        Bang,
        Pipe,
        HyphenRun,
        EqualsRun,
        Plus,
        Period,
        Colon,
        Quote,
        Ampersand,
        Semicolon,
        OtherPunct,
        ByteOrderMark,
    ]
};
const _: () = assert!(TOKEN_KINDS.len() <= TOKEN_KIND_MASK as usize + 1);

fn write_varint(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let mut byte = (value & 0x7F) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
            out.push(byte);
        } else {
            out.push(byte);
            break;
        }
    }
}

fn read_varint(bytes: &mut std::slice::Iter<'_, u8>) -> Option<u32> {
    let mut value = 0_u32;
    let mut shift = 0_u32;
    loop {
        let byte = *bytes.next()?;
        if shift >= 32 {
            return None;
        }
        value |= u32::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift += 7;
    }
}

fn write_token(out: &mut Vec<u8>, token: GreenToken) {
    let kind = token.kind as u8;
    if (1..=3).contains(&token.len) {
        out.push(((token.len as u8) << KIND_BITS) | kind);
    } else {
        out.push(kind);
        write_varint(out, token.len);
    }
}

fn read_token(bytes: &mut std::slice::Iter<'_, u8>) -> Option<GreenToken> {
    let head = *bytes.next()?;
    let kind = *TOKEN_KINDS.get(usize::from(head & TOKEN_KIND_MASK))?;
    let len_code = (head >> KIND_BITS) & 0x03;
    let len = if len_code == 0 {
        read_varint(bytes)?
    } else {
        u32::from(len_code)
    };
    Some(GreenToken::new(kind, len))
}

#[inline]
fn encoded_token_bytes(len: u32) -> usize {
    if (1..=3).contains(&len) {
        1
    } else if len < (1 << 7) {
        2
    } else if len < (1 << 14) {
        3
    } else if len < (1 << 21) {
        4
    } else if len < (1 << 28) {
        5
    } else {
        6
    }
}

struct TokenRun {
    bytes: Box<[u8]>,
    // Borrowed GreenChild access is a public API. Red traversal reads bytes
    // directly so it never populates this compatibility slice. Boxing the
    // slice pointer keeps `OnceLock` at 16 bytes (down from 24 bytes).
    flat: OnceLock<Box<Box<[GreenChild]>>>,
}

impl Clone for TokenRun {
    fn clone(&self) -> Self {
        Self {
            bytes: self.bytes.clone(),
            flat: OnceLock::new(),
        }
    }
}

impl TokenRun {
    fn pack(children: &[GreenChild]) -> Option<Self> {
        // Leave very short arrays (1..=3) inline or boxed as ordinary children.
        // At 4+ tokens, a boxed TokenRun (32 B + ~1.3 B/token) is much smaller
        // than Box<[GreenChild]> (16 B/token).
        if children.len() < 4 {
            return None;
        }
        let mut byte_count = 0;
        for child in children {
            let token = child.as_token()?;
            byte_count += encoded_token_bytes(token.len);
        }
        let mut bytes = Vec::with_capacity(byte_count);
        for token in children.iter().filter_map(GreenChild::as_token) {
            write_token(&mut bytes, token);
        }
        Some(Self {
            bytes: bytes.into_boxed_slice(),
            flat: OnceLock::new(),
        })
    }

    fn iter(&self) -> Tokens<'_> {
        Tokens(self.bytes.iter())
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            bytes: bytes.into(),
            flat: OnceLock::new(),
        }
    }

    fn flat(&self) -> &[GreenChild] {
        self.flat
            .get_or_init(|| Box::new(self.iter().map(GreenChild::Token).collect()))
    }

    fn retained_bytes(&self) -> usize {
        let flat_bytes = self.flat.get().map_or(0, |flat| {
            size_of::<Box<[GreenChild]>>() + size_of_val(&***flat)
        });
        size_of::<Self>() + size_of_val(&*self.bytes) + flat_bytes
    }
}

struct Tokens<'a>(std::slice::Iter<'a, u8>);

impl Iterator for Tokens<'_> {
    type Item = GreenToken;

    fn next(&mut self) -> Option<Self::Item> {
        read_token(&mut self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_length_is_the_sum_of_its_children() {
        let marker = GreenNode::new(
            SyntaxKind::HeadingMarker,
            NodeFlags::empty(),
            vec![GreenToken::new(TokenKind::HashRun, 2).into()],
        );
        let heading = GreenNode::new(
            SyntaxKind::Heading,
            NodeFlags::empty(),
            vec![
                marker.into(),
                GreenToken::new(TokenKind::Whitespace, 1).into(),
                GreenToken::new(TokenKind::Text, 6).into(),
                GreenToken::new(TokenKind::LineEnding, 2).into(),
            ],
        );
        assert_eq!(heading.text_len(), 11);
        assert_eq!(heading.children().len(), 4);
        assert_eq!(heading.kind(), SyntaxKind::Heading);
    }

    #[test]
    fn independently_built_trees_compare_structurally() {
        let build = |flags| {
            GreenNode::new(
                SyntaxKind::FencedCodeBlock,
                flags,
                vec![GreenToken::new(TokenKind::BacktickRun, 3).into()],
            )
        };
        assert_eq!(
            build(NodeFlags::MISSING_CLOSE),
            build(NodeFlags::MISSING_CLOSE)
        );
        assert_ne!(build(NodeFlags::MISSING_CLOSE), build(NodeFlags::empty()));
    }

    #[test]
    fn document_traversal_does_not_retain_a_compatibility_flat() {
        fn document() -> Arc<GreenNode> {
            GreenNode::new_document(
                (0..128)
                    .map(|_| BlockMeta {
                        child: GreenNode::new(
                            SyntaxKind::Paragraph,
                            NodeFlags::empty(),
                            vec![GreenToken::new(TokenKind::Text, 1).into()],
                        )
                        .into(),
                    })
                    .collect(),
            )
        }

        let root = document();
        let before = root.retained_bytes(&mut Default::default());
        assert_eq!(root.children_iter().count(), 128);
        assert_eq!(
            crate::red::RedNode::new_root(Arc::clone(&root))
                .children()
                .count(),
            128
        );
        let other = document();
        assert_eq!(root, other);
        let hash = |node: &Arc<GreenNode>| {
            let mut state = std::collections::hash_map::DefaultHasher::new();
            node.hash(&mut state);
            state.finish()
        };
        assert_eq!(hash(&root), hash(&other));
        assert_eq!(root.retained_bytes(&mut Default::default()), before);
        assert!(root.document().unwrap().flat.get().is_none());

        // The old slice API remains available to non-hot compatibility users.
        assert_eq!(root.children().len(), 128);
        assert!(root.document().unwrap().flat.get().is_some());
        assert!(root.retained_bytes(&mut Default::default()) > before);
    }

    #[test]
    fn packed_children_match_the_unpacked_tree_without_allocating_a_flat_slice() {
        use crate::{DialectFlags, RedElement, RedNode, ReferenceIndex, parse_inline, tokenize};
        use pica_buffer::BufferOffset;

        let input = "段落 text *with emphasis* 🙂\r\n";
        let children: Vec<_> = tokenize(input).map(GreenChild::Token).collect();
        let packed = GreenNode::new(
            SyntaxKind::InlineContent,
            NodeFlags::empty(),
            children.clone(),
        );
        let unpacked = Arc::new(GreenNode {
            kind: packed.kind,
            text_len: packed.text_len,
            flags: packed.flags,
            children: Children::Many(children.into()),
        });
        assert!(packed.has_packed_tokens());
        assert_eq!(packed, unpacked);
        let hash = |node: &GreenNode| {
            let mut state = std::collections::hash_map::DefaultHasher::new();
            node.hash(&mut state);
            state.finish()
        };
        assert_eq!(hash(&packed), hash(&unpacked));
        assert_eq!(packed.first_line_ending(), unpacked.first_line_ending());

        let packed_red = RedNode::new_root(Arc::clone(&packed));
        let unpacked_red = RedNode::new_root(Arc::clone(&unpacked));
        let spans = |root: &RedNode| {
            root.children()
                .filter_map(|child| match child {
                    RedElement::Token(token) => Some((token.kind(), token.range())),
                    RedElement::Node(_) => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(spans(&packed_red), spans(&unpacked_red));
        assert!(packed_red.child_nodes().next().is_none());
        let resolved = |node: &GreenNode| {
            parse_inline(
                input,
                node,
                BufferOffset::ZERO,
                &ReferenceIndex::default(),
                DialectFlags::pica(),
            )
        };
        let bytes = packed.retained_bytes(&mut Default::default());
        assert_eq!(resolved(&packed), resolved(&unpacked));
        assert_eq!(packed.retained_bytes(&mut Default::default()), bytes);
        assert_eq!(packed.children(), unpacked.children());
        assert!(packed.retained_bytes(&mut Default::default()) > bytes);
    }

    #[test]
    fn token_kinds_and_full_width_lengths_round_trip() {
        let lengths = [0, 1, 2, 3, 4, 127, 128, 16_384, 70_000, u32::MAX];
        let children: Vec<_> = TOKEN_KINDS
            .iter()
            .copied()
            .flat_map(|kind| lengths.map(move |len| GreenToken::new(kind, len).into()))
            .collect();
        let run = TokenRun::pack(&children).unwrap();
        assert!(
            run.iter()
                .map(GreenChild::Token)
                .eq(children.iter().cloned())
        );
        assert!(run.retained_bytes() < size_of_val(children.as_slice()));
        assert_eq!(run.flat(), children);
    }
}
