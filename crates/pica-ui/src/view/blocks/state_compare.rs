//! Read-only state-toggle comparison renderer for Local History (`Detail::Revision`
//! vs `Detail::Original`).
//!
//! - Released (`show_original = false`): renders the modified (current) Markdown
//!   version in read-only reading typography with changed/added words, cells,
//!   lines, and blocks softly highlighted — never falling back to raw Markdown
//!   source on large, multi-block, table, list, or link edits.
//! - Held (`show_original = true`, `按住看原文`): renders the snapshot (original)
//!   Markdown version in-place with deleted/replaced parts highlighted softly so
//!   the writer can blink-compare before vs after with zero Markdown syntax noise.

use rune::{El, col, row, text};

use crate::agent_inline_review::block_diff::{
    BlockFamily, VisualBlockDiffPlan, VisualBlockHunk, compute_visual_block_diff,
    diff_inline_atoms, project_leaf_atoms,
};
use crate::diff_ui::EditorialDiffStyle;
use crate::i18n::{tr, tr_fmt};

use super::editorial_inline::semantic_note;
use super::revision::{leaf, table};
use super::visual_diff_islands::{
    DiffSide, VisualDiffEnv, render_projected_leaf_diff_styled, render_single_visual_block_styled,
    render_table_grid,
};

/// Upper bound matching `local_history::preview`'s CST block-chunking ceiling.
const MAX_STATE_COMPARE_BYTES: usize = 64 * 1024;
const MAX_STATE_COMPARE_BLOCKS: usize = 64;

