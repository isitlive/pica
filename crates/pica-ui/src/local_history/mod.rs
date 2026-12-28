//! Human-centric Local History Timeline & Three-View Editorial Diff.
//!
//! Automatically captures deduplicated local snapshots on document open and
//! save (plus on-demand manual checkpoints), and lets writers compare any
//! snapshot against the live in-memory `Rope` using Pica's word/CJK-level
//! editorial diff engine (`Inline` / `Split` / `Snapshot`), with surgical
//! per-paragraph restore (`Restore Section`) and full-version restore
//! (`Restore Version`, 100% `Mod+Z` undoable via canonical `DocumentSession`
//! transactions).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use pica_buffer::{
    BufferOffset, SelectionSet, TextEdit, TextSource as _, Transaction, TransactionOrigin,
    UndoPolicy,
};
use pica_editor::DocumentSession;
use rune::{Color, Cursor, El, Icon, Key, KeyEvent, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::ScrollBar as _;
use serde::{Deserialize, Serialize};

use crate::agent_inline_review::diff_editorial_tokens;
use crate::diff_ui::{
    EditorialDiffStyle, editorial_inline_diff_el, editorial_split_diff_el, empty_virtual_row,
    hunk_header_bar, virtual_diff_list,
};
use crate::hash::{fnv1a_hex, fnv1a_u64};
use crate::i18n::{tr, tr_fmt};
use crate::theme::WorkbenchTheme;
use crate::ui_kit::{Tone, action_chip_tx, empty_state, icon_button_tx, sunken_card};

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Maximum snapshots kept per document path.
const MAX_SNAPSHOTS_PER_DOC: usize = 40;
/// Maximum persisted file size per snapshot (4 MiB) so huge files stay light.
pub(crate) const MAX_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;

/// Clean 16×16 clock/history stroke icon.
pub(crate) static ICON_HISTORY: Icon = Icon {
    name: "pica-history-clock",
    view: 16.0,
    body: r#"<path d="M3 8a5 5 0 1 0 1.46-3.54L3 6M3 3v3h3M8 5.2v3l2 1.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Why a local history snapshot was recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum HistoryReason {
    /// Initial baseline captured when the document was first opened in this session.
    Opened,
    /// Captured automatically when saving the document.
    Saved,
    /// Explicitly bookmarked by the writer (`Save Snapshot`).
    Manual,
    /// Safety backup automatically captured right before restoring an older version.
    BeforeRestore,
}

impl HistoryReason {
    fn label(self) -> String {
        match self {
            Self::Opened => tr("history.reason_opened"),
            Self::Saved => tr("history.reason_saved"),
            Self::Manual => tr("history.reason_manual"),
            Self::BeforeRestore => tr("history.reason_before_restore"),
        }
    }
}

/// One deduplicated immutable snapshot in a document's local history timeline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct HistorySnapshot {
    pub id: u64,
    pub created_at_secs: u64,
    pub reason: HistoryReason,
    pub content: String,
    pub char_count: usize,
}

/// Only the selected change can show its original text or Markdown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Detail {
    #[default]
    Revision,
    Original,
    Source,
}

/// Presentation style inside the Local History Diff stage.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum HistoryDiffMode {
    /// Unified word/CJK-level track-changes diff per changed paragraph.
    #[default]
    Inline,
    /// Two-column side-by-side (`Snapshot` vs `Current`) comparison.
    Split,
    /// Clean read-only view of the full snapshot content.
    Snapshot,
    /// Read-only rendering of this exact live revision.
    Current,
}

/// One changed paragraph-level hunk between a historical snapshot and live text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HistoryHunk {
    /// Byte range inside the **live** document to replace when restoring this hunk.
    pub live_range: Range<usize>,
    /// Historical paragraph text from the selected snapshot.
    pub before: String,
    /// Current live paragraph text.
    pub after: String,
    /// Several paragraphs need to be restored together.
    pub grouped: bool,
}

mod artifact_view;
mod preview;
mod review;
mod view;
pub(crate) use preview::{HistoryTarget, LocalHistoryUiState};
pub(crate) use view::local_history_overlay_view;

pub(crate) mod artifacts;
mod queue;
mod store;
mod worker;

pub(crate) use self::artifacts::{
    ArtifactAction, ArtifactCommand, ArtifactHistoryHost, HistorySourceTab,
};
#[cfg(test)]
pub(crate) use self::store::HistoryWorkerStats;
pub(crate) use self::store::LocalHistoryStore;
use self::store::{HistoryCommand, HistoryEntryMeta, HistoryIssue, HistoryUpdate, Preview};
/// Splits UTF-8 text into `(byte_range, text)` paragraph chunks preserving exact
/// byte offsets so restoring any hunk maps straight into the live `Rope`.
fn split_paragraphs_with_ranges(text: &str) -> Vec<(Range<usize>, &str)> {
    if text.is_empty() {
        return Vec::new();
    }
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut start = 0_usize;
    let mut i = 0_usize;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut j = i + 1;
            if j < bytes.len() && bytes[j] == b'\r' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'\n' {
                // Consume consecutive blank lines onto the end of the chunk so
                // exact round-trip slicing stays clean.
                while j < bytes.len() && (bytes[j] == b'\n' || bytes[j] == b'\r') {
                    j += 1;
                }
                // Cap paragraph bookkeeping for pathological tiny paragraphs.
                // The remaining bytes still form one exact, restorable range.
                if out.len() == 32_767 {
                    break;
                }
                out.push((start..j, &text[start..j]));
                start = j;
                i = j;
                continue;
            }
        }
        i += 1;
    }
    if start < bytes.len() {
        out.push((start..bytes.len(), &text[start..]));
    }
    out
}

