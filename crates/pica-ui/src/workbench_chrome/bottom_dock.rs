//! Unified, draggable, rounded bottom workbench dock (`Problems | Agent Review`).
//!
//! Visually framed in the exact same `FRAME_RADIUS` rounded paper card + recessed
//! shell insets as `document-stage-card` directly above it, separated by an 8pt
//! vertical drag handle (`Cursor::ResizeNs`) with 120fps zero-commit `live_height`
//! resizing, an Expand/Restore toggle, and critically-damped disclosure motion.

use rune::{Color, Cursor, El, Icon, Key, Tx, col, el, icon, row, spacer, text};
use rune_kit::{
    Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Loader, SegmentedControl,
    glyphs,
};

use super::bottom_dock_review::agent_review_panel_view;
use super::width::{
    BOTTOM_DOCK_DEFAULT_H, BOTTOM_DOCK_MIN_H, BOTTOM_INSET, FRAME_RADIUS, bottom_dock_max_height,
    bottom_dock_visible, document_stage_insets, effective_bottom_dock_height,
};
use crate::agent_inline_review::InlineDiffViewMode;
use crate::i18n::{tr, tr_fmt};
use crate::problems::{ProblemFilter, ProblemsCommand};
use crate::state::{WinKey, WindowView, WorkbenchState};
use crate::status_chrome::StatusAction;
use crate::theme::{TNUM, WorkbenchTheme};
use crate::ui_kit::{Tone, action_chip_tx, button_base, vertical_resize_handle};
use crate::workbench_host::BottomDockTab;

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
    let header = build_dock_header(
        state,
        window_view,
        &wk,
        active_tab,
        stage_w,
        expanded,
        theme,
    );

    let k_get = wk.clone();
    let body = match active_tab {
        BottomDockTab::Problems => crate::problems::view_body::<WorkbenchState>(
            state,
            theme,
            stage_w,
            move |s| &s.windows[k_get.as_str()].sub.problems,
            wk.on_action_tx(crate::workbench_host::dispatch_problems_command),
        ),
        BottomDockTab::AgentReview => {
            agent_review_panel_view(state, window_view, &wk, stage_w, theme)
        }
        BottomDockTab::Activity => {
            crate::status_chrome::activity_center_body_view::<WorkbenchState>(
                &window.sub.tasks,
                &window.sub.notifications,
                true,
                theme,
                wk.on_action_tx(crate::workbench_host::dispatch_status_action),
            )
        }
    };

    let card = col()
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
        .child(header)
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

