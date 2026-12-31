//! Settings -> Permissions section: combines OS / macOS TCC permissions
//! (shared with the standalone Startup Permissions Page) with in-app 3-tier
//! Agent write mode (`Read-only | Review | Auto`) and external-plugin controls.

use std::rc::Rc;

use pica_settings::McpWriteMode;
use rune::{El, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};

use crate::i18n::{tr, tr_fmt};
use crate::permissions::PermissionsViewActions;
use crate::setting_item::{self, SettingItemMeta};
use crate::settings::{PanelLens, SettingsPanel};
use crate::status_chrome::{agent_mode_detail, agent_mode_label};
use crate::theme::WorkbenchTheme;

use super::{SettingsSection, section_block};

/// Builds the full `Settings -> Permissions` page.
pub(crate) fn permissions_section<S: 'static>(
    panel: &SettingsPanel,
    system_permissions_card: Option<El>,
    external_plugin_count: usize,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let kit = theme.kit();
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

    let manage_lens = Rc::clone(&lens);
    let plugins_row = row()
        .key("settings-permissions-plugins-row")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(10.0)
        .child(
            col()
                .grow(1.0)
                .min_w(180.0)
                .gap(3.0)
                .child(
                    text(tr("permissions.plugins_perm_title"))
                        .font(theme.label_sm)
                        .color(theme.ink),
                )
                .child(
                    text(format!(
                        "{} · {}",
                        tr_fmt!(
                            "permissions.plugins_perm_summary",
                            count => external_plugin_count
                        ),
                        tr("permissions.plugins_perm_desc")
                    ))
                    .font(theme.detail)
                    .color(theme.muted)
                    .w_full()
                    .min_w(0.0)
                    .wrap_anywhere(),
                ),
        )
        .child(
            Button::new(tr("permissions.plugins_perm_manage"))
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |host: &mut S, tx: &mut rune::Tx| {
                    let p = manage_lens(host);
                    p.set_active_section(SettingsSection::Plugins);
                    p.reveal_search_target(tx);
                })
                .build(&kit)
                .key("settings-permissions-manage-plugins"),
        );

    let app_perms_card = setting_item::setting_group_card(
        "settings-group-permissions-app",
        Some(tr("permissions.group_app")),
        vec![agent_item, plugins_row],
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
