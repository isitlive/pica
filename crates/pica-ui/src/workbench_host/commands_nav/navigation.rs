//! Workspace path routing, surface switching, Back/Forward history, and caret popovers.

use pica_buffer::TextSource as _;
use pica_settings::RecentKind;
use pica_workspace::WorkspacePath;
use rune::Tx;

use crate::dock::{NavPlace, PaneTab};
use crate::folders::FolderViewMode;
use crate::resource_viewer::ResourceTabState;
use crate::state::{WindowHost as _, WorkbenchError, WorkbenchState};
use crate::workbench_host::{
    ActiveSurface, CodeLanguagePopover, SidebarTab, capture_outgoing_doc_scroll,
    mark_session_dirty, preview, source_text,
};

/// Smart workspace path router: opens directories in Folder Browser, Markdown
/// in the editor, PDFs in `PdfTabState`, and media/other files in `ResourceTabState`.
pub(crate) fn open_workspace_path(
    state: &mut WorkbenchState,
    window_key: &str,
    relative: &str,
    preview_mode: bool,
    tx: &mut Tx,
) -> Result<(), WorkbenchError> {
    open_workspace_path_inner(
        state,
        window_key,
        relative,
        preview_mode,
        false,
        true,
        true,
        tx,
    )
}

/// Interactive variant of [`open_workspace_path`] that loads uncached Markdown files
/// off the main thread (`StagedOpenHost`) when running interactively so `on_press`
/// handlers never block on filesystem reads.
pub(crate) fn open_workspace_path_interactive(
    state: &mut WorkbenchState,
    window_key: &str,
    relative: &str,
    preview_mode: bool,
    tx: &mut Tx,
) -> Result<(), WorkbenchError> {
    let prefer_async = !state.isolated && !rune::is_headless();
    open_workspace_path_inner(
        state,
        window_key,
        relative,
        preview_mode,
        prefer_async,
        true,
        true,
        tx,
    )
}

