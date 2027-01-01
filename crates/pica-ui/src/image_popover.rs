//! Anchored lightweight popover for editing standalone image properties
//! (`alt`, `src`, width presets, custom `px`) without a full-screen modal.

use std::ops::Range;

use pica_buffer::{
    BufferOffset, Revision, TextEdit as BufTextEdit, TextSource as _, Transaction, UndoPolicy,
};
use pica_editor::PaneId;
use pica_workspace::DocumentId;
use rune::{El, TextEdit, Tx, col, row, spacer, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, TextInput};

use crate::i18n::tr;
use crate::rich_editor::effective_image_size;
use crate::rich_islands::{ImageSizeSpec, rewrite_image_source_width};
use crate::state::{WinKey, WorkbenchState};
use crate::theme::{WorkbenchTheme, frosted_surface};
use crate::ui_kit::{Tone, action_chip_tx};
use crate::view::blocks::object_toolbar::ICON_DELETE_TRASH;

/// Element key of the anchored image properties popover.
pub(crate) const IMAGE_PROPS_POPOVER_KEY: &str = "image-props-popover";

/// Transient state of the anchored image properties popover.
#[derive(Clone, Debug)]
pub(crate) struct ImagePropsPopover {
    pub doc_id: DocumentId,
    pub pane_id: PaneId,
    pub base_revision: Revision,
    pub replace_range: Range<BufferOffset>,
    pub anchor_key: String,
    pub alt: TextEdit,
    pub destination: TextEdit,
    pub size_spec: Option<ImageSizeSpec>,
    pub custom_px: TextEdit,
    pub original_raw: String,
    original_alt: String,
    original_destination: String,
    pub is_html: bool,
}

/// Opens [`ImagePropsPopover`] for an image embed node at `target_offset`.
pub(crate) fn open_image_props_popover(
    state: &mut WorkbenchState,
    window_key: &str,
    block_index: usize,
    target_offset: BufferOffset,
    anchor_key: String,
    tx: &mut Tx,
) -> bool {
    let Some(mut ctx) = state.window_ctx(window_key) else {
        return false;
    };
    let Some(doc_id) = ctx.window.active_document_id() else {
        return false;
    };
    let Some(pane_id) = ctx.window.active_pane_id(doc_id) else {
        return false;
    };
    let Some(doc) = ctx.workspace.document(doc_id) else {
        return false;
    };
    if doc
        .pane(pane_id)
        .is_some_and(|p| p.projection().is_read_only())
    {
        return false;
    }
    let embeds = crate::rich_islands::detect_in_range(
        doc,
        pica_editor::ProjectionPolicy::LiveWysiwyg,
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
    let Some(embed) = chosen else {
        return false;
    };
    let original_raw = doc.text().slice(embed.node_range.clone()).into_owned();
    let is_html = original_raw.trim_start().starts_with('<');
    let px_str = match embed.size_spec {
        Some(ImageSizeSpec::Pixels(px)) => format!("{}", px.round() as u32),
        _ => String::new(),
    };
    let pop = ImagePropsPopover {
        doc_id,
        pane_id,
        base_revision: doc.revision(),
        replace_range: embed.node_range,
        anchor_key,
        alt: TextEdit::new(&embed.alt),
        destination: TextEdit::new(&embed.destination),
        original_alt: embed.alt,
        original_destination: embed.destination,
        size_spec: embed.size_spec,
        custom_px: TextEdit::new(&px_str),
        original_raw,
        is_html,
    };
    ctx.prepare_overlay_mount(ctx.window.sub.image_props_popover().is_some(), Some(tx));
    ctx.window
        .sub
        .set_popover(crate::workbench_host::ActivePopover::ImageProps(Box::new(
            pop,
        )));
    tx.focus_when_shown("image-props-alt", false);
    true
}

fn format_markdown_destination(dest: &str) -> String {
    if !dest.is_empty()
        && dest
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '(' | ')' | '<' | '>') || c.is_control())
    {
        let mut out = String::with_capacity(dest.len() + 2);
        out.push('<');
        for ch in dest.chars() {
            if matches!(ch, '<' | '>') {
                out.push('\\');
            }
            out.push(ch);
        }
        out.push('>');
        out
    } else {
        dest.to_owned()
    }
}

