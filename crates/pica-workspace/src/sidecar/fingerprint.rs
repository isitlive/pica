//! Deterministic CST block fingerprints for fingerprint-guarded presentation
//! sidecars, built directly over `pica-markdown`'s lossless Green/Red CST.

use crate::sidecar::hlc::sha1_hex;
use crate::sidecar::{
    DocumentPresentationRecord, ResolvedDocumentPresentation, resolve_presentation,
};
use pica_buffer::TextSource;
use pica_markdown::cst::{
    child_of_kind, code_block_text, fenced_code_language, first_token, normalize_newlines,
    text_without_prefixes,
};
use pica_markdown::{
    CompiledSyntaxRules, CustomBlockRule, CustomSyntaxRuleSet, DialectFlags, RedNode, SyntaxId,
    SyntaxKind, SyntaxTree, TokenKind,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, OnceLock};

#[derive(Debug)]
struct FoldBlock {
    kind: FoldBlockKind,
    base_hash: String,
}

impl FoldBlock {
    fn base(&self) -> &str {
        &self.base_hash
    }
}

/// Kind of foldable or wrappable block tracked by [`FoldFingerprint`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoldBlockKind {
    /// Fenced code block (` ```lang ... ``` ` or `~~~`).
    FencedCode,
    /// 4-space indented code block.
    IndentedCode,
    /// Callout block (`> [!NOTE] ...`).
    Callout,
    /// Collapsible ATX or Setext heading section (`#`..`######`).
    HeadingSection,
    /// Custom fold block (`:::fold ... :::`).
    CustomFold,
    /// Custom card block (`:::card ... :::`).
    CustomCard,
    /// Any other custom fenced or directive block.
    CustomBlock,
}

impl FoldBlockKind {
    /// Stable lowercase tag mixed into [`FoldFingerprint::base_hash`].
    #[must_use]
    pub const fn as_tag(self) -> &'static str {
        match self {
            Self::FencedCode => "fenced_code",
            Self::IndentedCode => "indented_code",
            Self::Callout => "callout",
            Self::HeadingSection => "heading_section",
            Self::CustomFold => "custom_fold",
            Self::CustomCard => "custom_card",
            Self::CustomBlock => "custom_block",
        }
    }
}

/// Deterministic fingerprint for one foldable/wrappable block in a document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoldFingerprint {
    /// Stable occurrence-indexed key: `fold:<kind>:<sha1-40hex>#<occurrence>`.
    pub fold_key: String,
    /// Base content hash before the `#<occurrence>` suffix.
    pub base_hash: String,
    /// Zero-based occurrence index when identical blocks repeat in one document.
    pub occurrence: usize,
    /// Block category.
    pub kind: FoldBlockKind,
    /// UTF-8 byte range (`start..end`) of the block in source.
    pub byte_range: Range<usize>,
}

/// All deterministic CST fingerprints extracted from a Markdown document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocumentFingerprints {
    /// Every foldable/wrappable block in document order.
    pub folds: Vec<FoldFingerprint>,
}

impl DocumentFingerprints {
    /// Looks up a fold fingerprint by its `fold_key`.
    #[must_use]
    pub fn fold_by_key(&self, fold_key: &str) -> Option<&FoldFingerprint> {
        self.folds.iter().find(|f| f.fold_key == fold_key)
    }
}

/// Parses `source` using Pica's single `pica-markdown` CST parser
/// ([`SyntaxTree::parse`] with [`DialectFlags::pica`]) and computes all
/// fold block fingerprints.
#[must_use]
pub fn compute_document_fingerprints(source: &str) -> DocumentFingerprints {
    let tree = SyntaxTree::parse(source, DialectFlags::pica());
    compute_document_fingerprints_from_tree(&tree, source)
}

/// Computes all fold block fingerprints from an existing [`SyntaxTree`] using
/// Pica's built-in custom block presets (`:::fold` and `:::card`).
#[must_use]
pub fn compute_document_fingerprints_from_tree(
    tree: &SyntaxTree,
    source: &str,
) -> DocumentFingerprints {
    compute_document_fingerprints_with_rules(tree, source, Some(default_fold_custom_rules()))
}

