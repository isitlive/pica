//! Host scheduling for [`crate::workspace_search`]: field edits → snapshot
//! tasks → worker threads → UI-thread publishes.
//!
//! [`crate::workspace_search`] owns the query/outline state and the task
//! models; this module owns the effects between them and the host. It is
//! deliberately independent of `state.rs`, `view.rs` and `window.rs` so the
//! host can drive it from one place per Rune window.
//!
//! # State the host must add
//!
//! One [`SearchHost`] **per Rune window** (per `WindowState`): a query typed in
//! one window must never overwrite another's results, and one window's outline
//! follows its own active document:
//!
//! ```ignore
//! // state.rs, WindowState
//! pub(crate) search_host: crate::search_host::SearchHost,
//! // WindowState::new
//! search_host: crate::search_host::SearchHost::new(),
//! ```
//!
//! One `rune::Waker` per **application** (from `AppSpec::setup`) is optional:
//! installing it lets a finished worker wake the UI instead of waiting for the
//! next input event. Without it everything still works — results are queued
//! and committed the next time a frame runs.
//!
//! # Wire-up
//!
//! 1. Render [`crate::workspace_search::search_view`] with
//!    `schedule` = [`SearchHost::schedule_search`] and
//!    [`crate::workspace_search::outline_view_with_math`] with
//!    `refresh` = [`SearchHost::refresh_outline`].
//! 2. Add a per-frame [`SearchHost::drain`] (through `AppSpec::poll`, and
//!    `SharedWindowSpec::poll` for secondary windows) returning whether
//!    anything changed.
//! 3. Call [`SearchHost::schedule_outline`] with the window's active document
//!    from the same poll so the outline follows tab switches and edits.
//!
//! # Threads and safety
//!
//! Workers run only [`crate::workspace_search::SearchTask::run`] or
//! [`crate::workspace_search::OutlineTask::run`] over an immutable
//! [`WorkspaceSnapshot`]; they never touch live document state. Results arrive
//! through one channel per window and are published on the UI thread with the
//! workspace's live revisions, so a stale hit's byte offsets are never applied
//! to newer text. A superseded generation is discarded without rescheduling;
//! a current-generation result rejected for a moved revision is scheduled
//! again from the drain, which converges once editing pauses.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use pica_buffer::Revision;
use pica_editor::DocumentSession;
use pica_workspace::{DocumentId, FileChanges, WorkspaceError, WorkspacePath, WorkspaceSession};
use rune::Waker;

use crate::async_slot::EventChannel;
use crate::workspace_search::{
    Outline, OutlinePhase, OutlinePublish, OutlineRun, SearchPhase, SearchPublish, SearchRun,
    SearchTask, WorkspaceSearch,
};

/// Directory moves and ignore rules can change which documents are searched.
/// Ignore Git housekeeping so an index refresh cannot clear visible matches.
pub(crate) fn search_inputs_changed(changes: &FileChanges) -> bool {
    match changes {
        FileChanges::None => false,
        FileChanges::Rescan => true,
        FileChanges::Paths(paths) => paths.iter().any(|path| {
            let rel = path.as_str();
            if pica_workspace::is_sidecar_rel(rel) || pica_workspace::is_managed_media_path(path) {
                return false;
            }
            let git_path = rel
                .strip_prefix(".git/")
                .or_else(|| rel.split_once("/.git/").map(|(_, tail)| tail));
            matches!(git_path, None | Some("info" | "info/exclude"))
        }),
    }
}

/// A worker result delivered to the UI thread.
///
/// Search and outline share one channel per window; the drain consumes at
/// most one message per completed worker, so `running` stays exact.
enum Message {
    /// A finished workspace search.
    Search(SearchRun),
    /// A finished outline build.
    Outline(OutlineRun),
}

/// One window's search and outline state plus the channel their workers
/// report through.
///
/// The sender lives beside the receiver so a worker holds a `'static` clone;
/// once the host is dropped (window closed) a late send is discarded, so a
/// closed window's worker can never resurrect its task.
pub struct SearchHost {
    search: WorkspaceSearch,
    outline: Outline,
    events: EventChannel<Message>,
    /// Generation of the most recently spawned search, used to distinguish a
    /// superseded result (drop silently) from a current one that the live
    /// revisions rejected (schedule again).
    latest_search: Option<u64>,
    /// Includes notes opened *after* the scan, e.g. by clicking a disk hit.
    observed: BTreeMap<DocumentId, (Revision, bool)>,
    refresh_at: Option<Instant>,
    /// Same bookkeeping for the outline build.
    latest_outline: Option<u64>,
    running: usize,
}

impl Default for SearchHost {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchHost {
    /// An empty search and outline with no workers.
    #[must_use]
    pub fn new() -> Self {
        Self {
            search: WorkspaceSearch::new(),
            outline: Outline::new(),
            events: EventChannel::new(),
            latest_search: None,
            observed: BTreeMap::new(),
            refresh_at: None,
            latest_outline: None,
            running: 0,
        }
    }

