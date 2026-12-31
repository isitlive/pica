//! Bottom-centered floating Agent Review pill (#730).
//!
//! Strictly orthogonal to the bottom `Agent Review` drawer:
//! - Left trigger (`N 处待审`) toggles the bottom `Agent Review` drawer directly
//!   (no competing 360px popover).
//! - Middle navigation (`↑ 1/N ↓` or `定位` for a single change) + view controls
//!   (`按住看原文`, `终稿 | 修订`) stay right on the document canvas.
//! - Global batch actions (`全部放弃 / 全部采纳`) live exclusively in the bottom
//!   `Agent Review` drawer; the pill offers `放弃 / 采纳` only for single-change triage.

#[allow(unused_imports)]
use super::super::{blocks::*, chrome_tabs::*, launcher::*, leaves::*, *};
use crate::agent_inline_review::InlineDiffViewMode;
use crate::status_chrome::StatusAction;
use crate::theme::frosted_surface;
use crate::ui_kit::{Tone, action_chip_tx, button_base};

pub(crate) const REVIEW_CHANGES_TRIGGER_KEY: &str = "agent-review-changes-trigger";

/// Returns `true` when the active document pane should display the floating
/// bottom-centered Agent Review pill (pending inline hunks or pending file ops).
#[must_use]
pub(crate) fn should_show_unified_review_bar(host: &WorkbenchState) -> bool {
    host.app.inline_review.has_any_pending() || host.workspace.mcp().proposals().next().is_some()
}

/// True when there is exactly one inline text change across the whole workspace
/// and zero pending file operations — enabling direct `放弃 / 采纳` right on the pill.
pub(crate) fn single_inline_change(host: &WorkbenchState) -> bool {
    host.app.inline_review.total_count() == 1 && host.workspace.mcp().proposals().next().is_none()
}

