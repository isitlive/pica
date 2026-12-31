//! One cancellable search per window. Query edits preview a match until
//! the user navigates. Repainting and document edits only update counts.

use super::*;
use crate::async_slot::TaskSlot;
use crate::state::{WindowHost, WindowViewMut, WorkbenchState};
use pica_buffer::{Selection, SelectionSet, TextSource as _};
use pica_editor::{PaneId, PreparedBulk, ReplaceError};
use pica_markdown::SyntaxTree;
use pica_workspace::DocumentId;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(test)]
#[path = "scan_tests.rs"]
mod tests;

const BACKGROUND_BYTES: usize = 128 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    doc: DocumentId,
    pane: PaneId,
    rev: Revision,
}

/// Incremental typing previews a hit. Keep its origin only while the user
/// has not moved the selection or edited the underlying document.
struct Preview {
    target: Target,
    original: SelectionSet,
    selected: SelectionSet,
    scroll_y: f32,
}

struct Query {
    target: Target,
    text: String,
    options: FindOptions,
}

struct Pending {
    cancel: Arc<AtomicBool>,
    selection: Selection,
    step: Option<FindStep>,
    extra_steps: isize,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Search {
    current: Option<Query>,
    preview: Option<Preview>,
    pending: Option<Pending>,
    worker: TaskSlot<Result<FindState, String>>,
    replace: Replacement,
}

impl Search {
    pub(super) fn reset(&mut self) {
        self.preview = None;
        self.reset_query();
    }

    fn reset_query(&mut self) {
        if self.pending.take().is_some() {
            self.worker.cancel();
        }
        self.current = None;
        self.replace.reset();
    }

    pub(super) fn is_running(&self) -> bool {
        self.pending.is_some()
    }

    fn begin(&mut self, text: &Rope, selection: Selection, step: Option<FindStep>) -> bool {
        let Some(request) = &self.current else {
            return false;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let snapshot = text.clone();
        let query = request.text.clone();
        let options = request.options;
        let rev = request.target.rev;
        let started = self.worker.start("pica-find-document", move || {
            let mut find = FindState::new();
            if !stop.load(Ordering::Relaxed) {
                find.set_query(&query, options).map_err(|e| e.to_string())?;
                find.search_cancellable(&snapshot, rev, || stop.load(Ordering::Relaxed));
            }
            Ok(find)
        });
        if started.is_err() {
            return false;
        }
        self.pending = Some(Pending {
            cancel,
            selection,
            step,
            extra_steps: 0,
        });
        true
    }
}

impl FindPanel {
    pub(crate) fn install_waker(&self, waker: rune::Waker) {
        self.scan.replace.install_waker(waker.clone());
        self.scan.worker.install_waker(waker);
    }

    fn current(&self, target: Target) -> bool {
        self.scan.current.as_ref().is_some_and(|q| {
            q.target == target && q.text == self.query.text && q.options == self.options
        })
    }

    pub(crate) fn can_replace(
        &self,
        doc: DocumentId,
        pane_id: PaneId,
        pane: &PaneState,
        rev: Revision,
        all: bool,
    ) -> bool {
        if !self.visible
            || !self.expanded
            || self.scan.is_running()
            || self.error.is_some()
            || !self.current(Target {
                doc,
                pane: pane_id,
                rev,
            })
            || self.is_stale(pane, rev)
        {
            return false;
        }
        let find = pane.find();
        all || find
            .active()
            .and_then(|i| find.match_at(i))
            .is_some_and(|r| r == pane.selections().primary().range())
    }