/// Renders a read-only Markdown state comparison for one Local History piece.
///
/// Returns `None` only when the input exceeds safety bounds or contains zero
/// parseable blocks on both sides (e.g., whitespace-only edits), leaving the
/// caller free to render visible whitespace markers.
pub(crate) fn state_compare(
    env: &VisualDiffEnv<'_>,
    key: &str,
    before: &str,
    after: &str,
    show_original: bool,
) -> Option<El> {
    if before.len().max(after.len()) > MAX_STATE_COMPARE_BYTES {
        return None;
    }
    let plan = compute_visual_block_diff(before, after);
    let total_blocks = plan.before_blocks.len() + plan.after_blocks.len();
    if total_blocks == 0 || total_blocks > MAX_STATE_COMPARE_BLOCKS * 2 {
        return None;
    }
    let style = EditorialDiffStyle::rendered(env.theme);

    // Pure insertion: nothing existed in the snapshot.
    if plan.before_blocks.is_empty() {
        if show_original {
            return Some(
                text(tr("history.no_original"))
                    .key(format!("{key}-no-original"))
                    .w_full()
                    .min_w(0.0)
                    .font(env.theme.detail)
                    .color(env.theme.muted)
                    .wrap_anywhere(),
            );
        }
        let mut out = col()
            .key(format!("{key}-added"))
            .w_full()
            .min_w(0.0)
            .gap(6.0)
            .child(
                text(tr("history.added"))
                    .font(env.theme.caption_strong)
                    .color(style.ins_color),
            );
        for (i, blk) in plan.after_blocks.iter().enumerate() {
            let bkey = if plan.after_blocks.len() == 1 {
                key.to_owned()
            } else {
                format!("{key}-add-{i}")
            };
            let el = render_single_visual_block_styled(
                env,
                &bkey,
                &plan.after_rope,
                &plan.after_tree,
                blk,
                None,
                DiffSide::After,
                env.avail_width,
                style,
                false,
            );
            out = out.child(wrap_side_accent(el, blk.family, DiffSide::After, style));
        }
        return Some(out);
    }

    // Pure deletion: nothing remains in the current version.
    if plan.after_blocks.is_empty() {
        let mut out = col()
            .key(format!(
                "{key}-{}",
                if show_original {
                    "orig-deleted"
                } else {
                    "deleted"
                }
            ))
            .w_full()
            .min_w(0.0)
            .gap(6.0);
        if show_original {
            out = out.child(
                text(tr("history.original"))
                    .font(env.theme.caption_strong)
                    .color(style.del_color),
            );
        } else {
            out = out.child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .flex_wrap()
                    .items_center()
                    .gap(8.0)
                    .child(
                        text(tr("history.deleted"))
                            .font(env.theme.caption_strong)
                            .color(style.del_color),
                    )
                    .child(
                        text(tr("history.deleted_only_hint"))
                            .font(env.theme.caption)
                            .color(env.theme.muted),
                    ),
            );
        }
        for (i, blk) in plan.before_blocks.iter().enumerate() {
            let bkey = if plan.before_blocks.len() == 1 {
                key.to_owned()
            } else {
                format!("{key}-del-{i}")
            };
            let el = render_single_visual_block_styled(
                env,
                &bkey,
                &plan.before_rope,
                &plan.before_tree,
                blk,
                None,
                DiffSide::Before,
                env.avail_width,
                style,
                false,
            );
            out = out.child(wrap_side_accent(el, blk.family, DiffSide::Before, style));
        }
        return Some(out);
    }

    let single_hunk = plan.hunks.len() == 1;
    let mut out = col()
        .key(format!(
            "{key}-state-{}",
            if show_original { "orig" } else { "cur" }
        ))
        .w_full()
        .min_w(0.0)
        .gap(8.0);
    let mut mounted_any = false;

    for (hi, hunk) in plan.hunks.iter().enumerate() {
        let bkey = if single_hunk {
            key.to_owned()
        } else {
            format!("{key}-h{hi}")
        };
        match hunk {
            VisualBlockHunk::Unchanged {
                before_indices,
                after_indices,
                ..
            } => {
                let (rope, tree, blocks, range) = if show_original {
                    (
                        &plan.before_rope,
                        &plan.before_tree,
                        &plan.before_blocks,
                        before_indices.clone(),
                    )
                } else {
                    (
                        &plan.after_rope,
                        &plan.after_tree,
                        &plan.after_blocks,
                        after_indices.clone(),
                    )
                };
                for idx in range {
                    mounted_any = true;
                    out = out.child(render_single_visual_block_styled(
                        env,
                        &format!("{bkey}-u{idx}"),
                        rope,
                        tree,
                        &blocks[idx],
                        None,
                        DiffSide::Neutral,
                        env.avail_width,
                        style,
                        false,
                    ));
                }
            }
            VisualBlockHunk::Modified {
                before_idx,
                after_idx,
            } => {
                mounted_any = true;
                out = out.child(render_modified_block(
                    env,
                    &bkey,
                    &plan,
                    *before_idx,
                    *after_idx,
                    show_original,
                    style,
                ));
            }
            VisualBlockHunk::Inserted { after_idx } => {
                if !show_original {
                    mounted_any = true;
                    let blk = &plan.after_blocks[*after_idx];
                    let el = render_single_visual_block_styled(
                        env,
                        &bkey,
                        &plan.after_rope,
                        &plan.after_tree,
                        blk,
                        None,
                        DiffSide::After,
                        env.avail_width,
                        style,
                        false,
                    );
                    out = out.child(wrap_side_accent(el, blk.family, DiffSide::After, style));
                }
            }
            VisualBlockHunk::Deleted { before_idx } => {
                let blk = &plan.before_blocks[*before_idx];
                if show_original {
                    mounted_any = true;
                    let el = render_single_visual_block_styled(
                        env,
                        &bkey,
                        &plan.before_rope,
                        &plan.before_tree,
                        blk,
                        None,
                        DiffSide::Before,
                        env.avail_width,
                        style,
                        false,
                    );
                    out = out.child(wrap_side_accent(el, blk.family, DiffSide::Before, style));
                } else {
                    mounted_any = true;
                    out = out.child(render_deleted_placeholder(
                        env,
                        &bkey,
                        &plan.before_rope,
                        &plan.before_tree,
                        blk,
                        style,
                    ));
                }
            }
        }
    }

    if !mounted_any && show_original {
        out = out.child(
            text(tr("history.no_original"))
                .key(format!("{key}-no-original"))
                .w_full()
                .min_w(0.0)
                .font(env.theme.detail)
                .color(env.theme.muted)
                .wrap_anywhere(),
        );
    }

    Some(out)
}

