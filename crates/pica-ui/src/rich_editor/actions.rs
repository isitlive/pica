//! Clipboard, export, save, and guarded-dismiss actions for the Z-axis
//! floating rich-block draft editor.

use std::ops::Range;

use pica_buffer::{
    BufferOffset, Revision, Rope, TextEdit as BufTextEdit, TextSource as _, Transaction, UndoPolicy,
};
use pica_editor::PaneId;
use pica_workspace::DocumentId;
use rune::Tx;

use crate::i18n::{tr, tr_fmt};
use crate::rich_islands::{render_math_svg, render_mermaid_svg};
use crate::state::{WindowHost as _, WorkbenchState};
use crate::theme::WorkbenchTheme;

use super::{RichBlockDraft, RichDraftKind, apply_rich_editor_draft};

/// Requests closing the floating draft editor.
///
/// Clean drafts close immediately and restore prior surface focus. Dirty drafts
/// enter an inline discard-confirmation state on the first request (e.g.
/// backdrop click, Cancel, or first `Escape`), and confirm discard if triggered
/// a second time while confirmation is already active.
pub(crate) fn request_dismiss_rich_editor(
    state: &mut WorkbenchState,
    window_key: &str,
    allow_confirm_toggle: bool,
    tx: &mut Tx,
) {
    let Some((dirty, already_confirming, is_preview)) = state.windows.get(window_key).map(|w| {
        (
            w.sub
                .rich_editor
                .active
                .as_ref()
                .is_some_and(RichBlockDraft::is_dirty),
            w.sub.rich_editor.confirming_discard,
            w.sub.rich_editor.image_preview.is_some()
                || w.sub.rich_editor.mermaid_preview.is_some(),
        )
    }) else {
        return;
    };
    if is_preview || !dirty || (allow_confirm_toggle && already_confirming) {
        force_discard_rich_editor(state, window_key, tx);
        return;
    }
    if let Some(w) = state.windows.get_mut(window_key) {
        w.sub.rich_editor.confirming_discard = true;
    }
    tx.focus_when_shown("rich-editor-confirm-discard", false);
}

/// Immediately discards the active floating draft without mutating the document
/// and restores focus via `overlay_return_focus`.
pub(crate) fn force_discard_rich_editor(state: &mut WorkbenchState, window_key: &str, tx: &mut Tx) {
    if let Some(w) = state.windows.get_mut(window_key) {
        w.sub.rich_editor.cancel();
        crate::window::shortcuts::restore_surface_focus(w, tx);
    }
}

/// Dismisses the inline discard confirmation strip and returns keyboard focus
/// to the active draft input field.
pub(crate) fn keep_editing_rich_editor(state: &mut WorkbenchState, window_key: &str, tx: &mut Tx) {
    let has_active = state.windows.get_mut(window_key).is_some_and(|w| {
        w.sub.rich_editor.confirming_discard = false;
        w.sub.rich_editor.active.is_some()
    });
    if has_active {
        tx.focus_when_shown_in("rich-editor-source", "input", false);
    }
}

/// Applies the active draft (if dirty) and immediately triggers document save
/// (`Cmd+S` / `Ctrl+S` inside `rich-editor-dialog`).
pub(crate) fn apply_and_save_rich_editor(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) {
    let has_draft = state
        .windows
        .get(window_key)
        .is_some_and(|w| w.sub.rich_editor.active.is_some());
    if has_draft {
        let dirty = state
            .windows
            .get(window_key)
            .and_then(|w| w.sub.rich_editor.active.as_ref())
            .is_some_and(RichBlockDraft::is_dirty);
        if dirty {
            if !apply_rich_editor_draft(state, window_key, tx) {
                return;
            }
        } else {
            force_discard_rich_editor(state, window_key, tx);
        }
    }
    crate::workbench_host::save_active_document_with_feedback(state, window_key, tx);
}

