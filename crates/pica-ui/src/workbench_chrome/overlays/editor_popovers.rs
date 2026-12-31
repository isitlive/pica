//! Glossary note actions, editor QuickFix popover, and fenced-code language picker.

#[allow(unused_imports)]
use super::super::{dock_view::*, modals::*, *};
#[allow(unused_imports)]
use super::{dialogs_status::*, tab_menus::*, *};
use crate::state::WinKey;

pub(super) fn open_glossary_note_path(
    state: &mut WorkbenchState,
    window_key: &str,
    path_str: &str,
    tx: &mut Tx,
) {
    let candidate = std::path::Path::new(path_str);
    if !candidate.is_absolute() {
        let _ = crate::workbench_host::open_workspace_path_interactive(
            state, window_key, path_str, false, tx,
        );
        return;
    }
    if let Ok(rel) = candidate.strip_prefix(state.workspace.root()) {
        let rel_posix = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
        let _ = crate::workbench_host::open_workspace_path_interactive(
            state, window_key, &rel_posix, false, tx,
        );
    } else if candidate.is_file() {
        crate::workbench_host::open_recent_path(state, window_key, candidate, tx);
    } else {
        let _ = tx.open_path(candidate);
    }
}

pub(super) fn toggle_glossary_note_mastered(
    state: &mut WorkbenchState,
    window_key: &str,
    path_str: &str,
    next_mastered: bool,
    tx: &mut Tx,
) {
    let root = state.workspace.root().to_path_buf();
    let global_dir = state
        .applied_settings(window_key)
        .glossary
        .global_dir_path();
    let abs = {
        let p = std::path::Path::new(path_str);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            root.join(p)
        }
    };
    match pica_workspace::GlossaryVault::set_mastered(&abs, Some(&root), next_mastered) {
        Ok(updated) => {
            for w in state.windows.values_mut() {
                w.sub
                    .schedule_glossary_reload(root.clone(), global_dir.clone());
                if let Some(pop) = w.sub.definition_popover_mut()
                    && let crate::definitions::DefinitionPopoverKind::GlossaryTerm {
                        term,
                        mastered,
                        ..
                    } = &mut pop.kind
                    && term.eq_ignore_ascii_case(&updated.term)
                {
                    *mastered = updated.mastered;
                }
            }
        }
        Err(err) => state.toast_error(window_key, err.to_string(), tx),
    }
}

pub(super) fn save_glossary_term_to_vault(
    state: &mut WorkbenchState,
    window_key: &str,
    term: &str,
    summary: &str,
    tx: &mut Tx,
) {
    let root = state.workspace.root().to_path_buf();
    let global_dir = state
        .applied_settings(window_key)
        .glossary
        .global_dir_path();
    let current_source = state
        .with_window(window_key, |w| w.active_document_id())
        .flatten()
        .and_then(|id| state.workspace.document_path(id))
        .map(|p| p.as_str().to_owned());
    match pica_workspace::GlossaryVault::upsert_term(
        &root,
        &pica_workspace::GlossaryUpsert {
            term: term.to_owned(),
            summary: summary.to_owned(),
            aliases: Vec::new(),
            tags: Vec::new(),
            sources: current_source.into_iter().collect(),
            mastered: None,
            body: None,
            dry_run: false,
        },
    ) {
        Ok(written) => {
            let toast_msg = crate::i18n::tr_fmt!("definitions.saved_to_vault_toast", term => written.record.term.clone());
            for w in state.windows.values_mut() {
                w.sub
                    .schedule_glossary_reload(root.clone(), global_dir.clone());
            }
            state.with_window_mut(window_key, |w| {
                if let Some(pop) = w.sub.definition_popover_mut()
                    && let crate::definitions::DefinitionPopoverKind::GlossaryTerm {
                        source,
                        vault_path,
                        mastered,
                        ..
                    } = &mut pop.kind
                {
                    *source = pica_markdown::GlossarySource::Workspace;
                    *vault_path =
                        written.record.relative_path.clone().or_else(|| {
                            Some(written.record.file_path.to_string_lossy().into_owned())
                        });
                    *mastered = written.record.mastered;
                }
                w.sub.toasts.push_success(toast_msg, tx.clock(), Some(tx));
            });
        }
        Err(err) => state.toast_error(window_key, err.to_string(), tx),
    }
}

