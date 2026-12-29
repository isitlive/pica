//! Review controls and mounted revision rows, shared by every local snapshot.
use super::*;
use crate::state::WorkbenchState as S;
use crate::view::blocks::revision::{self, ChangeLabel, VisualDiffEnv};

static ICON_HOLD_EYE: Icon = Icon {
    name: "pica-history-hold-eye",
    view: 16.0,
    body: r#"<path d="M1.8 8C3.2 5.2 5.4 3.8 8 3.8C10.6 3.8 12.8 5.2 14.2 8C12.8 10.8 10.6 12.2 8 12.2C5.4 12.2 3.2 10.8 1.8 8Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><circle cx="8" cy="8" r="2.1" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
};

pub(super) fn source_diff(before: &str, after: &str) -> Vec<crate::agent_inline_review::DiffOp> {
    if before != after && before.trim_end() == after.trim_end() {
        let visible = |s: &str| {
            let prefix = s.trim_end();
            let suffix = s[prefix.len()..]
                .replace(' ', "·")
                .replace('\t', "⇥")
                .replace('\r', "␍")
                .replace('\n', "⏎\n");
            format!("{prefix}{suffix}")
        };
        diff_editorial_tokens(&visible(before), &visible(after))
    } else {
        diff_editorial_tokens(before.trim_end(), after.trim_end())
    }
}

pub(super) fn raw_text(part: &str, theme: WorkbenchTheme) -> El {
    let line = part.trim_end_matches(['\n', '\r']);
    text(if line.is_empty() { " " } else { line }.to_owned())
        .w_full()
        .min_w(0.)
        .font(theme.ui)
        .color(theme.ink)
        .wrap_anywhere()
}

pub(super) fn read(env: &VisualDiffEnv<'_>, key: &str, part: &str, md: bool) -> El {
    if md && let Some(body) = revision::clean(env, key, part) {
        return body;
    }
    raw_text(part, env.theme)
}

pub(super) fn paper_row(body: El) -> El {
    col().w_full().min_w(0.).pl(36.).pr(4.).py(9.).child(body)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn change_row(
    env: &VisualDiffEnv<'_>,
    comparison: &preview::Prepared,
    piece: &preview::Piece,
    index: usize,
    focused: usize,
    detail: Detail,
    md: bool,
    on_action: impl Fn(&mut S, HistoryAction, &mut Tx) + Clone + 'static,
) -> El {
    let key = env.key_prefix;
    let theme = env.theme;
    let target = comparison.target;
    let hunk = piece.hunk;
    let change = &comparison.hunks[hunk];
    let active = focused == hunk;
    let detail = if active { detail } else { Detail::Revision };
    let before = &change.before[piece.before.clone()];
    let after = &change.after[piece.after.clone()];
    let badge = |label: &str, color: Color| text(tr(label)).font(theme.caption_strong).color(color);
    let style = EditorialDiffStyle::rendered(theme);
    let mut content = col().grow(1.).min_w(0.).gap(5.);
    let act = on_action.clone();
    let original = detail == Detail::Original;
    if detail != Detail::Source
        && md
        && !change.grouped
        && let Some(rewrite) = revision::rewrite(
            env,
            key,
            before,
            after,
            if original {
                revision::Rewrite::Original
            } else {
                revision::Rewrite::Current
            },
            move |s: &mut S, tx| {
                let detail = if original {
                    Detail::Revision
                } else {
                    Detail::Original
                };
                act(
                    s,
                    HistoryAction::Inspect {
                        target,
                        hunk,
                        detail,
                    },
                    tx,
                )
            },
        )
    {
        content = content.child(rewrite);
    } else if original {
        content = content.child(if before.is_empty() {
            raw_text(&tr("history.no_original"), theme)
        } else {
            read(env, key, before, md)
        });
    } else if detail == Detail::Revision && md && (before.is_empty() || after.is_empty()) {
        let (part, label, color) = if before.is_empty() {
            (after, "history.added", style.ins_color)
        } else {
            (before, "history.deleted", style.del_color)
        };
        content = content
            .child(badge(label, color))
            .child(read(env, key, part, true));
    } else if detail == Detail::Revision
        && md
        && let Some(body) = revision::inline(env, key, before, after, false)
    {
        content = content.child(body);
    } else {
        content = content.child(editorial_inline_diff_el(&source_diff(before, after), style));
    }
    let label = tr_fmt!("history.section_index",n=>hunk+1);
    let mut mark = col().w(30.).shrink_by(0.).items_center().pt(2.);
    if piece.first {
        mark = mark.child(number(hunk, active, theme));
    }
    let frame_border = if active {
        theme.accent.alpha(if theme.dark { 0.85 } else { 0.78 })
    } else {
        theme.accent.alpha(if theme.dark { 0.42 } else { 0.38 })
    };
    let frame_fill = if active {
        theme.accent.alpha(if theme.dark { 0.08 } else { 0.05 })
    } else {
        theme.accent.alpha(if theme.dark { 0.03 } else { 0.02 })
    };
    row()
        .key(format!("history-hunk-card-{index}"))
        .role("button")
        .label(label)
        .w_full()
        .min_w(0.)
        .items_start()
        .px(10.)
        .py(9.)
        .my(3.)
        .gap(6.)
        .radius(8.0)
        .border(if active { 1.5 } else { 1.0 }, frame_border)
        .fill(frame_fill)
        .hover(theme.hover)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut S, tx: &mut Tx| {
            on_action(
                s,
                HistoryAction::Inspect {
                    target,
                    hunk,
                    detail: Detail::Revision,
                },
                tx,
            )
        })
        .child(mark)
        .child(content)
}

