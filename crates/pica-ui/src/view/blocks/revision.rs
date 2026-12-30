//! Read-only Markdown fragments shared by local history and both Agent paths.
//! These functions never own edit ranges. A failed projection leaves the caller
//! free to show the complete source, with the original decision boundaries.

use pica_buffer::{Revision, Rope, TextSource as _};
use pica_editor::{Container, Leaf, LeafKind, ProjectionPolicy, TableView, ViewportProjection};
use pica_markdown::SyntaxTree;
use rune::{El, Span, col, text};

use crate::agent_inline_review::block_diff::{
    BlockFamily, ParsedReviewBlock, VisualBlockDiffPlan, VisualBlockHunk,
    compute_visual_block_diff, project_leaf_atoms,
};
use crate::diff_ui::EditorialDiffStyle;
use crate::rich_islands::table::TableModel;
use crate::theme::CalloutFamily;

pub(crate) use super::state_compare::state_compare;
use super::table_code::callout_default_title;
pub(crate) use super::visual_diff_islands::VisualDiffEnv;
use super::visual_diff_islands::{
    DiffSide, render_embedded_table_leaf, render_projected_leaf_diff,
    render_projected_leaf_diff_unwrapped, render_single_visual_block, render_table_grid,
    wrap_leaf_containers, wrap_leaf_containers_slice,
};

/// A fragment has to fit in a single preview row. In particular do not parse
/// arbitrary slices of a code block as separate Markdown documents.
const MAX_FRAGMENT: usize = 4096;
/// Upper bound for full read-only Markdown clean rendering in Local History.
const MAX_CLEAN_FRAGMENT: usize = 64 * 1024;
const MAX_CLEAN_BLOCKS: usize = 64;

pub(crate) fn clean(env: &VisualDiffEnv<'_>, key: &str, md: &str) -> Option<El> {
    if md.len() > MAX_CLEAN_FRAGMENT || md.trim().is_empty() {
        return None;
    }
    let plan = compute_visual_block_diff("", md);
    if plan.after_blocks.is_empty() || plan.after_blocks.len() > MAX_CLEAN_BLOCKS {
        return None;
    }
    let mut out = col().w_full().min_w(0.0).gap(7.0);
    for (i, block) in plan.after_blocks.iter().enumerate() {
        out = out.child(render_single_visual_block(
            env,
            &format!("{key}-read-{i}"),
            &plan.after_rope,
            &plan.after_tree,
            block,
            None,
            DiffSide::Neutral,
            env.avail_width,
            EditorialDiffStyle::rendered(env.theme),
        ));
    }
    Some(out)
}

pub(crate) fn inline(
    env: &VisualDiffEnv<'_>,
    key: &str,
    before: &str,
    after: &str,
    metadata_only: bool,
) -> Option<El> {
    if before.len().max(after.len()) > MAX_FRAGMENT || before.trim() == after.trim() {
        return None;
    }
    let plan = compute_visual_block_diff(before, after);
    let style = EditorialDiffStyle::rendered(env.theme);

    // Fast path: single-block same-family edit (preserves exact existing semantics
    // for inline prose, metadata-only link/format notes, and cell-level table diffs).
    if let ([a], [b]) = (plan.before_blocks.as_slice(), plan.after_blocks.as_slice())
        && a.family == b.family
    {
        match a.family {
            BlockFamily::Paragraph | BlockFamily::Heading => {
                return super::editorial_inline::render_in_place_editorial_prose(
                    env,
                    key,
                    &plan,
                    style,
                    metadata_only,
                );
            }
            BlockFamily::Table => {
                let old = table(&plan.before_rope, &plan.before_tree, a)?;
                let new = table(&plan.after_rope, &plan.after_tree, b)?;
                grid_changes(before, &old, after, &new)?;
                return Some(
                    render_table_grid(
                        env,
                        key,
                        &new,
                        Some(&old),
                        DiffSide::Neutral,
                        env.avail_width,
                        style,
                    )
                    .key(format!("{key}-table")),
                );
            }
            BlockFamily::List if !metadata_only => {
                return render_list_inline_diff(env, key, &plan, a, b, style);
            }
            BlockFamily::QuoteOrCallout if !metadata_only => {
                if let Some(el) = render_quote_or_callout_inline_diff(env, key, &plan, a, b, style)
                {
                    return Some(el);
                }
            }
            _ => {}
        }
    }

    if metadata_only || plan.hunks.is_empty() {
        return None;
    }
    // Keep Agent proposal cards' unchanged-context collapsible blocks intact in
    // `visual_diff.rs`, while rendering pure multi-block/multi-paragraph diff
    // hunks visually (never falling back to raw Markdown source + empty-line pills).
    if plan.before_blocks.len() + plan.after_blocks.len() > 24
        || plan
            .hunks
            .iter()
            .any(|h| matches!(h, VisualBlockHunk::Unchanged { .. }))
    {
        return None;
    }
    render_multi_block_inline_diff(env, key, &plan, style)
}

