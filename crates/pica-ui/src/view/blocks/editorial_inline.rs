//! In-place Editorial Track Changes prose renderer (#585 §4).
//!
//! Renders light prose/heading/list edits (`change_ratio < 0.40`) directly
//! inside a single rendered block — deleted words appear at their exact original
//! position with soft terracotta strikethrough, inserted words appear at their
//! exact new position with a gentle wash, and real typography + inline RaTeX
//! `$...$` formulas stay intact without splitting the sentence into two stacked
//! cards.

use std::ops::Range;

use pica_buffer::{Rope, TextSource as _};
use pica_editor::{Leaf, LeafKind, RunStyle};
use rune::{Color, El, InlineBox, Span, TextHighlight, col, row, text};

use crate::agent_inline_review::adaptive::{HEAVY_REWRITE_THRESHOLD, compute_change_ratio};
use crate::agent_inline_review::block_diff::VisualBlockDiffPlan;
use crate::agent_inline_review::block_diff::{ProjectedInlineAtom, project_leaf_atoms};
use crate::diff_ui::EditorialDiffStyle;
use crate::i18n::tr;
use crate::rich_islands::math::{inline_math_box_sized_mode, inline_math_image_sized_mode};
use crate::theme::cjk_punctuation_span_styles;

use super::super::leaves::styled_run_span;
use super::visual_diff_islands::VisualDiffEnv;

