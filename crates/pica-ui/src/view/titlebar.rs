//! One window band for navigation, document mode and actions.
use super::*;
pub(super) fn titlebar(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    cx: &Cx<WorkbenchState>,
    window_key: &WinKey,
    tabs: El,
    _overlays: &mut Vec<El>,
    theme: WorkbenchTheme,
) -> El {
    let window = window_view.window;
    let studio = window.syntax_studio.is_open();
    let prefs = window.settings_panel.is_open();
    let tool = crate::workbench_chrome::actions::tool_tab(&effective_surface(window));
    let active = window_view.active_document();
    let writing = crate::workbench_chrome::actions::writing(window);
    let single = single_tab(window_view);
    let hide_ws_chrome = window.sub.session_mode.hide_workspace_chrome();
    let is_quick_note = window.sub.session_mode.is_quick_note();
    let sidebar_open = if is_quick_note {
        !window.sub.inbox_sidebar_collapsed
    } else {
        crate::workbench_chrome::sidebar_visible(window)
    };
    let inspector_open = outline_inspector_visible(window);
    let kit = theme.kit();
    let mut chrome_insets = cx.chrome_insets();
    chrome_insets.leading = chrome_insets.leading.max(cx.titlebar_inset());
    let usable_titlebar_w =
        window.sub.viewport_width - chrome_insets.leading - chrome_insets.trailing;
    let compact_titlebar = usable_titlebar_w < 580.0;
    rune_kit::WindowTitlebar::from_insets(chrome_insets)
        .key("workspace-titlebar")
        .height(crate::window::titlebar_band_height(chrome_insets))
        .top_padding(chrome_insets.top)
        .leading_padding(if chrome_insets.leading > 0.0 {
            10.0
        } else {
            12.0
        })
        .gap(8.0)
        .fill(theme.canvas)
        .leading(
            {
                let launcher_label = crate::i18n::tr("shell.open_launcher");
                let launcher_help = crate::i18n::tr("shell.open_launcher_help");
                if studio {
                    row()
                } else if writing || tool || window.is_search_open() || (prefs && !hide_ws_chrome) {
                    crate::workbench_chrome::actions::leading(
                        window,
                        window_key,
                        sidebar_open,
                        theme,
                    )
                } else if hide_ws_chrome {
                    let mut lead = row().shrink_by(0.0).items_center().gap(6.0);
                    if is_quick_note {
                        lead =
                            lead.child(crate::window::sidebar_toggle_button(sidebar_open, theme));
                    }
                    let prev_ws = is_quick_note
                        .then(|| state.previous_workspace.clone())
                        .flatten();
                    if let Some(folder) = prev_ws {
                        let ws_name = folder
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Workspace")
                            .to_owned();
                        let return_label =
                            crate::i18n::tr_fmt!("shell.return_to_workspace", name => ws_name.clone());
                        let button_text = if compact_titlebar {
                            format!("← {ws_name}")
                        } else {
                            format!("← {return_label}")
                        };
                        lead = lead
                            .child(
                                button_base(
                                    "quick-note-return-workspace",
                                    return_label.clone(),
                                    theme,
                                )
                                .help(return_label)
                                .h(26.0)
                                .px(8.0)
                                .items_center()
                                .radius(6.0)
                                .on_press(window_key.on_tx(move |s, k, tx| {
                                    if folder.is_dir() {
                                        let _ =
                                            crate::workbench_host::request_dirty_guarded_action(
                                                s,
                                                k,
                                                crate::workbench_host::PendingDirtyAction::SwitchWorkspace {
                                                    folder: folder.clone(),
                                                    open_file: None,
                                                },
                                                tx,
                                            );
                                    } else {
                                        s.previous_workspace = None;
                                        let msg = crate::i18n::tr_fmt!(
                                            "documents.cannot_open",
                                            path => folder.display(),
                                            error => crate::i18n::tr("links.reason_missing")
                                        );
                                        s.toast_warning(k, msg, tx);
                                        crate::workbench_host::show_workspace_launcher(s, k, tx);
                                    }
                                }))
                                .child(
                                    text(button_text)
                                        .font(theme.detail)
                                        .color(theme.ink)
                                        .max_w(180.0)
                                        .truncate()
                                        .a11y_hidden(),
                                ),
                            )
                            .child(crate::window::open_launcher_button(window_key, theme));
                    } else if compact_titlebar {
                        lead = lead.child(crate::window::open_launcher_button(window_key, theme));
                    } else {
                        lead = lead.child(
                            button_base(
                                crate::window::TITLEBAR_OPEN_LAUNCHER_KEY,
                                launcher_label.clone(),
                                theme,
                            )
                            .help(launcher_help)
                            .px(8.0)
                            .py(4.0)
                            .radius(5.0)
                            .on_press(
                                window_key.on_tx(crate::workbench_host::show_workspace_launcher),
                            )
                            .child(
                                text(format!("← {launcher_label}"))
                                    .font(theme.detail)
                                    .color(theme.muted)
                                    .a11y_hidden(),
                            ),
                        );
                    }
                    lead.child(el().w(1.0).h(15.0).fill(theme.rule.alpha(0.75)))
                } else {
                    row()
                        .shrink_by(0.0)
                        .items_center()
                        .gap(6.0)
                        .child(crate::window::sidebar_toggle_button(sidebar_open, theme))
                        .child(crate::window::open_launcher_button(window_key, theme))
                        .child(el().w(1.0).h(15.0).fill(theme.rule.alpha(0.75)))
                }
            }
            .key("titlebar-leading"),
        )
        .tabs(if studio {
            let title = active
                .and_then(|id| window_view.document_path(id))
                .map_or_else(|| "Pica".to_owned(), |path| path.file_name().to_owned());
            row().w_full().min_w(0.).center().child(
                text(title)
                    .font(theme.label_sm)
                    .color(theme.muted)
                    .truncate()
                    .min_w(0.),
            )
        } else {
            let mut host = row()
                .key("titlebar-tabs-host")
                .frame_motion(rune::Anim::INSTANT)
                .min_w(0.0)
                .shrink();
            host = if writing
                && single
                && window.sub.dock.pane_count() == 1
                && let Some(id) = active
            {
                host.w(single_width(window_view, id) + 6.0)
            } else {
                host.grow(1.0)
            };
            row()
                .key("titlebar-tabs-strip")
                .frame_motion(rune::Anim::INSTANT)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(4.0)
                .items_center()
                .child(host.child(tabs))
        })
        .trailing(if studio {
            row().key("titlebar-studio-spacer")
        } else if writing && crate::workbench_chrome::actions::focused(window) {
            let wk_leave = window_key.clone();
            let leave_lbl = crate::i18n::tr("desk.leave_focus");
            crate::ui_kit::button_base(
                crate::window::INSPECTOR_TOGGLE_KEY,
                leave_lbl.clone(),
                theme,
            )
            .preserve_focus_on_press(true)
            .h(28.0)
            .px(10.0)
            .items_center()
            .radius(6.0)
            .hover(theme.hover)
            .on_press(wk_leave.on_win(|w| w.focus_writing = false))
            .child(text(leave_lbl).font(theme.detail).color(theme.ink))
            .shrink_by(0.0)
        } else {
            let show_inspectors = !(prefs || tool || window.is_search_open());
            let mut tools = row()
                .key("titlebar-window-tools")
                .shrink_by(0.0)
                .gap(4.0)
                .items_center();
            if show_inspectors {
                tools = tools.child(crate::window::outline_inspector_button(
                    inspector_open,
                    theme,
                ));
            } else if prefs {
                // Keep trailing width constant while Settings overlays the stage so
                // the titlebar tab strip never jumps horizontally on open/close.
                tools = tools.child(
                    el().key("titlebar-inspector-placeholder")
                        .size(28.0, 28.0)
                        .shrink_by(0.0)
                        .a11y_hidden(),
                );
            }
            tools
        })
        .build(&kit)
}
pub(super) fn single_tab(window_view: &WindowView<'_>) -> bool {
    let window = window_view.window;
    let writing_or_settings = crate::workbench_chrome::actions::writing(window)
        || (window.settings_panel.is_open()
            && !window.syntax_studio.is_open()
            && matches!(
                window.sub.active_surface,
                crate::workbench_host::ActiveSurface::Document
            ));
    writing_or_settings
        && window.sub.dock.pane_count() == 1
        && window.sub.dock.active().is_some_and(|p| p.tab_count() <= 1)
        && window_view.tabs().tabs().len() <= 1
}

