//! Workspace navigation rail and overlay.

use super::*;

/// Renders the collapsible left Sidebar hosting the active [`SidebarTab`].
pub(crate) fn sidebar_view(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    cx: &mut Cx<WorkbenchState>,
    window_key: &str,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) -> El {
    let window = window_view.window;
    if !sidebar_visible(window) {
        return el().key("navigation-column-collapsed");
    }
    let applied = window.settings_panel.applied_settings();
    let max_width = super::width::sidebar_limit(window);
    let width = window
        .sub
        .sidebar_width
        .clamp(pica_settings::SIDEBAR_WIDTH_MIN, max_width);

    let effective_tab = if window.search_open {
        SidebarTab::Search
    } else {
        window.sub.sidebar_tab
    };

    let wk = WinKey::new(window_key);
    let body = match effective_tab {
        SidebarTab::Files => {
            let pinned_notes = window
                .sub
                .session_persistence
                .pinned_notes(state.workspace.root())
                .to_vec();
            let recent_notes: Vec<(String, String)> = window
                .sub
                .empty_stage_recent_notes
                .iter()
                .map(|n| (n.rel_path.clone(), n.title.clone()))
                .collect();
            let gallery_active_folder = (effective_surface(window) == ActiveSurface::FolderBrowser
                && window.sub.folder_browser.mode == crate::folders::FolderViewMode::Gallery)
                .then(|| window.sub.folder_browser.folder.clone());
            let files_cfg = FilesViewConfig {
                theme,
                plugins: applied.plugins.clone(),
                open_gesture: applied.files.open_gesture,
                pinned_notes,
                recent_notes,
                gallery_active_folder,
            };
            let k_read = wk.clone();
            let k_edit = wk.clone();
            let files_el = crate::files_panel::view::<WorkbenchState>(
                &window.sub.files_panel,
                files_cfg,
                overlays,
                move |s| s.windows.get(k_read.as_str()).map(|w| &w.sub.files_panel),
                move |s| {
                    let panel = &mut s
                        .windows
                        .get_mut(k_edit.as_str())
                        .unwrap_or_else(|| unreachable!("window exists"))
                        .sub
                        .files_panel;
                    (panel, &mut s.workspace)
                },
                wk.on_action_tx(dispatch_files_action),
            );
            // Dedicated full-height Files panel — Outline lives cleanly in its own
            // resizable right-side Inspector rail.
            col()
                .key("navigation-section")
                .w_full()
                .h_full()
                .min_h(0.0)
                .child(files_el)
        }
        SidebarTab::Search => knowledge::view(window_view, cx, &wk, theme),
        SidebarTab::Publish => window.sub.publish_sidebar.view::<WorkbenchState, _>(
            theme,
            overlays,
            wk.lens(|w| &mut w.sub.publish_sidebar),
        ),
    };

    let k_read = wk.clone();
    let k_live = wk.clone();
    let k_commit = wk.clone();
    let resize_handle = crate::ui_kit::resize_handle::<WorkbenchState>(
        "sidebar-resize-handle",
        "Resize sidebar",
        pica_settings::SIDEBAR_WIDTH_MIN,
        max_width,
        pica_settings::SIDEBAR_WIDTH_DEFAULT,
        1.0,
        theme,
        move |s| s.with_window(&k_read, |w| w.sub.sidebar_width),
        move |s, next| {
            s.with_window_mut(&k_live, |w| {
                if (w.sidebar_width_live.get() - next).abs() > 0.01 {
                    w.sidebar_width_live.set(next);
                }
            });
        },
        move |s, final_w| {
            s.with_window_mut(&k_commit, |w| {
                w.sub.sidebar_width = final_w;
                w.sidebar_width_live.set(final_w);
                w.settings_panel
                    .persist_layout(final_w, w.sub.sidebar_collapsed);
            });
        },
    );

    row()
        .key("navigation-column")
        .w(width)
        .live_width(&window.sidebar_width_live)
        .max_w(max_width)
        .shrink_by(0.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .clip_rounded(0.0)
        .motion(rune::Spring::NONE)
        .fill(theme.canvas)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .clip_rounded(0.0)
                .child(body),
        )
        .child(resize_handle)
}

/// Renders the lightweight resizable Quick Note Inbox sidebar column without
/// mounting full Workspace chrome or mutating Workbench layout preferences.
pub(crate) fn inbox_sidebar_view(
    window_view: &WindowView<'_>,
    window_key: &str,
    theme: WorkbenchTheme,
) -> El {
    let window = window_view.window;
    if window.syntax_studio.is_open() || window.sub.inbox_sidebar_collapsed {
        return el().key("inbox-sidebar-collapsed");
    }
    let width = window.sub.inbox_sidebar_width.clamp(
        crate::inbox_panel::INBOX_SIDEBAR_MIN_W,
        crate::inbox_panel::INBOX_SIDEBAR_MAX_W,
    );
    let active = window.active_document_id().and_then(|id| {
        let path = window_view.workspace.document_path(id)?;
        (window.sub.inbox_panel.active_rel() == Some(path.as_str()))
            .then_some((id, window_view.workspace.document(id)?))
    });
    let wk = WinKey::new(window_key);
    let k_panel = wk.clone();
    let body = crate::inbox_panel::view::<WorkbenchState>(
        &window.sub.inbox_panel,
        active,
        theme,
        move |s| s.windows.get(k_panel.as_str()).map(|w| &w.sub.inbox_panel),
        wk.on_action_tx(dispatch_inbox_action),
    );

    let k_read = wk.clone();
    let k_live = wk.clone();
    let k_commit = wk.clone();
    let resize_handle = crate::ui_kit::resize_handle::<WorkbenchState>(
        "inbox-resize-handle",
        "Resize inbox sidebar",
        crate::inbox_panel::INBOX_SIDEBAR_MIN_W,
        crate::inbox_panel::INBOX_SIDEBAR_MAX_W,
        crate::inbox_panel::INBOX_SIDEBAR_DEFAULT_W,
        1.0,
        theme,
        move |s| s.with_window(&k_read, |w| w.sub.inbox_sidebar_width),
        move |s, next| {
            s.with_window_mut(&k_live, |w| {
                if (w.inbox_width_live.get() - next).abs() > 0.01 {
                    w.inbox_width_live.set(next);
                }
            });
        },
        move |s, final_w| {
            s.with_window_mut(&k_commit, |w| {
                w.sub.inbox_sidebar_width = final_w;
                w.inbox_width_live.set(final_w);
            });
        },
    );

    row()
        .key("inbox-navigation-column")
        .w(width)
        .live_width(&window.inbox_width_live)
        .shrink_by(0.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .clip_rounded(0.0)
        .motion(rune::Spring::NONE)
        .fill(theme.canvas)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .min_h(0.0)
                .clip_rounded(0.0)
                .child(body),
        )
        .child(resize_handle)
}
