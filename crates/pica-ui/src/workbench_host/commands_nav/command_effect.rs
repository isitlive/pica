//! Command Palette / shortcut [`CommandEffect`] dispatcher and Agent read-only safety lock.

use pica_settings::McpWriteMode;
use rune::Tx;

use super::bookmarks_fold::{
    step_bookmark, toggle_bookmarks_popover, toggle_current_section_fold, toggle_line_bookmark,
};
use super::menu_dispatch::dispatch_menu_command;
use super::navigation::{open_code_lang_popover_at_caret, open_folder_browser_mode};
use crate::commands::CommandEffect;
use crate::dock::PaneTab;
use crate::ipc_mcp_host::map_write_mode;
use crate::menus::MenuCommand;
use crate::state::{WindowHost as _, WorkbenchRead as _, WorkbenchState};
use crate::status_chrome::StatusAction;
use crate::workbench_host::{
    PendingDirtyAction, create_quick_blank_note_in_workspace, dispatch_feishu_command,
    dispatch_status_action, open_backup_section, open_export_for_active,
    open_files_storage_section, open_github_manager, open_insert_media_dialog,
    open_local_history_dialog, open_publish_wizard, open_published_artifacts_dialog,
    open_syntax_studio, pane_tabs, reopen_closed_tab, request_dirty_guarded_action,
    split_tab_right, start_github_docs_publish, start_new_comment_from_selection,
    start_site_export, toggle_comments_inspector,
};