#[allow(clippy::too_many_arguments)]
fn render_modified_block(
    env: &VisualDiffEnv<'_>,
    bkey: &str,
    plan: &VisualBlockDiffPlan,
    before_idx: usize,
    after_idx: usize,
    show_original: bool,
    style: EditorialDiffStyle,
) -> El {
    let b_blk = &plan.before_blocks[before_idx];
    let a_blk = &plan.after_blocks[after_idx];
    let side = if show_original {
        DiffSide::Before
    } else {
        DiffSide::After
    };

    if b_blk.family == a_blk.family {
        match a_blk.family {
            BlockFamily::Paragraph | BlockFamily::Heading => {
                if let (Some(b_leaf), Some(a_leaf)) = (
                    leaf(&plan.before_rope, &plan.before_tree, b_blk),
                    leaf(&plan.after_rope, &plan.after_tree, a_blk),
                ) {
                    let (b_vis, _, b_math, b_atoms) =
                        project_leaf_atoms(&plan.before_rope, &b_leaf);
                    let (a_vis, _, a_math, a_atoms) = project_leaf_atoms(&plan.after_rope, &a_leaf);
                    let (primary_rope, primary_leaf) = if show_original {
                        (&plan.before_rope, &b_leaf)
                    } else {
                        (&plan.after_rope, &a_leaf)
                    };

                    // Visible text and math are identical: only formatting, link
                    // destination, or Markdown delimiters changed.
                    if b_vis == a_vis && b_math.len() == a_math.len() {
                        let rendered = render_projected_leaf_diff_styled(
                            env,
                            bkey,
                            primary_rope,
                            primary_leaf,
                            None,
                            DiffSide::Neutral,
                            env.avail_width,
                            style,
                            false,
                        );
                        let note_el = if plan.before_blocks.len() == 1
                            && plan.after_blocks.len() == 1
                        {
                            semantic_note(env, bkey, plan, &b_leaf, &a_leaf, style)
                        } else {
                            let sub = compute_visual_block_diff(&b_blk.norm_src, &a_blk.norm_src);
                            sub.before_blocks
                                .first()
                                .and_then(|sb| leaf(&sub.before_rope, &sub.before_tree, sb))
                                .zip(
                                    sub.after_blocks
                                        .first()
                                        .and_then(|sa| leaf(&sub.after_rope, &sub.after_tree, sa)),
                                )
                                .and_then(|(sl, sr)| {
                                    semantic_note(env, bkey, &sub, &sl, &sr, style)
                                })
                        };
                        let caption = note_el.unwrap_or_else(|| {
                            text(tr("history.syntax_only_change"))
                                .key(format!("{bkey}-syntax-note"))
                                .font(env.theme.caption)
                                .color(env.theme.muted)
                                .wrap_anywhere()
                        });
                        return col()
                            .key(format!("{bkey}-meta-wrap"))
                            .w_full()
                            .min_w(0.0)
                            .pl(8.0)
                            .gap(4.0)
                            .border_sides(
                                [0.0, 0.0, 0.0, 2.0],
                                if show_original {
                                    style.del_color.alpha(0.65)
                                } else {
                                    env.theme.accent.alpha(0.65)
                                },
                            )
                            .child(rendered)
                            .child(caption);
                    }

                    let (del_atoms, ins_atoms) = diff_inline_atoms(&b_atoms, &a_atoms);
                    let changed = if show_original {
                        &del_atoms
                    } else {
                        &ins_atoms
                    };
                    let rendered = render_projected_leaf_diff_styled(
                        env,
                        bkey,
                        primary_rope,
                        primary_leaf,
                        Some(changed),
                        side,
                        env.avail_width,
                        style,
                        false,
                    );
                    if changed.is_empty() {
                        // Pure inline deletion (in Modified view) or pure inline
                        // insertion (in Original view): keep a calm side bar so
                        // the writer sees this line changed and can hold to compare.
                        let mut wrap = col()
                            .key(format!("{bkey}-inline-wrap"))
                            .w_full()
                            .min_w(0.0)
                            .pl(8.0)
                            .gap(3.0)
                            .border_sides(
                                [0.0, 0.0, 0.0, 2.0],
                                if show_original {
                                    style.ins_color.alpha(0.55)
                                } else {
                                    style.del_color.alpha(0.65)
                                },
                            )
                            .child(rendered);
                        if !show_original && !del_atoms.is_empty() {
                            wrap = wrap.child(
                                text(tr("history.removed_inline_hint"))
                                    .font(env.theme.caption)
                                    .color(env.theme.muted),
                            );
                        }
                        return wrap;
                    }
                    return col()
                        .key(format!("{bkey}-inline-wrap"))
                        .w_full()
                        .min_w(0.0)
                        .child(rendered);
                }
            }
            BlockFamily::Table => {
                if let (Some(old_tbl), Some(new_tbl)) = (
                    table(&plan.before_rope, &plan.before_tree, b_blk),
                    table(&plan.after_rope, &plan.after_tree, a_blk),
                ) {
                    let (primary_tbl, other_tbl) = if show_original {
                        (&old_tbl, &new_tbl)
                    } else {
                        (&new_tbl, &old_tbl)
                    };
                    let grid = render_table_grid(
                        env,
                        bkey,
                        primary_tbl,
                        Some(other_tbl),
                        side,
                        env.avail_width,
                        style,
                    )
                    .key(format!("{bkey}-table"));
                    if old_tbl.header == new_tbl.header && old_tbl.body == new_tbl.body {
                        return col().w_full().min_w(0.0).gap(4.0).child(grid).child(
                            text(tr("history.syntax_only_change"))
                                .key(format!("{bkey}-table-syntax-note"))
                                .font(env.theme.caption)
                                .color(env.theme.muted),
                        );
                    }
                    return grid;
                }
            }
            _ => {}
        }
    }

    let (p_rope, p_tree, p_blk, o_rope, o_tree, o_blk) = if show_original {
        (
            &plan.before_rope,
            &plan.before_tree,
            b_blk,
            &plan.after_rope,
            &plan.after_tree,
            a_blk,
        )
    } else {
        (
            &plan.after_rope,
            &plan.after_tree,
            a_blk,
            &plan.before_rope,
            &plan.before_tree,
            b_blk,
        )
    };
    render_single_visual_block_styled(
        env,
        bkey,
        p_rope,
        p_tree,
        p_blk,
        Some((o_rope, o_tree, o_blk)),
        side,
        env.avail_width,
        style,
        false,
    )
}

