//! Disk-backed and in-memory local history snapshot storage.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    HistoryReason, HistorySnapshot, MAX_SNAPSHOT_BYTES, MAX_SNAPSHOTS_PER_DOC, fnv1a_hex,
    fnv1a_u64, now_unix_secs, preview,
};
use crate::i18n::tr_fmt;

/// Compact per-entry metadata stored inside `<doc_hash>/index.json` so
/// recording one snapshot never re-serializes or rewrites older snapshot bodies.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct HistoryEntryMeta {
    pub(super) id: u64,
    pub(super) created_at_secs: u64,
    pub(super) reason: HistoryReason,
    pub(super) char_count: usize,
    pub(super) byte_len: usize,
    pub(super) content_hash: u64,
}

impl HistoryEntryMeta {
    pub(super) fn from_snapshot(snap: &HistorySnapshot) -> Self {
        Self {
            id: snap.id,
            created_at_secs: snap.created_at_secs,
            reason: snap.reason,
            char_count: snap.char_count,
            byte_len: snap.content.len(),
            content_hash: fnv1a_u64(snap.content.as_bytes()),
        }
    }
}

/// Replacing the UI ticket cancels superseded previews without cancelling saves.
pub(super) struct Preview {
    pub(super) ticket: std::sync::Weak<()>,
    pub(super) preferred: Option<u64>,
}

impl Preview {
    pub(super) fn cancelled(&self) -> bool {
        self.ticket.strong_count() == 0
    }
}

/// FIFO command sent from the UI thread to the dedicated local-history worker.
pub(super) enum HistoryCommand {
    EnsureBaseline {
        rel_path: String,
        rope: pica_buffer::Rope,
        created_at_secs: u64,
    },
    Record {
        rel_path: String,
        rope: pica_buffer::Rope,
        reason: HistoryReason,
        created_at_secs: u64,
        select_on_ui: bool,
        preview: Option<Preview>,
    },
    Load {
        rel_path: String,
        preview: Preview,
    },
    #[cfg(test)]
    Flush(std::sync::mpsc::Sender<()>),
}

#[derive(Clone, Copy)]
pub(super) enum HistoryIssue {
    InvalidIndex,
    WriteFailed,
}

/// Snapshot list update sent from the background worker back to the UI cache.
pub(super) struct HistoryUpdate {
    pub(super) issue: Option<HistoryIssue>,
    pub(super) preview: Option<Preview>,
    pub(super) rel_path: String,
    pub(super) index: Vec<HistoryEntryMeta>,
    pub(super) snapshots: Vec<HistorySnapshot>,
    pub(super) select_id: Option<u64>,
}

/// Counters and optional write delay exposed for controlled async/perf tests.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct HistoryWorkerStats {
    pub(crate) snapshot_files_written: std::sync::atomic::AtomicU64,
    pub(crate) index_files_written: std::sync::atomic::AtomicU64,
    pub(crate) write_delay_ms: std::sync::atomic::AtomicU64,
}

/// Workspace-scoped local history timeline store (persisted incrementally under
/// Pica's OS application data directory `user_data_dir()/history/<workspace-hash>/`
/// via an off-thread FIFO worker so save completion never blocks the UI thread;
/// strictly in-memory when isolated).
pub(crate) struct LocalHistoryStore {
    pub(super) cache_dir: Option<PathBuf>,
    pub(super) legacy_dir: Option<PathBuf>,
    pub(super) defer_until_use: bool,
    pub(super) pending_open: Option<HistoryCommand>,
    pub(super) next_id: u64,
    pub(super) by_path: BTreeMap<String, Vec<Arc<HistorySnapshot>>>,
    pub(super) viewing: Option<String>,
    pub(super) ticket: std::sync::Arc<()>,
    pub(super) loading: bool,
    pub(super) index: Vec<HistoryEntryMeta>,
    pub(super) pending_warning: Option<(String, HistoryIssue)>,
    pub(super) preferred: Option<u64>,
    pub(super) waker: std::sync::Arc<std::sync::Mutex<Option<rune::Waker>>>,
    pub(super) worker_tx: Option<std::sync::mpsc::Sender<HistoryCommand>>,
    pub(super) update_rx: Option<std::sync::mpsc::Receiver<HistoryUpdate>>,
    #[cfg(test)]
    pub(super) stats: std::sync::Arc<HistoryWorkerStats>,
}

impl Default for LocalHistoryStore {
    fn default() -> Self {
        Self {
            cache_dir: None,
            legacy_dir: None,
            defer_until_use: false,
            pending_open: None,
            next_id: 1,
            by_path: BTreeMap::new(),
            viewing: None,
            ticket: std::sync::Arc::default(),
            loading: false,
            index: Vec::new(),
            pending_warning: None,
            preferred: None,
            waker: std::sync::Arc::new(std::sync::Mutex::new(None)),
            worker_tx: None,
            update_rx: None,
            #[cfg(test)]
            stats: std::sync::Arc::new(HistoryWorkerStats::default()),
        }
    }
}

