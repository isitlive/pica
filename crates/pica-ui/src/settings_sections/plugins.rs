use std::rc::Rc;

use pica_workbench::plugin_doctor::map_official_contributions;
use pica_workbench::plugins::{OFFICIAL_PLUGINS, PluginCategory, ids as plugin_ids};
use rune::{El, Icon, col, el, icon, row, text};

use crate::i18n::{tr, tr_fmt};
use crate::setting_item::{self, SettingItemMeta, TextItemOptions, setting_group_card};
use crate::settings::{FeishuProbeState, PanelLens, SettingsPanel};
use crate::theme::WorkbenchTheme;

use super::plugins_doctor_ui::{
    contribution_badges_row, doctor_summary_banner, external_plugins_doctor_subsection,
};
use super::{SettingsSection, section_block, small_button};

static ICON_OFFICIAL_CHECK: Icon = Icon {
    name: "official-plugin-check",
    view: 12.0,
    body: r#"<path d="M2.6 6.2l2.2 2.2 4.6-4.8" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round"/>"#,
};

fn official_verified_dot(id: &str, theme: WorkbenchTheme) -> El {
    let green = if theme.dark {
        rune::oklch(0.60, 0.14, 148.0)
    } else {
        rune::oklch(0.54, 0.15, 148.0)
    };
    el().key(format!("settings-plugin-official-badge-{id}"))
        .size(15.0, 15.0)
        .radius(999.0)
        .fill(green)
        .center()
        .help(tr("settings.plugin_official_badge_tip"))
        .label(tr("settings.plugin_official_badge_tip"))
        .child(
            icon(&ICON_OFFICIAL_CHECK, 9.5)
                .color(rune::Color::WHITE)
                .a11y_hidden(),
        )
}

/// Builds the Plugins section with bundled official plugins (marked with a calm
/// green verified checkmark inside grouped cards) plus local third-party plugin
/// installation and management.
pub(crate) fn plugins_section<S: 'static>(
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let query = panel.search_query().trim().to_ascii_lowercase();
    let mut block = section_block(
        tr("settings.section_plugins"),
        tr("settings.section_plugins_description"),
        theme,
    )
    .child(doctor_summary_banner(
        panel.plugin_doctor_report(),
        theme,
        Rc::clone(&lens),
    ));

    for category in PluginCategory::ALL {
        let plugins: Vec<_> = OFFICIAL_PLUGINS
            .iter()
            .filter(|p| p.category == category && SettingsSection::matches_plugin(&query, p))
            .collect();
        if plugins.is_empty() {
            continue;
        }
        let mut category_items = Vec::with_capacity(plugins.len());
        for plugin in plugins {
            let id = plugin.id;
            let plugin_name = tr(plugin.title_key);
            let plugin_desc = tr(plugin.description_key);
            let enabled = panel.draft().plugins.enabled(id);
            let toggle_lens = Rc::clone(&lens);
            let mut right = row().items_center().gap(6.0);
            if id == plugin_ids::BACKUP_SYNC && enabled {
                let open_backup_lens = Rc::clone(&lens);
                right = right.child(small_button(
                    "settings-plugin-open-backup".to_owned(),
                    tr("settings.plugin_open_backup_settings"),
                    theme,
                    move |host, tx| {
                        let panel = open_backup_lens(host);
                        panel.clear_search();
                        panel.set_active_section(SettingsSection::Backup);
                        tx.scroll_to_instant(crate::settings::SETTINGS_BODY_KEY, 0.0, 0.0);
                    },
                ));
            }
            right = right.child(
                crate::theme::pica_switch(
                    enabled,
                    plugin_name.clone(),
                    false,
                    false,
                    theme,
                    move |host| {
                        toggle_lens(host).set_plugin_enabled(id, !enabled);
                    },
                )
                .key(format!("settings-plugin-toggle-{id}")),
            );

            let title_row = row()
                .items_center()
                .gap(6.0)
                .child(text(plugin_name).font(theme.heading_sm).color(theme.ink))
                .child(official_verified_dot(id, theme));

            let mut card = col()
                .key(format!("settings-plugin-card-{id}"))
                .w_full()
                .gap(10.0)
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(12.0)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(4.0)
                                .child(title_row)
                                .child(
                                    text(plugin_desc)
                                        .font(theme.detail)
                                        .color(theme.muted)
                                        .wrap_anywhere(),
                                )
                                .child(contribution_badges_row(
                                    &map_official_contributions(id, plugin.contributions),
                                    theme,
                                )),
                        )
                        .child(right),
                );

            if enabled && id == plugin_ids::FEISHU {
                card = card.child(feishu_config_card(panel, theme, Rc::clone(&lens)));
            }
            category_items.push(card);
        }
        block = block.child(setting_group_card(
            format!("settings-plugins-group-{}", category.slug()),
            Some(tr(category.title_key())),
            category_items,
            theme,
        ));
    }

    block.child(external_plugins_doctor_subsection(panel, theme, lens))
}

fn feishu_config_card<S: 'static>(
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let probe_lens = Rc::clone(&lens);
    let cancel_lens = Rc::clone(&lens);
    let is_checking = matches!(panel.feishu_probe(), FeishuProbeState::Checking);
    let (probe_msg, probe_color) = match panel.feishu_probe() {
        FeishuProbeState::Idle => (tr("settings.feishu_ready"), theme.muted),
        FeishuProbeState::Checking => (tr("settings.feishu_checking"), theme.info),
        FeishuProbeState::Done(Ok(version)) => (
            tr_fmt!(
                "settings.feishu_connected",
                version => version;
                "Connected"
            ),
            theme.saved,
        ),
        FeishuProbeState::Done(Err(err)) => (err.clone(), theme.error),
    };
    let probe_action = if is_checking {
        small_button(
            "settings-feishu-probe-cancel",
            tr("settings.feishu_cancel"),
            theme,
            move |host, _tx| {
                cancel_lens(host).cancel_feishu_probe();
            },
        )
    } else {
        small_button(
            "settings-feishu-probe",
            tr("settings.feishu_check"),
            theme,
            move |host, _tx| {
                probe_lens(host).start_feishu_probe();
            },
        )
    };
    let cli_edit_l = Rc::clone(&lens);
    let cli_chg_l = Rc::clone(&lens);
    let cli_item = setting_item::text_item(
        SettingItemMeta::new("settings-feishu-cli-path", tr("settings.feishu_cli_path"))
            .description(tr("settings.feishu_cli_path_description"))
            .stacked()
            .trailing_action(probe_action),
        &panel.core_form().feishu_cli_path,
        TextItemOptions::default(),
        theme,
        move |host| &mut cli_edit_l(host).core_form_mut().feishu_cli_path,
        move |host, _tx| {
            cli_chg_l(host).preview_draft();
        },
    );
    col()
        .w_full()
        .min_w(0.0)
        .pt(6.0)
        .gap(8.0)
        .child(el().w_full().h(1.0).fill(theme.rule))
        .child(cli_item)
        .child(
            text(probe_msg)
                .key("settings-feishu-probe-status")
                .font(theme.detail)
                .color(probe_color)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        )
}