#[allow(clippy::too_many_arguments)]
pub(in crate::workbench_host) fn open_workspace_path_inner(
    state: &mut WorkbenchState,
    window_key: &str,
    relative: &str,
    preview_mode: bool,
    prefer_async_markdown: bool,
    reuse_existing_pane: bool,
    restore_scroll: bool,
    tx: &mut Tx,
) -> Result<(), WorkbenchError> {
    let resolved = state.workspace.resolve(relative)?;
    if state
        .windows
        .get(window_key)
        .is_some_and(|w| !w.sub.navigating_history)
    {
        record_current_nav_place(state, window_key);
    }
    state.with_window_mut(window_key, |w| {
        w.sub.begin_navigation();
    });
    let abs = state.workspace.absolute(&resolved);
    if abs.is_dir() {
        open_folder_browser_mode(
            state,
            window_key,
            Some(resolved.as_str()),
            None,
            None,
            true,
            tx,
        );
        return Ok(());
    }

    if resolved.is_markdown()
        || state
            .workspace
            .open_documents()
            .any(|(_, path)| path == &resolved)
    {
        return source_text::open_known_text(
            state,
            window_key,
            &resolved,
            preview_mode,
            prefer_async_markdown,
            reuse_existing_pane,
            restore_scroll,
            tx,
        );
    }

    let pdf = resolved.is_pdf();
    let tab = if pdf {
        PaneTab::Pdf(resolved.clone())
    } else {
        PaneTab::Resource(resolved.clone())
    };
    let target_slot = state
        .with_window_ctx(window_key, |ctx| {
            if reuse_existing_pane && let Some(slot) = ctx.window.sub.dock.pane_containing(&tab) {
                ctx.window
                    .focus_dock_slot(ctx.workspace, &mut ctx.app.save_flow, slot, tx);
            }
            ctx.window.sub.dock.active_pane
        })
        .ok_or_else(|| WorkbenchError::Host("unknown window".to_owned()))?;
    if let Some(PaneTab::Document(id)) = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.dock.active_tab())
    {
        capture_outgoing_doc_scroll(state, window_key, target_slot, *id, tx);
    }
    preview::open_tab(state, window_key, target_slot, tab, preview_mode);

    if pdf {
        let root = state.workspace.root().to_path_buf();
        let pdf_budget = state.app.islands.budget.clone();
        let pdf_focus_key = state.with_window_ctx(window_key, |ctx| {
            ctx.window
                .sub
                .open_pdf_in_slot(target_slot, root, resolved.clone(), &pdf_budget);
            ctx.window.settings_panel.set_open(false);
            ctx.transition_surface(ActiveSurface::Pdf(resolved.clone()));
            if !ctx.window.sub.navigating_history {
                ctx.window.sub.dock.history.visit(NavPlace::Pdf {
                    path: resolved.as_str().to_owned(),
                    page: 1,
                });
            }
            ctx.window
                .sub
                .session_persistence
                .record_recent(abs.clone(), RecentKind::File);
            ctx.window.sub.sync_visibility(ctx.workspace);
            ctx.window.sub.pdf_tab(target_slot, &resolved).map_or_else(
                || crate::pdf_viewer::PDF_ROOT_KEY.to_owned(),
                crate::pdf_viewer::PdfTabState::root_key,
            )
        });
        if !preview_mode && let Some(focus_key) = pdf_focus_key {
            tx.focus_when_shown(focus_key, false);
        }
        mark_session_dirty(state, window_key);
        return Ok(());
    }

    // Standalone image, audio, video, or unsupported binary resource.
    let root = state.workspace.root().to_path_buf();
    let ws_cfg = *state.workspace.config();
    let media_enabled = true;
    let res_focus_key = state.with_window_ctx(window_key, |ctx| {
        let waker = ctx.window.sub.waker.clone();
        let tab = ctx
            .window
            .sub
            .resource_tabs
            .entry((target_slot, resolved.clone()))
            .or_insert_with(|| {
                let mut t = ResourceTabState::open_with_waker(
                    root,
                    ws_cfg,
                    resolved.clone(),
                    media_enabled,
                    true,
                    waker,
                );
                t.set_pane_key(Some(target_slot.key()));
                t
            });
        tab.set_pane_key(Some(target_slot.key()));
        tab.set_media_preview_enabled(media_enabled);
        ctx.window.settings_panel.set_open(false);
        ctx.transition_surface(ActiveSurface::Resource(resolved.clone()));
        if !ctx.window.sub.navigating_history {
            ctx.window.sub.dock.history.visit(NavPlace::Resource {
                path: resolved.as_str().to_owned(),
            });
        }
        ctx.window
            .sub
            .session_persistence
            .record_recent(abs, RecentKind::File);
        ctx.window.settings_panel.persist_layout(
            ctx.window.sub.sidebar_width,
            ctx.window.sub.sidebar_collapsed,
        );
        ctx.window.sub.sync_visibility(ctx.workspace);
        format!(
            "{}{}",
            ctx.window.pane_key_prefix(Some(target_slot)),
            crate::resource_viewer::RESOURCE_VIEWER_KEY
        )
    });
    if !preview_mode && let Some(focus_key) = res_focus_key {
        tx.focus_when_shown(focus_key, false);
    }
    mark_session_dirty(state, window_key);
    Ok(())
}