#[allow(clippy::too_many_arguments)]
fn build_dock_header(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    active_tab: BottomDockTab,
    stage_w: f32,
    expanded: bool,
    theme: WorkbenchTheme,
) -> El {
    let kit = theme.kit();
    let window = window_view.window;
    let problem_counts = window.sub.problems.counts();
    let review_pending = state.unified_review_pending_count(window);
    let compact = stage_w < 760.0;
    let ultra_compact = stage_w < 560.0;

    let tab_pill = |key: &'static str,
                    label: String,
                    count: usize,
                    tab: BottomDockTab,
                    accent_count: Option<Color>| {
        let selected = active_tab == tab;
        let k_tab = wk.clone();
        let mut pill = row()
            .key(key)
            .role("tab")
            .label(if count > 0 {
                format!("{label} ({count})")
            } else {
                label.clone()
            })
            .a11y_selected(selected)
            .focusable(true)
            .preserve_focus_on_press(true)
            .cursor(Cursor::Pointer)
            .h(26.0)
            .px(9.0)
            .gap(6.0)
            .items_center()
            .radius(6.0)
            .shrink_by(0.0)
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
                    ctx.window.sub.sync_visibility(ctx.workspace);
                });
            })
            .child(
                text(label)
                    .font(if selected {
                        theme.label_sm
                    } else {
                        theme.detail
                    })
                    .color(if selected { theme.ink } else { theme.muted })
                    .single_line()
                    .a11y_hidden(),
            );
        if count > 0 {
            let count_fg = accent_count.unwrap_or(if selected { theme.ink } else { theme.muted });
            pill = pill.child(
                text(count.to_string())
                    .font(theme.mono_xs.features(TNUM))
                    .color(count_fg)
                    .single_line()
                    .a11y_hidden(),
            );
        }
        pill
    };

    let prob_color = if problem_counts.errors > 0 {
        Some(theme.error)
    } else if problem_counts.total > 0 {
        Some(theme.warning)
    } else {
        None
    };
    let rev_color = (review_pending > 0).then_some(theme.accent);
    let activity_active = window.sub.tasks.active().len();
    let activity_attention =
        window.sub.notifications.len() + window.sub.tasks.attention_task_count();
    let activity_badge = activity_active + activity_attention;
    let activity_color = if activity_attention > 0 {
        Some(theme.warning)
    } else if activity_active > 0 {
        Some(theme.accent)
    } else {
        None
    };

    let tabs = row()
        .key("bottom-dock-tabs")
        .role("tablist")
        .items_center()
        .gap(4.0)
        .shrink_by(0.0)
        .child(tab_pill(
            "bottom-dock-tab-problems",
            tr("problems.workspace_title"),
            problem_counts.total,
            BottomDockTab::Problems,
            prob_color,
        ))
        .child(tab_pill(
            "bottom-dock-tab-review",
            tr("status.agent_review"),
            review_pending,
            BottomDockTab::AgentReview,
            rev_color,
        ))
        .child(tab_pill(
            "bottom-dock-tab-activity",
            tr("bottom_dock.tab_activity"),
            activity_badge,
            BottomDockTab::Activity,
            activity_color,
        ));

    let context_controls = match active_tab {
        BottomDockTab::Problems => {
            build_problems_header_controls(window, wk, compact, ultra_compact, theme, &kit)
        }
        BottomDockTab::AgentReview => {
            build_review_header_controls(state, window_view, wk, compact, review_pending, theme)
        }
        BottomDockTab::Activity => build_activity_header_controls(window, wk, &kit),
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

    let window_controls = row()
        .items_center()
        .gap(2.0)
        .shrink_by(0.0)
        .child(expand_btn)
        .child(close_btn);

    if ultra_compact {
        col()
            .key("bottom-dock-header")
            .w_full()
            .min_w(0.0)
            .px(10.0)
            .py(6.0)
            .gap(6.0)
            .fill(theme.paper)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
            .child(
                row()
                    .w_full()
                    .min_w(0.0)
                    .items_center()
                    .justify_between()
                    .gap(6.0)
                    .child(tabs)
                    .child(window_controls),
            )
            .child(context_controls)
    } else {
        row()
            .key("bottom-dock-header")
            .w_full()
            .min_w(0.0)
            .h(40.0)
            .px(12.0)
            .gap(10.0)
            .items_center()
            .fill(theme.paper)
            .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.55))
            .child(tabs)
            .child(
                el().w(1.0)
                    .h(16.0)
                    .fill(theme.rule.alpha(0.55))
                    .shrink_by(0.0)
                    .a11y_hidden(),
            )
            .child(context_controls)
            .child(spacer())
            .child(window_controls)
    }
}

fn build_problems_header_controls(
    window: &crate::state::WindowState,
    wk: &WinKey,
    compact: bool,
    ultra_compact: bool,
    theme: WorkbenchTheme,
    kit: &rune_kit::Kit,
) -> El {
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
    if !ultra_compact {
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

    let mut scan_btn = Button::new(tr(if compact {
        "problems.scan_short"
    } else {
        "problems.scan"
    }))
    .variant(if scanning {
        ButtonVariant::Loading
    } else {
        ButtonVariant::Neutral
    })
    .control_size(ControlSize::Small)
    .disabled(scanning)
    .on_press(wk.on_tx(|s, k, tx| {
        crate::workbench_host::dispatch_problems_command(s, k, ProblemsCommand::ScanWorkspace, tx);
    }));
    if scanning {
        scan_btn = scan_btn.leading(Loader::new().size(12.0).color(theme.accent).build(kit));
    }

    let mut controls = row()
        .key("problems-actions")
        .items_center()
        .gap(if compact { 6.0 } else { 8.0 })
        .min_w(0.0)
        .shrink()
        .child(filter_el);

    if !compact && let Some(report) = panel.workspace_report() {
        let summary = tr_fmt!("bottom_dock.files_scanned_compact", files => report.files.len());
        controls = controls.child(
            text(summary)
                .key("problems-scan-summary")
                .font(theme.caption.features(TNUM))
                .color(theme.muted)
                .single_line()
                .shrink(),
        );
    }

    controls = controls.child(scan_btn.build(kit).key("workspace-scan"));
    if scanning {
        controls = controls.child(
            Button::new(tr("documents.cancel"))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(wk.on_tx(|s, k, tx| {
                    crate::workbench_host::dispatch_problems_command(
                        s,
                        k,
                        ProblemsCommand::CancelScan,
                        tx,
                    );
                }))
                .build(kit)
                .key("workspace-cancel-scan")
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT),
        );
    }
    if counts.fixable_files > 0 {
        controls = controls.child(
            Button::new(tr("problems.fix_safe_all"))
                .variant(ButtonVariant::Submit)
                .control_size(ControlSize::Small)
                .disabled(scanning)
                .on_press(wk.on_tx(|s, k, tx| {
                    crate::workbench_host::dispatch_problems_command(
                        s,
                        k,
                        ProblemsCommand::ApplyAllSafeFixes,
                        tx,
                    );
                }))
                .build(kit)
                .key("workspace-fix-all"),
        );
    }
    controls
}

