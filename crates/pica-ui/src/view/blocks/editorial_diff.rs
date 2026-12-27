//! Clean two-section (`上下对照`) and after-only editorial diff renderers for
//! in-editor staged proposals and multi-agent CoW merge conflicts.
//!
//! Keeps original and proposed text strictly separated so Chinese prose and
//! LaTeX expressions never get mashed into an unreadable interleaved line.

use rune::{Color, El, col, row, text};

use crate::agent_inline_review::DiffOp;
use crate::diff_ui::{DiffTextBuf, EditorialDiffStyle};
use crate::theme::WorkbenchTheme;

/// Renders ONLY the clean `After` side of [`DiffOp`]s (with additions highlighted
/// and zero deleted words interleaved), ideal for conflict variants.
#[must_use]
pub(super) fn editorial_after_only_diff_el(ops: &[DiffOp], style: EditorialDiffStyle) -> El {
    let mut buf = DiffTextBuf::default();
    for op in ops {
        match op {
            DiffOp::Equal(s) => buf.push_equal(s, style),
            DiffOp::Insert(s) => buf.push_change(s, false, style),
            DiffOp::Delete(_) => {}
        }
    }
    buf.finish(
        style.inline_font,
        style.equal_color,
        Some(style.empty_placeholder),
    )
}

/// Renders a clean two-section top/bottom (`Before` over `After`) comparison
/// where deletions are highlighted strictly inside the top section and
/// insertions strictly inside the bottom section (never interleaved mid-sentence).
#[must_use]
pub(super) fn editorial_stacked_diff_el(
    ops: &[DiffOp],
    before_label: String,
    after_label: String,
    style: EditorialDiffStyle,
    theme: WorkbenchTheme,
) -> El {
    let (mut before, mut after) = (DiffTextBuf::default(), DiffTextBuf::default());
    for op in ops {
        match op {
            DiffOp::Equal(s) => {
                before.push_equal(s, style);
                after.push_equal(s, style);
            }
            DiffOp::Delete(s) => before.push_change(s, true, style),
            DiffOp::Insert(s) => after.push_change(s, false, style),
        }
    }
    let has_before = !before.is_blank();
    let has_after = !after.is_blank();
    let before_el = before.finish(
        style.inline_font,
        style.equal_color,
        Some(style.empty_placeholder),
    );
    let after_el = after.finish(
        style.inline_font,
        style.equal_color,
        Some(style.empty_placeholder),
    );

    let section =
        |caption: String, marker: &'static str, marker_color: Color, body: El, top_rule: bool| {
            let mut s = col()
                .w_full()
                .min_w(0.0)
                .py(if top_rule { 6.0 } else { 4.0 })
                .gap(4.0);
            if top_rule {
                s = s.border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.35));
            }
            s.child(
                row()
                    .items_center()
                    .gap(5.0)
                    .child(
                        text(marker)
                            .font(theme.detail.mono())
                            .color(marker_color)
                            .shrink_by(0.0),
                    )
                    .child(
                        text(caption)
                            .font(theme.micro)
                            .color(theme.muted)
                            .truncate()
                            .min_w(0.0),
                    ),
            )
            .child(body)
        };

    let mut stack = col().w_full().min_w(0.0);
    if has_before {
        stack = stack.child(section(
            before_label,
            "−",
            theme.error.alpha(0.78),
            before_el,
            false,
        ));
    }
    if has_after || !has_before {
        stack = stack.child(section(
            after_label,
            "+",
            theme.saved.alpha(0.85),
            after_el,
            has_before,
        ));
    }
    stack
}
