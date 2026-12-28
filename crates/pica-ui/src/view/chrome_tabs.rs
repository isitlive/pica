//! Titlebar tab pills, palette/find chrome, smooth caret scrolling, and search/outline panels.

#[allow(unused_imports)]
use super::{blocks::*, document::*, launcher::*, leaves::*, *};

pub(crate) fn palette_view(state: &WindowView<'_>, cx: &mut Cx<WorkbenchState>) -> El {
    let key = cx
        .window_key()
        .unwrap_or(crate::state::MAIN_WINDOW_KEY)
        .to_owned();
    crate::commands::view(
        state,
        &state.window.palette,
        cx,
        move |state| {
            state
                .palette_mut(&key)
                .unwrap_or_else(|| unreachable!("view's Rune window exists"))
        },
        |state, effect, tx| state.command_effect(effect, tx),
    )
}

pub(crate) fn find_view(state: &WindowView<'_>, cx: &mut Cx<WorkbenchState>) -> El {
    if !state.window.find.is_open() {
        return el();
    }
    let key = cx
        .window_key()
        .unwrap_or(crate::state::MAIN_WINDOW_KEY)
        .to_owned();
    fn action(
        state: &mut WorkbenchState,
        tx: &mut rune::Tx,
        operation: impl FnOnce(&mut crate::state::WindowViewMut<'_>) -> bool,
    ) {
        let window_key = WorkbenchState::event_key(tx).to_owned();
        if state.route(&window_key, operation).unwrap_or(false) {
            scroll_to_caret_smooth(state, &window_key, tx);
        }
    }
    fn close(state: &mut WorkbenchState, tx: &mut rune::Tx) {
        let key = WorkbenchState::event_key(tx).to_owned();
        if state
            .route(&key, |view| {
                view.close_find();
                crate::window::shortcuts::restore_surface_focus(view.window, tx);
            })
            .is_none()
        {
            tx.focus(EDITOR_KEY, false);
        }
    }
    crate::find::view(
        &state.window.find,
        state.projection().is_some_and(|mode| mode.is_read_only()),
        crate::settings_host::applied_theme(state, cx.system_dark()),
        move |state| {
            state
                .find_mut(&key)
                .unwrap_or_else(|| unreachable!("view's Rune window exists"))
        },
        crate::find::FindActions::new(
            |state, tx| action(state, tx, |state| state.find(crate::find::FindStep::Next)),
            |state, tx| {
                action(state, tx, |state| {
                    state.find(crate::find::FindStep::Previous)
                })
            },
            |state, tx| {
                let window_key = WorkbenchState::event_key(tx).to_owned();
                if state
                    .route(&window_key, |s| s.replace_match_tx(false, tx))
                    .unwrap_or(false)
                {
                    scroll_to_caret_smooth(state, &window_key, tx);
                }
            },
            |state, tx| {
                let window_key = WorkbenchState::event_key(tx).to_owned();
                if state
                    .route(&window_key, |s| s.replace_match_tx(true, tx))
                    .unwrap_or(false)
                {
                    scroll_to_caret_smooth(state, &window_key, tx);
                }
            },
            |state, tx| action(state, tx, |state| state.find(crate::find::FindStep::Search)),
            close,
        ),
    )
}

/// Smoothly glides the document viewport to center the active caret when offscreen,
/// transparently mounting the target virtual row first for long virtualized documents.
pub(crate) fn scroll_to_caret_smooth(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut rune::Tx,
) {
    state.route(window_key, |w| {
        let prefix = w.window.active_pane_key_prefix();
        let scroll_key = w.window.active_scroll_key();
        if let Some(id) = w.active_document()
            && let Some((doc, pane)) = w.document_and_pane(id)
            && (pane.projection().is_read_only() || !pane.selections().primary().is_empty())
            && let Some(index) = doc
                .syntax()
                .top_level_index_at(pane.selections().primary().start())
        {
            // In Reading there is no insertion bar. Resolve the selected text
            // inside its row, including a match deep in one wrapped paragraph.
            let row = scrollable_block_key_for_window(
                &prefix,
                w.window,
                id,
                index,
                doc.syntax().top_level_count(),
            );
            tx.scroll_center_highlight_unless_visible_in(
                scroll_key.clone(),
                row,
                format!("{prefix}{SELECTION_MARK}"),
            );
            // Revealing a match inside a two-axis table scrolls that grid.
            // Its last row can still sit under the document's edge fade.
            if let Some((pica_markdown::SyntaxKind::Table, range)) =
                doc.syntax().top_level_spans_from(index).next()
            {
                let stable_id = w.window.virtual_height_table.borrow().stable_id(id, index);
                let table = crate::rich_islands::table::table_element_key_with_stable(
                    doc.syntax(),
                    range.start,
                    Some(stable_id),
                );
                tx.scroll_center_unless_visible_in(scroll_key, format!("{prefix}{table}-scroll"));
            }
            return;
        }
        if let Some(row) = crate::editor_motion::active_caret_vrow_key(w) {
            tx.scroll_center_unless_visible_in(scroll_key.clone(), row);
        }
        tx.scroll_center_unless_visible_in(scroll_key, EDITOR_CARET);
    });
}

/// Unconditionally centers the active caret (mounting its virtual row first on
/// virtualized documents) in the vertical middle of `"document-scroll"`.
pub(crate) fn scroll_to_caret_center_always(
    state: &mut WorkbenchState,
    window_key: &str,
    tx: &mut rune::Tx,
) {
    scroll_to_review_target(state, window_key, None, None, tx);
}

/// Unconditionally centers an inline review hunk, multi-agent merge conflict,
/// or active caret in the vertical middle of `"document-scroll"`.
///
/// Layered target resolution guarantees scrolling ALWAYS lands on the modified
/// location even when:
/// - the editor was unfocused (`EDITOR_CARET` not previously mounted),
/// - the pane is in read-only Reading mode,
/// - the document is virtualized (>64 blocks) with the hunk offscreen,
/// - multiple hunks share one top-level block, or
/// - the change lives inside a non-text block (code/math/mermaid/frontmatter).
pub(crate) fn scroll_to_review_target(
    state: &mut WorkbenchState,
    window_key: &str,
    target: Option<(
        crate::agent_inline_review::ReviewNavTarget,
        std::ops::Range<pica_buffer::BufferOffset>,
    )>,
    block_first_hunk_id: Option<u64>,
    tx: &mut rune::Tx,
) {
    let resolved = state
        .route(window_key, |w| {
            let prefix = w.window.active_pane_key_prefix();
            let scroll_key = w.window.active_scroll_key();
            let doc_id = w.active_document()?;
            let doc = w.workspace.document(doc_id)?;
            let pane_id = w.window.active_pane_id(doc_id)?;
            let pane = doc.pane(pane_id)?;
            let is_read_only = pane.projection().is_read_only();
            let block_count = doc.syntax().top_level_count();
            let anchor_idx = if let Some((_, ref range)) = target {
                crate::view::blocks::range_anchor_block(doc, range)
            } else {
                let head = pane
                    .marked_range()
                    .map_or(pane.selections().primary().head, |r| r.start);
                doc.syntax()
                    .top_level_index_at(head)
                    .unwrap_or_else(|| block_count.saturating_sub(1))
            };
            let vrow_key =
                crate::view::virtual_row_key_for_window(w.window, doc_id, anchor_idx, block_count)
                    .map(|k| format!("{prefix}{k}"));
            let block_el_key = format!(
                "{prefix}{}",
                crate::view::block_key_for_window(w.window, doc_id, anchor_idx)
            );
            let mut card_keys: Vec<String> = Vec::new();
            let wants_caret = match target {
                Some((crate::agent_inline_review::ReviewNavTarget::Conflict(cid), _)) => {
                    card_keys.push(format!("{prefix}agent-conflict-card-{cid}"));
                    false
                }
                Some((crate::agent_inline_review::ReviewNavTarget::Hunk(hid), _)) => {
                    if let Some(first_id) = block_first_hunk_id
                        && first_id != hid
                    {
                        card_keys.push(format!("{prefix}agent-hunk-card-{first_id}"));
                    }
                    card_keys.push(format!("{prefix}agent-hunk-card-{hid}"));
                    !is_read_only
                }
                Some((
                    crate::agent_inline_review::ReviewNavTarget::ProposalEdit {
                        proposal_id,
                        edit_index,
                    },
                    _,
                )) => {
                    card_keys.push(format!(
                        "{prefix}agent-proposal-card-{proposal_id}-{edit_index}"
                    ));
                    !is_read_only
                }
                Some((crate::agent_inline_review::ReviewNavTarget::ProposalFile(_), _)) => {
                    !is_read_only
                }
                None => !is_read_only,
            };
            Some((scroll_key, vrow_key, block_el_key, card_keys, wants_caret))
        })
        .flatten();
    if let Some((scroll_key, vrow_key, block_el_key, card_keys, wants_caret)) = resolved {
        if let Some(vrow) = vrow_key {
            // Mount the offscreen virtual row synchronously first so subsequent
            // exact reveals resolve live cards / caret inside that row.
            tx.scroll_center_in_instant(scroll_key.clone(), vrow);
        }
        tx.scroll_center_in(scroll_key.clone(), block_el_key);
        for card_key in card_keys {
            tx.scroll_center_in(scroll_key.clone(), card_key);
        }
        if wants_caret {
            tx.scroll_center_in(scroll_key, EDITOR_CARET);
        }
    } else {
        tx.scroll_into_view(EDITOR_CARET);
    }
}

/// The outline already addresses the mounted note. Navigating between
/// headings must not re-open a file, pin a preview or allocate a new pane.
fn open_heading_request(
    state: &mut WorkbenchState,
    request: OpenRequest,
    tx: &mut rune::Tx,
) -> Result<(), WorkbenchError> {
    let key = WorkbenchState::event_key(tx).to_owned();
    let active_id = state
        .windows
        .get(&key)
        .and_then(|w| w.active_document_id())
        .filter(|&id| state.workspace.document_path(id) == Some(&request.path));
    if let Some(doc_id) = active_id {
        crate::workbench_host::record_current_nav_place(state, &key);
        if let Some(w) = state.windows.get_mut(&key) {
            w.sub.begin_navigation();
        }
        if let Some(range) = request.range {
            crate::workbench_host::unfold_enclosing_at_offset(state, &key, doc_id, range.start);
            state.route(&key, |w| w.select_buffer_range(range.clone(), false));
            let dest_path = state
                .workspace
                .document_path(doc_id)
                .map(|p| p.as_str().to_owned());
            if let Some(path) = dest_path {
                state.with_window_mut(&key, |w| {
                    w.sub.dock.history.visit(crate::dock::NavPlace::Document {
                        path,
                        offset: range.start.get(),
                    });
                });
            }
        }
        tx.focus(state.active_editor_key(&key), false);
        scroll_to_caret_smooth(state, &key, tx);
    }
    Ok(())
}

fn report(state: &mut WorkbenchState, message: String, tx: &mut rune::Tx) {
    let key = WorkbenchState::event_key(tx).to_owned();
    state.toast_error(&key, message, tx);
}

/// The workspace search section: shown while `search_open` or Search tab active.
pub(crate) fn search_section(state: &WindowView<'_>, cx: &mut Cx<WorkbenchState>, key: &str) -> El {
    let window_key = key.to_owned();
    el().key("search-section")
        .grow(2.0)
        .min_h(0.0)
        .w_full()
        .on_key_preview(|state: &mut WorkbenchState, event: &rune::KeyEvent, tx| {
            let primary = if cfg!(any(target_os = "macos", target_os = "ios")) {
                event.mods.cmd
            } else {
                event.mods.ctrl
            };
            if event.key == rune::Key::Enter && (primary || event.mods.alt) {
                let key = WorkbenchState::event_key(tx).to_owned();
                let req = state
                    .windows
                    .get(&key)
                    .and_then(|w| w.search_host.search().selected_request());
                if let Some(req) = req {
                    let _ = crate::workbench_host::comparison::open(state, &key, &req, true, tx);
                    return true;
                }
            }
            if event.key != rune::Key::Escape {
                return false;
            }
            let key = WorkbenchState::event_key(tx).to_owned();
            state.route(&key, |view| {
                let w = &mut view.window;
                if let Some((was_collapsed, prev_tab)) = w.search_prev_sidebar.take() {
                    w.sub.sidebar_tab = prev_tab;
                    w.sub.sidebar_collapsed = was_collapsed;
                } else {
                    w.sub.sidebar_tab = SidebarTab::Files;
                    w.sub.sidebar_collapsed = true;
                }
                if w.settings_panel.is_open() {
                    w.settings_panel.show_files = false;
                    tx.focus("settings-search", false);
                } else {
                    tx.focus(w.active_editor_key(), false);
                }
            });
            true
        })
        .child(workspace_search::search_view_with_palette(
            state.window.search_host.search(),
            workspace_search::SearchPalette::from_theme(crate::settings_host::applied_theme(
                state,
                cx.system_dark(),
            )),
            move |state| {
                state
                    .search_mut(&window_key)
                    .unwrap_or_else(|| unreachable!("view's Rune window exists"))
            },
            |state, tx| {
                let key = WorkbenchState::event_key(tx).to_owned();
                state.route(&key, |window| {
                    window.window.search_host.schedule_search(window.workspace);
                });
            },
            |state, request, tx| {
                let key = WorkbenchState::event_key(tx).to_owned();
                crate::workbench_host::comparison::open(state, &key, &request, false, tx)
            },
            report,
        ))
}

/// Fast non-cryptographic fingerprint for memoizing unchanged blocks and outline rows.
pub(super) fn fast_hash_bytes(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The outline section: tracks the active document and renders inline LaTeX math
/// inside headings using the active document's canonical CST.
pub(crate) fn outline_section(
    host: &WorkbenchState,
    state: &WindowView<'_>,
    cx: &mut Cx<WorkbenchState>,
    window_key: &str,
) -> El {
    let outline = state.window.search_host.outline();
    let math_enabled = true;
    let dark = crate::settings::resolved_dark(
        crate::settings_host::applied_theme_preference(state),
        cx.system_dark(),
    );
    let outline_palette = workspace_search::SearchPalette::from_theme(
        crate::settings_host::applied_theme(state, cx.system_dark()),
    );
    let scale = state.window.display_scale.max(1.0);
    let active_doc = state.active_document().and_then(|id| {
        let path = state.document_path(id)?;
        (outline.path() == Some(path)).then(|| state.workspace.document(id))?
    });

    // Fingerprint only heading levels & titles (not shifting byte ranges) so typing
    // in body paragraphs skips rebuilding & re-shaping all outline rows even after
    // background outline refreshes land; clicks resolve fresh ranges dynamically.
    let mut entries_hash: u64 = 0xcbf2_9ce4_8422_2325;
    for entry in outline.entries() {
        entries_hash ^= u64::from(entry.level);
        entries_hash = entries_hash.wrapping_mul(0x0100_0000_01b3);
        entries_hash ^= fast_hash_bytes(entry.title.as_bytes());
        entries_hash = entries_hash.wrapping_mul(0x0100_0000_01b3);
    }
    let phase_tag: u8 = match outline.phase() {
        workspace_search::OutlinePhase::Idle => 0,
        workspace_search::OutlinePhase::Loading => 1,
        workspace_search::OutlinePhase::Ready => 2,
        workspace_search::OutlinePhase::Failed(_) => 3,
        workspace_search::OutlinePhase::Cancelled => 4,
    };
    let path_hash = outline
        .path()
        .map_or(0_u64, |p| fast_hash_bytes(p.as_str().as_bytes()));
    let math_epoch = if math_enabled && active_doc.is_some() {
        Some(host.app.islands.math.ready_epoch())
    } else {
        None
    };
    let memo_id = format!("outline-section-memo-{window_key}");
    let memo_ver = (
        host.app.locale.epoch(),
        path_hash,
        phase_tag,
        outline.entries().len(),
        entries_hash,
        dark,
        host.app.theme_epoch,
        math_epoch,
        scale.to_bits(),
    );

    let applied_theme = crate::settings_host::applied_theme(state, cx.system_dark());
    let bookmarks_strip = state.active_document().and_then(|doc_id| {
        let (doc, pane) = state.document_and_pane(doc_id)?;
        let list = crate::workbench_host::resolved_bookmarks_for_doc(state.window, doc_id, doc);
        let caret_line = doc
            .text()
            .offset_to_point(pane.selections().primary().head)
            .row as usize
            + 1;
        let last_id = state
            .window
            .sub
            .doc_ephemeral(doc_id)
            .and_then(|e| e.last_bookmark_id.as_deref());
        let wk = WinKey::new(window_key);
        crate::bookmarks::view::outline_bookmarks_strip::<WorkbenchState>(
            &list,
            caret_line,
            last_id,
            applied_theme,
            wk.on_action_tx(crate::workbench_host::dispatch_bookmark_ui_action),
        )
    });

    let mut out = col().key("outline-section").grow(1.0).min_h(0.0).w_full();
    if let Some(strip) = bookmarks_strip {
        out = out.child(strip);
    }
    out.child(rune::region_with(&memo_id, memo_ver, || {
        let math_ctx =
            active_doc
                .filter(|_| math_enabled)
                .map(|doc| workspace_search::OutlineMathContext {
                    rope: doc.text(),
                    tree: doc.syntax(),
                    math: &host.app.islands.math,
                    scale,
                });
        el().grow(1.0).min_h(0.0).w_full().child(
            workspace_search::outline_view_with_palette_dynamic(
                outline,
                outline_palette,
                math_ctx,
                |state: &mut WorkbenchState, tx| {
                    let key = WorkbenchState::event_key(tx).to_owned();
                    state.route(&key, |window| {
                        let active = window
                            .active_document()
                            .and_then(|id| window.document_path(id))
                            .cloned();
                        window
                            .window
                            .search_host
                            .refresh_outline(window.workspace, active.as_ref());
                    });
                },
                open_heading_request,
                report,
                |state: &WorkbenchState, index: usize, tx: &rune::Tx| {
                    let key = WorkbenchState::event_key(tx);
                    let w = state.windows.get(key)?;
                    let live_outline = w.search_host.outline();
                    let path = live_outline.path()?.clone();
                    let entry = live_outline.entries().get(index)?;
                    Some(OpenRequest::new(path, Some(entry.caret_range())))
                },
            ),
        )
    }))
}

// ── tab_pills.rs ─────────────────────────────────────────────────────────────────
// Fixed-width document & surface tab pills rendered inside the titlebar strip.

/// Fixed tab width so adjacent tabs never overlap and left-aligned close buttons
/// line up at the exact same horizontal coordinate for rapid consecutive closing.
pub(in crate::view) const TAB_ITEM_WIDTH: f32 = 158.0;

#[allow(clippy::too_many_arguments)]
pub(in crate::view) fn tab_view(
    state: &WindowView<'_>,
    window_key: &str,
    slot: crate::dock::PaneSlotId,
    id: DocumentId,
    qualifier: Option<&str>,
    active: bool,
    is_preview: bool,
    index: usize,
    theme: WorkbenchTheme,
) -> El {
    let unknown = crate::i18n::tr("a11y.unknown_document");
    let path = state
        .document_path(id)
        .map_or(unknown.as_str(), |path| path.as_str());
    let title = state
        .document_path(id)
        .map_or(unknown.as_str(), |path| path.file_name());
    let dirty = state.document_is_dirty(id).unwrap_or(false);
    let tc = theme.tab_chrome(active);
    let title_font = theme.tab_label_font(active, is_preview);
    let wk = WinKey::new(window_key);
    let wk_ctx = wk.clone();
    let close_btn = titlebar::tab_close_button(
        close_key(id),
        crate::i18n::tr_fmt!("a11y.close_tab", name=>path),
        tc.close_icon,
        theme,
        move |state, tx| {
            let key = WorkbenchState::event_key(tx).to_owned();
            let _ = crate::workbench_host::request_dirty_guarded_action(
                state,
                &key,
                crate::workbench_host::PendingDirtyAction::CloseDocument(id),
                tx,
            );
        },
    );
    let mut label = titlebar::note_label(state, slot, id, title);
    let is_title = active && titlebar::tab_is_title(state, id);
    let parent = (is_title && titlebar::single_tab(state))
        .then(|| {
            path.rsplit_once('/')
                .map(|(dir, _)| dir.rsplit('/').next().unwrap_or(dir))
        })
        .flatten()
        .or(qualifier);
    if is_title {
        label = label.key("document-title");
    }
    let tab = row()
        .key(tab_key(id))
        .help(path.to_owned())
        .role("tab")
        .label(format!(
            "{path}{}{}",
            if dirty {
                crate::i18n::tr("a11y.unsaved_suffix")
            } else {
                String::new()
            },
            if is_preview {
                crate::i18n::tr("a11y.preview_suffix")
            } else {
                String::new()
            }
        ))
        .checked(active)
        .position_in_set(index + 1, state.tabs().tabs().len())
        .focusable(true)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .pl(2.0)
        .pr(8.0)
        .gap(5.0)
        .items_center()
        .clip_rounded(0.0)
        .focus_ring(1.5, 1.0, focus_color(theme))
        .on_press(move |state: &mut WorkbenchState, tx: &mut rune::Tx| {
            let key = WorkbenchState::event_key(tx).to_owned();
            // Clicking an already-active preview tab pins it permanently.
            if active && is_preview {
                crate::workbench_host::keep_preview_tab(
                    state,
                    &key,
                    slot,
                    &crate::dock::PaneTab::Document(id),
                );
            }
            crate::workbench_host::activate_pane_tab(
                state,
                &key,
                slot,
                &crate::dock::PaneTab::Document(id),
                tx,
            );
        })
        .on_secondary_press(move |s: &mut WorkbenchState, pos, _tx| {
            crate::workbench_host::open_tab_context_menu(
                s,
                &wk_ctx,
                slot,
                crate::dock::PaneTab::Document(id),
                [pos.x, pos.y],
            );
        })
        .children(parent.map(|name| titlebar::tab_parent_label(name, theme)))
        .child(
            label
                .font(title_font)
                .color(tc.label)
                .grow(1.0)
                .min_w(0.0)
                .truncate()
                .a11y_hidden(),
        )
        .child(
            el().key(tab_dirty_key(id))
                .size(5.0, 5.0)
                .shrink_by(0.0)
                .radius(3.0)
                .fill(if dirty {
                    theme.accent
                } else {
                    Color::TRANSPARENT
                })
                .label(crate::i18n::tr(if dirty {
                    "a11y.unsaved"
                } else {
                    "a11y.saved"
                })),
        );
    let mut pill = row()
        .key(tab_item_key(id))
        .w(if titlebar::single_tab(state) {
            titlebar::single_width(state, id)
        } else if qualifier.is_some() {
            TAB_ITEM_WIDTH + 54.
        } else {
            TAB_ITEM_WIDTH
        })
        .shrink_by(0.0)
        .h(26.0)
        .pl(4.0)
        .gap(2.0)
        .items_center()
        .radius(6.0)
        .clip_rounded(6.0)
        .motion(rune::Spring::NONE)
        .cursor(Cursor::Pointer)
        .fill(tc.fill)
        .hover(tc.hover)
        .on_middle_press(move |state: &mut WorkbenchState, tx: &mut rune::Tx| {
            let key = WorkbenchState::event_key(tx).to_owned();
            let _ = crate::workbench_host::request_dirty_guarded_action(
                state,
                &key,
                crate::workbench_host::PendingDirtyAction::CloseDocument(id),
                tx,
            );
        })
        .child(close_btn)
        .child(tab);
    if let Some((oy, blur, color)) = tc.shadow {
        pill = pill.shadow(oy, blur, color);
    }
    pill
}

pub(in crate::view) fn surface_tab_view(
    state: &WindowView<'_>,
    window_key: &str,
    slot: crate::dock::PaneSlotId,
    tab: &crate::dock::PaneTab,
    active: bool,
    is_preview: bool,
    theme: WorkbenchTheme,
) -> El {
    let title = pane_tab_title(state, tab);
    let tc = theme.tab_chrome(active);
    let title_font = theme.tab_label_font(active, is_preview);
    let wk = WinKey::new(window_key);
    let tab_act = tab.clone();
    let tab_cls = tab.clone();
    let tab_mid = tab.clone();
    let tab_ctx = tab.clone();
    let wk_ctx = wk.clone();
    let mut pill = row()
        .key(format!("surface-tab-{}", tab.tab_key()))
        .w(TAB_ITEM_WIDTH)
        .shrink_by(0.0)
        .h(26.0)
        .pl(4.0)
        .gap(2.0)
        .items_center()
        .radius(6.0)
        .clip_rounded(6.0)
        .motion(rune::Spring::NONE)
        .cursor(Cursor::Pointer)
        .fill(tc.fill)
        .hover(tc.hover)
        .on_middle_press(wk.on_tx(move |s, k, tx| {
            crate::workbench_host::close_pane_tab_guarded(s, k, slot, &tab_mid, tx);
        }))
        .child(titlebar::tab_close_button(
            format!("close-surface-tab-{}", tab.tab_key()),
            crate::i18n::tr_fmt!("a11y.close_tab", name=>title),
            tc.close_icon,
            theme,
            wk.on_tx(move |s, k, tx| {
                crate::workbench_host::close_pane_tab_guarded(s, k, slot, &tab_cls, tx);
            }),
        ))
        .child(
            row()
                .role("tab")
                .label(title.clone())
                .checked(active)
                .focusable(true)
                .grow(1.0)
                .min_w(0.0)
                .h_full()
                .pl(2.0)
                .pr(8.0)
                .items_center()
                .clip_rounded(0.0)
                .focus_ring(1.5, 1.0, focus_color(theme))
                .on_press(wk.on_tx(move |s, k, tx| {
                    if active && is_preview {
                        crate::workbench_host::keep_preview_tab(s, k, slot, &tab_act);
                    }
                    crate::workbench_host::activate_pane_tab(s, k, slot, &tab_act, tx);
                }))
                .on_secondary_press(move |s: &mut WorkbenchState, pos, _tx| {
                    crate::workbench_host::open_tab_context_menu(
                        s,
                        &wk_ctx,
                        slot,
                        tab_ctx.clone(),
                        [pos.x, pos.y],
                    );
                })
                .child(
                    text(title)
                        .font(title_font)
                        .color(tc.label)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate()
                        .a11y_hidden(),
                ),
        );
    if let Some((oy, blur, color)) = tc.shadow {
        pill = pill.shadow(oy, blur, color);
    }
    pill
}