/// Applies one editor QuickFix popover action against its recorded `(doc_id, pane_id)`,
/// enforcing read-only validation and routing unified post-commit mutation notification.
pub(crate) fn apply_editor_quickfix_popover(
    state: &mut WorkbenchState,
    window_key: &str,
    doc_id: pica_workspace::DocumentId,
    pane_id: pica_editor::PaneId,
    diag_idx: usize,
    fix_index: usize,
) -> Option<
    Result<(pica_buffer::Revision, pica_buffer::BufferOffset), crate::problems::QuickFixError>,
> {
    let res = state.with_window_ctx(window_key, |ctx| {
        ctx.window.sub.problems.apply_active_quickfix_in_pane(
            ctx.workspace,
            doc_id,
            pane_id,
            diag_idx,
            fix_index,
        )
    });
    if matches!(res, Some(Ok(_))) {
        state.notify_document_mutated(window_key, doc_id);
    }
    res
}

pub(super) const CODE_BLOCK_LANGUAGES: &[(&str, &str)] = &[
    ("", ""),
    ("rust", "Rust"),
    ("typescript", "TypeScript"),
    ("javascript", "JavaScript"),
    ("python", "Python"),
    ("bash", "Bash"),
    ("json", "JSON"),
    ("yaml", "YAML"),
    ("toml", "TOML"),
    ("html", "HTML"),
    ("css", "CSS"),
    ("sql", "SQL"),
    ("go", "Go"),
    ("c", "C"),
    ("cpp", "C++"),
    ("java", "Java"),
    ("markdown", "Markdown"),
    ("mermaid", "Mermaid"),
    ("diff", "Diff"),
    ("latex", "LaTeX"),
];

pub(super) fn apply_code_language_choice(
    state: &mut WorkbenchState,
    window_key: &str,
    doc_id: DocumentId,
    block_index: usize,
    rel_offset: usize,
    language: &str,
    tx: &mut Tx,
) {
    let clean: String = language
        .trim()
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '`')
        .collect();
    state.with_window_mut(window_key, |w| w.sub.clear_popover());
    let _ = crate::state::WindowHost::route(state, window_key, |w| {
        if w.active_document() != Some(doc_id) {
            return;
        }
        let target_offset = w.workspace.document(doc_id).and_then(|doc| {
            let start = doc.syntax().top_level_range(block_index)?.start.get();
            let end = doc.text().end().get();
            Some(pica_buffer::BufferOffset::new(
                start.saturating_add(rel_offset).min(end),
            ))
        });
        if let Some(off) = target_offset {
            let _ = w.set_code_block_language_at(off, &clean);
        } else {
            let _ = w.set_code_block_language(&clean);
        }
    });
    state.with_window_mut(window_key, |w| {
        w.sub.clear_popover();
        crate::window::shortcuts::restore_surface_focus(w, tx);
    });
}