fn render_list_inline_diff(
    env: &VisualDiffEnv<'_>,
    key: &str,
    plan: &VisualBlockDiffPlan,
    before_blk: &ParsedReviewBlock,
    after_blk: &ParsedReviewBlock,
    style: EditorialDiffStyle,
) -> Option<El> {
    let vp_b = ViewportProjection::new(
        &plan.before_rope,
        &plan.before_tree,
        ProjectionPolicy::Reading,
        &[],
        None,
    );
    let vp_a = ViewportProjection::new(
        &plan.after_rope,
        &plan.after_tree,
        ProjectionPolicy::Reading,
        &[],
        None,
    );
    let b_leaves = pica_editor::present_block(
        &plan.before_rope,
        &plan.before_tree,
        &vp_b,
        before_blk.tree_index,
    )?
    .leaves;
    let a_leaves = pica_editor::present_block(
        &plan.after_rope,
        &plan.after_tree,
        &vp_a,
        after_blk.tree_index,
    )?
    .leaves;
    if b_leaves.is_empty() || a_leaves.is_empty() {
        return None;
    }
    let b_keys: Vec<String> = b_leaves
        .iter()
        .map(|l| project_leaf_atoms(&plan.before_rope, l).0)
        .collect();
    let a_keys: Vec<String> = a_leaves
        .iter()
        .map(|l| project_leaf_atoms(&plan.after_rope, l).0)
        .collect();
    let b_refs: Vec<&str> = b_keys.iter().map(String::as_str).collect();
    let a_refs: Vec<&str> = a_keys.iter().map(String::as_str).collect();

    let mut out = col()
        .key(format!("{key}-list"))
        .w_full()
        .min_w(0.0)
        .gap(5.0);
    let mut row_i = 0usize;
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, &b_refs, &a_refs) {
        match op {
            similar::DiffOp::Equal { new_index, len, .. } => {
                for l in &a_leaves[new_index..new_index + len] {
                    out = out.child(render_projected_leaf_diff(
                        env,
                        &format!("{key}-li-{row_i}"),
                        &plan.after_rope,
                        l,
                        None,
                        DiffSide::Neutral,
                        env.avail_width,
                        style,
                    ));
                    row_i += 1;
                }
            }
            similar::DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for l in &b_leaves[old_index..old_index + old_len] {
                    let (_, _, _, atoms) = project_leaf_atoms(&plan.before_rope, l);
                    let all: std::collections::HashSet<usize> = (0..atoms.len()).collect();
                    out = out.child(render_projected_leaf_diff(
                        env,
                        &format!("{key}-li-{row_i}"),
                        &plan.before_rope,
                        l,
                        Some(&all),
                        DiffSide::Before,
                        env.avail_width,
                        style,
                    ));
                    row_i += 1;
                }
            }
            similar::DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for l in &a_leaves[new_index..new_index + new_len] {
                    let (_, _, _, atoms) = project_leaf_atoms(&plan.after_rope, l);
                    let all: std::collections::HashSet<usize> = (0..atoms.len()).collect();
                    out = out.child(render_projected_leaf_diff(
                        env,
                        &format!("{key}-li-{row_i}"),
                        &plan.after_rope,
                        l,
                        Some(&all),
                        DiffSide::After,
                        env.avail_width,
                        style,
                    ));
                    row_i += 1;
                }
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                let paired = old_len.min(new_len);
                for k in 0..paired {
                    let bl = &b_leaves[old_index + k];
                    let al = &a_leaves[new_index + k];
                    if let Some(inline_txt) =
                        super::editorial_inline::render_in_place_editorial_leaf_pair(
                            env,
                            &format!("{key}-li-{row_i}"),
                            &plan.before_rope,
                            bl,
                            &plan.after_rope,
                            al,
                            style,
                            (env.avail_width - 22.0).max(80.0),
                            true,
                        )
                    {
                        out = out.child(wrap_leaf_containers(inline_txt, al, env.theme, env.sheet));
                    } else {
                        let (_, _, _, b_atoms) = project_leaf_atoms(&plan.before_rope, bl);
                        let (_, _, _, a_atoms) = project_leaf_atoms(&plan.after_rope, al);
                        let b_all: std::collections::HashSet<usize> = (0..b_atoms.len()).collect();
                        let a_all: std::collections::HashSet<usize> = (0..a_atoms.len()).collect();
                        out = out
                            .child(render_projected_leaf_diff(
                                env,
                                &format!("{key}-li-{row_i}-b"),
                                &plan.before_rope,
                                bl,
                                Some(&b_all),
                                DiffSide::Before,
                                env.avail_width,
                                style,
                            ))
                            .child(render_projected_leaf_diff(
                                env,
                                &format!("{key}-li-{row_i}-a"),
                                &plan.after_rope,
                                al,
                                Some(&a_all),
                                DiffSide::After,
                                env.avail_width,
                                style,
                            ));
                    }
                    row_i += 1;
                }
                for l in &b_leaves[old_index + paired..old_index + old_len] {
                    let (_, _, _, atoms) = project_leaf_atoms(&plan.before_rope, l);
                    let all: std::collections::HashSet<usize> = (0..atoms.len()).collect();
                    out = out.child(render_projected_leaf_diff(
                        env,
                        &format!("{key}-li-{row_i}"),
                        &plan.before_rope,
                        l,
                        Some(&all),
                        DiffSide::Before,
                        env.avail_width,
                        style,
                    ));
                    row_i += 1;
                }
                for l in &a_leaves[new_index + paired..new_index + new_len] {
                    let (_, _, _, atoms) = project_leaf_atoms(&plan.after_rope, l);
                    let all: std::collections::HashSet<usize> = (0..atoms.len()).collect();
                    out = out.child(render_projected_leaf_diff(
                        env,
                        &format!("{key}-li-{row_i}"),
                        &plan.after_rope,
                        l,
                        Some(&all),
                        DiffSide::After,
                        env.avail_width,
                        style,
                    ));
                    row_i += 1;
                }
            }
        }
    }
    Some(out)
}