/// Updates the current [`NavPlace`] entry in `dock.history` with the live caret
/// offset / PDF page / Folder Browser place before navigating away so
/// Back/Forward restores exact reading & editing state (#544).
pub(crate) fn record_current_nav_place(state: &mut WorkbenchState, window_key: &str) {
    state.with_window_ctx(window_key, |ctx| {
        let place = match &ctx.window.sub.active_surface {
            ActiveSurface::Document => ctx.window.active_document_id().and_then(|id| {
                let path = ctx.workspace.document_path(id)?.as_str().to_owned();
                let offset = ctx
                    .window
                    .active_pane_id(id)
                    .and_then(|pid| ctx.workspace.document(id)?.pane(pid))
                    .map_or(0, |p| p.selections().primary().head.get());
                Some(NavPlace::Document { path, offset })
            }),
            ActiveSurface::Pdf(path) => {
                let page = ctx
                    .window
                    .sub
                    .pdf_tab(ctx.window.sub.dock.active_pane, path)
                    .map_or(1, crate::pdf_viewer::PdfTabState::current_page);
                Some(NavPlace::Pdf {
                    path: path.as_str().to_owned(),
                    page,
                })
            }
            ActiveSurface::Resource(path) => Some(NavPlace::Resource {
                path: path.as_str().to_owned(),
            }),
            ActiveSurface::FolderBrowser => {
                ctx.window.sub.folder_browser.save_current_place();
                Some(NavPlace::Folder {
                    folder: ctx.window.sub.folder_browser.folder.clone(),
                })
            }
        };
        if let Some(place) = place {
            let matches_current = match (ctx.window.sub.dock.history.current(), &place) {
                (None, _) => true,
                (Some(NavPlace::Document { path: a, .. }), NavPlace::Document { path: b, .. }) => {
                    a == b
                }
                (Some(NavPlace::Pdf { path: a, .. }), NavPlace::Pdf { path: b, .. }) => a == b,
                (Some(NavPlace::Resource { path: a }), NavPlace::Resource { path: b }) => a == b,
                (Some(NavPlace::Folder { folder: a }), NavPlace::Folder { folder: b }) => a == b,
                _ => false,
            };
            if matches_current {
                ctx.window.sub.dock.history.update_current(place);
            }
        }
    });
}

/// Opens the Folder Browser surface at `folder` (`None` = workspace root),
/// optionally forcing a view mode (e.g. explicit Gallery entry, #543),
/// preferring an initial entry selection, syncing visible sidebar scope, and
/// recording/restoring Back/Forward navigation history and scroll (#544).
pub(crate) fn open_folder_browser_mode(
    state: &mut WorkbenchState,
    window_key: &str,
    folder: Option<&str>,
    force_mode: Option<FolderViewMode>,
    select_path: Option<&str>,
    sync_sidebar: bool,
    tx: &mut Tx,
) {
    let target_str = folder.unwrap_or("");
    let navigating_history = state
        .windows
        .get(window_key)
        .is_some_and(|w| w.sub.navigating_history);
    if !navigating_history {
        record_current_nav_place(state, window_key);
    }
    let outgoing_tab = state.windows.get(window_key).and_then(|w| {
        let slot = w
            .sub
            .dock
            .pane_containing(&PaneTab::Folders)
            .unwrap_or(w.sub.dock.active_pane);
        let tab = w.sub.dock.panes.get(&slot)?.active_tab()?.clone();
        (tab != PaneTab::Folders).then_some((slot, tab))
    });
    if let Some((slot, PaneTab::Document(doc_id))) = outgoing_tab {
        capture_outgoing_doc_scroll(state, window_key, slot, doc_id, tx);
    }
    let scroll_restore = state.with_window_ctx(window_key, |ctx| {
        if let Some(ret) = outgoing_tab.clone() {
            ctx.window.sub.gallery_return_tab = Some(ret);
        }
        ctx.window.settings_panel.set_open(false);
        ctx.window.sub.folder_browser.open_folder_with_mode(
            ctx.workspace,
            target_str,
            force_mode,
            select_path,
        );
        let normalized = ctx.window.sub.folder_browser.folder.clone();
        ctx.transition_surface(ActiveSurface::FolderBrowser);
        ctx.window.sub.open_tool(PaneTab::Folders);
        ctx.window.sub.return_origin = None;
        if !ctx.window.sub.navigating_history {
            ctx.window.sub.dock.history.visit(NavPlace::Folder {
                folder: normalized.clone(),
            });
        }
        if sync_sidebar && !ctx.window.sub.sidebar_collapsed {
            let target_ws = (!normalized.is_empty())
                .then(|| ctx.workspace.resolve(&normalized).ok())
                .flatten();
            ctx.window
                .sub
                .files_panel
                .sync_active_folder(target_ws.as_ref(), ctx.workspace);
        }
        ctx.window.settings_panel.persist_layout(
            ctx.window.sub.sidebar_width,
            ctx.window.sub.sidebar_collapsed,
        );
        ctx.window.sub.sync_visibility(ctx.workspace);
        let pending_scroll = ctx.window.sub.folder_browser.take_pending_scroll_restore();
        let reveal_selected = select_path
            .is_some()
            .then(|| {
                ctx.window
                    .sub
                    .folder_browser
                    .selected_path()
                    .map(str::to_owned)
            })
            .flatten();
        (pending_scroll, reveal_selected)
    });
    tx.focus_when_shown(crate::folders::FOLDER_BROWSER_KEY, false);
    if let Some((pending_scroll, reveal_selected)) = scroll_restore {
        if let Some(sel) = reveal_selected {
            tx.scroll_into_view(crate::folders::entry_key(&sel));
        } else if let Some((scroll_key, y)) = pending_scroll {
            tx.scroll_to_instant(scroll_key, 0.0, y);
        }
    }
}

