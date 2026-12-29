use super::*;

/// Builds the frosted, spring-animated Quick Open overlay adapted to the current viewport.
pub(crate) fn view<S: 'static>(
    panel: &QuickOpen,
    theme: WorkbenchTheme,
    allow_workspace_search: bool,
    [viewport_width, viewport_height]: [f32; 2],
    lens: impl Fn(&mut S) -> &mut QuickOpen + Clone + 'static,
    on_action: impl Fn(&mut S, QuickOpenAction, &mut Tx) + Clone + 'static,
    on_close: impl Fn(&mut S, &mut Tx) + Clone + 'static,
) -> Option<El> {
    if !panel.is_open() {
        return None;
    }

    let title = tr(if allow_workspace_search {
        "menu.go_to_file"
    } else {
        "quick_open.open_tabs"
    });
    let placeholder = tr(if allow_workspace_search {
        "quick_open.placeholder_enhanced"
    } else {
        "quick_open.search_open_tabs"
    });
    let top = (viewport_height * 0.09).clamp(12., 72.);
    let max_height = (viewport_height - top - 16.).max(120.);
    // Reserve both tab and query rows, even when the empty query hides the tabs.
    let list_height = (max_height - 100.).clamp(48., 360.);
    let query_lens = lens.clone();
    let change_lens = lens.clone();
    let key_lens = lens.clone();
    let key_action = on_action.clone();
    let key_close = on_close.clone();
    let backdrop_close = on_close.clone();

    let mut list = col()
        .key("quick-open-list")
        .w_full()
        .max_h(list_height)
        .pr(12.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .gap(2.0);

    let visible_rows = panel.visible_rows();
    if visible_rows.is_empty() {
        list = list.child(
            el().key("quick-open-empty")
                .w_full()
                .px(12.0)
                .py(16.0)
                .child(
                    text(if panel.busy() {
                        tr("search.searching")
                    } else {
                        tr("quick_open.empty")
                    })
                    .font(theme.detail)
                    .color(theme.muted),
                ),
        );
    } else {
        for (index, item) in visible_rows.iter().enumerate() {
            let selected = index == panel.selected;
            let row_action = on_action.clone();
            let action = item.action();
            let name_offset = item
                .path
                .chars()
                .count()
                .saturating_sub(item.name.chars().count());
            let recent = tr("quick_open.recent");
            let glossary_badge = tr("dialog.glossary_badge");
            let badge = if item.matched_glossary.is_some() {
                glossary_badge.as_str()
            } else if item.is_starred {
                "★"
            } else if item.is_pdf {
                "PDF"
            } else if item.is_recent {
                recent.as_str()
            } else {
                ""
            };
            let mut text_col = col().grow(1.).min_w(0.).gap(2.).child(highlighted_name(
                &item.name,
                name_offset,
                &item.positions,
                theme,
            ));
            let context = item.matched_heading.as_deref().or_else(|| {
                item.title.as_deref().filter(|s| {
                    !s.is_empty() && !s.eq_ignore_ascii_case(item.name.trim_end_matches(".md"))
                })
            });
            let detail = match (item.directory.as_str(), context) {
                ("", None) => String::new(),
                ("", Some(title)) => title.to_owned(),
                (dir, None) => dir.to_owned(),
                (dir, Some(title)) => format!("{title}  ·  {dir}"),
            };
            if !detail.is_empty() {
                text_col = text_col.child(
                    text(detail)
                        .font(theme.caption)
                        .color(theme.muted)
                        .min_w(0.)
                        .truncate(),
                );
            }
            list = list.child(
                row()
                    .key(format!("quick-open-row-{index}"))
                    .role("option")
                    .checked(selected)
                    .focusable(true)
                    .preserve_focus_on_press(true)
                    .w_full()
                    .min_w(0.0)
                    .px(10.0)
                    .py(7.0)
                    .radius(6.0)
                    .items_center()
                    .justify_between()
                    .gap(8.0)
                    .fill(if selected {
                        theme.active_tab
                    } else {
                        rune::Color::TRANSPARENT
                    })
                    .hover_fill(theme.hover)
                    .on_press(move |state: &mut S, tx: &mut Tx| {
                        row_action(state, action.clone(), tx);
                    })
                    .child(text_col)
                    .child(
                        text(badge)
                            .font(theme.detail)
                            .color(theme.accent)
                            .shrink_by(0.0),
                    ),
            );
        }
    }

    let show_preview = viewport_width >= 640.0;
    let preview_pane = show_preview.then(|| build_preview_pane(panel, theme, list_height));

    let mut content_row = row().w_full().min_w(0.0).gap(10.0).child(
        rune_kit::scroll_bar(
            &theme.kit(),
            "quick-open-list-area",
            "quick-open-list",
            list,
        )
        .grow(1.0)
        .min_w(0.0)
        .max_h(list_height),
    );
    if let Some(preview_el) = preview_pane {
        content_row = content_row.child(preview_el);
    }

    let search_input = text_input(&panel.query, theme.ui)
        .key(QUICK_OPEN_QUERY_KEY)
        .label(title.clone())
        .single_line()
        .input_mode(InputMode::Search)
        .placeholder(placeholder, theme.muted)
        .color(theme.ink)
        .caret(theme.accent, theme.selection)
        .autofocus()
        .w_full()
        .px(10.0)
        .py(8.0)
        .radius(6.0)
        .fill(theme.paper)
        .border(1.0, focus_color(theme))
        .on_edit(move |state: &mut S| &mut query_lens(state).query)
        .on_input_change(move |state: &mut S, tx| {
            tx.scroll_to_instant("quick-open-list", 0., 0.);
            let panel = change_lens(state);
            panel.pending_confirm = None;
            panel.selected = 0;
            panel.schedule_rank();
        });

    let header_col = search_input;
    let query_trimmed = panel.query.text.trim().to_owned();
    let footer_row = (allow_workspace_search && !query_trimmed.is_empty()).then(|| {
        let fb_action = on_action.clone();
        let fb_query = query_trimmed.clone();
        let hint =
            crate::i18n::tr_fmt!("quick_open_nav.search_workspace_hint", query => &query_trimmed);
        let chord = if cfg!(target_os = "macos") {
            "⌘⇧F / ⇧↵"
        } else {
            "Ctrl+Shift+F / Shift+Enter"
        };
        let split_hint = format!(
            "{}: {}",
            crate::i18n::tr("quick_open_nav.open_in_split"),
            if cfg!(target_os = "macos") {
                "⌘↵"
            } else {
                "Ctrl+Enter"
            }
        );
        row()
            .w_full()
            .min_w(0.0)
            .pt(6.0)
            .gap(8.0)
            .items_center()
            .justify_between()
            .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.45))
            .child(
                button_base("quick-open-search-fallback", hint.clone(), theme)
                    .grow(1.0)
                    .min_w(0.0)
                    .px(8.0)
                    .py(6.0)
                    .radius(6.0)
                    .items_center()
                    .justify_between()
                    .gap(8.0)
                    .hover(theme.hover)
                    .on_press(move |state: &mut S, tx: &mut Tx| {
                        fb_action(
                            state,
                            QuickOpenAction::SearchWorkspace(fb_query.clone()),
                            tx,
                        );
                    })
                    .child(
                        text(hint)
                            .font(theme.detail)
                            .color(theme.accent)
                            .min_w(0.0)
                            .truncate(),
                    )
                    .child(
                        text(chord)
                            .font(theme.micro)
                            .color(theme.muted)
                            .shrink_by(0.0),
                    ),
            )
            .child(
                text(split_hint)
                    .font(theme.micro)
                    .color(theme.muted)
                    .shrink_by(0.0),
            )
    });
    let content_col = if let Some(footer) = footer_row {
        col()
            .w_full()
            .min_w(0.0)
            .gap(4.0)
            .child(content_row)
            .child(footer)
    } else {
        col().w_full().min_w(0.0).child(content_row)
    };

    Some(spotlight_modal(
        SpotlightConfig {
            overlay_key: QUICK_OPEN_KEY,
            panel_key: "quick-open-card",
            a11y_label: title,
            max_w: if show_preview { 760.0 } else { 520.0 },
            max_h: Some(max_height),
            top_inset: Some(top),
            pad: 12.0,
            gap: 10.0,
            radius: 10.0,
            initial_scale: 0.97,
        },
        theme,
        None,
        header_col,
        false,
        content_col,
        SpotlightDismiss::BackdropTx(Box::new(move |state: &mut S, tx| backdrop_close(state, tx))),
        move |state: &mut S, event: &KeyEvent, tx| {
            let primary = if cfg!(any(target_os = "macos", target_os = "ios")) {
                event.mods.cmd
            } else {
                event.mods.ctrl
            };
            let key_ch = match &event.key {
                Key::Command(ch) => Some(ch.to_ascii_lowercase()),
                Key::Text(s) if s.len() == 1 => s.chars().next().map(|c| c.to_ascii_lowercase()),
                _ => None,
            };
            if allow_workspace_search && primary && event.mods.shift && key_ch == Some('f') {
                let q = key_lens(state).query.text.trim().to_owned();
                key_action(state, QuickOpenAction::SearchWorkspace(q), tx);
                return true;
            }
            let ctrl_n = event.mods.ctrl
                && (matches!(event.key, Key::Command('n'))
                    || matches!(&event.key, Key::Text(t) if t == "n"));
            let ctrl_p = event.mods.ctrl
                && (matches!(event.key, Key::Command('p'))
                    || matches!(&event.key, Key::Text(t) if t == "p"));
            if ctrl_n || ctrl_p || matches!(event.key, Key::Down | Key::Up) {
                let panel = key_lens(state);
                panel.move_selection(if ctrl_n || event.key == Key::Down {
                    1
                } else {
                    -1
                });
                tx.scroll_into_view(format!("quick-open-row-{}", panel.selected));
                return true;
            }
            match event.key {
                Key::Escape => {
                    key_close(state, tx);
                    true
                }
                Key::Enter => {
                    if allow_workspace_search && event.mods.shift {
                        let q = key_lens(state).query.text.trim().to_owned();
                        if !q.is_empty() {
                            key_action(state, QuickOpenAction::SearchWorkspace(q), tx);
                            return true;
                        }
                    }
                    if primary || event.mods.alt {
                        let panel = key_lens(state);
                        if let Some(row) = panel.visible_rows().get(panel.selected)
                            && row.matched_glossary.is_none()
                        {
                            let path = row.path.clone();
                            key_action(state, QuickOpenAction::OpenSplit(path), tx);
                            return true;
                        }
                    }
                    let action = key_lens(state).submit(allow_workspace_search);
                    if let Some(action) = action {
                        key_action(state, action, tx);
                    }
                    true
                }
                _ => false,
            }
        },
    ))
}