fn render_quote_or_callout_inline_diff(
    env: &VisualDiffEnv<'_>,
    key: &str,
    plan: &VisualBlockDiffPlan,
    before_blk: &ParsedReviewBlock,
    after_blk: &ParsedReviewBlock,
    style: EditorialDiffStyle,
) -> Option<El> {
    let vp_b = ViewportProjection::new(
        &plan.before_rope,
        &plan.before_tree,
        ProjectionPolicy::Reading,
        &[],
        None,
    );
    let vp_a = ViewportProjection::new(
        &plan.after_rope,
        &plan.after_tree,
        ProjectionPolicy::Reading,
        &[],
        None,
    );
    let b_all = pica_editor::present_block(
        &plan.before_rope,
        &plan.before_tree,
        &vp_b,
        before_blk.tree_index,
    )?
    .leaves;
    let a_all = pica_editor::present_block(
        &plan.after_rope,
        &plan.after_tree,
        &vp_a,
        after_blk.tree_index,
    )?
    .leaves;
    if b_all.is_empty() || a_all.is_empty() {
        return None;
    }

    let detect_outer = |leaves: &[Leaf]| -> Option<Option<String>> {
        if let Some(Container::Callout { kind, range, .. }) = leaves[0].containers.first() {
            let all_match = leaves.iter().all(|l| {
                matches!(
                    l.containers.first(),
                    Some(Container::Callout { kind: k, range: r, .. })
                        if k == kind && r == range
                )
            });
            return all_match.then(|| Some(kind.clone()));
        }
        if leaves
            .iter()
            .all(|l| matches!(l.containers.first(), Some(Container::Quote)))
        {
            return Some(None);
        }
        None
    };

    let b_outer = detect_outer(&b_all)?;
    let a_outer = detect_outer(&a_all)?;
    if b_outer != a_outer {
        return None;
    }
    let shared_callout = a_outer;
    let inner_width = if shared_callout.is_some() {
        (env.avail_width - 28.0).max(120.0)
    } else {
        (env.avail_width - 14.0).max(120.0)
    };

    let filter_empty_callout_header = |rope: &Rope, leaves: Vec<Leaf>| -> Vec<Leaf> {
        leaves
            .into_iter()
            .enumerate()
            .filter(|(idx, leaf)| {
                if shared_callout.is_some() && *idx == 0 && !matches!(leaf.kind, LeafKind::Table) {
                    let (vis, _, math_mounts, _) = project_leaf_atoms(rope, leaf);
                    return !(vis.trim().is_empty() && math_mounts.is_empty());
                }
                true
            })
            .map(|(_, l)| l)
            .collect()
    };
    let b_leaves = filter_empty_callout_header(&plan.before_rope, b_all);
    let a_leaves = filter_empty_callout_header(&plan.after_rope, a_all);

    let leaf_key = |rope: &Rope, l: &Leaf| -> String {
        if matches!(l.kind, LeafKind::Table) {
            format!("__table__:{}", rope.slice(l.range.clone()))
        } else {
            project_leaf_atoms(rope, l).0
        }
    };
    let b_keys: Vec<String> = b_leaves
        .iter()
        .map(|l| leaf_key(&plan.before_rope, l))
        .collect();
    let a_keys: Vec<String> = a_leaves
        .iter()
        .map(|l| leaf_key(&plan.after_rope, l))
        .collect();
    let b_refs: Vec<&str> = b_keys.iter().map(String::as_str).collect();
    let a_refs: Vec<&str> = a_keys.iter().map(String::as_str).collect();

    let render_single =
        |scope: String, rope: &Rope, tree: &SyntaxTree, leaf: &Leaf, side: DiffSide| -> El {
            let inner = if matches!(leaf.kind, LeafKind::Table) {
                render_embedded_table_leaf(
                    env,
                    &scope,
                    rope,
                    tree,
                    leaf,
                    None,
                    side,
                    inner_width,
                    style,
                )
            } else {
                let changed = (side != DiffSide::Neutral).then(|| {
                    let (_, _, _, atoms) = project_leaf_atoms(rope, leaf);
                    (0..atoms.len()).collect::<std::collections::HashSet<usize>>()
                });
                render_projected_leaf_diff_unwrapped(
                    env,
                    &scope,
                    rope,
                    leaf,
                    changed.as_ref(),
                    side,
                    inner_width,
                    style,
                )
            };
            let remaining = leaf.containers.get(1..).unwrap_or(&[]);
            wrap_leaf_containers_slice(inner, remaining, env.theme, env.sheet)
        };

    let mut stack = col().w_full().min_w(0.0).gap(5.0);
    let mut row_i = 0usize;
    for op in similar::capture_diff_slices(similar::Algorithm::Myers, &b_refs, &a_refs) {
        match op {
            similar::DiffOp::Equal { new_index, len, .. } => {
                for l in &a_leaves[new_index..new_index + len] {
                    stack = stack.child(render_single(
                        format!("{key}-qc-{row_i}"),
                        &plan.after_rope,
                        &plan.after_tree,
                        l,
                        DiffSide::Neutral,
                    ));
                    row_i += 1;
                }
            }
            similar::DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for l in &b_leaves[old_index..old_index + old_len] {
                    stack = stack.child(render_single(
                        format!("{key}-qc-{row_i}"),
                        &plan.before_rope,
                        &plan.before_tree,
                        l,
                        DiffSide::Before,
                    ));
                    row_i += 1;
                }
            }
            similar::DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for l in &a_leaves[new_index..new_index + new_len] {
                    stack = stack.child(render_single(
                        format!("{key}-qc-{row_i}"),
                        &plan.after_rope,
                        &plan.after_tree,
                        l,
                        DiffSide::After,
                    ));
                    row_i += 1;
                }
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                let paired = old_len.min(new_len);
                for k in 0..paired {
                    let bl = &b_leaves[old_index + k];
                    let al = &a_leaves[new_index + k];
                    let remaining = al.containers.get(1..).unwrap_or(&[]);
                    if matches!(bl.kind, LeafKind::Table) && matches!(al.kind, LeafKind::Table) {
                        let tbl = render_embedded_table_leaf(
                            env,
                            &format!("{key}-qc-{row_i}-tbl"),
                            &plan.after_rope,
                            &plan.after_tree,
                            al,
                            Some((&plan.before_rope, &plan.before_tree, bl)),
                            DiffSide::Neutral,
                            inner_width,
                            style,
                        );
                        stack = stack.child(wrap_leaf_containers_slice(
                            tbl, remaining, env.theme, env.sheet,
                        ));
                    } else if !matches!(bl.kind, LeafKind::Table)
                        && !matches!(al.kind, LeafKind::Table)
                        && let Some(inline_el) =
                            super::editorial_inline::render_in_place_editorial_leaf_pair(
                                env,
                                &format!("{key}-qc-{row_i}"),
                                &plan.before_rope,
                                bl,
                                &plan.after_rope,
                                al,
                                style,
                                inner_width,
                                true,
                            )
                    {
                        stack = stack.child(wrap_leaf_containers_slice(
                            inline_el, remaining, env.theme, env.sheet,
                        ));
                    } else {
                        stack = stack
                            .child(render_single(
                                format!("{key}-qc-{row_i}-b"),
                                &plan.before_rope,
                                &plan.before_tree,
                                bl,
                                DiffSide::Before,
                            ))
                            .child(render_single(
                                format!("{key}-qc-{row_i}-a"),
                                &plan.after_rope,
                                &plan.after_tree,
                                al,
                                DiffSide::After,
                            ));
                    }
                    row_i += 1;
                }
                for l in &b_leaves[old_index + paired..old_index + old_len] {
                    stack = stack.child(render_single(
                        format!("{key}-qc-{row_i}"),
                        &plan.before_rope,
                        &plan.before_tree,
                        l,
                        DiffSide::Before,
                    ));
                    row_i += 1;
                }
                for l in &a_leaves[new_index + paired..new_index + new_len] {
                    stack = stack.child(render_single(
                        format!("{key}-qc-{row_i}"),
                        &plan.after_rope,
                        &plan.after_tree,
                        l,
                        DiffSide::After,
                    ));
                    row_i += 1;
                }
            }
        }
    }

    if let Some(kind) = shared_callout {
        let family = CalloutFamily::from_kind(&kind);
        let (accent, bg) = env.theme.callout_colors(family);
        Some(
            col()
                .key(format!("{key}-callout"))
                .w_full()
                .min_w(0.0)
                .px(12.0)
                .py(8.0)
                .gap(5.0)
                .radius(6.0)
                .fill(bg)
                .border(1.0, accent.alpha(if env.theme.dark { 0.28 } else { 0.22 }))
                .border_sides([0.0, 0.0, 0.0, 3.0], accent)
                .child(
                    text(callout_default_title(&kind))
                        .font(env.theme.caption_strong)
                        .color(accent),
                )
                .child(stack),
        )
    } else {
        Some(
            col()
                .key(format!("{key}-quote"))
                .w_full()
                .min_w(0.0)
                .pl(10.0)
                .border_sides([0.0, 0.0, 0.0, 2.0], env.sheet.quote.accent_color)
                .child(stack),
        )
    }
}