/// Toggles Folder Gallery for `folder`: when Gallery is already active on the
/// exact same folder (matching the sidebar button's highlighted state), closes
/// `PaneTab::Folders` to return cleanly to the previous document/tab and
/// restores focus; otherwise opens Gallery for `folder` (#728).
pub(crate) fn toggle_folder_gallery(
    state: &mut WorkbenchState,
    window_key: &str,
    folder: Option<&str>,
    tx: &mut Tx,
) {
    let target_str = folder.unwrap_or("");
    let active_slot = state.windows.get(window_key).and_then(|w| {
        let is_same_gallery = !crate::workbench_chrome::is_primary_overlay_open(w)
            && crate::workbench_chrome::effective_surface(w) == ActiveSurface::FolderBrowser
            && w.sub.folder_browser.mode == FolderViewMode::Gallery
            && w.sub.folder_browser.folder == target_str;
        is_same_gallery.then(|| {
            w.sub
                .dock
                .pane_containing(&PaneTab::Folders)
                .unwrap_or(w.sub.dock.active_pane)
        })
    });

    if let Some(slot) = active_slot {
        let return_tab = state
            .with_window_mut(window_key, |w| w.sub.gallery_return_tab.take())
            .flatten();
        crate::workbench_host::close_pane_tab_guarded(
            state,
            window_key,
            slot,
            &PaneTab::Folders,
            tx,
        );
        // Restore the exact tab that was active before Gallery opened (rather
        // than whichever neighbor TabStrip happened to pick after closing).
        if let Some((preferred_slot, ret_tab)) = return_tab {
            let restore_doc = state
                .with_window_ctx(window_key, |ctx| {
                    let target_slot = ctx
                        .window
                        .sub
                        .dock
                        .panes
                        .get(&preferred_slot)
                        .is_some_and(|p| p.contains(&ret_tab))
                        .then_some(preferred_slot)
                        .or_else(|| ctx.window.sub.dock.pane_containing(&ret_tab))?;
                    let already_active = ctx.window.sub.dock.active_pane == target_slot
                        && ctx.window.sub.dock.active_tab() == Some(&ret_tab);
                    if already_active {
                        return None;
                    }
                    ctx.window.sub.dock.active_pane = target_slot;
                    if let Some(pane) = ctx.window.sub.dock.panes.get_mut(&target_slot)
                        && let Some(handle) = pane.handle_of(&ret_tab)
                    {
                        pane.strip.activate(handle);
                    }
                    crate::workbench_host::sync_active_surface_from_dock(ctx.window);
                    ctx.window.sub.sync_visibility(ctx.workspace);
                    match ret_tab {
                        PaneTab::Document(id) => Some((target_slot, id)),
                        _ => None,
                    }
                })
                .flatten();
            if let Some((doc_slot, id)) = restore_doc {
                crate::workbench_host::restore_incoming_doc_scroll(
                    state, window_key, doc_slot, id, tx,
                );
            }
        }
        let revealed = state
            .windows
            .get(window_key)
            .and_then(|w| Some((w.sub.dock.active_pane, w.sub.dock.active_tab()?.clone())));
        // If closing the gallery returned straight to the place it was opened
        // from, unwind the gallery entry from history so the document location
        // bar does not show a spurious `← Back` button (#728).
        let revealed_matches_prev = |prev: &NavPlace| match (&revealed, prev) {
            (Some((_, PaneTab::Document(id))), NavPlace::Document { path, .. }) => state
                .workspace
                .document_path(*id)
                .is_some_and(|p| p.as_str() == path),
            (Some((_, PaneTab::Pdf(p))), NavPlace::Pdf { path, .. }) => p.as_str() == path,
            (Some((_, PaneTab::Resource(p))), NavPlace::Resource { path }) => p.as_str() == path,
            _ => false,
        };
        let should_unwind = state.windows.get(window_key).is_some_and(|w| {
            matches!(
                w.sub.dock.history.current(),
                Some(NavPlace::Folder { folder }) if folder == target_str
            ) && w
                .sub
                .dock
                .history
                .previous()
                .is_some_and(revealed_matches_prev)
        });
        if should_unwind {
            state.with_window_mut(window_key, |w| {
                w.sub.dock.history.discard_tail();
            });
        }
        match revealed {
            Some((_, PaneTab::Document(id))) => {
                state.route(window_key, |view| view.activate(id));
                tx.focus(state.active_editor_key(window_key), false);
            }
            Some((active_slot, PaneTab::Pdf(path))) => {
                if let Some(pdf_key) = state
                    .windows
                    .get(window_key)
                    .and_then(|w| w.sub.pdf_tab(active_slot, &path))
                    .map(crate::pdf_viewer::PdfTabState::root_key)
                {
                    tx.focus(pdf_key, false);
                }
            }
            Some((active_slot, PaneTab::Resource(_))) => {
                let res_key = state
                    .windows
                    .get(window_key)
                    .map(|w| {
                        format!(
                            "{}{}",
                            w.pane_key_prefix(Some(active_slot)),
                            crate::resource_viewer::RESOURCE_VIEWER_KEY
                        )
                    })
                    .unwrap_or_else(|| crate::resource_viewer::RESOURCE_VIEWER_KEY.to_owned());
                tx.focus(res_key, false);
            }
            _ => {}
        }
    } else {
        open_folder_browser_mode(
            state,
            window_key,
            folder,
            Some(FolderViewMode::Gallery),
            None,
            false,
            tx,
        );
    }
}

