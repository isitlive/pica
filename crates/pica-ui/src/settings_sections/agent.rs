//! Dedicated `Settings -> Agent` section: 3-tier Agent write/review policy
//! (`Read-only | Review | Auto`) plus copyable CLI & Skill setup commands (#740, #743).

use std::rc::Rc;

use pica_settings::AgentWriteMode;
use rune::{El, LiveRegion, col, row, text};
use rune_kit::{Badge, BadgeVariant, ControlSize, IconButton, IconButtonVariant, glyphs};

use crate::i18n::tr;
use crate::setting_item::{self, SettingItemMeta};
use crate::settings::{PanelLens, SettingsPanel};
use crate::status_chrome::{agent_mode_detail, agent_mode_label};
use crate::theme::WorkbenchTheme;

use super::section_block;

const CMD_SKILL: &str = "pica skill --install ~/.claude/skills/pica";
const CMD_CAPABILITIES: &str = "pica op capabilities --json";
const CMD_STATUS: &str = "pica status --json";

/// Builds the dedicated `Settings -> Agent` page.
pub(crate) fn agent_section<S: 'static>(
    panel: &SettingsPanel,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    const MODES: [AgentWriteMode; 3] = [
        AgentWriteMode::ReadOnly,
        AgentWriteMode::Review,
        AgentWriteMode::Auto,
    ];
    let mode = panel.draft().agent.write_mode;
    let mode_lens = Rc::clone(&lens);
    let mode_item = setting_item::segmented_item(
        SettingItemMeta::new(
            "settings-agent-write-mode",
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
                mode_lens(host).set_agent_write_mode(*next);
            }
        },
    );

    let review_hint = text(tr("agent_settings.review_hint"))
        .font(theme.caption)
        .color(theme.muted)
        .w_full()
        .min_w(0.0)
        .wrap_anywhere();

    let mode_card = setting_item::setting_group_card(
        "settings-group-agent-mode",
        Some(tr("agent_settings.group_mode")),
        vec![mode_item, review_hint],
        theme,
    );

    let copied_id = panel.copied_agent_cmd();
    let connect_intro = text(tr("agent_settings.connect_desc"))
        .font(theme.detail)
        .color(theme.muted)
        .w_full()
        .min_w(0.0)
        .wrap_anywhere();

    let cmd_rows = vec![
        connect_intro,
        command_row(
            "skill",
            tr("agent_settings.cmd_skill_title"),
            tr("agent_settings.cmd_skill_desc"),
            CMD_SKILL,
            copied_id == Some("skill"),
            theme,
            Rc::clone(&lens),
        ),
        command_row(
            "capabilities",
            tr("agent_settings.cmd_capabilities_title"),
            tr("agent_settings.cmd_capabilities_desc"),
            CMD_CAPABILITIES,
            copied_id == Some("capabilities"),
            theme,
            Rc::clone(&lens),
        ),
        command_row(
            "status",
            tr("agent_settings.cmd_status_title"),
            tr("agent_settings.cmd_status_desc"),
            CMD_STATUS,
            copied_id == Some("status"),
            theme,
            lens,
        ),
    ];

    let connect_card = setting_item::setting_group_card(
        "settings-group-agent-connect",
        Some(tr("agent_settings.group_connect")),
        cmd_rows,
        theme,
    );

    section_block(
        tr("settings.section_agent"),
        tr("agent_settings.subtitle"),
        theme,
    )
    .child(mode_card)
    .child(connect_card)
}

fn command_row<S: 'static>(
    id: &'static str,
    title: String,
    description: String,
    command: &'static str,
    copied: bool,
    theme: WorkbenchTheme,
    lens: PanelLens<S>,
) -> El {
    let kit = theme.kit();
    let copy_label = if copied {
        tr("agent_settings.copied")
    } else {
        tr("agent_settings.copy_cmd")
    };
    let copy_glyph = if copied {
        &glyphs::CHECK
    } else {
        &glyphs::COPY
    };
    let copy_btn = IconButton::new(copy_glyph)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(format!("{copy_label} · {title}"))
        .help(copy_label)
        .on_press(move |host: &mut S, tx: &mut rune::Tx| {
            tx.copy(command.to_owned());
            tx.announce(tr("agent_settings.copied"), LiveRegion::Polite);
            lens(host).set_copied_agent_cmd(Some(id));
        })
        .build(&kit)
        .key(format!("settings-agent-copy-{id}"));

    let mut header = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .justify_between()
        .gap(8.0)
        .child(
            text(title)
                .font(theme.label_sm)
                .color(theme.ink)
                .min_w(0.0)
                .shrink(),
        );
    if copied {
        header = header.child(
            Badge::new(tr("agent_settings.copied"))
                .variant(BadgeVariant::Success)
                .build(&kit)
                .key(format!("settings-agent-copied-{id}")),
        );
    }

    let cmd_box = row()
        .w_full()
        .min_w(0.0)
        .items_center()
        .justify_between()
        .gap(8.0)
        .pl(10.0)
        .pr(4.0)
        .py(4.0)
        .radius(6.0)
        .fill(theme.canvas)
        .border(1.0, theme.rule.alpha(0.65))
        .child(
            text(command)
                .font(theme.mono_xs)
                .color(theme.ink)
                .grow(1.0)
                .min_w(0.0)
                .wrap_anywhere(),
        )
        .child(copy_btn.shrink_by(0.0));

    col()
        .key(format!("settings-agent-cmd-{id}"))
        .w_full()
        .min_w(0.0)
        .gap(6.0)
        .child(header)
        .child(
            text(description)
                .font(theme.caption)
                .color(theme.muted)
                .w_full()
                .min_w(0.0)
                .wrap_anywhere(),
        )
        .child(cmd_box)
}