/// Copies the current draft source into the system clipboard and flashes a toast.
pub(crate) fn copy_rich_editor_draft(state: &mut WorkbenchState, window_key: &str, tx: &mut Tx) {
    let Some(payload) = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.rich_editor.active.as_ref())
        .map(RichBlockDraft::copy_payload)
    else {
        return;
    };
    tx.copy(payload);
    if let Some(w) = state.windows.get_mut(window_key) {
        w.sub
            .toasts
            .push_success(tr("editor.copied_code"), tx.clock(), Some(tx));
    }
}

/// Copies an image's bitmap/PNG pixels to the OS clipboard, preferring the
/// already-decoded in-memory [`MediaIslandStore`] cache so the UI thread avoids
/// synchronous disk reads on cached images, falling back to local PNG bytes only
/// on a cache miss.
pub(crate) fn copy_image_to_clipboard(
    state: &mut WorkbenchState,
    window_key: &str,
    doc_id: DocumentId,
    dest: &str,
    tx: &mut Tx,
) -> bool {
    let trimmed = dest.trim();
    let doc_path = state.workspace.document_path(doc_id).cloned();
    let doc_rel = doc_path
        .as_ref()
        .map_or_else(String::new, |p| p.as_str().to_owned());

    // 1. Zero-disk-I/O fast path: use already-decoded in-memory pixels from MediaIslandStore.
    let mut clipboard_img = state
        .app
        .islands
        .media
        .snapshot(&doc_rel, trimmed)
        .and_then(|slot| match slot {
            crate::rich_islands::MediaSlot::ImageReady { pixels, .. } => pixels
                .to_rgba()
                .and_then(|(w, h, rgba)| rune::ClipboardImage::from_rgba(w, h, &rgba)),
            _ => None,
        });

    // 2. Cold-cache fallback: local PNG bytes on disk.
    if clipboard_img.is_none() {
        clipboard_img = doc_path.as_ref().and_then(|dp| {
            let rel = crate::rich_islands::local_destination(trimmed)?;
            let abs = state.workspace.media_files(dp).resolve_local_preview(rel)?;
            let meta = std::fs::metadata(&abs).ok()?;
            if meta.len() > crate::rich_islands::MAX_ENCODED_IMAGE_BYTES {
                return None;
            }
            let bytes = std::fs::read(&abs).ok()?;
            rune::ClipboardImage::from_png(bytes)
        });
    }

    if let Some(img) = clipboard_img {
        tx.copy_rich(rune::ClipboardContent::default().with_image(img));
        if let Some(w) = state.windows.get_mut(window_key) {
            w.sub
                .toasts
                .push_success(tr("editor.copied_image"), tx.clock(), Some(tx));
        }
        true
    } else {
        state.toast_warning(window_key, tr("editor.copy_image_unavailable"), tx);
        false
    }
}