    /// Installs the Rune waker so a worker result wakes the UI immediately.
    ///
    /// The host calls this from the `AppSpec::setup` waker. Calling it again
    /// replaces the waker; workers spawned later use the new one.
    pub fn install_waker(&mut self, waker: Waker) {
        self.events.install_waker(waker);
    }

    /// Whether a background workspace search scan is currently running.
    #[must_use]
    pub(crate) fn is_searching(&self) -> bool {
        self.refresh_at.is_none() && matches!(self.search.phase(), SearchPhase::Searching)
    }

    /// Cancels any in-flight workspace search scan.
    pub(crate) fn cancel_search(&mut self) {
        self.latest_search = None;
        self.refresh_at = None;
        self.observed.clear();
        self.search.clear();
    }

    /// The search panel state the view reads.
    #[must_use]
    pub fn search(&self) -> &WorkspaceSearch {
        &self.search
    }

    /// The search panel state the view's query field edits.
    pub fn search_mut(&mut self) -> &mut WorkspaceSearch {
        &mut self.search
    }

    /// The outline panel state the view reads.
    #[must_use]
    pub fn outline(&self) -> &Outline {
        &self.outline
    }

    /// The number of worker threads that have not reported their result yet.
    ///
    /// Read by this module's tests and, once the dirty-close guard accounts
    /// for in-flight tasks, by the close request path.
    #[cfg(test)]
    #[must_use]
    pub fn running_workers(&self) -> usize {
        self.running
    }

    /// Begins a search for the panel's current query over a fresh snapshot.
    ///
    /// A blank query clears the panel and spawns nothing. A non-blank query
    /// cancels the previous scan and reports through this host's channel.
    /// Returns whether visible state may have changed; always `true` because
    /// `begin` clears the previous rows and bumps the phase.
    pub fn schedule_search(&mut self, workspace: &WorkspaceSession) -> bool {
        self.refresh_at = None;
        self.observed.clear();
        let task = self.search.begin(workspace.snapshot());
        if task.is_some() {
            self.observe_documents(workspace);
        }
        self.spawn_search(workspace, task);
        true
    }

    // Clean tabs newly opened from disk (or closed without edits) do not
    // change the search input. Discarding a dirty tab does.
    fn observe_documents(&mut self, workspace: &WorkspaceSession) -> bool {
        let mut changed = false;
        self.observed.retain(|id, &mut (_, dirty)| {
            let open = workspace.document(*id).is_some();
            changed |= !open && dirty;
            open
        });
        for (id, _) in workspace.open_documents() {
            if let Some(doc) = workspace.document(id) {
                let next = (doc.revision(), doc.is_dirty());
                changed |= self
                    .observed
                    .insert(id, next)
                    .map_or(next.1, |(rev, _)| rev != next.0);
            }
        }
        changed
    }

    /// Drop stale click targets immediately, coalescing bursts into one worker.
    pub(crate) fn invalidate_search(&mut self, now: Instant) {
        if matches!(
            self.search.phase(),
            SearchPhase::Ready { .. } | SearchPhase::Searching
        ) {
            if self.refresh_at.is_none() {
                self.latest_search = None;
                self.search.invalidate_results();
            }
            self.refresh_at = Some(now + Duration::from_millis(250));
        }
    }

    /// Only visible searches track the live buffers or launch refresh scans.
    pub(crate) fn poll_search(&mut self, workspace: &WorkspaceSession, now: Instant) -> bool {
        if !matches!(
            self.search.phase(),
            SearchPhase::Ready { .. } | SearchPhase::Searching
        ) {
            return false;
        }
        if self.observe_documents(workspace) {
            let had_results = self.refresh_at.is_none();
            self.invalidate_search(now);
            return had_results;
        }
        if self.refresh_at.is_some_and(|deadline| now >= deadline) {
            self.refresh_at = None;
            let task = self.search.start_pending(workspace.snapshot());
            self.spawn_search(workspace, task);
            return true;
        }
        false
    }

    pub(crate) fn refresh_deadline(&self) -> Option<Instant> {
        self.refresh_at
    }

    fn spawn_search(&mut self, workspace: &WorkspaceSession, task: Option<SearchTask>) {
        let Some(task) = task else {
            self.latest_search = None;
            return;
        };
        let generation = task.generation();
        self.latest_search = Some(generation);
        self.running += 1;
        if self
            .events
            .spawn_send("pica-workspace-search".to_owned(), move || {
                Message::Search(task.run())
            })
            .is_err()
        {
            self.running = self.running.saturating_sub(1);
            let failed = SearchRun {
                generation,
                result: Err(WorkspaceError::Search(
                    "could not start the search worker".to_owned(),
                )),
            };
            self.publish_search(workspace, failed);
        }
    }

