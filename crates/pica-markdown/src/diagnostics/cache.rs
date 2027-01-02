//! Persistent `SumTree`-backed incremental cache of per-top-level-block
//! structural diagnostics and built-in style lints.
//!
//! Each block stores its findings and document facts in **block-relative**
//! coordinates (starting at `0`), so untouched blocks survive edits at any
//! document size — including `> 65,536` blocks — without O(N) rebasing,
//! without LRU eviction cliffs, and without per-insert `HashSet` walks.
//! On every edit, `SyntaxTree::changed_blocks_since()` identifies the `M`
//! replaced blocks and splices them into the persistent `SumTree` in
//! `O(M + log N)`.

use std::mem::size_of;
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use pica_buffer::BufferOffset;
use pica_buffer::sum_tree::{Dimension, Item, SumTree, Summary};

use super::config::{LintConfig, LintOptions, LintRules};
use super::facts::{Definition, Facts, FenceFact, FoldMarkerFact, HeadingFact};
use super::{CodeAction, Diagnostic};
use crate::green::GreenNode;
use crate::tree::{BlockChange, SyntaxId, SyntaxTree};

const BLOCK_BYTE_BUDGET: usize = 64 * 1024 * 1024;
const LINT_BYTE_BUDGET: usize = 32 * 1024 * 1024;
const DOCUMENT_BYTE_BUDGET: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum NewlineStyle {
    None,
    Lf,
    CrLf,
    Cr,
}

