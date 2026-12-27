//! Native OS menu bar and Dock menu builders driven by `menus::build_menu_specs`.

use super::{
    MenuCommand, MenuEntrySpec, MenuScope, MenuSnapshot, action_shortcut, build_menu_specs,
    plugin_actions_for, recent_label,
};
use crate::commands::CommandId;
use crate::i18n::tr;
use crate::keybindings::KeybindingsHost;
use crate::state::{WindowHost as _, WorkbenchState};
use pica_workbench::actions;
use rune::Tx;

/// Installs Rune's localized label resolver for native OS menu headers.
pub(crate) fn install_rune_labels() {
    use std::sync::Once;
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        rune::set_labels(|label| match label {
            rune::Label::Menu("File") => Some(tr("menu.file")),
            rune::Label::Menu("Edit") => Some(tr("menu.edit")),
            rune::Label::Menu("View") => Some(tr("menu.view")),
            rune::Label::Menu("Go") => Some(tr("menu.go")),
            rune::Label::Menu("Window") => Some(tr("menu.window")),
            rune::Label::Cut => Some(tr("menu.cut")),
            rune::Label::Copy => Some(tr("menu.copy")),
            rune::Label::Paste => Some(tr("menu.paste")),
            rune::Label::SelectAll => Some(tr("menu.select_all")),
            rune::Label::Undo => Some(tr("menu.undo")),
            rune::Label::Redo => Some(tr("menu.redo")),
            rune::Label::About(_) => Some(tr("menu.about")),
            rune::Label::Services => Some(tr("menu.services")),
            rune::Label::Hide(_) => Some(tr("menu.hide")),
            rune::Label::HideOthers => Some(tr("menu.hide_others")),
            rune::Label::ShowAll => Some(tr("menu.show_all")),
            rune::Label::Quit(_) => Some(tr("menu.quit")),
            rune::Label::CloseTab => Some(tr("tabs.close")),
            _ => None,
        });
    });
}

fn dispatch_native(state: &mut WorkbenchState, command: MenuCommand, tx: &mut Tx) {
    let key = WorkbenchState::event_key(tx).to_owned();
    crate::workbench_host::dispatch_menu_command(state, &key, command, tx);
}