/// Computes paragraph-aligned changed hunks between `snapshot` (`before`) and
/// `current` (`after`) via `similar`'s Myers algorithm, with exact byte ranges
/// inside `current` for surgical per-hunk restore.
#[must_use]
pub(crate) fn compute_history_hunks(snapshot: &str, current: &str) -> Vec<HistoryHunk> {
    if snapshot == current {
        return Vec::new();
    }
    let before_chunks = split_paragraphs_with_ranges(snapshot);
    let after_chunks = split_paragraphs_with_ranges(current);
    let before_texts: Vec<&str> = before_chunks.iter().map(|(_, s)| *s).collect();
    let after_texts: Vec<&str> = after_chunks.iter().map(|(_, s)| *s).collect();

    let mut hunks = Vec::new();
    let budget = std::time::Duration::from_millis(if snapshot.len() + current.len() <= 8192 {
        4
    } else {
        80
    });
    let deadline = std::time::Instant::now().checked_add(budget);
    for op in similar::capture_diff_slices_deadline(
        similar::Algorithm::Myers,
        &before_texts,
        &after_texts,
        deadline,
    ) {
        match op {
            similar::DiffOp::Equal { .. } => {}
            similar::DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => {
                let anchor = if new_index > 0 {
                    after_chunks[new_index - 1].0.end
                } else {
                    0
                };
                hunks.push(HistoryHunk {
                    grouped: old_len > 1,
                    live_range: anchor..anchor,
                    before: before_texts[old_index..old_index + old_len].concat(),
                    after: String::new(),
                });
            }
            similar::DiffOp::Insert {
                new_index, new_len, ..
            } => {
                let live_range =
                    after_chunks[new_index].0.start..after_chunks[new_index + new_len - 1].0.end;
                hunks.push(HistoryHunk {
                    live_range,
                    grouped: new_len > 1,
                    before: String::new(),
                    after: after_texts[new_index..new_index + new_len].concat(),
                });
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                if old_len == new_len {
                    // Adjacent edits are one Myers run, but each corresponding
                    // paragraph can be restored without its neighbors.
                    for n in 0..old_len {
                        let (range, after) = &after_chunks[new_index + n];
                        let before = before_texts[old_index + n];
                        if before != *after {
                            hunks.push(HistoryHunk {
                                live_range: range.clone(),
                                before: before.to_owned(),
                                after: (*after).to_owned(),
                                grouped: false,
                            });
                        }
                    }
                    continue;
                }
                let live_range =
                    after_chunks[new_index].0.start..after_chunks[new_index + new_len - 1].0.end;
                hunks.push(HistoryHunk {
                    live_range,
                    grouped: true,
                    before: before_texts[old_index..old_index + old_len].concat(),
                    after: after_texts[new_index..new_index + new_len].concat(),
                });
            }
        }
    }
    hunks
}

/// Builds a single undoable transaction restoring `replacement` into `live_range`
/// of `document` (for both per-hunk and full-document restore).
#[must_use]
pub(crate) fn build_restore_transaction(
    document: &DocumentSession,
    live_range: Range<usize>,
    replacement: &str,
) -> Option<Transaction> {
    let doc_len = document.text().end().get();
    if live_range.start > live_range.end || live_range.end > doc_len {
        return None;
    }
    let range = BufferOffset::new(live_range.start)..BufferOffset::new(live_range.end);
    if document.text().slice(range.clone()) == replacement {
        return None;
    }
    let caret = BufferOffset::new(live_range.start + replacement.len());
    Some(
        Transaction::new(vec![TextEdit::replace(range, replacement)])
            .with_origin(TransactionOrigin::User)
            .with_selection(SelectionSet::caret(caret))
            .with_undo_policy(UndoPolicy::Boundary),
    )
}

/// Commits a restore transaction on `document` through `pane_id`.
pub(crate) fn commit_restore(
    document: &mut DocumentSession,
    pane_id: Option<pica_editor::PaneId>,
    live_range: Range<usize>,
    replacement: &str,
) -> bool {
    let Some(tx) = build_restore_transaction(document, live_range, replacement) else {
        return false;
    };
    let rev = document.revision();
    let ok = document
        .commit(
            pane_id,
            &tx,
            Some(rev),
            crate::state::monotonic_now_timestamp(),
        )
        .is_ok();
    if ok {
        document.break_undo_step();
    }
    ok
}

/// Actions dispatched by the Local History Timeline modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HistoryAction {
    Close,
    SetSourceTab(HistorySourceTab),
    Select(u64),
    SetMode(HistoryDiffMode),
    Recheck(HistoryTarget),
    Inspect {
        target: HistoryTarget,
        hunk: usize,
        detail: Detail,
    },
    SaveManualSnapshot,
    Restore {
        target: HistoryTarget,
        hunk: Option<usize>,
    },
}

#[cfg(test)]
#[path = "../local_history_tests.rs"]
mod tests;