pub(super) fn review_dock(
    ui: &LocalHistoryUiState,
    comparison: &preview::Prepared,
    width: f32,
    theme: WorkbenchTheme,
    read_only: bool,
    md: bool,
    on_action: impl Fn(&mut S, HistoryAction, &mut Tx) + Clone + 'static,
) -> El {
    let target = comparison.target;
    let hunk = ui.focused;
    let detail = ui.detail;
    let count = comparison.hunks.len();
    let compact = width < 560.;
    let nav = |key: &str, glyph: &str, label: &str, hunk: usize| {
        let act = on_action.clone();
        icon_button_tx(key, glyph, tr(label), 26., theme, move |s: &mut S, tx| {
            act(
                s,
                HistoryAction::Inspect {
                    target,
                    hunk,
                    detail: Detail::Revision,
                },
                tx,
            )
        })
        .help(tr(label))
    };
    let act_source = on_action.clone();
    let act_compare = on_action.clone();
    let mut dock = row()
        .key("history-review-dock")
        .items_center()
        .gap(if compact { 2. } else { 6. })
        .radius(10.)
        .padding(5.)
        .fill(theme.raised)
        .border(1., theme.rule.alpha(0.7))
        .child(nav(
            "history-previous",
            "‹",
            "history.previous",
            (hunk + count - 1) % count,
        ))
        .child(
            text(format!("{} / {count}", hunk + 1))
                .font(theme.caption_strong)
                .color(theme.ink),
        )
        .child(nav("history-next", "›", "history.next", (hunk + 1) % count))
        .child(col().w(1.).h(15.).fill(theme.rule))
        .child(
            action_chip_tx(
                "history-toggle-source",
                if compact {
                    "</>".to_owned()
                } else {
                    tr("history.source")
                },
                Tone::Neutral,
                detail == Detail::Source,
                false,
                theme,
                move |s: &mut S, tx| {
                    act_source(
                        s,
                        HistoryAction::Inspect {
                            target,
                            hunk,
                            detail: if detail == Detail::Source {
                                Detail::Revision
                            } else {
                                Detail::Source
                            },
                        },
                        tx,
                    )
                },
            )
            .help(tr("history.source")),
        );
    let hold_label = tr("history.hold_original");
    let holding = detail == Detail::Original;
    let hold = row()
        .key("history-hold-original")
        .role("button")
        .label(hold_label.clone())
        .checked(holding)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .items_center()
        .h(26.)
        .px(8.)
        .gap(5.)
        .radius(6.)
        .shrink_by(0.)
        .fill(if holding {
            theme.accent.alpha(if theme.dark { 0.22 } else { 0.14 })
        } else {
            theme.sunken
        })
        .border(
            1.0,
            if holding {
                theme.accent.alpha(0.75)
            } else {
                theme.rule.alpha(0.85)
            },
        )
        .hover(if holding {
            theme.accent.alpha(if theme.dark { 0.26 } else { 0.18 })
        } else {
            theme.hover
        })
        .help(hold_label.clone())
        .child(
            icon(&ICON_HOLD_EYE, 13.5)
                .color(if holding { theme.accent } else { theme.muted })
                .shrink_by(0.)
                .a11y_hidden(),
        )
        .child(
            text(if compact {
                tr("history.original")
            } else {
                hold_label
            })
            .font(if holding {
                theme.caption_strong
            } else {
                theme.caption
            })
            .color(if holding { theme.accent } else { theme.ink })
            .single_line()
            .a11y_hidden(),
        );
    dock = dock.child(hold.on_drag(move |s: &mut S, drag, tx| {
        let next = match drag.phase {
            rune::Phase::Down => {
                // Rune rebuilds the button while it holds pointer capture.
                // Remember which view to resume on release, even outside it.
                drag.data = match detail {
                    Detail::Source => 1.,
                    Detail::Original => 2.,
                    Detail::Revision => 0.,
                };
                Detail::Original
            }
            rune::Phase::Up if drag.data == 1. => Detail::Source,
            rune::Phase::Up if drag.cancelled() && drag.data == 2. => Detail::Original,
            rune::Phase::Up => Detail::Revision,
            rune::Phase::Move => {
                tx.live_only();
                return;
            }
        };
        act_compare(
            s,
            HistoryAction::Inspect {
                target,
                hunk,
                detail: next,
            },
            tx,
        )
    }));
    if !read_only && let Some(selected) = comparison.hunks.get(hunk) {
        let summary = describe(selected, md && comparison.renderable[hunk]);
        let label = if selected.grouped {
            "history.restore_group"
        } else if summary.kind == "history.grid_kind" && summary.values.is_none() {
            "history.changed_grid"
        } else {
            "history.restore_here"
        };
        if !compact {
            let outcome = match summary.values {
                Some((old, new))
                    if !old.is_empty()
                        && !new.is_empty()
                        && old.chars().count() + new.chars().count() <= 24 =>
                {
                    format!("{new} → {old}")
                }
                _ => tr(summary.kind),
            };
            // Reserve the same width on every change. The next arrow and the
            // restore button must not move under a stationary pointer.
            dock = dock.child(col().w(1.).h(15.).fill(theme.rule)).child(
                row().w(126.).center().child(
                    text(outcome.clone())
                        .key("history-restore-outcome")
                        .max_w(126.)
                        .truncate()
                        .help(outcome)
                        .font(theme.caption)
                        .color(theme.muted),
                ),
            );
        }
        dock = dock.child(action_chip_tx(
            format!("history-restore-hunk-{hunk}"),
            tr(label),
            Tone::Primary,
            true,
            false,
            theme,
            move |s: &mut S, tx| {
                on_action(
                    s,
                    HistoryAction::Restore {
                        target,
                        hunk: Some(hunk),
                    },
                    tx,
                )
            },
        ));
    }
    row()
        .w_full()
        .justify_center()
        .py(14.)
        .child(crate::theme::frosted_surface(dock, theme, 10.))
}