/// Dispatches any [`CommandEffect`] emitted by the Command Palette or shortcuts.
pub(crate) fn dispatch_command_effect(
    state: &mut WorkbenchState,
    window_key: &str,
    effect: CommandEffect,
    tx: &mut Tx,
) {
    match effect {
        CommandEffect::NewWindow => crate::window::open_workspace_window(state, tx),
        CommandEffect::Find | CommandEffect::Replace => {
            crate::find::open(state, window_key, effect == CommandEffect::Replace, tx);
        }
        CommandEffect::Quit => crate::window::request_workspace_quit(state, tx),
        CommandEffect::WorkspaceSearch => state.open_workspace_search(window_key, tx),
        CommandEffect::Settings => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.enter_settings();
            });
            tx.instant();
            crate::window::sync_launcher_window_size(state, window_key, tx);
            tx.focus_when_shown("settings-search", false);
        }
        CommandEffect::LocalHistory => open_local_history_dialog(state, window_key, tx),
        CommandEffect::OpenSyntaxStudio => {
            open_syntax_studio(
                state,
                window_key,
                crate::syntax_studio::StudioLaunchTarget::Default,
                Some(tx),
            );
        }
        CommandEffect::CloseTab => {
            dispatch_menu_command(state, window_key, MenuCommand::CloseTab, tx);
        }
        CommandEffect::QuickOpen => {
            if !state.has_workspace {
                return;
            }
            state.with_window_ctx(window_key, |ctx| {
                let already_open =
                    ctx.window.sub.quick_open.is_open() || ctx.window.palette.is_open();
                ctx.prepare_modal_mount(
                    crate::ui_layers::ActiveModalLayer::QuickOpen,
                    already_open,
                    Some(tx),
                );
                if !ctx.window.sub.session_mode.is_workspace() {
                    let mut paths = Vec::new();
                    for pane in ctx.window.sub.dock.panes.values() {
                        for (_, tab) in pane.iter_tabs() {
                            let path = match tab {
                                PaneTab::Document(id) => ctx.workspace.document_path(*id),
                                PaneTab::Pdf(path) | PaneTab::Resource(path) => Some(path),
                                _ => None,
                            };
                            if let Some(path) = path
                                && !paths.contains(path)
                            {
                                paths.push(path.clone());
                            }
                        }
                    }
                    ctx.window.sub.quick_open.open_tabs(ctx.workspace, paths);
                    return;
                }
                let persist = &ctx.window.sub.session_persistence;
                let recents = persist.app_state.recents().to_vec();
                let starred = persist.pinned_notes(ctx.workspace.root()).to_vec();
                let glossary_terms: Vec<(String, String, String)> = ctx
                    .window
                    .sub
                    .workspace_glossary_records
                    .iter()
                    .map(|rec| {
                        let path = rec
                            .relative_path
                            .clone()
                            .unwrap_or_else(|| rec.file_path.to_string_lossy().into_owned());
                        (rec.term.clone(), rec.summary.clone(), path)
                    })
                    .collect();
                ctx.window
                    .sub
                    .quick_open
                    .open_with_starred(ctx.workspace, &recents, &starred);
                ctx.window.sub.quick_open.set_glossary_terms(glossary_terms);
            });
            tx.focus_when_shown(crate::quick_open::QUICK_OPEN_QUERY_KEY, false);
        }
        CommandEffect::OpenFolder => {
            let key = window_key.to_owned();
            let options = rune::FileDialogOptions {
                title: crate::i18n::tr("menu.open_folder"),
                ..rune::FileDialogOptions::default()
            };
            tx.open_folder(
                options,
                move |host: &mut WorkbenchState, result, tx| match result {
                    Ok(Some(folder)) => {
                        let _ = request_dirty_guarded_action(
                            host,
                            &key,
                            PendingDirtyAction::SwitchWorkspace {
                                folder,
                                open_file: None,
                            },
                            tx,
                        );
                    }
                    Ok(None) => {}
                    Err(err) => {
                        let msg =
                            crate::i18n::tr_fmt!("documents.cannot_open_folder", error => err);
                        host.toast_error(&key, msg, tx);
                    }
                },
            );
        }
        CommandEffect::NewNote => create_quick_blank_note_in_workspace(state, window_key, tx),
        CommandEffect::SplitRight => dispatch_split_right(state, window_key, tx),
        CommandEffect::FocusNextPane => pane_tabs::focus_next_pane(state, window_key, tx),
        CommandEffect::ReopenClosedTab => reopen_closed_tab(state, window_key, tx),
        CommandEffect::ToggleOutline => {
            state.with_window_mut(window_key, |w| {
                let active = w.outline_inspector_open
                    && w.right_inspector_tab == crate::state::RightInspectorTab::Outline;
                if active {
                    w.outline_inspector_open = false;
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                } else {
                    crate::workbench_chrome::actions::show(
                        w,
                        crate::state::RightInspectorTab::Outline,
                    );
                }
            });
        }
        CommandEffect::FocusWriting if state.is_workspace_session(window_key) => {
            state.with_window_mut(window_key, |w| {
                w.focus_writing = !w.focus_writing;
                if w.focus_writing {
                    w.outline_inspector_open = false;
                }
                tx.focus(w.active_editor_key(), false);
            });
        }
        CommandEffect::ShowLauncher => {
            crate::workbench_host::show_workspace_launcher(state, window_key, tx);
        }
        CommandEffect::QuickNote => {
            crate::workbench_host::start_quick_note(state, window_key, tx);
        }
        CommandEffect::MoveToWorkspace => {
            crate::workbench_host::open_move_to_workspace_modal(state, window_key, tx);
        }
        CommandEffect::PromoteToWorkspace => {
            crate::workbench_host::promote_single_file_to_workspace(state, window_key, tx);
        }
        CommandEffect::ToggleProjection => {
            state.route(window_key, |w| {
                let next = match w.projection() {
                    Some(pica_editor::ProjectionPolicy::LiveWysiwyg) => {
                        pica_editor::ProjectionPolicy::RawSource
                    }
                    Some(pica_editor::ProjectionPolicy::RawSource) => {
                        pica_editor::ProjectionPolicy::Reading
                    }
                    _ => pica_editor::ProjectionPolicy::LiveWysiwyg,
                };
                w.set_projection(next);
            });
            crate::workbench_host::mark_session_dirty(state, window_key);
        }
        CommandEffect::OpenFile => {
            dispatch_menu_command(state, window_key, MenuCommand::OpenFile, tx);
        }
        CommandEffect::SaveAs => {
            dispatch_menu_command(state, window_key, MenuCommand::SaveAs, tx);
        }
        CommandEffect::RenameEntry => {
            dispatch_menu_command(state, window_key, MenuCommand::RenameEntry, tx);
        }
        CommandEffect::ToggleTheme => {
            dispatch_menu_command(state, window_key, MenuCommand::ToggleTheme, tx);
        }
        CommandEffect::GoBack => {
            dispatch_menu_command(state, window_key, MenuCommand::GoBack, tx);
        }
        CommandEffect::GoForward => {
            dispatch_menu_command(state, window_key, MenuCommand::GoForward, tx);
        }
        CommandEffect::ClosePane => {
            dispatch_menu_command(state, window_key, MenuCommand::ClosePane, tx);
        }
        CommandEffect::PrevTab => {
            dispatch_menu_command(state, window_key, MenuCommand::PrevTab, tx);
        }
        CommandEffect::NextTab => {
            dispatch_menu_command(state, window_key, MenuCommand::NextTab, tx);
        }
        CommandEffect::ZoomIn => {
            dispatch_menu_command(state, window_key, MenuCommand::ZoomIn, tx);
        }
        CommandEffect::ZoomOut => {
            dispatch_menu_command(state, window_key, MenuCommand::ZoomOut, tx);
        }
        CommandEffect::ZoomReset => {
            dispatch_menu_command(state, window_key, MenuCommand::ZoomReset, tx);
        }
        CommandEffect::RestoreFocus => {
            state.with_window_mut(window_key, |w| {
                crate::window::shortcuts::restore_surface_focus(w, tx);
            });
        }
        CommandEffect::ToggleSidebar => {
            if state.is_workspace_session(window_key) {
                state.with_window_ctx(window_key, |ctx| {
                    if ctx.window.settings_panel.is_open() {
                        let panel = &mut ctx.window.settings_panel;
                        panel.show_files = !panel.show_files;
                        return;
                    }
                    ctx.window.sub.sidebar_collapsed =
                        !ctx.window.focus_writing && !ctx.window.sub.sidebar_collapsed;
                    ctx.window.focus_writing = false;
                    ctx.window.settings_panel.persist_layout(
                        ctx.window.sub.sidebar_width,
                        ctx.window.sub.sidebar_collapsed,
                    );
                    ctx.window.sub.sync_visibility(ctx.workspace);
                });
            } else {
                state.with_window_mut(window_key, |w| {
                    if w.sub.session_mode.is_quick_note() {
                        w.sub.inbox_sidebar_collapsed = !w.sub.inbox_sidebar_collapsed;
                    }
                });
            }
        }
        CommandEffect::ToggleNotifications => {
            dispatch_status_action(state, window_key, StatusAction::ToggleActivityCenter, tx);
        }
        CommandEffect::ToggleComments => toggle_comments_inspector(state, window_key, tx),
        CommandEffect::AddComment => start_new_comment_from_selection(state, window_key, tx),
        CommandEffect::PrintDocument => {
            crate::native_export::print_active_surface(state, window_key, tx);
        }
        CommandEffect::TogglePerfMonitor => {
            let enabled = state.app.perf_monitor.toggle();
            let msg = if enabled {
                crate::i18n::tr("editor.perf_monitor_enabled")
            } else {
                crate::i18n::tr("editor.perf_monitor_disabled")
            };
            state.with_window_mut(window_key, |window| {
                window.sub.toasts.push_info(msg, tx.clock(), Some(tx));
            });
        }
        CommandEffect::OpenCodeLanguagePicker => {
            open_code_lang_popover_at_caret(state, window_key, tx);
        }
        CommandEffect::OpenFolders if state.is_workspace_session(window_key) => {
            open_folder_browser_mode(state, window_key, None, None, None, true, tx);
        }
        CommandEffect::OpenProblems if state.is_workspace_session(window_key) => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.window.sub.clear_popover();
                ctx.window.sub.problems_drawer_open = true;
                ctx.window.sub.bottom_dock_tab = crate::workbench_host::BottomDockTab::Problems;
                let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                ctx.window.bottom_dock_height_live.set(h);
                ctx.window.sub.sync_visibility(ctx.workspace);
            });
            tx.focus_when_shown(crate::problems::PROBLEMS_PAGE_KEY, false);
        }
        CommandEffect::OpenGlossaryBrowser if state.is_workspace_session(window_key) => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.prepare_modal_mount(
                    crate::ui_layers::ActiveModalLayer::GlossaryBrowser,
                    ctx.window.sub.glossary_browser.open,
                    Some(tx),
                );
                let root = ctx.workspace.root().to_path_buf();
                let global_dir = ctx.applied_settings().glossary.global_dir_path();
                ctx.window
                    .sub
                    .reload_glossary_now(&root, global_dir.as_deref());
                ctx.window.sub.glossary_browser.open_modal();
                let focus_key = if ctx.window.sub.workspace_glossary_records.is_empty() {
                    "glossary-browser-close"
                } else {
                    "glossary-browser-search"
                };
                tx.focus_when_shown(focus_key, false);
            });
        }
        CommandEffect::OpenReview if state.is_workspace_session(window_key) => {
            // Unified review presentation: whenever ANY pending inline hunk,
            // merge conflict, staged proposal, or CoW branch exists, jump
            // directly in the live editor AND reveal the spacious Agent Review
            // tab in the bottom workbench dock (staying on ActiveSurface::Document).
            if crate::workbench_host::inline_review_navigate(state, window_key, true, tx) {
                state.with_window_ctx(window_key, |ctx| {
                    ctx.window.sub.clear_popover();
                    ctx.window.sub.problems_drawer_open = true;
                    ctx.window.sub.bottom_dock_tab =
                        crate::workbench_host::BottomDockTab::AgentReview;
                    let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                    ctx.window.bottom_dock_height_live.set(h);
                    ctx.window.sub.sync_visibility(ctx.workspace);
                });
            } else if let Some(first_path) = state
                .workspace
                .mcp()
                .cow_summaries()
                .into_iter()
                .find_map(|b| b.paths.into_iter().next())
            {
                let _ = crate::workbench_host::open_workspace_path_for_reveal(
                    state,
                    window_key,
                    &first_path,
                    tx,
                    |_, _, _| {},
                );
                state.with_window_ctx(window_key, |ctx| {
                    ctx.window.sub.clear_popover();
                    ctx.window.sub.problems_drawer_open = true;
                    ctx.window.sub.bottom_dock_tab =
                        crate::workbench_host::BottomDockTab::AgentReview;
                    let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                    ctx.window.bottom_dock_height_live.set(h);
                    ctx.window.sub.sync_visibility(ctx.workspace);
                });
            } else {
                state.toast_info(window_key, crate::i18n::tr("review.empty"), tx);
            }
        }
        CommandEffect::OpenArtifacts if state.is_workspace_session(window_key) => {
            open_published_artifacts_dialog(state, window_key, tx);
        }
        CommandEffect::ToggleAgentReadOnly => toggle_agent_read_only(state, window_key, tx),
        CommandEffect::OpenSync if state.is_workspace_session(window_key) => {
            open_backup_section(state, window_key, tx);
        }
        CommandEffect::BackupNow if state.is_workspace_session(window_key) => {
            let configured = state
                .with_window(window_key, |w| w.sub.sync_panel.is_configured())
                .unwrap_or(false);
            if configured {
                state.with_window_mut(window_key, |w| w.sub.sync_panel.request_backup());
            } else {
                open_backup_section(state, window_key, tx);
            }
        }
        CommandEffect::SyncNow if state.is_workspace_session(window_key) => {
            let configured = state
                .with_window(window_key, |w| w.sub.sync_panel.is_configured())
                .unwrap_or(false);
            if configured {
                state.with_window_mut(window_key, |w| w.sub.sync_panel.request_sync());
            } else {
                open_backup_section(state, window_key, tx);
            }
        }
        CommandEffect::OpenPublish if state.is_workspace_session(window_key) => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.prepare_modal_mount(
                    crate::ui_layers::ActiveModalLayer::PublishCenter,
                    ctx.window.sub.publish_sidebar.is_open(),
                    Some(tx),
                );
                ctx.window.sub.publish_sidebar.open();
            });
        }
        CommandEffect::InsertMedia => open_insert_media_dialog(state, window_key, tx),
        CommandEffect::CollectMedia if state.is_workspace_session(window_key) => {
            open_files_storage_section(state, window_key, tx);
            state.with_window_mut(window_key, |w| {
                w.settings_panel.show_media_first = true;
            });
        }
        CommandEffect::CleanEmptyFolders if state.is_workspace_session(window_key) => {
            state.with_window_mut(window_key, |w| {
                w.sub.workspace_stats.start_clean_empty_dirs();
            });
        }
        CommandEffect::ExportDocument => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.prepare_modal_mount(
                    crate::ui_layers::ActiveModalLayer::ExportDrawer,
                    ctx.window.sub.export_panel.is_open(),
                    Some(tx),
                );
            });
            open_export_for_active(state, window_key);
            tx.focus_when_shown(crate::export_panel::EXPORT_OUTPUT_INPUT_KEY, false);
        }
        CommandEffect::ExportSite if state.is_workspace_session(window_key) => {
            start_site_export(state, window_key, tx);
        }
        CommandEffect::ManageSiteVisibility if state.is_workspace_session(window_key) => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.prepare_modal_mount(
                    crate::ui_layers::ActiveModalLayer::SiteVisibility,
                    ctx.window.sub.site_visibility.is_open(),
                    None,
                );
                let root = ctx.workspace.root().to_path_buf();
                let config = *ctx.workspace.config();
                if let Err(err) = ctx.window.sub.site_visibility.open_async(root, config) {
                    ctx.toast_error(err, tx.clock(), Some(tx));
                }
            });
        }
        CommandEffect::PublishSite if state.is_workspace_session(window_key) => {
            open_publish_wizard(state, window_key, None);
        }
        CommandEffect::PublishGitHubDocs if state.is_workspace_session(window_key) => {
            start_github_docs_publish(state, window_key);
        }
        CommandEffect::GitHubSignIn => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.prepare_modal_mount(
                    crate::ui_layers::ActiveModalLayer::GitHubDialog,
                    false,
                    Some(tx),
                );
            });
            state.app.github.set_owner_window(window_key);
            state.app.github.start_sign_in(None);
        }
        CommandEffect::GitHubCreateRepo if state.is_workspace_session(window_key) => {
            let root = state.workspace.root().to_path_buf();
            let folder = crate::github_panel::folder_name(&root);
            state.with_window_ctx(window_key, |ctx| {
                ctx.prepare_modal_mount(
                    crate::ui_layers::ActiveModalLayer::GitHubDialog,
                    false,
                    Some(tx),
                );
            });
            state.app.github.set_owner_window(window_key);
            state.app.github.open_create_repo(root, folder);
        }
        CommandEffect::GitHubOpenManager => open_github_manager(state, window_key),
        CommandEffect::GitPull if state.is_workspace_session(window_key) => {
            open_github_manager(state, window_key);
            state.app.github.open_sync_and_pull();
        }
        CommandEffect::GitPush if state.is_workspace_session(window_key) => {
            open_github_manager(state, window_key);
            state.app.github.open_sync_and_push();
        }
        CommandEffect::Feishu(cmd) => dispatch_feishu_command(state, window_key, cmd, None, tx),
        CommandEffect::ToggleSectionFold => toggle_current_section_fold(state, window_key, tx),
        CommandEffect::ToggleBookmark => toggle_line_bookmark(state, window_key, None, tx),
        CommandEffect::NextBookmark => step_bookmark(state, window_key, true, tx),
        CommandEffect::PrevBookmark => step_bookmark(state, window_key, false, tx),
        CommandEffect::ListBookmarks => toggle_bookmarks_popover(state, window_key, None),
        // Workspace-only commands invoked outside Workspace mode are deliberate no-ops.
        CommandEffect::OpenFolders
        | CommandEffect::FocusWriting
        | CommandEffect::OpenProblems
        | CommandEffect::OpenGlossaryBrowser
        | CommandEffect::OpenReview
        | CommandEffect::OpenArtifacts
        | CommandEffect::OpenSync
        | CommandEffect::BackupNow
        | CommandEffect::SyncNow
        | CommandEffect::OpenPublish
        | CommandEffect::CollectMedia
        | CommandEffect::CleanEmptyFolders
        | CommandEffect::ExportSite
        | CommandEffect::ManageSiteVisibility
        | CommandEffect::PublishSite
        | CommandEffect::PublishGitHubDocs
        | CommandEffect::GitHubCreateRepo
        | CommandEffect::GitPull
        | CommandEffect::GitPush => {}
    }
}

