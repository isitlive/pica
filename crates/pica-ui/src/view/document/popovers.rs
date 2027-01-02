//! Footnote popovers, table interaction callbacks, and trailing caret element.

#[allow(unused_imports)]
use super::super::{blocks::*, chrome_tabs::*, launcher::*, leaves::*, *};
#[allow(unused_imports)]
use super::{canvas::*, chrome::*, semantic::*, virtualized::*};

pub(in crate::view) fn toggle_definition_popover(
    slot: &mut Option<crate::definitions::DefinitionPopover>,
    popover: crate::definitions::DefinitionPopover,
) {
    if slot
        .as_ref()
        .is_some_and(|existing| existing.anchor_key == popover.anchor_key)
    {
        *slot = None;
    } else {
        *slot = Some(popover);
    }
}

/// Opens or closes `popover` for `doc_id`, resolving its live `def_offset` and
/// definition metadata against the document's current revision so memoized blocks
/// never jump to stale offsets after earlier edits.
pub(in crate::view) fn open_definition_popover(
    state: &mut WorkbenchState,
    window_key: &str,
    doc_id: DocumentId,
    mut popover: crate::definitions::DefinitionPopover,
) {
    let is_closing = state
        .windows
        .get(window_key)
        .and_then(|w| w.sub.definition_popover())
        .is_some_and(|existing| existing.anchor_key == popover.anchor_key);
    if is_closing {
        if let Some(w) = state.windows.get_mut(window_key) {
            w.sub.clear_popover();
        }
        return;
    }
    if let Some(doc) = state.workspace.document(doc_id)
        && let Some(w) = state.windows.get(window_key)
    {
        let rev = doc.revision().get();
        let cached_footnotes = w.active_pane_id(doc_id).and_then(|pid| {
            let map = w.snapshot_cache.borrow();
            let entry = map
                .get(&(doc_id, pid))
                .filter(|c| c.id == doc_id && c.revision == rev)?;
            entry
                .doc_meta
                .borrow()
                .as_ref()
                .map(|m| std::rc::Rc::clone(&m.footnotes))
        });
        let fresh_footnotes;
        let footnotes: &pica_markdown::FootnoteIndex = if let Some(ref cached) = cached_footnotes {
            cached.as_ref()
        } else {
            fresh_footnotes = pica_markdown::FootnoteIndex::extract(doc.syntax(), doc.text());
            &fresh_footnotes
        };
        match &mut popover.kind {
            crate::definitions::DefinitionPopoverKind::Footnote {
                id,
                number,
                body,
                def_offset,
            } => {
                if let Some(def) = footnotes.footnote(id) {
                    *number = def.number;
                    *body = def.body_markdown.clone();
                    *def_offset = Some(def.range.start);
                } else {
                    *number = None;
                    body.clear();
                    *def_offset = None;
                }
            }
        }
    }
    popover.doc_id = Some(doc_id);
    if let Some(w) = state.windows.get_mut(window_key) {
        let mut slot = w.sub.definition_popover().cloned();
        toggle_definition_popover(&mut slot, popover);
        match slot {
            Some(pop) => w
                .sub
                .set_popover(crate::workbench_host::ActivePopover::Definition(pop)),
            None => w.sub.clear_popover(),
        }
    }
}

#[cfg(test)]
pub(in crate::view) fn make_table_callbacks(
    window_key: &str,
    doc_id: DocumentId,
    pane_id: pica_editor::PaneId,
    revision: pica_buffer::Revision,
) -> TableCallbacks<WorkbenchState> {
    make_table_callbacks_verified(window_key, doc_id, pane_id, revision, None)
}