impl LocalHistoryStore {
    /// Creates a new store backed by Pica's user data directory (keyed by
    /// workspace hash) unless `isolated`, keeping the notes folder free of
    /// `.pica-cache` clutter.
    #[must_use]
    pub(crate) fn new(workspace_root: &Path, isolated: bool) -> Self {
        let (cache_dir, legacy_dir) = if isolated {
            (None, None)
        } else {
            let canon = std::fs::canonicalize(workspace_root)
                .unwrap_or_else(|_| workspace_root.to_path_buf());
            let ws_hash = fnv1a_hex(canon.to_string_lossy().as_bytes());
            let primary = pica_settings::user_data_dir().join("history").join(ws_hash);
            let legacy = workspace_root.join(".pica-cache").join("history");
            (Some(primary), Some(legacy))
        };
        Self {
            cache_dir,
            legacy_dir,
            ..Self::default()
        }
    }

    /// Single files share the user-local timeline for the same canonical
    /// path, but do not inspect the parent folder's legacy workspace cache.
    /// Merely opening a file should not create a persistent copy of it.
    pub(crate) fn single_file(parent: &Path) -> Self {
        Self {
            legacy_dir: None,
            defer_until_use: true,
            ..Self::new(parent, false)
        }
    }

    /// Creates a disk-backed store rooted at an explicit cache directory for tests.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn new_with_cache_dir(cache_dir: PathBuf, legacy_dir: Option<PathBuf>) -> Self {
        Self {
            cache_dir: Some(cache_dir),
            legacy_dir,
            ..Self::default()
        }
    }

    /// Returns `true` when this store persists incrementally to disk off-thread.
    #[must_use]
    pub(crate) fn is_disk_backed(&self) -> bool {
        self.cache_dir.is_some()
    }

    /// Installs the Rune waker invoked by the background worker when new
    /// history snapshots are ready to drain in `poll()`.
    pub(crate) fn install_waker(&mut self, waker: rune::Waker) {
        if let Ok(mut slot) = self.waker.lock() {
            *slot = Some(waker);
        }
    }

    #[cfg(test)]
    #[must_use]
    pub(crate) fn stats(&self) -> &std::sync::Arc<HistoryWorkerStats> {
        &self.stats
    }

    /// Enqueues a non-blocking load of persisted snapshots for `rel_path`.
    pub(crate) fn request_load_async(&mut self, rel_path: &str) {
        if self.is_disk_backed() {
            self.dismiss_timeline();
            self.viewing = Some(rel_path.to_owned());
        }
        self.enqueue_preview(rel_path, None);
    }

    fn enqueue_preview(&mut self, path: &str, preferred: Option<u64>) {
        self.preferred = preferred;
        self.ticket = std::sync::Arc::default();
        let preview = Preview {
            ticket: std::sync::Arc::downgrade(&self.ticket),
            preferred,
        };
        self.loading = self.ensure_worker().is_some_and(|tx| {
            tx.send(HistoryCommand::Load {
                rel_path: path.to_owned(),
                preview,
            })
            .is_ok()
        });
    }

    /// The list needs metadata for every revision, the diff only needs the selected body.
    pub(crate) fn preview(&mut self, id: u64) {
        let Some(path) = self.viewing.clone() else {
            return;
        };
        if self.preferred != Some(id) || self.find(&path, id).is_none() {
            self.enqueue_preview(&path, Some(id));
        }
    }

    pub(super) fn rows(&self, path: &str) -> Cow<'_, [HistoryEntryMeta]> {
        if self.is_disk_backed() {
            if self.viewing.as_deref() == Some(path) {
                Cow::Borrowed(&self.index)
            } else {
                Cow::Borrowed(&[])
            }
        } else {
            Cow::Owned(
                self.snapshots(path)
                    .iter()
                    .map(|s| HistoryEntryMeta::from_snapshot(s))
                    .collect(),
            )
        }
    }

    pub(crate) fn cached_body_bytes(&self) -> usize {
        self.by_path
            .values()
            .flatten()
            .map(|s| s.content.len())
            .sum()
    }

    /// Only the visible disk timeline owns loaded bodies. In-memory stores
    /// have no second copy to reload from and must retain their snapshots.
    pub(crate) fn dismiss_timeline(&mut self) {
        if let Some(path) = self.viewing.take() {
            self.by_path.remove(&path);
            self.index.clear();
            self.ticket = std::sync::Arc::default();
            self.loading = false;
            self.preferred = None;
        }
    }

    pub(crate) fn take_warning(&mut self) -> Option<String> {
        let (path, issue) = self.pending_warning.take()?;
        Some(match issue {
            HistoryIssue::InvalidIndex => tr_fmt!("history.invalid_index",path=>path),
            HistoryIssue::WriteFailed => tr_fmt!("history.write_failed",path=>path),
        })
    }

    /// Drains ready snapshot updates published by the background worker into
    /// the UI cache without blocking or invoking the waker.
    pub(crate) fn drain_updates(&mut self) -> Vec<(String, Option<u64>)> {
        let mut applied = Vec::new();
        let Some(rx) = self.update_rx.as_ref() else {
            return applied;
        };
        while let Ok(update) = rx.try_recv() {
            if let Some(issue) = update.issue {
                if update.preview.as_ref().is_some_and(Preview::cancelled) {
                    continue;
                }
                if update.preview.is_some() && self.viewing.as_ref() == Some(&update.rel_path) {
                    self.loading = false;
                    applied.push((update.rel_path.clone(), None));
                }
                self.pending_warning = Some((update.rel_path, issue));
                continue;
            }
            if update.preview.as_ref().is_some_and(Preview::cancelled)
                || (self.is_disk_backed() && self.viewing.as_ref() != Some(&update.rel_path))
            {
                continue;
            }
            self.loading = false;
            if self.is_disk_backed() {
                self.index = update.index;
                if let Some(id) = update.select_id {
                    self.preferred = Some(id);
                }
            }
            if let Some(max_id) = update.snapshots.iter().map(|s| s.id).max() {
                self.next_id = self.next_id.max(max_id.saturating_add(1));
            }
            self.by_path.insert(
                update.rel_path.clone(),
                update.snapshots.into_iter().map(Arc::new).collect(),
            );
            applied.push((update.rel_path, update.select_id));
        }
        applied
    }

    /// Blocks until all previously enqueued FIFO worker jobs finish and drains
    /// their updates into the UI cache (test-only deterministic barrier).
    #[cfg(test)]
    pub(crate) fn flush_for_test(&mut self) {
        if let Some(tx) = self.worker_tx.as_ref() {
            let (done_tx, done_rx) = std::sync::mpsc::channel();
            if tx.send(HistoryCommand::Flush(done_tx)).is_ok() {
                let _ = done_rx.recv();
            }
        }
        let _ = self.drain_updates();
    }

    /// Synchronous in-memory baseline helper for isolated/unit-test stores.
    pub(crate) fn ensure_baseline(&mut self, rel_path: &str, content: &str) {
        let empty = self
            .by_path
            .get(rel_path)
            .is_none_or(std::vec::Vec::is_empty);
        if empty {
            let _ = self.record(rel_path, content, HistoryReason::Opened);
        }
    }

    /// Records a snapshot immediately in memory (used by isolated/unit-test
    /// callers). Disk-backed stores enqueue onto the off-thread FIFO worker via
    /// [`Self::record_rope_async`] so UI threads never serialize or write disk.
    pub(crate) fn record(
        &mut self,
        rel_path: &str,
        content: &str,
        reason: HistoryReason,
    ) -> Option<u64> {
        if content.len() > MAX_SNAPSHOT_BYTES {
            return None;
        }
        if self.uses_worker() {
            self.record_rope_async(rel_path, pica_buffer::Rope::from(content), reason, false);
            return None;
        }
        let list = self.by_path.entry(rel_path.to_owned()).or_default();
        if let Some(latest) = list.first()
            && latest.content == content
            && reason != HistoryReason::Manual
        {
            return None;
        }
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let snap = HistorySnapshot {
            id,
            created_at_secs: now_unix_secs(),
            reason,
            content: content.to_owned(),
            char_count: content.chars().count(),
        };
        list.insert(0, Arc::new(snap));
        if list.len() > MAX_SNAPSHOTS_PER_DOC {
            list.truncate(MAX_SNAPSHOTS_PER_DOC);
        }
        Some(id)
    }

    /// Prefer the previous version when the most recent save matches the editor.
    pub(crate) fn initial_selection(
        &mut self,
        path: &str,
        live: &pica_buffer::Rope,
    ) -> Option<u64> {
        let snaps = self.snapshots(path);
        let first = snaps.first()?;
        let id = if let Some(previous) = snaps.get(1)
            && preview::matches_rope(&first.content, live)
        {
            previous.id
        } else {
            first.id
        };
        self.preferred = Some(id);
        Some(id)
    }

    /// Loaded bodies only. The complete disk timeline is available through `rows`.
    #[must_use]
    pub(crate) fn snapshots(&self, rel_path: &str) -> &[Arc<HistorySnapshot>] {
        self.by_path.get(rel_path).map_or(&[], Vec::as_slice)
    }

    /// Looks up one cached snapshot by `id` for `rel_path`.
    #[must_use]
    pub(crate) fn find(&self, rel_path: &str, id: u64) -> Option<&Arc<HistorySnapshot>> {
        self.snapshots(rel_path).iter().find(|s| s.id == id)
    }
}
