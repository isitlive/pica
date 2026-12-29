//! Timeline navigation and the visible rows of a local version.
use super::review::*;
use super::*;
use crate::layout_engine::DocumentStyleSheet;
use crate::state::WorkbenchState as S;
use crate::view::blocks::revision::VisualDiffEnv;

fn format_relative_age(created_at_secs: u64, now_secs: u64) -> String {
    let diff = now_secs.saturating_sub(created_at_secs);
    if diff < 60 {
        tr("history.just_now")
    } else if diff < 3600 {
        tr_fmt!("history.minutes_ago", n => diff / 60)
    } else if diff < 86_400 {
        tr_fmt!("history.hours_ago", n => diff / 3600)
    } else {
        tr_fmt!("history.days_ago", n => diff / 86_400)
    }
}

/// Renders the unified Local History Timeline & Published Artifacts (`#425`) modal overlay.
#[allow(clippy::too_many_arguments)]
pub(crate) fn local_history_overlay_view(
    doc_title: &str,
    live: Option<(pica_workspace::DocumentId, &DocumentSession)>,
    timeline: (&LocalHistoryStore, &str, bool),
    artifacts: &ArtifactHistoryHost,
    viewport_width: f32,
    ui: &LocalHistoryUiState,
    read_only: bool,
    theme: WorkbenchTheme,
    sheet: DocumentStyleSheet,
    scale: f32,
    get_artifacts: impl Fn(&S) -> &ArtifactHistoryHost + Clone + 'static,
    on_dismiss: impl Fn(&mut S, &mut Tx) + 'static,
    on_action: impl Fn(&mut S, HistoryAction, &mut Tx) + Clone + 'static,
    on_artifact: impl Fn(&mut S, ArtifactCommand, &mut Tx) + Clone + 'static,
) -> El {
    let kit = theme.kit();
    let now_secs = now_unix_secs();
    let (store, path, md) = timeline;
    let rows = store.rows(path);
    let selected_id = ui.selected_id.or_else(|| rows.first().map(|s| s.id));
    let prepared = live.and_then(|(id, doc)| {
        ui.ready(id, doc.revision())
            .filter(|p| p.target.snapshot == selected_id.unwrap_or_default())
    });
    let large = live.is_some_and(|(_, doc)| doc.text().len() > MAX_SNAPSHOT_BYTES);
    let narrow = viewport_width < 945.;
    let rail_width = if narrow { 166. } else { 216. };
    let has_doc = live.is_some();
    let active_tab = if has_doc {
        ui.source_tab
    } else {
        HistorySourceTab::Published
    };

    let act_close_btn = on_action.clone();
    let act_esc = on_action.clone();
    let act_manual = on_action.clone();

    let tab_btn = |tab: HistorySourceTab, key: &'static str, label: String, disabled: bool| {
        let act = on_action.clone();
        action_chip_tx(
            key,
            label,
            Tone::Neutral,
            active_tab == tab,
            disabled,
            theme,
            move |s: &mut S, tx| act(s, HistoryAction::SetSourceTab(tab), tx),
        )
    };
    let source_tabs = row()
        .key("history-source-tabs")
        .padding(2.0)
        .gap(2.0)
        .radius(6.0)
        .fill(theme.sunken)
        .child(tab_btn(
            HistorySourceTab::All,
            "history-tab-all",
            tr("history.tab_all"),
            !has_doc,
        ))
        .child(tab_btn(
            HistorySourceTab::Local,
            "history-tab-local",
            tr("history.tab_local"),
            !has_doc,
        ))
        .child(tab_btn(
            HistorySourceTab::Published,
            "history-tab-published",
            tr("history.tab_published"),
            false,
        ));

    let mode_btn = |mode: HistoryDiffMode, key: &'static str, label: String| {
        let act = on_action.clone();
        action_chip_tx(
            key,
            label,
            Tone::Neutral,
            ui.diff_mode == mode,
            false,
            theme,
            move |s: &mut S, tx| act(s, HistoryAction::SetMode(mode), tx),
        )
    };

    let mode_switcher = row()
        .key("history-diff-mode-group")
        .padding(2.0)
        .gap(2.0)
        .radius(6.0)
        .fill(theme.sunken)
        .child(mode_btn(
            HistoryDiffMode::Snapshot,
            "history-mode-snapshot",
            tr("history.view_snapshot"),
        ))
        .child(mode_btn(
            HistoryDiffMode::Inline,
            "history-mode-inline",
            tr("history.view_inline"),
        ))
        .child(mode_btn(
            HistoryDiffMode::Current,
            "history-mode-current",
            tr("history.view_current"),
        ))
        .child(mode_btn(
            HistoryDiffMode::Split,
            "history-mode-split",
            tr("history.view_split"),
        ));

    let title = row()
        .key("history-title")
        .w_full()
        .min_w(0.)
        .items_center()
        .gap(10.)
        .child(icon(&ICON_HISTORY, 16.).color(theme.accent))
        .child(
            text(tr("history.title"))
                .shrink_by(0.)
                .font(theme.heading_sm)
                .color(theme.ink),
        )
        .child(
            text(doc_title.to_owned())
                .min_w(0.)
                .grow(1.)
                .font(theme.detail)
                .color(theme.muted)
                .truncate()
                .help(doc_title.to_owned()),
        );
    let stage_modes = prepared
        .filter(|p| !p.hunks.is_empty() && active_tab != HistorySourceTab::Published)
        .map(|_| mode_switcher.shrink_by(0.));
    let title = title
        .child(source_tabs.shrink_by(0.))
        .children(
            (!large && has_doc && active_tab != HistorySourceTab::Published).then(|| {
                action_chip_tx(
                    "history-save-snapshot-btn",
                    tr("history.save_snapshot"),
                    Tone::Accent,
                    true,
                    false,
                    theme,
                    move |s: &mut S, tx| act_manual(s, HistoryAction::SaveManualSnapshot, tx),
                )
            }),
        )
        .child(icon_button_tx(
            "history-close-btn",
            "×",
            tr("definitions.close"),
            26.,
            theme,
            move |s: &mut S, tx| act_close_btn(s, HistoryAction::Close, tx),
        ));
    let header = col()
        .key("history-header")
        .w_full()
        .min_w(0.)
        .shrink_by(0.)
        .px(if narrow { 14. } else { 18. })
        .py(12.)
        .gap(6.)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
        .child(title)
        .children(
            (large && !rows.is_empty() && active_tab != HistorySourceTab::Published).then(|| {
                text(tr("history.too_large"))
                    .w_full()
                    .wrap_anywhere()
                    .font(theme.caption)
                    .color(theme.muted)
            }),
        );

    let mut rail_rows = col().w_full().gap(4.0).padding(10.0);
    let mut last_day_group: Option<String> = None;
    for snap in rows.iter() {
        let is_selected = selected_id == Some(snap.id);
        let same = prepared
            .is_some_and(|p| p.live_len == snap.byte_len && p.live_hash == snap.content_hash);
        let count = tr_fmt!("history.chars_count",count=>snap.char_count);
        let local_dt = chrono::DateTime::from_timestamp(
            i64::try_from(snap.created_at_secs).unwrap_or_default(),
            0,
        )
        .map(|stamp| stamp.with_timezone(&chrono::Local));
        let day_header = local_dt.map(|dt| dt.format("%Y-%m-%d").to_string());
        if let Some(day) = day_header
            && last_day_group.as_deref() != Some(day.as_str())
        {
            let top_pad = if last_day_group.is_some() { 8.0 } else { 2.0 };
            rail_rows = rail_rows.child(
                text(day.clone())
                    .px(6.0)
                    .pt(top_pad)
                    .pb(2.0)
                    .font(theme.micro.features(crate::theme::TNUM))
                    .color(theme.muted.alpha(0.8)),
            );
            last_day_group = Some(day);
        }
        let clock_time = local_dt
            .map(|dt| dt.format("%H:%M:%S").to_string())
            .unwrap_or_else(|| format_relative_age(snap.created_at_secs, now_secs));
        let full_time = local_dt
            .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string())
            .unwrap_or_else(|| clock_time.clone());
        let rel_age = format_relative_age(snap.created_at_secs, now_secs);
        let reason = snap.reason.label();
        let status = if same {
            tr("history.same_as_current")
        } else {
            count.clone()
        };
        let label = format!("{reason} · {full_time} · {count}");
        let act_sel = on_action.clone();
        let snap_id = snap.id;
        rail_rows = rail_rows.child(
            col()
                .key(format!("history-snap-{}", snap.id))
                .role("option")
                .label(label.clone())
                .a11y_selected(is_selected)
                .help(label)
                .focusable(true)
                .w_full()
                .min_w(0.0)
                .px(10.0)
                .py(8.0)
                .gap(4.0)
                .radius(8.0)
                .cursor(Cursor::Pointer)
                .fill(if is_selected {
                    theme.accent.alpha(if theme.dark { 0.16 } else { 0.10 })
                } else {
                    Color::TRANSPARENT
                })
                .border(
                    1.0,
                    if is_selected {
                        theme.accent.alpha(if theme.dark { 0.55 } else { 0.45 })
                    } else {
                        Color::TRANSPARENT
                    },
                )
                .hover(if is_selected {
                    theme.accent.alpha(if theme.dark { 0.20 } else { 0.14 })
                } else {
                    theme.hover
                })
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    act_sel(s, HistoryAction::Select(snap_id), tx)
                })
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(6.0)
                        .child(
                            text(clock_time)
                                .font(if is_selected {
                                    theme.label_sm.features(crate::theme::TNUM)
                                } else {
                                    theme.detail.features(crate::theme::TNUM)
                                })
                                .color(theme.ink)
                                .single_line(),
                        )
                        .child(
                            text(rel_age)
                                .font(theme.micro)
                                .color(theme.muted)
                                .single_line()
                                .a11y_hidden(),
                        ),
                )
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(6.)
                        .child(
                            text(reason)
                                .min_w(0.)
                                .truncate()
                                .font(theme.caption)
                                .color(theme.muted),
                        )
                        .children((!narrow || same).then(|| {
                            text(status)
                                .font(theme.caption)
                                .a11y_hidden()
                                .color(if same { theme.accent } else { theme.muted })
                                .shrink_by(0.)
                        })),
                ),
        );
    }

    if active_tab == HistorySourceTab::All && !artifacts.summaries.is_empty() {
        let act_pub = on_action.clone();
        rail_rows = rail_rows.child(
            col()
                .w_full()
                .pt(8.0)
                .mt(4.0)
                .gap(4.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.55))
                .child(
                    text(tr("history.tab_published"))
                        .font(theme.caption)
                        .color(theme.muted)
                        .px(4.0),
                )
                .child(action_chip_tx(
                    "history-all-open-published",
                    format!("{} ({})", tr("artifacts.title"), artifacts.summaries.len()),
                    Tone::Neutral,
                    false,
                    false,
                    theme,
                    move |s: &mut S, tx| {
                        act_pub(
                            s,
                            HistoryAction::SetSourceTab(HistorySourceTab::Published),
                            tx,
                        );
                    },
                )),
        );
    }

    let recheck = !read_only && ui.needs_review();
    let read_only = read_only || recheck;
    let restore_all = prepared
        .filter(|p| !read_only && !p.hunks.is_empty())
        .map(|p| {
            let target = p.target;
            let act = on_action.clone();
            action_chip_tx(
                "history-restore-full-btn",
                tr("history.restore_version"),
                Tone::Neutral,
                false,
                false,
                theme,
                move |s: &mut S, tx| act(s, HistoryAction::Restore { target, hunk: None }, tx),
            )
        });
    let changes = prepared.filter(|p| {
        ui.diff_mode == HistoryDiffMode::Inline
            && !p.hunks.is_empty()
            && active_tab == HistorySourceTab::Local
    });
    let left_rail = col()
        .key("history-rail")
        .w(rail_width)
        .shrink_by(0.0)
        .h_full()
        .min_h(0.0)
        .fill(theme.sunken.alpha(0.62))
        .border_sides([0.0, 1.0, 0.0, 0.0], theme.rule.alpha(0.5))
        .child({
            let versions = col()
                .key("history-rail-scroll")
                .w_full()
                .min_h(0.)
                .pr(3.)
                .scroll(ScrollSpec::default())
                .scroll_edge_fade(10.)
                .child(rail_rows)
                .scroll_bar_styled(rune_kit::ScrollBarStyle::scroll_view(&kit));
            if changes.is_some() {
                versions.h((rows.len() as f32 * 56. + 24.).min(200.))
            } else {
                versions.grow(1.)
            }
        })
        .children(
            changes.map(|p| change_list(Arc::clone(p), ui.focused, md, theme, on_action.clone())),
        );

    // Right main stage: virtualized diff hunks (`El::virtual_rows`) or full snapshot view.
    let mut restore_footer = el();
    let stage_scroll = if let Some(prepared) = prepared {
        let comparison = Arc::clone(prepared);
        let target = comparison.target;
        let mode = ui.diff_mode;
        let focused = ui.focused;
        let detail = ui.detail;
        let width = (viewport_width - 40.).min(1060.) - rail_width;
        let version = target
            .snapshot
            .wrapping_mul(31)
            .wrapping_add(comparison.live_hash)
            .wrapping_add(target.revision.get().rotate_left(16))
            .wrapping_add((mode as u64) << 56)
            .wrapping_add(u64::from(read_only) << 60)
            ^ (focused as u64).rotate_left(32)
            ^ (detail as u64).rotate_left(48)
            ^ u64::from(width.to_bits())
            ^ theme.cache_signature();
        let same = comparison.hunks.is_empty();
        if !same && recheck {
            let act = on_action.clone();
            restore_footer = row()
                .w_full()
                .justify_center()
                .items_center()
                .gap(10.)
                .py(14.)
                .child(
                    text(tr("history.draft_changed"))
                        .font(theme.detail)
                        .color(theme.ink),
                )
                .child(action_chip_tx(
                    "history-recheck",
                    tr("history.recheck"),
                    Tone::Primary,
                    true,
                    false,
                    theme,
                    move |s: &mut S, tx| act(s, HistoryAction::Recheck(target), tx),
                ));
        } else if mode == HistoryDiffMode::Inline && !same {
            restore_footer = review_dock(
                ui,
                &comparison,
                width,
                theme,
                read_only,
                md,
                on_action.clone(),
            );
        }
        if mode == HistoryDiffMode::Split && !same {
            virtual_diff_list(
                "history-diff-scroll",
                "history-diff-rows",
                comparison.pieces.len(),
                148.,
                version,
                12.,
                &kit,
                move |_s: &S, idx: usize| Cow::Owned(format!("history-hunk-row-{idx}")),
                move |_s: &S, idx: usize| {
                    let Some(piece) = comparison.pieces.get(idx) else {
                        return empty_virtual_row(148.);
                    };
                    col()
                        .w_full()
                        .min_w(0.)
                        .pb(10.)
                        .child(build_history_hunk_card(
                            &comparison,
                            piece,
                            idx,
                            mode,
                            read_only,
                            theme,
                            on_action.clone(),
                        ))
                },
            )
        } else {
            let snapshot = mode == HistoryDiffMode::Snapshot || same;
            // All compared versions share paragraph row indices, including
            // plain text. Only an unchanged plain note can use raw chunks.
            let raw_snapshot = same && !md;
            let count = if raw_snapshot {
                comparison.chunks.len()
            } else {
                comparison.rows.len()
            };
            let pad = if width < 520. { 10. } else { 22. };
            virtual_diff_list(
                "history-diff-scroll",
                if snapshot {
                    "history-snapshot-rows"
                } else {
                    "history-diff-rows"
                },
                count.max(1),
                68.,
                version,
                pad,
                &kit,
                move |_s: &S, idx: usize| {
                    Cow::Owned(if snapshot {
                        format!("history-snapshot-row-{idx}")
                    } else {
                        format!("history-hunk-row-{idx}")
                    })
                },
                move |host: &S, idx: usize| {
                    let key = format!("history-fragment-{idx}");
                    let env = VisualDiffEnv {
                        host,
                        sheet: &sheet,
                        theme,
                        scale,
                        avail_width: (width - 2. * pad - 40.).max(80.),
                        key_prefix: &key,
                    };
                    if raw_snapshot && let Some(range) = comparison.chunks.get(idx) {
                        return raw_text(&comparison.snapshot.content[range.clone()], theme);
                    }
                    match comparison.rows.get(idx) {
                        Some(preview::Row::Context { source, whole }) => {
                            let part = &comparison.snapshot.content[source.clone()];
                            paper_row(read(&env, &key, part, md && *whole))
                        }
                        Some(preview::Row::Change(ix)) => {
                            let piece = &comparison.pieces[*ix];
                            let hunk = &comparison.hunks[piece.hunk];
                            let whole = comparison.renderable[piece.hunk]
                                && piece.first
                                && piece.before.len() == hunk.before.len()
                                && piece.after.len() == hunk.after.len();
                            let before = &hunk.before[piece.before.clone()];
                            let after = &hunk.after[piece.after.clone()];
                            if mode != HistoryDiffMode::Inline {
                                let side = if snapshot { before } else { after };
                                if side.is_empty() {
                                    return el().h(0.);
                                }
                                return paper_row(read(&env, &key, side, md && whole));
                            }
                            change_row(
                                &env,
                                &comparison,
                                piece,
                                *ix,
                                focused,
                                detail,
                                md && whole,
                                on_action.clone(),
                            )
                        }
                        None => empty_state(
                            "history-empty-version",
                            tr("history.empty_version"),
                            None,
                            theme,
                        ),
                    }
                },
            )
        }
    } else {
        let message = if store.loading || ui.busy() {
            "history.loading"
        } else if large && rows.is_empty() {
            "history.too_large"
        } else if selected_id.is_some_and(|key| store.find(path, key).is_none()) {
            "history.damaged"
        } else {
            "history.unavailable"
        };
        col()
            .key("history-diff-scroll")
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT)
            .w_full()
            .grow(1.)
            .min_h(0.)
            .padding(18.)
            .center()
            .child(
                text(tr(message))
                    .font(theme.ui)
                    .color(theme.muted)
                    .wrap_anywhere()
                    .w_full(),
            )
    };

    let stage_subbar = (stage_modes.is_some() || restore_all.is_some()).then(|| {
        row()
            .key("history-stage-subbar")
            .w_full()
            .min_w(0.0)
            .h(42.0)
            .px(16.0)
            .gap(10.0)
            .items_center()
            .justify_between()
            .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.45))
            .children(stage_modes)
            .child(rune::spacer())
            .children(restore_all)
    });

    let right_stage = col()
        .key("history-paper")
        .frame_motion(rune::Anim::INSTANT)
        .fill(theme.paper)
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .children(stage_subbar)
        .child(stage_scroll)
        .child(restore_footer);

    let show_rail = store.loading || ui.busy() || !rows.is_empty();
    let body = if active_tab == HistorySourceTab::Published {
        super::artifact_view::published_artifacts_stage(
            artifacts,
            narrow,
            theme,
            get_artifacts,
            on_artifact,
        )
    } else {
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .children(
                show_rail.then_some(
                    left_rail
                        .transition(rune::Transition::none())
                        .motion_intent(rune::MotionIntent::CUT),
                ),
            )
            .child(right_stage)
    };
    let panel = col()
        .on_key(move |s: &mut S, ev: &KeyEvent, tx| {
            if matches!(ev.key, Key::Escape) {
                act_esc(s, HistoryAction::Close, tx);
                true
            } else {
                false
            }
        })
        .child(header)
        .child(body);

    let label = tr("history.title");
    let card = crate::theme::frosted_surface(
        panel
            .key("local-history-dialog")
            .role("dialog")
            .label(label.clone())
            .w_full()
            .max_w(if large && rows.is_empty() {
                480.
            } else {
                1100.
            })
            .h_full()
            .max_h(if large && rows.is_empty() { 156. } else { 760. })
            .clip_rounded(12.0)
            .on_press(|_: &mut S| {}),
        theme,
        12.0,
    )
    .transition(crate::ui_kit::overlay_transition(0.97));
    row()
        .key("local-history-overlay")
        .role("dialog")
        .label(label)
        .w_full()
        .h_full()
        .px(20.0)
        .py(20.0)
        .absolute(0.0, 0.0)
        .fill(theme.kit().c.scrim)
        .transition(crate::ui_kit::scrim_transition())
        .center()
        .modal(true, |_: &mut S| {})
        .on_press(on_dismiss)
        .child(card)
}