pub(in crate::view) fn make_table_callbacks_verified(
    window_key: &str,
    doc_id: DocumentId,
    pane_id: pica_editor::PaneId,
    revision: pica_buffer::Revision,
    expected_table_hash: Option<u64>,
) -> TableCallbacks<WorkbenchState> {
    // Menus and drag gestures can finish after changing the tab, editing the
    // table, or entering reading mode. Never apply them to a replaced table:
    // require either the original document revision or a matching content hash
    // of the table bytes at `range` (so memoized tables stay clickable across
    // unrelated edits elsewhere in the document while replaced tables at the
    // same offset are rejected).
    let table_matches = move |doc: &pica_editor::DocumentSession,
                              range: &std::ops::Range<BufferOffset>| {
        TableView::at(doc.syntax(), range.start).is_some_and(|table| table.range() == *range)
            && (doc.revision() == revision
                || expected_table_hash.is_some_and(|hash| {
                    fast_hash_bytes(doc.text().slice(range.clone()).as_bytes()) == hash
                }))
    };
    let current = move |s: &WorkbenchState, key: &str, controls: bool| {
        s.active_doc_id(key) == Some(doc_id)
            && s.windows.get(key).is_some_and(|w| {
                w.active_pane_id(doc_id) == Some(pane_id)
                    && (!controls || !crate::workbench_chrome::actions::focused(w))
            })
            && s.workspace.document(doc_id).is_some_and(|doc| {
                doc.pane(pane_id).is_some_and(|pane| {
                    pane.projection() == ProjectionPolicy::LiveWysiwyg
                        && pane.marked_range().is_none()
                })
            })
    };
    let wk = WinKey::new(window_key);
    let wk_cell = wk.clone();
    let wk_t1 = wk.clone();
    let wk_t3 = wk.clone();
    let wk_t4 = wk.clone();
    let wk_del = wk.clone();
    let wk_link = wk.clone();
    let wk_img = wk.clone();
    TableCallbacks::<WorkbenchState> {
        inspector_trigger: false,
        on_cell_click: Rc::new(move |s, table_range, r, c, tx| {
            if !current(s, &wk_cell, false) {
                return;
            }
            let clock = tx.clock();
            s.route(&wk_cell, |w| {
                w.touch_caret(clock);
                if let Some(doc) = w.workspace.document_mut(doc_id)
                    && table_matches(doc, &table_range)
                {
                    let before_rev = doc.revision();
                    if matches!(
                        enter_table_cell(doc, pane_id, table_range.start, r, c),
                        Ok(true)
                    ) {
                        let changed = w
                            .workspace
                            .document(doc_id)
                            .is_some_and(|d| d.revision() != before_rev);
                        if changed {
                            w.note_document_mutated(doc_id);
                        } else {
                            w.sync_table_menu(doc_id);
                        }
                    }
                }
            });
            tx.focus(s.active_editor_key(&wk_cell), false);
        }),
        on_toggle_menu: Rc::new(move |s, range, cell, _| {
            if !current(s, &wk_t1, true) {
                return;
            }
            if !s
                .workspace
                .document(doc_id)
                .is_some_and(|doc| table_matches(doc, &range))
            {
                return;
            }
            s.route(&wk_t1, |w| {
                w.window.sub.table_menu.toggle_for(range, cell);
            });
        }),
        on_close_menu: Rc::new(wk.on_win_tx(|w, _| w.sub.table_menu.close())),
        on_hover_op: Rc::new(move |s, op, tx| {
            if !current(s, &wk_t3, true) {
                return;
            }
            if let Some(w) = s.windows.get_mut(wk_t3.as_str()) {
                if w.sub.table_menu.hovered_op == op {
                    tx.live_only();
                    return;
                }
                w.sub.table_menu.hovered_op = op;
            }
        }),
        on_apply_op: Rc::new(move |s, range, op, tx| {
            if !current(s, &wk_t4, true) {
                return;
            }
            if !s
                .workspace
                .document(doc_id)
                .is_some_and(|doc| table_matches(doc, &range))
            {
                return;
            }
            let applied = s.route(&wk_t4, |w| {
                w.window.sub.table_menu.close();
                if let Some(doc) = w.workspace.document_mut(doc_id)
                    && table_matches(doc, &range)
                    && apply_table_op_at(doc, pane_id, range.start, &op).is_ok()
                {
                    w.note_document_mutated(doc_id);
                    return true;
                }
                false
            });
            if applied == Some(false) {
                s.toast_error(&wk_t4, crate::i18n::tr("table.change_failed"), tx);
            }
        }),
        on_delete_table: Some(Rc::new(move |s, range, tx| {
            if !current(s, &wk_del, true) {
                return;
            }
            if !s
                .workspace
                .document(doc_id)
                .is_some_and(|doc| table_matches(doc, &range))
            {
                return;
            }
            let deleted = s.route(&wk_del, |w| {
                w.window.sub.table_menu.close();
                if let Some(doc) = w.workspace.document_mut(doc_id)
                    && table_matches(doc, &range)
                {
                    let del = clean_table_delete_range(doc.text(), range);
                    let rev = doc.revision();
                    let tx_edit =
                        pica_buffer::Transaction::new(vec![pica_buffer::TextEdit::delete(
                            del.clone(),
                        )])
                        .with_selection(pica_buffer::SelectionSet::caret(del.start))
                        .with_undo_policy(pica_buffer::UndoPolicy::Boundary);
                    if doc
                        .commit(
                            Some(pane_id),
                            &tx_edit,
                            Some(rev),
                            crate::state::monotonic_now_timestamp(),
                        )
                        .is_ok()
                    {
                        doc.break_undo_step();
                        w.note_document_mutated(doc_id);
                        return true;
                    }
                }
                false
            });
            if deleted == Some(true) {
                let modifier = if cfg!(any(target_os = "macos", target_os = "ios")) {
                    "⌘"
                } else {
                    "Ctrl+"
                };
                if let Some(w) = s.windows.get_mut(wk_del.as_str()) {
                    w.sub.toasts.push_info(
                        crate::i18n::tr_fmt!("table.deleted", modifier => modifier),
                        tx.clock(),
                        Some(tx),
                    );
                }
                tx.focus(s.active_editor_key(&wk_del), false);
            } else if deleted == Some(false) {
                s.toast_error(&wk_del, crate::i18n::tr("table.change_failed"), tx);
            }
        })),
        on_open_definition: Some(Rc::new(wk.on_action_tx(move |s, k, pop, _| {
            open_definition_popover(s, k, doc_id, pop);
        }))),
        on_follow_link: Some(Rc::new(move |s, dest, tx| {
            crate::workbench_host::follow_document_link(s, &wk_link, dest, tx);
        })),
        on_preview_image: Some(Rc::new(move |s, dest, alt, tx| {
            let _ = crate::rich_editor::open_image_preview_at(
                s,
                wk_img.as_str(),
                doc_id,
                dest,
                alt,
                None,
                tx,
            );
        })),
    }
}