fn render_multi_block_inline_diff(
    env: &VisualDiffEnv<'_>,
    key: &str,
    plan: &VisualBlockDiffPlan,
    style: EditorialDiffStyle,
) -> Option<El> {
    let mut out = col()
        .key(format!("{key}-multi"))
        .w_full()
        .min_w(0.0)
        .gap(7.0);
    for (hi, hunk) in plan.hunks.iter().enumerate() {
        match hunk {
            VisualBlockHunk::Unchanged { after_indices, .. } => {
                for ai in after_indices.clone() {
                    let blk = &plan.after_blocks[ai];
                    out = out.child(render_single_visual_block(
                        env,
                        &format!("{key}-u-{hi}-{ai}"),
                        &plan.after_rope,
                        &plan.after_tree,
                        blk,
                        None,
                        DiffSide::Neutral,
                        env.avail_width,
                        style,
                    ));
                }
            }
            VisualBlockHunk::Modified {
                before_idx,
                after_idx,
            } => {
                let b_blk = &plan.before_blocks[*before_idx];
                let a_blk = &plan.after_blocks[*after_idx];
                if b_blk.family == a_blk.family {
                    match a_blk.family {
                        BlockFamily::Paragraph | BlockFamily::Heading => {
                            if let (Some(bl), Some(al)) = (
                                leaf(&plan.before_rope, &plan.before_tree, b_blk),
                                leaf(&plan.after_rope, &plan.after_tree, a_blk),
                            ) && let Some(inline_el) =
                                super::editorial_inline::render_in_place_editorial_leaf_pair(
                                    env,
                                    &format!("{key}-m-{hi}"),
                                    &plan.before_rope,
                                    &bl,
                                    &plan.after_rope,
                                    &al,
                                    style,
                                    env.avail_width,
                                    false,
                                )
                            {
                                out = out.child(inline_el);
                                continue;
                            }
                        }
                        BlockFamily::List => {
                            if let Some(list_el) = render_list_inline_diff(
                                env,
                                &format!("{key}-m-{hi}"),
                                plan,
                                b_blk,
                                a_blk,
                                style,
                            ) {
                                out = out.child(list_el);
                                continue;
                            }
                        }
                        BlockFamily::QuoteOrCallout => {
                            if let Some(qc_el) = render_quote_or_callout_inline_diff(
                                env,
                                &format!("{key}-m-{hi}"),
                                plan,
                                b_blk,
                                a_blk,
                                style,
                            ) {
                                out = out.child(qc_el);
                                continue;
                            }
                        }
                        BlockFamily::Table => {
                            if let (Some(old), Some(new)) = (
                                table(&plan.before_rope, &plan.before_tree, b_blk),
                                table(&plan.after_rope, &plan.after_tree, a_blk),
                            ) && old.header == new.header
                                && old.body.len() == new.body.len()
                            {
                                out = out.child(render_table_grid(
                                    env,
                                    &format!("{key}-m-{hi}-tbl"),
                                    &new,
                                    Some(&old),
                                    DiffSide::Neutral,
                                    env.avail_width,
                                    style,
                                ));
                                continue;
                            }
                        }
                        _ => {}
                    }
                }
                let before_el = render_single_visual_block(
                    env,
                    &format!("{key}-m-{hi}-b"),
                    &plan.before_rope,
                    &plan.before_tree,
                    b_blk,
                    Some((&plan.after_rope, &plan.after_tree, a_blk)),
                    DiffSide::Before,
                    env.avail_width,
                    style,
                );
                let after_el = render_single_visual_block(
                    env,
                    &format!("{key}-m-{hi}-a"),
                    &plan.after_rope,
                    &plan.after_tree,
                    a_blk,
                    Some((&plan.before_rope, &plan.before_tree, b_blk)),
                    DiffSide::After,
                    env.avail_width,
                    style,
                );
                out = out.child(
                    col()
                        .w_full()
                        .min_w(0.0)
                        .gap(4.0)
                        .child(before_el)
                        .child(after_el),
                );
            }
            VisualBlockHunk::Deleted { before_idx } => {
                let b_blk = &plan.before_blocks[*before_idx];
                out = out.child(render_single_visual_block(
                    env,
                    &format!("{key}-d-{hi}"),
                    &plan.before_rope,
                    &plan.before_tree,
                    b_blk,
                    None,
                    DiffSide::Before,
                    env.avail_width,
                    style,
                ));
            }
            VisualBlockHunk::Inserted { after_idx } => {
                let a_blk = &plan.after_blocks[*after_idx];
                out = out.child(render_single_visual_block(
                    env,
                    &format!("{key}-i-{hi}"),
                    &plan.after_rope,
                    &plan.after_tree,
                    a_blk,
                    None,
                    DiffSide::After,
                    env.avail_width,
                    style,
                ));
            }
        }
    }
    Some(out)
}

