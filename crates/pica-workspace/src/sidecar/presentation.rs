//! Display-only block presentation and bookmark sidecar overlays stored in
//! 64-shard `.pica-meta/<device-id>/<00..3f>.json` files and guarded by CST
//! fingerprints.

use std::collections::{BTreeMap, BTreeSet};

use pica_buffer::{BufferOffset, Rope, TextSource as _};
use serde::{Deserialize, Serialize};

use crate::sidecar::fingerprint::{DocumentFingerprints, FoldFingerprint};
use crate::sidecar::hlc::LwwEntry;
use crate::sidecar::relocate::{contextual_match, relocate_after_context_miss};
use crate::sidecar::selector::{AnchorMatch, TextQuoteSelector};

/// Schema version for `.pica-meta/<device-id>/<00..3f>.json` shard files.
pub const META_SHARD_VERSION: u32 = 1;

/// Display-only presentation overlay for one foldable/wrappable block.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockPresentation {
    /// Whether long lines in a code block soft-wrap (`None` = default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_wrap: Option<bool>,
    /// Whether the block is folded/collapsed (`None` = default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folded: Option<bool>,
}

impl BlockPresentation {
    /// Returns `true` when neither `code_wrap` nor `folded` is overridden.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.code_wrap.is_none() && self.folded.is_none()
    }
}

/// Display-only per-line reading bookmark stored in `.pica-meta` sidecars
/// without modifying a single byte of the `.md` document.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookmarkRecord {
    /// Stable bookmark identifier (`bm-<hex>`).
    pub id: String,
    /// 1-based line number when last anchored.
    pub line: usize,
    /// Short human-readable snippet or heading preview for the line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    /// Optional W3C `TextQuoteSelector` enabling drift relocation across edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<TextQuoteSelector>,
    /// Creation/update timestamp in Unix epoch milliseconds.
    #[serde(default)]
    pub created_at_ms: u64,
}

/// Live relocated bookmark anchored to its current 1-based line and UTF-8 byte
/// offset inside the active buffer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBookmark {
    /// Underlying persisted or ephemeral bookmark record.
    pub record: BookmarkRecord,
    /// Current 1-based line number after drift relocation.
    pub line: usize,
    /// UTF-8 byte offset of the start of `line` (or matched quote start).
    pub byte_offset: usize,
}

/// Captures a drift-resilient [`BookmarkRecord`] for 1-based `line` in `source`.
#[must_use]
pub fn build_line_bookmark_record(
    id: String,
    line: usize,
    source: &Rope,
    created_at_ms: u64,
) -> BookmarkRecord {
    let total_lines = source.line_count().max(1);
    let clamped_line = line.clamp(1, total_lines);
    let row_idx = clamped_line - 1;
    let line_range = u32::try_from(row_idx)
        .ok()
        .and_then(|r| source.line_range(r))
        .unwrap_or(BufferOffset::ZERO..BufferOffset::ZERO);
    let raw_line = source.slice(line_range.clone()).into_owned();
    let trimmed = raw_line.trim();
    let cleaned = trimmed
        .trim_start_matches(['#', '>', '-', '*', '+', ' '])
        .trim();
    let label = if !cleaned.is_empty() {
        truncate_bookmark_label(cleaned, 56)
    } else if !trimmed.is_empty() {
        truncate_bookmark_label(trimmed, 56)
    } else {
        nearest_preceding_heading(source, row_idx)
            .map(|h| truncate_bookmark_label(&h, 56))
            .unwrap_or_default()
    };
    let selector = (!trimmed.is_empty())
        .then(|| {
            let lead = raw_line.len() - raw_line.trim_start().len();
            let trail = raw_line.len() - raw_line.trim_end().len();
            let sel_start = BufferOffset::new(line_range.start.get().saturating_add(lead));
            let sel_end = BufferOffset::new(
                line_range
                    .end
                    .get()
                    .saturating_sub(trail)
                    .max(sel_start.get()),
            );
            TextQuoteSelector::from_rope(source, sel_start..sel_end, None)
        })
        .flatten();
    BookmarkRecord {
        id,
        line: clamped_line,
        label,
        selector,
        created_at_ms,
    }
}