fn dispatch_split_right(state: &mut WorkbenchState, key: &str, tx: &mut Tx) {
    if let Some(w) = state.windows.get(key)
        && let Some(tab) = w.sub.dock.active_tab().cloned()
    {
        split_tab_right(state, key, w.sub.dock.active_pane, &tab, tx);
    }
}

/// Toggles the persistent Agent/MCP Read-Only Safety Lock (`settings.mcp.write_mode`),
/// remembering the prior writable mode for instant unlock and syncing `McpServer` live.
pub(crate) fn toggle_agent_read_only(state: &mut WorkbenchState, window_key: &str, tx: &mut Tx) {
    let locked = state.applied_settings(window_key).mcp.write_mode != McpWriteMode::ReadOnly;
    set_agent_read_only(state, window_key, locked, tx);
}

/// Explicitly sets the Agent/MCP Read-Only Safety Lock (`locked = true` -> `ReadOnly`,
/// `locked = false` -> restores the prior writable mode) and syncs `McpServer` live.
pub(crate) fn set_agent_read_only(
    state: &mut WorkbenchState,
    window_key: &str,
    locked: bool,
    tx: &mut Tx,
) {
    let current = state.applied_settings(window_key).mcp.write_mode;
    let next = if locked {
        if current == McpWriteMode::ReadOnly {
            return;
        }
        state.app.last_writable_mcp_mode = current;
        McpWriteMode::ReadOnly
    } else {
        if current != McpWriteMode::ReadOnly {
            return;
        }
        match state.app.last_writable_mcp_mode {
            McpWriteMode::ReadOnly => McpWriteMode::InlineReview,
            other => other,
        }
    };
    state.with_window_mut(window_key, |window| {
        window.settings_panel.set_mcp_write_mode(next);
        let _ = window.settings_panel.save();
    });
    for window in state.windows.values_mut() {
        window.settings_panel.sync_from_session();
    }
    state.workspace.mcp_mut().set_mode(map_write_mode(next));
    let toast = if locked {
        crate::i18n::tr("status.agent_ro_enabled_toast")
    } else {
        crate::i18n::tr("status.agent_ro_disabled_toast")
    };
    state.toast_info(window_key, toast, tx);
}
