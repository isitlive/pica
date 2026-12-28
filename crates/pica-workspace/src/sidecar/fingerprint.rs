//! Deterministic CST block fingerprints for fingerprint-guarded presentation
//! sidecars, built directly over `pica-markdown`'s lossless Green/Red CST.

use crate::sidecar::hlc::{fnv1a_64_hex, sha1_hex};
use crate::sidecar::{
    DocumentPresentationRecord, ResolvedDocumentPresentation, resolve_presentation,
};
use pica_buffer::TextSource;
use pica_markdown::cst::{
    child_of_kind, code_block_text, fenced_code_language, first_token, normalize_newlines,
    table_delimiters, text_without_prefixes,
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
enum Block {
    Table(String, usize, Vec<String>),
    Fold(FoldBlockKind, String),
}
impl Block {
    fn base(&self) -> &str {
        match self {
            Self::Table(hash, ..) | Self::Fold(_, hash) => hash,
        }
    }
}

/// Deterministic fingerprint for one GFM pipe table in a Markdown document.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableFingerprint {
    /// Stable occurrence-indexed key: `tbl:<fnv1a-16hex>#<occurrence>`.
    pub table_key: String,
    /// Base structural hash before the `#<occurrence>` suffix.
    pub base_hash: String,
    /// Zero-based occurrence index when identical tables appear in one document.
    pub occurrence: usize,
    /// Number of columns declared by the table header/delimiter row.
    pub column_count: usize,
    /// Normalized header cell labels in column order.
    pub headers: Vec<String>,
    /// UTF-8 byte range (`start..end`) of the `SyntaxKind::Table` node.
    pub byte_range: Range<usize>,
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
    /// Every GFM pipe table in document order.
    pub tables: Vec<TableFingerprint>,
    /// Every foldable/wrappable block in document order.
    pub folds: Vec<FoldFingerprint>,
}

impl DocumentFingerprints {
    /// Looks up a table fingerprint by its `table_key`.
    #[must_use]
    pub fn table_by_key(&self, table_key: &str) -> Option<&TableFingerprint> {
        self.tables.iter().find(|t| t.table_key == table_key)
    }

    /// Looks up a fold fingerprint by its `fold_key`.
    #[must_use]
    pub fn fold_by_key(&self, fold_key: &str) -> Option<&FoldFingerprint> {
        self.folds.iter().find(|f| f.fold_key == fold_key)
    }
}

/// Parses `source` using Pica's single `pica-markdown` CST parser
/// ([`SyntaxTree::parse`] with [`DialectFlags::pica`]) and computes all table
/// and fold block fingerprints.
#[must_use]
pub fn compute_document_fingerprints(source: &str) -> DocumentFingerprints {
    let tree = SyntaxTree::parse(source, DialectFlags::pica());
    compute_document_fingerprints_from_tree(&tree, source)
}

/// Computes all table and fold block fingerprints from an existing
/// [`SyntaxTree`] using Pica's built-in custom block presets (`:::fold` and
/// `:::card`).
#[must_use]
pub fn compute_document_fingerprints_from_tree(
    tree: &SyntaxTree,
    source: &str,
) -> DocumentFingerprints {
    let default_rules = default_fold_custom_rules();
    compute_document_fingerprints_with_rules(tree, source, Some(&default_rules))
}

