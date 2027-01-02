//! Z-axis in-app floating draft editor for atomic rich blocks in Live WYSIWYG mode:
//! block math (`$$ ... $$`) and Mermaid diagrams (```` ```mermaid ````).
//!
//! Guarantees two strict invariants:
//! 1. **Zero document reflow**: renders on `ActiveModalLayer::RichBlockEditor`
//!    above the frozen document viewport instead of docking a side/bottom split.
//! 2. **Draft-only commit + debounced preview**: typing mutates only an isolated
//!    `rune::TextEdit` draft buffer with 350 ms idle preview debouncing; the
//!    underlying Markdown `DocumentSession` is written ONLY when the user
//!    explicitly clicks Apply (`⌘↵`).

pub(crate) mod actions;
pub(crate) mod guard;
pub(crate) mod image_preview;
mod markdown;
pub(crate) mod mermaid_preview;
pub(crate) mod view;

use std::ops::Range;

use pica_buffer::{BufferOffset, Revision, TextEdit as BufTextEdit, Transaction, UndoPolicy};
use pica_editor::{PaneId, ProjectionPolicy};
use pica_workspace::DocumentId;
use rune::{TextEdit, Tx};

use crate::i18n::tr;
use crate::state::WorkbenchState;

pub(crate) use self::actions::{
    apply_and_save_rich_editor, copy_image_to_clipboard, copy_rich_editor_draft,
    delete_rich_editor_block, delete_rich_range_in_window, delete_rich_range_verified_in_window,
    export_rich_editor_draft, force_discard_rich_editor, keep_editing_rich_editor,
    request_dismiss_rich_editor,
};
pub(crate) use self::image_preview::{
    ImagePreviewState, open_image_preview_at, open_image_preview_in_window,
};
use self::markdown::{build_draft_at, find_atomic_node_at, format_prefixed_fenced, min_fence_len};
pub(crate) use self::markdown::{
    effective_image_size, has_closing_code_fence, has_closing_math_fence, rewrite_html_img,
};
pub(crate) use self::mermaid_preview::{
    MermaidPreviewState, copy_mermaid_preview_source, open_mermaid_preview_at,
};

/// Idle delay (seconds) before re-rendering the Math / Mermaid preview inside
/// the floating editor after typing pauses, keeping CPU/GPU churn minimal.
pub(crate) const PREVIEW_DEBOUNCE_SECS: f64 = 0.35;

/// Active draft kind owned by [`RichBlockDraft`].
#[derive(Clone, Debug)]
pub(crate) enum RichDraftKind {
    Math {
        source: TextEdit,
        original: String,
        line_prefix: String,
        eq_label: Option<String>,
        last_seen_source: String,
        preview_source: String,
        preview_dirty_since: Option<f64>,
    },
    Mermaid {
        source: TextEdit,
        original: String,
        line_prefix: String,
        fence_char: char,
        fence_len: usize,
        info_string: String,
        last_seen_source: String,
        preview_source: String,
        preview_dirty_since: Option<f64>,
    },
}

/// Active Z-axis floating editor draft session targeting one atomic rich block.
#[derive(Debug)]
pub(crate) struct RichBlockDraft {
    pub(crate) doc_id: DocumentId,
    pub(crate) pane_id: PaneId,
    pub(crate) base_revision: Revision,
    pub(crate) block_index: usize,
    pub(crate) replace_range: Range<BufferOffset>,
    pub(crate) kind: RichDraftKind,
}

impl RichBlockDraft {
    #[must_use]
    pub(crate) fn is_dirty(&self) -> bool {
        match &self.kind {
            RichDraftKind::Math {
                source, original, ..
            }
            | RichDraftKind::Mermaid {
                source, original, ..
            } => source.text.as_str() != original,
        }
    }

    #[must_use]
    pub(crate) fn is_preview_pending(&self) -> bool {
        match &self.kind {
            RichDraftKind::Math {
                source,
                preview_source,
                ..
            }
            | RichDraftKind::Mermaid {
                source,
                preview_source,
                ..
            } => source.text.as_str() != preview_source.as_str(),
        }
    }

