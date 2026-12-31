//! Action dispatchers for FilesPanel, FolderBrowser, QuickOpen, PDF tabs, and Resource tabs.

use pica_settings::FileOpenLocation;
use rune::Tx;

use super::menu_dispatch::dispatch_menu_command;
use super::navigation::{
    open_folder_browser_mode, open_workspace_path, open_workspace_path_inner,
    open_workspace_path_interactive, record_current_nav_place, toggle_folder_gallery,
};
use crate::dock::ReturnOrigin;
use crate::feishu_panel::FeishuCommand;
use crate::files_panel::FilesAction;
use crate::folders::{FolderAction, FolderViewMode};
use crate::menus::MenuCommand;
use crate::pdf_viewer::PdfAction;
use crate::quick_open::QuickOpenAction;
use crate::resource_viewer::ResourceAction;
use crate::state::{WindowHost as _, WorkbenchState};
use crate::workbench_host::{
    dispatch_feishu_command, mark_session_dirty, open_document_then, open_export_for_active,
    open_heading, rebase_renamed_path, restore_shown_pane_scroll, source_text,
};

/// Dispatches an action emitted by [`crate::files_panel::FilesPanel`].
pub(crate) fn dispatch_files_action(
    state: &mut WorkbenchState,
    window_key: &str,
    action: FilesAction,
    tx: &mut Tx,
) {
    match action {
        FilesAction::OpenFile(path) => {
            let open_new_window = state.applied_settings(window_key).files.open_location
                == FileOpenLocation::NewWindow;
            if open_new_window {
                crate::window::open_workspace_window_with_path(state, Some(&path), tx);
            } else {
                let _ = open_workspace_path_interactive(state, window_key, &path, false, tx);
            }
        }
        FilesAction::PreviewFile(path) => {
            let _ = open_workspace_path_interactive(state, window_key, &path, true, tx);
        }
        FilesAction::OpenSplit(path) => {
            if let Some(w) = state.windows.get(window_key) {
                if !w.sub.dock.can_split() {
                    state.toast_info(window_key, crate::i18n::tr("shell.pane_limit"), tx);
                    return;
                }
                if !w.room_for_split(w.sub.dock.active_pane) {
                    state.toast_info(window_key, crate::i18n::tr("shell.split_too_narrow"), tx);
                    return;
                }
            }
            state.with_window_mut(window_key, |window| {
                let active = window.sub.dock.active_pane;
                if window
                    .sub
                    .dock
                    .split_pane(active, rune_kit::DockEdge::Right)
                    .is_some()
                {
                    restore_shown_pane_scroll(window, active, tx);
                }
            });
            let prefer_async = !state.isolated && !rune::is_headless();
            let _ = open_workspace_path_inner(
                state,
                window_key,
                &path,
                false,
                prefer_async,
                false,
                true,
                tx,
            );
        }
        FilesAction::OpenNewWindow(path) => {
            crate::window::open_workspace_window_with_path(state, Some(&path), tx);
        }
        FilesAction::PlayMedia(path) => {
            if open_workspace_path(state, window_key, &path, false, tx).is_ok()
                && let Ok(rel) = state.workspace.resolve(&path)
            {
                state.with_window_mut(window_key, |w| {
                    let active = w.sub.dock.active_pane;
                    if let Some(tab) = w.sub.resource_tab_mut(active, &rel) {
                        tab.start_playback();
                    }
                });
            }
        }
        FilesAction::OpenFolderBrowser(folder) => {
            open_folder_browser_mode(state, window_key, folder.as_deref(), None, None, false, tx);
        }
        FilesAction::OpenFolderGallery(folder) => {
            open_folder_browser_mode(
                state,
                window_key,
                folder.as_deref(),
                Some(FolderViewMode::Gallery),
                None,
                false,
                tx,
            );
        }
        FilesAction::ToggleFolderGallery(folder) => {
            toggle_folder_gallery(state, window_key, folder.as_deref(), tx);
        }
        FilesAction::ExportFile(path) => {
            let _ = open_document_then(state, window_key, &path, true, tx, |state, key, _| {
                open_export_for_active(state, key);
            });
        }
        FilesAction::OpenPublish => {
            crate::workbench_host::dispatch_command_effect(
                state,
                window_key,
                crate::commands::CommandEffect::OpenPublish,
                tx,
            );
        }
        FilesAction::CleanEmptyFolders => {
            state.with_window_mut(window_key, |w| {
                w.sub.workspace_stats.start_clean_empty_dirs();
            });
        }
        FilesAction::ToggleSiteVisibility(_) | FilesAction::FilesMutated => {
            // A direct rename or trash invalidates result paths even when the
            // workspace watcher is unavailable or has not delivered its batch.
            if matches!(action, FilesAction::FilesMutated) {
                let now = std::time::Instant::now();
                for window in state.windows.values_mut() {
                    window.search_host.invalidate_search(now);
                }
                crate::workbench_host::schedule_empty_stage_recent_notes(state, window_key);
            }
            state.with_window_ctx(window_key, |ctx| {
                ctx.window.sub.folder_browser.refresh(ctx.workspace);
            });
        }
        FilesAction::Trashed(path) => {
            let trashed_rel = path.as_str().to_owned();
            for window in state.windows.values_mut() {
                window
                    .sub
                    .session_persistence
                    .app_state
                    .forget_workspace_entry(state.workspace.root(), path.as_str());
                window
                    .sub
                    .empty_stage_recent_notes
                    .retain(|n| n.rel_path != trashed_rel);
            }
            state.with_window_mut(window_key, |w| {
                w.sub.session_persistence.save_app_state_async();
            });
            crate::workbench_host::schedule_empty_stage_recent_notes(state, window_key);
        }
        FilesAction::FeishuAction(action_id, target) => {
            if let Some(cmd) = FeishuCommand::from_id(action_id) {
                let target_path = target.and_then(|t| state.workspace.resolve(&t).ok());
                dispatch_feishu_command(state, window_key, cmd, target_path, tx);
            }
        }
        FilesAction::GitIgnoreVisibilityChanged(show) => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.window.sub.session_persistence.show_gitignored = show;
                ctx.window
                    .sub
                    .folder_browser
                    .set_show_gitignored(ctx.workspace, show);
            });
            mark_session_dirty(state, window_key);
        }
        FilesAction::Renamed {
            from,
            to,
            changed_documents,
        } => {
            rebase_renamed_path(state, from.as_str(), to.as_str());
            for id in changed_documents {
                // The rename plan can also edit links in other open notes.
                if state
                    .workspace
                    .document(id)
                    .is_some_and(|doc| doc.is_dirty())
                {
                    state.notify_document_mutated(window_key, id);
                }
                if let Some(old) = state
                    .workspace
                    .document_path(id)
                    .and_then(|p| p.rebase(&to, &from))
                {
                    for window in state.windows.values_mut() {
                        window
                            .sub
                            .recovery
                            .relocate_draft(&state.workspace, id, &old);
                    }
                }
            }
            state.with_window_mut(window_key, |w| {
                w.sub.session_persistence.save_app_state_async();
            });
            crate::workbench_host::schedule_empty_stage_recent_notes(state, window_key);
        }
        FilesAction::ShowNotice(msg) => state.toast_info(window_key, msg, tx),
        FilesAction::ShowError(msg) => state.toast_error(window_key, msg, tx),
    }
}