pub(super) fn leaf(rope: &Rope, tree: &SyntaxTree, block: &ParsedReviewBlock) -> Option<Leaf> {
    let proj = ViewportProjection::new(rope, tree, ProjectionPolicy::Reading, &[], None);
    let mut leaves = pica_editor::present_block(rope, tree, &proj, block.tree_index)?.leaves;
    if leaves.len() == 1 {
        leaves.pop()
    } else {
        None
    }
}

pub(super) fn table(
    rope: &Rope,
    tree: &SyntaxTree,
    block: &ParsedReviewBlock,
) -> Option<TableModel> {
    let leaf = leaf(rope, tree, block)?;
    let view = TableView::at(tree, leaf.content_range.start)?;
    Some(TableModel::from_table(
        rope,
        tree,
        &view,
        &leaf.runs,
        Revision::default(),
        "revision",
    ))
}

/// Require identical Markdown outside the changed plain cells. This also
/// catches alignment changes, differences in hidden URLs, and escaped pipes.
fn grid_changes(
    before: &str,
    a: &TableModel,
    after: &str,
    b: &TableModel,
) -> Option<Vec<(usize, usize)>> {
    let mut cells = Vec::new();
    if a.header != b.header || a.body.len() != b.body.len() || a.schema_columns != b.schema_columns
    {
        return None;
    }
    let mut prev_a = 0;
    let mut prev_b = 0;
    for (row, (aa, bb)) in a.body.iter().zip(&b.body).enumerate() {
        if aa.len() != bb.len() || aa.len() != a.header.len() {
            return None;
        }
        for (col, (left, right)) in aa.iter().zip(bb).enumerate() {
            if left == right {
                continue;
            }
            let (Some(x), Some(y)) = (
                a.cell_ranges.get(row + 1).and_then(|r| r.get(col)),
                b.cell_ranges.get(row + 1).and_then(|r| r.get(col)),
            ) else {
                return None;
            };
            if before.get(prev_a..x.start.get()) != after.get(prev_b..y.start.get())
                || before.get(x.start.get()..x.end.get()).map(str::trim) != Some(left.as_str())
                || after.get(y.start.get()..y.end.get()).map(str::trim) != Some(right.as_str())
            {
                return None;
            }
            cells.push((row, col));
            prev_a = x.end.get();
            prev_b = y.end.get();
        }
    }
    (!cells.is_empty() && before[prev_a..] == after[prev_b..]).then_some(cells)
}

