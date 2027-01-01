//! Unified 3-tier Agent write-permission switcher (`Read-only | Review | Auto`)
//! shared by the bottom `Agent Review` drawer and `Settings -> Permissions` (#730).

use pica_settings::{AgentSettings, AgentWriteMode};
use rune::{Color, Cursor, El, icon, row, text};
use rune_kit::glyphs;

use super::StatusAction;
use crate::i18n::tr;
use crate::state::{WinKey, WorkbenchState};
use crate::theme::WorkbenchTheme;

pub(crate) fn agent_mode_label(mode: AgentWriteMode) -> String {
    match mode {
        AgentWriteMode::ReadOnly => tr("agent_center.read_only"),
        AgentWriteMode::Review => tr("agent_center.review"),
        AgentWriteMode::Auto => tr("agent_center.auto"),
    }
}

pub(crate) fn agent_mode_detail(mode: AgentWriteMode) -> String {
    match mode {
        AgentWriteMode::ReadOnly => tr("agent_center.read_only_detail"),
        AgentWriteMode::Review => tr("agent_center.review_detail"),
        AgentWriteMode::Auto => tr("agent_center.auto_detail"),
    }
}

pub(crate) fn agent_access_hint(policy: &AgentSettings) -> String {
    agent_mode_detail(policy.write_mode)
}

/// Compact 3-tier segmented switcher (`🔒 只读 | 审阅 | 自动`) mounted in the
/// bottom `Agent Review` drawer header.
pub(crate) fn agent_mode_switcher(
    state: &WorkbenchState,
    wk: &WinKey,
    theme: WorkbenchTheme,
    prefix: &str,
) -> El {
    let active = state.applied_settings(wk.as_str()).agent.write_mode;
    let choice = |mode: AgentWriteMode, key: &str| {
        let selected = active == mode;
        let is_ro = mode == AgentWriteMode::ReadOnly;
        let label = agent_mode_label(mode);
        let fill = if !selected {
            Color::TRANSPARENT
        } else if is_ro {
            theme.warning.alpha(if theme.dark { 0.22 } else { 0.16 })
        } else {
            theme.paper
        };
        let color = if !selected {
            theme.muted
        } else if is_ro {
            theme.warning
        } else {
            theme.ink
        };
        let mut button = row()
            .key(format!("{prefix}-{key}"))
            .role("radio")
            .label(label.clone())
            .help(agent_mode_detail(mode))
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
                    StatusAction::SetAgentWriteMode(mode),
                    tx,
                );
            }));
        if is_ro {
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
        .child(choice(AgentWriteMode::ReadOnly, "readonly"))
        .child(choice(AgentWriteMode::Review, "review"))
        .child(choice(AgentWriteMode::Auto, "auto"))
}