fn number(index: usize, active: bool, theme: WorkbenchTheme) -> El {
    let mut badge = row()
        .h(22.)
        .min_w(22.)
        .px(4.)
        .radius(11.)
        .shrink_by(0.)
        .center();
    badge = if active {
        badge.fill(theme.accent)
    } else {
        badge.border(1., theme.rule.alpha(0.8))
    };
    badge.child(
        text(format!("{:02}", index + 1))
            .font(theme.caption_strong)
            .color(if active {
                theme.kit().c.text_contrast
            } else {
                theme.muted
            }),
    )
}

fn describe(change: &HistoryHunk, md: bool) -> ChangeLabel {
    let (before, after) = (change.before.as_str(), change.after.as_str());
    let short = before.len().max(after.len()) <= 1536 && !change.grouped;
    if md
        && short
        && let Some(label) = revision::describe(before, after)
    {
        return label;
    }
    let kind = if before.is_empty() {
        "history.added"
    } else if after.is_empty() {
        "history.deleted"
    } else if md
        && short
        && crate::agent_inline_review::adaptive::compute_change_ratio(before, after)
            >= crate::agent_inline_review::adaptive::HEAVY_REWRITE_THRESHOLD
    {
        "history.rewritten"
    } else {
        "history.text_kind"
    };
    let sample = if after.is_empty() { before } else { after };
    let title = sample
        .chars()
        .take(40)
        .collect::<String>()
        .trim_start_matches(['#', '>', ' '])
        .replace(['\n', '\r'], " ");
    ChangeLabel {
        kind,
        title,
        values: None,
    }
}