    #[must_use]
    pub(crate) fn title(&self) -> String {
        match &self.kind {
            RichDraftKind::Math { .. } => tr("editor.rich_editor_math"),
            RichDraftKind::Mermaid { .. } => tr("editor.rich_editor_mermaid"),
        }
    }

    /// Reconstructs the exact replacement Markdown slice to write back on Apply.
    #[must_use]
    pub(crate) fn build_replacement(&self) -> String {
        match &self.kind {
            RichDraftKind::Math {
                source,
                line_prefix,
                ..
            } => format_prefixed_fenced(line_prefix, "$$", "$$", source.text.as_str()),
            RichDraftKind::Mermaid {
                source,
                line_prefix,
                fence_char,
                fence_len,
                info_string,
                ..
            } => {
                let len = (*fence_len)
                    .max(3)
                    .max(min_fence_len(source.text.as_str(), *fence_char));
                let delim: String = std::iter::repeat_n(*fence_char, len).collect();
                let open = format!("{delim}{info_string}");
                format_prefixed_fenced(line_prefix, &open, &delim, source.text.as_str())
            }
        }
    }

    #[must_use]
    pub(crate) fn copy_payload(&self) -> String {
        match &self.kind {
            RichDraftKind::Math { source, .. } | RichDraftKind::Mermaid { source, .. } => {
                source.text.as_str().to_owned()
            }
        }
    }
}

/// Default preview/total height split ratio for the Mermaid floating editor card.
pub(crate) const DEFAULT_MERMAID_SPLIT_RATIO: f32 = 0.56;
/// Default preview/total height split ratio for the Math floating editor card.
pub(crate) const DEFAULT_MATH_SPLIT_RATIO: f32 = 0.44;
/// Allowed vertical split range (`[min, max]` fraction of usable body height).
pub(crate) const MIN_SPLIT_RATIO: f32 = 0.22;
pub(crate) const MAX_SPLIT_RATIO: f32 = 0.78;

/// Per-window controller for the Z-axis floating atomic-block editor and
/// card-style image preview modal.
pub(crate) struct RichBlockEditorState {
    pub(crate) active: Option<RichBlockDraft>,
    pub(crate) image_preview: Option<ImagePreviewState>,
    pub(crate) mermaid_preview: Option<MermaidPreviewState>,
    pub(crate) mermaid_zoom: rune_kit::ZoomPan,
    pub(crate) mermaid_split_ratio: f32,
    pub(crate) math_split_ratio: f32,
    /// Inline confirmation guard when the user tries to close a dirty draft.
    pub(crate) confirming_discard: bool,
}

impl Default for RichBlockEditorState {
    fn default() -> Self {
        Self {
            active: None,
            image_preview: None,
            mermaid_preview: None,
            mermaid_zoom: rune_kit::ZoomPan::new(),
            mermaid_split_ratio: DEFAULT_MERMAID_SPLIT_RATIO,
            math_split_ratio: DEFAULT_MATH_SPLIT_RATIO,
            confirming_discard: false,
        }
    }
}

impl RichBlockEditorState {
    #[must_use]
    pub(crate) fn is_open(&self) -> bool {
        self.active.is_some() || self.image_preview.is_some() || self.mermaid_preview.is_some()
    }

    #[must_use]
    pub(crate) fn active_range_for(&self, doc_id: DocumentId) -> Option<Range<BufferOffset>> {
        self.active
            .as_ref()
            .filter(|d| d.doc_id == doc_id)
            .map(|d| d.replace_range.clone())
    }

    pub(crate) fn cancel(&mut self) {
        self.active = None;
        self.image_preview = None;
        self.mermaid_preview = None;
        self.confirming_discard = false;
    }