/// Computes all fold block fingerprints from an existing [`SyntaxTree`] and
/// optional workspace [`CompiledSyntaxRules`].
#[must_use]
pub fn compute_document_fingerprints_with_rules(
    tree: &SyntaxTree,
    source: &str,
    custom_rules: Option<&CompiledSyntaxRules>,
) -> DocumentFingerprints {
    let mut raw_folds: Vec<(FoldBlockKind, String, Range<usize>)> = Vec::new();

    let mut collect = |block: FoldBlock, range| {
        raw_folds.push((block.kind, block.base_hash, range));
    };
    walk_cst_blocks(tree.root().child_nodes(), source, &mut collect);
    visit_custom(tree, source, custom_rules, &mut collect);

    // Sort in deterministic document order before assigning `#n` occurrence indices.
    raw_folds.sort_by(|a, b| {
        a.2.start
            .cmp(&b.2.start)
            .then_with(|| b.2.end.cmp(&a.2.end))
            .then_with(|| a.0.as_tag().cmp(b.0.as_tag()))
    });

    let mut fold_counts: HashMap<String, usize> = HashMap::new();
    let folds = raw_folds
        .into_iter()
        .map(|(kind, base_hash, byte_range)| {
            let entry = fold_counts.entry(base_hash.clone()).or_insert(0);
            let occurrence = *entry;
            *entry += 1;
            let fold_key = format!("{base_hash}#{occurrence}");
            FoldFingerprint {
                fold_key,
                base_hash,
                occurrence,
                kind,
                byte_range,
            }
        })
        .collect();

    DocumentFingerprints { folds }
}

fn default_fold_custom_rules() -> &'static CompiledSyntaxRules {
    static RULES: OnceLock<CompiledSyntaxRules> = OnceLock::new();
    RULES.get_or_init(|| {
        let ruleset = CustomSyntaxRuleSet {
            inline: Vec::new(),
            block: vec![
                CustomBlockRule::preset_fold(),
                CustomBlockRule::builtin_proof(),
                CustomBlockRule::preset_card(),
            ],
        };
        CompiledSyntaxRules::compile(&ruleset)
    })
}

fn visit_custom(
    tree: &SyntaxTree,
    source: &(impl TextSource + ?Sized),
    custom_rules: Option<&CompiledSyntaxRules>,
    visit: &mut impl FnMut(FoldBlock, Range<usize>),
) {
    if let Some(rules) = custom_rules {
        for matched in rules.scan_blocks(tree, source) {
            let fence_lower = matched
                .effective_rule
                .fence_type
                .trim()
                .to_ascii_lowercase();
            let kind = match fence_lower.as_str() {
                "fold" => FoldBlockKind::CustomFold,
                "card" => FoldBlockKind::CustomCard,
                _ => FoldBlockKind::CustomBlock,
            };
            let normalized_body = normalize_newlines(&matched.body);
            let mut payload = String::new();
            payload.push_str(kind.as_tag());
            payload.push('\0');
            payload.push_str(&fence_lower);
            payload.push('\0');
            payload.push_str(matched.title.trim());
            payload.push('\0');
            payload.push_str(normalized_body.trim());
            let base_hash = format!("fold:{}:{}", kind.as_tag(), sha1_hex(payload.as_bytes()));
            visit(FoldBlock { kind, base_hash }, matched.byte_range);
        }
    }
}

