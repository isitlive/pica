//! Unified, draggable, rounded bottom workbench dock (`Problems | Agent Review | Activity`).
//!
//! Uses a cohesive Left-Rail + Top Action Bar morphology across all three modes:
//! - Left vertical rail (`136pt`): unified navigation across Workspace Problems,
//!   Agent Review, and Activity & Notices, with quiet contextual metadata
//!   anchored at the bottom of the rail (never cluttering the top toolbar).
//! - Right content pane: a calm 38pt top bar with the active mode's segmented
//!   filter/mode switch on the left and crisp icon-only action buttons + universal
//!   Expand/Close controls on the right.

use rune::{Color, Cursor, El, Icon, Key, Tx, col, el, icon, row, spacer, text};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, Loader, SegmentedControl, glyphs};

use super::bottom_dock_review::agent_review_panel_view;
use super::width::{
    BOTTOM_DOCK_DEFAULT_H, BOTTOM_DOCK_MIN_H, BOTTOM_INSET, FRAME_RADIUS, bottom_dock_max_height,
    bottom_dock_visible, document_stage_insets, effective_bottom_dock_height,
};
use crate::agent_inline_review::InlineDiffViewMode;
use crate::i18n::{tr, tr_fmt};
use crate::problems::{ProblemFilter, ProblemsCommand};
use crate::state::{WinKey, WindowView, WorkbenchState};
use crate::status_chrome::{ICON_BOT, StatusAction};
use crate::theme::{TNUM, WorkbenchTheme};
use crate::ui_kit::{button_base, vertical_resize_handle};
use crate::workbench_host::{ActivityFilter, BottomDockTab};

const LEFT_RAIL_WIDTH: f32 = 138.0;
const LEFT_RAIL_COMPACT_WIDTH: f32 = 44.0;