/// Applies the popover edits as one undoable `DocumentSession` transaction.
pub(crate) fn apply_image_props_popover(state: &mut WorkbenchState, window_key: &str, tx: &mut Tx) {
    let pop = state.with_window_mut(window_key, |w| match w.sub.clear_popover_take() {
        Some(crate::workbench_host::ActivePopover::ImageProps(p)) => Some(*p),
        Some(other) => {
            w.sub.set_popover(other);
            None
        }
        None => None,
    });
    let Some(Some(pop)) = pop else {
        return;
    };
    let alt = pop.alt.text.trim();
    let dest = pop.destination.text.trim();
    let eff_size = effective_image_size(pop.size_spec, pop.custom_px.text.as_str());
    // The destination shown by the popover is decoded. A width edit must
    // preserve the source spelling, reference label, title and HTML attributes.
    let replacement =
        if pop.alt.text == pop.original_alt && pop.destination.text == pop.original_destination {
            rewrite_image_source_width(&pop.original_raw, eff_size).unwrap_or(pop.original_raw)
        } else if pop.is_html {
            let mut rebuilt = crate::rich_editor::rewrite_html_img(&pop.original_raw, dest, alt);
            if let Some(sized) = rewrite_image_source_width(&rebuilt, eff_size) {
                rebuilt = sized;
            }
            rebuilt
        } else {
            let base = format!("![{alt}]({})", format_markdown_destination(dest));
            if let Some(size) = eff_size {
                rewrite_image_source_width(&base, Some(size)).unwrap_or(base)
            } else {
                base
            }
        };
    let applied = state.workspace.document_mut(pop.doc_id).is_some_and(|doc| {
        if doc.revision() != pop.base_revision {
            return false;
        }
        let edit = Transaction::new(vec![BufTextEdit::replace(
            pop.replace_range.clone(),
            replacement,
        )])
        .with_undo_policy(UndoPolicy::Boundary);
        doc.commit(
            Some(pop.pane_id),
            &edit,
            None,
            crate::state::monotonic_now_timestamp(),
        )
        .is_ok()
    });
    if applied {
        state.notify_document_mutated(window_key, pop.doc_id);
    }
    state.with_window_mut(window_key, |w| {
        crate::window::shortcuts::restore_surface_focus(w, tx);
    });
}

/// Deletes the image currently targeted by [`ImagePropsPopover`] as one atomic
/// undoable transaction and closes the popover.
pub(crate) fn delete_image_props_popover(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) {
    let target = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.image_props_popover())
        .map(|p| {
            (
                p.doc_id,
                p.pane_id,
                p.base_revision,
                p.replace_range.clone(),
            )
        });
    if let Some((doc_id, pane_id, base_rev, range)) = target {
        let _ = crate::rich_editor::delete_rich_range_in_window(
            state, window_key, doc_id, pane_id, base_rev, range, true, tx,
        );
    }
}