/// Switches the active sidebar tab (expanding sidebar if collapsed).
pub(crate) fn select_sidebar_tab(
    state: &mut WorkbenchState,
    window_key: &str,
    tab: SidebarTab,
    tx: &mut Tx,
) {
    state.with_window_ctx(window_key, |ctx| {
        if ctx.window.sub.sidebar_tab == tab && !ctx.window.sub.sidebar_collapsed {
            ctx.window.sub.sidebar_collapsed = true;
        } else {
            ctx.window.sub.sidebar_tab = tab;
            ctx.window.sub.sidebar_collapsed = false;
        }
        ctx.window.settings_panel.persist_layout(
            ctx.window.sub.sidebar_width,
            ctx.window.sub.sidebar_collapsed,
        );
        ctx.window.sub.sync_visibility(ctx.workspace);
    });
    if tab == SidebarTab::Search
        && state
            .windows
            .get(window_key)
            .is_some_and(crate::state::WindowState::is_search_open)
    {
        tx.focus_when_shown(crate::workspace_search::SEARCH_FIELD_KEY, false);
    }
}

pub(in crate::workbench_host) fn navigate_to_place(
    state: &mut WorkbenchState,
    window_key: &str,
    place: NavPlace,
    tx: &mut Tx,
) {
    state.with_window_mut(window_key, |w| w.sub.navigating_history = true);
    match place {
        NavPlace::Document { path, offset } => {
            let _ = source_text::revisit(state, window_key, &path, offset, tx);
        }
        NavPlace::Pdf { path, page } => {
            if open_workspace_path(state, window_key, &path, false, tx).is_ok()
                && let Ok(rel) = state.workspace.resolve(&path)
            {
                state.with_window_mut(window_key, |window| {
                    if let Some(pdf) = window.sub.pdf_tab_mut(window.sub.dock.active_pane, &rel) {
                        let _ = pdf.jump_to_page_tx(page, tx);
                    }
                });
            }
        }
        NavPlace::Resource { path } => {
            let _ = open_workspace_path(state, window_key, &path, false, tx);
        }
        NavPlace::Folder { folder } => {
            open_folder_browser_mode(state, window_key, Some(&folder), None, None, true, tx);
        }
    }
    state.with_window_mut(window_key, |w| w.sub.navigating_history = false);
}

