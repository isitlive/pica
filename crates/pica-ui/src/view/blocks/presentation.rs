//! Presentation changes belong to the document revision whose controls were drawn.
use std::ops::Range;

use pica_buffer::{BufferOffset, Revision};
use pica_workspace::{DocumentId, SidecarError};
use rune::Tx;

use crate::i18n::tr;
use crate::sidecar_host::{SidecarDocRef, SidecarHost};
use crate::state::{WindowHost as _, WorkbenchState};

/// Outcome of attempting to persist a presentation change to the workspace sidecar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) enum PresentationWriteOutcome {
    /// Persisted cleanly to the workspace sidecar store.
    Persisted,
    /// Sidecar is unavailable or disabled (non-workspace / read-only preview).
    Unavailable,
    /// Workspace sidecar is mounted, but reading/writing the shard failed.
    Error,
}

/// Reading and writing presentation must have the same failure semantics.
pub(in crate::view) fn write_presentation(
    host: &mut WorkbenchState,
    window: &str,
    id: DocumentId,
    tx: &mut Tx,
    write: impl FnOnce(&mut SidecarHost, SidecarDocRef<'_>) -> Result<(), SidecarError>,
) -> PresentationWriteOutcome {
    if !host.is_workspace_session(window) {
        return PresentationWriteOutcome::Unavailable;
    }
    let Some(mut ctx) = host.window_ctx(window) else {
        return PresentationWriteOutcome::Unavailable;
    };
    if !ctx.window.sub.sidecar.has_store() {
        return PresentationWriteOutcome::Unavailable;
    }
    let (Some(path), Some(doc)) = (ctx.workspace.document_path(id), ctx.workspace.document(id))
    else {
        return PresentationWriteOutcome::Unavailable;
    };
    let target = SidecarDocRef {
        doc_id: id,
        doc_rel: path.as_str(),
        doc,
    };
    if let Err(e) = write(&mut ctx.window.sub.sidecar, target) {
        let message = match e {
            SidecarError::InvalidData { .. } => tr("documents.presentation_error"),
            _ => tr("documents.presentation_save_error"),
        };
        ctx.toast_error(message, tx.clock(), Some(tx));
        return PresentationWriteOutcome::Error;
    }
    PresentationWriteOutcome::Persisted
}

#[derive(Clone)]
pub(in crate::view) struct BlockControl {
    pub id: DocumentId,
    pub revision: Revision,
    pub fold_key: Option<String>,
}

pub(in crate::view) enum DisplayChange {
    CodeWrap(bool, usize),
    CodeFold(bool, usize),
    Callout(bool),
    Custom(bool),
    HeadingSection {
        collapsed: bool,
        body_range: Range<BufferOffset>,
        heading_end: BufferOffset,
    },
}

impl BlockControl {
    pub(in crate::view) fn apply(
        &self,
        host: &mut WorkbenchState,
        window: &str,
        block: usize,
        change: DisplayChange,
        tx: &mut Tx,
    ) {
        let block_valid = host
            .workspace
            .document(self.id)
            .is_some_and(|doc| match &change {
                DisplayChange::HeadingSection { .. } => {
                    doc.syntax().top_level_kind(block) == Some(pica_markdown::SyntaxKind::Heading)
                }
                DisplayChange::Callout(_) => matches!(
                    doc.syntax().top_level_kind(block),
                    Some(
                        pica_markdown::SyntaxKind::Callout | pica_markdown::SyntaxKind::BlockQuote
                    )
                ),
                DisplayChange::CodeWrap(_, _)
                | DisplayChange::CodeFold(_, _)
                | DisplayChange::Custom(_) => doc.syntax().top_level_block(block).is_some(),
            });
        if host.active_doc_id(window) != Some(self.id) || !block_valid {
            return;
        }
        // When collapsing a heading section whose body currently contains the
        // caret or selection, snap the caret cleanly to the end of the heading
        // line so auto-peek never blocks an explicit collapse click.
        if let DisplayChange::HeadingSection {
            collapsed: true,
            ref body_range,
            heading_end,
        } = change
        {
            let (live_body, live_heading_end) = host
                .workspace
                .document(self.id)
                .and_then(|doc| {
                    crate::section_fold::scan_heading_sections(doc.syntax(), doc.text())
                        .into_iter()
                        .find(|s| s.heading_block_index == block)
                        .map(|s| {
                            (
                                BufferOffset::new(s.body_byte_range.start)
                                    ..BufferOffset::new(s.body_byte_range.end),
                                BufferOffset::new(s.heading_byte_range.end),
                            )
                        })
                })
                .unwrap_or_else(|| (body_range.clone(), heading_end));
            if !live_body.is_empty() {
                let _ = host.route(window, |w| {
                    let inside = w.document_and_pane(self.id).is_some_and(|(_, pane)| {
                        let sel = pane.selections().primary();
                        let range = sel.range();
                        (sel.head >= live_body.start && sel.head < live_body.end)
                            || (!range.is_empty()
                                && range.start < live_body.end
                                && range.end > live_body.start)
                    });
                    if inside {
                        w.select_buffer_range(live_heading_end..live_heading_end, false);
                    }
                });
            }
        }
        if let Some(key) = self.fold_key.as_deref()
            && host.is_workspace_session(window)
        {
            let is_read_only = host
                .windows
                .get(window)
                .and_then(|w| w.active_pane_id(self.id))
                .and_then(|pid| host.workspace.document(self.id)?.pane(pid))
                .is_some_and(|pane| pane.projection().is_read_only());
            let (wrap, fold) = match change {
                DisplayChange::CodeWrap(v, _) => (Some(v), None),
                DisplayChange::CodeFold(v, _)
                | DisplayChange::Callout(v)
                | DisplayChange::Custom(v)
                | DisplayChange::HeadingSection { collapsed: v, .. } => (None, Some(v)),
            };
            match write_presentation(host, window, self.id, tx, |sidecar, target| {
                sidecar.set_block_overlay(target, key, wrap, fold)
            }) {
                PresentationWriteOutcome::Persisted => {
                    // Persisted cleanly: clear any stale ephemeral fallback toggle.
                    if let Some(w) = host.windows.get_mut(window) {
                        let eph = w.sub.doc_ephemeral_mut(self.id);
                        match change {
                            DisplayChange::Callout(_) => {
                                eph.toggled_callouts.remove(&block);
                            }
                            DisplayChange::Custom(_) => {
                                eph.toggled_custom_blocks.remove(&block);
                            }
                            DisplayChange::HeadingSection { .. } => {
                                eph.toggled_heading_sections.remove(&block);
                            }
                            DisplayChange::CodeWrap(_, _) | DisplayChange::CodeFold(_, _) => {}
                        }
                    }
                    return;
                }
                PresentationWriteOutcome::Error if !is_read_only => {
                    // Writable Live/Source session with damaged/unwritable sidecar shard:
                    // keep explicit error feedback without silently pretending it persisted.
                    return;
                }
                PresentationWriteOutcome::Unavailable | PresentationWriteOutcome::Error => {
                    // Sidecar unavailable or read-only preview mode: fall through
                    // unconditionally to window-local memory state (#598 M1.1).
                }
            }
        }
        // Standalone files and non-persistable blocks have window-local state.
        if let Some(w) = host.windows.get_mut(window) {
            let eph = w.sub.doc_ephemeral_mut(self.id);
            let toggle = |set: &mut std::collections::BTreeSet<usize>, idx: usize| {
                if !set.remove(&idx) {
                    set.insert(idx);
                }
            };
            let (flags, value, relative) = match change {
                DisplayChange::CodeWrap(value, relative) => {
                    (&mut eph.ephemeral_code_wrap, value, relative)
                }
                DisplayChange::CodeFold(value, relative) => {
                    (&mut eph.ephemeral_folded_code, value, relative)
                }
                DisplayChange::Callout(_) => {
                    return toggle(&mut eph.toggled_callouts, block);
                }
                DisplayChange::Custom(_) => {
                    return toggle(&mut eph.toggled_custom_blocks, block);
                }
                DisplayChange::HeadingSection { .. } => {
                    return toggle(&mut eph.toggled_heading_sections, block);
                }
            };
            let key = (block, relative);
            if value {
                flags.insert(key);
            } else {
                flags.remove(&key);
            }
        }
    }
}
