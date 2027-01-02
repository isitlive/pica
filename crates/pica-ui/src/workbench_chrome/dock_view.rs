//! Multi-pane dock surface rendering, location bars, and conflict/backup cards.

#[allow(unused_imports)]
use super::{modals::*, overlays::*, *};
use crate::state::WinKey;

/// Renders the active main-pane surface — using `rune_kit::Dock` when multiple
/// split panes are open, or a direct surface when single-pane.
pub(crate) fn main_surface_view(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    cx: &mut Cx<WorkbenchState>,
    window_key: &str,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) -> El {
    let window = window_view.window;
    let wk = WinKey::new(window_key);
    if window.syntax_studio.is_open() {
        let hide_ws_chrome = window.sub.session_mode.hide_workspace_chrome();
        let activity_w = if hide_ws_chrome {
            0.0
        } else {
            ACTIVITY_BAR_WIDTH
        };
        let avail_width = (window.sub.viewport_width - activity_w).max(320.0);
        return render_syntax_studio_surface(state, window_view, &wk, avail_width, theme, overlays)
            .transition(rune::Transition::none())
            .mount_whole()
            .motion_intent(rune::MotionIntent::CUT);
    }

    if window.sub.dock.pane_count() > 1 {
        let kit = theme.kit();
        let pane_slots = window.sub.dock.pane_order();
        let mut rendered: std::collections::BTreeMap<crate::dock::PaneSlotId, El> =
            std::collections::BTreeMap::new();
        let parents = crate::view::tab_parents(window_view);
        let width = width::dock_width(window);
        if width < crate::dock::minimum_width(window.sub.dock.columns()) {
            // Keep the split tree intact, showing the selected pane at full
            // stage width until there is room for all columns again.
            let active = window.sub.dock.active_pane;
            let pane = render_dock_pane(
                state,
                window_view,
                cx,
                &wk,
                active,
                &parents,
                theme,
                overlays,
            );
            return col()
                .w_full()
                .h_full()
                .min_h(0.)
                .min_w(0.)
                .child(
                    col()
                        .key(active.key())
                        .w_full()
                        .grow(1.)
                        .min_h(0.)
                        .child(pane),
                )
                .child(pane_switcher(window_view, &wk, theme));
        }
        for slot in pane_slots {
            let pane_el =
                render_dock_pane(state, window_view, cx, &wk, slot, &parents, theme, overlays);
            rendered.insert(slot, pane_el);
        }
        let cells = std::cell::RefCell::new(rendered);
        let k_ratio = wk.clone();
        let fitted = window.sub.dock.fitted_layout(width);
        return rune_kit::Dock::new(&fitted, move |slot| {
            cells
                .borrow_mut()
                .remove(slot)
                .unwrap_or_else(|| crate::view::empty_state(theme))
        })
        .key(format!("workbench-dock-{window_key}"))
        .pane_key(|slot| slot.key())
        .min_pane_size(crate::dock::MIN_COLUMN)
        .min_applies(rune_kit::MinApplies::Changes)
        .divider_width(crate::dock::DIVIDER)
        .divider_color(theme.rule)
        .active_divider_color(theme.accent)
        .on_ratio_change(move |s: &mut WorkbenchState, path, ratio| {
            s.with_window_mut(&k_ratio, |w| w.sub.dock.set_split_ratio(&path, ratio));
        })
        .build(&kit);
    }

    render_surface(
        state,
        window_view,
        cx,
        &wk,
        &effective_surface(window),
        window_view.active_document(),
        None,
        theme,
        overlays,
    )
}

pub(crate) fn pane_tab_title(window_view: &WindowView<'_>, tab: &crate::dock::PaneTab) -> String {
    match tab {
        crate::dock::PaneTab::Document(id) => window_view
            .document_path(*id)
            .map_or_else(|| "Untitled".to_owned(), |p| p.file_name().to_owned()),
        crate::dock::PaneTab::Pdf(p) | crate::dock::PaneTab::Resource(p) => {
            p.file_name().to_owned()
        }
        crate::dock::PaneTab::Folders => {
            let folder = window_view.window.sub.folder_browser.folder.as_str();
            if folder.is_empty() {
                window_view
                    .window
                    .sub
                    .files_panel
                    .workspace_label()
                    .to_owned()
            } else {
                folder.rsplit('/').next().unwrap_or(folder).to_owned()
            }
        }
    }
}