/// Builds native OS [`rune::MenuItem`] entries installed on [`rune::App`].
pub(crate) fn native_menu_items(
    snapshot: &MenuSnapshot,
    keybindings: &KeybindingsHost,
) -> Vec<rune::MenuItem<WorkbenchState>> {
    let make = |id: &str,
                title: String,
                top: &'static str,
                shortcut: Option<rune::Shortcut>,
                enabled: bool,
                checked: Option<bool>,
                cmd: MenuCommand|
     -> rune::MenuItem<WorkbenchState> {
        let mut entry =
            rune::MenuItem::with_action(title, move |s: &mut WorkbenchState, tx: &mut Tx| {
                dispatch_native(s, cmd.clone(), tx);
            })
            .id(id)
            .menu(top)
            .enabled(enabled)
            .keys_first();
        if let Some(sc) = shortcut {
            entry = entry.key_equivalent(sc);
        }
        if let Some(is_checked) = checked {
            entry = entry.checked(is_checked);
        }
        entry
    };

    let mut items = Vec::new();
    items.push(
        rune::MenuItem::about(tr("menu.about"), |s, tx| {
            dispatch_native(s, MenuCommand::About, tx);
        })
        .id("native-app-about"),
    );
    items.push(
        rune::MenuItem::with_action(tr("settings.about_check_updates"), |s, tx| {
            dispatch_native(s, MenuCommand::CheckUpdates, tx);
        })
        .id("native-app-check-updates"),
    );
    let mut app_settings = rune::MenuItem::with_action(
        tr("menu.settings"),
        move |s: &mut WorkbenchState, tx: &mut Tx| {
            dispatch_native(s, MenuCommand::Action(actions::OPEN_SETTINGS_ID), tx);
        },
    )
    .id("native-app-settings")
    .keys_first();
    if let Some(sc) = action_shortcut(keybindings, actions::OPEN_SETTINGS_ID) {
        app_settings = app_settings.key_equivalent(sc);
    }
    items.push(app_settings);

    for spec in build_menu_specs(snapshot) {
        let top = spec.native_top;
        for entry_spec in spec.entries {
            match entry_spec {
                MenuEntrySpec::Item(it) if it.scope == MenuScope::Both => {
                    items.push(make(
                        it.native_id,
                        it.label,
                        top,
                        it.shortcut.native_shortcut(keybindings),
                        it.enabled,
                        it.checked,
                        it.cmd,
                    ));
                }
                MenuEntrySpec::Item(_) => {}
                MenuEntrySpec::Submenu { id, title, entries } => {
                    let mut children = Vec::with_capacity(entries.len());
                    for sub_entry in entries {
                        match sub_entry {
                            MenuEntrySpec::Item(it) if it.scope == MenuScope::Both => {
                                let cmd = it.cmd;
                                let mut child = rune::MenuItem::with_action(
                                    it.label,
                                    move |s: &mut WorkbenchState, tx: &mut Tx| {
                                        dispatch_native(s, cmd.clone(), tx);
                                    },
                                )
                                .id(it.native_id)
                                .enabled(it.enabled)
                                .keys_first();
                                if let Some(sc) = it.shortcut.native_shortcut(keybindings) {
                                    child = child.key_equivalent(sc);
                                }
                                if let Some(is_checked) = it.checked {
                                    child = child.checked(is_checked);
                                }
                                children.push(child);
                            }
                            MenuEntrySpec::Separator(MenuScope::Both) => {
                                children.push(rune::MenuItem::separator());
                            }
                            _ => {}
                        }
                    }
                    items.push(rune::MenuItem::submenu(title, children).id(id).menu(top));
                }
                MenuEntrySpec::Separator(MenuScope::Both) => {
                    items.push(rune::MenuItem::separator().menu(top));
                }
                MenuEntrySpec::Separator(MenuScope::MenubarOnly) => {}
                MenuEntrySpec::Recents => {
                    let mut recent_children = Vec::new();
                    for (idx, recent) in snapshot.recents.iter().take(10).enumerate() {
                        let (label, path_str) = recent_label(recent);
                        recent_children.push(
                            rune::MenuItem::with_action(
                                label,
                                move |s: &mut WorkbenchState, tx: &mut Tx| {
                                    dispatch_native(
                                        s,
                                        MenuCommand::OpenRecent(path_str.clone()),
                                        tx,
                                    );
                                },
                            )
                            .id(format!("native-recent-{idx}")),
                        );
                    }
                    if !recent_children.is_empty() {
                        recent_children.push(rune::MenuItem::separator());
                    }
                    recent_children.push(
                        rune::MenuItem::with_action(
                            tr("menu.clear_recents"),
                            move |s: &mut WorkbenchState, tx: &mut Tx| {
                                dispatch_native(s, MenuCommand::ClearRecents, tx);
                            },
                        )
                        .id("native-recent-clear")
                        .enabled(!snapshot.recents.is_empty()),
                    );
                    items.push(
                        rune::MenuItem::submenu(tr("menu.open_recent"), recent_children)
                            .id("native-file-open-recent")
                            .menu(top),
                    );
                    items.push(rune::MenuItem::separator().menu(top));
                }
                MenuEntrySpec::PluginSection(section) => {
                    let plugins = plugin_actions_for(snapshot, section);
                    if !plugins.is_empty() {
                        items.push(rune::MenuItem::separator().menu(top));
                        for resolved in plugins {
                            items.push(make(
                                &format!("native-action-{}", resolved.spec.id),
                                resolved.spec.title(),
                                top,
                                action_shortcut(keybindings, resolved.spec.id),
                                resolved.enabled,
                                None,
                                MenuCommand::Action(resolved.spec.id),
                            ));
                        }
                    }
                }
            }
        }
    }

    let make_dock = |id: &str, title: String, cmd: MenuCommand| -> rune::MenuItem<WorkbenchState> {
        rune::MenuItem::with_action(title, move |s: &mut WorkbenchState, tx: &mut Tx| {
            dispatch_native(s, cmd.clone(), tx);
        })
        .id(id)
        .dock()
    };
    items.push(make_dock(
        "native-dock-new-window",
        tr("menu.new_window"),
        MenuCommand::Action(actions::NEW_WINDOW_ID),
    ));
    items.push(make_dock(
        "native-dock-open-folder",
        tr("menu.open_folder"),
        MenuCommand::Command(CommandId::OpenFolder),
    ));
    items.push(rune::MenuItem::separator().dock());
    items.push(make_dock(
        "native-dock-statistics",
        tr("stats.nav_label"),
        MenuCommand::OpenStatistics,
    ));
    items.push(make_dock(
        "native-dock-settings",
        tr("menu.settings"),
        MenuCommand::Action(actions::OPEN_SETTINGS_ID),
    ));

    items
}
