//! W3C `TextQuoteSelector` and relocated [`AnchorMatch`] primitives used by
//! `.pica-meta` bookmarks to survive surrounding text edits cleanly.

use std::ops::Range;

use pica_buffer::{Bias, BufferOffset, Rope, TextSource as _};
use serde::{Deserialize, Serialize};

use crate::sidecar::relocate::{cap_prefix_chars, cap_suffix_chars};

pub use crate::sidecar::relocate::relocate_selector;

/// Maximum number of Unicode scalar characters stored in `prefix` / `suffix`.
pub const SELECTOR_CONTEXT_CHARS: usize = 32;

/// W3C Web Annotation `TextQuoteSelector` anchoring a sidecar record to exact
/// quoted text plus up to 32 characters of surrounding context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextQuoteSelector {
    /// Exact quoted text originally selected.
    pub exact: String,
    /// Up to [`SELECTOR_CONTEXT_CHARS`] characters immediately before `exact`.
    #[serde(default)]
    pub prefix: String,
    /// Up to [`SELECTOR_CONTEXT_CHARS`] characters immediately after `exact`.
    #[serde(default)]
    pub suffix: String,
    /// Optional structural CST block path hint (e.g. `"heading:Intro/p[0]"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_path: Option<String>,
}

impl TextQuoteSelector {
    /// Captures a `TextQuoteSelector` from UTF-8 byte `range` in `doc_text`.
    ///
    /// Returns `None` when `range` is empty, out of bounds, or not on UTF-8
    /// character boundaries.
    #[must_use]
    pub fn from_range(
        doc_text: &str,
        range: Range<usize>,
        block_path: Option<String>,
    ) -> Option<Self> {
        if range.is_empty()
            || range.start > range.end
            || range.end > doc_text.len()
            || !doc_text.is_char_boundary(range.start)
            || !doc_text.is_char_boundary(range.end)
        {
            return None;
        }
        let exact = doc_text.get(range.start..range.end)?.to_owned();
        let before = doc_text.get(..range.start)?;
        let after = doc_text.get(range.end..)?;
        Some(Self {
            exact,
            prefix: cap_prefix_chars(before, SELECTOR_CONTEXT_CHARS),
            suffix: cap_suffix_chars(after, SELECTOR_CONTEXT_CHARS),
            block_path,
        })
    }

    /// Captures the selected text and at most 32 Unicode scalars of context on
    /// either side. Reads only that part of the editor's rope.
    #[must_use]
    pub fn from_rope(
        text: &Rope,
        range: Range<BufferOffset>,
        block_path: Option<String>,
    ) -> Option<Self> {
        if range.is_empty() {
            return None;
        }
        text.check_range(&range).ok()?;
        const LOOKAROUND: usize = 4 * SELECTOR_CONTEXT_CHARS;
        let start = text.clip_offset(
            BufferOffset::new(range.start.get().saturating_sub(LOOKAROUND)),
            Bias::Left,
        );
        let end = text.clip_offset(
            BufferOffset::new(range.end.get().saturating_add(LOOKAROUND).min(text.len())),
            Bias::Right,
        );
        Some(Self {
            prefix: cap_prefix_chars(&text.slice(start..range.start), SELECTOR_CONTEXT_CHARS),
            suffix: cap_suffix_chars(&text.slice(range.end..end), SELECTOR_CONTEXT_CHARS),
            exact: text.slice(range).into_owned(),
            block_path,
        })
    }

    /// Returns a copy with `prefix` and `suffix` strictly capped at
    /// [`SELECTOR_CONTEXT_CHARS`] Unicode scalar characters.
    #[must_use]
    pub fn normalized(&self) -> Self {
        Self {
            exact: self.exact.clone(),
            prefix: cap_prefix_chars(&self.prefix, SELECTOR_CONTEXT_CHARS),
            suffix: cap_suffix_chars(&self.suffix, SELECTOR_CONTEXT_CHARS),
            block_path: self.block_path.clone(),
        }
    }
}

/// Result of relocating a [`TextQuoteSelector`] against current document text.
#[derive(Clone, Debug, PartialEq)]
pub enum AnchorMatch {
    /// Exact byte match of `selector.exact` found (disambiguated by context).
    Exact {
        /// UTF-8 byte range inside the document.
        range: Range<usize>,
    },
    /// Approximate match found after minor edits or text shifts.
    Fuzzy {
        /// UTF-8 byte range inside the document.
        range: Range<usize>,
        /// Confidence score in `0.0..=1.0`.
        score: f32,
    },
    /// Quote could not be confidently relocated.
    Orphaned,
}

impl AnchorMatch {
    /// Returns the relocated UTF-8 byte range when anchored (`Exact` or `Fuzzy`).
    #[must_use]
    pub fn range(&self) -> Option<Range<usize>> {
        match self {
            Self::Exact { range } | Self::Fuzzy { range, .. } => Some(range.clone()),
            Self::Orphaned => None,
        }
    }
}
