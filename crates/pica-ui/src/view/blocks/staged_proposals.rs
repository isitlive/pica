//! Open-editorial in-editor staged proposal diff cards and compact file-op strip.
//!
//! Unifies `review-required` proposals (`ProposalAction::Edits` / `Create` /
//! `Rename` / `Export`) directly into the live editor canvas so users never have
//! to leave the document into a disconnected second review screen.

#[allow(unused_imports)]
use super::super::{chrome_tabs::*, document::*, launcher::*, leaves::*, *};
use super::visual_diff::render_visual_proposal_body;
use super::visual_diff_islands::VisualDiffEnv;

/// Wraps an editor block with block-aligned rendered visual diff previews
/// (`上下对照` / `左右对照`, with per-card `[源码]`/`[渲染]` toggle and
/// per-block accept/reject) for pending `review-required` text-edit proposals.
pub(in crate::view) fn wrap_block_with_staged_proposals(
    ctx: &BlockRenderCtx<'_>,
    block_index: usize,
    block_range: &Range<BufferOffset>,
    block_el: El,
) -> El {
    let proposals: Vec<_> = ctx
        .inline_proposals
        .iter()
        .filter(|p| super::review_media::range_anchor_block(ctx.document, &p.range) == block_index)
        .collect();
    if proposals.is_empty() {
        return block_el;
    }
    let active_target = ctx.host.app.inline_review.active_proposal_target();
    let mode = ctx.host.app.inline_review.view_mode();
    let theme = ctx.theme;
    let key_prefix = ctx.key_prefix;
    let wk = ctx.wk;
    let env = VisualDiffEnv {
        host: ctx.host,
        sheet: &ctx.sheet,
        theme,
        scale: ctx.scale,
        avail_width: ctx.avail_width,
        key_prefix,
    };
    let style = crate::diff_ui::EditorialDiffStyle::inline_review(theme);
    let mut wrap = col()
        .motion(rune::Spring::NONE)
        .instant_changes()
        .w_full()
        .min_w(0.0)
        .gap(6.0);
    let peeking_original = ctx.host.app.inline_review.is_peeking_original();
    let default_first_active = active_target.is_none() && ctx.host.app.inline_review.is_empty();
    for (prop_idx, prop) in proposals.iter().enumerate() {
        let pid = prop.proposal_id;
        let edit_idx = prop.edit_index;
        let nav_target = crate::agent_inline_review::ReviewNavTarget::ProposalEdit {
            proposal_id: pid,
            edit_index: edit_idx,
        };
        let dismiss = |label| {
            crate::ui_kit::action_chip_tx(
                format!("{key_prefix}agent-proposal-reject-{pid}-{edit_idx}"),
                crate::i18n::tr(label),
                crate::ui_kit::Tone::Subtle,
                false,
                false,
                theme,
                wk.on_tx(move |s, k, tx| {
                    tx.instant();
                    let _ = crate::workbench_host::inline_review_decide_edit_and_advance(
                        s, k, pid, edit_idx, false, tx,
                    );
                }),
            )
            .h(20.0)
            .preserve_focus_on_press(true)
        };
        if prop.stale {
            if !peeking_original {
                let message = text(crate::i18n::tr("review.outdated_hint"))
                    .key(format!("{key_prefix}agent-proposal-stale-{pid}-{edit_idx}"))
                    .font(theme.label_sm)
                    .min_w(0.0)
                    .wrap_anywhere()
                    .color(theme.muted);
                wrap = wrap.child(
                    row()
                        .key(format!("{key_prefix}agent-proposal-card-{pid}-{edit_idx}"))
                        .w_full()
                        .min_w(0.0)
                        .items_center()
                        .flex_wrap()
                        .gap(6.0)
                        .child(message)
                        .child(dismiss("review.dismiss_outdated")),
                );
            }
            continue;
        }
        if peeking_original {
            let original_body = if prop.block_before.trim().is_empty() {
                text(crate::i18n::tr("history.no_original"))
                    .font(theme.caption)
                    .color(theme.muted)
            } else {
                super::revision::clean(
                    &env,
                    &format!("{key_prefix}review-prop-peek-{pid}-{edit_idx}"),
                    &prop.block_before,
                )
                .unwrap_or_else(|| {
                    super::visual_diff::render_visual_side_blocks(
                        &env,
                        &format!("{key_prefix}review-prop-peek-fb-{pid}-{edit_idx}"),
                        &prop.block_before,
                        &prop.block_before,
                        super::visual_diff_islands::DiffSide::Neutral,
                        ctx.avail_width.max(220.0),
                        style,
                        Some(nav_target),
                    )
                })
            };
            wrap = wrap.child(
                col()
                    .key(format!("{key_prefix}agent-proposal-card-{pid}-{edit_idx}"))
                    .motion(rune::Spring::NONE)
                    .instant_changes()
                    .w_full()
                    .min_w(0.0)
                    .child(original_body),
            );
            continue;
        }
        let is_active =
            active_target == Some(nav_target) || (default_first_active && prop_idx == 0);
        let source_mode = ctx.host.app.inline_review.is_source_mode(nav_target);

        let wk_acc = wk.clone();
        let toggle_label = crate::i18n::tr(if source_mode {
            "review.view_rendered"
        } else {
            "review.view_source"
        });
        let header = row()
            .key(format!(
                "{key_prefix}agent-proposal-header-{pid}-{edit_idx}"
            ))
            .w_full()
            .min_w(0.0)
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(6.0)
            .child(
                text(prop.client.clone())
                    .font(theme.caption)
                    .color(theme.muted),
            )
            .child(
                row()
                    .min_w(0.0)
                    .shrink()
                    .flex_wrap()
                    .items_center()
                    .gap(4.0)
                    .child(
                        crate::ui_kit::action_chip_tx(
                            format!("{key_prefix}agent-proposal-view-toggle-{pid}-{edit_idx}"),
                            toggle_label,
                            crate::ui_kit::Tone::Subtle,
                            source_mode,
                            false,
                            theme,
                            move |s: &mut WorkbenchState, tx| {
                                tx.instant();
                                crate::workbench_host::inline_review_toggle_source_mode(
                                    s, nav_target,
                                );
                            },
                        )
                        .h(20.0)
                        .preserve_focus_on_press(true),
                    )
                    .child(dismiss("review.keep_original"))
                    .child(
                        crate::ui_kit::action_chip_tx(
                            format!("{key_prefix}agent-proposal-accept-{pid}-{edit_idx}"),
                            crate::i18n::tr(if ctx.document.is_dirty() {
                                "review.accept_draft"
                            } else {
                                "review.save_on_keep"
                            }),
                            crate::ui_kit::Tone::Primary,
                            true,
                            false,
                            theme,
                            wk_acc.on_tx(move |s, k, tx| {
                                tx.instant();
                                let _ =
                                    crate::workbench_host::inline_review_decide_edit_and_advance(
                                        s, k, pid, edit_idx, true, tx,
                                    );
                            }),
                        )
                        .h(20.0)
                        .preserve_focus_on_press(true),
                    ),
            );

        let show_controls =
            is_active || mode == crate::agent_inline_review::InlineDiffViewMode::Split;
        let frame_border = if is_active {
            theme.accent.alpha(if theme.dark { 0.85 } else { 0.78 })
        } else {
            theme.accent.alpha(if theme.dark { 0.45 } else { 0.42 })
        };
        let frame_fill = if is_active {
            theme.accent.alpha(if theme.dark { 0.08 } else { 0.05 })
        } else {
            theme.accent.alpha(if theme.dark { 0.035 } else { 0.025 })
        };
        let mut card = col()
            .key(format!("{key_prefix}agent-proposal-card-{pid}-{edit_idx}"))
            .motion(rune::Spring::NONE)
            .instant_changes()
            .w_full()
            .min_w(0.0)
            .px(12.0)
            .py(8.0)
            .gap(6.0)
            .radius(8.0)
            .fill(frame_fill)
            .border(if is_active { 1.5 } else { 1.0 }, frame_border);
        if show_controls {
            card = card.child(header);
        } else {
            card = card
                .role("region")
                .label(format!(
                    "{} · {}",
                    prop.client,
                    crate::i18n::tr("review.inline_mode_inline")
                ))
                .on_press(move |s: &mut WorkbenchState, tx: &mut rune::Tx| {
                    tx.instant();
                    crate::workbench_host::inline_review_focus_target(s, nav_target);
                });
        }
        if let Some(note) = &prop.review_note {
            card = card.child(
                text(crate::i18n::tr_fmt!("review.question", note => note))
                    .key(format!("{key_prefix}agent-proposal-note-{pid}-{edit_idx}"))
                    .font(theme.label_sm)
                    .color(theme.ink)
                    .min_w(0.0)
                    .wrap_anywhere(),
            );
        }
        if mode == crate::agent_inline_review::InlineDiffViewMode::Clean {
            // Clean final-draft mode frames the proposed prose cleanly without diff clutter.
            card = card.child(super::visual_diff::render_visual_side_blocks(
                &env,
                &format!("{key_prefix}review-prop-clean-{pid}-{edit_idx}"),
                &prop.block_after,
                &prop.block_after,
                super::visual_diff_islands::DiffSide::Neutral,
                ctx.avail_width.max(220.0),
                style,
                Some(nav_target),
            ));
        } else {
            card = card.child(render_visual_proposal_body(
                &env,
                wk,
                prop,
                mode,
                false,
                source_mode,
                style,
            ));
        }
        wrap = wrap.child(card);
    }
    let caret_or_sel_in_block = !peeking_original
        && !ctx.policy.is_read_only()
        && ((ctx.caret_buffer >= block_range.start && ctx.caret_buffer < block_range.end)
            || (!ctx.selection_buffer.is_empty()
                && ctx.selection_buffer.start < block_range.end
                && ctx.selection_buffer.end > block_range.start));
    if caret_or_sel_in_block || proposals.iter().all(|p| p.stale) {
        wrap.child(block_el)
    } else {
        wrap
    }
}
