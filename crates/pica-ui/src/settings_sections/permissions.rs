//! Settings -> Permissions section: combines OS / macOS TCC permissions
//! (shared with the standalone Startup Permissions Page) with in-app 3-tier
//! Agent write mode (`Read-only | Review | Auto`).

use std::rc::Rc;

use pica_settings::McpWriteMode;
use rune::{El, col, text};

use crate::i18n::tr;
use crate::permissions::PermissionsViewActions;
use crate::setting_item::{self, SettingItemMeta};
use crate::settings::{PanelLens, SettingsPanel};
use crate::status_chrome::{agent_mode_detail, agent_mode_label};
use crate::theme::WorkbenchTheme;

use super::section_block;

/// Builds the full `Settings -> Permissions` page.
pub(crate) fn permissions_section<S: 'static>(
    panel: &SettingsPanel,
    system_permissions_card: Option<El>,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    const MODES: [McpWriteMode; 3] = [
        McpWriteMode::ReadOnly,
        McpWriteMode::Review,
        McpWriteMode::Auto,
    ];
    let mode = panel.draft().mcp.write_mode;
    let agent_lens = Rc::clone(&lens);
    let agent_item = setting_item::segmented_item(
        SettingItemMeta::new(
            "settings-permissions-agent-write",
            tr("permissions.agent_write_title"),
        )
        .description(agent_mode_detail(mode))
        .stacked(),
        &MODES.map(agent_mode_label),
        MODES.iter().position(|m| *m == mode),
        Some(360.0),
        theme,
        move |host: &mut S, idx, _tx| {
            if let Some(next) = MODES.get(idx) {
                agent_lens(host).set_mcp_write_mode(*next);
            }
        },
    );

    let app_perms_card = setting_item::setting_group_card(
        "settings-group-permissions-app",
        Some(tr("permissions.group_app")),
        vec![agent_item],
        theme,
    );

    section_block(
        tr("settings.section_permissions"),
        tr("permissions.settings_subtitle"),
        theme,
    )
    .children(system_permissions_card)
    .child(app_perms_card)
}

/// Builds the host-bound System Permissions card for `Settings -> Permissions`.
pub(crate) fn system_permissions_settings_card<S: 'static>(
    host: &crate::permissions::PermissionsHost,
    theme: WorkbenchTheme,
    actions: &PermissionsViewActions<S>,
) -> El {
    let cards = crate::permissions::view_cards(host, theme, "settings-permissions", actions);
    col()
        .key("settings-group-permissions-system")
        .w_full()
        .min_w(0.0)
        .gap(10.0)
        .child(
            text(tr("permissions.group_system"))
                .font(theme.label_sm)
                .color(theme.muted)
                .px(2.0),
        )
        .child(cards)
}
