//! Settings -> Permissions section: OS / macOS TCC system permissions
//! (shared with the standalone Startup Permissions Page) plus a quick link
//! to the dedicated `Settings -> Agent` section.

use std::rc::Rc;

use pica_settings::AgentWriteMode;
use rune::{El, col, row, text};
use rune_kit::{Badge, BadgeVariant};

use crate::i18n::tr;
use crate::permissions::PermissionsViewActions;
use crate::setting_item;
use crate::settings::{PanelLens, SettingsPanel};
use crate::status_chrome::{agent_mode_detail, agent_mode_label};
use crate::theme::WorkbenchTheme;

use super::{SettingsSection, section_block, small_button};

/// Builds the full `Settings -> Permissions` page.
pub(crate) fn permissions_section<S: 'static>(
    panel: &SettingsPanel,
    system_permissions_card: Option<El>,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let kit = theme.kit();
    let mode = panel.draft().agent.write_mode;
    let badge_variant = match mode {
        AgentWriteMode::ReadOnly => BadgeVariant::Warning,
        AgentWriteMode::Review => BadgeVariant::Accent,
        AgentWriteMode::Auto => BadgeVariant::Success,
    };
    let nav_lens = Rc::clone(&lens);
    let agent_row = row()
        .key("settings-permissions-agent-summary")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(12.0)
        .child(
            col()
                .grow(1.0)
                .min_w(180.0)
                .gap(4.0)
                .child(
                    row()
                        .items_center()
                        .gap(8.0)
                        .child(
                            text(tr("permissions.agent_write_title"))
                                .font(theme.label_sm)
                                .color(theme.ink),
                        )
                        .child(
                            Badge::new(agent_mode_label(mode))
                                .variant(badge_variant)
                                .build(&kit),
                        ),
                )
                .child(
                    text(agent_mode_detail(mode))
                        .font(theme.detail)
                        .color(theme.muted)
                        .w_full()
                        .min_w(0.0)
                        .wrap_anywhere(),
                ),
        )
        .child(
            small_button(
                "settings-permissions-open-agent",
                tr("permissions.open_agent_settings"),
                theme,
                move |host: &mut S, tx| {
                    let panel = nav_lens(host);
                    panel.set_active_section(SettingsSection::Agent);
                    panel.reveal_search_target(tx);
                },
            )
            .shrink_by(0.0),
        );

    let app_perms_card = setting_item::setting_group_card(
        "settings-group-permissions-app",
        Some(tr("permissions.group_app")),
        vec![agent_row],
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
