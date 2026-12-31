//! Block-aligned visual `Before` preview renderer for inline Agent review hunks (#730).

use rune::{El, col};

use crate::agent_inline_review::ReviewNavTarget;
use crate::agent_inline_review::block_diff::{VisualBlockHunk, compute_visual_block_diff};
use crate::diff_ui::EditorialDiffStyle;
use crate::state::WorkbenchState;
use crate::ui_kit::{Tone, action_chip_tx};

use super::visual_diff_islands::{DiffSide, VisualDiffEnv, render_single_visual_block};

/// Maximum changed blocks rendered before collapsing the remainder behind an
/// explicit expand button (never slicing mid-formula).
const MAX_VISIBLE_CHANGED_BLOCKS: usize = 12;

/// Renders a visual `Before` preview (rendered headings, prose, inline/block
/// RaTeX math, Mermaid, tables, code) for `InlineChangeHunk` (`review_media.rs`).
#[allow(clippy::too_many_arguments)]
pub(super) fn render_visual_side_blocks(
    env: &VisualDiffEnv<'_>,
    scope_key: &str,
    primary_md: &str,
    counterpart_md: &str,
    side: DiffSide,
    pane_width: f32,
    style: EditorialDiffStyle,
    nav_target: Option<ReviewNavTarget>,
) -> El {
    let plan = match side {
        DiffSide::Before => compute_visual_block_diff(primary_md, counterpart_md),
        DiffSide::After | DiffSide::Neutral => {
            compute_visual_block_diff(counterpart_md, primary_md)
        }
    };
    let overflow_expanded =
        nav_target.is_some_and(|target| env.host.app.inline_review.is_overflow_expanded(target));
    let mut stack = col()
        .motion(rune::Spring::NONE)
        .instant_changes()
        .w_full()
        .min_w(0.0)
        .gap(6.0);
    let mut shown = 0usize;
    let mut hidden = 0usize;
    for (hi, hunk) in plan.hunks.iter().enumerate() {
        match (side, hunk) {
            (
                DiffSide::Before,
                VisualBlockHunk::Modified {
                    before_idx,
                    after_idx,
                },
            ) => {
                if !overflow_expanded && shown >= MAX_VISIBLE_CHANGED_BLOCKS {
                    hidden += 1;
                    continue;
                }
                shown += 1;
                stack = stack.child(render_single_visual_block(
                    env,
                    &format!("{scope_key}-m{hi}"),
                    &plan.before_rope,
                    &plan.before_tree,
                    &plan.before_blocks[*before_idx],
                    Some((
                        &plan.after_rope,
                        &plan.after_tree,
                        &plan.after_blocks[*after_idx],
                    )),
                    DiffSide::Before,
                    pane_width,
                    style,
                ));
            }
            (DiffSide::Before, VisualBlockHunk::Deleted { before_idx }) => {
                if !overflow_expanded && shown >= MAX_VISIBLE_CHANGED_BLOCKS {
                    hidden += 1;
                    continue;
                }
                shown += 1;
                stack = stack.child(render_single_visual_block(
                    env,
                    &format!("{scope_key}-d{hi}"),
                    &plan.before_rope,
                    &plan.before_tree,
                    &plan.before_blocks[*before_idx],
                    None,
                    DiffSide::Before,
                    pane_width,
                    style,
                ));
            }
            (
                DiffSide::After,
                VisualBlockHunk::Modified {
                    before_idx,
                    after_idx,
                },
            ) => {
                if !overflow_expanded && shown >= MAX_VISIBLE_CHANGED_BLOCKS {
                    hidden += 1;
                    continue;
                }
                shown += 1;
                stack = stack.child(render_single_visual_block(
                    env,
                    &format!("{scope_key}-m{hi}"),
                    &plan.after_rope,
                    &plan.after_tree,
                    &plan.after_blocks[*after_idx],
                    Some((
                        &plan.before_rope,
                        &plan.before_tree,
                        &plan.before_blocks[*before_idx],
                    )),
                    DiffSide::After,
                    pane_width,
                    style,
                ));
            }
            (DiffSide::After, VisualBlockHunk::Inserted { after_idx }) => {
                if !overflow_expanded && shown >= MAX_VISIBLE_CHANGED_BLOCKS {
                    hidden += 1;
                    continue;
                }
                shown += 1;
                stack = stack.child(render_single_visual_block(
                    env,
                    &format!("{scope_key}-i{hi}"),
                    &plan.after_rope,
                    &plan.after_tree,
                    &plan.after_blocks[*after_idx],
                    None,
                    DiffSide::After,
                    pane_width,
                    style,
                ));
            }
            (DiffSide::Neutral, VisualBlockHunk::Unchanged { after_indices, .. }) => {
                for bi in after_indices.clone() {
                    if !overflow_expanded && shown >= MAX_VISIBLE_CHANGED_BLOCKS {
                        hidden += 1;
                        continue;
                    }
                    shown += 1;
                    stack = stack.child(render_single_visual_block(
                        env,
                        &format!("{scope_key}-n{hi}-{bi}"),
                        &plan.after_rope,
                        &plan.after_tree,
                        &plan.after_blocks[bi],
                        None,
                        DiffSide::Neutral,
                        pane_width,
                        style,
                    ));
                }
            }
            _ => {}
        }
    }
    if shown == 0 && hidden == 0 {
        let (rope, tree, blocks) = if side == DiffSide::Before {
            (&plan.before_rope, &plan.before_tree, &plan.before_blocks)
        } else {
            (&plan.after_rope, &plan.after_tree, &plan.after_blocks)
        };
        let limit = if overflow_expanded {
            blocks.len()
        } else {
            MAX_VISIBLE_CHANGED_BLOCKS
        };
        for (bi, blk) in blocks.iter().take(limit).enumerate() {
            shown += 1;
            stack = stack.child(render_single_visual_block(
                env,
                &format!("{scope_key}-f{bi}"),
                rope,
                tree,
                blk,
                None,
                side,
                pane_width,
                style,
            ));
        }
        hidden = blocks.len().saturating_sub(shown);
    }
    if let Some(target) = nav_target
        && (hidden > 0 || (overflow_expanded && shown > MAX_VISIBLE_CHANGED_BLOCKS))
    {
        let label = if overflow_expanded {
            crate::i18n::tr("review.collapse_more_blocks")
        } else {
            crate::i18n::tr_fmt!("review.expand_more_blocks", count => hidden)
        };
        stack = stack.child(
            action_chip_tx(
                format!("{scope_key}-more"),
                label,
                Tone::Neutral,
                false,
                false,
                env.theme,
                move |s: &mut WorkbenchState, tx| {
                    tx.instant();
                    crate::workbench_host::inline_review_toggle_overflow(s, target);
                },
            )
            .h(22.0)
            .preserve_focus_on_press(true),
        );
    }
    stack
}