fn walk_cst_blocks(
    mut roots: impl Iterator<Item = RedNode>,
    source: &(impl TextSource + ?Sized),
    visit: &mut impl FnMut(FoldBlock, Range<usize>),
) {
    let mut stack = Vec::new();
    while let Some(node) = stack.pop().or_else(|| roots.next()) {
        let range = node.range();
        let byte_range = range.start.get()..range.end.get();
        match node.kind() {
            SyntaxKind::FencedCodeBlock => {
                let lang = fenced_code_language(source, &node)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let body = code_block_text(source, &node);
                let base_hash = fold_hash(FoldBlockKind::FencedCode, &lang, &body);
                visit(
                    FoldBlock {
                        kind: FoldBlockKind::FencedCode,
                        base_hash,
                    },
                    byte_range,
                );
                continue;
            }
            SyntaxKind::IndentedCodeBlock => {
                let body = code_block_text(source, &node);
                let base_hash = fold_hash(FoldBlockKind::IndentedCode, "", &body);
                visit(
                    FoldBlock {
                        kind: FoldBlockKind::IndentedCode,
                        base_hash,
                    },
                    byte_range,
                );
                continue;
            }
            SyntaxKind::Heading => {
                let level = child_of_kind(&node, SyntaxKind::HeadingMarker)
                    .and_then(|marker| first_token(&marker))
                    .map_or(1_u8, |token| match token.kind() {
                        TokenKind::HashRun => {
                            u8::try_from(token.range().end.get() - token.range().start.get())
                                .map_or(6, |h| h.min(6))
                        }
                        TokenKind::EqualsRun => 1,
                        _ => 2,
                    });
                let raw_title = child_of_kind(&node, SyntaxKind::InlineContent)
                    .map(|c| text_without_prefixes(source, &c))
                    .unwrap_or_default();
                let cleaned = strip_html_comments(&raw_title);
                let normalized = normalize_whitespace(&cleaned);
                let level_tag = format!("h{level}");
                let base_hash = fold_hash(FoldBlockKind::HeadingSection, &level_tag, &normalized);
                visit(
                    FoldBlock {
                        kind: FoldBlockKind::HeadingSection,
                        base_hash,
                    },
                    byte_range,
                );
                continue;
            }
            SyntaxKind::Callout => {
                let raw = normalize_newlines(&text_without_prefixes(source, &node));
                let trimmed = raw.trim_end_matches('\n');
                let base_hash = fold_hash(FoldBlockKind::Callout, "", trimmed);
                visit(
                    FoldBlock {
                        kind: FoldBlockKind::Callout,
                        base_hash,
                    },
                    byte_range,
                );
                // Continue descending so nested code blocks inside a callout also get fingerprinted.
            }
            SyntaxKind::BlockQuote
            | SyntaxKind::List
            | SyntaxKind::ListItem
            | SyntaxKind::FootnoteDefinition => {}
            _ => continue,
        }
        // Only containers can contain other addressable blocks. In particular,
        // do not expand a paragraph just to traverse its inline content.
        stack.extend(node.child_nodes());
    }
}