/// Dispatches an action emitted by [`crate::folders::FolderBrowserState`].
pub(crate) fn dispatch_folder_action(
    state: &mut WorkbenchState,
    window_key: &str,
    action: FolderAction,
    tx: &mut Tx,
) {
    match action {
        FolderAction::OpenFolder(folder) => {
            open_folder_browser_mode(state, window_key, Some(&folder), None, None, true, tx);
        }
        FolderAction::OpenFile { path, preview } => {
            let open_new_window = !preview
                && state.applied_settings(window_key).files.open_location
                    == FileOpenLocation::NewWindow;
            if open_new_window {
                crate::window::open_workspace_window_with_path(state, Some(&path), tx);
                return;
            }
            record_current_nav_place(state, window_key);
            state.with_window_mut(window_key, |window| {
                let folder = window.sub.folder_browser.folder.clone();
                window.sub.return_origin = Some(ReturnOrigin::Folder { folder });
            });
            let _ = open_workspace_path_interactive(state, window_key, &path, preview, tx);
        }
        FolderAction::NewNoteInFolder(folder) => {
            let dir = (!folder.is_empty())
                .then(|| state.workspace.resolve(&folder).ok())
                .flatten();
            crate::workbench_host::create_quick_blank_note_in_folder(
                state,
                window_key,
                dir.as_ref(),
                tx,
            );
        }
        FolderAction::ToggleGitIgnored => {
            state.with_window_ctx(window_key, |ctx| {
                let next = !ctx.window.sub.folder_browser.show_gitignored;
                ctx.window.sub.session_persistence.show_gitignored = next;
                ctx.window
                    .sub
                    .folder_browser
                    .set_show_gitignored(ctx.workspace, next);
                ctx.window
                    .sub
                    .files_panel
                    .restore_gitignore_visibility(next, ctx.workspace);
            });
            mark_session_dirty(state, window_key);
        }
        FolderAction::GoBack => {
            dispatch_menu_command(state, window_key, MenuCommand::GoBack, tx);
        }
        FolderAction::GoForward => {
            dispatch_menu_command(state, window_key, MenuCommand::GoForward, tx);
        }
    }
}