/// Mounts the anchored image properties popover into `overlays`.
pub(crate) fn mount_image_props_popover(
    pop: &ImagePropsPopover,
    wk: &WinKey,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    let kit = theme.kit();
    let eff_size = effective_image_size(pop.size_spec, pop.custom_px.text.as_str());
    let wk_alt = wk.clone();
    let wk_dest = wk.clone();
    let wk_px = wk.clone();
    let wk_apply = wk.clone();
    let wk_cancel = wk.clone();
    let wk_dismiss = wk.clone();

    let mut presets = row().items_center().flex_wrap().gap(4.0);
    for pct in [0_u8, 25, 50, 75, 100] {
        let target_spec = (pct != 0).then_some(ImageSizeSpec::Percent(f32::from(pct)));
        let active = eff_size == target_spec;
        let label = if pct == 0 {
            tr("inspector.natural")
        } else {
            format!("{pct}%")
        };
        let wk_p = wk.clone();
        presets = presets.child(action_chip_tx(
            format!("image-props-size-{pct}"),
            label,
            if active { Tone::Accent } else { Tone::Subtle },
            active,
            false,
            theme,
            move |s: &mut WorkbenchState, _tx| {
                s.with_window_mut(&wk_p, |w| {
                    if let Some(p) = w.sub.image_props_popover_mut() {
                        p.size_spec = target_spec;
                        p.custom_px = TextEdit::default();
                    }
                });
            },
        ));
    }

    let wk_apply_src = wk.clone();
    let wk_apply_px = wk.clone();
    let wk_esc = wk.clone();
    let body = col()
        .key(IMAGE_PROPS_POPOVER_KEY)
        .role("dialog")
        .label(tr("editor.rich_editor_image"))
        .w(320.0)
        .px(12.0)
        .py(10.0)
        .gap(8.0)
        .on_press(|_: &mut WorkbenchState, tx: &mut Tx| tx.live_only())
        .on_escape(move |s: &mut WorkbenchState, tx: &mut Tx| {
            s.with_window_mut(&wk_esc, |w| {
                w.sub.clear_popover();
                crate::window::shortcuts::restore_surface_focus(w, tx);
            });
        })
        .child(
            text(tr("editor.rich_editor_image"))
                .font(theme.caption_strong)
                .color(theme.ink),
        )
        .child(
            TextInput::new(&pop.alt)
                .label(tr("editor.rich_editor_alt"))
                .placeholder(tr("editor.rich_editor_alt"))
                .width(None)
                .on_edit(move |s: &mut WorkbenchState| {
                    &mut s
                        .windows
                        .get_mut(wk_alt.as_str())
                        .and_then(|w| w.sub.image_props_popover_mut())
                        .unwrap_or_else(|| unreachable!("image props popover open"))
                        .alt
                })
                .on_submit(move |s: &mut WorkbenchState, tx: &mut Tx| {
                    apply_image_props_popover(s, wk_apply.as_str(), tx);
                })
                .build(&kit)
                .key("image-props-alt"),
        )
        .child(
            TextInput::new(&pop.destination)
                .label(tr("editor.rich_editor_dest"))
                .placeholder(tr("editor.rich_editor_dest"))
                .width(None)
                .on_edit(move |s: &mut WorkbenchState| {
                    &mut s
                        .windows
                        .get_mut(wk_dest.as_str())
                        .and_then(|w| w.sub.image_props_popover_mut())
                        .unwrap_or_else(|| unreachable!("image props popover open"))
                        .destination
                })
                .on_submit(move |s: &mut WorkbenchState, tx: &mut Tx| {
                    apply_image_props_popover(s, wk_apply_src.as_str(), tx);
                })
                .build(&kit)
                .key("image-props-src"),
        )
        .child(presets)
        .child(
            TextInput::new(&pop.custom_px)
                .label(tr("editor.rich_editor_width"))
                .placeholder("px")
                .width(Some(96.0))
                .on_edit(move |s: &mut WorkbenchState| {
                    &mut s
                        .windows
                        .get_mut(wk_px.as_str())
                        .and_then(|w| w.sub.image_props_popover_mut())
                        .unwrap_or_else(|| unreachable!("image props popover open"))
                        .custom_px
                })
                .on_submit(move |s: &mut WorkbenchState, tx: &mut Tx| {
                    apply_image_props_popover(s, wk_apply_px.as_str(), tx);
                })
                .build(&kit)
                .key("image-props-px"),
        )
        .child({
            let wk_del = wk.clone();
            let delete_tip = tr("editor.delete_object");
            row()
                .w_full()
                .items_center()
                .gap(6.0)
                .child(
                    IconButton::new(&ICON_DELETE_TRASH)
                        .variant(IconButtonVariant::GhostMuted)
                        .control_size(ControlSize::Small)
                        .label(delete_tip.clone())
                        .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| {
                            delete_image_props_popover(s, wk_del.as_str(), tx);
                        })
                        .build(&kit)
                        .key("image-props-delete")
                        .help(delete_tip),
                )
                .child(spacer())
                .child(
                    Button::new(tr("dialog.cancel"))
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| {
                            s.with_window_mut(&wk_cancel, |w| {
                                w.sub.clear_popover();
                                crate::window::shortcuts::restore_surface_focus(w, tx);
                            });
                        })
                        .build(&kit)
                        .key("image-props-cancel"),
                )
                .child({
                    let wk_ok = wk.clone();
                    Button::new(tr("editor.rich_editor_apply"))
                        .variant(ButtonVariant::Submit)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| {
                            apply_image_props_popover(s, wk_ok.as_str(), tx);
                        })
                        .build(&kit)
                        .key("image-props-apply")
                })
        });

    let wk_dismiss_sec = wk_dismiss.clone();
    overlays.push(
        col()
            .key("image-props-backdrop")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT)
            .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| {
                s.with_window_mut(&wk_dismiss, |w| {
                    w.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                });
            })
            .on_secondary_press(move |s: &mut WorkbenchState, _pos, tx: &mut Tx| {
                s.with_window_mut(&wk_dismiss_sec, |w| {
                    w.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                });
            }),
    );
    overlays.push(
        frosted_surface(body, theme, 10.0)
            .transition(crate::ui_kit::anchored_popover_transition(
                rune::Side::Bottom,
                rune::Align::Center,
            ))
            .anchored_fit(
                &pop.anchor_key,
                rune::Side::Bottom,
                rune::Align::Center,
                6.0,
            )
            .anchored_margin(8.0),
    );
}