/// Computes the clean deletion byte range for a block-level rich object,
/// collapsing its paired separator blank line so removing a standalone image,
/// block formula, Mermaid diagram, or code fence never leaves stray double
/// blank lines while leaving inline / container-prefixed spans untouched.
#[must_use]
pub(crate) fn clean_block_delete_range(
    rope: &Rope,
    range: Range<BufferOffset>,
) -> Range<BufferOffset> {
    let len = rope.end().get();
    let start = range.start.get().min(len);
    let mut end = range.end.get().clamp(start, len);
    // Normalize block ranges that include their own trailing newline (e.g. CST
    // `MathBlock` / `FencedCodeBlock`) so line-boundary and blank-line cleanup
    // behaves identically to ranges without a trailing newline (e.g. `MediaEmbed`).
    while end > start {
        let ch = rope.slice(BufferOffset::new(end - 1)..BufferOffset::new(end));
        if matches!(ch.as_ref(), "\n" | "\r") {
            end -= 1;
        } else {
            break;
        }
    }
    if start == end {
        return BufferOffset::new(start)..BufferOffset::new(range.end.get().clamp(start, len));
    }
    let starts_line = start == 0
        || rope
            .slice(BufferOffset::new(start - 1)..BufferOffset::new(start))
            .as_ref()
            == "\n";
    let ends_line = end == len || {
        let next_end = (end + 1).min(len);
        matches!(
            rope.slice(BufferOffset::new(end)..BufferOffset::new(next_end))
                .as_ref(),
            "\n" | "\r"
        )
    };
    if !starts_line || !ends_line {
        return BufferOffset::new(start)..BufferOffset::new(end);
    }

    let next_nl_len = |pos: usize| -> usize {
        if pos >= len {
            return 0;
        }
        let s2 = rope.slice(BufferOffset::new(pos)..BufferOffset::new((pos + 2).min(len)));
        if s2.as_ref().starts_with("\r\n") {
            2
        } else if s2.as_ref().starts_with('\n') {
            1
        } else {
            0
        }
    };
    let prev_nl_len = |pos: usize| -> usize {
        if pos == 0 {
            return 0;
        }
        let s2 = rope.slice(BufferOffset::new(pos.saturating_sub(2))..BufferOffset::new(pos));
        if s2.as_ref().ends_with("\r\n") {
            2
        } else if s2.as_ref().ends_with('\n') {
            1
        } else {
            0
        }
    };

    let nl1 = next_nl_len(end);
    let after_own_nl = end + nl1;
    let (del_start, del_end) = if after_own_nl < len {
        let nl2 = next_nl_len(after_own_nl);
        if nl2 > 0 {
            let p1 = prev_nl_len(start);
            let p2 = prev_nl_len(start.saturating_sub(p1));
            if start == 0 || (p1 > 0 && p2 > 0) {
                (start, after_own_nl + nl2)
            } else {
                (start, after_own_nl)
            }
        } else {
            (start, after_own_nl)
        }
    } else if start > 0 {
        let p1 = prev_nl_len(start);
        let p2 = prev_nl_len(start.saturating_sub(p1));
        if p1 > 0 && p2 > 0 {
            (start - p1, len)
        } else {
            (start, len)
        }
    } else {
        (0, len)
    };
    BufferOffset::new(del_start)..BufferOffset::new(del_end)
}

