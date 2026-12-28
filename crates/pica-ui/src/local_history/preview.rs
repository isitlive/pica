//! A preview belongs to one active document revision and one history version.
//! Only small comparisons are prepared immediately. Large comparisons run on
//! the Rune worker pool and visible rows never own an entire document.

use super::*;
use crate::async_slot::{TaskSlot, lock_mutex};
use pica_buffer::{Revision, Rope};
use pica_workspace::DocumentId;

const SYNC_BYTES: usize = 8 * 1024;
use crate::preview_text::chunks;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct HistoryTarget {
    pub document: DocumentId,
    pub revision: Revision,
    pub snapshot: u64,
}

pub(super) struct Piece {
    pub(super) hunk: usize,
    pub(super) before: Range<usize>,
    pub(super) after: Range<usize>,
    pub(super) first: bool,
}

pub(super) enum Row {
    Context { source: Range<usize>, whole: bool },
    Change(usize),
}

/// A blank line inside a fence or formula does not start a new Markdown
/// document. Use Pica's parser for candidate notes, without changing the
/// exact byte ranges (and undo scope) of the existing history algorithm.
#[derive(Default)]
struct Blocks(Vec<Range<usize>>);

impl Blocks {
    fn parse(s: &str) -> Self {
        use pica_markdown::{DialectFlags, SyntaxKind, SyntaxTree};
        if !["~~~", "```", "$$", "\\[", "\n    ", "\n\t"]
            .iter()
            .any(|marker| s.contains(marker))
            && !s.starts_with("---")
            && !s.starts_with("+++")
        {
            return Self::default();
        }
        if s.len() > MAX_SNAPSHOT_BYTES {
            return Self(std::iter::once(0..s.len()).collect());
        }
        let tree = SyntaxTree::parse(&Rope::from(s), DialectFlags::pica());
        Self(
            tree.top_level_spans_from(0)
                .filter_map(|(kind, r)| {
                    matches!(
                        kind,
                        SyntaxKind::FencedCodeBlock
                            | SyntaxKind::IndentedCodeBlock
                            | SyntaxKind::MathBlock
                            | SyntaxKind::Frontmatter
                            | SyntaxKind::List
                            | SyntaxKind::BlockQuote
                    )
                    .then_some(r.start.get()..r.end.get())
                })
                .collect(),
        )
    }

    fn whole(&self, start: usize, len: usize) -> bool {
        [start, start + len].into_iter().all(|offset| {
            let i = self.0.partition_point(|r| r.end <= offset);
            self.0.get(i).is_none_or(|r| offset <= r.start)
        })
    }
}

fn context(
    rows: &mut Vec<Row>,
    source: &str,
    range: Range<usize>,
    live: usize,
    blocks: &[Blocks; 2],
) {
    for (paragraph, text) in split_paragraphs_with_ranges(&source[range.clone()]) {
        let base = range.start + paragraph.start;
        let parts = chunks(text);
        let whole = parts.len() == 1
            && blocks[0].whole(base, text.len())
            && blocks[1].whole(live + paragraph.start, text.len());
        rows.extend(parts.into_iter().map(|part| Row::Context {
            source: base + part.start..base + part.end,
            whole,
        }));
    }
}

pub(crate) struct Prepared {
    pub(crate) target: HistoryTarget,
    pub(crate) snapshot: Arc<HistorySnapshot>,
    pub(crate) hunks: Vec<HistoryHunk>,
    pub(super) chunks: Vec<Range<usize>>,
    pub(super) pieces: Vec<Piece>,
    pub(super) renderable: Vec<bool>,
    pub(super) rows: Vec<Row>,
    pub(crate) starts: Vec<usize>,
    pub(super) live_len: usize,
    pub(super) live_hash: u64,
}

impl Prepared {
    fn build(target: HistoryTarget, snapshot: Arc<HistorySnapshot>, live: &Rope) -> Self {
        let source = &snapshot.content;
        let (live_hash, hunks, after_blocks) = if matches_rope(source, live) {
            (fnv1a_u64(source.as_bytes()), Vec::new(), Blocks::default())
        } else {
            let current = live.to_string();
            (
                fnv1a_u64(current.as_bytes()),
                compute_history_hunks(source, &current),
                Blocks::parse(&current),
            )
        };
        let blocks = [Blocks::parse(source), after_blocks];
        let mut renderable = Vec::with_capacity(hunks.len());
        let mut pieces = Vec::new();
        let mut rows = Vec::new();
        let mut starts = Vec::with_capacity(hunks.len());
        let (mut old, mut new) = (0, 0);
        for (index, hunk) in hunks.iter().enumerate() {
            // Equal bytes between two hunks belong to both texts. Store
            // their snapshot offsets once, never another copy of the note.
            let end = old + (hunk.live_range.start - new);
            context(&mut rows, source, old..end, new, &blocks);
            renderable.push(
                blocks[0].whole(end, hunk.before.len())
                    && blocks[1].whole(hunk.live_range.start, hunk.after.len()),
            );
            old = end + hunk.before.len();
            new = hunk.live_range.end;
            starts.push(rows.len());
            let before = chunks(&hunk.before);
            let after = chunks(&hunk.after);
            for part in 0..before.len().max(after.len()) {
                rows.push(Row::Change(pieces.len()));
                pieces.push(Piece {
                    hunk: index,
                    before: before.get(part).cloned().unwrap_or_default(),
                    after: after.get(part).cloned().unwrap_or_default(),
                    first: part == 0,
                });
            }
        }
        context(&mut rows, source, old..source.len(), new, &blocks);
        let chunks = chunks(source);
        Self {
            target,
            snapshot,
            hunks,
            pieces,
            renderable,
            rows,
            starts,
            chunks,
            live_len: live.len(),
            live_hash,
        }
    }
}