    fn update(
        &mut self,
        target: Target,
        pane: &mut PaneState,
        text: &Rope,
        mut step: Option<FindStep>,
        composing: bool,
        scroll_y: f32,
    ) -> (bool, Option<Range<BufferOffset>>) {
        if step.is_some() {
            self.scan.replacement_changed();
        }
        let selection = pane.selections().primary();
        if self.scan.preview.as_ref().is_some_and(|preview| {
            preview.target != target
                || &preview.selected != pane.selections()
                || pane.projection().is_read_only()
        }) {
            self.scan.preview = None;
        }
        let mut changed = false;
        let mut extra = 0;
        if !self.current(target) {
            self.scan.reset_query();
            self.scan.current = Some(Query {
                target,
                text: self.query.text.clone(),
                options: self.options,
            });
            self.error = None;
            self.total = 0;
            self.active = None;
            changed = true;
            if !self.query.text.is_empty()
                && (text.len() > BACKGROUND_BYTES || self.options.regex)
                && self.scan.begin(text, selection, step)
            {
                *pane.find_mut() = FindState::new();
                return (true, None);
            }
            self.refresh_matches(pane, text, target.rev);
        } else if let Some(pending) = self.scan.pending.as_mut() {
            if let Some(direction) = step {
                // Retain navigation typed before the worker completes. Never
                // queue replace operations or apply them in a later frame.
                if pending.step.is_none()
                    || pending.selection != selection
                    || direction == FindStep::Search
                {
                    pending.step = step;
                    pending.selection = selection;
                    pending.extra_steps = 0;
                } else {
                    pending.extra_steps = pending
                        .extra_steps
                        .saturating_add(if direction == FindStep::Next { 1 } else { -1 });
                }
            }
            let Some(result) = self.scan.worker.poll() else {
                return (false, None);
            };
            step = if pending.selection == selection && !composing {
                pending.step
            } else {
                None
            };
            extra = pending.extra_steps;
            self.scan.pending = None;
            match result {
                Ok(found) => *pane.find_mut() = found,
                Err(message) => self.error = Some(message),
            }
            changed = true;
        }
        if self.error.is_some() {
            return (changed, None);
        }
        let Some(step) = step else {
            let before = self.active;
            pane.find_mut().sync_selection(&selection.range());
            self.sync_counts(pane.find());
            return (changed || before != self.active, None);
        };
        let mut range = match step {
            // Continuing to type should refine the current result, not jump
            // past it simply because the caret now sits at its far end.
            FindStep::Search => self.search(pane, text, target.rev, selection.start()),
            FindStep::Next => self.next(pane, text, target.rev, selection.end()),
            FindStep::Previous => self.previous(pane, text, target.rev, selection.start()),
        };
        if extra != 0
            && let Some(active) = pane.find().active()
        {
            let find = pane.find_mut();
            let index = (active as isize + extra).rem_euclid(find.match_count() as isize) as usize;
            range = find
                .match_at(index)
                .and_then(|hit| find.select_next(hit.start));
            self.sync_counts(find);
        }
        if let Some(hit) = &range {
            if step == FindStep::Search && extra == 0 && !pane.projection().is_read_only() {
                let selected = SelectionSet::single(Selection::new(hit.start, hit.end));
                if let Some(preview) = &mut self.scan.preview {
                    preview.selected = selected;
                } else if &selected != pane.selections() {
                    self.scan.preview = Some(Preview {
                        target,
                        original: pane.selections().clone(),
                        selected,
                        scroll_y,
                    });
                }
            } else {
                // An explicit jump makes the selected hit the new destination.
                self.scan.preview = None;
            }
        }
        (true, range)
    }
}

/// The same Find binding transfers focus to the visible surface.
pub(crate) fn open(state: &mut WorkbenchState, key: &str, replace: bool, tx: &mut rune::Tx) {
    if !replace && let Some(w) = state.windows.get_mut(key) {
        if w.settings_panel.is_open() {
            let search = w.settings_panel.search_edit();
            search.set_selection(0, search.text.len());
            tx.focus_when_shown("settings-search", false);
            return;
        }
        if let Some(pdf) = w.sub.active_pdf_tab_mut() {
            pdf.open_find(Some(tx));
            tx.focus_when_shown(pdf.find_input_key(), false);
            return;
        }
    }
    let focus = state
        .route(key, |view| {
            let target = view.find_target()?;
            if replace && view.is_read_only() {
                return None;
            }
            let doc = view.workspace.document(target.doc)?;
            let pane = doc.pane(target.pane)?;
            let selection = pane.selections().primary().range();
            let was_visible = view.window.find.visible;
            if !was_visible {
                crate::window::shortcuts::capture_overlay_origin(view.window, tx);
            }
            let panel = &mut view.window.find;
            // A short literal selection is a useful query. Never flatten a long
            // selection, put newlines in a single-line input, or reinterpret a
            // literal as a regular expression.
            if !panel.visible
                && !panel.options.regex
                && !selection.is_empty()
                && selection.end.bytes_since(selection.start) <= 512
            {
                let selected = doc.text().slice(selection);
                if !selected.contains(['\n', '\r']) {
                    panel.query = TextEdit::new(selected.as_ref());
                }
            }
            panel.open();
            panel.expanded |= replace;
            panel.query.set_selection(0, panel.query.text.len());
            let focus = if replace && !panel.query.text.is_empty() {
                panel
                    .replacement
                    .set_selection(0, panel.replacement.text.len());
                REPLACEMENT_KEY
            } else {
                QUERY_KEY
            };
            view.poll_find();
            Some(focus)
        })
        .flatten();
    if let Some(field) = focus {
        tx.focus_when_shown(field, false);
    }
}

impl WindowViewMut<'_> {
    fn release_find(&mut self, tx: Option<&mut rune::Tx>) {
        let scan = &mut self.window.find.scan;
        let preview = scan.preview.take();
        let Some(query) = scan.current.take() else {
            return;
        };
        let target = query.target;
        let Some(doc) = self.workspace.document_mut(target.doc) else {
            return;
        };
        let rev = doc.revision();
        let Some(pane) = doc.pane_mut(target.pane) else {
            return;
        };
        *pane.find_mut() = FindState::new();
        if let Some(preview) = preview
            && preview.target == target
            && rev == target.rev
            && !pane.projection().is_read_only()
            && pane.selections() == &preview.selected
        {
            pane.set_selections(preview.original);
            if self.window.active_document_id() == Some(target.doc)
                && self.window.active_pane_id(target.doc) == Some(target.pane)
            {
                self.window.caret_affinity = None;
                self.clear_vertical_goal();
                self.sync_table_menu(target.doc);
                if let Some(tx) = tx {
                    tx.scroll_to_y(self.window.active_scroll_key(), preview.scroll_y);
                }
            }
        }
    }