fn normalize_whitespace(raw: &str) -> String {
    raw.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_html_comments(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        if let Some(end) = after.find("-->") {
            rest = &after[end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

fn fold_hash(kind: FoldBlockKind, qualifier: &str, normalized_body: &str) -> String {
    let mut payload =
        String::with_capacity(kind.as_tag().len() + qualifier.len() + normalized_body.len() + 4);
    payload.push_str(kind.as_tag());
    payload.push('\0');
    payload.push_str(qualifier);
    payload.push('\0');
    payload.push_str(normalized_body);
    format!("fold:{}:{}", kind.as_tag(), sha1_hex(payload.as_bytes()))
}

// ── index.rs ─────────────────────────────────────────────────────────────────
// Incremental, range-addressable view of presentation keys. The on-disk
// format and duplicate numbering are shared with the full export API.

#[derive(Clone, Debug)]
struct Entry {
    bytes: Range<usize>,
    // The furthest containing range up to and including this index.
    through: usize,
    block: Arc<FoldBlock>,
    occurrence: usize,
    key: OnceLock<Box<str>>,
}

impl Entry {
    fn new(block: FoldBlock, bytes: Range<usize>) -> Self {
        Self {
            bytes,
            through: 0,
            block: Arc::new(block),
            occurrence: 0,
            key: OnceLock::new(),
        }
    }

    fn key(&self) -> &str {
        self.key
            .get_or_init(|| format!("{}#{}", self.block.base(), self.occurrence).into_boxed_str())
    }

    fn custom(&self) -> bool {
        matches!(
            self.block.kind,
            FoldBlockKind::CustomCard | FoldBlockKind::CustomFold | FoldBlockKind::CustomBlock
        )
    }
}

/// Matching fold keys for a single document. Keeps no document text
/// or tree. It can be updated across a bounded sequence of incremental edits.
#[derive(Clone, Debug, Default)]
pub struct PresentationIndex {
    tree: Option<SyntaxId>,
    len: usize,
    entries: Vec<Entry>,
    has_custom: bool,
    /// Sorted top-level block indices of `Paragraph`/`Heading` blocks whose
    /// text contains `":::"`, maintained incrementally via `changed_blocks_since`
    /// so plain-paragraph edits skip full-Rope `":::"` scans in O(1).
    custom_fence_blocks: Vec<usize>,
}

impl PresentationIndex {
    /// Updates the built-in fold index. Unrelated trees, or edits
    /// outside the retained lineage, are always reindexed from scratch.
    pub fn update(&mut self, tree: &SyntaxTree, source: &(impl TextSource + ?Sized)) {
        if self.tree == Some(tree.id()) {
            return;
        }
        let change = self.tree.and_then(|id| tree.changed_blocks_since(id));
        if let Some(change) = change {
            let at = |i| {
                tree.top_level_range(i)
                    .map_or(source.len(), |r| r.start.get())
            };
            let start = at(change.new.start);
            let new_end = at(change.new.end);
            // The suffix after the replacement has exactly the same bytes.
            let old_end = self.len - (source.len() - new_end);
            let first = self.entries.partition_point(|e| e.bytes.start < start);
            let end = self.entries.partition_point(|e| e.bytes.start < old_end);
            let mut inserted = Vec::new();
            walk_cst_blocks(
                addressable_roots(tree, change.new.clone()),
                source,
                &mut |block, bytes| inserted.push(Entry::new(block, bytes)),
            );
            let renumber = !inserted.is_empty() || first != end;
            if old_end != new_end {
                for e in &mut self.entries[end..] {
                    e.bytes =
                        (e.bytes.start - old_end + new_end)..(e.bytes.end - old_end + new_end);
                    e.through = e.through - old_end + new_end;
                }
            }
            if renumber {
                sort_entries(&mut inserted);
                self.entries.splice(first..end, inserted);
            }

            // Update incremental custom-fence tracking using ONLY the changed blocks.
            let old_lo = self
                .custom_fence_blocks
                .partition_point(|&idx| idx < change.old.start);
            let old_hi = self
                .custom_fence_blocks
                .partition_point(|&idx| idx < change.old.end);
            let old_had_fence = old_lo != old_hi;
            let mut new_fences = Vec::new();
            for (offset, (kind, range)) in tree
                .top_level_spans_from(change.new.start)
                .take(change.new.len())
                .enumerate()
            {
                if matches!(kind, SyntaxKind::Paragraph | SyntaxKind::Heading)
                    && source.slice(range).contains(":::")
                {
                    new_fences.push(change.new.start + offset);
                }
            }
            let new_has_fence = !new_fences.is_empty();
            if change.old.end != change.new.end {
                for idx in &mut self.custom_fence_blocks[old_hi..] {
                    *idx = *idx - change.old.end + change.new.end;
                }
            }
            if old_had_fence || new_has_fence {
                self.custom_fence_blocks.splice(old_lo..old_hi, new_fences);
            }

            // A custom fence may contain any number of top-level blocks. Skip
            // the scan in O(1) when neither old nor new changed blocks contain
            // `":::"` and no custom fences exist anywhere in the document.
            let needs_custom_refresh = old_had_fence
                || new_has_fence
                || self.has_custom
                || !self.custom_fence_blocks.is_empty();
            let has_custom = if needs_custom_refresh {
                self.refresh_custom(tree, source)
            } else {
                false
            };
            if renumber || has_custom {
                self.renumber();
            }
        } else {
            self.entries.clear();
            self.has_custom = false;
            self.custom_fence_blocks.clear();
            walk_cst_blocks(
                addressable_roots(tree, 0..tree.top_level_count()),
                source,
                &mut |block, bytes| {
                    self.entries.push(Entry::new(block, bytes));
                },
            );
            if source.find_literal(":::").is_some() {
                for (i, (kind, range)) in tree.top_level_spans_from(0).enumerate() {
                    if matches!(kind, SyntaxKind::Paragraph | SyntaxKind::Heading)
                        && source.slice(range).contains(":::")
                    {
                        self.custom_fence_blocks.push(i);
                    }
                }
                if !self.custom_fence_blocks.is_empty() {
                    self.refresh_custom(tree, source);
                }
            }
            sort_entries(&mut self.entries);
            self.renumber();
        }
        self.tree = Some(tree.id());
        self.len = source.len();
    }

    fn refresh_custom(&mut self, tree: &SyntaxTree, source: &(impl TextSource + ?Sized)) -> bool {
        let removed = self.has_custom;
        if removed {
            self.entries.retain(|entry| !entry.custom());
        }
        let base_count = self.entries.len();
        visit_custom(
            tree,
            source,
            Some(default_fold_custom_rules()),
            &mut |block, bytes| {
                self.entries.push(Entry::new(block, bytes));
            },
        );
        self.has_custom = base_count != self.entries.len();
        if self.has_custom {
            sort_entries(&mut self.entries);
        }
        removed || self.has_custom
    }

    // A structural insertion/deletion can change all following duplicate
    // ordinals, even outside the edited range. Share equal descriptors.
    fn renumber(&mut self) {
        let mut seen: HashMap<String, (Arc<FoldBlock>, usize)> = HashMap::new();
        let mut through = 0;
        for e in &mut self.entries {
            through = through.max(e.bytes.end);
            e.through = through;
            let occurrence = if let Some((block, count)) = seen.get_mut(e.block.base()) {
                e.block = Arc::clone(block);
                *count += 1;
                *count
            } else {
                seen.insert(e.block.base().to_owned(), (Arc::clone(&e.block), 0));
                0
            };
            if occurrence != e.occurrence {
                e.occurrence = occurrence;
                e.key.take();
            }
        }
    }

    /// Returns the key of the requested kind at a rendered source range.
    #[must_use]
    pub fn fold_key(&self, bytes: Range<usize>, kinds: &[FoldBlockKind]) -> Option<&str> {
        self.lookup(bytes, |b| kinds.contains(&b.kind))
    }

    fn lookup(&self, bytes: Range<usize>, matches: impl Fn(&FoldBlock) -> bool) -> Option<&str> {
        let first = self.entries.partition_point(|e| e.through <= bytes.start);
        let mut enclosing = None;
        let mut overlap = None;
        for e in &self.entries[first..] {
            if e.bytes.start > bytes.start && e.bytes.start >= bytes.end {
                break;
            }
            if !matches(&e.block) {
                continue;
            }
            if e.bytes.start == bytes.start {
                return Some(e.key());
            }
            if e.bytes.start <= bytes.start && e.bytes.end >= bytes.end {
                enclosing.get_or_insert(e);
            }
            if e.bytes.start < bytes.end && e.bytes.end > bytes.start {
                overlap.get_or_insert(e);
            }
        }
        enclosing.or(overlap).map(Entry::key)
    }

    /// Resolves only stored keys. Unseen blocks need neither a formatted
    /// occurrence key nor cloned metadata.
    #[must_use]
    pub fn resolve(&self, record: &DocumentPresentationRecord) -> ResolvedDocumentPresentation {
        let wanted: HashSet<_> = record
            .blocks
            .keys()
            .filter_map(|key| {
                let (base, n) = key.rsplit_once('#')?;
                Some((base, n.parse::<usize>().ok()?))
            })
            .collect();
        let mut fps = DocumentFingerprints::default();
        if !wanted.is_empty() {
            for e in &self.entries {
                if !wanted.contains(&(e.block.base(), e.occurrence)) {
                    continue;
                }
                fps.folds.push(FoldFingerprint {
                    fold_key: e.key().to_owned(),
                    base_hash: e.block.base_hash.clone(),
                    occurrence: e.occurrence,
                    kind: e.block.kind,
                    byte_range: e.bytes.clone(),
                });
            }
        }
        resolve_presentation(record, &fps)
    }
}

// Skip common leaves before constructing a red node. Containers still
// enter walk_cst_blocks, which descends into nested folds.
// Range iteration uses a single cursor even for a full-document edit.
fn addressable_roots(
    tree: &SyntaxTree,
    blocks: Range<usize>,
) -> impl Iterator<Item = RedNode> + '_ {
    tree.top_level_spans_from(blocks.start)
        .take(blocks.len())
        .enumerate()
        .filter(|(_, (kind, _))| {
            !matches!(
                kind,
                SyntaxKind::Paragraph
                    | SyntaxKind::BlankLines
                    | SyntaxKind::ThematicBreak
                    | SyntaxKind::Table
            )
        })
        .filter_map(move |(offset, _)| tree.top_level_block(blocks.start + offset))
}

fn sort_entries(entries: &mut [Entry]) {
    entries.sort_unstable_by(|a, b| {
        a.bytes
            .start
            .cmp(&b.bytes.start)
            .then_with(|| b.bytes.end.cmp(&a.bytes.end))
            .then_with(|| a.block.base().cmp(b.block.base()))
    });
}

#[cfg(test)]
#[path = "fingerprint_tests.rs"]
mod tests;
