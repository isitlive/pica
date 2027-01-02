//! Workspace navigation rail and overlay.

use super::*;

/// Renders the collapsible left Sidebar hosting the active [`SidebarTab`].
pub(crate) fn sidebar_view(
    _state: &WorkbenchState,
    window_view: &WindowView<'_>,
    cx: &mut Cx<WorkbenchState>,
    window_key: &str,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) -> El {
    let window = window_view.window;
    let open = sidebar_visible(window);
    let disclosure = theme.kit().motion.disclosure;
    let max_width = super::width::sidebar_limit(window);
    let width = window
        .sub
        .sidebar_width
        .clamp(pica_settings::SIDEBAR_WIDTH_MIN, max_width);
    let mut slot = row()
        .key("navigation-column-slot")
        .w(if open { width } else { 0.0 })
        .max_w(max_width)
        .shrink_by(0.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .clip_soft(0.0)
        .frame_motion(disclosure);
    if !open {
        return slot.child(
            el().key("navigation-column-collapsed")
                .size(0.0, 0.0)
                .a11y_hidden()
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT),
        );
    }
    slot = slot.live_width(&window.sidebar_width_live);
    let applied = window.settings_panel.applied_settings();

    let wk = WinKey::new(window_key);
    let body = match window.sub.sidebar_tab {
        SidebarTab::Files => {
            let gallery_active_folder = (!is_primary_overlay_open(window)
                && effective_surface(window) == ActiveSurface::FolderBrowser
                && window.sub.folder_browser.mode == crate::folders::FolderViewMode::Gallery)
                .then(|| window.sub.folder_browser.folder.clone());
            let feishu_linked_paths = window.sub.feishu.linked_paths();
            let panel_memo_sig = window.sub.files_panel.view_memo_signature().map(|panel_h| {
                use std::hash::{Hash as _, Hasher as _};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                window_key.hash(&mut h);
                _state.app.locale.epoch().hash(&mut h);
                theme.cache_signature().hash(&mut h);
                panel_h.hash(&mut h);
                for id in [
                    pica_workbench::plugins::ids::BACKUP_SYNC,
                    pica_workbench::plugins::ids::GITHUB,
                    pica_workbench::plugins::ids::SITE_PUBLISHING,
                    pica_workbench::plugins::ids::FEISHU,
                ] {
                    applied.plugins.enabled(id).hash(&mut h);
                }
                std::mem::discriminant(&applied.files.open_gesture).hash(&mut h);
                gallery_active_folder.hash(&mut h);
                feishu_linked_paths.len().hash(&mut h);
                let mut fl_acc = 0u64;
                for p in &feishu_linked_paths {
                    let mut ph = std::collections::hash_map::DefaultHasher::new();
                    p.hash(&mut ph);
                    fl_acc = fl_acc.wrapping_add(ph.finish());
                }
                fl_acc.hash(&mut h);
                h.finish()
            });
            let files_cfg = FilesViewConfig {
                theme,
                plugins: applied.plugins.clone(),
                open_gesture: applied.files.open_gesture,
                gallery_active_folder,
                feishu_linked_paths,
            };
            let build_files = |overlays: &mut Vec<El>| {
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
                    .transition(rune::Transition::none())
                    .mount_whole()
                    .motion_intent(rune::MotionIntent::CUT)
                    .w_full()
                    .h_full()
                    .min_h(0.0)
                    .child(files_el)
            };
            if let Some(sig) = panel_memo_sig {
                rune::region_with(format!("sidebar-files-region-{window_key}"), sig, || {
                    let mut empty_overlays = Vec::new();
                    build_files(&mut empty_overlays)
                })
            } else {
                build_files(overlays)
            }
        }
        SidebarTab::Search => knowledge::view(window_view, cx, &wk, theme)
            .transition(rune::Transition::none())
            .mount_whole()
            .motion_intent(rune::MotionIntent::CUT),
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

    let card = col()
        .key("navigation-column-card")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .radius(super::width::FRAME_RADIUS)
        .clip_rounded(super::width::FRAME_RADIUS)
        .fill(theme.paper)
        .border(1.0, theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 }))
        .child(body);

    let panel = row()
        .key("navigation-column")
        .w(width)
        .live_width(&window.sidebar_width_live)
        .max_w(max_width)
        .h_full()
        .min_h(0.0)
        .pl(2.0)
        .pb(super::width::BOTTOM_INSET)
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .fill(theme.canvas)
        .transition(rune::Transition::opacity().springs(rune::SpringPair::new(
            rune::Spring::new(0.18, 0.0),
            rune::Spring::new(0.22, 0.0),
        )))
        .child(card)
        .child(resize_handle);
    slot.child(panel)
}

/// Renders the lightweight resizable Quick Note Inbox sidebar column without
/// mounting full Workspace chrome or mutating Workbench layout preferences.
pub(crate) fn inbox_sidebar_view(
    window_view: &WindowView<'_>,
    window_key: &str,
    theme: WorkbenchTheme,
) -> El {
    let window = window_view.window;
    let open = !window.syntax_studio.is_open() && !window.sub.inbox_sidebar_collapsed;
    let disclosure = theme.kit().motion.disclosure;
    let width = window.sub.inbox_sidebar_width.clamp(
        crate::inbox_panel::INBOX_SIDEBAR_MIN_W,
        crate::inbox_panel::INBOX_SIDEBAR_MAX_W,
    );
    let mut slot = row()
        .key("inbox-navigation-column-slot")
        .w(if open { width } else { 0.0 })
        .shrink_by(0.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .clip_soft(0.0)
        .frame_motion(disclosure);
    if !open {
        return slot.child(
            el().key("inbox-sidebar-collapsed")
                .size(0.0, 0.0)
                .a11y_hidden()
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT),
        );
    }
    slot = slot.live_width(&window.inbox_width_live);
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

    let card = col()
        .key("inbox-navigation-card")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .radius(super::width::FRAME_RADIUS)
        .clip_rounded(super::width::FRAME_RADIUS)
        .fill(theme.paper)
        .border(1.0, theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 }))
        .child(body);

    let panel = row()
        .key("inbox-navigation-column")
        .w(width)
        .live_width(&window.inbox_width_live)
        .h_full()
        .min_h(0.0)
        .pl(super::width::SHELL_INSET)
        .pb(super::width::BOTTOM_INSET)
        .pin(None, Some(0.0), Some(0.0), Some(0.0))
        .fill(theme.canvas)
        .transition(rune::Transition::opacity().springs(rune::SpringPair::new(
            rune::Spring::new(0.18, 0.0),
            rune::Spring::new(0.22, 0.0),
        )))
        .child(card)
        .child(resize_handle);
    slot.child(panel)
}
