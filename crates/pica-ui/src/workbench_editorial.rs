//! Shared editorial layout primitives for Pica workbench utility surfaces:
//! Problems and Local History.

use rune::{El, col, el, text};

use crate::theme::WorkbenchTheme;

/// Quiet editorial empty state: short typographic rule, crisp headline, and calm
/// explanatory note aligned to the reading measure.
#[must_use]
pub(crate) fn editorial_empty_state(
    key: &'static str,
    headline: String,
    hint: String,
    theme: WorkbenchTheme,
) -> El {
    col()
        .key(key)
        .w_full()
        .max_w(520.0)
        .min_w(0.0)
        .pt(36.0)
        .pb(24.0)
        .gap(8.0)
        .items_start()
        .child(
            el().w(24.0)
                .h(2.0)
                .radius(1.0)
                .fill(theme.rule.alpha(0.85))
                .a11y_hidden(),
        )
        .child(
            text(headline)
                .font(theme.ui_strong)
                .color(theme.ink)
                .wrap_anywhere(),
        )
        .child(
            text(hint)
                .font(theme.detail)
                .color(theme.muted)
                .wrap_anywhere(),
        )
}