fn build_review_header_controls(
    state: &WorkbenchState,
    window_view: &WindowView<'_>,
    wk: &WinKey,
    compact: bool,
    review_pending: usize,
    theme: WorkbenchTheme,
) -> El {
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

    let mut controls = row()
        .key("bottom-dock-review-controls")
        .items_center()
        .gap(6.0)
        .min_w(0.0)
        .shrink()
        .child(perm_group);

    if review_pending > 0 {
        // Diff mode segmented switcher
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
        controls = controls.child(mode_group);

        if !compact {
            let peeking = state.app.inline_review.is_peeking_original();
            let hold_label = tr("history.hold_original");
            controls = controls.child(
                row()
                    .key("bottom-dock-hold-original")
                    .role("button")
                    .label(hold_label.clone())
                    .help(hold_label.clone())
                    .checked(peeking)
                    .focusable(true)
                    .preserve_focus_on_press(true)
                    .cursor(Cursor::Pointer)
                    .items_center()
                    .h(24.0)
                    .px(8.0)
                    .radius(5.0)
                    .shrink_by(0.0)
                    .fill(if peeking {
                        theme.active_tab
                    } else {
                        theme.canvas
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
                        text(hold_label)
                            .font(if peeking {
                                theme.caption_strong
                            } else {
                                theme.caption
                            })
                            .color(if peeking { theme.accent } else { theme.ink })
                            .single_line()
                            .a11y_hidden(),
                    ),
            );
        }

        controls = controls
            .child(
                action_chip_tx(
                    "agent-center-revert-all",
                    tr("review.inline_revert_all"),
                    Tone::Danger,
                    false,
                    false,
                    theme,
                    wk.on_tx(|s, k, tx| {
                        crate::workbench_host::inline_review_decide_all_unified(s, k, false, tx);
                    }),
                )
                .h(24.0)
                .preserve_focus_on_press(true),
            )
            .child(
                action_chip_tx(
                    "agent-center-keep-all",
                    tr("review.inline_keep_all"),
                    Tone::Primary,
                    true,
                    false,
                    theme,
                    wk.on_tx(|s, k, tx| {
                        crate::workbench_host::inline_review_decide_all_unified(s, k, true, tx);
                    }),
                )
                .h(24.0)
                .preserve_focus_on_press(true),
            );
    }

    controls
}

fn build_activity_header_controls(
    window: &crate::state::WindowState,
    wk: &WinKey,
    kit: &rune_kit::Kit,
) -> El {
    let has_clearable =
        !window.sub.notifications.is_empty() || !window.sub.tasks.history().is_empty();
    let mut controls = row()
        .key("bottom-dock-activity-controls")
        .items_center()
        .gap(6.0)
        .shrink_by(0.0);
    if has_clearable {
        controls = controls.child(
            Button::new(tr("activity.clear"))
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(wk.on_tx(|s, k, tx| {
                    crate::workbench_host::dispatch_status_action(
                        s,
                        k,
                        StatusAction::ClearAllActivity,
                        tx,
                    );
                }))
                .build(kit)
                .key("activity-center-clear"),
        );
    }
    controls
}