pub(crate) fn tab_is_title(v: &WindowView<'_>, id: DocumentId) -> bool {
    let w = v.window;
    crate::workbench_chrome::actions::writing(w)
        && w.focus_writing
        && w.sub.dock.pane_count() == 1
        && v.document_path(id).is_some_and(|p| p.is_markdown())
}

pub(super) fn tab_close_button(
    key: String,
    label: String,
    icon_color: Color,
    theme: WorkbenchTheme,
    on_press: impl Fn(&mut WorkbenchState, &mut rune::Tx) + 'static,
) -> El {
    button_base(key, label, theme)
        .size(18.0, 18.0)
        .shrink_by(0.0)
        .center()
        .radius(4.0)
        .press(theme.hover)
        .on_press(on_press)
        .child(
            rune::icon(&rune_kit::glyphs::CLOSE, 10.0)
                .color(icon_color)
                .a11y_hidden(),
        )
}

/// Give a long single title room without changing the fixed-width multi-tab strip.
pub(super) fn single_width(v: &WindowView<'_>, id: DocumentId) -> f32 {
    let path = v.document_path(id).map_or("", |path| path.as_str());
    let units: usize = path
        .rsplit('/')
        .take(2)
        .flat_map(str::chars)
        .map(|c| if c.is_ascii() { 7 } else { 13 })
        .sum();
    (units as f32 + 62.).clamp(TAB_ITEM_WIDTH, 294.)
}