pub(super) fn mount_code_lang_popover(
    popover: &crate::workbench_host::CodeLanguagePopover,
    wk: &WinKey,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    let query = popover.filter.text.trim().to_ascii_lowercase();
    let plain_label = tr("code.language_plain");
    let current_lower = popover.current_language.trim().to_ascii_lowercase();

    let mut filtered: Vec<(String, String)> = CODE_BLOCK_LANGUAGES
        .iter()
        .filter_map(|&(id, label)| {
            let display = if id.is_empty() {
                plain_label.clone()
            } else {
                label.to_owned()
            };
            (query.is_empty()
                || id.contains(&query)
                || display.to_ascii_lowercase().contains(&query))
            .then(|| (id.to_owned(), display))
        })
        .collect();

    if !query.is_empty()
        && !filtered.iter().any(|(id, _)| id == &query)
        && !query.contains(char::is_whitespace)
    {
        filtered.push((query.clone(), query.clone()));
    }

    let doc_id = popover.doc_id;
    let block_index = popover.block_index;
    let rel_offset = popover.rel_offset;
    let first_choice = filtered
        .first()
        .map(|(id, _)| id.clone())
        .unwrap_or_else(|| query.clone());

    let search_input = rune::text_input(&popover.filter, theme.ui)
        .key("code-lang-filter-input")
        .label(tr("code.change_language"))
        .placeholder(tr("code.language_search_placeholder"), theme.muted)
        .single_line()
        .w_full()
        .h(28.0)
        .px(8.0)
        .color(theme.ink)
        .caret(theme.accent, theme.selection)
        .radius(6.0)
        .fill(theme.sunken)
        .border(1.0, theme.rule)
        .on_edit(wk.lens(|w| {
            &mut w
                .sub
                .code_lang_popover_mut()
                .unwrap_or_else(|| unreachable!("code lang popover open"))
                .filter
        }))
        .on_submit(wk.on_tx(move |s, k, tx| {
            apply_code_language_choice(s, k, doc_id, block_index, rel_offset, &first_choice, tx);
        }));

    let mut list = col()
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec::default())
        .px(4.0)
        .py(4.0)
        .gap(2.0);
    for (lang_id, display) in filtered {
        let is_current = lang_id == current_lower;
        let opt_key = if lang_id.is_empty() {
            "code-lang-opt-plain".to_owned()
        } else {
            format!("code-lang-opt-{lang_id}")
        };
        let lang_cb = lang_id.clone();
        list = list.child(
            row()
                .key(opt_key)
                .role("option")
                .label(display.clone())
                .focusable(true)
                .w_full()
                .min_w(0.0)
                .px(8.0)
                .py(5.0)
                .gap(8.0)
                .items_center()
                .justify_between()
                .radius(5.0)
                .cursor(Cursor::Pointer)
                .fill(if is_current {
                    theme.active_tab
                } else {
                    Color::TRANSPARENT
                })
                .hover_fill(theme.hover)
                .on_press(wk.on_tx(move |s, k, tx| {
                    apply_code_language_choice(s, k, doc_id, block_index, rel_offset, &lang_cb, tx);
                }))
                .child(
                    row()
                        .gap(6.0)
                        .items_center()
                        .min_w(0.0)
                        .grow(1.0)
                        .child(
                            text(display)
                                .font(theme.ui)
                                .color(theme.ink)
                                .truncate()
                                .min_w(0.0)
                                .shrink(),
                        )
                        .child(
                            text(if lang_id.is_empty() {
                                String::new()
                            } else {
                                lang_id
                            })
                            .font(theme.mono_xs)
                            .color(theme.muted)
                            .shrink_by(0.0),
                        ),
                )
                .child(
                    text(if is_current { "✓" } else { "" })
                        .font(theme.detail)
                        .color(theme.accent)
                        .shrink_by(0.0)
                        .a11y_hidden(),
                ),
        );
    }

    let search_header = col()
        .w_full()
        .px(8.0)
        .py(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.5))
        .child(search_input);

    anchored_menu_overlay(
        AnchoredMenuConfig {
            backdrop_key: "code-lang-popover-scrim",
            card_key: "code-lang-popover",
            role: "dialog",
            label: tr("code.change_language"),
            anchor_key: &popover.anchor_key,
            align: rune::Align::Start,
            width: 236.0,
            max_width: Some(260.0),
            radius: 10.0,
            scroll_key: "code-lang-list",
            scrollbar_key: "code-lang-scrollbar",
            max_height: 260.0,
            absorb_card_press: true,
        },
        Some(search_header),
        list,
        theme,
        wk.on_win_tx(|w, tx| {
            w.sub.clear_popover();
            crate::window::shortcuts::restore_surface_focus(w, tx);
        }),
        overlays,
    );
}

/// Mounts the anchored Document Location Line Bookmarks popover.
pub(super) fn mount_bookmarks_popover_overlay(
    window_view: &WindowView<'_>,
    popover: &crate::bookmarks::BookmarksPopoverState,
    wk: &WinKey,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    let window = window_view.window;
    let Some(doc_id) = window.active_document_id() else {
        return;
    };
    let Some((doc, pane)) = window_view.document_and_pane(doc_id) else {
        return;
    };
    let bookmarks = crate::workbench_host::resolved_bookmarks_for_doc(window, doc_id, doc);
    let caret_line = doc
        .text()
        .offset_to_point(pane.selections().primary().head)
        .row as usize
        + 1;
    let last_id = window
        .sub
        .doc_ephemeral(doc_id)
        .and_then(|e| e.last_bookmark_id.as_deref());
    crate::bookmarks::view::mount_bookmarks_popover::<WorkbenchState>(
        &popover.anchor_key,
        &bookmarks,
        caret_line,
        popover.selected,
        last_id,
        theme,
        wk.on_action_tx(crate::workbench_host::dispatch_bookmark_ui_action),
        overlays,
    );
}