    pub(crate) fn close_find(&mut self) {
        self.release_find(None);
        self.window.find.close();
    }

    pub(crate) fn dismiss_find(&mut self, tx: &mut rune::Tx) {
        self.release_find(Some(tx));
        self.window.find.close();
    }

    pub(crate) fn find(&mut self, step: FindStep) -> bool {
        self.ime_cancel();
        self.update_find(Some(step), None).1
    }

    pub(crate) fn poll_find(&mut self) -> (bool, bool) {
        self.update_find(None, None)
    }

    pub(crate) fn poll_find_tx(&mut self, tx: &mut rune::Tx) -> (bool, bool) {
        self.update_find(None, Some(tx))
    }

    fn find_target(&self) -> Option<Target> {
        let doc = self.window.active_document_id()?;
        if self.active_document() != Some(doc)
            || crate::workbench_chrome::is_primary_overlay_open(self.window)
            || crate::workbench_chrome::effective_surface(self.window)
                != crate::workbench_host::ActiveSurface::Document
        {
            return None;
        }
        let pane = self.window.active_pane_id(doc)?;
        let rev = self.workspace.document(doc)?.revision();
        Some(Target { doc, pane, rev })
    }

    fn update_find(&mut self, step: Option<FindStep>, tx: Option<&mut rune::Tx>) -> (bool, bool) {
        if !self.window.find.visible {
            return (false, false);
        }
        let Some(target) = self.find_target() else {
            self.close_find();
            return (true, false);
        };
        if self
            .window
            .find
            .scan
            .current
            .as_ref()
            .is_some_and(|old| old.target.doc != target.doc || old.target.pane != target.pane)
        {
            self.release_find(None);
            self.window.find.scan.reset();
            self.window.find.expanded = false;
        }
        let mut replacement_changed = false;
        if self.window.find.scan.replacing() {
            match self.poll_replacement(target, step, tx) {
                Progress::Waiting => return (false, false),
                Progress::Done(reveal) => return (true, reveal),
                Progress::Cancelled => replacement_changed = true,
            }
        }
        let Some(doc) = self.workspace.document_mut(target.doc) else {
            return (replacement_changed, false);
        };
        let text = doc.text().clone();
        let Some(pane) = doc.pane_mut(target.pane) else {
            return (false, false);
        };
        let (changed, range) = self.window.find.update(
            target,
            pane,
            &text,
            step,
            self.window.composition_doc().is_some(),
            self.window.editor_scroll_y.get(),
        );
        let reveal = range.is_some_and(|r| self.select_buffer_range(r, false));
        (replacement_changed || changed || reveal, reveal)
    }
}

// ── replace.rs ─────────────────────────────────────────────────────────────────
// Prepare a large replacement and its incremental parse on an immutable
// snapshot. Nothing in the live document changes until a guarded publish.

type ResultBatch = Result<Option<PreparedBulk>, ReplaceError>;

impl FindEdit {
    fn count(&self) -> usize {
        match self.scope {
            ReplaceScope::All => self.find.match_count(),
            ReplaceScope::Active => 1,
        }
    }