/// Opens known text, including a recovery target, using staged I/O for
/// large documents. New resource tabs instead reuse their classifier result.
pub(crate) fn open_source_text_path(
    state: &mut WorkbenchState,
    window_key: &str,
    resolved: &WorkspacePath,
    preview_mode: bool,
    tx: &mut Tx,
) -> Result<(), WorkbenchError> {
    state.with_window_mut(window_key, |w| w.sub.begin_navigation());
    source_text::open_known_text(
        state,
        window_key,
        resolved,
        preview_mode,
        !state.isolated && !rune::is_headless(),
        true,
        true,
        tx,
    )
}

/// Locates the innermost fenced code block enclosing the pane's primary caret.
/// Returns `(top_level_block_index, relative_byte_offset, language)`.
pub(crate) fn fenced_code_block_at_caret(
    doc: &pica_editor::DocumentSession,
    pane: &pica_editor::PaneState,
) -> Option<(usize, usize, String)> {
    let head = pane.selections().primary().head;
    let block_index = doc.syntax().top_level_index_at(head)?;
    let block_node = doc.syntax().top_level_block(block_index)?;
    let block_start = block_node.range().start.get();
    let mut cur = block_node;
    let mut fence_node = None;
    loop {
        if cur.kind() == pica_markdown::SyntaxKind::FencedCodeBlock {
            fence_node = Some(cur.clone());
        }
        let next = cur
            .child_nodes()
            .find(|c| c.range().start <= head && head <= c.range().end);
        match next {
            Some(n) => cur = n,
            None => break,
        }
    }
    let fence = fence_node?;
    let rel_offset = fence.range().start.get().saturating_sub(block_start);
    let current_language = fence
        .child_nodes()
        .find(|c| c.kind() == pica_markdown::SyntaxKind::InfoString)
        .map(|ci| {
            let raw = doc.text().slice(ci.range());
            raw.split_whitespace().next().unwrap_or("").to_owned()
        })
        .unwrap_or_default();
    Some((block_index, rel_offset, current_language))
}

/// Opens the anchored code-block language picker for the fenced code block containing
/// the active caret (used by Command Palette `editor.code_block.language`).
pub(crate) fn open_code_lang_popover_at_caret(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut Tx,
) {
    let found = state
        .with_window(window_key, |w| {
            let doc_id = w.pane.tabs().active()?;
            let pid = w.active_pane_id(doc_id)?;
            let doc = state.workspace.document(doc_id)?;
            let pane = doc.pane(pid)?;
            if pane.projection().is_read_only() {
                return None;
            }
            let (block_index, rel_offset, current_language) =
                fenced_code_block_at_caret(doc, pane)?;
            Some((doc_id, block_index, rel_offset, current_language))
        })
        .flatten();
    if let Some((doc_id, block_index, rel_offset, current_language)) = found {
        state.with_window_ctx(window_key, |ctx| {
            ctx.prepare_overlay_mount(ctx.window.sub.code_lang_popover().is_some(), Some(tx));
            ctx.window
                .sub
                .set_popover(super::super::ActivePopover::CodeLang(Box::new(
                    CodeLanguagePopover {
                        doc_id,
                        block_index,
                        rel_offset,
                        anchor_key: crate::view::EDITOR_KEY.to_owned(),
                        current_language,
                        filter: rune::TextEdit::default(),
                    },
                )));
            tx.focus("code-lang-filter-input", false);
        });
    }
}