/// Deletes a rich block or inline math/image range as ONE atomic undoable
/// transaction (`UndoPolicy::Boundary`), validating `target_range`'s live byte
/// content hash against `expected_content_hash` and reading the live
/// `doc.revision()` at invocation time so memoized blocks remain deletable
/// across edits to unrelated blocks.
#[allow(clippy::too_many_arguments)]
pub(crate) fn delete_rich_range_verified_in_window(
    state: &mut WorkbenchState,
    window_key: &str,
    doc_id: DocumentId,
    pane_id: PaneId,
    expected_content_hash: u64,
    target_range: Range<BufferOffset>,
    is_block_node: bool,
    tx: &mut Tx,
) -> bool {
    let live_rev = {
        let Some(doc) = state.workspace.document(doc_id) else {
            return false;
        };
        let end_bound = doc.text().end();
        if target_range.start >= target_range.end || target_range.end > end_bound {
            return false;
        }
        let slice = doc.text().slice(target_range.clone());
        let mut h = 0xcbf2_9ce4_8422_2325_u64;
        for &b in slice.as_bytes() {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
        if h != expected_content_hash {
            return false;
        }
        doc.revision()
    };
    delete_rich_range_in_window(
        state,
        window_key,
        doc_id,
        pane_id,
        live_rev,
        target_range,
        is_block_node,
        tx,
    )
}

/// Deletes a rich block or inline math/image range as ONE atomic undoable
/// transaction (`UndoPolicy::Boundary`), closes any active rich editor or
/// image popover, returns focus to the document editor, and flashes a quiet
/// undo-hint toast.
#[allow(clippy::too_many_arguments)]
pub(crate) fn delete_rich_range_in_window(
    state: &mut WorkbenchState,
    window_key: &str,
    doc_id: DocumentId,
    pane_id: PaneId,
    expected_revision: Revision,
    target_range: Range<BufferOffset>,
    is_block_node: bool,
    tx: &mut Tx,
) -> bool {
    let caret_after = {
        let Some(doc) = state.workspace.document_mut(doc_id) else {
            return false;
        };
        if doc.revision() != expected_revision {
            return false;
        }
        if doc
            .pane(pane_id)
            .is_some_and(|pane| pane.projection().is_read_only())
        {
            return false;
        }
        let end_bound = doc.text().end();
        if target_range.start >= target_range.end || target_range.end > end_bound {
            return false;
        }
        let del_range = if is_block_node {
            clean_block_delete_range(doc.text(), target_range)
        } else {
            target_range
        };
        let caret = del_range.start;
        let edit_tx = Transaction::new(vec![BufTextEdit::replace(del_range, String::new())])
            .with_undo_policy(UndoPolicy::Boundary);
        if doc
            .commit(
                Some(pane_id),
                &edit_tx,
                Some(expected_revision),
                crate::state::monotonic_now_timestamp(),
            )
            .is_err()
        {
            return false;
        }
        doc.break_undo_step();
        caret
    };

    if let Some(w) = state.windows.get_mut(window_key) {
        w.sub.rich_editor.cancel();
        w.sub.clear_popover();
        w.image_resize_preview = None;
        w.sub.toasts.push_success(
            tr_fmt!(
                "editor.deleted_block",
                modifier => pica_workbench::i18n::PRIMARY_MODIFIER_LABEL
            ),
            tx.clock(),
            Some(tx),
        );
    }
    state.route(window_key, |w| {
        if w.active_document() == Some(doc_id) {
            w.select_buffer_range(caret_after..caret_after, false);
        }
    });
    state.notify_document_mutated(window_key, doc_id);
    tx.focus(state.active_editor_key(window_key), false);
    true
}

/// Deletes the rich block currently open in `RichBlockEditor` (Math / Mermaid).
pub(crate) fn delete_rich_editor_block(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) -> bool {
    let Some((doc_id, pane_id, base_revision, replace_range)) = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.rich_editor.active.as_ref())
        .map(|d| {
            (
                d.doc_id,
                d.pane_id,
                d.base_revision,
                d.replace_range.clone(),
            )
        })
    else {
        return false;
    };
    delete_rich_range_in_window(
        state,
        window_key,
        doc_id,
        pane_id,
        base_revision,
        replace_range,
        true,
        tx,
    )
}

/// Exports the active floating editor draft as SVG (Math / Mermaid).
pub(crate) fn export_rich_editor_draft(
    state: &mut WorkbenchState,
    window_key: &str,
    theme: WorkbenchTheme,
    tx: &mut Tx,
) {
    enum ExportJob {
        Math(usize, String),
        Mermaid(usize, String),
    }
    let Some(job) = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.rich_editor.active.as_ref())
        .map(|draft| {
            let idx = draft.block_index + 1;
            match &draft.kind {
                RichDraftKind::Math { source, .. } => ExportJob::Math(idx, source.text.to_string()),
                RichDraftKind::Mermaid { source, .. } => {
                    ExportJob::Mermaid(idx, source.text.to_string())
                }
            }
        })
    else {
        return;
    };
    match job {
        ExportJob::Math(idx, src) => match render_math_svg(&src, true, 18.0, theme.ink) {
            Ok(svg) => crate::native_export::export_svg_file(
                svg,
                format!("formula-{idx}.svg"),
                window_key.to_owned(),
                tx,
            ),
            Err(err) => state.toast_warning(window_key, err.to_string(), tx),
        },
        ExportJob::Mermaid(idx, src) => match render_mermaid_svg(&src, theme) {
            Ok(svg) => crate::native_export::export_svg_file(
                svg,
                format!("diagram-{idx}.svg"),
                window_key.to_owned(),
                tx,
            ),
            Err(err) => state.toast_warning(window_key, err, tx),
        },
    }
}