/// Only repeated filenames need qualification. Sort by reversed components so
/// each path shares its longest suffix with one of its two neighbors. Borrow the
/// shortest distinguishing directory suffix even across split panes.
pub(crate) fn tab_parents<'a>(
    state: &'a WindowView<'_>,
) -> std::collections::BTreeMap<DocumentId, &'a str> {
    let mut parents = std::collections::BTreeMap::new();
    if state.tabs().tabs().len() < 2 || state.window.sub.session_mode.is_quick_note() {
        return parents;
    }
    let mut paths: Vec<_> = state
        .tabs()
        .tabs()
        .iter()
        .filter_map(|&id| Some((id, state.document_path(id)?.as_str())))
        .collect();
    paths.sort_unstable_by(|(_, a), (_, b)| a.rsplit('/').cmp(b.rsplit('/')));
    for pair in paths.windows(2) {
        let [(_, a), (_, b)] = pair else { continue };
        let shared = a
            .rsplit('/')
            .zip(b.rsplit('/'))
            .take_while(|(l, r)| l == r)
            .count();
        if shared == 0 {
            continue;
        }
        for &(id, path) in pair {
            let (dirs, _) = path.rsplit_once('/').unwrap_or(("", path));
            let parent = dirs
                .rmatch_indices('/')
                .nth(shared - 1)
                .map_or(dirs, |(i, _)| &dirs[i + 1..]);
            if !parent.is_empty()
                && parents
                    .get(&id)
                    .is_none_or(|prev: &&str| prev.len() < parent.len())
            {
                parents.insert(id, parent);
            }
        }
    }
    parents
}

pub(crate) fn tab_parent_label(name: &str, theme: WorkbenchTheme) -> El {
    text(format!("{name}  / "))
        .font(theme.detail)
        .color(theme.muted)
        .max_w(62.)
        .truncate()
}

pub(crate) fn note_label(
    state: &WindowView<'_>,
    slot: crate::dock::PaneSlotId,
    id: DocumentId,
    title: &str,
) -> El {
    if state.window.sub.session_mode.is_quick_note() {
        let first = state
            .document_and_pane_in_slot(Some(slot), id)
            .map(|(doc, _, _)| {
                doc.text()
                    .chunks()
                    .flat_map(str::chars)
                    .take_while(|c| *c != '\n')
                    .take(80)
                    .collect::<String>()
            })
            .unwrap_or_default();
        let summary = first.trim_start_matches('#').trim();
        text(if summary.is_empty() {
            crate::i18n::tr("shell.new_quick_note")
        } else {
            summary.to_owned()
        })
    } else if !single_tab(state)
        && let Some(short) = timestamp_tab(title)
    {
        text(short)
    } else {
        text(title)
    }
}

// Keep the disambiguating suffix inside a fixed-width tab. Hover still shows the path.
fn timestamp_tab(title: &str) -> Option<String> {
    let stem = title.strip_suffix(".md")?;
    let stamp = stem.get(..15)?;
    let suffix = stem.get(15..)?;
    if !suffix.is_empty() {
        let n = suffix.strip_prefix('-')?.parse::<u32>().ok()?;
        if !(2..=9999).contains(&n) || suffix != format!("-{n}") {
            return None;
        }
    }
    let time = chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d-%H%M").ok()?;
    Some(format!("{}{suffix}", time.format("%m-%d %H:%M")))
}

#[test]
fn timestamp_tabs_keep_sequence_numbers_and_ignore_other_titles() {
    assert_eq!(
        timestamp_tab("2026-12-13-0013-2.md").as_deref(),
        Some("12-13 00:13-2")
    );
    assert_eq!(
        timestamp_tab("2026-12-13-0013.md").as_deref(),
        Some("12-13 00:13")
    );
    assert_eq!(timestamp_tab("2026-12-13-0013-草稿.md"), None);
    assert_eq!(timestamp_tab("2026-12-13-2580.md"), None);
}