fn clean_block_summary(
    rope: &pica_buffer::Rope,
    tree: &pica_markdown::SyntaxTree,
    blk: &crate::agent_inline_review::block_diff::ParsedReviewBlock,
) -> String {
    let raw = if blk.family == BlockFamily::Table {
        table(rope, tree, blk)
            .map(|t| t.header.join(" · "))
            .unwrap_or_default()
    } else {
        let vp = pica_editor::ViewportProjection::new(
            rope,
            tree,
            pica_editor::ProjectionPolicy::Reading,
            &[],
            None,
        );
        pica_editor::present_block(rope, tree, &vp, blk.tree_index)
            .and_then(|p| {
                p.leaves.iter().find_map(|l| {
                    let vis = project_leaf_atoms(rope, l).0;
                    let trimmed = vis.trim();
                    (!trimmed.is_empty()).then(|| trimmed.to_owned())
                })
            })
            .unwrap_or_default()
    };
    let clean = raw.replace(['\n', '\r'], " ");
    let mut out = String::new();
    for (i, ch) in clean.trim().chars().enumerate() {
        if i >= 36 {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn render_deleted_placeholder(
    env: &VisualDiffEnv<'_>,
    bkey: &str,
    rope: &pica_buffer::Rope,
    tree: &pica_markdown::SyntaxTree,
    blk: &crate::agent_inline_review::block_diff::ParsedReviewBlock,
    style: EditorialDiffStyle,
) -> El {
    let kind = tr(blk.family.badge_i18n_key());
    let summary = clean_block_summary(rope, tree, blk);
    let label = if summary.is_empty() {
        tr_fmt!("history.deleted_block_generic", kind => kind)
    } else {
        tr_fmt!("history.deleted_block_summary", kind => kind, summary => summary)
    };
    row()
        .key(format!("{bkey}-deleted-placeholder"))
        .w_full()
        .min_w(0.0)
        .items_center()
        .gap(6.0)
        .px(10.0)
        .py(6.0)
        .radius(6.0)
        .fill(style.del_bg.alpha(0.32))
        .border_sides([0.0, 0.0, 0.0, 2.0], style.del_color.alpha(0.75))
        .child(
            text("−")
                .font(env.theme.caption_strong)
                .color(style.del_color)
                .shrink_by(0.0),
        )
        .child(
            text(label)
                .w_full()
                .min_w(0.0)
                .truncate()
                .font(env.theme.caption)
                .color(env.theme.muted),
        )
}

/// Adds a subtle left accent bar to purely inserted or deleted prose/list/table
/// blocks so whole-block additions/deletions stand out cleanly at a glance.
/// Rich blocks (Math, Mermaid, Image, Callout/Quote) already wrap themselves.
fn wrap_side_accent(
    inner: El,
    family: BlockFamily,
    side: DiffSide,
    style: EditorialDiffStyle,
) -> El {
    if matches!(
        family,
        BlockFamily::Math | BlockFamily::Mermaid | BlockFamily::Image | BlockFamily::QuoteOrCallout
    ) {
        return inner;
    }
    let color = match side {
        DiffSide::Before => style.del_color.alpha(0.75),
        DiffSide::After => style.ins_color.alpha(0.75),
        DiffSide::Neutral => return inner,
    };
    col()
        .w_full()
        .min_w(0.0)
        .pl(8.0)
        .border_sides([0.0, 0.0, 0.0, 2.0], color)
        .child(inner)
}