    fn background(&self) -> bool {
        self.text.len() > BACKGROUND_BYTES
            || self.count() > 2048
            || self.count().saturating_mul(self.replacement.len()) > BACKGROUND_BYTES
            || (self.find.options().regex && self.replacement.contains('$'))
    }

    pub(crate) fn prepare(&self, syntax: &SyntaxTree, cancelled: impl Fn() -> bool) -> ResultBatch {
        // Bound new replacement bytes independently of how much source
        // text is preserved. Large existing notes can still shrink in place.
        let limit = self
            .text
            .len()
            .max(pica_workspace::MAX_RESOURCE_TEXT_BYTES as usize);
        let edit = self.find.replace_batch_cancellable(
            &self.text,
            &self.replacement,
            self.scope,
            limit,
            &cancelled,
        )?;
        if cancelled() {
            return Err(ReplaceError::Cancelled);
        }
        Ok(edit.map(|change| PreparedBulk::new(syntax, change)))
    }
}

struct Guard {
    cancel: Arc<AtomicBool>,
    target: Target,
    selection: SelectionSet,
    replacement: Arc<str>,
    count: usize,
    all: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct Replacement {
    pending: Option<Guard>,
    worker: TaskSlot<ResultBatch>,
    // Zero reports an unchanged batch. The text input clears this on edit,
    // so feedback does not have to retain a second copy of the replacement.
    completed: Option<usize>,
}

impl Replacement {
    fn install_waker(&self, waker: rune::Waker) {
        self.worker.install_waker(waker);
    }

    fn reset(&mut self) {
        if self.pending.take().is_some() {
            self.worker.cancel();
        }
        self.completed = None;
    }
}

impl Search {
    pub(in crate::find) fn replacing(&self) -> bool {
        self.replace.pending.is_some()
    }

    pub(in crate::find) fn replaced(&self) -> Option<usize> {
        self.replace.completed
    }

    pub(in crate::find) fn replacement_changed(&mut self) {
        self.replace.reset();
    }
}

enum Progress {
    Waiting,
    Cancelled,
    Done(bool),
}

impl WindowViewMut<'_> {
    /// An outdated click may navigate but must never edit a different hit.
    #[cfg(test)]
    pub(crate) fn replace_match(&mut self, all: bool) -> bool {
        self.replace_match_inner(all, None)
    }

    /// An outdated click may navigate but must never edit a different hit.
    pub(crate) fn replace_match_tx(&mut self, all: bool, tx: &mut rune::Tx) -> bool {
        self.replace_match_inner(all, Some(tx))
    }