/// Dispatches an action emitted by [`crate::quick_open::QuickOpen`].
pub(crate) fn dispatch_quick_open_action(
    state: &mut WorkbenchState,
    window_key: &str,
    action: QuickOpenAction,
    tx: &mut Tx,
) {
    state.with_window_mut(window_key, |w| {
        w.sub.quick_open.close();
        w.overlay_return_focus.pop();
    });
    match action {
        QuickOpenAction::OpenPath(path) => {
            let _ = open_workspace_path_interactive(state, window_key, &path, false, tx);
        }
        QuickOpenAction::OpenSplit(path) => {
            dispatch_files_action(state, window_key, FilesAction::OpenSplit(path), tx);
        }
        QuickOpenAction::OpenGlossary(path) => {
            let candidate = std::path::Path::new(&path);
            if candidate.is_absolute() {
                crate::workbench_host::open_recent_path(state, window_key, candidate, tx);
            } else {
                let _ = open_workspace_path_interactive(state, window_key, &path, false, tx);
            }
        }
        QuickOpenAction::OpenHeading { path, heading } => {
            open_heading(state, window_key, &path, heading, tx);
        }
        QuickOpenAction::SearchWorkspace(query) => {
            state.show_workspace_search(window_key, Some(query), tx);
        }
    }
}

/// Dispatches an action emitted by [`crate::pdf_viewer::PdfTabState`].
pub(crate) fn dispatch_pdf_action(
    state: &mut WorkbenchState,
    window_key: &str,
    action: PdfAction,
    tx: &mut Tx,
) {
    match action {
        PdfAction::OpenExternalUrl(url) => {
            let _ = tx.open_url(&url);
        }
        PdfAction::ShowWarning(msg) => state.toast_warning(window_key, msg, tx),
        PdfAction::CopyText(content) => tx.copy(content),
        PdfAction::InsertPageLink { path, page } => {
            let mut inserted = false;
            if let Some(active_id) = state.active_doc_id(window_key)
                && let Some(from) = state.workspace.document_path(active_id).cloned()
                && from.is_markdown()
                && let Some(link) =
                    pica_workbench::links::relative_pdf_link(&from, &path, page, path.file_name())
            {
                state.route(window_key, |w| {
                    inserted = w.insert_text(&link);
                });
            }
            if inserted {
                state.toast_info(
                    window_key,
                    crate::i18n::tr_fmt!("shell.pdf_link_inserted", page => page),
                    tx,
                );
            } else {
                state.toast_warning(window_key, crate::i18n::tr("shell.pdf_link_no_note"), tx);
            }
        }
        PdfAction::JumpedToPage(_) => mark_session_dirty(state, window_key),
        PdfAction::RetryLoad => {}
    }
}

/// Dispatches an action emitted by [`crate::resource_viewer::ResourceTabState`].
pub(crate) fn dispatch_resource_action(
    state: &mut WorkbenchState,
    window_key: &str,
    action: ResourceAction,
    tx: &mut Tx,
) {
    match action {
        ResourceAction::BrowseImage(path) => {
            let _ = open_workspace_path(state, window_key, path.as_str(), false, tx);
        }
        ResourceAction::ReopenAsText(path) => {
            if let Err(err) = source_text::accept_classification(state, window_key, &path, tx) {
                state.toast_error(window_key, err.to_string(), tx);
            }
        }
        ResourceAction::OpenExternally(abs) => {
            let _ = tx.open_path(&abs);
        }
        ResourceAction::RevealInFileManager(abs) => {
            let _ = tx.reveal_path(&abs);
        }
        ResourceAction::Retry => {}
    }
}
