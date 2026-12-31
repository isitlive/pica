//! Clipboard, export, save, and guarded-dismiss actions for the Z-axis
//! floating rich-block draft editor.

use pica_workspace::DocumentId;
use rune::Tx;

use crate::i18n::tr;
use crate::rich_islands::{render_math_svg, render_mermaid_svg};
use crate::state::WorkbenchState;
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
    let Some((dirty, already_confirming, is_image_preview)) =
        state.windows.get(window_key).map(|w| {
            (
                w.sub
                    .rich_editor
                    .active
                    .as_ref()
                    .is_some_and(RichBlockDraft::is_dirty),
                w.sub.rich_editor.confirming_discard,
                w.sub.rich_editor.image_preview.is_some(),
            )
        })
    else {
        return;
    };
    if is_image_preview || !dirty || (allow_confirm_toggle && already_confirming) {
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