/// Renders the bottom-centered floating Agent Review pill anchored inside
/// `doc_col`, returning `(dock_el, bottom_clearance)`.
pub(in crate::view) fn build_inline_review_dock(
    host: &WorkbenchState,
    window_key: &str,
    active_doc: DocumentId,
    pane_width: f32,
    has_corner: bool,
    theme: WorkbenchTheme,
) -> (El, f32) {
    let wk = WinKey::new(window_key);
    let review = &host.app.inline_review;
    let nav = review.navigation(&host.workspace, active_doc);
    let count = nav.total;
    let single = single_inline_change(host) && nav.current.is_some();
    let has_inline_preview = nav.hunks > 0 && nav.current.is_some();

    let trigger_label = if single {
        crate::i18n::tr("review.single_draft")
    } else if nav.hunks == 0 && nav.file_ops > 0 {
        crate::i18n::tr_fmt!("review.file_ops_pending", count => nav.file_ops)
    } else if nav.files <= 1 {
        if count == 1 {
            crate::i18n::tr("review.changes_trigger_singular")
        } else {
            crate::i18n::tr_fmt!("review.changes_trigger_one", count => count)
        }
    } else {
        crate::i18n::tr_fmt!(
            "review.changes_trigger_multi",
            files => nav.files,
            count => count
        )
    };
    let drawer_open = host.with_window(window_key, |w| {
        crate::workbench_chrome::bottom_dock_visible(w)
            && w.sub.bottom_dock_tab == crate::workbench_host::BottomDockTab::AgentReview
    }) == Some(true);

    let compact = pane_width < 680.0;
    let ultra_compact = pane_width < 520.0;
    let divider = || {
        el().w(1.0)
            .h(16.0)
            .mx(2.0)
            .fill(theme.rule.alpha(0.6))
            .shrink_by(0.0)
    };

    // Group 1: Pending count trigger — opens/closes the bottom `Agent Review` drawer directly.
    let trigger = button_base(REVIEW_CHANGES_TRIGGER_KEY, trigger_label.clone(), theme)
        .preserve_focus_on_press(true)
        .expanded(drawer_open)
        .help(crate::i18n::tr("review.keyboard_hint"))
        .h(26.0)
        .px(7.0)
        .gap(4.0)
        .items_center()
        .radius(6.0)
        .shrink_by(0.0)
        .fill(if drawer_open {
            theme.hover
        } else {
            Color::TRANSPARENT
        })
        .hover(theme.hover)
        .on_press(wk.on_tx(|s, k, tx| {
            tx.instant();
            crate::workbench_host::dispatch_status_action(s, k, StatusAction::ToggleReviewDock, tx);
        }))
        .child(
            text(trigger_label)
                .font(theme.label_sm)
                .color(theme.ink)
                .single_line()
                .a11y_hidden(),
        )
        .child(
            rune::icon(&rune_kit::glyphs::CHEVRON_DOWN, 11.5)
                .color(theme.muted)
                .a11y_hidden(),
        );

    // Group 2: Prominent Prev ↑ / Next ↓ navigation (or `定位` for a single hunk).
    static ARROW_UP_ICON: rune::Icon = rune::Icon {
        name: "review-arrow-up",
        view: 16.0,
        body: r#"<path d="M8 12.6V3.6M4.2 7.4L8 3.6L11.8 7.4" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };
    static ARROW_DOWN_ICON: rune::Icon = rune::Icon {
        name: "review-arrow-down",
        view: 16.0,
        body: r#"<path d="M8 3.4V12.4M4.2 8.6L8 12.4L11.8 8.6" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
    };
    let mut nav_group = row()
        .key("agent-inline-navigation")
        .shrink_by(0.0)
        .items_center()
        .gap(4.0);
    if nav.hunks == 1 && nav.file_ops == 0 {
        nav_group = nav_group.child(
            action_chip_tx(
                "agent-inline-next",
                crate::i18n::tr("review.locate"),
                Tone::Subtle,
                false,
                false,
                theme,
                wk.on_tx(|s, k, tx| {
                    tx.instant();
                    crate::workbench_host::inline_review_navigate(s, k, true, tx);
                }),
            )
            .preserve_focus_on_press(true),
        );
    } else if nav.hunks > 0 && nav.total > 1 {
        nav_group = nav_group
            .child(
                button_base(
                    "agent-inline-prev",
                    crate::i18n::tr("review.inline_prev"),
                    theme,
                )
                .help(format!("{} (Alt+↑)", crate::i18n::tr("review.inline_prev")))
                .preserve_focus_on_press(true)
                .size(26.0, 26.0)
                .center()
                .radius(6.0)
                .fill(theme.canvas)
                .border(1.0, theme.rule.alpha(0.85))
                .hover(theme.active_tab)
                .on_press(wk.on_tx(|s, k, tx| {
                    tx.instant();
                    crate::workbench_host::inline_review_navigate(s, k, false, tx);
                }))
                .child(
                    rune::icon(&ARROW_UP_ICON, 14.5)
                        .color(theme.ink)
                        .a11y_hidden(),
                ),
            )
            .child(
                text(nav.position.map_or_else(
                    || format!("–/{}", nav.total),
                    |current| format!("{current}/{}", nav.total),
                ))
                .key("agent-inline-nav-counter")
                .font(theme.caption_strong.features(crate::theme::TNUM))
                .color(theme.ink)
                .w(28.0 + 14.0 * nav.total.ilog10() as f32)
                .center()
                .single_line(),
            )
            .child(
                button_base(
                    "agent-inline-next",
                    crate::i18n::tr("review.inline_next"),
                    theme,
                )
                .help(format!("{} (Alt+↓)", crate::i18n::tr("review.inline_next")))
                .preserve_focus_on_press(true)
                .size(26.0, 26.0)
                .center()
                .radius(6.0)
                .fill(theme.canvas)
                .border(1.0, theme.rule.alpha(0.85))
                .hover(theme.active_tab)
                .on_press(wk.on_tx(|s, k, tx| {
                    tx.instant();
                    crate::workbench_host::inline_review_navigate(s, k, true, tx);
                }))
                .child(
                    rune::icon(&ARROW_DOWN_ICON, 14.5)
                        .color(theme.ink)
                        .a11y_hidden(),
                ),
            );
    }

    // Group 3: Single-change triage only (`放弃 / 采纳`). Global batch decisions live in the bottom drawer.
    let single_actions = single.then(|| {
        row()
            .key("agent-inline-current-actions")
            .shrink_by(0.0)
            .items_center()
            .gap(4.0)
            .child(
                action_chip_tx(
                    "agent-inline-revert-current",
                    crate::i18n::tr("review.inline_undo"),
                    Tone::Danger,
                    false,
                    false,
                    theme,
                    wk.on_tx(|s, k, tx| {
                        let _ = crate::workbench_host::inline_review_decide_active_and_advance(
                            s, k, false, tx,
                        );
                    }),
                )
                .h(24.0)
                .radius(5.0)
                .preserve_focus_on_press(true),
            )
            .child(
                action_chip_tx(
                    "agent-inline-keep-current",
                    crate::i18n::tr("review.inline_keep"),
                    Tone::Primary,
                    true,
                    false,
                    theme,
                    wk.on_tx(|s, k, tx| {
                        let _ = crate::workbench_host::inline_review_decide_active_and_advance(
                            s, k, true, tx,
                        );
                    }),
                )
                .h(24.0)
                .radius(5.0)
                .preserve_focus_on_press(true),
            )
    });

    // Group 4: Hold-to-peek original (`按住看原文`).
    static HOLD_EYE_ICON: rune::Icon = rune::Icon {
        name: "review-hold-eye",
        view: 16.0,
        body: r#"<path d="M1.8 8C3.2 5.2 5.4 3.8 8 3.8C10.6 3.8 12.8 5.2 14.2 8C12.8 10.8 10.6 12.2 8 12.2C5.4 12.2 3.2 10.8 1.8 8Z" stroke="currentColor" stroke-width="1.35" stroke-linejoin="round" fill="none"/><circle cx="8" cy="8" r="2.1" stroke="currentColor" stroke-width="1.35" fill="none"/>"#,
    };
    let peeking = host.app.inline_review.is_peeking_original();
    let hold_label = crate::i18n::tr("history.hold_original");
    let hold_btn = row()
        .key("agent-inline-hold-original")
        .role("button")
        .label(hold_label.clone())
        .help(hold_label.clone())
        .checked(peeking)
        .focusable(true)
        .preserve_focus_on_press(true)
        .cursor(Cursor::Pointer)
        .items_center()
        .h(26.0)
        .px(8.0)
        .gap(5.0)
        .radius(6.0)
        .shrink_by(0.0)
        .fill(if peeking {
            theme.accent.alpha(if theme.dark { 0.22 } else { 0.14 })
        } else {
            theme.canvas
        })
        .border(
            1.0,
            if peeking {
                theme.accent.alpha(0.75)
            } else {
                theme.rule.alpha(0.85)
            },
        )
        .hover(if peeking {
            theme.accent.alpha(if theme.dark { 0.26 } else { 0.18 })
        } else {
            theme.hover
        })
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
            rune::icon(&HOLD_EYE_ICON, 13.5)
                .color(if peeking { theme.accent } else { theme.muted })
                .shrink_by(0.0)
                .a11y_hidden(),
        )
        .child(
            text(if compact {
                crate::i18n::tr("history.original")
            } else {
                hold_label
            })
            .font(if peeking {
                theme.caption_strong
            } else {
                theme.caption
            })
            .color(if peeking { theme.accent } else { theme.ink })
            .single_line()
            .a11y_hidden(),
        );

    // Group 5: Compact 2-way diff mode switcher (`终稿 | 修订`).
    let active_mode = host.app.inline_review.view_mode();
    let mut mode_switcher = row()
        .key("agent-inline-mode-group")
        .role("radiogroup")
        .label(crate::i18n::tr("a11y.diff_mode"))
        .shrink_by(0.0)
        .items_center()
        .padding(2.0)
        .gap(2.0)
        .radius(6.0)
        .fill(theme.canvas);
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
        let label = crate::i18n::tr(short_key);
        let tip = crate::i18n::tr(full_key);
        mode_switcher = mode_switcher.child(
            row()
                .key(format!("agent-inline-mode-{slug}"))
                .role("radio")
                .label(tip.clone())
                .help(tip)
                .checked(selected)
                .focusable(true)
                .preserve_focus_on_press(true)
                .h(22.0)
                .px(6.0)
                .center()
                .radius(4.0)
                .cursor(Cursor::Pointer)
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
                    text(label)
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

    let show_nav = nav.hunks > 0;
    let bar_content = row()
        .key("agent-inline-review-bar")
        .frame_motion(rune::Anim::INSTANT)
        .instant_changes()
        .role("region")
        .label(crate::i18n::tr("a11y.agent_changes"))
        .preserve_focus_on_press(true)
        .max_w((pane_width - 24.0).max(280.0))
        .px(7.0)
        .py(5.0)
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(4.0)
        .on_press(|_s: &mut WorkbenchState, tx: &mut rune::Tx| tx.live_only())
        .child(trigger)
        .children(show_nav.then_some(nav_group))
        .children((!ultra_compact && has_inline_preview).then(divider))
        .children(has_inline_preview.then_some(hold_btn))
        .children(has_inline_preview.then_some(mode_switcher))
        .children((!ultra_compact && single).then(divider))
        .children(single_actions);

    let mut card = frosted_surface(bar_content, theme, 10.0);
    if theme.dark {
        card = card.fill(crate::theme::mix_surface(theme.raised, theme.ink, 0.033));
    }

    let fade = el()
        .inert()
        .pin(Some(0.), Some(0.), Some(9.), Some(0.))
        .linear_gradient(
            0.,
            [
                (0., theme.paper),
                (0.55, theme.paper.alpha(0.86)),
                (1., theme.paper.alpha(0.)),
            ],
        );
    let inset = if has_corner && pane_width < 760. {
        43.
    } else {
        14.
    };
    let dock = col()
        .key("document-review-dock")
        .pin(Some(0.), None, Some(0.), Some(0.))
        .items_center()
        .no_scroll_anchor()
        .frame_motion(rune::Anim::INSTANT)
        .instant_changes()
        .transition(crate::ui_kit::floating_bar_transition(8.0))
        .pt(12.)
        .pb(inset)
        .child(fade)
        .child(card);
    let clearance = inset + if ultra_compact { 86. } else { 52. };
    (dock, clearance)
}