/// Resolves and drift-relocates all `records` against `source`, returning them
/// sorted by `(line, id)`.
#[must_use]
pub fn resolve_bookmarks(records: &[BookmarkRecord], source: &Rope) -> Vec<ResolvedBookmark> {
    if records.is_empty() {
        return Vec::new();
    }
    let total_lines = source.line_count().max(1);
    let mut full_text: Option<String> = None;
    let mut out: Vec<ResolvedBookmark> = Vec::with_capacity(records.len());
    for rec in records {
        let relocated = rec.selector.as_ref().and_then(|sel| {
            if sel.exact.is_empty() || source.is_empty() {
                return None;
            }
            let matched = if let Some(range) = contextual_match(source, sel) {
                AnchorMatch::Exact { range }
            } else {
                let full = full_text.get_or_insert_with(|| source.to_string());
                relocate_after_context_miss(full, sel)
            };
            match matched {
                AnchorMatch::Exact { range } | AnchorMatch::Fuzzy { range, .. } => {
                    let off = BufferOffset::new(range.start.min(source.len()));
                    let line = source.offset_to_point(off).row as usize + 1;
                    let line_start = u32::try_from(line - 1)
                        .ok()
                        .and_then(|r| source.line_range(r))
                        .map_or(off.get(), |r| r.start.get());
                    Some((line, line_start))
                }
                AnchorMatch::Orphaned => None,
            }
        });
        let (line, byte_offset) = relocated.unwrap_or_else(|| {
            let clamped = rec.line.clamp(1, total_lines);
            let off = u32::try_from(clamped - 1)
                .ok()
                .and_then(|r| source.line_range(r))
                .map_or(0, |r| r.start.get());
            (clamped, off)
        });
        out.push(ResolvedBookmark {
            record: rec.clone(),
            line,
            byte_offset,
        });
    }
    out.sort_by(|a, b| {
        a.line
            .cmp(&b.line)
            .then_with(|| a.record.id.cmp(&b.record.id))
    });
    out
}

fn truncate_bookmark_label(input: &str, max_chars: usize) -> String {
    let mut chars = input.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}

fn nearest_preceding_heading(source: &Rope, row_idx: usize) -> Option<String> {
    for r in (0..row_idx).rev().take(200) {
        let Some(range) = u32::try_from(r).ok().and_then(|row| source.line_range(row)) else {
            continue;
        };
        let line = source.slice(range);
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') {
            let title = trimmed.trim_start_matches('#').trim();
            if !title.is_empty() {
                return Some(title.to_owned());
            }
        }
    }
    None
}

/// Per-document HLC/LWW presentation overlays stored inside a `.pica-meta` shard.
///
/// Legacy shard files that still contain a `"tables"` field deserialize cleanly
/// because unknown JSON fields are ignored; tables use stateless adaptive layout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentPresentationRecord {
    /// Block overlays keyed by deterministic [`FoldFingerprint::fold_key`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub blocks: BTreeMap<String, LwwEntry<BlockPresentation>>,
    /// Per-line reading bookmarks keyed by [`BookmarkRecord::id`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bookmarks: BTreeMap<String, LwwEntry<BookmarkRecord>>,
}

impl DocumentPresentationRecord {
    /// Returns `true` when neither live nor tombstoned entries are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty() && self.bookmarks.is_empty()
    }

    /// Deterministically merges `other` into `self` using per-key HLC LWW rules.
    pub fn merge_in_place(&mut self, other: Self) {
        for (key, entry) in other.blocks {
            self.blocks
                .entry(key)
                .and_modify(|existing| existing.merge_in_place(entry.clone()))
                .or_insert(entry);
        }
        for (key, entry) in other.bookmarks {
            self.bookmarks
                .entry(key)
                .and_modify(|existing| existing.merge_in_place(entry.clone()))
                .or_insert(entry);
        }
    }

    /// Returns a merged copy of `self` and `other`.
    #[must_use]
    pub fn merge(mut self, other: Self) -> Self {
        self.merge_in_place(other);
        self
    }

    /// Returns the live [`BlockPresentation`] for `fold_key`, if any.
    #[must_use]
    pub fn live_block(&self, fold_key: &str) -> Option<&BlockPresentation> {
        self.blocks.get(fold_key).and_then(LwwEntry::as_live)
    }

    /// Returns all live [`BookmarkRecord`]s sorted by `(line, id)`.
    #[must_use]
    pub fn live_bookmarks(&self) -> Vec<BookmarkRecord> {
        let mut out: Vec<BookmarkRecord> = self
            .bookmarks
            .values()
            .filter_map(LwwEntry::as_live)
            .cloned()
            .collect();
        out.sort_by(|a, b| a.line.cmp(&b.line).then_with(|| a.id.cmp(&b.id)));
        out
    }
}

/// On-disk JSON format for one `.pica-meta/<device-id>/<00..3f>.json` shard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MetaShardFile {
    /// Schema version (currently [`META_SHARD_VERSION`]).
    #[serde(default = "default_meta_version")]
    pub version: u32,
    /// Device identifier that owns writes to this shard file.
    pub device_id: String,
    /// Per-document presentation records keyed by normalized workspace-relative path.
    #[serde(default)]
    pub documents: BTreeMap<String, DocumentPresentationRecord>,
}

const fn default_meta_version() -> u32 {
    META_SHARD_VERSION
}