    /// Advances the 350 ms idle preview debounce for Math & Mermaid drafts and
    /// polls background full-resolution decoding for the image preview card.
    pub(crate) fn poll_debounce(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(preview) = self.image_preview.as_mut() {
            changed |= preview.poll(tx);
        }
        let Some(draft) = self.active.as_mut() else {
            return changed;
        };
        match &mut draft.kind {
            RichDraftKind::Math {
                source,
                last_seen_source,
                preview_source,
                preview_dirty_since,
                ..
            }
            | RichDraftKind::Mermaid {
                source,
                last_seen_source,
                preview_source,
                preview_dirty_since,
                ..
            } => {
                if source.text.as_str() != last_seen_source.as_str() {
                    *last_seen_source = source.text.as_str().to_owned();
                    *preview_dirty_since = Some(now);
                    tx.wake_at(now + PREVIEW_DEBOUNCE_SECS);
                    return changed;
                }
                if let Some(since) = *preview_dirty_since {
                    if now - since >= PREVIEW_DEBOUNCE_SECS {
                        *preview_source = last_seen_source.clone();
                        *preview_dirty_since = None;
                        return true;
                    }
                    tx.wake_at(since + PREVIEW_DEBOUNCE_SECS);
                }
                changed
            }
        }
    }
}

/// Returns the buffer range when `offset` sits inside a closed atomic rich block
/// in `LiveWysiwyg` mode.
#[must_use]
pub(crate) fn atomic_rich_block_range_at(
    doc: &pica_editor::DocumentSession,
    offset: BufferOffset,
    math_enabled: bool,
    mermaid_enabled: bool,
    media_enabled: bool,
) -> Option<Range<BufferOffset>> {
    let syntax = doc.syntax();
    let idx = syntax.top_level_index_at(offset)?;
    let top = syntax.top_level_block(idx)?;
    find_atomic_node_at(
        doc,
        idx,
        &top,
        offset,
        math_enabled,
        mermaid_enabled,
        media_enabled,
    )
}

/// Opens the Z-axis floating draft editor directly inside a borrowed window +
/// workspace (used by both icon buttons and keyboard `Enter` in `input.rs`).
pub(crate) fn open_rich_editor_in_window(
    window: &mut crate::state::WindowState,
    workspace: &mut pica_workspace::WorkspaceSession,
    block_index: usize,
    target_offset: BufferOffset,
    tx: &mut Tx,
) -> bool {
    let Some(doc_id) = window.active_document_id() else {
        return false;
    };
    let Some(pane_id) = window.active_pane_id(doc_id) else {
        return false;
    };
    let Some(doc) = workspace.document(doc_id) else {
        return false;
    };
    let Some(pane) = doc.pane(pane_id) else {
        return false;
    };
    if pane.projection() != ProjectionPolicy::LiveWysiwyg {
        return false;
    }
    let (math_enabled, mermaid_enabled, media_enabled) = (true, true, true);
    let doc_rel = workspace
        .document_path(doc_id)
        .map_or_else(String::new, |p| p.as_str().to_owned());
    let eq_numbers = window
        .snapshot_cache
        .borrow()
        .get(&(doc_id, pane_id))
        .and_then(|c| c.doc_meta.borrow().clone())
        .map(|m| (*m.math_block_numbers).clone())
        .unwrap_or_default();

    let Some(top) = doc.syntax().top_level_block(block_index) else {
        return false;
    };
    let Some(draft) = build_draft_at(
        doc,
        doc_id,
        pane_id,
        block_index,
        &top,
        target_offset,
        math_enabled,
        mermaid_enabled,
        media_enabled,
        &doc_rel,
        &eq_numbers,
    ) else {
        let embeds = crate::rich_islands::detect_in_range(
            doc,
            ProjectionPolicy::LiveWysiwyg,
            block_index..block_index + 1,
        );
        let chosen = embeds
            .iter()
            .find(|e| target_offset >= e.node_range.start && target_offset <= e.node_range.end)
            .cloned()
            .or_else(|| {
                (embeds.len() == 1)
                    .then(|| embeds.into_iter().next())
                    .flatten()
            });
        if let Some(embed) = chosen {
            window.cancel_composition_in(workspace);
            return open_image_preview_in_window(
                window,
                workspace,
                None,
                doc_id,
                &embed.destination,
                &embed.alt,
                Some(embed.node_range),
                tx,
            );
        }
        return false;
    };
    if !window.sub.rich_editor.is_open() {
        crate::window::shortcuts::capture_overlay_origin(window, tx);
    }
    window.dismiss_competing_transient_modals(Some(
        crate::ui_layers::ActiveModalLayer::RichBlockEditor,
    ));
    window.cancel_composition_in(workspace);
    window.sub.rich_editor.image_preview = None;
    window.sub.rich_editor.mermaid_preview = None;
    window.sub.rich_editor.mermaid_zoom = rune_kit::ZoomPan::new();
    window.sub.rich_editor.confirming_discard = false;
    window.sub.rich_editor.active = Some(draft);
    tx.focus_when_shown_in("rich-editor-source", "input", false);
    true
}

