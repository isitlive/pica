//! Serialize baseline and save requests on the same timeline owner.
use super::*;

impl LocalHistoryStore {
    pub(crate) fn uses_worker(&self) -> bool {
        self.is_disk_backed() || self.worker_tx.is_some()
    }

    pub(super) fn ensure_worker(&mut self) -> Option<&std::sync::mpsc::Sender<HistoryCommand>> {
        if self.worker_tx.is_none() {
            let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
            let (update_tx, update_rx) = std::sync::mpsc::channel();
            let worker = worker::HistoryWorkerState::new(self, update_tx);
            if std::thread::Builder::new()
                .name("pica-local-history".to_owned())
                .spawn(move || worker.run(cmd_rx))
                .is_ok()
            {
                if let Some(original) = self.pending_open.take() {
                    let _ = cmd_tx.send(original);
                }
                self.worker_tx = Some(cmd_tx);
                self.update_rx = Some(update_rx);
            }
        }
        self.worker_tx.as_ref()
    }

    /// Baselines for isolated, synchronous stores stay in memory. Once the
    /// worker owns a timeline, new baselines must go through it as well.
    pub(crate) fn capture_opened(&mut self, path: &str, text: &pica_buffer::Rope) {
        if text.len() > MAX_SNAPSHOT_BYTES {
            return;
        }
        if self.defer_until_use && self.worker_tx.is_none() {
            self.pending_open
                .get_or_insert_with(|| HistoryCommand::EnsureBaseline {
                    rel_path: path.to_owned(),
                    rope: text.clone(),
                    created_at_secs: now_unix_secs(),
                });
        } else if self.uses_worker() {
            self.ensure_baseline_rope_async(path, text.clone());
        } else if self.snapshots(path).is_empty() {
            self.ensure_baseline(path, &text.to_string());
        }
    }

    /// The in-memory copy predates the first mutation. Flush it ahead of
    /// every save path, including synchronous autosave during window close.
    pub(crate) fn begin_editing(&mut self) {
        if self.pending_open.is_some() {
            let _ = self.ensure_worker();
        }
    }

    /// Enqueues an O(1) background baseline check/capture for `rel_path` using a
    /// CoW-cloned [`pica_buffer::Rope`] (never converts text or reads disk on UI thread).
    pub(crate) fn ensure_baseline_rope_async(&mut self, rel_path: &str, rope: pica_buffer::Rope) {
        if let Some(tx) = self.ensure_worker() {
            let _ = tx.send(HistoryCommand::EnsureBaseline {
                rel_path: rel_path.to_owned(),
                rope,
                created_at_secs: now_unix_secs(),
            });
        }
    }

    /// Enqueues an O(1) background snapshot capture for `rel_path` using a
    /// CoW-cloned [`pica_buffer::Rope`]. All string conversion, `chars().count()`,
    /// deduplication, and incremental disk persistence run strictly off the UI
    /// thread in FIFO order.
    pub(crate) fn record_rope_async(
        &mut self,
        rel_path: &str,
        rope: pica_buffer::Rope,
        reason: HistoryReason,
        select_on_ui: bool,
    ) -> bool {
        if rope.len() > MAX_SNAPSHOT_BYTES {
            return false;
        }
        let preview = (self.viewing.as_deref() == Some(rel_path)).then(|| Preview {
            ticket: std::sync::Arc::downgrade(&self.ticket),
            preferred: self.preferred,
        });
        if let Some(tx) = self.ensure_worker() {
            tx.send(HistoryCommand::Record {
                preview,
                rel_path: rel_path.to_owned(),
                rope,
                reason,
                created_at_secs: now_unix_secs(),
                select_on_ui,
            })
            .is_ok()
        } else {
            false
        }
    }
}