fn build_history_hunk_card(
    comparison: &preview::Prepared,
    piece: &preview::Piece,
    idx: usize,
    mode: HistoryDiffMode,
    read_only: bool,
    theme: WorkbenchTheme,
    on_action: impl Fn(&mut S, HistoryAction, &mut Tx) + 'static,
) -> El {
    let hunk = &comparison.hunks[piece.hunk];
    let before = &hunk.before[piece.before.clone()];
    let after = &hunk.after[piece.after.clone()];
    let ops = source_diff(before, after);
    let style = EditorialDiffStyle::history(theme);
    let hunk_idx = piece.hunk;
    let target = comparison.target;
    let header = piece.first.then(|| {
        let button = (!read_only).then(|| {
            action_chip_tx(
                format!("history-restore-hunk-{hunk_idx}"),
                tr(if hunk.grouped {
                    "history.restore_group"
                } else {
                    "history.restore_section"
                }),
                Tone::Accent,
                true,
                false,
                theme,
                move |s: &mut S, tx| {
                    on_action(
                        s,
                        HistoryAction::Restore {
                            target,
                            hunk: Some(hunk_idx),
                        },
                        tx,
                    );
                },
            )
        });
        hunk_header_bar(
            tr_fmt!("history.section_index", n=>hunk_idx+1),
            button,
            theme,
        )
    });

    let body = match mode {
        HistoryDiffMode::Inline => col()
            .w_full()
            .min_w(0.0)
            .padding(12.0)
            .child(editorial_inline_diff_el(&ops, style)),
        HistoryDiffMode::Split => editorial_split_diff_el(
            &ops,
            tr("history.col_snapshot"),
            tr("history.col_current"),
            style,
            theme,
        ),
        HistoryDiffMode::Snapshot | HistoryDiffMode::Current => el(),
    };

    sunken_card(theme)
        .key(format!("history-hunk-card-{idx}"))
        .px(0.0)
        .py(0.0)
        .gap(0.0)
        .clip_rounded(7.0)
        .children(header)
        .child(body)
}
