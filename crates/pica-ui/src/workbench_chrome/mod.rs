//! Full-parity workbench chrome: cross-platform in-window menubar, Activity Bar,
//! collapsible Sidebar (Files / Outline / Search / Backup & Sync / Publish), all 7 main
//! surfaces, Status Bar (with Task Center + Notification Center), and unified
//! root overlay mounting for `rune_kit::root`.

use std::rc::Rc;

use pica_buffer::TextSource as _;
use pica_workbench::actions::ActionTarget;
use pica_workbench::plugins::ids as plugin_ids;
use pica_workspace::DocumentId;
use rune::{Color, Cursor, Cx, El, Icon, Tx, col, el, icon, row, spacer, text};
use rune_kit::{Button, ButtonVariant, glyphs};

use crate::document_location::{DocumentSaveState, LocationBarMode, LocationBarProps};
use crate::export_panel::ExportPanelActions;
use crate::files_panel::FilesViewConfig;
use crate::i18n::tr;
use crate::site_export::SiteExportActions;
use crate::site_visibility::SiteVisibilityActions;
use crate::state::{WinKey, WindowHost as _, WindowView, WorkbenchRead, WorkbenchState};
use crate::status_chrome::{
    ActiveTargetStatus, PdfStatusInfo, PdfZoomDisplay, StatusBarProps,
    status_bar_view_with_doc_tools,
};
use crate::theme::WorkbenchTheme;
use crate::ui_kit::{button_base, icon_button_tx, labeled_input};
use crate::workbench_host::{
    ActiveSurface, SidebarTab, dispatch_comparison_resolution, dispatch_feishu_action,
    dispatch_files_action, dispatch_folder_action, dispatch_inbox_action, dispatch_location_action,
    dispatch_pdf_action, dispatch_quick_open_action, dispatch_resource_action,
    dispatch_result_action, dispatch_status_action, format_active_document_with_feedback,
    select_sidebar_tab,
};

pub(crate) mod actions;
pub(crate) mod agent;
mod bottom_dock;
mod bottom_dock_review;
mod dock_view;
mod knowledge;
mod menubar;
mod modals;
mod overlays;
mod tab_deck;

pub(crate) use self::{
    bottom_dock::bottom_dock_view,
    dock_view::*,
    menubar::menubar_section,
    modals::*,
    overlays::*,
    tab_deck::{tab_deck_trigger_button, tab_deck_view},
};

pub(crate) const ACTIVITY_BAR_WIDTH: f32 = 48.0;
pub(crate) const ACTIVITY_FILES_KEY: &str = "activity-files";
pub(crate) const ACTIVITY_SEARCH_KEY: &str = "activity-search";
pub(crate) const ACTIVITY_FOCUS_KEY: &str = "activity-focus";
pub(crate) const ACTIVITY_SETTINGS_KEY: &str = "activity-settings";