static ICON_EXPAND_UP: Icon = Icon {
    name: "pica-dock-expand-up",
    view: 16.0,
    body: r#"<path d="M4.2 10.2L8 6.4L11.8 10.2" stroke="currentColor" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

static ICON_RESTORE_DOWN: Icon = Icon {
    name: "pica-dock-restore-down",
    view: 16.0,
    body: r#"<path d="M4.2 6.2L8 10.0L11.8 6.2" stroke="currentColor" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

static ICON_DOCK_BELL: Icon = Icon {
    name: "pica-dock-bell",
    view: 16.0,
    body: r#"<path d="M8 2V1.5M4.2 6a3.8 3.8 0 0 1 7.6 0v1.3c0 1.6.7 2.6 1.5 3.6H2.7c.8-1 1.5-2 1.5-3.6V6ZM6.6 12.9a1.6 1.6 0 0 0 2.8 0" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

static ICON_DOCK_REFRESH: Icon = Icon {
    name: "pica-dock-refresh",
    view: 16.0,
    body: r#"<path d="M13 8A5 5 0 1 1 11.4 4.35M13 2.5V5.5H10" stroke="currentColor" stroke-width="1.45" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

static ICON_DOCK_FIX: Icon = Icon {
    name: "pica-dock-fix",
    view: 16.0,
    body: r#"<path d="M8 2.2L9.3 5.9L13 7.2L9.3 8.5L8 12.2L6.7 8.5L3 7.2L6.7 5.9L8 2.2Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><path d="M12.2 10.8L12.8 12.4L14.4 13L12.8 13.6L12.2 15.2L11.6 13.6L10 13L11.6 12.4L12.2 10.8Z" fill="currentColor"/>"#,
};

static ICON_DOCK_EYE: Icon = Icon {
    name: "pica-dock-eye",
    view: 16.0,
    body: r#"<path d="M1.8 8C3.2 5.2 5.4 3.8 8 3.8C10.6 3.8 12.8 5.2 14.2 8C12.8 10.8 10.6 12.2 8 12.2C5.4 12.2 3.2 10.8 1.8 8Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><circle cx="8" cy="8" r="2.1" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
};

static ICON_DOCK_CHECK_ALL: Icon = Icon {
    name: "pica-dock-check-all",
    view: 16.0,
    body: r#"<path d="M2.2 8.4L5.2 11.4L10.8 4.8M7.6 11.4L13.8 4.8" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

static ICON_DOCK_TRASH: Icon = Icon {
    name: "pica-dock-trash",
    view: 16.0,
    body: r#"<path d="M2.8 4.2H13.2M6 4.2V2.8H10V4.2M4.4 4.2L5 13.2H11L11.6 4.2" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// Renders the animated bottom workbench dock slot inside `workspace-stage-col`.
pub(crate) fn bottom_dock_view(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    window_key: &str,
    theme: WorkbenchTheme,
) -> El {
    let window = window_view.window;
    let wk = WinKey::new(window_key);
    let open = bottom_dock_visible(window);
    let disclosure = theme.kit().motion.disclosure;
    let height = effective_bottom_dock_height(window);
    let max_h = bottom_dock_max_height(window);
    let expanded = window.sub.bottom_dock_expanded;

    let mut slot = col()
        .key("problems-drawer-slot")
        .w_full()
        .h(if open { height } else { 0.0 })
        .shrink_by(0.0)
        .min_w(0.0)
        .clip_soft(0.0)
        .frame_motion(disclosure);
    if !open {
        return slot;
    }
    if !expanded {
        slot = slot.live_height(&window.bottom_dock_height_live);
    }

    let (inset_l, inset_r, _, border) = document_stage_insets(window);
    let stage_w = super::width::dock_width(window);
    let compact_rail = stage_w < 580.0;
    let rail_w = if compact_rail {
        LEFT_RAIL_COMPACT_WIDTH
    } else {
        LEFT_RAIL_WIDTH
    };
    let content_w = (stage_w - rail_w).max(260.0);

    let k_read = wk.clone();
    let k_live = wk.clone();
    let k_commit = wk.clone();
    let drag_handle = vertical_resize_handle::<WorkbenchState>(
        "bottom-dock-resize-handle",
        tr("bottom_dock.resize"),
        BOTTOM_DOCK_MIN_H,
        max_h,
        BOTTOM_DOCK_DEFAULT_H,
        theme,
        move |s| {
            s.with_window(&k_read, |w| {
                if w.sub.bottom_dock_expanded {
                    effective_bottom_dock_height(w)
                } else {
                    w.bottom_dock_height
                }
            })
        },
        move |s, next| {
            s.with_window_mut(&k_live, |w| {
                w.sub.bottom_dock_expanded = false;
                if (w.bottom_dock_height_live.get() - next).abs() > 0.01 {
                    w.bottom_dock_height_live.set(next);
                }
            });
        },
        move |s, final_h| {
            s.with_window_mut(&k_commit, |w| {
                w.sub.bottom_dock_expanded = false;
                w.bottom_dock_height = final_h;
                w.bottom_dock_height_live.set(final_h);
            });
        },
    );

    let active_tab = window.sub.bottom_dock_tab;
    let left_rail = build_left_nav_rail(state, window_view, &wk, active_tab, compact_rail, theme);
    let top_bar = build_content_top_bar(
        state,
        window_view,
        &wk,
        active_tab,
        content_w,
        expanded,
        theme,
    );

    let k_get = wk.clone();
    let body = match active_tab {
        BottomDockTab::Problems => crate::problems::view_body::<WorkbenchState>(
            state,
            theme,
            content_w,
            move |s| &s.windows[k_get.as_str()].sub.problems,
            wk.on_action_tx(crate::workbench_host::dispatch_problems_command),
        ),
        BottomDockTab::AgentReview => {
            agent_review_panel_view(state, window_view, &wk, content_w, theme)
        }
        BottomDockTab::Activity => {
            crate::status_chrome::activity_center_body_view_filtered::<WorkbenchState>(
                &window.sub.tasks,
                &window.sub.notifications,
                window.sub.bottom_dock_activity_filter,
                true,
                theme,
                wk.on_action_tx(crate::workbench_host::dispatch_status_action),
            )
        }
    };

    let right_pane = col()
        .key("bottom-dock-content")
        .grow(1.0)
        .h_full()
        .min_w(0.0)
        .min_h(0.0)
        .child(top_bar)
        .child(
            col()
                .key("bottom-dock-body")
                .w_full()
                .grow(1.0)
                .min_w(0.0)
                .min_h(0.0)
                .child(
                    body.transition(rune::Transition::none())
                        .mount_whole()
                        .motion_intent(rune::MotionIntent::CUT),
                ),
        );

    let card = row()
        .key("bottom-dock-card")
        .w_full()
        .grow(1.0)
        .min_w(0.0)
        .min_h(0.0)
        .radius(FRAME_RADIUS)
        .clip_rounded(FRAME_RADIUS)
        .fill(theme.paper)
        .border(
            border,
            theme.rule.alpha(if theme.dark { 0.65 } else { 0.85 }),
        )
        .child(left_rail)
        .child(right_pane);

    let k_esc = wk.clone();
    let mut drawer = col()
        .key("problems-drawer")
        .w_full()
        .h(height)
        .min_w(0.0)
        .pl(inset_l)
        .pr(inset_r)
        .pb(BOTTOM_INSET)
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .transition(rune::Transition::opacity().springs(rune::SpringPair::new(
            rune::Spring::new(0.18, 0.0),
            rune::Spring::new(0.22, 0.0),
        )))
        .on_key(move |s: &mut WorkbenchState, ev: &rune::KeyEvent, tx| {
            if matches!(ev.key, Key::Escape) {
                s.with_window_ctx(&k_esc, |ctx| {
                    ctx.window.sub.problems_drawer_open = false;
                    ctx.window.sub.bottom_dock_expanded = false;
                    ctx.window.sub.sync_visibility(ctx.workspace);
                    crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                });
                true
            } else {
                false
            }
        })
        .child(drag_handle)
        .child(card);

    if !expanded {
        drawer = drawer.live_height(&window.bottom_dock_height_live);
    }

    slot.child(drawer)
}

/// Left vertical navigation rail unifying Problems, Agent Review, and Activity,
/// with quiet contextual metadata anchored at the bottom of the rail.
fn build_left_nav_rail(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    active_tab: BottomDockTab,
    compact: bool,
    theme: WorkbenchTheme,
) -> El {
    let window = window_view.window;
    let problem_counts = window.sub.problems.counts();
    let review_pending = state.unified_review_pending_count(window);
    let locked = window.settings_panel.applied_settings().mcp.write_mode
        == pica_settings::McpWriteMode::ReadOnly;
    let activity_active = window.sub.tasks.active().len();
    let activity_attention =
        window.sub.notifications.len() + window.sub.tasks.attention_task_count();
    let activity_badge = activity_active + activity_attention;

    let nav_item = |key: &'static str,
                    glyph: &'static Icon,
                    label: String,
                    count: usize,
                    tab: BottomDockTab,
                    accent_count: Option<Color>| {
        let selected = active_tab == tab;
        let k_tab = wk.clone();
        let tip = if count > 0 {
            format!("{label} ({count})")
        } else {
            label.clone()
        };
        let icon_color = if selected {
            theme.accent
        } else {
            accent_count.unwrap_or(theme.muted)
        };
        let mut item = row()
            .key(key)
            .role("tab")
            .label(tip.clone())
            .help(tip)
            .a11y_selected(selected)
            .focusable(true)
            .preserve_focus_on_press(true)
            .cursor(Cursor::Pointer)
            .w_full()
            .h(30.0)
            .px(if compact { 0.0 } else { 9.0 })
            .gap(7.0)
            .items_center()
            .radius(6.0)
            .fill(if selected {
                theme.active_tab
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected {
                theme.active_tab
            } else {
                theme.hover
            })
            .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| {
                tx.instant();
                s.with_window_ctx(&k_tab, |ctx| {
                    ctx.window.sub.bottom_dock_tab = tab;
                    if tab == BottomDockTab::Activity {
                        ctx.window.sub.tasks.mark_all_read();
                    }
                    ctx.window.sub.sync_visibility(ctx.workspace);
                });
            });
        if compact {
            item = item.center();
        }
        item = item.child(
            icon(glyph, 13.5)
                .color(icon_color)
                .shrink_by(0.0)
                .a11y_hidden(),
        );
        if !compact {
            item = item.child(
                text(label)
                    .font(if selected {
                        theme.label_sm
                    } else {
                        theme.detail
                    })
                    .color(if selected { theme.ink } else { theme.muted })
                    .truncate()
                    .min_w(0.0)
                    .grow(1.0)
                    .a11y_hidden(),
            );
            if count > 0 {
                let count_fg =
                    accent_count.unwrap_or(if selected { theme.ink } else { theme.muted });
                item = item.child(
                    text(count.to_string())
                        .font(theme.mono_xs.features(TNUM))
                        .color(count_fg)
                        .shrink_by(0.0)
                        .single_line()
                        .a11y_hidden(),
                );
            }
        }
        item
    };

    let prob_color = if problem_counts.errors > 0 {
        Some(theme.error)
    } else if problem_counts.total > 0 {
        Some(theme.warning)
    } else {
        None
    };
    let rev_color = if review_pending > 0 {
        Some(theme.accent)
    } else if locked {
        Some(theme.warning)
    } else {
        None
    };
    let act_color = if activity_attention > 0 {
        Some(theme.warning)
    } else if activity_active > 0 {
        Some(theme.accent)
    } else {
        None
    };

    let footer_meta = if compact {
        None
    } else {
        match active_tab {
            BottomDockTab::Problems => window.sub.problems.workspace_report().map(
                |report| tr_fmt!("bottom_dock.files_scanned_compact", files => report.files.len()),
            ),
            BottomDockTab::AgentReview => Some(tr(if locked {
                "bottom_dock.meta_readonly"
            } else {
                "bottom_dock.meta_writable"
            })),
            BottomDockTab::Activity => {
                let total = window.sub.notifications.len()
                    + window.sub.tasks.active().len()
                    + window.sub.tasks.history().len();
                (total > 0).then(|| tr_fmt!("bottom_dock.meta_entries", count => total))
            }
        }
    };

    let mut rail = col()
        .key("bottom-dock-tabs")
        .role("tablist")
        .w(if compact {
            LEFT_RAIL_COMPACT_WIDTH
        } else {
            LEFT_RAIL_WIDTH
        })
        .h_full()
        .shrink_by(0.0)
        .px(if compact { 6.0 } else { 8.0 })
        .py(8.0)
        .gap(3.0)
        .fill(theme.sunken)
        .border_sides([0.0, 1.0, 0.0, 0.0], theme.rule.alpha(0.45))
        .child(nav_item(
            "bottom-dock-tab-problems",
            &glyphs::CIRCLE_X,
            tr("problems.workspace_title"),
            problem_counts.total,
            BottomDockTab::Problems,
            prob_color,
        ))
        .child(nav_item(
            "bottom-dock-tab-review",
            if locked { &glyphs::LOCK } else { &ICON_BOT },
            tr("status.agent_review"),
            review_pending,
            BottomDockTab::AgentReview,
            rev_color,
        ))
        .child(nav_item(
            "bottom-dock-tab-activity",
            &ICON_DOCK_BELL,
            tr("bottom_dock.tab_activity"),
            activity_badge,
            BottomDockTab::Activity,
            act_color,
        ))
        .child(spacer());

    if let Some(meta) = footer_meta {
        rail = rail.child(
            text(meta)
                .key("problems-scan-summary")
                .px(8.0)
                .pb(2.0)
                .font(theme.micro.features(TNUM))
                .color(theme.muted.alpha(0.85))
                .truncate()
                .min_w(0.0)
                .transition(rune::Transition::none())
                .mount_whole()
                .motion_intent(rune::MotionIntent::CUT),
        );
    }
    rail
}

/// Unified 38pt top bar above the active content view:
/// left = segmented filter/mode switch, right = crisp icon-only actions + Expand/Close.
#[allow(clippy::too_many_arguments)]
fn build_content_top_bar(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    active_tab: BottomDockTab,
    content_w: f32,
    expanded: bool,
    theme: WorkbenchTheme,
) -> El {
    let kit = theme.kit();
    let window = window_view.window;
    let review_pending = state.unified_review_pending_count(window);
    let compact = content_w < 460.0;

    let (left_controls, right_actions) = match active_tab {
        BottomDockTab::Problems => build_problems_bar(window, wk, compact, theme, &kit),
        BottomDockTab::AgentReview => {
            build_review_bar(state, window_view, wk, review_pending, theme, &kit)
        }
        BottomDockTab::Activity => build_activity_bar(window, wk, theme, &kit),
    };

    let k_exp = wk.clone();
    let expand_tip = tr(if expanded {
        "bottom_dock.restore"
    } else {
        "bottom_dock.expand"
    });
    let expand_btn = IconButton::new(if expanded {
        &ICON_RESTORE_DOWN
    } else {
        &ICON_EXPAND_UP
    })
    .variant(IconButtonVariant::GhostMuted)
    .control_size(ControlSize::Small)
    .label(expand_tip.clone())
    .help(expand_tip)
    .on_press(move |s: &mut WorkbenchState| {
        s.with_window_mut(&k_exp, |w| {
            w.sub.bottom_dock_expanded = !w.sub.bottom_dock_expanded;
            let next_h = effective_bottom_dock_height(w);
            w.bottom_dock_height_live.set(next_h);
        });
    })
    .build(&kit)
    .key("bottom-dock-expand");

    let k_close = wk.clone();
    let close_btn = IconButton::new(&glyphs::CLOSE)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(tr("definitions.close"))
        .help(tr("definitions.close"))
        .on_press(move |s: &mut WorkbenchState, tx: &mut Tx| {
            s.with_window_ctx(&k_close, |ctx| {
                ctx.window.sub.problems_drawer_open = false;
                ctx.window.sub.bottom_dock_expanded = false;
                ctx.window.sub.sync_visibility(ctx.workspace);
                crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
            });
        })
        .build(&kit)
        .key("problems-drawer-close");

    let mut trailing = row().items_center().gap(3.0).shrink_by(0.0);
    if let Some(actions_row) = right_actions {
        trailing = trailing
            .child(
                actions_row
                    .transition(rune::Transition::none())
                    .mount_whole()
                    .motion_intent(rune::MotionIntent::CUT),
            )
            .child(
                el().w(1.0)
                    .h(14.0)
                    .mx(3.0)
                    .fill(theme.rule.alpha(0.5))
                    .shrink_by(0.0)
                    .a11y_hidden(),
            );
    }
    trailing = trailing.child(expand_btn).child(close_btn);

    row()
        .key("bottom-dock-header")
        .w_full()
        .min_w(0.0)
        .h(38.0)
        .px(12.0)
        .gap(8.0)
        .items_center()
        .fill(theme.paper)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.5))
        .child(
            left_controls
                .transition(rune::Transition::none())
                .mount_whole()
                .motion_intent(rune::MotionIntent::CUT),
        )
        .child(spacer())
        .child(trailing)
}

fn dock_icon_action(
    key: &'static str,
    glyph: &'static Icon,
    tip: String,
    fg: Color,
    hover_bg: Color,
    theme: WorkbenchTheme,
    on_press: impl Fn(&mut WorkbenchState, &mut Tx) + 'static,
) -> El {
    button_base(key, tip.clone(), theme)
        .help(tip)
        .preserve_focus_on_press(true)
        .size(26.0, 26.0)
        .center()
        .radius(6.0)
        .shrink_by(0.0)
        .cursor(Cursor::Pointer)
        .fill(Color::TRANSPARENT)
        .hover(hover_bg)
        .on_press(on_press)
        .child(icon(glyph, 14.0).color(fg).a11y_hidden())
}

fn build_problems_bar(
    window: &crate::state::WindowState,
    wk: &WinKey,
    compact: bool,
    theme: WorkbenchTheme,
    kit: &rune_kit::Kit,
) -> (El, Option<El>) {
    let panel = &window.sub.problems;
    let counts = panel.counts();
    let scanning = panel.is_scanning();

    let filter_labels = [
        tr("problems.filter_all"),
        tr("problems.filter_errors"),
        tr("problems.filter_fixable"),
    ];
    let mut filter_ctrl = SegmentedControl::new(&filter_labels, Some(panel.filter().index()))
        .label(tr("problems.workspace_title"));
    if !compact {
        filter_ctrl = filter_ctrl
            .trailing(
                0,
                text(counts.total.to_string())
                    .font(theme.mono_xs.features(TNUM))
                    .color(theme.muted)
                    .a11y_hidden(),
            )
            .trailing(
                1,
                text(counts.errors.to_string())
                    .font(theme.mono_xs.features(TNUM))
                    .color(if counts.errors > 0 {
                        theme.error
                    } else {
                        theme.muted
                    })
                    .a11y_hidden(),
            )
            .trailing(
                2,
                text(counts.fixable.to_string())
                    .font(theme.mono_xs.features(TNUM))
                    .color(if counts.fixable > 0 {
                        theme.accent
                    } else {
                        theme.muted
                    })
                    .a11y_hidden(),
            );
    }
    let filter_el = filter_ctrl
        .fit()
        .on_pick(wk.on_action_tx(|s, k, idx: usize, tx| {
            crate::workbench_host::dispatch_problems_command(
                s,
                k,
                ProblemsCommand::SetFilter(ProblemFilter::from_index(idx)),
                tx,
            );
        }))
        .build(kit)
        .key("problems-filter");

    let mut actions = row().key("problems-actions").items_center().gap(3.0);
    if scanning {
        actions = actions
            .child(
                el().key("workspace-scan")
                    .size(26.0, 26.0)
                    .center()
                    .child(Loader::new().size(13.0).color(theme.accent).build(kit)),
            )
            .child(dock_icon_action(
                "workspace-cancel-scan",
                &glyphs::CLOSE,
                tr("documents.cancel"),
                theme.muted,
                theme.hover,
                theme,
                wk.on_tx(|s, k, tx| {
                    crate::workbench_host::dispatch_problems_command(
                        s,
                        k,
                        ProblemsCommand::CancelScan,
                        tx,
                    );
                }),
            ));
    } else {
        actions = actions.child(dock_icon_action(
            "workspace-scan",
            &ICON_DOCK_REFRESH,
            tr("problems.scan"),
            theme.muted,
            theme.hover,
            theme,
            wk.on_tx(|s, k, tx| {
                crate::workbench_host::dispatch_problems_command(
                    s,
                    k,
                    ProblemsCommand::ScanWorkspace,
                    tx,
                );
            }),
        ));
    }

    if counts.fixable_files > 0 && !scanning {
        actions = actions.child(dock_icon_action(
            "workspace-fix-all",
            &ICON_DOCK_FIX,
            tr("problems.fix_safe_all"),
            theme.accent,
            theme.accent.alpha(if theme.dark { 0.18 } else { 0.12 }),
            theme,
            wk.on_tx(|s, k, tx| {
                crate::workbench_host::dispatch_problems_command(
                    s,
                    k,
                    ProblemsCommand::ApplyAllSafeFixes,
                    tx,
                );
            }),
        ));
    }

    (filter_el, Some(actions))
}

fn build_review_bar(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    review_pending: usize,
    theme: WorkbenchTheme,
    _kit: &rune_kit::Kit,
) -> (El, Option<El>) {
    let locked = window_view
        .window
        .settings_panel
        .applied_settings()
        .mcp
        .write_mode
        == pica_settings::McpWriteMode::ReadOnly;

    let perm_writable = row()
        .key("agent-perm-writable")
        .role("radio")
        .label(tr("agent_center.writable"))
        .checked(!locked)
        .focusable(true)
        .preserve_focus_on_press(true)
        .h(22.0)
        .px(7.0)
        .center()
        .radius(4.0)
        .cursor(Cursor::Pointer)
        .fill(if !locked {
            theme.paper
        } else {
            Color::TRANSPARENT
        })
        .hover(if !locked { theme.paper } else { theme.hover })
        .on_press(wk.on_tx(|s, k, tx| {
            crate::workbench_host::dispatch_status_action(
                s,
                k,
                StatusAction::SetAgentReadOnly(false),
                tx,
            );
        }))
        .child(
            text(tr("agent_center.writable"))
                .font(if !locked {
                    theme.caption_strong
                } else {
                    theme.caption
                })
                .color(if !locked { theme.ink } else { theme.muted })
                .single_line()
                .a11y_hidden(),
        );

    let perm_readonly = row()
        .key("agent-perm-readonly")
        .role("radio")
        .label(tr("agent_center.read_only"))
        .checked(locked)
        .focusable(true)
        .preserve_focus_on_press(true)
        .h(22.0)
        .px(7.0)
        .gap(4.0)
        .center()
        .radius(4.0)
        .cursor(Cursor::Pointer)
        .fill(if locked {
            theme.warning.alpha(if theme.dark { 0.22 } else { 0.16 })
        } else {
            Color::TRANSPARENT
        })
        .hover(if locked {
            theme.warning.alpha(if theme.dark { 0.26 } else { 0.20 })
        } else {
            theme.hover
        })
        .on_press(wk.on_tx(|s, k, tx| {
            crate::workbench_host::dispatch_status_action(
                s,
                k,
                StatusAction::SetAgentReadOnly(true),
                tx,
            );
        }))
        .child(
            icon(&glyphs::LOCK, 10.5)
                .color(if locked { theme.warning } else { theme.muted })
                .shrink_by(0.0)
                .a11y_hidden(),
        )
        .child(
            text(tr("agent_center.read_only"))
                .font(if locked {
                    theme.caption_strong
                } else {
                    theme.caption
                })
                .color(if locked { theme.warning } else { theme.muted })
                .single_line()
                .a11y_hidden(),
        );

    let perm_group = row()
        .key("agent-perm-group")
        .role("radiogroup")
        .label(tr("agent_center.permission_label"))
        .items_center()
        .padding(2.0)
        .gap(2.0)
        .radius(6.0)
        .fill(theme.canvas)
        .shrink_by(0.0)
        .child(perm_writable)
        .child(perm_readonly);

    let mut left = row()
        .key("bottom-dock-review-controls")
        .items_center()
        .gap(6.0)
        .min_w(0.0)
        .shrink()
        .child(perm_group);

    if review_pending == 0 {
        return (left, None);
    }

    let active_mode = state.app.inline_review.view_mode();
    let mut mode_group = row()
        .key("bottom-dock-review-modes")
        .role("radiogroup")
        .label(tr("a11y.diff_mode"))
        .items_center()
        .padding(2.0)
        .gap(2.0)
        .radius(6.0)
        .fill(theme.canvas)
        .shrink_by(0.0);
    for (mode, slug, short_key, full_key) in [
        (
            InlineDiffViewMode::Clean,
            "clean",
            "review.mode_clean_short",
            "review.inline_mode_clean",
        ),
        (
            InlineDiffViewMode::Inline,
            "inline",
            "review.mode_inline_short",
            "review.inline_mode_inline",
        ),
    ] {
        let selected = active_mode == mode;
        mode_group = mode_group.child(
            button_base(
                format!("bottom-dock-review-mode-{slug}"),
                tr(full_key),
                theme,
            )
            .checked(selected)
            .preserve_focus_on_press(true)
            .h(22.0)
            .px(7.0)
            .center()
            .radius(4.0)
            .fill(if selected {
                theme.paper
            } else {
                Color::TRANSPARENT
            })
            .hover(if selected { theme.paper } else { theme.hover })
            .on_press(wk.on_tx(move |s, k, tx| {
                tx.instant();
                crate::workbench_host::inline_review_set_mode_and_center(s, k, mode, tx);
            }))
            .child(
                text(tr(short_key))
                    .font(if selected {
                        theme.caption_strong
                    } else {
                        theme.caption
                    })
                    .color(if selected { theme.ink } else { theme.muted })
                    .single_line()
                    .a11y_hidden(),
            ),
        );
    }
    left = left.child(mode_group);

    let peeking = state.app.inline_review.is_peeking_original();
    let hold_label = tr("history.hold_original");
    let hold_btn = row()
        .key("bottom-dock-hold-original")
        .role("button")
        .label(hold_label.clone())
        .help(hold_label)
        .checked(peeking)
        .focusable(true)
        .preserve_focus_on_press(true)
        .cursor(Cursor::Pointer)
        .size(26.0, 26.0)
        .center()
        .radius(6.0)
        .shrink_by(0.0)
        .fill(if peeking {
            theme.accent.alpha(if theme.dark { 0.22 } else { 0.14 })
        } else {
            Color::TRANSPARENT
        })
        .hover(theme.hover)
        .on_drag(|s: &mut WorkbenchState, drag, tx| match drag.phase {
            rune::Phase::Down => {
                tx.instant();
                s.app.inline_review.set_peek_original(true);
            }
            rune::Phase::Up => {
                tx.instant();
                s.app.inline_review.set_peek_original(false);
            }
            rune::Phase::Move => {
                if drag.cancelled() {
                    tx.instant();
                    s.app.inline_review.set_peek_original(false);
                } else {
                    tx.live_only();
                }
            }
        })
        .child(
            icon(&ICON_DOCK_EYE, 14.5)
                .color(if peeking { theme.accent } else { theme.muted })
                .a11y_hidden(),
        );

    let actions = row()
        .items_center()
        .gap(3.0)
        .child(hold_btn)
        .child(dock_icon_action(
            "agent-center-revert-all",
            &glyphs::CLOSE,
            tr("review.inline_revert_all"),
            theme.error,
            theme.error.alpha(if theme.dark { 0.18 } else { 0.12 }),
            theme,
            wk.on_tx(|s, k, tx| {
                crate::workbench_host::inline_review_decide_all_unified(s, k, false, tx);
            }),
        ))
        .child(dock_icon_action(
            "agent-center-keep-all",
            &ICON_DOCK_CHECK_ALL,
            tr("review.inline_keep_all"),
            theme.accent,
            theme.accent.alpha(if theme.dark { 0.18 } else { 0.12 }),
            theme,
            wk.on_tx(|s, k, tx| {
                crate::workbench_host::inline_review_decide_all_unified(s, k, true, tx);
            }),
        ));

    (left, Some(actions))
}

fn build_activity_bar(
    window: &crate::state::WindowState,
    wk: &WinKey,
    theme: WorkbenchTheme,
    kit: &rune_kit::Kit,
) -> (El, Option<El>) {
    let filter_labels = [
        tr("bottom_dock.activity_all"),
        tr("bottom_dock.activity_alerts"),
        tr("bottom_dock.activity_tasks"),
    ];
    let k_pick = wk.clone();
    let filter_el = SegmentedControl::new(
        &filter_labels,
        Some(window.sub.bottom_dock_activity_filter.index()),
    )
    .label(tr("bottom_dock.tab_activity"))
    .fit()
    .on_pick(move |s: &mut WorkbenchState, idx: usize, tx: &mut Tx| {
        tx.instant();
        s.with_window_mut(&k_pick, |w| {
            w.sub.bottom_dock_activity_filter = ActivityFilter::from_index(idx);
        });
    })
    .build(kit)
    .key("activity-filter");

    let has_clearable =
        !window.sub.notifications.is_empty() || !window.sub.tasks.history().is_empty();
    let actions = has_clearable.then(|| {
        row()
            .key("bottom-dock-activity-controls")
            .child(dock_icon_action(
                "activity-center-clear",
                &ICON_DOCK_TRASH,
                tr("activity.clear"),
                theme.muted,
                theme.hover,
                theme,
                wk.on_tx(|s, k, tx| {
                    crate::workbench_host::dispatch_status_action(
                        s,
                        k,
                        StatusAction::ClearAllActivity,
                        tx,
                    );
                }),
            ))
    });

    (filter_el, actions)
}