    /// Keeps the outline aligned with the window's active document.
    ///
    /// `path` and `revision` describe the active document; `None` means no
    /// document is open and the outline is cleared instead of keeping a stale
    /// one. While a build is in flight the predicate is quiet: the snapshot
    /// was captured when the build started, and any revision that moved since
    /// is rejected at publish time and rescheduled from [`Self::drain`]. A
    /// failed build is not retried automatically; the panel's Refresh button
    /// calls [`Self::refresh_outline`] instead.
    ///
    /// Returns whether the visible outline state changed.
    pub fn schedule_outline(
        &mut self,
        workspace: &WorkspaceSession,
        path: Option<&WorkspacePath>,
        revision: Option<Revision>,
    ) -> bool {
        let Some(path) = path else {
            if self.outline.path().is_some() {
                self.clear_outline();
                return true;
            }
            return false;
        };
        if self.outline.path() == Some(path) {
            if matches!(
                self.outline.phase(),
                OutlinePhase::Loading | OutlinePhase::Failed(_)
            ) {
                return false;
            }
            if self.outline.revision() == revision
                && matches!(self.outline.phase(), OutlinePhase::Ready)
            {
                return false;
            }
        }
        self.begin_outline(workspace, path.clone());
        true
    }

    /// Rebuilds the outline unconditionally — the panel's Refresh button.
    ///
    /// With no active document the outline is cleared so the panel explains
    /// that state instead of keeping the previous document's headings.
    pub fn refresh_outline(&mut self, workspace: &WorkspaceSession, path: Option<&WorkspacePath>) {
        match path {
            Some(path) => self.begin_outline(workspace, path.clone()),
            None => self.clear_outline(),
        }
    }

    /// Builds the outline synchronously for already-open documents (O(1) CST walk)
    /// and off-thread only for closed on-disk documents.
    fn begin_outline(&mut self, workspace: &WorkspaceSession, path: WorkspacePath) {
        if let Some(id) = workspace.find_open(&path)
            && let Some(document) = workspace.document(id)
        {
            let task = self.outline.begin_open(
                path,
                document.text().clone(),
                document.syntax().clone(),
                document.revision(),
            );
            self.latest_outline = Some(task.generation());
            let run = task.run();
            self.publish_outline(workspace, run);
            return;
        }
        let task = self.outline.begin(workspace.snapshot(), path);
        let generation = task.generation();
        let path = task.path().clone();
        self.latest_outline = Some(generation);
        self.running += 1;
        if self
            .events
            .spawn_send("pica-workspace-outline".to_owned(), move || {
                Message::Outline(task.run())
            })
            .is_err()
        {
            self.running = self.running.saturating_sub(1);
            let failed = OutlineRun {
                generation,
                path,
                cancelled: false,
                document: None,
            };
            self.publish_outline(workspace, failed);
        }
    }

    /// Clears the tracked outline and its bookkeeping.
    fn clear_outline(&mut self) {
        self.outline.clear();
        self.latest_outline = None;
    }

    /// Commits every queued worker message on the UI thread.
    ///
    /// `workspace` supplies the live open-document revisions, so a result
    /// captured at an older revision is rejected and scheduled again instead
    /// of applying stale byte offsets. Returns whether anything visible
    /// changed; call this once per frame from the window's poll.
    pub fn drain(&mut self, workspace: &WorkspaceSession) -> bool {
        let mut changed = false;
        // Both `Empty` and `Disconnected` stop the loop: no more results can
        // arrive this frame, and the sender lives beside the receiver.
        while let Some(message) = self.events.try_recv() {
            self.running = self.running.saturating_sub(1);
            changed = true;
            match message {
                Message::Search(run) => {
                    self.publish_search(workspace, run);
                }
                Message::Outline(run) => {
                    self.publish_outline(workspace, run);
                }
            }
        }
        changed
    }

    /// Publishes one search result and reschedules when the live revisions
    /// moved under the current generation.
    fn publish_search(&mut self, workspace: &WorkspaceSession, run: SearchRun) -> SearchPublish {
        let current = self.latest_search == Some(run.generation);
        let outcome = self.search.publish(run, |id| {
            workspace.document(id).map(DocumentSession::revision)
        });
        if outcome == SearchPublish::Stale && current {
            self.schedule_search(workspace);
        }
        outcome
    }

    /// Publishes one outline result and reschedules when the tracked document
    /// moved under the current generation.
    fn publish_outline(&mut self, workspace: &WorkspaceSession, run: OutlineRun) -> OutlinePublish {
        let current = self.latest_outline == Some(run.generation);
        let outcome = self.outline.publish(run, |path| {
            workspace
                .find_open(path)
                .and_then(|id| workspace.document(id))
                .map(DocumentSession::revision)
        });
        if outcome == OutlinePublish::Stale
            && current
            && let Some(path) = self.outline.path().cloned()
        {
            self.begin_outline(workspace, path);
        }
        outcome
    }
}

#[cfg(test)]
#[path = "search_host_tests.rs"]
mod tests;