pub(super) fn change_list(
    comparison: Arc<preview::Prepared>,
    focused: usize,
    md: bool,
    theme: WorkbenchTheme,
    on_action: impl Fn(&mut S, HistoryAction, &mut Tx) + Clone + 'static,
) -> El {
    let count = comparison.hunks.len();
    let target = comparison.target;
    let version = comparison.live_hash
        ^ target.snapshot.rotate_left(32)
        ^ theme.cache_signature()
        ^ (focused as u64).rotate_left(8);
    let list = virtual_diff_list(
        "history-change-scroll",
        "history-change-list",
        count,
        50.,
        version,
        6.,
        &theme.kit(),
        move |_: &S, idx| Cow::Owned(format!("history-jump-{idx}")),
        move |_: &S, idx| {
            let Some(hunk) = comparison.hunks.get(idx) else {
                return empty_virtual_row(50.);
            };
            let label = describe(hunk, md && comparison.renderable[idx]);
            let kind = tr(label.kind);
            let active = focused == idx;
            let select = on_action.clone();
            let mut item = row()
                .w_full()
                .min_w(0.)
                .h(48.)
                .items_center()
                .gap(8.)
                .role("button")
                .label(format!("{} · {}", kind, label.title))
                .a11y_selected(active)
                .cursor(Cursor::Pointer)
                .focusable(true)
                .px(8.)
                .radius(7.)
                .hover(theme.hover)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    select(
                        s,
                        HistoryAction::Inspect {
                            target,
                            hunk: idx,
                            detail: Detail::Revision,
                        },
                        tx,
                    )
                });
            if active {
                item = item.fill(theme.raised).border(1., theme.rule.alpha(0.86));
            }
            col().w_full().min_w(0.).pb(2.).child(
                item.child(number(idx, active, theme)).child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(2.)
                        .child(text(kind).font(theme.caption).color(if active {
                            theme.accent
                        } else {
                            theme.muted
                        }))
                        .child(
                            text(label.title)
                                .w_full()
                                .min_w(0.)
                                .truncate()
                                .font(if active { theme.label_sm } else { theme.detail })
                                .color(theme.ink),
                        ),
                ),
            )
        },
    );
    col()
        .key("history-locations")
        .w_full()
        .min_h(0.)
        .grow(1.)
        .border_sides([1., 0., 0., 0.], theme.rule.alpha(0.7))
        .child(
            text(tr_fmt!("history.hunks_summary",count=>count))
                .font(theme.caption)
                .color(theme.muted)
                .pl(15.)
                .pt(14.)
                .pb(4.),
        )
        .child(list)
}