/// Renders an in-place word/CJK-level editorial diff directly between two single
/// prose leaves (shared by single-paragraph diffs, list-item diffs, and multi-block diffs).
#[allow(clippy::too_many_arguments)]
pub(super) fn render_in_place_editorial_leaf_pair(
    env: &VisualDiffEnv<'_>,
    scope_key: &str,
    before_rope: &Rope,
    before_leaf: &Leaf,
    after_rope: &Rope,
    after_leaf: &Leaf,
    style: EditorialDiffStyle,
    pane_width: f32,
    allow_heavy_rewrite: bool,
) -> Option<El> {
    if !is_inline_prose_leaf(&before_leaf.kind) || before_leaf.kind != after_leaf.kind {
        return None;
    }
    let (b_vis, b_runs, b_math, b_atoms) = project_leaf_atoms(before_rope, before_leaf);
    let (a_vis, a_runs, a_math, a_atoms) = project_leaf_atoms(after_rope, after_leaf);
    if b_vis == a_vis && b_math.is_empty() && a_math.is_empty() {
        return None;
    }
    if b_atoms
        .iter()
        .map(|a| &a.key)
        .eq(a_atoms.iter().map(|a| &a.key))
        || (!allow_heavy_rewrite && compute_change_ratio(&b_vis, &a_vis) >= HEAVY_REWRITE_THRESHOLD)
        || links(before_leaf) != links(after_leaf)
    {
        return None;
    }
    let is_heading = matches!(after_leaf.kind, LeafKind::Heading { .. });
    let block_style = env.sheet.block_for_leaf(&after_leaf.kind);
    let host_font = block_style.font;
    let host_color = block_style.color;
    let host_size = host_font.size;
    let host_lh = host_font.line_px();

    let a_keys: Vec<&str> = b_atoms.iter().map(|a| a.key.as_str()).collect();
    let b_keys: Vec<&str> = a_atoms.iter().map(|a| a.key.as_str()).collect();

    let mut visible = String::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut strikes: Vec<(usize, usize, Option<Color>)> = Vec::new();
    let mut baseline_offsets: Vec<(Range<usize>, f32)> = Vec::new();
    let mut highlights: Vec<TextHighlight> = Vec::new();
    let mut mounted_math: Vec<(usize, String, bool, Option<Color>, bool)> = Vec::new();

    #[allow(clippy::too_many_arguments)]
    let mut append_atom =
        |atom: &ProjectedInlineAtom,
         src_vis: &str,
         src_runs: &[(Range<usize>, RunStyle, Option<pica_editor::TokenClass>)],
         src_rope: &Rope,
         src_math: &[(usize, crate::rich_islands::math::InlineMathSpan)],
         kind: AtomDiffKind| {
            let out_start = visible.len();
            if let Some(m_idx) = atom.math_index {
                if let Some((_, m_span)) = src_math.get(m_idx) {
                    let latex = src_rope.slice(m_span.body.clone()).into_owned();
                    visible.push('\u{FFFC}');
                    let tint = match kind {
                        AtomDiffKind::Equal => None,
                        AtomDiffKind::Delete => Some(style.del_bg),
                        AtomDiffKind::Insert => Some(style.ins_bg),
                    };
                    mounted_math.push((
                        out_start,
                        latex,
                        m_span.display,
                        tint,
                        kind == AtomDiffKind::Delete,
                    ));
                }
                return;
            }
            let slice = &src_vis[atom.rendered_range.clone()];
            if slice.is_empty() {
                return;
            }
            visible.push_str(slice);
            let out_end = visible.len();
            for (rr, run_style, class) in src_runs {
                let ov_start = rr.start.max(atom.rendered_range.start);
                let ov_end = rr.end.min(atom.rendered_range.end);
                if ov_start < ov_end {
                    let dst = (out_start + (ov_start - atom.rendered_range.start))
                        ..(out_start + (ov_end - atom.rendered_range.start));
                    let (span, strike_c, base_off) = styled_run_span(
                        *run_style,
                        *class,
                        dst.clone(),
                        host_size,
                        host_lh,
                        is_heading,
                        false,
                        env.theme,
                        env.sheet,
                        true,
                    );
                    if let Some(off) = base_off {
                        baseline_offsets.push((dst.clone(), off));
                    }
                    spans.push(span);
                    if let Some(sc) = strike_c {
                        strikes.push((dst.start, dst.end, Some(sc)));
                    }
                }
            }
            match kind {
                AtomDiffKind::Equal => {}
                AtomDiffKind::Delete => {
                    spans.push(Span::new(out_start, out_end).color(style.del_color));
                    strikes.push((out_start, out_end, Some(style.del_strike_color)));
                    highlights
                        .push(TextHighlight::new(out_start..out_end, style.del_bg).radius(2.0));
                }
                AtomDiffKind::Insert => {
                    spans.push(
                        Span::new(out_start, out_end)
                            .color(style.ins_color)
                            .underline(style.ins_color),
                    );
                    highlights
                        .push(TextHighlight::new(out_start..out_end, style.ins_bg).radius(2.0));
                }
            }
        };

    for op in similar::capture_diff_slices(similar::Algorithm::Myers, &a_keys, &b_keys) {
        match op {
            similar::DiffOp::Equal { new_index, len, .. } => {
                for atom in &a_atoms[new_index..new_index + len] {
                    append_atom(
                        atom,
                        &a_vis,
                        &a_runs,
                        after_rope,
                        &a_math,
                        AtomDiffKind::Equal,
                    );
                }
            }
            similar::DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for atom in &b_atoms[old_index..old_index + old_len] {
                    append_atom(
                        atom,
                        &b_vis,
                        &b_runs,
                        before_rope,
                        &b_math,
                        AtomDiffKind::Delete,
                    );
                }
            }
            similar::DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for atom in &a_atoms[new_index..new_index + new_len] {
                    append_atom(
                        atom,
                        &a_vis,
                        &a_runs,
                        after_rope,
                        &a_math,
                        AtomDiffKind::Insert,
                    );
                }
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                for atom in &b_atoms[old_index..old_index + old_len] {
                    append_atom(
                        atom,
                        &b_vis,
                        &b_runs,
                        before_rope,
                        &b_math,
                        AtomDiffKind::Delete,
                    );
                }
                for atom in &a_atoms[new_index..new_index + new_len] {
                    append_atom(
                        atom,
                        &a_vis,
                        &a_runs,
                        after_rope,
                        &a_math,
                        AtomDiffKind::Insert,
                    );
                }
            }
        }
    }

    let cjk_spans = cjk_punctuation_span_styles(&visible, &spans, None);
    let mut txt = text(if visible.is_empty() {
        " ".to_owned()
    } else {
        visible
    })
    .key(format!("{scope_key}-editorial"))
    .w_full()
    .min_w(0.0)
    .font(host_font)
    .color(host_color)
    .wrap_anywhere();

    if !spans.is_empty() {
        txt = txt.spans(spans);
    }
    if !cjk_spans.is_empty() {
        txt = txt.span_styles(cjk_spans);
    }
    if !strikes.is_empty() {
        txt = txt.strikes(strikes);
    }
    if !baseline_offsets.is_empty() {
        txt = txt.span_baseline_offsets(baseline_offsets);
    }
    for hl in highlights {
        txt = txt.text_highlight(hl);
    }

    let math_size = env.sheet.inline_math_size(&after_leaf.kind);
    let max_inline_w = (pane_width - 12.0).max(72.0);
    for (byte_pos, latex, display, tint, is_deleted) in mounted_math {
        let color = if is_deleted {
            style.del_color
        } else {
            host_color
        };
        let box_opt = inline_math_box_sized_mode(
            &env.host.app.islands.math,
            &latex,
            display,
            math_size,
            color,
            env.scale,
            false,
        );
        if let Some(bg) = tint {
            if let Some((w, h, baseline, widget)) = box_opt {
                let total_w = (w + 4.0).min(max_inline_w);
                let inner = if w + 4.0 > max_inline_w {
                    row()
                        .w((total_w - 4.0).max(40.0))
                        .max_w((total_w - 4.0).max(40.0))
                        .scroll_x()
                        .items_center()
                        .child(widget)
                } else {
                    widget
                };
                let pill = row()
                    .w(total_w)
                    .px(2.0)
                    .radius(3.0)
                    .fill(bg)
                    .items_center()
                    .child(inner);
                txt = txt.inline(
                    byte_pos,
                    InlineBox::new(total_w, h).baseline(baseline),
                    pill,
                );
            } else {
                let fallback = row().px(3.0).radius(3.0).fill(bg).child(
                    text(format!("${}$", latex.trim()))
                        .font(env.theme.mono_xs)
                        .color(color),
                );
                txt = txt.inline(
                    byte_pos,
                    InlineBox::new(48.0, host_lh).baseline(host_size),
                    fallback,
                );
            }
            continue;
        }
        if let Some((w, h, baseline, widget)) = box_opt {
            if w > max_inline_w {
                let lane = row()
                    .w(max_inline_w)
                    .max_w(max_inline_w)
                    .scroll_x()
                    .items_center()
                    .child(widget);
                txt = txt.inline(
                    byte_pos,
                    InlineBox::new(max_inline_w, h).baseline(baseline),
                    lane,
                );
            } else if let Some(img) = inline_math_image_sized_mode(
                &env.host.app.islands.math,
                &latex,
                display,
                math_size,
                color,
                env.scale,
                false,
            ) {
                txt = txt.inline_image(byte_pos..(byte_pos + '\u{FFFC}'.len_utf8()), img);
            } else {
                txt = txt.inline(byte_pos, InlineBox::new(w, h).baseline(baseline), widget);
            }
        }
    }
    Some(txt)
}