pub(in crate::view) fn trailing_caret_element(
    key_prefix: &str,
    preedit: Option<crate::input_modality::PreeditDisplay<'_>>,
    caret: CaretDisplay,
    policy: ProjectionPolicy,
    theme: WorkbenchTheme,
    sheet: &DocumentStyleSheet,
    source_line_number: Option<usize>,
) -> El {
    let font = if policy.is_rendered() {
        sheet.paragraph.font
    } else {
        theme.source
    };
    let text_color = if policy.is_rendered() {
        sheet.paragraph.color
    } else {
        theme.ink
    };
    let mut spans = Vec::new();
    let mut highlights = Vec::new();
    if let Some(pre) = preedit {
        pre.push_styled_spans(0, theme, &mut spans, &mut highlights);
    }
    let has_caret = matches!(caret, CaretDisplay::Visible { .. });
    let mut el = text(preedit.map_or("", |p| p.text))
        .key(format!("{key_prefix}{TRAILING_CARET_KEY}"))
        .no_scroll_anchor()
        .font(font)
        .color(text_color)
        .w_full()
        .min_h(font.line_px())
        .wrap_anywhere()
        .spans(spans);
    for (range, color) in highlights {
        el = el.text_highlight(rune::TextHighlight::new(range, color));
    }
    if let CaretDisplay::Visible {
        blink_on,
        live_fill,
        onscreen,
        modality,
        badge_scale,
        ..
    } = caret
    {
        let (slot, bar) = caret_slot(
            theme,
            font,
            blink_on,
            &live_fill,
            onscreen,
            modality,
            badge_scale,
        );
        let at = preedit.map_or(0, crate::input_modality::PreeditDisplay::caret_byte);
        el = el.inline(at, slot, bar);
    }
    if let Some(line_num) = source_line_number {
        let gutter_color = if has_caret {
            theme.ink.alpha(0.82)
        } else {
            theme.muted.alpha(0.62)
        };
        let gutter = build_line_numbers_column(
            format!("{key_prefix}source-line-gutter-trailing"),
            &[line_num.to_string()],
            font,
            gutter_color,
            theme.rule.alpha(0.42),
            Color::TRANSPARENT,
            40.0,
            0.0,
        );
        return row()
            .key(format!("{key_prefix}{TRAILING_CARET_KEY}-row"))
            .no_scroll_anchor()
            .w_full()
            .min_w(0.0)
            .gap(12.0)
            .child(gutter)
            .child(col().grow(1.0).min_w(0.0).child(el));
    }
    el
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::state::MAIN_WINDOW_KEY;
    use crate::test_support::TestWorkbench;
    use pica_editor::TableOp;

    #[test]
    fn stale_table_actions_never_overwrite_a_replacement_at_the_same_offset() {
        let raw = "| name | age |\n| --- | --- |\n| lang | 100 |\n";
        let mut rt = TestWorkbench::new()
            .with_file("note.md", raw)
            .enable_all_plugins()
            .open_markdown("note.md")
            .live()
            .boot_strict((1280.0, 820.0), false);
        let id = rt.active_doc();
        let doc = rt.state.workspace.document(id).unwrap();
        let pane = rt.main_win().active_pane_id(id).unwrap();
        let range = TableView::at(doc.syntax(), BufferOffset::ZERO)
            .unwrap()
            .range();
        let actions = make_table_callbacks(MAIN_WINDOW_KEY, id, pane, doc.revision());
        let start = raw.find("lang").unwrap();
        rt.with_tx(|s, _| {
            s.select_buffer_range(
                BufferOffset::new(start)..BufferOffset::new(start + 4),
                false,
            );
            assert!(s.insert_text("test"));
        });
        rt.with_tx(|s, tx| {
            (actions.on_apply_op)(s, range.clone(), TableOp::InsertRow { at: 1 }, tx);
            (actions.on_delete_table.as_ref().unwrap())(s, range, tx);
        });
        assert_eq!(rt.doc_text(id), raw.replace("lang", "test"));

        // The newly rendered table still works after replacing the source.
        rt.place_caret_at("test");
        let trigger = rt
            .find_key_suffix("-actions-trigger")
            .expect("table actions trigger");
        rt.click_frame(&trigger);
        let add_row = trigger.replace("-actions-trigger", "-actions-op-1");
        rt.click_frame(&add_row);
        assert_eq!(rt.doc_text(id).lines().count(), 4);
    }
}