/// Renders the independent Syntax Studio surface with live preview and host wiring.
pub(crate) fn render_syntax_studio_surface(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    avail_width: f32,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) -> El {
    let window = window_view.window;
    let applied = window.settings_panel.applied_settings();
    let has_workspace = state.has_workspace && window.sub.session_mode.is_workspace();
    let active_doc = window_view.active_document();
    let paper_theme = window.syntax_studio.preview_dark.map_or(theme, |dark| {
        WorkbenchTheme::with_accent(dark, applied.appearance.accent)
    });
    let active_note_preview = if window.syntax_studio.preview_source
        == crate::syntax_studio::StudioPreviewSource::ActiveNote
    {
        active_doc.map(|doc_id| {
            crate::view::document_view_for_studio_preview(
                state,
                window_view,
                wk,
                doc_id,
                paper_theme,
                window.display_scale,
                overlays,
            )
        })
    } else {
        None
    };

    let cfg = crate::syntax_studio::StudioViewConfig {
        paper_theme,
        theme,
        base_typography: &applied.typography,
        has_workspace,
        has_active_note: active_doc.is_some(),
        math_store: Some(&state.app.islands.math),
        scale: window.display_scale,
        avail_width,
    };
    let lens = wk.rc_lens(|w| &mut w.syntax_studio);
    let k_disp = wk.clone();
    let dispatch: crate::syntax_studio::StudioDispatch<WorkbenchState> =
        std::rc::Rc::new(move |s, action, tx| {
            crate::workbench_host::dispatch_studio_action(s, &k_disp, action, tx);
        });
    crate::syntax_studio::view(
        &window.syntax_studio,
        &cfg,
        active_note_preview,
        lens,
        dispatch,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render_surface(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    _cx: &mut Cx<WorkbenchState>,
    wk: &WinKey,
    surface: &ActiveSurface,
    doc_override: Option<DocumentId>,
    pane_slot: Option<crate::dock::PaneSlotId>,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) -> El {
    let window = window_view.window;
    let empty_with_drop = || {
        let k = wk.clone();
        crate::view::workspace_empty_stage_view(state, window_view, wk, theme)
            .transition(rune::Transition::none())
            .mount_whole()
            .motion_intent(rune::MotionIntent::CUT)
            .on_drop_files(move |s: &mut WorkbenchState, paths, tx| {
                crate::workbench_host::handle_pane_file_drop(s, &k, pane_slot, paths, tx);
            })
    };
    match surface {
        ActiveSurface::FolderBrowser => crate::folders::view_with_nav::<WorkbenchState>(
            state,
            theme,
            window.sub.dock.history.has_previous(),
            window.sub.dock.history.has_next(),
            estimated_pane_width(window, pane_slot),
            wk.read(|w| &w.sub.folder_browser),
            wk.lens(|w| &mut w.sub.folder_browser),
            wk.on_action_tx(dispatch_folder_action),
        )
        .transition(rune::Transition::none())
        .mount_whole()
        .motion_intent(rune::MotionIntent::CUT),
        ActiveSurface::Pdf(path) => {
            let slot = pane_slot.unwrap_or(window.sub.dock.active_pane);
            let Some(pdf) = window.sub.pdf_tab(slot, path) else {
                return empty_with_drop();
            };
            let p_get = path.clone();
            let p_mut = path.clone();
            let k_get = wk.clone();
            let k_mut = wk.clone();
            let loc = location_bar_for_path(
                state,
                wk,
                path.as_str(),
                None,
                false,
                None,
                pane_slot,
                theme,
            );
            let surface_prefix = window.pane_key_prefix(pane_slot);
            col()
                .key(format!("{surface_prefix}pdf-surface-col"))
                .transition(rune::Transition::none())
                .mount_whole()
                .motion_intent(rune::MotionIntent::CUT)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(loc)
                .child(crate::pdf_viewer::view::<WorkbenchState>(
                    pdf,
                    theme,
                    estimated_pane_width(window, pane_slot),
                    move |s| {
                        s.windows
                            .get(k_get.as_str())
                            .and_then(|w| w.sub.pdf_tab(slot, &p_get))
                            .unwrap_or_else(|| unreachable!("pdf tab exists"))
                    },
                    move |s| {
                        s.windows
                            .get_mut(k_mut.as_str())
                            .and_then(|w| w.sub.pdf_tab_mut(slot, &p_mut))
                            .unwrap_or_else(|| unreachable!("pdf tab exists"))
                    },
                    wk.on_action_tx(dispatch_pdf_action),
                ))
        }
        ActiveSurface::Resource(path) => {
            let slot = pane_slot.unwrap_or(window.sub.dock.active_pane);
            let Some(tab) = window.sub.resource_tab(slot, path) else {
                return empty_with_drop();
            };
            let p_mut = path.clone();
            let k_mut = wk.clone();
            let key_prefix = window.pane_key_prefix(pane_slot);
            let loc = location_bar_for_path(
                state,
                wk,
                path.as_str(),
                None,
                false,
                None,
                pane_slot,
                theme,
            );
            let viewer = crate::resource_viewer::view_scoped::<WorkbenchState>(
                &key_prefix,
                tab,
                theme,
                move |s| {
                    s.windows
                        .get_mut(k_mut.as_str())
                        .and_then(|w| w.sub.resource_tab_mut(slot, &p_mut))
                        .unwrap_or_else(|| unreachable!("resource tab exists"))
                },
                wk.on_action_tx(dispatch_resource_action),
            );
            col()
                .key(format!("{key_prefix}resource-surface-col"))
                .transition(rune::Transition::none())
                .mount_whole()
                .motion_intent(rune::MotionIntent::CUT)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .child(loc)
                .child(viewer)
        }
        ActiveSurface::Document => {
            let active = doc_override.or_else(|| window_view.active_document());
            let Some(doc_id) = active else {
                return empty_with_drop();
            };
            let rel_path = window_view.document_path(doc_id).map_or("", |p| p.as_str());
            let is_focused = pane_slot.is_none_or(|s| s == window.sub.dock.active_pane);
            let _conflict_banner_visible = is_focused
                && window.sub.autosave.is_conflicted(doc_id)
                && !window.sub.is_conflict_hidden(doc_id);
            let save_state = if window.sub.autosave.is_conflicted(doc_id) {
                None
            } else if state.app.save_flow.is_saving(doc_id) {
                Some(DocumentSaveState::Saving)
            } else if let Some(err) = window.sub.save_error(doc_id).map(str::to_owned) {
                Some(DocumentSaveState::Failed(err.clone()))
            } else if window_view.document_is_dirty(doc_id).unwrap_or(false) {
                Some(DocumentSaveState::Unsaved)
            } else {
                Some(DocumentSaveState::Saved)
            };
            let is_md = window_view
                .document_path(doc_id)
                .is_some_and(|p| p.is_markdown());
            let projection_slot = if is_md && pane_slot.is_none() {
                let compact_actions = estimated_pane_width(window, pane_slot) < 560.0;
                let hist_label = tr("history.button");
                let hist_btn = location_tool_btn(
                    "history-open-btn",
                    &crate::local_history::ICON_HISTORY,
                    hist_label.clone(),
                    hist_label,
                    compact_actions,
                    theme,
                    wk.on_tx(crate::workbench_host::open_local_history_dialog),
                );
                let is_read_only = window_view
                    .document_and_pane(doc_id)
                    .is_some_and(|(_, p)| p.projection().is_read_only());
                let format_btn = (!is_read_only
                    && is_focused
                    && !window.sub.session_mode.is_quick_note()
                    && !window.is_search_open())
                .then(|| {
                    let fmt_label = tr("shell.format_short");
                    let fmt_help = state
                        .app
                        .keybindings
                        .borrow()
                        .label(pica_workbench::actions::FORMAT_DOCUMENT_ID)
                        .map_or_else(|| fmt_label.clone(), |keys| format!("{fmt_label} ({keys})"));
                    location_tool_btn(
                        "format-doc-btn",
                        &crate::status_chrome::ICON_PENCIL,
                        fmt_label,
                        fmt_help,
                        compact_actions,
                        theme,
                        wk.on_tx(|s, k, tx| {
                            format_active_document_with_feedback(s, k, tx);
                        }),
                    )
                });
                let right_tools = row()
                    .shrink_by(0.0)
                    .items_center()
                    .gap(4.0)
                    .children(format_btn)
                    .child(hist_btn);
                // Single-pane view mode switcher lives cleanly on the bottom status bar;
                // split panes keep per-pane projection switches in their own headers.
                Some(right_tools)
            } else {
                None
            };
            let loc = (!crate::view::tab_is_title(window_view, doc_id)).then(|| {
                location_bar_for_path(
                    state,
                    wk,
                    rel_path,
                    save_state,
                    is_md,
                    projection_slot,
                    pane_slot,
                    theme,
                )
            });
            let surface_prefix = window.pane_key_prefix(pane_slot);
            let conflict_banner =
                disk_conflict_banner_view(state, window_view, wk, doc_id, &surface_prefix, theme);
            col()
                .key(format!("{surface_prefix}document-surface-col"))
                .frame_motion(theme.kit().motion.disclosure)
                .transition(rune::Transition::none())
                .mount_whole()
                .motion_intent(rune::MotionIntent::CUT)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .children(loc)
                .child(conflict_banner)
                .child(crate::view::document_view(
                    state,
                    window_view,
                    wk,
                    doc_id,
                    pane_slot,
                    theme,
                    window.display_scale.max(1.0),
                    overlays,
                ))
        }
    }
}

fn location_tool_btn(
    key: &'static str,
    glyph: &'static Icon,
    label: String,
    tip: String,
    compact: bool,
    theme: WorkbenchTheme,
    on_press: impl Fn(&mut WorkbenchState, &mut Tx) + 'static,
) -> El {
    let mut btn = button_base(key, label.clone(), theme)
        .help(tip)
        .h(24.0)
        .px(if compact { 5.5 } else { 7.0 })
        .gap(4.0)
        .items_center()
        .radius(5.0)
        .on_press(on_press)
        .child(icon(glyph, 13.0).color(theme.muted));
    if !compact {
        btn = btn.child(
            text(label)
                .font(theme.caption)
                .color(theme.muted)
                .a11y_hidden(),
        );
    }
    btn
}

#[allow(clippy::too_many_arguments)]
pub(super) fn location_bar_for_path(
    state: &WorkbenchState,
    wk: &WinKey,
    relative_path: &str,
    save_state: Option<DocumentSaveState>,
    _is_markdown: bool,
    projection_slot: Option<El>,
    pane_slot: Option<crate::dock::PaneSlotId>,
    theme: WorkbenchTheme,
) -> El {
    let Some(window) = state.windows.get(wk.as_str()) else {
        return el();
    };
    let workspace_name = state
        .workspace
        .root()
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Workspace")
        .to_owned();
    let pane_width = estimated_pane_width(window, pane_slot);
    let key_prefix = window.pane_key_prefix(pane_slot);
    let pane_ref = pane_slot
        .and_then(|s| window.sub.dock.panes.get(&s))
        .or_else(|| window.sub.dock.active());
    let is_preview = pane_ref.is_some_and(|p| p.active_tab().is_some_and(|t| p.is_preview(t)));
    let mode = match window.sub.session_mode {
        crate::workbench_host::WindowSessionMode::Workspace => LocationBarMode::Workspace,
        crate::workbench_host::WindowSessionMode::SingleFile { .. } => LocationBarMode::SingleFile,
        crate::workbench_host::WindowSessionMode::QuickNote { .. } => LocationBarMode::QuickNote,
    };
    let active_doc_id = pane_ref.and_then(|p| match p.active_tab() {
        Some(crate::dock::PaneTab::Document(id)) => Some(*id),
        _ => None,
    });
    // Single-pane bookmarks trigger lives on the bottom status bar alongside the view mode switcher.
    let (show_bookmarks_trigger, bookmark_count, current_line_bookmarked) = if pane_slot.is_some()
        && let Some(doc_id) = active_doc_id
        && let Some(pane_id) = window.pane_id_for_slot(pane_slot, doc_id)
        && let Some(doc) = state.workspace.document(doc_id)
        && let Some(pane) = doc.pane(pane_id)
    {
        let bms = crate::workbench_host::resolved_bookmarks_for_doc(window, doc_id, doc);
        let caret_line = doc
            .text()
            .offset_to_point(pane.selections().primary().head)
            .row as usize
            + 1;
        let on_line = bms.iter().any(|b| b.line == caret_line);
        (true, bms.len(), on_line)
    } else {
        (false, 0, false)
    };
    let props = LocationBarProps {
        workspace_name,
        relative_path: relative_path.to_owned(),
        return_origin: pane_ref
            .and_then(|p| p.return_origin.clone())
            .or_else(|| window.sub.return_origin.clone()),
        can_go_back: window.sub.dock.history.has_previous(),
        previous_is_folder: matches!(
            window.sub.dock.history.previous(),
            Some(crate::dock::NavPlace::Folder { .. })
        ),
        can_go_forward: window.sub.dock.history.has_next(),
        key_prefix,
        save_state,
        is_preview,
        pane_width,
        mode,
        show_bookmarks_trigger,
        bookmark_count,
        current_line_bookmarked,
    };
    if projection_slot.is_some() {
        return crate::document_location::view_with_projection::<WorkbenchState>(
            &props,
            projection_slot,
            theme,
            wk.on_action_tx(dispatch_location_action),
        );
    }
    let sig = {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        wk.as_str().hash(&mut h);
        state.app.locale.epoch().hash(&mut h);
        theme.cache_signature().hash(&mut h);
        props.workspace_name.hash(&mut h);
        props.relative_path.hash(&mut h);
        match &props.return_origin {
            None => 0u8.hash(&mut h),
            Some(crate::dock::ReturnOrigin::Tab(tab)) => {
                1u8.hash(&mut h);
                tab.hash(&mut h);
            }
            Some(crate::dock::ReturnOrigin::Folder { folder }) => {
                2u8.hash(&mut h);
                folder.hash(&mut h);
            }
        }
        props.can_go_back.hash(&mut h);
        props.previous_is_folder.hash(&mut h);
        props.can_go_forward.hash(&mut h);
        props.key_prefix.hash(&mut h);
        match &props.save_state {
            None => 0u8.hash(&mut h),
            Some(DocumentSaveState::Saved) => 1u8.hash(&mut h),
            Some(DocumentSaveState::Unsaved) => 2u8.hash(&mut h),
            Some(DocumentSaveState::Saving) => 3u8.hash(&mut h),
            Some(DocumentSaveState::Failed(msg)) => {
                4u8.hash(&mut h);
                msg.hash(&mut h);
            }
        }
        props.is_preview.hash(&mut h);
        props.pane_width.to_bits().hash(&mut h);
        std::mem::discriminant(&props.mode).hash(&mut h);
        props.show_bookmarks_trigger.hash(&mut h);
        props.bookmark_count.hash(&mut h);
        props.current_line_bookmarked.hash(&mut h);
        h.finish()
    };
    let region_key = format!("location-bar-region-{}-{}", wk.as_str(), props.key_prefix);
    rune::region_with(region_key, sig, || {
        row()
            .w_full()
            .min_w(0.0)
            .child(crate::document_location::view_with_projection::<
                WorkbenchState,
            >(
                &props,
                None,
                theme,
                wk.on_action_tx(dispatch_location_action),
            ))
    })
}

/// Renders the top Disk Conflict banner when the active document diverged on disk
/// and the user has not explicitly hidden the notice.
pub(super) fn disk_conflict_banner_view(
    _state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    doc_id: DocumentId,
    key_prefix: &str,
    theme: WorkbenchTheme,
) -> El {
    let window = window_view.window;
    if !window.sub.autosave.is_conflicted(doc_id) || window.sub.is_conflict_hidden(doc_id) {
        return el().key(format!("{key_prefix}disk-conflict-banner-empty"));
    }
    let name = window_view
        .document_path(doc_id)
        .map_or("Document", |p| p.file_name());
    let saving = window.sub.recovery.backing_up(doc_id);
    let missing_on_disk = window.sub.is_missing_on_disk(doc_id);
    let msg = crate::i18n::tr_fmt!(
        if missing_on_disk {
            "shell.disk_missing"
        } else {
            "shell.disk_conflict"
        },
        name => name
    );
    let kit = theme.kit();

    let mut actions = row()
        .shrink()
        .min_w(0.0)
        .flex_wrap()
        .gap(6.0)
        .items_center();
    if !missing_on_disk {
        actions = actions
            .child(
                Button::new(tr("save_state.compare_versions"))
                    .variant(ButtonVariant::Submit)
                    .on_press(wk.on_state(move |s, k| {
                        crate::workbench_host::open_disk_comparison_for(s, k, doc_id);
                    }))
                    .build(&kit)
                    .key(format!("{key_prefix}disk-conflict-compare")),
            )
            .child(
                Button::new(tr(if saving {
                    "recovery.busy"
                } else {
                    "shell.load_disk"
                }))
                .disabled(saving)
                .variant(ButtonVariant::Neutral)
                .on_press(wk.on_tx(move |s, k, tx| {
                    crate::workbench_host::load_disk_for_conflict(s, k, doc_id, tx);
                }))
                .build(&kit)
                .key(format!("{key_prefix}disk-conflict-load-disk")),
            );
    }
    actions = actions
        .child(
            Button::new(tr("shell.save_as"))
                .variant(if missing_on_disk {
                    ButtonVariant::Submit
                } else {
                    ButtonVariant::Outline
                })
                .on_press(wk.on_tx(move |s, k, tx| {
                    crate::workbench_host::open_save_as_dialog(s, k, Some(doc_id), tx);
                }))
                .build(&kit)
                .key(format!("{key_prefix}disk-conflict-save-as")),
        )
        .child(
            Button::new(tr("shell.hide_conflict_notice"))
                .variant(ButtonVariant::Ghost)
                .on_press(wk.on_state(move |s, k| {
                    crate::workbench_host::hide_conflict_banner(s, k, doc_id);
                }))
                .build(&kit)
                .key(format!("{key_prefix}disk-conflict-hide")),
        );

    let (_, warn_bg) = theme.callout_colors(crate::theme::CalloutFamily::Warning);
    row()
        .key(format!("{key_prefix}disk-conflict-banner"))
        .role("alert")
        .w_full()
        .min_w(0.0)
        .flex_wrap()
        .px(12.0)
        .py(8.0)
        .gap(10.0)
        .items_center()
        .justify_between()
        .fill(warn_bg)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.warning.alpha(0.35))
        .child(
            row()
                .grow(1.0)
                .min_w(0.0)
                .gap(8.0)
                .items_center()
                .child(icon(&glyphs::WARNING, 15.0).color(theme.warning))
                .child(
                    text(msg)
                        .key(format!("{key_prefix}disk-conflict-message"))
                        .font(theme.detail)
                        .color(theme.ink)
                        .truncate(),
                ),
        )
        .child(actions)
}

/// Builds the Backup & Sync Settings card dynamically when the official
/// `backup_sync` plugin is enabled in the settings draft.
pub(crate) fn build_backup_settings_card(
    window_view: &WindowView<'_>,
    window_key: &str,
    theme: WorkbenchTheme,
) -> Option<El> {
    let window = window_view.window;
    if window.settings_panel.effective_section()
        != Some(crate::settings_sections::SettingsSection::Backup)
    {
        return None;
    }
    let wk = WinKey::new(window_key);
    Some(crate::sync_panel::settings_card_view::<WorkbenchState>(
        &window.sub.sync_panel,
        theme,
        wk.lens(|w| &mut w.sub.sync_panel),
    ))
}

/// Builds host-wired callbacks shared by the Startup Permissions Page and
/// `Settings -> Permissions`.
pub(crate) fn build_permissions_view_actions(
    window_key: &str,
    for_onboarding: bool,
) -> crate::permissions::PermissionsViewActions<WorkbenchState> {
    let wk = WinKey::new(window_key);
    let wk_req_one = wk.clone();
    let wk_open_sys = wk.clone();
    crate::permissions::PermissionsViewActions {
        on_refresh: Rc::new(wk.on_tx(|s, k, _tx| {
            crate::workbench_host::refresh_permissions_for_window(s, k);
        })),
        on_request_folder: Rc::new(move |s, id, _tx| {
            crate::workbench_host::request_folder_permission_for_window(s, wk_req_one.as_str(), id);
        }),
        on_request_all_folders: Rc::new(wk.on_tx(|s, k, _tx| {
            crate::workbench_host::request_all_folder_permissions_for_window(s, k);
        })),
        on_open_system_settings: Rc::new(move |s, pane, tx| {
            crate::workbench_host::open_system_settings_pane_for_window(
                s,
                wk_open_sys.as_str(),
                pane,
                tx,
            );
        }),
        on_reveal_app: Rc::new(wk.on_tx(crate::workbench_host::reveal_app_bundle_for_window)),
        on_open_onboarding: (!for_onboarding).then(|| {
            Rc::new(wk.on_tx(|s, k, tx| {
                crate::workbench_host::open_permissions_onboarding(
                    s,
                    k,
                    crate::permissions::OnboardingReason::ManualReview,
                    tx,
                );
            })) as Rc<dyn Fn(&mut WorkbenchState, &mut Tx)>
        }),
        on_skip: for_onboarding.then(|| {
            Rc::new(wk.on_tx(crate::workbench_host::finish_permissions_onboarding))
                as Rc<dyn Fn(&mut WorkbenchState, &mut Tx)>
        }),
        on_continue: for_onboarding.then(|| {
            Rc::new(wk.on_tx(crate::workbench_host::finish_permissions_onboarding))
                as Rc<dyn Fn(&mut WorkbenchState, &mut Tx)>
        }),
    }
}

/// Builds the Settings -> Permissions System Permissions card bound to the
/// window's [`crate::permissions::PermissionsHost`].
pub(crate) fn build_permissions_settings_card(
    window_view: &WindowView<'_>,
    window_key: &str,
    theme: WorkbenchTheme,
) -> Option<El> {
    if window_view.window.settings_panel.effective_section()
        != Some(crate::settings_sections::SettingsSection::Permissions)
    {
        return None;
    }
    let actions = build_permissions_view_actions(window_key, false);
    Some(
        crate::settings_sections::system_permissions_settings_card::<WorkbenchState>(
            &window_view.window.sub.permissions,
            theme,
            &actions,
        ),
    )
}

/// Builds the Settings → About Runtime Errors & Diagnostics card from the
/// process-wide session ring buffer (`state.app.runtime_errors`).
pub(crate) fn build_runtime_errors_settings_card(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    theme: WorkbenchTheme,
) -> Option<El> {
    if window_view.window.settings_panel.effective_section()
        != Some(crate::settings_sections::SettingsSection::About)
    {
        return None;
    }
    let entries = state.app.runtime_errors.snapshot();
    Some(crate::settings_sections::runtime_errors_card_view::<
        WorkbenchState,
    >(
        &entries,
        theme,
        |s, id| {
            s.app.runtime_errors.remove(id);
        },
        |s| {
            s.app.runtime_errors.clear();
        },
    ))
}

// ── pane.rs ─────────────────────────────────────────────────────────────────
// Pane-local tabs, view menu and editor body inside a split workspace.

#[allow(clippy::too_many_arguments)]
fn render_dock_pane(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    cx: &mut Cx<WorkbenchState>,
    wk: &WinKey,
    slot: crate::dock::PaneSlotId,
    parents: &std::collections::BTreeMap<DocumentId, &str>,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) -> El {
    let window = window_view.window;
    let is_focused = window.sub.dock.active_pane == slot;
    let pane = window.sub.dock.panes.get(&slot);
    let active_tab = pane.and_then(crate::dock::DockPane::active_tab).cloned();

    let strip_key = format!("{}-tabs", slot.key());
    let mut header_tabs = row()
        .key(strip_key.clone())
        .role("tablist")
        .label(tr("a11y.open_documents"))
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .items_center()
        .scroll_x();
    if let Some(tab) = active_tab.as_ref() {
        let active_key = format!("{}-tab-{}", slot.key(), tab.tab_key());
        let strip = strip_key.clone();
        header_tabs = header_tabs.on_layout_tx(move |_: &mut WorkbenchState, _, tx| {
            tx.scroll_into_view_in(strip.clone(), active_key.clone());
        });
    }
    let mut several = false;
    if let Some(p) = pane {
        several = p.tab_count() > 1;
        for (_handle, tab) in p.iter_tabs() {
            let is_tab_active = active_tab.as_ref() == Some(tab);
            let tc = theme.tab_chrome(is_tab_active);
            let is_preview = p.is_preview(tab);
            let dirty = matches!(tab, crate::dock::PaneTab::Document(id) if window_view.document_is_dirty(*id).unwrap_or(false));
            let title = pane_tab_title(window_view, tab);
            let title_font = theme.tab_label_font(is_tab_active && is_focused, is_preview);
            let (label, help, parent) = if let crate::dock::PaneTab::Document(id) = tab {
                let mut label = crate::view::note_label(window_view, slot, *id, &title);
                if is_tab_active && crate::view::tab_is_title(window_view, *id) {
                    label = label.key(format!("{}-document-title", slot.key()));
                }
                let path = window_view
                    .document_path(*id)
                    .map_or(title.as_str(), |p| p.as_str());
                (label, path.to_owned(), parents.get(id).copied())
            } else {
                (text(title.clone()), title.clone(), None)
            };
            let tab_click = tab.clone();
            let tab_close = tab.clone();
            let tab_ctx = tab.clone();
            let tab_drag = tab.clone();
            let tab_drop = tab.clone();
            let k_drag = wk.clone();
            let k_ctx = wk.clone();
            let mut label_row = row()
                .role("tab")
                .label(help.clone())
                .help(help.clone())
                .focusable(true)
                .checked(is_tab_active)
                .grow(1.0)
                .min_w(0.0)
                .gap(5.0)
                .items_center()
                .on_press(wk.on_tx(move |s, k, tx| {
                    let dragged = s
                        .with_window_mut(k, |w| w.sub.dragging_tab.take())
                        .flatten();
                    if let Some((from_slot, dragged_tab)) = dragged {
                        if from_slot == slot && dragged_tab != tab_drop {
                            crate::workbench_host::reorder_tab_before(
                                s,
                                k,
                                slot,
                                &dragged_tab,
                                Some(&tab_drop),
                            );
                        } else if from_slot != slot {
                            crate::workbench_host::move_tab(s, k, from_slot, dragged_tab, slot, tx);
                        }
                        return;
                    }
                    if is_tab_active && is_preview {
                        crate::workbench_host::keep_preview_tab(s, k, slot, &tab_click);
                    }
                    crate::workbench_host::activate_pane_tab(s, k, slot, &tab_click, tx);
                }))
                .on_drag(move |s: &mut WorkbenchState, drag, tx| match drag.phase {
                    rune::Phase::Down => {
                        tx.live_only();
                    }
                    rune::Phase::Move => {
                        if drag.cancelled() {
                            s.with_window_mut(&k_drag, |w| {
                                w.sub.dragging_tab = None;
                            });
                        } else if drag.dx.abs() > 6.0 || drag.dy.abs() > 6.0 {
                            s.with_window_mut(&k_drag, |w| {
                                w.sub.dragging_tab = Some((slot, tab_drag.clone()));
                            });
                        } else {
                            tx.live_only();
                        }
                    }
                    rune::Phase::Up => {
                        let dragged = s
                            .with_window_mut(&k_drag, |w| w.sub.dragging_tab.take())
                            .flatten();
                        if drag.cancelled() {
                            return;
                        }
                        let Some((from_slot, dragged_tab)) = dragged else {
                            tx.live_only();
                            return;
                        };
                        let [wx, wy] = drag.window_point();
                        let k_drop_up = k_drag.clone();
                        tx.elements_at(wx, wy, move |s: &mut WorkbenchState, picks, tx| {
                            let target = s.with_window(&k_drop_up, |w| {
                                for pick in &picks {
                                    let Some(pk) = pick.key() else {
                                        continue;
                                    };
                                    for (&dest_slot, pane) in &w.sub.dock.panes {
                                        let slot_pfx = format!("{}-tab-", dest_slot.key());
                                        if let Some(tk) = pk.strip_prefix(&slot_pfx)
                                            && let Some((_, dest_tab)) = pane
                                                .ordered_tabs()
                                                .into_iter()
                                                .find(|(_, t)| t.tab_key() == tk)
                                        {
                                            return Some((dest_slot, Some(dest_tab.clone())));
                                        }
                                        if pk == format!("{}-content", dest_slot.key())
                                            || pk == format!("{}-tabs", dest_slot.key())
                                        {
                                            return Some((dest_slot, None));
                                        }
                                    }
                                }
                                None
                            });
                            if let Some(Some((dest_slot, dest_tab))) = target {
                                if dest_slot == from_slot {
                                    if let Some(before) = dest_tab
                                        && before != dragged_tab
                                    {
                                        crate::workbench_host::reorder_tab_before(
                                            s,
                                            &k_drop_up,
                                            from_slot,
                                            &dragged_tab,
                                            Some(&before),
                                        );
                                    }
                                } else {
                                    crate::workbench_host::move_tab(
                                        s,
                                        &k_drop_up,
                                        from_slot,
                                        dragged_tab,
                                        dest_slot,
                                        tx,
                                    );
                                }
                            }
                        });
                    }
                })
                .on_secondary_press(move |s: &mut WorkbenchState, pos, _tx| {
                    crate::workbench_host::open_tab_context_menu(
                        s,
                        &k_ctx,
                        slot,
                        tab_ctx.clone(),
                        [pos.x, pos.y],
                    );
                })
                .children(parent.map(|name| crate::view::tab_parent_label(name, theme)))
                .child(label.font(title_font).color(tc.label).min_w(0.).truncate());
            label_row = label_row.child(el().size(5.0, 5.0).shrink_by(0.0).radius(3.0).fill(
                if dirty {
                    theme.accent
                } else {
                    Color::TRANSPARENT
                },
            ));
            let mut split_pill = row()
                .key(format!("{}-tab-{}", slot.key(), tab.tab_key()))
                .w(if parent.is_some() { 192. } else { 148. })
                .min_w(72.0)
                .max_w(192.0)
                .shrink()
                .h(25.0)
                .pl(if several { 4. } else { 10. })
                .pr(8.0)
                .gap(4.0)
                .items_center()
                .radius(5.5)
                .clip_rounded(5.5)
                .cursor(rune::Cursor::Pointer)
                .fill(tc.fill)
                .hover(tc.hover)
                .children(several.then(|| {
                    button_base(
                        format!("{}-close-{}", slot.key(), tab.tab_key()),
                        crate::i18n::tr_fmt!("a11y.close_tab", name=>help),
                        theme,
                    )
                    .size(18.0, 18.0)
                    .shrink_by(0.0)
                    .center()
                    .radius(3.5)
                    .on_press(wk.on_tx(move |s, k, tx| {
                        crate::workbench_host::close_pane_tab_guarded(s, k, slot, &tab_close, tx);
                    }))
                    .child(
                        rune::icon(&glyphs::CLOSE, 10.5)
                            .color(tc.close_icon)
                            .a11y_hidden(),
                    )
                }))
                .child(label_row);
            // Reveal on insertion without fighting manual scrolling through other tabs.
            if is_tab_active {
                let strip = strip_key.clone();
                let key = format!("{}-tab-{}", slot.key(), tab.tab_key());
                split_pill = split_pill.on_mount(move |_: &mut WorkbenchState, tx| {
                    tx.scroll_into_view_in(strip.clone(), key.clone());
                });
            }
            if let Some((oy, blur, color)) = tc.shadow {
                split_pill = split_pill.shadow(oy, blur, color);
            }
            header_tabs = header_tabs.child(split_pill);
        }
    }

    let mode = match active_tab.as_ref() {
        Some(crate::dock::PaneTab::Document(id))
            if window_view
                .document_path(*id)
                .is_some_and(|path| path.is_markdown()) =>
        {
            Some(
                crate::view::projection_control(
                    wk,
                    window_view,
                    (*id, Some(slot)),
                    theme,
                    overlays,
                )
                .1,
            )
        }
        _ => None,
    };
    let pane_header = row()
        .key(format!("{}-header", slot.key()))
        .w_full()
        .h(34.0)
        .px(8.0)
        .gap(4.0)
        .items_center()
        .fill(theme.titlebar_bg())
        .child(header_tabs)
        .children(mode)
        .children(several.then(|| {
            let tab_count = pane.map_or(0, crate::dock::DockPane::tab_count);
            super::tab_deck_trigger_button(
                format!("{}-tab-overflow", slot.key()),
                slot,
                tab_count,
                window.sub.tab_overflow_open() == Some(slot),
                theme,
                wk,
            )
            .h(22.0)
        }))
        .child(icon_button_tx(
            format!("{}-close-pane", slot.key()),
            "×",
            tr(
                if window.comparison_pair().is_some_and(|p| p.peer == slot) {
                    "search.end_comparison"
                } else {
                    "menu.close_pane"
                },
            ),
            22.0,
            theme,
            wk.on_tx(move |s, k, tx| {
                crate::workbench_host::close_split_pane_guarded(s, k, slot, tx);
            }),
        ));

    let body = match active_tab {
        None => crate::view::workspace_empty_stage_view(state, window_view, wk, theme),
        Some(tab) => {
            let (surface, doc_override) = match tab {
                crate::dock::PaneTab::Document(doc_id) => (ActiveSurface::Document, Some(doc_id)),
                crate::dock::PaneTab::Pdf(path) => (ActiveSurface::Pdf(path), None),
                crate::dock::PaneTab::Resource(path) => (ActiveSurface::Resource(path), None),
                crate::dock::PaneTab::Folders => (ActiveSurface::FolderBrowser, None),
            };
            render_surface(
                state,
                window_view,
                cx,
                wk,
                &surface,
                doc_override,
                Some(slot),
                theme,
                overlays,
            )
        }
    };

    let k_focus = wk.clone();
    let k_drop = wk.clone();
    col()
        .key(format!("{}-content", slot.key()))
        .w_full()
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .on_any_press(move |s: &mut WorkbenchState, _btn, ev, tx| {
            let switched = ev.x >= 0.0
                && ev.y >= 0.0
                && ev.x <= ev.w
                && ev.y <= ev.h
                && s.with_window_ctx(&k_focus, |ctx| {
                    ctx.window.focus_dock_slot(ctx.workspace, ctx.app, slot, tx)
                })
                .unwrap_or(false);
            if !switched {
                tx.live_only();
            }
        })
        .on_drop_files(move |s: &mut WorkbenchState, paths, tx| {
            crate::workbench_host::handle_pane_file_drop(s, &k_drop, Some(slot), paths, tx);
        })
        .child(pane_header)
        .child(body)
}

/// Native pane switcher for a split layout that no longer fits after resize.
fn pane_switcher(view: &WindowView<'_>, wk: &WinKey, theme: WorkbenchTheme) -> El {
    let dock = &view.window.sub.dock;
    let mut strip = row()
        .key("dock-pane-switcher")
        .w_full()
        .min_w(0.)
        .gap(3.)
        .px(5.)
        .py(3.)
        .items_center()
        .fill(theme.canvas);
    for (i, slot) in dock.pane_order().into_iter().enumerate() {
        let active = slot == dock.active_pane;
        let title = dock
            .panes
            .get(&slot)
            .and_then(crate::dock::DockPane::active_tab)
            .map(|t| pane_tab_title(view, t))
            .unwrap_or_default();
        let label = crate::i18n::tr_fmt!("shell.switch_pane", index=>i+1, title=>title);
        strip = strip.child(
            button_base(format!("{}-select", slot.key()), label.clone(), theme)
                .checked(active)
                .help(label)
                .grow(1.)
                .w(0.)
                .min_w(0.)
                .h(25.)
                .px(6.)
                .gap(4.)
                .items_center()
                .radius(5.)
                .hover(theme.hover)
                .fill(if active {
                    theme.paper
                } else {
                    rune::Color::TRANSPARENT
                })
                .on_press(wk.on_tx(move |s, k, tx| {
                    s.with_window_ctx(k, |ctx| {
                        ctx.window.focus_dock_slot(ctx.workspace, ctx.app, slot, tx);
                        crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                    });
                }))
                .child(
                    text((i + 1).to_string())
                        .font(theme.detail)
                        .color(theme.muted)
                        .a11y_hidden(),
                )
                .child(
                    text(title)
                        .font(theme.detail)
                        .color(theme.ink)
                        .min_w(0.)
                        .truncate()
                        .shrink()
                        .a11y_hidden(),
                ),
        );
    }
    strip
}