pub(super) fn matches_rope(mut text: &str, live: &Rope) -> bool {
    text.len() == live.len()
        && live.chunks().all(|part| {
            let Some(rem) = text.strip_prefix(part) else {
                return false;
            };
            text = rem;
            true
        })
}

#[derive(Default)]
pub(crate) struct LocalHistoryUiState {
    pub open: bool,
    pub source_tab: HistorySourceTab,
    pub selected_id: Option<u64>,
    pub diff_mode: HistoryDiffMode,
    pub focused: usize,
    pub detail: Detail,
    document: Option<DocumentId>,
    path: String,
    requested: Option<HistoryTarget>,
    // A different writer can refresh the comparison under a stationary
    // pointer. Only the version the reader has seen can be restored.
    reviewed: Option<HistoryTarget>,
    prepared: Option<Arc<Prepared>>,
    ticket: Option<Arc<()>>,
    worker: TaskSlot<Option<Prepared>>,
}

impl LocalHistoryUiState {
    pub(crate) fn dismiss(&mut self) {
        if self.open || self.document.is_some() {
            let mode = self.diff_mode;
            *self = Self::default();
            self.diff_mode = mode;
        }
    }

    pub(crate) fn open_for_tab(
        &mut self,
        target: Option<(DocumentId, String)>,
        selected_id: Option<u64>,
        source_tab: HistorySourceTab,
    ) {
        self.dismiss();
        self.open = true;
        self.source_tab = source_tab;
        if let Some((id, path)) = target {
            self.document = Some(id);
            self.path = path;
        }
        self.selected_id = selected_id;
    }

    pub(crate) fn is_for(&self, doc: DocumentId, path: &str) -> bool {
        self.open && self.document == Some(doc) && self.path == path
    }

    pub(crate) fn ready(&self, id: DocumentId, rev: Revision) -> Option<&Arc<Prepared>> {
        let result = self.prepared.as_ref()?;
        (result.target.document == id
            && result.target.revision == rev
            && self.selected_id == Some(result.target.snapshot))
        .then_some(result)
    }

    pub(crate) fn needs_review(&self) -> bool {
        self.reviewed != self.requested
    }

    pub(crate) fn acknowledge(&mut self, target: HistoryTarget) {
        self.reviewed = Some(target);
    }

    fn install(&mut self, result: Option<Prepared>) {
        if let Some(p) = &result {
            self.focused = self.focused.min(p.hunks.len().saturating_sub(1));
        }
        self.prepared = result.map(Arc::new);
    }

    pub(crate) fn reveal_focus(&self, tx: &mut Tx) {
        if self.source_tab == HistorySourceTab::Published {
            return;
        }
        let Some(p) = &self.prepared else { return };
        let Some(&row) = p.starts.get(self.focused) else {
            return;
        };
        let key = match self.diff_mode {
            HistoryDiffMode::Snapshot => format!("history-snapshot-row-{row}"),
            HistoryDiffMode::Split => {
                let Some(Row::Change(index)) = p.rows.get(row) else {
                    return;
                };
                format!("history-hunk-row-{index}")
            }
            _ => format!("history-hunk-row-{row}"),
        };
        tx.scroll_center_unless_visible_in_instant("history-diff-scroll", key);
        if self.diff_mode == HistoryDiffMode::Inline {
            tx.scroll_center_unless_visible_in_instant(
                "history-change-scroll",
                format!("history-jump-{}", self.focused),
            );
        }
    }

    pub(super) fn busy(&self) -> bool {
        self.worker.is_running()
    }

    /// Called by the host poller. A closed dialog drops its worker channel, so
    /// even a late reply cannot keep a previous note alive in a hidden window.
    pub(crate) fn refresh(
        &mut self,
        store: &LocalHistoryStore,
        id: DocumentId,
        doc: &DocumentSession,
    ) -> bool {
        let selected = self
            .selected_id
            .or_else(|| store.snapshots(&self.path).first().map(|s| s.id));
        self.selected_id = selected;
        let requested = selected.and_then(|snapshot| {
            store.find(&self.path, snapshot).map(|_| HistoryTarget {
                document: id,
                revision: doc.revision(),
                snapshot,
            })
        });
        if requested == self.requested {
            if let Some(value) = self.worker.poll() {
                self.install(value);
                self.ticket = None;
                return true;
            }
            return false;
        }
        self.worker.cancel();
        self.ticket = None;
        if self.requested.map(|r| (r.document, r.snapshot))
            != requested.map(|r| (r.document, r.snapshot))
        {
            self.reviewed = requested;
            self.focused = 0;
        }
        self.requested = requested;
        self.detail = Detail::Revision;
        self.prepared = None;
        let Some(target) = requested else {
            return true;
        };
        let Some(snap) = store.find(&self.path, target.snapshot).cloned() else {
            return true;
        };
        if doc.text().len().saturating_add(snap.content.len()) <= SYNC_BYTES {
            self.install(Some(Prepared::build(target, snap, doc.text())));
        } else {
            if let Some(wake) = lock_mutex(&store.waker).clone() {
                self.worker.install_waker(wake);
            }
            let ticket = Arc::new(());
            let weak = Arc::downgrade(&ticket);
            let live = doc.text().clone();
            let started = self.worker.start("pica-history-preview", move || {
                if weak.strong_count() == 0 {
                    return None;
                }
                let result = Prepared::build(target, snap, &live);
                (weak.strong_count() != 0).then_some(result)
            });
            if started.is_ok() {
                self.ticket = Some(ticket);
            }
        }
        true
    }
}
