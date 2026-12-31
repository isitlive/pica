//! The quick lock names the mode that will be restored on unlock. Full mode
//! selection belongs to Settings, away from the document review controls.

use pica_settings::{McpSettings, McpWriteMode};
use rune::{Color, Cursor, El, icon, row, text};
use rune_kit::glyphs;

use super::StatusAction;
use crate::i18n::tr;
use crate::state::{WinKey, WorkbenchState};
use crate::theme::WorkbenchTheme;

pub(crate) fn agent_mode_label(mode: McpWriteMode) -> String {
    match mode {
        McpWriteMode::ReadOnly => tr("agent_center.read_only"),
        McpWriteMode::ReviewRequired => tr("agent_center.propose"),
        McpWriteMode::InlineReview => tr("agent_center.inline"),
        McpWriteMode::AutoApply => tr("agent_center.auto_save"),
    }
}

pub(crate) fn agent_mode_detail(mode: McpWriteMode, limit_cli_mode: bool) -> String {
    match mode {
        McpWriteMode::ReadOnly => tr("agent_center.empty_locked"),
        McpWriteMode::ReviewRequired => tr("agent_center.propose_detail"),
        McpWriteMode::InlineReview if limit_cli_mode => tr("agent_center.inline_limited_detail"),
        McpWriteMode::InlineReview => tr("agent_center.inline_detail"),
        McpWriteMode::AutoApply => tr("agent_center.auto_save_detail"),
    }
}

pub(crate) fn agent_access_hint(policy: &McpSettings) -> String {
    let mut detail = agent_mode_detail(policy.write_mode, policy.limit_cli_mode);
    if matches!(
        policy.write_mode,
        McpWriteMode::InlineReview | McpWriteMode::ReviewRequired
    ) {
        let limit = if policy.limit_cli_mode {
            tr("agent_center.limited")
        } else {
            tr("agent_center.override")
        };
        detail.push(' ');
        detail.push_str(&limit);
    }
    detail
}

/// Both change lists must describe exactly what a bulk decision can affect.
pub(crate) fn review_batch_labels(
    state: &WorkbenchState,
    pending: usize,
) -> Option<(String, String)> {
    if crate::agent_inline_review::has_individual_decisions(&state.workspace) {
        (!state.app.inline_review.is_empty())
            .then(|| (tr("review.revert_edits"), tr("review.keep_edits")))
    } else {
        (pending > 1 || state.workspace.mcp().cow_branch_count() > 0)
            .then(|| (tr("review.inline_revert_all"), tr("review.inline_keep_all")))
    }
}

pub(crate) fn agent_access_toggle(
    state: &WorkbenchState,
    wk: &WinKey,
    theme: WorkbenchTheme,
    prefix: &str,
) -> El {
    let settings = state.applied_settings(wk.as_str());
    let locked = settings.mcp.write_mode == McpWriteMode::ReadOnly;
    let writable = if locked {
        state.app.last_writable_mcp_mode
    } else {
        settings.mcp.write_mode
    };
    let choice = |mode: McpWriteMode, key: &str| {
        let lock = mode == McpWriteMode::ReadOnly;
        let selected = lock == locked;
        let label = agent_mode_label(mode);
        let fill = if !selected {
            Color::TRANSPARENT
        } else if lock {
            theme.warning.alpha(if theme.dark { 0.22 } else { 0.16 })
        } else {
            theme.paper
        };
        let color = if !selected {
            theme.muted
        } else if lock {
            theme.warning
        } else {
            theme.ink
        };
        let mut button = row()
            .key(format!("{prefix}-{key}"))
            .role("radio")
            .label(label.clone())
            .help(agent_mode_detail(mode, settings.mcp.limit_cli_mode))
            .checked(selected)
            .focusable(true)
            .preserve_focus_on_press(true)
            .h(22.0)
            .px(7.0)
            .gap(4.0)
            .center()
            .radius(4.0)
            .cursor(Cursor::Pointer)
            .fill(fill)
            .hover(if selected { fill } else { theme.hover })
            .on_press(wk.on_tx(move |s, k, tx| {
                crate::workbench_host::dispatch_status_action(
                    s,
                    k,
                    StatusAction::SetAgentReadOnly(lock),
                    tx,
                );
            }));
        if lock {
            button = button.child(
                icon(&glyphs::LOCK, 10.5)
                    .color(color)
                    .shrink_by(0.0)
                    .a11y_hidden(),
            );
        }
        button.child(
            text(label)
                .font(if selected {
                    theme.caption_strong
                } else {
                    theme.caption
                })
                .color(color)
                .single_line()
                .a11y_hidden(),
        )
    };
    row()
        .key(format!("{prefix}-group"))
        .role("radiogroup")
        .label(tr("agent_center.permission_label"))
        .items_center()
        .padding(2.0)
        .gap(2.0)
        .radius(6.0)
        .fill(theme.canvas)
        .shrink_by(0.0)
        .child(choice(writable, "writable"))
        .child(choice(McpWriteMode::ReadOnly, "readonly"))
}
