//! Native / in-window [`MenuCommand`] and product `ActionRegistry` ID dispatchers.

use std::path::Path;

use pica_settings::{ThemeSetting, ZoomStep, zoomed_font_size};
use pica_workbench::actions;
use rune::Tx;

use super::command_effect::dispatch_command_effect;
use super::navigation::{navigate_to_place, record_current_nav_place};
use crate::commands::{CommandEffect, CommandId};
use crate::dock::{NavPlace, PaneTab};
use crate::feishu_panel::FeishuCommand;
use crate::menus::MenuCommand;
use crate::pdf_viewer::PdfZoomMode;
use crate::state::{WindowHost as _, WorkbenchRead as _, WorkbenchState};
use crate::workbench_host::{
    SidebarTab, close_pane_tab_guarded, close_split_pane_guarded, cycle_active_pane_tab,
    dispatch_feishu_command, dispatch_status_action, format_active_document_with_feedback,
    mark_session_dirty, open_recent_path, open_save_as_dialog, save_active_document_with_feedback,
};

/// Dispatches native macOS / in-window [`MenuCommand`]s into the active window.
pub(crate) fn dispatch_menu_command(
    state: &mut WorkbenchState,
    window_key: &str,
    command: MenuCommand,
    tx: &mut Tx,
) {
    use CommandId as Cmd;
    if state
        .windows
        .get(window_key)
        .is_some_and(|w| w.sub.rich_editor.is_open())
    {
        match command {
            MenuCommand::Save => {
                crate::rich_editor::apply_and_save_rich_editor(state, window_key, tx);
            }
            MenuCommand::ZoomIn => {
                if let Some(w) = state.windows.get_mut(window_key) {
                    if let Some(p) = w.sub.rich_editor.image_preview.as_mut() {
                        p.zoom_in(tx);
                    } else if let Some(p) = w.sub.rich_editor.mermaid_preview.as_mut() {
                        p.zoom_in(tx);
                    }
                }
            }
            MenuCommand::ZoomOut => {
                if let Some(w) = state.windows.get_mut(window_key) {
                    if let Some(p) = w.sub.rich_editor.image_preview.as_mut() {
                        p.zoom_out(tx);
                    } else if let Some(p) = w.sub.rich_editor.mermaid_preview.as_mut() {
                        p.zoom_out(tx);
                    }
                }
            }
            MenuCommand::ZoomReset => {
                if let Some(w) = state.windows.get_mut(window_key) {
                    if let Some(p) = w.sub.rich_editor.image_preview.as_mut() {
                        p.fit(tx);
                    } else if let Some(p) = w.sub.rich_editor.mermaid_preview.as_mut() {
                        p.fit(tx);
                    }
                }
            }
            MenuCommand::Copy => {
                let copy_target = state
                    .windows
                    .get(window_key)
                    .and_then(|w| w.sub.rich_editor.image_preview.as_ref())
                    .and_then(|p| Some((p.doc_id, p.current_item()?.destination.clone())));
                if let Some((doc_id, dest)) = copy_target {
                    let _ = crate::rich_editor::copy_image_to_clipboard(
                        state, window_key, doc_id, &dest, tx,
                    );
                } else if state
                    .windows
                    .get(window_key)
                    .is_some_and(|w| w.sub.rich_editor.mermaid_preview.is_some())
                {
                    crate::rich_editor::copy_mermaid_preview_source(state, window_key, tx);
                }
            }
            MenuCommand::Command(Cmd::Quit) => {
                dispatch_command_effect(state, window_key, CommandEffect::Quit, tx);
            }
            _ => {}
        }
        return;
    }
    if let MenuCommand::Command(cmd) = command {
        if let Some(effect) = cmd.effect() {
            if matches!(cmd, Cmd::Find | Cmd::PrintDocument)
                && !crate::window::shortcuts::action_available(state, window_key, cmd.id())
            {
                return;
            }
            dispatch_command_effect(state, window_key, effect, tx);
        } else if crate::window::shortcuts::action_available(state, window_key, cmd.id()) {
            crate::commands::execute_in(state, window_key, tx, cmd);
            tx.focus(state.active_editor_key(window_key), false);
        }
        return;
    }
    let required = match command {
        MenuCommand::Save
            if state
                .windows
                .get(window_key)
                .is_some_and(|w| w.settings_panel.is_open()) =>
        {
            None
        }
        MenuCommand::Save | MenuCommand::SaveAs => Some(Cmd::Save),
        MenuCommand::Copy => Some(Cmd::SelectAll),
        _ => None,
    };
    if required
        .is_some_and(|cmd| !crate::window::shortcuts::action_available(state, window_key, cmd.id()))
    {
        return;
    }
    if matches!(
        command,
        MenuCommand::Cut | MenuCommand::Paste | MenuCommand::PastePlain
    ) && !state.view(Some(window_key)).is_some_and(|v| {
        crate::commands::availability(&v, Cmd::SelectAll).is_ok()
            && !v.projection().is_some_and(|p| p.is_read_only())
    }) {
        return;
    }

    match command {
        MenuCommand::Action(action_id) => dispatch_action_id(state, window_key, action_id, tx),
        MenuCommand::OpenStatistics => {
            dispatch_status_action(
                state,
                window_key,
                crate::status_chrome::StatusAction::OpenStatistics,
                tx,
            );
        }
        MenuCommand::About | MenuCommand::CheckUpdates => {
            dispatch_command_effect(state, window_key, CommandEffect::Settings, tx);
            state.with_window_mut(window_key, |window| {
                let panel = &mut window.settings_panel;
                panel.set_active_section(crate::settings_sections::SettingsSection::About);
                if command == MenuCommand::CheckUpdates {
                    panel.start_update_check();
                }
            });
            tx.focus_when_shown("settings-nav-about", false);
        }
        MenuCommand::OpenFile => {
            let key = window_key.to_owned();
            let options = rune::FileDialogOptions {
                title: crate::i18n::tr("shell.open_file_title"),
                ..rune::FileDialogOptions::default()
            };
            tx.open_file(
                options,
                move |host: &mut WorkbenchState, result, tx| match result {
                    Ok(Some(file_path)) => open_recent_path(host, &key, &file_path, tx),
                    Ok(None) => {}
                    Err(err) => host.toast_error(&key, err.to_string(), tx),
                },
            );
        }
        MenuCommand::OpenRecent(path) => open_recent_path(state, window_key, Path::new(&path), tx),
        MenuCommand::ClearRecents => {
            state.with_window_mut(window_key, |w| w.sub.session_persistence.clear_recents());
        }
        MenuCommand::Save => {
            if let Some(w) = state.windows.get_mut(window_key)
                && w.settings_panel.is_open()
            {
                w.settings_panel.save_interactive(tx);
            } else {
                save_active_document_with_feedback(state, window_key, tx);
            }
        }
        MenuCommand::SaveAs => open_save_as_dialog(state, window_key, None, tx),
        MenuCommand::RenameEntry => {
            state.with_window_mut(window_key, |window| {
                window.sub.sidebar_collapsed = false;
                window.sub.sidebar_tab = SidebarTab::Files;
                window.sub.files_panel.start_rename_selected();
            });
            tx.focus_when_shown(crate::files_panel::FILES_DIALOG_INPUT_KEY, false);
        }
        MenuCommand::CloseTab => {
            if state
                .windows
                .get(window_key)
                .is_some_and(|w| w.settings_panel.is_open())
            {
                crate::settings_host::close_settings(state, window_key, tx);
                return;
            }
            if state
                .windows
                .get(window_key)
                .is_some_and(|w| w.syntax_studio.is_open())
            {
                crate::workbench_host::dispatch_studio_action(
                    state,
                    window_key,
                    crate::syntax_studio::StudioHostAction::Close,
                    Some(tx),
                );
                return;
            }
            let target = state
                .with_window(window_key, |w| {
                    let slot = w.sub.dock.active_pane;
                    let tab = w
                        .sub
                        .dock
                        .active_tab()
                        .cloned()
                        .or_else(|| w.pane.tabs().active().map(PaneTab::Document))?;
                    Some((slot, tab))
                })
                .flatten();
            if let Some((slot, tab)) = target {
                close_pane_tab_guarded(state, window_key, slot, &tab, tx);
            }
        }
        MenuCommand::Cut => {
            state.route(window_key, |w| {
                let _ = w.cut_clipboard(tx);
            });
        }
        MenuCommand::Copy => {
            state.route(window_key, |w| {
                let _ = w.copy_clipboard(tx);
            });
        }
        MenuCommand::Paste => tx.request_paste(),
        MenuCommand::PastePlain => {
            state.with_window_mut(window_key, |w| {
                w.sub.pending_plain_paste = true;
            });
            tx.request_paste();
        }
        MenuCommand::ToggleTheme => {
            state.with_window_mut(window_key, |window| {
                let next = match window.settings_panel.draft().appearance.theme {
                    ThemeSetting::Dark => ThemeSetting::Light,
                    _ => ThemeSetting::Dark,
                };
                window.settings_panel.set_theme(next);
                let _ = window.settings_panel.save();
            });
        }
        MenuCommand::ZoomIn | MenuCommand::ZoomOut | MenuCommand::ZoomReset => {
            let handled_pdf = state
                .with_window_mut(window_key, |window| {
                    let Some(pdf) = window.sub.active_pdf_tab_mut() else {
                        return false;
                    };
                    match command {
                        MenuCommand::ZoomIn => pdf.zoom_in(Some(tx)),
                        MenuCommand::ZoomOut => pdf.zoom_out(Some(tx)),
                        _ => pdf.set_zoom(PdfZoomMode::FitWidth, Some(tx)),
                    }
                    true
                })
                .unwrap_or(false);
            if handled_pdf {
                mark_session_dirty(state, window_key);
                return;
            }
            let step = match command {
                MenuCommand::ZoomIn => ZoomStep::In,
                MenuCommand::ZoomOut => ZoomStep::Out,
                _ => ZoomStep::Reset,
            };
            state.with_window_mut(window_key, |window| {
                let current = window.settings_panel.draft().typography.font_size;
                let next = zoomed_font_size(current, step);
                window
                    .settings_panel
                    .update_typography(|t| t.font_size = next);
                let _ = window.settings_panel.save();
            });
        }
        MenuCommand::GoBack | MenuCommand::GoForward => {
            record_current_nav_place(state, window_key);
            let is_back = matches!(command, MenuCommand::GoBack);
            let place = state
                .with_window_ctx(window_key, |ctx| {
                    let ws = &ctx.workspace;
                    let usable = |place: &NavPlace| match place {
                        NavPlace::Folder { folder } => {
                            folder.is_empty()
                                || ws.resolve(folder).is_ok_and(|p| ws.absolute(&p).is_dir())
                        }
                        NavPlace::Document { path, .. }
                        | NavPlace::Pdf { path, .. }
                        | NavPlace::Resource { path } => ws.resolve(path).is_ok_and(|p| {
                            ws.absolute(&p).is_file()
                                || ws.open_documents().any(|(_, open)| open == &p)
                        }),
                    };
                    if is_back {
                        ctx.window.sub.dock.history.back(usable)
                    } else {
                        ctx.window.sub.dock.history.forward(usable)
                    }
                })
                .flatten();
            if let Some(place) = place {
                navigate_to_place(state, window_key, place, tx);
            }
        }
        MenuCommand::ClosePane => {
            if let Some(active) = state.with_window(window_key, |w| w.sub.dock.active_pane) {
                close_split_pane_guarded(state, window_key, active, tx);
            }
        }
        MenuCommand::PrevTab => cycle_active_pane_tab(state, window_key, -1, tx),
        MenuCommand::NextTab => cycle_active_pane_tab(state, window_key, 1, tx),
        MenuCommand::Command(_) => {}
    }
}