    fn replace_match_inner(&mut self, all: bool, tx: Option<&mut rune::Tx>) -> bool {
        if self.is_read_only() || self.window.find.scan.replacing() {
            return false;
        }
        self.window.caret_affinity = None;
        self.ime_cancel();
        let Some(target) = self.find_target() else {
            return false;
        };
        let Some(doc) = self.workspace.document_mut(target.doc) else {
            return false;
        };
        let text = doc.text().clone();
        let Some(pane) = doc.pane_mut(target.pane) else {
            return false;
        };
        let panel = &mut self.window.find;
        if !panel.can_replace(target.doc, target.pane, pane, target.rev, all) {
            return self.find(FindStep::Search);
        }
        let scope = if all {
            ReplaceScope::All
        } else {
            ReplaceScope::Active
        };
        let Some(edit) = panel.replacement_request(pane, &text, target.rev, scope) else {
            return false;
        };
        let guard = Guard {
            target: Target {
                rev: edit.revision,
                ..target
            },
            cancel: Arc::new(AtomicBool::new(false)),
            selection: pane.selections().clone(),
            replacement: edit.replacement.clone(),
            count: edit.count(),
            all,
        };
        panel.scan.replace.completed = None;
        if !edit.background() {
            let result = edit.prepare(doc.syntax(), || false);
            return self.publish_replacement(guard, result, tx);
        }
        let syntax = doc.syntax().clone();
        let stop = guard.cancel.clone();
        if panel
            .scan
            .replace
            .worker
            .start("pica-replace-document", move || {
                edit.prepare(&syntax, || stop.load(Ordering::Relaxed))
            })
            .is_ok()
        {
            panel.scan.replace.pending = Some(guard);
        } else {
            self.replacement_error("find.replace_failed", tx);
        }
        false
    }

    fn poll_replacement(
        &mut self,
        target: Target,
        step: Option<FindStep>,
        tx: Option<&mut rune::Tx>,
    ) -> Progress {
        let panel = &self.window.find;
        let Some(guard) = panel.scan.replace.pending.as_ref() else {
            return Progress::Cancelled;
        };
        let valid = guard.target == target
            && panel.expanded
            && panel.current(target)
            && panel.replacement.text == guard.replacement.as_ref()
            && step.is_none()
            && self.window.composition_doc().is_none()
            && !self.is_read_only()
            && self
                .workspace
                .document(target.doc)
                .and_then(|d| d.pane(target.pane))
                .is_some_and(|p| p.selections() == &guard.selection);
        let task = &mut self.window.find.scan.replace;
        if !valid {
            task.reset();
            return Progress::Cancelled;
        }
        let Some(result) = task.worker.poll() else {
            return Progress::Waiting;
        };
        let Some(guard) = task.pending.take() else {
            return Progress::Cancelled;
        };
        Progress::Done(self.publish_replacement(guard, result, tx))
    }

    fn publish_replacement(
        &mut self,
        guard: Guard,
        result: ResultBatch,
        tx: Option<&mut rune::Tx>,
    ) -> bool {
        let target = guard.target;
        let batch = match result {
            Ok(Some(edit)) => edit,
            Ok(None) => {
                // Replacing one identical hit should still advance the caret.
                if !guard.all && self.window.find.total > 1 {
                    return self.preview_after_replace(target);
                }
                self.window.find.scan.replace.completed = Some(0);
                return false;
            }
            Err(ReplaceError::Cancelled) => return false,
            Err(ReplaceError::TooLarge) => {
                return self.replacement_error("find.replacement_too_large", tx);
            }
            Err(ReplaceError::Invalid(_)) => {
                return self.replacement_error("find.replace_failed", tx);
            }
        };
        let Some(doc) = self.workspace.document_mut(target.doc) else {
            return false;
        };
        if doc
            .commit_bulk(Some(target.pane), batch, target.rev)
            .is_err()
        {
            return self.replacement_error("find.replace_failed", tx);
        }
        self.note_document_mutated(target.doc);
        let reveal = self.preview_after_replace(target);
        self.window.find.scan.replace.completed = Some(guard.count);
        reveal
    }

    // Keep the next hit ready for another replacement. If the user closes
    // the panel instead, typing resumes just after the replacement.
    fn preview_after_replace(&mut self, target: Target) -> bool {
        if self.window.find.active.is_some()
            && let Some(pane) = self
                .workspace
                .document(target.doc)
                .and_then(|doc| doc.pane(target.pane))
            && let [selection] = pane.selections().selections()
        {
            let end = selection.end();
            self.select_buffer_range(end..end, false);
        }
        self.find(FindStep::Search)
    }

    fn replacement_error(&mut self, key: &str, tx: Option<&mut rune::Tx>) -> bool {
        let toasts = &mut self.window.sub.toasts;
        let now = tx
            .as_deref()
            .map_or_else(|| toasts.last_clock(), rune::Tx::clock);
        toasts.push_error(crate::i18n::tr(key), now, tx);
        false
    }
}