/// Computes all table and fold block fingerprints from an existing
/// [`SyntaxTree`] and optional workspace [`CompiledSyntaxRules`].
#[must_use]
pub fn compute_document_fingerprints_with_rules(
    tree: &SyntaxTree,
    source: &str,
    custom_rules: Option<&CompiledSyntaxRules>,
) -> DocumentFingerprints {
    let mut raw_tables: Vec<(String, usize, Vec<String>, Range<usize>)> = Vec::new();
    let mut raw_folds: Vec<(FoldBlockKind, String, Range<usize>)> = Vec::new();

    let mut collect = |block, range| match block {
        Block::Table(base, count, headers) => raw_tables.push((base, count, headers, range)),
        Block::Fold(kind, base) => raw_folds.push((kind, base, range)),
    };
    walk_cst_blocks(tree.root().child_nodes(), source, &mut collect);
    visit_custom(tree, source, custom_rules, &mut collect);

    // Sort in deterministic document order before assigning `#n` occurrence indices.
    raw_tables.sort_by(|a, b| {
        a.3.start
            .cmp(&b.3.start)
            .then_with(|| a.3.end.cmp(&b.3.end))
    });
    raw_folds.sort_by(|a, b| {
        a.2.start
            .cmp(&b.2.start)
            .then_with(|| b.2.end.cmp(&a.2.end))
            .then_with(|| a.0.as_tag().cmp(b.0.as_tag()))
    });

    let mut table_counts: HashMap<String, usize> = HashMap::new();
    let tables = raw_tables
        .into_iter()
        .map(|(base_hash, column_count, headers, byte_range)| {
            let entry = table_counts.entry(base_hash.clone()).or_insert(0);
            let occurrence = *entry;
            *entry += 1;
            let table_key = format!("{base_hash}#{occurrence}");
            TableFingerprint {
                table_key,
                base_hash,
                occurrence,
                column_count,
                headers,
                byte_range,
            }
        })
        .collect();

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

    DocumentFingerprints { tables, folds }
}

fn default_fold_custom_rules() -> CompiledSyntaxRules {
    let ruleset = CustomSyntaxRuleSet {
        inline: Vec::new(),
        block: vec![
            CustomBlockRule::preset_fold(),
            CustomBlockRule::builtin_proof(),
            CustomBlockRule::preset_card(),
        ],
    };
    CompiledSyntaxRules::compile(&ruleset)
}

fn visit_custom(
    tree: &SyntaxTree,
    source: &(impl TextSource + ?Sized),
    custom_rules: Option<&CompiledSyntaxRules>,
    visit: &mut impl FnMut(Block, Range<usize>),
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
            visit(Block::Fold(kind, base_hash), matched.byte_range);
        }
    }
}