fn action_effect(action_id: &str) -> Option<CommandEffect> {
    match action_id {
        actions::OPEN_SETTINGS_ID => Some(CommandEffect::Settings),
        actions::WORKSPACE_SEARCH_ID => Some(CommandEffect::WorkspaceSearch),
        other => CommandId::from_id(other).and_then(CommandId::effect),
    }
}

/// Dispatches any registered product action ID from `pica_workbench::actions`.
pub(crate) fn dispatch_action_id(
    state: &mut WorkbenchState,
    window_key: &str,
    action_id: &str,
    tx: &mut Tx,
) {
    if !crate::window::shortcuts::action_available(state, window_key, action_id) {
        return;
    }
    if let Some(effect) = action_effect(action_id) {
        dispatch_command_effect(state, window_key, effect, tx);
        return;
    }

    match action_id {
        actions::QUICK_NOTE_ID => {
            dispatch_command_effect(state, window_key, CommandEffect::QuickNote, tx);
        }
        actions::FORMAT_DOCUMENT_ID => {
            format_active_document_with_feedback(state, window_key, tx);
        }
        actions::TOGGLE_DRAFT_ID => {
            state.route(window_key, |w| {
                let _ = w.toggle_frontmatter_draft();
            });
        }
        actions::TABLE_OPERATIONS_ID => {
            let inside_table = state
                .with_window_ctx(window_key, |ctx| {
                    if let Some(id) = ctx.window.active_document_id()
                        && let Some(pane_id) = ctx.window.active_pane_id(id)
                        && let Some(doc) = ctx.workspace.document(id)
                        && let Some(pane) = doc.pane(pane_id)
                    {
                        ctx.window.sub.table_menu.sync_from_pane(doc, pane);
                    }
                    if let (Some(range), Some(cell)) = (
                        ctx.window.sub.table_menu.table_range.clone(),
                        ctx.window.sub.table_menu.active_cell,
                    ) {
                        ctx.window.sub.table_menu.toggle_for(range, cell);
                        true
                    } else {
                        ctx.window.sub.table_menu.close();
                        false
                    }
                })
                .unwrap_or(false);
            if !inside_table {
                state.toast_info(window_key, crate::i18n::tr("table.current_scope"), tx);
            }
        }
        actions::INSERT_PDF_PAGE_LINK_ID => {
            crate::window::shortcuts::dispatch_insert_pdf_page_link(state, window_key, tx);
        }
        actions::GITHUB_SIGN_OUT_ID => state.app.github.sign_out(),
        other => {
            if let Some(cmd) = FeishuCommand::from_id(other) {
                dispatch_feishu_command(state, window_key, cmd, None, tx);
            }
        }
    }
}
