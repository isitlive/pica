//! Read-only Markdown fragments shared by local history and both Agent paths.
//! These functions never own edit ranges. A failed projection leaves the caller
//! free to show the complete source, with the original decision boundaries.

use pica_buffer::{Revision, Rope, TextSource as _};
use pica_editor::{Leaf, ProjectionPolicy, TableView, ViewportProjection};
use pica_markdown::SyntaxTree;
use rune::{El, Span, col, text};

use crate::agent_inline_review::block_diff::{
    BlockFamily, ParsedReviewBlock, compute_visual_block_diff,
};
use crate::diff_ui::EditorialDiffStyle;
use crate::rich_islands::table::TableModel;

pub(crate) use super::visual_diff_islands::VisualDiffEnv;
use super::visual_diff_islands::{DiffSide, render_single_visual_block, render_table_grid};

/// A fragment has to fit in a single preview row. In particular do not parse
/// arbitrary slices of a code block as separate Markdown documents.
const MAX_FRAGMENT: usize = 4096;

pub(crate) fn clean(env: &VisualDiffEnv<'_>, key: &str, md: &str) -> Option<El> {
    if md.len() > MAX_FRAGMENT || md.trim().is_empty() {
        return None;
    }
    let plan = compute_visual_block_diff("", md);
    if plan.after_blocks.is_empty() || plan.after_blocks.len() > 12 {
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
    let ([a], [b]) = (plan.before_blocks.as_slice(), plan.after_blocks.as_slice()) else {
        return None;
    };
    if a.family != b.family {
        return None;
    }
    let style = EditorialDiffStyle::rendered(env.theme);
    match a.family {
        BlockFamily::Paragraph | BlockFamily::Heading => {
            super::editorial_inline::render_in_place_editorial_prose(
                env,
                key,
                &plan,
                style,
                metadata_only,
            )
        }
        BlockFamily::Table => {
            let old = table(&plan.before_rope, &plan.before_tree, a)?;
            let new = table(&plan.after_rope, &plan.after_tree, b)?;
            grid_changes(before, &old, after, &new)?;
            Some(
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
            )
        }
        _ => None,
    }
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

fn table(rope: &Rope, tree: &SyntaxTree, block: &ParsedReviewBlock) -> Option<TableModel> {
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