pub(super) fn replacement(
    old: &str,
    new: &str,
    env: &VisualDiffEnv<'_>,
    style: EditorialDiffStyle,
) -> El {
    let old = if old.is_empty() { "∅" } else { old };
    let new = if new.is_empty() { "∅" } else { new };
    let label = format!("{old} → {new}");
    let start = label.len() - new.len();
    let end = label.len();
    text(label)
        .w_full()
        .min_w(0.0)
        .wrap_anywhere()
        .font(env.theme.detail)
        .color(env.theme.muted)
        .spans(vec![
            Span::new(0, old.len()).color(style.del_color),
            Span::new(start, end)
                .color(style.ins_color)
                .underline(style.ins_color),
        ])
        .text_highlight(rune::TextHighlight::new(0..old.len(), style.del_bg).radius(2.))
        .text_highlight(rune::TextHighlight::new(start..end, style.ins_bg).radius(2.))
        .strikes(vec![(0, old.len(), Some(style.del_strike_color))])
}

/// A label for a mounted change. Only an exact one-cell replacement can
/// promise that restoring the underlying table affects just that value.
pub(crate) struct ChangeLabel {
    pub kind: &'static str,
    pub title: String,
    pub values: Option<(String, String)>,
}

pub(crate) fn describe(before: &str, after: &str) -> Option<ChangeLabel> {
    if before.len().max(after.len()) > MAX_FRAGMENT {
        return None;
    }
    let plan = compute_visual_block_diff(before, after);
    let ([a], [b]) = (plan.before_blocks.as_slice(), plan.after_blocks.as_slice()) else {
        return None;
    };
    if a.family != b.family {
        return None;
    }
    match a.family {
        BlockFamily::Table => {
            let left = table(&plan.before_rope, &plan.before_tree, a)?;
            let right = table(&plan.after_rope, &plan.after_tree, b)?;
            let changed = grid_changes(before, &left, after, &right);
            let (title, values) = if let Some(&[(row, col)]) = changed.as_deref() {
                let head = &right.header[col];
                let first = &right.body[row][0];
                (
                    if col == 0 || first.is_empty() {
                        head.to_owned()
                    } else {
                        format!("{first} · {head}")
                    },
                    Some((left.body[row][col].clone(), right.body[row][col].clone())),
                )
            } else {
                (right.header.join(" · "), None)
            };
            Some(ChangeLabel {
                kind: "history.grid_kind",
                title,
                values,
            })
        }
        BlockFamily::Heading | BlockFamily::Paragraph => {
            let l = leaf(&plan.before_rope, &plan.before_tree, a)?;
            let r = leaf(&plan.after_rope, &plan.after_tree, b)?;
            let (kind, mut title, old, new) =
                super::editorial_inline::semantic_change(&plan, &l, &r)?;
            let kind = if kind == "link" {
                if let Some(run) = r.runs.iter().find(|r| {
                    r.link.as_ref().is_some_and(|t| t.destination == new)
                        && !r.style.contains(pica_editor::RunStyle::SYNTAX)
                }) {
                    title = plan.after_rope.slice(run.range.clone()).into_owned();
                }
                "history.link_kind"
            } else {
                "history.format_kind"
            };
            Some(ChangeLabel {
                kind,
                title,
                values: Some((old, new)),
            })
        }
        _ => None,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rewrite {
    Original,
    Current,
    Both,
}

/// Long prose replacements are easier to read one version at a time. The
/// button stays above the paragraph so it never moves with the paragraph end.
pub(crate) fn rewrite(
    env: &VisualDiffEnv<'_>,
    key: &str,
    before: &str,
    after: &str,
    view: Rewrite,
    toggle: impl Fn(&mut crate::state::WorkbenchState, &mut rune::Tx) + 'static,
) -> Option<El> {
    use crate::agent_inline_review::adaptive::{HEAVY_REWRITE_THRESHOLD, compute_change_ratio};
    use crate::agent_inline_review::block_diff::project_leaf_atoms;
    use crate::i18n::tr;
    use crate::ui_kit::{Tone, action_chip_tx};
    if before.len().max(after.len()) > MAX_FRAGMENT
        || before.trim().is_empty()
        || after.trim().is_empty()
    {
        return None;
    }
    let plan = compute_visual_block_diff(before, after);
    let ([a], [b]) = (plan.before_blocks.as_slice(), plan.after_blocks.as_slice()) else {
        return None;
    };
    if !matches!(a.family, BlockFamily::Paragraph | BlockFamily::Heading)
        || a.family != b.family
        || compute_change_ratio(before, after) < HEAVY_REWRITE_THRESHOLD
    {
        return None;
    }
    let old = leaf(&plan.before_rope, &plan.before_tree, a)?;
    let new = leaf(&plan.after_rope, &plan.after_tree, b)?;
    if project_leaf_atoms(&plan.before_rope, &old).0 == project_leaf_atoms(&plan.after_rope, &new).0
    {
        return None;
    }
    let (label, action) = match view {
        Rewrite::Original => ("history.original", "history.show_changes"),
        Rewrite::Current => ("history.rewritten", "history.show_original"),
        Rewrite::Both => ("review.inline_before_label", "review.hide_comparison"),
    };
    let mut body = col().w_full().min_w(0.).gap(4.).child(
        rune::row()
            .items_center()
            .gap(6.)
            .child(
                text(tr(label))
                    .font(env.theme.caption_strong)
                    .color(env.theme.muted),
            )
            .child(
                action_chip_tx(
                    format!("{key}-compare-original"),
                    tr(action),
                    Tone::Neutral,
                    false,
                    false,
                    env.theme,
                    toggle,
                )
                .preserve_focus_on_press(true),
            ),
    );
    if view == Rewrite::Both {
        body = body
            .child(clean(env, &format!("{key}-before"), before)?)
            .child(
                text(tr("review.inline_after_label"))
                    .font(env.theme.caption_strong)
                    .color(env.theme.muted),
            );
    }
    Some(body.child(clean(
        env,
        key,
        if view == Rewrite::Original {
            before
        } else {
            after
        },
    )?))
}