/// Opens the floating Math / Mermaid editor for the atomic block at the active caret.
pub(crate) fn open_rich_editor_at_caret(
    window_view: &mut crate::state::WindowViewMut<'_>,
    tx: &mut Tx,
) -> bool {
    let Some(doc_id) = window_view.window.active_document_id() else {
        return false;
    };
    let Some(pane_id) = window_view.window.active_pane_id(doc_id) else {
        return false;
    };
    let target = window_view.workspace.document(doc_id).and_then(|doc| {
        let pane = doc.pane(pane_id)?;
        if pane.projection() != ProjectionPolicy::LiveWysiwyg {
            return None;
        }
        let caret = pane.selections().primary().head;
        let block_index = doc.syntax().top_level_index_at(caret)?;
        Some((block_index, caret))
    });
    let Some((block_index, caret)) = target else {
        return false;
    };
    open_rich_editor_in_window(
        window_view.window,
        window_view.workspace,
        block_index,
        caret,
        tx,
    )
}

/// Opens the Z-axis floating draft editor for the atomic rich block containing
/// `target_offset` in the active document.
pub(crate) fn open_rich_editor_at(
    state: &mut WorkbenchState,
    window_key: &str,
    block_index: usize,
    target_offset: BufferOffset,
    tx: &mut Tx,
) -> bool {
    let Some(window) = state.windows.get_mut(window_key) else {
        return false;
    };
    open_rich_editor_in_window(window, &mut state.workspace, block_index, target_offset, tx)
}

/// Applies the active floating editor draft as ONE atomic document transaction
/// and closes the overlay.
pub(crate) fn apply_rich_editor_draft(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) -> bool {
    let Some((doc_id, pane_id, base_revision, replace_range, dirty, replacement)) = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.rich_editor.active.as_ref())
        .map(|d| {
            (
                d.doc_id,
                d.pane_id,
                d.base_revision,
                d.replace_range.clone(),
                d.is_dirty(),
                d.build_replacement(),
            )
        })
    else {
        return false;
    };
    if !dirty {
        dismiss_rich_editor(state, window_key, tx);
        return true;
    }
    let commit_res = state
        .workspace
        .document_mut(doc_id)
        .ok_or_else(|| "document closed".to_owned())
        .and_then(|doc| {
            if doc.revision() != base_revision {
                return Err(tr("editor.rich_editor_conflict"));
            }
            let end_bound = doc.text().end();
            if replace_range.start > replace_range.end || replace_range.end > end_bound {
                return Err(tr("editor.rich_editor_conflict"));
            }
            let edit_tx = Transaction::new(vec![BufTextEdit::replace(replace_range, replacement)])
                .with_undo_policy(UndoPolicy::Boundary);
            doc.commit(
                Some(pane_id),
                &edit_tx,
                Some(base_revision),
                crate::state::monotonic_now_timestamp(),
            )
            .map_err(|err| err.to_string())?;
            doc.break_undo_step();
            Ok(())
        });

    match commit_res {
        Ok(()) => {
            if let Some(w) = state.windows.get_mut(window_key) {
                w.sub.rich_editor.cancel();
                crate::window::shortcuts::restore_surface_focus(w, tx);
            }
            state.notify_document_mutated(window_key, doc_id);
            true
        }
        Err(msg) => {
            state.toast_warning(window_key, msg, tx);
            false
        }
    }
}

/// Cancels the floating draft editor (immediately when clean, or via inline
/// discard confirmation when dirty) and restores surface focus.
pub(crate) fn dismiss_rich_editor(state: &mut WorkbenchState, window_key: &str, tx: &mut Tx) {
    request_dismiss_rich_editor(state, window_key, true, tx);
}