impl NewlineStyle {
    pub fn of(line_ending: Option<&'static str>) -> Self {
        match line_ending {
            Some("\n") => Self::Lf,
            Some("\r\n") => Self::CrLf,
            Some("\r") => Self::Cr,
            _ => Self::None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct BlockAnalysis {
    pub(super) diagnostics: Vec<Diagnostic>,
    pub(super) facts: Facts,
}

impl BlockAnalysis {
    fn rebase(&mut self, delta: isize) {
        if delta == 0 {
            return;
        }
        for diagnostic in &mut self.diagnostics {
            rebase_diagnostic_in_place(diagnostic, delta);
        }
        self.facts.rebase(delta);
    }
}

/// Non-empty per-block structural analysis stored in block-relative coordinates.
#[derive(Debug)]
pub(super) struct BlockDiagPayload {
    pub(super) diagnostics: Vec<Diagnostic>,
    pub(super) facts: Facts,
    pub(super) fact_mask: u8,
    pub(super) weight: usize,
}

/// Compact `SumTree` item (16 bytes when `payload` is `None`) for one
/// top-level block's structural diagnostics and facts.
#[derive(Clone, Debug)]
pub(super) struct BlockDiagEntry {
    pub(super) text_len: u32,
    pub(super) payload: Option<Arc<BlockDiagPayload>>,
}

impl BlockDiagEntry {
    #[inline]
    pub(super) fn empty(text_len: u32) -> Self {
        Self {
            text_len,
            payload: None,
        }
    }

    pub(super) fn from_analysis(
        text_len: u32,
        owning_start: BufferOffset,
        mut analysis: BlockAnalysis,
    ) -> Self {
        let fact_mask = analysis.facts.mask();
        if analysis.diagnostics.is_empty() && fact_mask == 0 {
            return Self::empty(text_len);
        }
        analysis.rebase(-(owning_start.get() as isize));
        let weight =
            size_of::<BlockDiagPayload>() + 2 * size_of::<usize>() + analysis_weight(&analysis);
        Self {
            text_len,
            payload: Some(Arc::new(BlockDiagPayload {
                diagnostics: analysis.diagnostics,
                facts: analysis.facts,
                fact_mask,
                weight,
            })),
        }
    }
}

/// Monoidal summary cached on every `SumTree<BlockDiagEntry>` node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BlockDiagSummary {
    pub(super) text_len: u32,
    pub(super) block_count: u32,
    pub(super) diag_count: u32,
    pub(super) payload_bytes: usize,
    pub(super) fact_mask: u8,
}

impl Summary for BlockDiagSummary {
    fn add_summary(&mut self, other: &Self) {
        self.text_len = self.text_len.saturating_add(other.text_len);
        self.block_count = self.block_count.saturating_add(other.block_count);
        self.diag_count = self.diag_count.saturating_add(other.diag_count);
        self.payload_bytes = self.payload_bytes.saturating_add(other.payload_bytes);
        self.fact_mask |= other.fact_mask;
    }
}

impl Item for BlockDiagEntry {
    type Summary = BlockDiagSummary;

    fn summary(&self) -> Self::Summary {
        match &self.payload {
            None => BlockDiagSummary {
                text_len: self.text_len,
                block_count: 1,
                diag_count: 0,
                payload_bytes: 0,
                fact_mask: 0,
            },
            Some(payload) => BlockDiagSummary {
                text_len: self.text_len,
                block_count: 1,
                diag_count: u32::try_from(payload.diagnostics.len()).unwrap_or(u32::MAX),
                payload_bytes: payload.weight,
                fact_mask: payload.fact_mask,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct DiagBlockIndex(pub usize);

impl Dimension<BlockDiagSummary> for DiagBlockIndex {
    fn accumulate(&mut self, summary: &BlockDiagSummary) {
        self.0 = self.0.saturating_add(summary.block_count as usize);
    }

    fn from_summary(summary: &BlockDiagSummary) -> Self {
        Self(summary.block_count as usize)
    }
}

/// Non-empty per-block built-in lint payload stored in block-relative
/// coordinates.
#[derive(Debug)]
pub(super) struct BlockLintPayload {
    /// Block-local `VML001`, nested `VML002`, and `VML003` diagnostics.
    pub(super) diagnostics: Vec<Diagnostic>,
    /// When this top-level block is an unordered `SyntaxKind::List` and
    /// `mixed_list_markers != Off`, its direct bullet markers as
    /// `(rel_start, rel_end, marker_byte)`.
    pub(super) top_ul_markers: Vec<(u32, u32, u8)>,
    pub(super) weight: usize,
}

/// Compact `SumTree` item (16 bytes when `payload` is `None`) for one
/// top-level block's built-in lint findings.
#[derive(Clone, Debug)]
pub(super) struct BlockLintEntry {
    pub(super) text_len: u32,
    pub(super) payload: Option<Arc<BlockLintPayload>>,
}

impl BlockLintEntry {
    #[inline]
    pub(super) fn empty(text_len: u32) -> Self {
        Self {
            text_len,
            payload: None,
        }
    }

    pub(super) fn from_results(
        text_len: u32,
        owning_start: BufferOffset,
        mut diagnostics: Vec<Diagnostic>,
        top_ul_markers: Vec<(u32, u32, u8)>,
    ) -> Self {
        if diagnostics.is_empty() && top_ul_markers.is_empty() {
            return Self::empty(text_len);
        }
        let delta = -(owning_start.get() as isize);
        if delta != 0 {
            for diag in &mut diagnostics {
                rebase_diagnostic_in_place(diag, delta);
            }
        }
        let weight = size_of::<BlockLintPayload>()
            + 2 * size_of::<usize>()
            + diagnostics_weight(&diagnostics, diagnostics.capacity())
            + top_ul_markers.capacity() * size_of::<(u32, u32, u8)>();
        Self {
            text_len,
            payload: Some(Arc::new(BlockLintPayload {
                diagnostics,
                top_ul_markers,
                weight,
            })),
        }
    }
}

/// Monoidal summary cached on every `SumTree<BlockLintEntry>` node.
/// Tracks whether any two adjacent top-level blocks in the subtree are both
/// unordered lists (`has_adjacent_ul`) so clean documents skip cross-block
/// `VML002` checks in O(1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BlockLintSummary {
    pub(super) text_len: u32,
    pub(super) block_count: u32,
    pub(super) diag_count: u32,
    pub(super) payload_bytes: usize,
    pub(super) starts_with_ul: bool,
    pub(super) ends_with_ul: bool,
    pub(super) has_adjacent_ul: bool,
}

impl Summary for BlockLintSummary {
    fn add_summary(&mut self, other: &Self) {
        if other.block_count == 0 {
            return;
        }
        if self.block_count == 0 {
            *self = *other;
            return;
        }
        self.has_adjacent_ul |=
            other.has_adjacent_ul || (self.ends_with_ul && other.starts_with_ul);
        self.ends_with_ul = other.ends_with_ul;
        self.text_len = self.text_len.saturating_add(other.text_len);
        self.block_count = self.block_count.saturating_add(other.block_count);
        self.diag_count = self.diag_count.saturating_add(other.diag_count);
        self.payload_bytes = self.payload_bytes.saturating_add(other.payload_bytes);
    }
}

impl Item for BlockLintEntry {
    type Summary = BlockLintSummary;

    fn summary(&self) -> Self::Summary {
        match &self.payload {
            None => BlockLintSummary {
                text_len: self.text_len,
                block_count: 1,
                diag_count: 0,
                payload_bytes: 0,
                starts_with_ul: false,
                ends_with_ul: false,
                has_adjacent_ul: false,
            },
            Some(payload) => {
                let is_ul = !payload.top_ul_markers.is_empty();
                BlockLintSummary {
                    text_len: self.text_len,
                    block_count: 1,
                    diag_count: u32::try_from(payload.diagnostics.len()).unwrap_or(u32::MAX),
                    payload_bytes: payload.weight,
                    starts_with_ul: is_ul,
                    ends_with_ul: is_ul,
                    has_adjacent_ul: false,
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct LintBlockIndex(pub usize);

impl Dimension<BlockLintSummary> for LintBlockIndex {
    fn accumulate(&mut self, summary: &BlockLintSummary) {
        self.0 = self.0.saturating_add(summary.block_count as usize);
    }

    fn from_summary(summary: &BlockLintSummary) -> Self {
        Self(summary.block_count as usize)
    }
}

#[derive(Debug)]
struct StructuralSnapshot {
    tree_id: SyntaxId,
    reference_epoch: u64,
    newline: NewlineStyle,
    blocks: SumTree<BlockDiagEntry>,
    weight: usize,
}

#[derive(Debug)]
struct LintSnapshot {
    tree_id: SyntaxId,
    reference_epoch: u64,
    rules: LintRules,
    options: LintOptions,
    blocks: SumTree<BlockLintEntry>,
    weight: usize,
}

/// Cache activity and conservative retained weight, useful for regression
/// tests and comparison with (but not substitution for) process RSS.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiagnosticCacheStats {
    /// Number of block analyses served by the cache.
    pub hits: u64,
    /// Number of block-cache lookups that required analysis.
    pub misses: u64,
    /// Number of currently retained block entries.
    pub entries: usize,
    /// Conservative heap-byte weight of block and document entries.
    pub bytes: usize,
}

/// Shared with all trees derived by `SyntaxTree::reparse`.
#[derive(Debug, Default)]
pub(crate) struct DiagnosticCache {
    structural: Mutex<Option<StructuralSnapshot>>,
    lint: Mutex<Option<LintSnapshot>>,
    document: Mutex<Option<DocumentEntry>>,
    linted_document: Mutex<Option<LintedDocumentEntry>>,
    hits: AtomicU64,
    misses: AtomicU64,
}

#[derive(Debug)]
struct DocumentEntry {
    /// Does not keep an old CST alive merely because diagnostics are cached.
    root: Weak<GreenNode>,
    diagnostics: Arc<[Diagnostic]>,
    weight: usize,
}

#[derive(Debug)]
struct LintedDocumentEntry {
    root: Weak<GreenNode>,
    config: LintConfig,
    diagnostics: Arc<[Diagnostic]>,
    weight: usize,
}

impl DiagnosticCache {
    pub(super) fn document(&self, root: &Arc<GreenNode>) -> Option<Arc<[Diagnostic]>> {
        let mut state = self.document.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = state.as_ref()?;
        if entry
            .root
            .upgrade()
            .is_some_and(|cached| Arc::ptr_eq(&cached, root))
        {
            return Some(Arc::clone(&entry.diagnostics));
        }
        if entry.root.strong_count() == 0 {
            *state = None;
        }
        None
    }

    pub(super) fn insert_document(&self, root: &Arc<GreenNode>, diagnostics: Arc<[Diagnostic]>) {
        let weight =
            size_of::<DocumentEntry>() + diagnostics_weight(&diagnostics, diagnostics.len());
        let entry = (weight <= DOCUMENT_BYTE_BUDGET).then(|| DocumentEntry {
            root: Arc::downgrade(root),
            diagnostics,
            weight,
        });
        let mut state = self.document.lock().unwrap_or_else(PoisonError::into_inner);
        *state = entry;
    }

    pub(super) fn linted_document(
        &self,
        root: &Arc<GreenNode>,
        config: &LintConfig,
    ) -> Option<Arc<[Diagnostic]>> {
        let mut state = self
            .linted_document
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let entry = state.as_ref()?;
        if entry
            .root
            .upgrade()
            .is_some_and(|cached| Arc::ptr_eq(&cached, root))
            && entry.config == *config
        {
            return Some(Arc::clone(&entry.diagnostics));
        }
        if entry.root.strong_count() == 0 {
            *state = None;
        }
        None
    }

    pub(super) fn insert_linted_document(
        &self,
        root: &Arc<GreenNode>,
        config: &LintConfig,
        diagnostics: Arc<[Diagnostic]>,
    ) {
        let weight =
            size_of::<LintedDocumentEntry>() + diagnostics_weight(&diagnostics, diagnostics.len());
        let entry = (weight <= DOCUMENT_BYTE_BUDGET).then(|| LintedDocumentEntry {
            root: Arc::downgrade(root),
            config: config.clone(),
            diagnostics,
            weight,
        });
        let mut state = self
            .linted_document
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *state = entry;
    }

    /// Returns a cloned O(1) handle to the previous structural block summary
    /// tree and the `BlockChange` delta when `tree` is an incremental
    /// descendant with the same reference epoch and newline style.
    pub(super) fn structural_base(
        &self,
        tree: &SyntaxTree,
        newline: NewlineStyle,
    ) -> Option<(SumTree<BlockDiagEntry>, BlockChange)> {
        let guard = self
            .structural
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let snap = guard.as_ref()?;
        if snap.reference_epoch != tree.reference_epoch() || snap.newline != newline {
            return None;
        }
        let change = tree.changed_blocks_since(snap.tree_id)?;
        Some((snap.blocks.clone(), change))
    }

    pub(super) fn store_structural(
        &self,
        tree: &SyntaxTree,
        newline: NewlineStyle,
        blocks: SumTree<BlockDiagEntry>,
        hits: u64,
        misses: u64,
    ) {
        if hits > 0 {
            self.hits.fetch_add(hits, Ordering::Relaxed);
        }
        if misses > 0 {
            self.misses.fetch_add(misses, Ordering::Relaxed);
        }
        let summary = blocks.summary();
        let weight = (summary.block_count as usize)
            .saturating_mul(size_of::<BlockDiagEntry>() + size_of::<BlockDiagSummary>() + 8)
            .saturating_add(summary.payload_bytes);
        let mut guard = self
            .structural
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if weight <= BLOCK_BYTE_BUDGET {
            *guard = Some(StructuralSnapshot {
                tree_id: tree.id(),
                reference_epoch: tree.reference_epoch(),
                newline,
                blocks,
                weight,
            });
        } else {
            *guard = None;
        }
    }

    /// Returns a cloned O(1) handle to the previous built-in lint summary tree
    /// and the `BlockChange` delta when `tree` is an incremental descendant
    /// with the same reference epoch and built-in lint rules/options.
    pub(super) fn lint_base(
        &self,
        tree: &SyntaxTree,
        rules: LintRules,
        options: LintOptions,
    ) -> Option<(SumTree<BlockLintEntry>, BlockChange)> {
        let guard = self.lint.lock().unwrap_or_else(PoisonError::into_inner);
        let snap = guard.as_ref()?;
        if snap.reference_epoch != tree.reference_epoch()
            || snap.rules != rules
            || snap.options != options
        {
            return None;
        }
        let change = tree.changed_blocks_since(snap.tree_id)?;
        Some((snap.blocks.clone(), change))
    }

    pub(super) fn store_lint(
        &self,
        tree: &SyntaxTree,
        rules: LintRules,
        options: LintOptions,
        blocks: SumTree<BlockLintEntry>,
    ) {
        let summary = blocks.summary();
        let weight = (summary.block_count as usize)
            .saturating_mul(size_of::<BlockLintEntry>() + size_of::<BlockLintSummary>() + 8)
            .saturating_add(summary.payload_bytes);
        let mut guard = self.lint.lock().unwrap_or_else(PoisonError::into_inner);
        if weight <= LINT_BYTE_BUDGET {
            *guard = Some(LintSnapshot {
                tree_id: tree.id(),
                reference_epoch: tree.reference_epoch(),
                rules,
                options,
                blocks,
                weight,
            });
        } else {
            *guard = None;
        }
    }

    pub fn stats(&self) -> DiagnosticCacheStats {
        let structural = self
            .structural
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let lint = self.lint.lock().unwrap_or_else(PoisonError::into_inner);
        let document = self.document.lock().unwrap_or_else(PoisonError::into_inner);
        let linted = self
            .linted_document
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        DiagnosticCacheStats {
            hits: self.hits.load(Ordering::Relaxed),
            misses: self.misses.load(Ordering::Relaxed),
            entries: structural
                .as_ref()
                .map_or(0, |snap| snap.blocks.summary().block_count as usize),
            bytes: structural.as_ref().map_or(0, |snap| snap.weight)
                + lint.as_ref().map_or(0, |snap| snap.weight)
                + document.as_ref().map_or(0, |document| document.weight)
                + linted.as_ref().map_or(0, |document| document.weight),
        }
    }
}

pub(super) fn rebase_diagnostic_in_place(diagnostic: &mut Diagnostic, delta: isize) {
    diagnostic.span = shift_range(&diagnostic.span, delta);
    diagnostic.owning_block = shift_range(&diagnostic.owning_block, delta);
    for action in &mut diagnostic.fixes {
        for edit in &mut action.edits {
            edit.range = shift_range(&edit.range, delta);
        }
    }
}

pub(super) fn rebased_diagnostic(diagnostic: &Diagnostic, delta: isize) -> Diagnostic {
    let mut copy = diagnostic.clone();
    if delta != 0 {
        rebase_diagnostic_in_place(&mut copy, delta);
    }
    copy
}

fn analysis_weight(analysis: &BlockAnalysis) -> usize {
    diagnostics_weight(&analysis.diagnostics, analysis.diagnostics.capacity())
        + (analysis.facts.links.capacity() + analysis.facts.footnotes.capacity())
            * size_of::<Definition>()
        + analysis
            .facts
            .links
            .iter()
            .chain(&analysis.facts.footnotes)
            .map(|definition| definition.key.capacity() + definition.label.capacity())
            .sum::<usize>()
        + analysis.facts.referenced_footnotes.capacity() * size_of::<String>()
        + analysis
            .facts
            .referenced_footnotes
            .iter()
            .map(|label| label.capacity())
            .sum::<usize>()
        + analysis.facts.fences.capacity() * size_of::<FenceFact>()
        + analysis
            .facts
            .fences
            .iter()
            .map(|f| f.continuation_prefix.capacity())
            .sum::<usize>()
        + analysis.facts.fold_markers.capacity() * size_of::<FoldMarkerFact>()
        + analysis.facts.headings.capacity() * size_of::<HeadingFact>()
        + analysis
            .facts
            .headings
            .iter()
            .map(|h| h.slug.capacity())
            .sum::<usize>()
}

fn diagnostics_weight(diagnostics: &[Diagnostic], capacity: usize) -> usize {
    capacity * size_of::<Diagnostic>()
        + diagnostics
            .iter()
            .map(|diagnostic| {
                diagnostic.args.capacity() * size_of::<(String, String)>()
                    + diagnostic
                        .args
                        .iter()
                        .map(|(key, value)| key.capacity() + value.capacity())
                        .sum::<usize>()
                    + diagnostic.rule_id.as_ref().map_or(0, String::capacity)
                    + diagnostic.fallback_message.capacity()
                    + diagnostic.fixes.capacity() * size_of::<CodeAction>()
                    + diagnostic
                        .fixes
                        .iter()
                        .map(|fix| {
                            fix.fallback_title.capacity()
                                + fix.edits.capacity() * size_of::<pica_buffer::TextEdit>()
                                + fix
                                    .edits
                                    .iter()
                                    .map(|edit| edit.replacement.capacity())
                                    .sum::<usize>()
                        })
                        .sum::<usize>()
            })
            .sum::<usize>()
}

pub(super) fn shift_range(range: &Range<BufferOffset>, delta: isize) -> Range<BufferOffset> {
    shift(range.start, delta)..shift(range.end, delta)
}

fn shift(offset: BufferOffset, delta: isize) -> BufferOffset {
    if delta >= 0 {
        offset + delta.unsigned_abs()
    } else {
        BufferOffset::new(offset.get().saturating_sub(delta.unsigned_abs()))
    }
}