/// Mounts the zero-shift floating Find bar (`⌘F`) pinned top-right inside the document stage.
pub(super) fn mount_floating_find_bar(
    window_view: &WindowView<'_>,
    cx: &mut Cx<WorkbenchState>,
    overlays: &mut Vec<El>,
) {
    let window = window_view.window;
    let menubar_mounted = !cfg!(target_os = "macos")
        && ((!crate::workbench_chrome::actions::writing(window)
            && !crate::workbench_chrome::actions::tool_tab(&effective_surface(window))
            && !window.is_search_open())
            || window.menu_expanded);
    let menubar_h = if menubar_mounted { 28.0 } else { 0.0 };
    let (_, stage_inset_r, _, _) = width::document_stage_insets(window);
    // Use the document header and the existing margin above the first
    // line. Give the fields a little more room on narrow sheets.
    let top = crate::window::titlebar_band_height(cx.chrome_insets()) + menubar_h;
    let width = width::dock_width(window);
    let inset = ((width - 312.) * 0.5).clamp(4., 14.);
    let right = crate::workbench_chrome::right_inspector_width(window) + stage_inset_r + inset;
    let max_width = if crate::workbench_chrome::actions::focused(window) {
        760.
    } else {
        560.
    };
    let w = (width - inset * 2.0).clamp(280.0, max_width);
    overlays.push(crate::view::find_view(window_view, cx, w).w(w).pin(
        None,
        Some(top),
        Some(right),
        None,
    ));
}

/// Mounts the unified Agent Center popover (permission toggle + pending changes list),
/// anchored above the floating review dock when triggered from there, or above the
/// status bar's Agent button otherwise.
pub(super) fn mount_agent_center_popover(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    window_key: &str,
    wk: &WinKey,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    let window = window_view.window;
    let on_doc = !is_primary_overlay_open(window)
        && effective_surface(window) == ActiveSurface::Document
        && window.pane.tabs().active().is_some();
    let anchor_review = window.sub.agent_center_anchor_review_bar()
        && on_doc
        && crate::view::should_show_unified_review_bar(state);
    let (anchor_key, align) = if anchor_review {
        (crate::view::REVIEW_CHANGES_TRIGGER_KEY, rune::Align::Start)
    } else {
        (crate::status_chrome::STATUS_AGENT_KEY, rune::Align::End)
    };
    let k_close = wk.clone();
    if anchor_review {
        overlays.push(
            rune_kit::scrim_tx("agent-center-scrim", move |s: &mut WorkbenchState, tx| {
                s.with_window_mut(&k_close, |w| {
                    w.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                });
            })
            .anchored_backdrop(anchor_key)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT),
        );
    } else {
        overlays.push(crate::ui_kit::status_bar_popover_scrim(
            "agent-center-scrim",
            move |s: &mut WorkbenchState, tx| {
                s.with_window_mut(&k_close, |w| {
                    w.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                });
            },
        ));
    }
    overlays.push(crate::view::build_agent_center_popover(
        state, window_key, anchor_key, align, theme,
    ));
}

pub(super) fn mount_editor_popovers_and_bars(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    active_modal: Option<crate::ui_layers::ActiveModalLayer>,
    active_popover: Option<crate::ui_layers::ActivePopoverLayer>,
    theme: WorkbenchTheme,
    overlays: &mut Vec<El>,
) {
    use crate::ui_layers::{ActiveModalLayer, ActivePopoverLayer};
    let window = window_view.window;
    // Z-axis In-App Floating Rich Block Draft Editor (Math, Mermaid)
    if active_modal == Some(ActiveModalLayer::RichBlockEditor) {
        crate::rich_editor::view::mount_rich_block_editor_overlay(
            state,
            window_view,
            wk,
            theme,
            overlays,
        );
    }
    // Document Location Breadcrumb Sibling Switcher Popover
    if active_popover == Some(ActivePopoverLayer::LocationSiblings)
        && let Some(popover) = window.sub.location_siblings()
    {
        mount_location_siblings_popover(popover, wk, theme, overlays);
    }
    // Code Block Language Picker Popover
    if active_popover == Some(ActivePopoverLayer::CodeLang)
        && let Some(popover) = window.sub.code_lang_popover()
    {
        mount_code_lang_popover(popover, wk, theme, overlays);
    }
    // Document Location Line Bookmarks Popover
    if active_popover == Some(ActivePopoverLayer::Bookmarks)
        && let Some(popover) = window.sub.bookmarks_popover()
    {
        mount_bookmarks_popover_overlay(window_view, popover, wk, theme, overlays);
    }
    // Anchored Image Properties Popover
    if active_popover == Some(ActivePopoverLayer::ImageProps)
        && let Some(popover) = window.sub.image_props_popover()
    {
        crate::image_popover::mount_image_props_popover(popover, wk, theme, overlays);
    }
    // Inline `/` Slash Block-Insert Menu (IME-safe caret-anchored popover)
    if active_popover == Some(ActivePopoverLayer::SlashMenu) {
        crate::slash_menu::view::mount_slash_menu_popover(window_view, wk, theme, overlays);
    }
}