impl MetaShardFile {
    /// Creates an empty shard owned by `device_id`.
    #[must_use]
    pub fn new(device_id: impl Into<String>) -> Self {
        Self {
            version: META_SHARD_VERSION,
            device_id: device_id.into(),
            documents: BTreeMap::new(),
        }
    }
}

/// One matched foldable/wrappable block fingerprint paired with its overlay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedBlockPresentation {
    /// Current CST fingerprint of the block in the document.
    pub fingerprint: FoldFingerprint,
    /// Matched presentation overlay.
    pub presentation: BlockPresentation,
}

/// Fingerprint-guarded presentation resolution result for one document.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedDocumentPresentation {
    /// Blocks with matched overlays in document order.
    pub blocks: Vec<ResolvedBlockPresentation>,
    /// Stored live `fold_key`s that no longer match any block in the document.
    pub stale_fold_keys: Vec<String>,
}

impl ResolvedDocumentPresentation {
    /// Looks up a resolved block overlay by `fold_key`.
    #[must_use]
    pub fn block(&self, fold_key: &str) -> Option<&ResolvedBlockPresentation> {
        self.blocks
            .iter()
            .find(|item| item.fingerprint.fold_key == fold_key)
    }

    /// Returns `true` when any stale fold keys were detected.
    #[must_use]
    pub fn has_stale_keys(&self) -> bool {
        !self.stale_fold_keys.is_empty()
    }
}

/// Summary returned after pruning stale fold overlays from a document's sidecar.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneStalePresentationReport {
    /// Tombstoned stale `fold_key`s.
    pub pruned_fold_keys: Vec<String>,
}

impl PruneStalePresentationReport {
    /// Returns `true` when no stale keys needed pruning.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pruned_fold_keys.is_empty()
    }
}

/// Resolves `record` against the document's live CST `fingerprints`.
///
/// Only exact fingerprint matches are returned; edited foldable blocks
/// automatically fall back to defaults and their old keys are reported in
/// [`ResolvedDocumentPresentation::stale_fold_keys`].
#[must_use]
pub fn resolve_presentation(
    record: &DocumentPresentationRecord,
    fingerprints: &DocumentFingerprints,
) -> ResolvedDocumentPresentation {
    let live_fold_keys: BTreeSet<&str> = fingerprints
        .folds
        .iter()
        .map(|fp| fp.fold_key.as_str())
        .collect();

    let mut blocks = Vec::new();
    for fp in &fingerprints.folds {
        if let Some(pres) = record.live_block(&fp.fold_key)
            && !pres.is_empty()
        {
            blocks.push(ResolvedBlockPresentation {
                fingerprint: fp.clone(),
                presentation: pres.clone(),
            });
        }
    }

    let stale_fold_keys = record
        .blocks
        .iter()
        .filter(|(key, entry)| !entry.is_deleted() && !live_fold_keys.contains(key.as_str()))
        .map(|(key, _)| key.clone())
        .collect();

    ResolvedDocumentPresentation {
        blocks,
        stale_fold_keys,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::sidecar::fingerprint::compute_document_fingerprints;
    use crate::sidecar::hlc::HlcStamp;

    #[test]
    fn resolves_matched_blocks_and_ignores_legacy_tables_json_field() {
        let original = "```rust\nfn demo() {}\n```\n";
        let fp_orig = compute_document_fingerprints(original);
        let key = fp_orig.folds[0].fold_key.clone();

        // Legacy shard JSON containing a `"tables"` section deserializes cleanly.
        let legacy_json = format!(
            r#"{{
                "tables": {{
                    "tbl:deadbeef#0": {{
                        "stamp": {{ "hlc_ms": 100, "counter": 0, "device_id": "dev-a" }},
                        "value": {{ "widths": [180.0, null], "nowrap": [true, false], "merges": [] }}
                    }}
                }},
                "blocks": {{
                    "{key}": {{
                        "stamp": {{ "hlc_ms": 100, "counter": 0, "device_id": "dev-a" }},
                        "value": {{ "code_wrap": true, "folded": false }}
                    }}
                }}
            }}"#
        );
        let rec: DocumentPresentationRecord =
            serde_json::from_str(&legacy_json).expect("legacy sidecar json loads");
        let matched = resolve_presentation(&rec, &fp_orig);
        assert_eq!(matched.blocks.len(), 1);
        assert_eq!(matched.blocks[0].presentation.code_wrap, Some(true));
        assert!(!matched.has_stale_keys());

        let altered = "```rust\nfn renamed() {}\n```\n";
        let fp_altered = compute_document_fingerprints(altered);
        let fallback = resolve_presentation(&rec, &fp_altered);
        assert!(fallback.blocks.is_empty());
        assert_eq!(fallback.stale_fold_keys, vec![key]);
        let _ = HlcStamp::new(100, 0, "dev-a");
    }
}