/// A single light edit. For identical display text the difference must be
/// explained explicitly, or the caller should show source instead.
pub(super) fn render_in_place_editorial_prose(
    env: &VisualDiffEnv<'_>,
    scope_key: &str,
    plan: &VisualBlockDiffPlan,
    style: EditorialDiffStyle,
    metadata_only: bool,
) -> Option<El> {
    let pane_width = env.avail_width;
    let before_rope = &plan.before_rope;
    let after_rope = &plan.after_rope;
    let before_leaf =
        super::revision::leaf(before_rope, &plan.before_tree, plan.before_blocks.first()?)?;
    let after_leaf =
        super::revision::leaf(after_rope, &plan.after_tree, plan.after_blocks.first()?)?;
    if !is_inline_prose_leaf(&before_leaf.kind) || before_leaf.kind != after_leaf.kind {
        return None;
    }

    let (b_vis, b_runs, b_math, b_atoms) = project_leaf_atoms(before_rope, &before_leaf);
    let (a_vis, a_runs, a_math, a_atoms) = project_leaf_atoms(after_rope, &after_leaf);
    let note = if b_vis == a_vis && b_math.is_empty() && a_math.is_empty() {
        Some(semantic_note(
            env,
            scope_key,
            plan,
            &before_leaf,
            &after_leaf,
            style,
        )?)
    } else {
        if metadata_only
            || b_atoms
                .iter()
                .map(|a| &a.key)
                .eq(a_atoms.iter().map(|a| &a.key))
            || compute_change_ratio(&b_vis, &a_vis) >= HEAVY_REWRITE_THRESHOLD
            || links(&before_leaf) != links(&after_leaf)
        {
            return None;
        }
        None
    };

    let is_heading = matches!(after_leaf.kind, LeafKind::Heading { .. });
    let block_style = env.sheet.block_for_leaf(&after_leaf.kind);
    let host_font = block_style.font;
    let host_color = block_style.color;
    let host_size = host_font.size;
    let host_lh = host_font.line_px();

    let a_keys: Vec<&str> = b_atoms.iter().map(|a| a.key.as_str()).collect();
    let b_keys: Vec<&str> = a_atoms.iter().map(|a| a.key.as_str()).collect();

    let mut visible = String::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut strikes: Vec<(usize, usize, Option<Color>)> = Vec::new();
    let mut baseline_offsets: Vec<(Range<usize>, f32)> = Vec::new();
    let mut highlights: Vec<TextHighlight> = Vec::new();
    let mut mounted_math: Vec<(usize, String, bool, Option<Color>, bool)> = Vec::new();

    #[allow(clippy::too_many_arguments)]
    let mut append_atom =
        |atom: &ProjectedInlineAtom,
         src_vis: &str,
         src_runs: &[(Range<usize>, RunStyle, Option<pica_editor::TokenClass>)],
         src_rope: &Rope,
         src_math: &[(usize, crate::rich_islands::math::InlineMathSpan)],
         kind: AtomDiffKind| {
            let out_start = visible.len();
            if let Some(m_idx) = atom.math_index {
                if let Some((_, m_span)) = src_math.get(m_idx) {
                    let latex = src_rope.slice(m_span.body.clone()).into_owned();
                    visible.push('\u{FFFC}');
                    let tint = match kind {
                        AtomDiffKind::Equal => None,
                        AtomDiffKind::Delete => Some(style.del_bg),
                        AtomDiffKind::Insert => Some(style.ins_bg),
                    };
                    mounted_math.push((
                        out_start,
                        latex,
                        m_span.display,
                        tint,
                        kind == AtomDiffKind::Delete,
                    ));
                }
                return;
            }
            let slice = &src_vis[atom.rendered_range.clone()];
            if slice.is_empty() {
                return;
            }
            visible.push_str(slice);
            let out_end = visible.len();

            // Project overlapping source Markdown styles (bold/italic/code/link) into output range.
            for (rr, run_style, class) in src_runs {
                let ov_start = rr.start.max(atom.rendered_range.start);
                let ov_end = rr.end.min(atom.rendered_range.end);
                if ov_start < ov_end {
                    let dst = (out_start + (ov_start - atom.rendered_range.start))
                        ..(out_start + (ov_end - atom.rendered_range.start));
                    let (span, strike_c, base_off) = styled_run_span(
                        *run_style,
                        *class,
                        dst.clone(),
                        host_size,
                        host_lh,
                        is_heading,
                        false,
                        env.theme,
                        env.sheet,
                        true,
                    );
                    if let Some(off) = base_off {
                        baseline_offsets.push((dst.clone(), off));
                    }
                    spans.push(span);
                    if let Some(sc) = strike_c {
                        strikes.push((dst.start, dst.end, Some(sc)));
                    }
                }
            }

            match kind {
                AtomDiffKind::Equal => {}
                AtomDiffKind::Delete => {
                    spans.push(Span::new(out_start, out_end).color(style.del_color));
                    strikes.push((out_start, out_end, Some(style.del_strike_color)));
                    highlights
                        .push(TextHighlight::new(out_start..out_end, style.del_bg).radius(2.0));
                }
                AtomDiffKind::Insert => {
                    spans.push(
                        Span::new(out_start, out_end)
                            .color(style.ins_color)
                            .underline(style.ins_color),
                    );
                    highlights
                        .push(TextHighlight::new(out_start..out_end, style.ins_bg).radius(2.0));
                }
            }
        };

    for op in similar::capture_diff_slices(similar::Algorithm::Myers, &a_keys, &b_keys) {
        match op {
            similar::DiffOp::Equal { new_index, len, .. } => {
                for atom in &a_atoms[new_index..new_index + len] {
                    append_atom(
                        atom,
                        &a_vis,
                        &a_runs,
                        after_rope,
                        &a_math,
                        AtomDiffKind::Equal,
                    );
                }
            }
            similar::DiffOp::Delete {
                old_index, old_len, ..
            } => {
                for atom in &b_atoms[old_index..old_index + old_len] {
                    append_atom(
                        atom,
                        &b_vis,
                        &b_runs,
                        before_rope,
                        &b_math,
                        AtomDiffKind::Delete,
                    );
                }
            }
            similar::DiffOp::Insert {
                new_index, new_len, ..
            } => {
                for atom in &a_atoms[new_index..new_index + new_len] {
                    append_atom(
                        atom,
                        &a_vis,
                        &a_runs,
                        after_rope,
                        &a_math,
                        AtomDiffKind::Insert,
                    );
                }
            }
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => {
                for atom in &b_atoms[old_index..old_index + old_len] {
                    append_atom(
                        atom,
                        &b_vis,
                        &b_runs,
                        before_rope,
                        &b_math,
                        AtomDiffKind::Delete,
                    );
                }
                for atom in &a_atoms[new_index..new_index + new_len] {
                    append_atom(
                        atom,
                        &a_vis,
                        &a_runs,
                        after_rope,
                        &a_math,
                        AtomDiffKind::Insert,
                    );
                }
            }
        }
    }

    let cjk_spans = cjk_punctuation_span_styles(&visible, &spans, None);
    let mut txt = text(if visible.is_empty() {
        " ".to_owned()
    } else {
        visible
    })
    .key(format!("{scope_key}-editorial"))
    .w_full()
    .min_w(0.0)
    .font(host_font)
    .color(host_color)
    .wrap_anywhere();

    if !spans.is_empty() {
        txt = txt.spans(spans);
    }
    if !cjk_spans.is_empty() {
        txt = txt.span_styles(cjk_spans);
    }
    if !strikes.is_empty() {
        txt = txt.strikes(strikes);
    }
    if !baseline_offsets.is_empty() {
        txt = txt.span_baseline_offsets(baseline_offsets);
    }
    for hl in highlights {
        txt = txt.text_highlight(hl);
    }

    let math_size = env.sheet.inline_math_size(&after_leaf.kind);
    let max_inline_w = (pane_width - 12.0).max(72.0);
    for (byte_pos, latex, display, tint, is_deleted) in mounted_math {
        let color = if is_deleted {
            style.del_color
        } else {
            host_color
        };
        let box_opt = inline_math_box_sized_mode(
            &env.host.app.islands.math,
            &latex,
            display,
            math_size,
            color,
            env.scale,
            false,
        );
        if let Some(bg) = tint {
            if let Some((w, h, baseline, widget)) = box_opt {
                let total_w = (w + 4.0).min(max_inline_w);
                let inner = if w + 4.0 > max_inline_w {
                    row()
                        .w((total_w - 4.0).max(40.0))
                        .max_w((total_w - 4.0).max(40.0))
                        .scroll_x()
                        .items_center()
                        .child(widget)
                } else {
                    widget
                };
                let pill = row()
                    .w(total_w)
                    .px(2.0)
                    .radius(3.0)
                    .fill(bg)
                    .items_center()
                    .child(inner);
                txt = txt.inline(
                    byte_pos,
                    InlineBox::new(total_w, h).baseline(baseline),
                    pill,
                );
            } else {
                let fallback = row().px(3.0).radius(3.0).fill(bg).child(
                    text(format!("${}$", latex.trim()))
                        .font(env.theme.mono_xs)
                        .color(color),
                );
                txt = txt.inline(
                    byte_pos,
                    InlineBox::new(48.0, host_lh).baseline(host_size),
                    fallback,
                );
            }
            continue;
        }
        if let Some((w, h, baseline, widget)) = box_opt {
            if w > max_inline_w {
                let lane = row()
                    .w(max_inline_w)
                    .max_w(max_inline_w)
                    .scroll_x()
                    .items_center()
                    .child(widget);
                txt = txt.inline(
                    byte_pos,
                    InlineBox::new(max_inline_w, h).baseline(baseline),
                    lane,
                );
            } else if let Some(img) = inline_math_image_sized_mode(
                &env.host.app.islands.math,
                &latex,
                display,
                math_size,
                color,
                env.scale,
                false,
            ) {
                txt = txt.inline_image(byte_pos..(byte_pos + '\u{FFFC}'.len_utf8()), img);
            } else {
                txt = txt.inline(byte_pos, InlineBox::new(w, h).baseline(baseline), widget);
            }
        }
    }

    let mut body = col()
        .key(format!("{scope_key}-inline-wrap"))
        .role("region")
        .label(tr("review.inline_mode_inline"))
        .w_full()
        .min_w(0.0)
        .gap(5.0)
        .child(txt);
    if let Some(note) = note {
        body = body.child(note);
    }
    Some(body)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AtomDiffKind {
    Equal,
    Delete,
    Insert,
}

fn is_inline_prose_leaf(kind: &LeafKind) -> bool {
    matches!(kind, LeafKind::Paragraph | LeafKind::Heading { .. })
}

fn links(leaf: &Leaf) -> Vec<&str> {
    let mut last = None;
    let mut out = Vec::new();
    for link in leaf.runs.iter().filter_map(|r| r.link.as_ref()) {
        if last != Some(&link.node) {
            last = Some(&link.node);
            out.push(link.destination.as_str());
        }
    }
    out
}

/// Only name a formatting change if removing its one pair of delimiters
/// reproduces the other source exactly. Ambiguous changes stay inspectable.
fn mark_change(plain: &str, styled: &str, leaf: &Leaf) -> Option<(String, String)> {
    for (mark, flag, label) in [
        ("**", RunStyle::STRONG, "menu.bold"),
        ("__", RunStyle::STRONG, "menu.bold"),
        ("*", RunStyle::EMPHASIS, "menu.italic"),
        ("_", RunStyle::EMPHASIS, "menu.italic"),
        ("~~", RunStyle::STRIKETHROUGH, "menu.strikethrough"),
        ("==", RunStyle::HIGHLIGHT, "menu.highlight"),
        ("`", RunStyle::CODE, "menu.inline_code"),
    ] {
        if styled.len() != plain.len() + 2 * mark.len() {
            continue;
        }
        for run in leaf.runs.iter().filter(|r| r.style.contains(flag)) {
            let Some(start) = run.range.start.get().checked_sub(mark.len()) else {
                continue;
            };
            let end = run.range.end.get();
            if styled.get(start..start + mark.len()) == Some(mark)
                && styled.get(end..end + mark.len()) == Some(mark)
                && styled.get(..start) == plain.get(..start)
                && styled.get(start + mark.len()..end) == plain.get(start..end - mark.len())
                && styled.get(end + mark.len()..) == plain.get(end - mark.len()..)
            {
                return Some((styled[start + mark.len()..end].to_owned(), tr(label)));
            }
        }
    }
    None
}

pub(super) fn semantic_note(
    env: &VisualDiffEnv<'_>,
    key: &str,
    plan: &VisualBlockDiffPlan,
    a: &Leaf,
    b: &Leaf,
    style: EditorialDiffStyle,
) -> Option<El> {
    let (kind, label, old, new) = semantic_change(plan, a, b)?;
    Some(
        row()
            .key(format!("{key}-{kind}"))
            .w_full()
            .min_w(0.0)
            .gap(9.0)
            .items_center()
            .child(
                text(label)
                    .font(env.theme.caption_strong)
                    .color(env.theme.muted)
                    .max_w((env.avail_width * 0.35).max(40.0))
                    .wrap_anywhere(),
            )
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(super::revision::replacement(&old, &new, env, style)),
            ),
    )
}

pub(super) fn semantic_change(
    plan: &VisualBlockDiffPlan,
    a: &Leaf,
    b: &Leaf,
) -> Option<(&'static str, String, String, String)> {
    let before = plan.before_rope.to_string();
    let after = plan.after_rope.to_string();
    let left = links(a);
    let right = links(b);
    let (kind, label, old, new) = if left != right {
        if left.len() != right.len() {
            return None;
        }
        let mut changes = left.into_iter().zip(right).filter(|(x, y)| x != y);
        let (x, y) = changes.next()?;
        if changes.next().is_some() || x.is_empty() || before.replacen(x, y, 1) != after {
            return None;
        }
        (
            "link",
            tr("review.link_destination"),
            x.to_owned(),
            y.to_owned(),
        )
    } else if let Some((s, name)) = mark_change(&before, &after, b) {
        ("format", s, tr("review.plain_text"), name)
    } else if let Some((s, name)) = mark_change(&after, &before, a) {
        ("format", s, name, tr("review.plain_text"))
    } else {
        return None;
    };
    Some((kind, label, old, new))
}
