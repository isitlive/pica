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
    pub(super) renderable: bool,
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

/// Maximum byte size of a single unsplit context paragraph rendered as Markdown.
const MAX_CONTEXT_RENDER_BYTES: usize = 16 * 1024;
/// Maximum byte size of a single unsplit changed hunk rendered inside one card.
const MAX_SINGLE_HUNK_RENDER_BYTES: usize = 64 * 1024;
/// Maximum top-level Markdown blocks inside one unsplit changed hunk card.
const MAX_SINGLE_HUNK_BLOCKS: usize = 48;
/// Target top-level Markdown blocks per virtualized piece when splitting huge hunks.
const BLOCKS_PER_VIRTUAL_PIECE: usize = 8;
/// Target byte budget per virtualized piece when splitting huge hunks.
const BYTES_PER_VIRTUAL_PIECE: usize = 12 * 1024;

/// Splits valid Markdown into bounded top-level CST block ranges so large
/// multi-block hunks stay virtualized while NEVER slicing mid-table, mid-list,
/// mid-callout, mid-math, or mid-code-fence.
fn markdown_block_slices(text: &str) -> Vec<(Range<usize>, bool)> {
    if text.is_empty() {
        return Vec::new();
    }
    let tree =
        pica_markdown::SyntaxTree::parse(&Rope::from(text), pica_markdown::DialectFlags::pica());
    let mut blocks: Vec<Range<usize>> = Vec::new();
    let mut non_blank = 0usize;
    for (kind, range) in tree.top_level_spans_from(0) {
        let r = range.start.get()..range.end.get();
        if kind == pica_markdown::SyntaxKind::BlankLines {
            if let Some(last) = blocks.last_mut() {
                last.end = r.end;
            }
            continue;
        }
        non_blank += 1;
        blocks.push(r);
    }
    if text.len() <= MAX_SINGLE_HUNK_RENDER_BYTES && non_blank <= MAX_SINGLE_HUNK_BLOCKS {
        return vec![(0..text.len(), true)];
    }
    if blocks.is_empty() {
        return chunks(text).into_iter().map(|r| (r, false)).collect();
    }
    let mut out = Vec::new();
    let mut cur_start: Option<usize> = None;
    let mut cur_end = 0usize;
    let mut cur_blocks = 0usize;
    for blk in blocks {
        let blk_len = blk.end.saturating_sub(blk.start);
        if blk_len > MAX_SINGLE_HUNK_RENDER_BYTES {
            if let Some(s) = cur_start.take() {
                out.push((s..cur_end, true));
                cur_blocks = 0;
            }
            for sub in chunks(&text[blk.clone()]) {
                out.push((blk.start + sub.start..blk.start + sub.end, false));
            }
            continue;
        }
        let would_exceed = cur_start.is_some_and(|s| {
            cur_blocks >= BLOCKS_PER_VIRTUAL_PIECE
                || blk.end.saturating_sub(s) > BYTES_PER_VIRTUAL_PIECE
        });
        if would_exceed && let Some(s) = cur_start.take() {
            out.push((s..cur_end, true));
            cur_blocks = 0;
        }
        if cur_start.is_none() {
            cur_start = Some(blk.start);
        }
        cur_end = blk.end;
        cur_blocks += 1;
    }
    if let Some(s) = cur_start {
        out.push((s..cur_end, true));
    }
    out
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
        let is_whole_block = blocks[0].whole(base, text.len())
            && blocks[1].whole(live + paragraph.start, text.len());
        if is_whole_block && text.len() <= MAX_CONTEXT_RENDER_BYTES {
            rows.push(Row::Context {
                source: base..base + text.len(),
                whole: true,
            });
            continue;
        }
        let parts = chunks(text);
        let whole = parts.len() == 1 && is_whole_block;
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
            let hunk_renderable = blocks[0].whole(end, hunk.before.len())
                && blocks[1].whole(hunk.live_range.start, hunk.after.len());
            renderable.push(hunk_renderable);
            old = end + hunk.before.len();
            new = hunk.live_range.end;
            starts.push(rows.len());
            let (before_parts, after_parts) = if hunk_renderable {
                (
                    markdown_block_slices(&hunk.before),
                    markdown_block_slices(&hunk.after),
                )
            } else {
                (
                    chunks(&hunk.before)
                        .into_iter()
                        .map(|r| (r, false))
                        .collect(),
                    chunks(&hunk.after)
                        .into_iter()
                        .map(|r| (r, false))
                        .collect(),
                )
            };
            for part in 0..before_parts.len().max(after_parts.len()) {
                let (b_range, b_ok) = before_parts
                    .get(part)
                    .cloned()
                    .unwrap_or((0..0, hunk_renderable));
                let (a_range, a_ok) = after_parts
                    .get(part)
                    .cloned()
                    .unwrap_or((0..0, hunk_renderable));
                rows.push(Row::Change(pieces.len()));
                pieces.push(Piece {
                    hunk: index,
                    before: b_range,
                    after: a_range,
                    first: part == 0,
                    renderable: hunk_renderable && b_ok && a_ok,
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
            HistoryDiffMode::Inline | HistoryDiffMode::Current => {
                format!("history-hunk-row-{row}")
            }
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