fn build_preview_pane(panel: &QuickOpen, theme: WorkbenchTheme, height: f32) -> El {
    let kit = theme.kit();
    let mut pane = col()
        .key("quick-open-preview")
        .w(280.0)
        .shrink_by(0.0)
        .h(height)
        .px(14.0)
        .py(10.0)
        .gap(8.0)
        .border_sides([0.0, 0.0, 0.0, 1.0], theme.rule)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });

    let visible = panel.visible_rows();
    if let Some(selected) = visible.get(panel.selected) {
        let heading_title = selected
            .title
            .as_deref()
            .filter(|t| !t.is_empty())
            .unwrap_or(&selected.name);
        pane = pane
            .child(
                text(heading_title)
                    .font(theme.heading_sm)
                    .color(theme.ink)
                    .wrap_anywhere(),
            )
            .child(
                text(&selected.path)
                    .font(theme.caption)
                    .color(theme.muted)
                    .wrap_anywhere(),
            );

        if selected.is_pdf {
            pane = pane.child(
                text(tr("quick_open.preview_pdf"))
                    .font(theme.detail)
                    .color(theme.accent)
                    .wrap_anywhere(),
            );
        } else if let Some(meta) = panel.meta.get(&selected.path) {
            if !meta.headings.is_empty() {
                let mut h_col = col().w_full().min_w(0.0).gap(2.0);
                let matched = selected.matched_heading.as_deref();
                let first = matched
                    .and_then(|heading| meta.headings.iter().position(|h| h == heading))
                    .unwrap_or(0)
                    .saturating_sub(2)
                    .min(meta.headings.len().saturating_sub(5));
                for h in meta.headings.iter().skip(first).take(5) {
                    let active = matched == Some(h.as_str());
                    h_col = h_col.child(
                        text(h)
                            .font(theme.caption)
                            .color(if active { theme.accent } else { theme.muted })
                            .truncate(),
                    );
                }
                pane = pane
                    .child(el().w_full().h(1.0).fill(theme.rule.alpha(0.45)))
                    .child(h_col);
            }
            if !meta.preview.is_empty() {
                pane = pane
                    .child(el().w_full().h(1.0).fill(theme.rule.alpha(0.45)))
                    .child(
                        text(&meta.preview)
                            .font(theme.detail)
                            .color(theme.ink.alpha(0.84))
                            .wrap_anywhere(),
                    );
            }
        }
    } else {
        pane = pane.child(
            text(tr("quick_open.preview_empty"))
                .font(theme.detail)
                .color(theme.muted)
                .wrap_anywhere(),
        );
    }
    rune_kit::ScrollBar::scroll_bar(pane, &kit)
}

fn highlighted_name(
    name: &str,
    name_offset: usize,
    positions: &[usize],
    theme: WorkbenchTheme,
) -> El {
    let mut spans = Vec::new();
    for (offset, (idx, ch)) in name.char_indices().enumerate() {
        if positions.binary_search(&(name_offset + offset)).is_ok()
            && let (Ok(start), Ok(end)) = (u32::try_from(idx), u32::try_from(idx + ch.len_utf8()))
        {
            spans.push(Span {
                start,
                end,
                color: Some(theme.accent),
                weight: Some(680.0),
                ..Span::default()
            });
        }
    }
    if spans.is_empty() {
        text(name).font(theme.ui).color(theme.ink)
    } else {
        rich(name, spans).font(theme.ui).color(theme.ink)
    }
}