fn walk_cst_blocks(
    mut roots: impl Iterator<Item = RedNode>,
    source: &(impl TextSource + ?Sized),
    visit: &mut impl FnMut(Block, Range<usize>),
) {
    let mut stack = Vec::new();
    while let Some(node) = stack.pop().or_else(|| roots.next()) {
        let range = node.range();
        let byte_range = range.start.get()..range.end.get();
        match node.kind() {
            SyntaxKind::Table => {
                let (base_hash, column_count, headers) = fingerprint_table_node(&node, source);
                visit(Block::Table(base_hash, column_count, headers), byte_range);
                continue;
            }
            SyntaxKind::FencedCodeBlock => {
                let lang = fenced_code_language(source, &node)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let body = code_block_text(source, &node);
                let base_hash = fold_hash(FoldBlockKind::FencedCode, &lang, &body);
                visit(
                    Block::Fold(FoldBlockKind::FencedCode, base_hash),
                    byte_range,
                );
                continue;
            }
            SyntaxKind::IndentedCodeBlock => {
                let body = code_block_text(source, &node);
                let base_hash = fold_hash(FoldBlockKind::IndentedCode, "", &body);
                visit(
                    Block::Fold(FoldBlockKind::IndentedCode, base_hash),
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
                let normalized = normalize_cell_text(&cleaned);
                let level_tag = format!("h{level}");
                let base_hash = fold_hash(FoldBlockKind::HeadingSection, &level_tag, &normalized);
                visit(
                    Block::Fold(FoldBlockKind::HeadingSection, base_hash),
                    byte_range,
                );
                continue;
            }
            SyntaxKind::Callout => {
                let raw = normalize_newlines(&text_without_prefixes(source, &node));
                let trimmed = raw.trim_end_matches('\n');
                let base_hash = fold_hash(FoldBlockKind::Callout, "", trimmed);
                visit(Block::Fold(FoldBlockKind::Callout, base_hash), byte_range);
                // Continue descending so nested code blocks/tables inside a callout also get fingerprinted.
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

fn fingerprint_table_node(
    node: &RedNode,
    source: &(impl TextSource + ?Sized),
) -> (String, usize, Vec<String>) {
    let headers: Vec<String> = child_of_kind(node, SyntaxKind::TableHeaderRow)
        .map(|row| {
            row.child_nodes()
                .filter(|child| child.kind() == SyntaxKind::TableCell)
                .map(|cell| normalize_cell_text(&text_without_prefixes(source, &cell)))
                .collect()
        })
        .unwrap_or_default();

    let delimiter_cols = child_of_kind(node, SyntaxKind::TableDelimiterRow)
        .map_or(0, |row| table_delimiters(&row).count());
    let column_count = headers.len().max(delimiter_cols);

    let mut payload = String::from("pica-table-v1\0");
    use std::fmt::Write as _;
    let _ = write!(&mut payload, "{column_count}\0");
    for cell in &headers {
        let _ = write!(&mut payload, "{}:{cell}\0", cell.len());
    }
    let base_hash = format!("tbl:{}", fnv1a_64_hex(payload.as_bytes()));
    (base_hash, column_count, headers)
}

fn normalize_cell_text(raw: &str) -> String {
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
    block: Arc<Block>,
    occurrence: usize,
    key: OnceLock<Box<str>>,
}

impl Entry {
    fn new(block: Block, bytes: Range<usize>) -> Self {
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
            &*self.block,
            Block::Fold(
                FoldBlockKind::CustomCard | FoldBlockKind::CustomFold | FoldBlockKind::CustomBlock,
                _
            )
        )
    }
}

/// Matching table and fold keys for a single document. Keeps no document text
/// or tree. It can be updated across a bounded sequence of incremental edits.
#[derive(Clone, Debug, Default)]
pub struct PresentationIndex {
    tree: Option<SyntaxId>,
    len: usize,
    entries: Vec<Entry>,
    has_custom: bool,
}

impl PresentationIndex {
    /// Updates the built-in fold and table index. Unrelated trees, or edits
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
                addressable_roots(tree, change.new),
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
            // A custom fence may contain any number of top-level blocks. A
            // change to either delimiter can affect both sides of the splice.
            let has_custom = self.refresh_custom(tree, source);
            if renumber || has_custom {
                self.renumber();
            }
        } else {
            self.entries.clear();
            self.has_custom = false;
            walk_cst_blocks(
                addressable_roots(tree, 0..tree.top_level_count()),
                source,
                &mut |block, bytes| {
                    self.entries.push(Entry::new(block, bytes));
                },
            );
            self.refresh_custom(tree, source);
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
            Some(&default_fold_custom_rules()),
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
        let mut seen: HashMap<String, (Arc<Block>, usize)> = HashMap::new();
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

    /// Returns the table key for a rendered table or a range inside it.
    #[must_use]
    pub fn table_key(&self, bytes: Range<usize>) -> Option<&str> {
        self.lookup(bytes, |b| matches!(b, Block::Table(..)))
    }

    /// Returns the key of the requested kind at a rendered source range.
    #[must_use]
    pub fn fold_key(&self, bytes: Range<usize>, kinds: &[FoldBlockKind]) -> Option<&str> {
        self.lookup(
            bytes,
            |b| matches!(b, Block::Fold(kind, _) if kinds.contains(kind)),
        )
    }

    fn lookup(&self, bytes: Range<usize>, matches: impl Fn(&Block) -> bool) -> Option<&str> {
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

    /// Resolves only stored keys. Unseen tables need neither a formatted
    /// occurrence key nor a copy of their normalized headers.
    #[must_use]
    pub fn resolve(&self, record: &DocumentPresentationRecord) -> ResolvedDocumentPresentation {
        let wanted: HashSet<_> = record
            .tables
            .keys()
            .chain(record.blocks.keys())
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
                match &*e.block {
                    Block::Table(base_hash, column_count, headers) => {
                        fps.tables.push(TableFingerprint {
                            table_key: e.key().to_owned(),
                            base_hash: base_hash.clone(),
                            occurrence: e.occurrence,
                            column_count: *column_count,
                            headers: headers.clone(),
                            byte_range: e.bytes.clone(),
                        })
                    }
                    Block::Fold(kind, base_hash) => fps.folds.push(FoldFingerprint {
                        fold_key: e.key().to_owned(),
                        base_hash: base_hash.clone(),
                        occurrence: e.occurrence,
                        kind: *kind,
                        byte_range: e.bytes.clone(),
                    }),
                }
            }
        }
        resolve_presentation(record, &fps)
    }
}

// Skip common leaves before constructing a red node. Containers still
// enter walk_cst_blocks, which descends into nested tables and folds.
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
                SyntaxKind::Paragraph | SyntaxKind::BlankLines | SyntaxKind::ThematicBreak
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