static ICON_FILES: Icon = Icon {
    name: "pica-act-files",
    view: 20.0,
    body: r#"<path d="M2.5 5.2C2.5 4.26 3.26 3.5 4.2 3.5H8.0L9.8 5.5H15.8C16.74 5.5 17.5 6.26 17.5 7.2V14.8C17.5 15.74 16.74 16.5 15.8 16.5H4.2C3.26 16.5 2.5 15.74 2.5 14.8V5.2Z" stroke="currentColor" stroke-width="1.55" stroke-linejoin="round" fill="none"/>"#,
};
pub(crate) static ICON_SEARCH: Icon = Icon {
    name: "pica-act-search",
    view: 20.0,
    body: r#"<circle cx="8.9" cy="8.9" r="5.4" stroke="currentColor" stroke-width="1.6" fill="none"/><path d="M12.9 12.9L17.2 17.2" stroke="currentColor" stroke-width="1.65" stroke-linecap="round"/>"#,
};
static ICON_COMMANDS: Icon = Icon {
    name: "pica-act-commands",
    view: 20.0,
    body: r#"<path d="M3.6 5.6L8.4 10.0L3.6 14.4M10.2 14.4H16.4" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};
static ICON_FOCUS: Icon = Icon {
    name: "pica-act-focus",
    view: 20.0,
    body: concat!(
        r#"<path d="M3.0 7.2V4.6C3.0 3.72 3.72 3.0 4.6 3.0H7.2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        r#"<path d="M12.8 3.0H15.4C16.28 3.0 17.0 3.72 17.0 4.6V7.2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        r#"<path d="M17.0 12.8V15.4C17.0 16.28 16.28 17.0 15.4 17.0H12.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        r#"<path d="M7.2 17.0H4.6C3.72 17.0 3.0 16.28 3.0 15.4V12.8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
        r#"<circle cx="10.0" cy="10.0" r="2.3" stroke="currentColor" stroke-width="1.55" fill="none"/>"#,
    ),
};
pub(crate) static ICON_SETTINGS: Icon = Icon {
    name: "pica-act-settings",
    view: 20.0,
    body: r#"<circle cx="10" cy="10" r="2.75" stroke="currentColor" stroke-width="1.55" fill="none"/><path d="M8.6 2.5H11.4L11.9 4.5C12.5 4.75 13.1 5.1 13.6 5.55L15.6 4.9L17.0 7.35L15.5 8.65C15.6 9.1 15.65 9.55 15.65 10.0C15.65 10.45 15.6 10.9 15.5 11.35L17.0 12.65L15.6 15.1L13.6 14.45C13.1 14.9 12.5 15.25 11.9 15.5L11.4 17.5H8.6L8.1 15.5C7.5 15.25 6.9 14.9 6.4 14.45L4.4 15.1L3.0 12.65L4.5 11.35C4.4 10.9 4.35 10.45 4.35 10.0C4.35 9.55 4.4 9.1 4.5 8.65L3.0 7.35L4.4 4.9L6.4 5.55C6.9 5.1 7.5 4.75 8.1 4.5L8.6 2.5Z" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round" fill="none"/>"#,
};

/// Computes the current [`ActionTarget`] for menu & command palette gating.
pub(crate) fn active_action_target(state: &WorkbenchState, window_key: &str) -> ActionTarget {
    let Some(window) = state.windows.get(window_key) else {
        return ActionTarget::NoDocument;
    };
    if window.settings_panel.is_open() || window.syntax_studio.is_open() {
        return ActionTarget::Settings;
    }
    match &window.sub.active_surface {
        ActiveSurface::Pdf(_) => ActionTarget::Pdf,
        ActiveSurface::Resource(path) => ActionTarget::Resource(path.clone()),
        ActiveSurface::Document => window
            .pane
            .tabs()
            .active()
            .and_then(|document| {
                let path = state.workspace.document_path(document)?;
                let revision = state.workspace.document(document)?.revision();
                if path.is_markdown() {
                    Some(ActionTarget::OpenMarkdown { document, revision })
                } else {
                    Some(ActionTarget::SourceText { document, revision })
                }
            })
            .unwrap_or(ActionTarget::NoDocument),
        _ => ActionTarget::NoDocument,
    }
}

/// Renders the left vertical Activity Bar strictly for workspace-level navigation
/// (Files, Search, Publish) plus account & settings at the bottom.
///
/// Outline lives uniquely in the right inspector rail (with its titlebar toggle),
/// and Problems / Agent Review live uniquely in the bottom status bar so no control
/// or status counter is duplicated across the workbench.
pub(crate) fn activity_bar_view(
    state: &WorkbenchState,
    window_key: &str,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) -> El {
    let Some(window) = state.windows.get(window_key) else {
        return el();
    };
    let plugins = &window.settings_panel.applied_settings().plugins;
    let collapsed = !sidebar_visible(window);
    let active_tab = window.sub.sidebar_tab;
    let settings_open = window.settings_panel.is_open();
    let palette_open = window.palette.is_open();
    let focus_active = actions::focused(window);
    let can_focus = window.active_document_id().is_some();
    let cmd_shortcut = state
        .app
        .keybindings
        .borrow()
        .label(pica_workbench::actions::SHOW_COMMAND_PALETTE_ID);

    let wk = WinKey::new(window_key);
    let top_sig = (
        state.app.locale.epoch(),
        theme.cache_signature(),
        collapsed,
        active_tab,
        window.is_search_open(),
        palette_open,
        cmd_shortcut.clone(),
        focus_active,
        can_focus,
        window_key,
    );
    let top = rune::region_with(format!("activity-bar-top-{window_key}"), top_sig, || {
        let mut top = col().w_full().items_center().gap(6.0).pt(8.0);

        top = top.child(activity_btn(
            ACTIVITY_FILES_KEY,
            &ICON_FILES,
            tr("panels.files"),
            !collapsed && active_tab == SidebarTab::Files,
            true,
            theme,
            &wk,
            |s, key, tx| toggle_or_select_sidebar(s, key, SidebarTab::Files, tx),
        ));
        top = top.child(activity_btn(
            ACTIVITY_SEARCH_KEY,
            &ICON_SEARCH,
            tr("panels.search"),
            !collapsed && active_tab == SidebarTab::Search,
            true,
            theme,
            &wk,
            |s, key, tx| toggle_or_select_sidebar(s, key, SidebarTab::Search, tx),
        ));
        let cmd_tip = match cmd_shortcut.as_deref() {
            Some(sc) => format!("{}  {sc}", tr("menu.command_palette")),
            None => tr("menu.command_palette"),
        };
        top = top.child(activity_btn(
            crate::window::COMMANDS_KEY,
            &ICON_COMMANDS,
            cmd_tip,
            palette_open,
            true,
            theme,
            &wk,
            crate::window::open_command_palette,
        ));
        top = top.child(
            el().w(20.0)
                .h(1.0)
                .my(2.0)
                .fill(theme.rule.alpha(0.65))
                .a11y_hidden(),
        );
        top = top.child(activity_btn(
            ACTIVITY_FOCUS_KEY,
            &ICON_FOCUS,
            tr("menu.focus_writing"),
            focus_active,
            can_focus,
            theme,
            &wk,
            |s, key, tx| {
                let is_settings = s
                    .with_window(key, |w| w.settings_panel.is_open())
                    .unwrap_or(false);
                if is_settings {
                    crate::settings_host::close_settings(s, key, tx);
                }
                s.with_window_mut(key, |w| {
                    if !matches!(w.sub.active_surface, ActiveSurface::Document) {
                        w.sub.active_surface = ActiveSurface::Document;
                    }
                });
                crate::workbench_host::dispatch_command_effect(
                    s,
                    key,
                    crate::commands::CommandEffect::FocusWriting,
                    tx,
                );
            },
        ));
        top
    });

    let mut bottom = col().w_full().items_center().gap(6.0).pb(10.0);
    if plugins.enabled(plugin_ids::GITHUB) {
        let owns_gh = state
            .app
            .github
            .owns_window(window_key, |k| state.windows.contains_key(k));
        let mut suppressed_ov = Vec::new();
        let gh_overlays =
            if crate::ui_layers::resolve_active_modal(state, window, window_key).is_some() {
                &mut suppressed_ov
            } else {
                overlays
            };
        bottom = bottom.child(state.app.github.activity_button_view_for_window(
            Some(owns_gh),
            theme,
            gh_overlays,
            |s: &mut WorkbenchState| &mut s.app.github,
        ));
    }
    bottom = bottom.child(activity_btn(
        ACTIVITY_SETTINGS_KEY,
        &ICON_SETTINGS,
        tr("settings.title"),
        settings_open,
        true,
        theme,
        &wk,
        |s, key, tx| {
            let currently_open = s
                .with_window(key, |w| w.settings_panel.is_open())
                .unwrap_or(false);
            if currently_open {
                crate::settings_host::close_settings(s, key, tx);
            } else {
                crate::workbench_host::dispatch_command_effect(
                    s,
                    key,
                    crate::commands::CommandEffect::Settings,
                    tx,
                );
            }
        },
    ));

    col()
        .key("activity-bar")
        .role("toolbar")
        .label(crate::i18n::tr("a11y.navigation"))
        .w(ACTIVITY_BAR_WIDTH)
        .h_full()
        .fill(theme.canvas)
        .child(top)
        .child(spacer())
        .child(bottom)
}

fn toggle_or_select_sidebar(
    state: &mut WorkbenchState,
    window_key: &str,
    tab: SidebarTab,
    tx: &mut Tx,
) {
    let should_collapse = state
        .windows
        .get(window_key)
        .is_some_and(|w| !w.sub.sidebar_collapsed && w.sub.sidebar_tab == tab);
    if should_collapse {
        if let Some(w) = state.windows.get_mut(window_key) {
            w.sub.sidebar_collapsed = true;
            w.settings_panel
                .persist_layout(w.sub.sidebar_width, w.sub.sidebar_collapsed);
            w.sub.sync_visibility(&mut state.workspace);
        }
    } else {
        select_sidebar_tab(state, window_key, tab, tx);
    }
}

#[allow(clippy::too_many_arguments)]
fn activity_btn(
    key: &'static str,
    glyph: &'static Icon,
    label: String,
    active: bool,
    enabled: bool,
    theme: WorkbenchTheme,
    wk: &WinKey,
    on_press: impl Fn(&mut WorkbenchState, &str, &mut Tx) + Clone + 'static,
) -> El {
    let icon_color = if !enabled {
        theme.muted.alpha(0.38)
    } else if active {
        theme.ink
    } else {
        theme.muted.alpha(0.9)
    };
    let mut btn = button_base(key, label.clone(), theme)
        .help(label)
        .checked(active)
        .size(36.0, 36.0)
        .center()
        .radius(8.0)
        .fill(if active {
            theme.active_tab
        } else {
            Color::TRANSPARENT
        })
        .child(icon(glyph, 21.0).color(icon_color));
    if enabled {
        btn = btn.on_press(wk.on_tx(on_press));
    } else {
        btn = btn.cursor(Cursor::Default).hover(Color::TRANSPARENT);
    }
    row()
        .w_full()
        .h(38.0)
        .items_center()
        .child(
            el().w(2.5)
                .h(18.0)
                .radius(1.25)
                .fill(theme.accent)
                .opacity(if active { 1.0 } else { 0.0 })
                .opacity_motion(rune::Spring::SNAPPY),
        )
        .child(row().grow(1.0).center().child(btn))
        .child(el().w(2.5))
}

mod sidebar;
pub(crate) use sidebar::{inbox_sidebar_view, sidebar_view};

/// Minimum window width at which the right-side Outline inspector rail stays visible.
pub(crate) const OUTLINE_INSPECTOR_MIN_VIEWPORT: f32 = 840.0;
/// Minimum window width at which the right-side Comments inspector rail stays visible.
const COMMENTS_INSPECTOR_MIN_VIEWPORT: f32 = 640.0;
const OUTLINE_INSPECTOR_MIN_W: f32 = 176.0;
const OUTLINE_INSPECTOR_MAX_W: f32 = 380.0;
const BOTH_PANELS_MIN_WIDTH: f32 = 1150.;
pub(crate) const OUTLINE_INSPECTOR_DEFAULT_W: f32 = 288.0;

// Leave each extra column room for its tab, view control and note.
fn document_tools_fit(w: &crate::state::WindowState) -> bool {
    let extra = w.sub.dock.columns().saturating_sub(2) as f32;
    w.sub.viewport_width >= OUTLINE_INSPECTOR_MIN_VIEWPORT + extra * 260.
}

fn both_panels_fit(w: &crate::state::WindowState) -> bool {
    let columns = w.sub.dock.columns() as f32;
    let needed =
        w.sub.sidebar_width + ACTIVITY_BAR_WIDTH + OUTLINE_INSPECTOR_MAX_W + columns * 245.;
    w.sub.viewport_width >= BOTH_PANELS_MIN_WIDTH.max(needed)
}

/// Effective width occupied by the right-side inspector slot (`Outline | Comments`).
#[must_use]
pub(crate) fn right_inspector_width(window: &crate::state::WindowState) -> f32 {
    if !outline_inspector_visible(window) {
        return 0.0;
    }
    let max_w = if window.sub.viewport_width < OUTLINE_INSPECTOR_MIN_VIEWPORT {
        (window.sub.viewport_width * 0.36).max(OUTLINE_INSPECTOR_MIN_W)
    } else if !both_panels_fit(window) && window.sub.dock.pane_count() > 1 {
        244.
    } else {
        OUTLINE_INSPECTOR_MAX_W
    };
    window
        .outline_inspector_width
        .clamp(OUTLINE_INSPECTOR_MIN_W, max_w)
}

/// Whether the right-side resizable inspector rail (`Outline | Comments`) is currently visible.
///
/// Yields when the editor or split layout would have insufficient space.
#[must_use]
pub(crate) fn outline_inspector_visible(window: &crate::state::WindowState) -> bool {
    let fits = match window.right_inspector_tab {
        crate::state::RightInspectorTab::Comments => {
            window.sub.viewport_width >= COMMENTS_INSPECTOR_MIN_VIEWPORT
        }
        _ => document_tools_fit(window),
    };
    window.outline_inspector_open
        && !window.is_search_open()
        && !actions::focused(window)
        && (window.sub.sidebar_collapsed || both_panels_fit(window))
        && fits
        && !window.settings_panel.is_open()
        && !window.syntax_studio.is_open()
        && matches!(effective_surface(window), ActiveSurface::Document)
        && window.pane.tabs().active().is_some()
}

mod width;
pub(crate) use width::{
    BOTTOM_DOCK_DEFAULT_H, compact_search, document_stage_frame, effective_bottom_dock_height,
    estimated_pane_width, sidebar_visible,
};
mod inspector;
pub(crate) use inspector::outline_inspector_view;
/// Whether a full-stage overlay (`Settings` or `Syntax Studio`) currently covers the dock.
#[must_use]
pub(crate) fn is_primary_overlay_open(window: &crate::state::WindowState) -> bool {
    window.settings_panel.is_open() || window.syntax_studio.is_open()
}

/// Returns the active dock pane surface. Callers that must treat full-stage
/// overlays (`Settings` / `Syntax Studio`) as non-document check [`is_primary_overlay_open`].
#[must_use]
pub(crate) fn effective_surface(window: &crate::state::WindowState) -> ActiveSurface {
    window.sub.active_surface.clone()
}

/// Only the visible file browser should request the media reminder.
pub(crate) fn can_show_media_reminder(window: &crate::state::WindowState) -> bool {
    sidebar_visible(window)
        && window.sub.sidebar_tab == SidebarTab::Files
        && !window.is_search_open()
        && !window.sub.scattered_media_banner_dismissed
        && !actions::focused(window)
        && !is_primary_overlay_open(window)
        && effective_surface(window) == ActiveSurface::Document
}

/// Renders the bottom status bar combining `status_chrome::status_bar_view` and notice popovers.
pub(crate) fn status_bar_section(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    window_key: &str,
    active: Option<DocumentId>,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) -> El {
    let window = window_view.window;
    let applied = window.settings_panel.applied_settings();
    let plugins = applied.plugins.clone();
    let agent_read_only = applied.mcp.write_mode == pica_settings::McpWriteMode::ReadOnly;
    let surface = effective_surface(window);
    let dirty = active.is_some_and(|id| window_view.document_is_dirty(id).unwrap_or(false));
    let target = match &surface {
        ActiveSurface::Document => active.and_then(|id| {
            let (doc, pane) = window_view.document_and_pane(id)?;
            let primary = pane.selections().primary();
            let caret = primary.head;
            let status = ActiveTargetStatus::from_editor_rope(doc.text(), caret);
            Some(
                match window.sub.doc_word_stats.status(id, doc, primary.range()) {
                    Some(count) => status.with_word_count(count),
                    None => status,
                },
            )
        }),
        ActiveSurface::Pdf(path) => window
            .sub
            .pdf_tab(window.sub.dock.active_pane, path)
            .filter(|pdf| pdf.page_count() > 0)
            .map(|pdf| {
                let zoom = match pdf.zoom() {
                    crate::pdf_viewer::PdfZoomMode::FitWidth => PdfZoomDisplay::FitWidth,
                    crate::pdf_viewer::PdfZoomMode::FitPage => PdfZoomDisplay::FitPage,
                    crate::pdf_viewer::PdfZoomMode::Custom(scale) => {
                        PdfZoomDisplay::Percent((scale * 100.0).round().clamp(10.0, 500.0) as u16)
                    }
                };
                ActiveTargetStatus::Pdf(PdfStatusInfo {
                    page: pdf.current_page(),
                    page_count: pdf.page_count(),
                    zoom,
                })
            }),
        ActiveSurface::Resource(path) => window
            .sub
            .resource_tab(window.sub.dock.active_pane, path)
            .and_then(|r| r.media_kind())
            .map(ActiveTargetStatus::Media),
        _ => None,
    };

    let feishu_status = window.sub.cached_feishu_status;

    let save_kind = active.map(|id| {
        if window.sub.autosave.is_conflicted(id) {
            crate::status_chrome::SaveIndicatorKind::Conflict
        } else if window.sub.has_save_error(id) {
            crate::status_chrome::SaveIndicatorKind::Failed
        } else if state.app.save_flow.is_saving(id) {
            crate::status_chrome::SaveIndicatorKind::Saving
        } else if dirty {
            crate::status_chrome::SaveIndicatorKind::Unsaved
        } else {
            crate::status_chrome::SaveIndicatorKind::Saved
        }
    });
    let saved_elapsed = active.and_then(|id| {
        (save_kind == Some(crate::status_chrome::SaveIndicatorKind::Saved)).then(|| {
            window.sub.last_saved_at(id).map(|saved_at| {
                crate::status_chrome::SavedElapsedBucket::from_elapsed(
                    window.sub.last_clock_secs - saved_at,
                )
            })
        })?
    });
    let active_popover = crate::ui_layers::resolve_active_popover(state, window, window_key);
    let allow_activity_popover =
        active_popover == Some(crate::ui_layers::ActivePopoverLayer::ActivityCenter);
    let allow_agent_popover =
        active_popover == Some(crate::ui_layers::ActivePopoverLayer::AgentCenter);
    let allow_stats_popover =
        active_popover == Some(crate::ui_layers::ActivePopoverLayer::StatsPopover);
    let allow_projection_popover =
        active_popover == Some(crate::ui_layers::ActivePopoverLayer::ProjectionMenu);
    let dock_open = width::bottom_dock_visible(window);
    let activity_expanded = allow_activity_popover
        || (dock_open
            && window.sub.bottom_dock_tab == crate::workbench_host::BottomDockTab::Activity);
    let agent_expanded = allow_agent_popover
        || (dock_open
            && window.sub.bottom_dock_tab == crate::workbench_host::BottomDockTab::AgentReview);
    let props = StatusBarProps {
        viewport_width: window.sub.viewport_width,
        document_save: save_kind,
        saved_elapsed,
        compact_writing: active.is_some_and(|id| crate::view::tab_is_title(window_view, id)),
        plugins,
        problem_count: window.sub.problems.badge_count(),
        review_pending_count: state.unified_review_pending_count(window),
        agent_read_only,
        activity_open: activity_expanded,
        agent_open: agent_expanded,
        feishu_status,
        target,
        input_modality: (surface == ActiveSurface::Document).then(|| window.caret_modality()),
        ime_display: applied.editor.ime_display.clone(),
    };

    let single_pane_doc = !is_primary_overlay_open(window)
        && surface == ActiveSurface::Document
        && window.sub.dock.pane_count() <= 1
        && active.is_some();
    let single_pane_md = single_pane_doc
        .then(|| {
            active.filter(|id| {
                window_view
                    .document_path(*id)
                    .is_some_and(pica_workspace::WorkspacePath::is_markdown)
            })
        })
        .flatten();
    let active_projection = single_pane_md.map(|id| {
        window_view
            .document_and_pane_in_slot(None, id)
            .map(|(_, p, _)| p.projection())
            .or_else(|| window_view.projection())
            .unwrap_or(pica_editor::ProjectionPolicy::RawSource)
    });
    let projection_menu_here = allow_projection_popover
        && single_pane_md.is_some_and(|id| window.sub.projection_menu() == Some((id, None)));
    let bookmark_info = if single_pane_doc
        && let Some(doc_id) = active
        && let Some((doc, pane)) = window_view.document_and_pane(doc_id)
    {
        let bms = crate::workbench_host::resolved_bookmarks_for_doc(window, doc_id, doc);
        let caret_line = doc
            .text()
            .offset_to_point(pane.selections().primary().head)
            .row as usize
            + 1;
        Some((bms.len(), bms.iter().any(|b| b.line == caret_line)))
    } else {
        None
    };

    let wk = WinKey::new(window_key);
    let perf_pill = crate::perf_monitor::perf_hud_pill(&state.app.perf_monitor, theme);
    let status_sig = {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        window_key.hash(&mut h);
        state.app.locale.epoch().hash(&mut h);
        theme.cache_signature().hash(&mut h);
        props.viewport_width.to_bits().hash(&mut h);
        props.document_save.hash(&mut h);
        props.saved_elapsed.hash(&mut h);
        props.compact_writing.hash(&mut h);
        props
            .plugins
            .enabled(pica_workbench::plugins::ids::FEISHU)
            .hash(&mut h);
        props.problem_count.hash(&mut h);
        props.review_pending_count.hash(&mut h);
        props.agent_read_only.hash(&mut h);
        props.activity_open.hash(&mut h);
        props.agent_open.hash(&mut h);
        props.input_modality.hash(&mut h);
        props.ime_display.hash(&mut h);
        single_pane_md.hash(&mut h);
        active_projection.hash(&mut h);
        projection_menu_here.hash(&mut h);
        bookmark_info.hash(&mut h);
        std::mem::discriminant(&props.feishu_status).hash(&mut h);
        if let Some(fs) = props.feishu_status {
            std::mem::discriminant(&fs).hash(&mut h);
        }
        match props.target {
            None => 0u8.hash(&mut h),
            Some(ActiveTargetStatus::Editor {
                position,
                word_count,
            }) => {
                1u8.hash(&mut h);
                position.line.hash(&mut h);
                position.column.hash(&mut h);
                word_count
                    .map(|w| {
                        (
                            w.total.words,
                            w.total.chars_no_ws,
                            w.total.lines,
                            w.total.reading_seconds,
                            w.selected_words,
                        )
                    })
                    .hash(&mut h);
            }
            Some(ActiveTargetStatus::Pdf(info)) => {
                2u8.hash(&mut h);
                info.page.hash(&mut h);
                info.page_count.hash(&mut h);
                std::mem::discriminant(&info.zoom).hash(&mut h);
                if let PdfZoomDisplay::Percent(pct) = info.zoom {
                    pct.hash(&mut h);
                }
            }
            Some(ActiveTargetStatus::Media(kind)) => {
                3u8.hash(&mut h);
                std::mem::discriminant(&kind).hash(&mut h);
            }
        }
        let active_tasks = window.sub.tasks.active();
        active_tasks.len().hash(&mut h);
        if let Some(first) = active_tasks.first() {
            first.title.hash(&mut h);
        }
        if let Some(last) = active_tasks.last() {
            last.title.hash(&mut h);
            crate::status_chrome::task_activity_summary(last).hash(&mut h);
            std::mem::discriminant(&last.phase).hash(&mut h);
        }
        window.sub.tasks.unread_count().hash(&mut h);
        window.sub.tasks.attention_task_count().hash(&mut h);
        window.sub.tasks.has_failed_task().hash(&mut h);
        window.sub.tasks.attention().hash(&mut h);
        window.sub.notifications.len().hash(&mut h);
        if let Some(n) = window.sub.notifications.prominent() {
            std::mem::discriminant(&n.severity()).hash(&mut h);
            n.summary().hash(&mut h);
        }
        h.finish()
    };
    let bar_region = rune::region_with(
        format!("workbench-status-bar-region-{window_key}"),
        status_sig,
        || {
            let mut empty_ov = Vec::new();
            let doc_tools = if single_pane_md.is_some() || bookmark_info.is_some() {
                let mut tools = row()
                    .key("status-bar-doc-tools")
                    .items_center()
                    .gap(4.0)
                    .shrink_by(0.0)
                    .frame_motion(rune::Anim::INSTANT)
                    .transition(rune::Transition::none())
                    .motion_intent(rune::MotionIntent::CUT);
                if let Some(md_id) = single_pane_md {
                    let (_, mode_trigger) = crate::view::projection_trigger_for_status_bar(
                        window_key,
                        window_view,
                        md_id,
                        theme,
                    );
                    tools = tools.child(mode_trigger);
                }
                if let Some((bm_count, bm_on_line)) = bookmark_info {
                    let wk_bm = wk.clone();
                    tools = tools.child(
                        crate::bookmarks::view::bookmarks_trigger_button(
                            "location-bookmarks-btn".to_owned(),
                            bm_count,
                            bm_on_line,
                            theme,
                            move |s: &mut WorkbenchState, _tx: &mut Tx| {
                                crate::workbench_host::toggle_bookmarks_popover(
                                    s,
                                    wk_bm.as_str(),
                                    Some("location-bookmarks-btn"),
                                );
                            },
                        )
                        .h(20.0)
                        .frame_motion(rune::Anim::INSTANT),
                    );
                }
                Some(tools)
            } else {
                None
            };
            el().w_full()
                .child(status_bar_view_with_doc_tools::<WorkbenchState>(
                    &props,
                    &window.sub.tasks,
                    &window.sub.notifications,
                    doc_tools,
                    theme,
                    &mut empty_ov,
                    wk.on_action_tx(dispatch_status_action),
                ))
        },
    );
    if projection_menu_here && let Some(md_id) = single_pane_md {
        crate::view::mount_projection_menu_overlay(window_key, window_view, md_id, theme, overlays);
    }
    if allow_activity_popover {
        crate::status_chrome::mount_activity_center_popover::<WorkbenchState>(
            &window.sub.tasks,
            &window.sub.notifications,
            theme,
            overlays,
            wk.on_action_tx(dispatch_status_action),
        );
    }
    if allow_stats_popover {
        let active_doc_name = active
            .and_then(|id| window_view.document_path(id))
            .map(|p| p.file_name().to_owned());
        let active_doc_stats = active.and_then(|id| {
            let doc = window_view.workspace.document(id)?;
            window.sub.doc_word_stats.peek(id, doc)
        });
        let snap = state.app.usage_tracker.snapshot(
            window.sub.workspace_stats.latest().cloned(),
            window.sub.workspace_stats.is_scanning(),
            window.sub.workspace_stats.is_gc_running(),
            window.sub.workspace_stats.is_collect_running(),
            window.sub.workspace_stats.is_empty_clean_running(),
            window.sub.workspace_stats.collect_progress().cloned(),
            window.settings_panel.media_collect_keep_originals(),
            active_doc_name,
            active_doc_stats,
        );
        let k_close = wk.clone();
        let k_esc = wk.clone();
        overlays.push(crate::ui_kit::status_bar_popover_scrim(
            "stats-popover-scrim",
            move |s: &mut WorkbenchState, tx| {
                s.with_window_mut(&k_close, |w| {
                    w.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                });
            },
        ));
        let k_manage = wk.clone();
        overlays.push(crate::usage_stats::stats_popover_view(
            &snap,
            window.sub.session_mode.is_workspace(),
            crate::status_chrome::STATUS_WORD_COUNT_KEY,
            theme,
            move |s: &mut WorkbenchState, tx: &mut Tx| {
                s.with_window_mut(&k_manage, |w| w.sub.clear_popover());
                crate::workbench_host::open_files_storage_section(s, k_manage.as_str(), tx);
            },
            move |s: &mut WorkbenchState, tx: &mut Tx| {
                s.with_window_mut(&k_esc, |w| {
                    w.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                });
            },
        ));
    }
    let rich_bar = row()
        .key("status-bar-shell")
        .w_full()
        .items_center()
        .fill(theme.canvas)
        .child(
            el().key("status-bar-main")
                .grow(1.0)
                .min_w(0.0)
                .child(bar_region),
        )
        .children(perf_pill.map(|pill| {
            el().key("status-bar-perf-pill")
                .pl(6.0)
                .pr(8.0)
                .shrink_by(0.0)
                .child(pill)
        }));

    // Keep the semantic `document-status` / `status-message` ARIA surface at
    // zero height (no giant full-width bottom bar). Feedback renders via the
    // unified ToastHost and Notification Center.
    let status_text = window
        .sub
        .notifications
        .prominent()
        .map(pica_workbench::NoticeEntry::summary)
        .or_else(|| window.sub.toasts.latest().map(|t| t.title.as_str()));
    let save_a11y = match save_kind {
        Some(crate::status_chrome::SaveIndicatorKind::Conflict) => tr("save_state.conflict"),
        Some(crate::status_chrome::SaveIndicatorKind::Failed) => tr("save_state.failed"),
        Some(crate::status_chrome::SaveIndicatorKind::Saving) => tr("save_state.saving"),
        Some(crate::status_chrome::SaveIndicatorKind::Unsaved) => tr("shell.unsaved_changes"),
        Some(crate::status_chrome::SaveIndicatorKind::Saved) => tr("save_state.saved"),
        None => tr("outline.no_document"),
    };
    let display_msg = status_text.map_or(save_a11y, str::to_owned);

    col()
        .key("document-status")
        .role("status")
        .label(display_msg.clone())
        .w_full()
        .child(
            row()
                .w_full()
                .h(0.0)
                .opacity(0.0)
                .child(text(display_msg).key("status-message").font(theme.detail)),
        )
        .child(rich_bar)
}
