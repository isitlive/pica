//! Bottom-centered floating Agent Review dock and unified Agent Center popover.
//!
//! - The floating review dock lives at the bottom center of the active document
//!   pane (matching `selection_bar.rs` with zero top layout shift), offering
//!   change-list access, prev/next navigation, "Hold for original" (`按住看原文`),
//!   diff mode switching (`修订 | 对照 | 终稿`), and global Discard / Accept.
//! - The unified Agent Center popover (`AGENT_POPOVER_KEY`) serves both the
//!   status bar's `Agent` trigger and the review dock's change-list trigger,
//!   combining write-permission control (`可写` / `🔒 只读锁定`) with pending
//!   file changes, structural proposals, and CoW branches in one surface.

#[allow(unused_imports)]
use super::super::{blocks::*, chrome_tabs::*, launcher::*, leaves::*, *};
use crate::agent_inline_review::{HunkStorage, ReviewNavTarget};
use crate::status_chrome::{AGENT_POPOVER_KEY, ICON_BOT, StatusAction};
use crate::theme::frosted_surface;
use crate::ui_kit::{Tone, action_chip_tx, button_base};

pub(crate) const REVIEW_CHANGES_TRIGGER_KEY: &str = "agent-review-changes-trigger";

/// Returns `true` when the active document pane should display the floating
/// bottom-centered Agent Review dock (covering merged inline hunks, multi-agent
/// merge conflicts, open CoW branches, and staged structural proposals).
#[must_use]
pub(crate) fn should_show_unified_review_bar(host: &WorkbenchState) -> bool {
    host.app.inline_review.has_any_pending()
        || host.workspace.mcp().cow_branch_count() > 0
        || host.workspace.mcp().proposals().next().is_some()
}

/// The single-change dock owns the decision, including when its block
/// is outside the viewport. A pending change in a second file is a batch.
pub(crate) fn single_inline_change(host: &WorkbenchState) -> bool {
    host.app.inline_review.total_count() == 1
        && host.app.inline_review.total_conflicts() == 0
        && host.workspace.mcp().proposals().next().is_none()
        && host.workspace.mcp().cow_branch_count() == 0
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
    let cow_branches = host.workspace.mcp().cow_branch_count();
    let count = nav.total + cow_branches;
    let storage = match nav.current {
        Some(ReviewNavTarget::Hunk(id)) => review.hunk_storage(&host.workspace, id),
        _ => None,
    };
    let single = single_inline_change(host) && storage.is_some();
    let has_preview = nav.current.is_some();
    let show_current = single || (nav.total > 1 && has_preview);
    // Batch decisions involving different kinds of changes belong in the
    // change list, where the user can see exactly which files they affect.
    let show_all = (cow_branches > 0 && nav.total == 0)
        || (nav.total > 1
            && has_preview
            && nav.proposals == 0
            && review.total_conflicts() == 0
            && cow_branches == 0);
    let trigger_label = if single {
        crate::i18n::tr(if storage == Some(HunkStorage::Saved) {
            "review.single_saved"
        } else {
            "review.single_draft"
        })
    } else if count == 1 && nav.proposals == 1 {
        crate::i18n::tr("review.single_decision")
    } else if nav.files == 1
        && nav.proposals > 0
        && review.total_count() > 0
        && review.total_conflicts() == 0
        && cow_branches == 0
    {
        crate::i18n::tr_fmt!("review.mixed_decisions", edits => review.total_count(), pending => nav.proposals)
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
    let menu_open = host.with_window(window_key, |w| {
        w.sub.agent_center_open()
            && w.sub.agent_center_anchor_review_bar()
            && crate::ui_layers::resolve_window_popover_unblocked(w)
                == Some(crate::ui_layers::ActivePopoverLayer::AgentCenter)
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

    // Group 1: Change List trigger (opens the unified Agent Center popover anchored to the pill).
    let trigger = button_base(REVIEW_CHANGES_TRIGGER_KEY, trigger_label.clone(), theme)
        .preserve_focus_on_press(true)
        .expanded(menu_open)
        .help(crate::i18n::tr("review.keyboard_hint"))
        .h(26.0)
        .px(7.0)
        .gap(4.0)
        .items_center()
        .radius(6.0)
        .shrink_by(0.0)
        .fill(if menu_open {
            theme.hover
        } else {
            Color::TRANSPARENT
        })
        .hover(theme.hover)
        .on_press(wk.on_tx(|s, k, tx| {
            tx.instant();
            s.with_window_mut(k, |w| {
                let was_here = w.sub.agent_center_open() && w.sub.agent_center_anchor_review_bar();
                w.dismiss_all_popovers();
                if !was_here {
                    w.sub
                        .set_popover(crate::workbench_host::ActivePopover::AgentCenter {
                            anchor_review_bar: true,
                        });
                }
            });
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

    // Group 2: Prominent Prev ↑ / Next ↓ navigation + current hunk Discard/Keep.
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
    if nav.total == 1 {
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
    } else if nav.total > 1 {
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
    let current_actions = show_current.then(|| {
        let (undo, keep) = match (single, storage) {
            (_, Some(HunkStorage::Saved)) => ("review.undo_saved", "review.mark_reviewed"),
            (true, Some(HunkStorage::SaveOnKeep)) => ("review.inline_undo", "review.save_on_keep"),
            (true, _) => ("review.inline_undo", "review.inline_keep"),
            _ => ("review.inline_undo_current", "review.inline_keep_current"),
        };
        row()
            .key("agent-inline-current-actions")
            .shrink_by(0.0)
            .items_center()
            .gap(4.0)
            .child(
                action_chip_tx(
                    "agent-inline-revert-current",
                    crate::i18n::tr(undo),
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
                    crate::i18n::tr(keep),
                    if single && storage != Some(HunkStorage::Saved) {
                        Tone::Primary
                    } else {
                        Tone::Subtle
                    },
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

    // Group 3: Hold-to-peek original (`按住看原文`) with clear button affordance.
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

    // Group 4: Compact 2-way diff mode switcher (`终稿 | 修订`; Split removed).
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
            crate::agent_inline_review::InlineDiffViewMode::Clean,
            "clean",
            "review.mode_clean_short",
            "review.inline_mode_clean",
        ),
        (
            crate::agent_inline_review::InlineDiffViewMode::Inline,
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

    // Group 5: Unified global Discard All / Accept All.
    let global_actions = show_all.then(|| {
        row()
            .key("agent-inline-batch-actions")
            .shrink_by(0.0)
            .items_center()
            .gap(4.0)
            .child(
                action_chip_tx(
                    "agent-inline-revert-all",
                    crate::i18n::tr("review.inline_revert_all"),
                    Tone::Danger,
                    false,
                    false,
                    theme,
                    wk.on_tx(|s, k, tx| {
                        crate::workbench_host::inline_review_decide_all_unified(s, k, false, tx);
                    }),
                )
                .h(24.0)
                .radius(5.0)
                .preserve_focus_on_press(true),
            )
            .child(
                action_chip_tx(
                    "agent-inline-keep-all",
                    crate::i18n::tr("review.inline_keep_all"),
                    Tone::Primary,
                    true,
                    false,
                    theme,
                    wk.on_tx(|s, k, tx| {
                        crate::workbench_host::inline_review_decide_all_unified(s, k, true, tx);
                    }),
                )
                .h(24.0)
                .radius(5.0)
                .preserve_focus_on_press(true),
            )
    });

    let (before_preview, after_preview) = if single {
        (None, current_actions)
    } else {
        (current_actions, global_actions)
    };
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
        .children((nav.total > 0).then_some(nav_group))
        .children(before_preview)
        .children((!ultra_compact && has_preview).then(divider))
        .children(has_preview.then_some(hold_btn))
        .children(has_preview.then_some(mode_switcher))
        .children((!ultra_compact && (show_all || single)).then(divider))
        .children(after_preview);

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

/// Builds the single unified Agent Center popover combining Agent write-permission
/// control (`可写` / `🔒 只读锁定`) and all pending review changes (modified files,
/// structural proposals, and unmerged CoW branches).
pub(crate) fn build_agent_center_popover(
    host: &WorkbenchState,
    window_key: &str,
    anchor_key: &str,
    align: rune::Align,
    theme: WorkbenchTheme,
) -> El {
    let kit = theme.kit();
    let wk = WinKey::new(window_key);
    let active_doc = host.active_doc_id(window_key);
    let locked =
        host.applied_settings(window_key).mcp.write_mode == pica_settings::McpWriteMode::ReadOnly;
    let file_changes = host.app.inline_review.unified_file_changes(&host.workspace);
    let file_proposals = crate::agent_inline_review::staged_file_proposals(&host.workspace);
    let cow_branches = host.workspace.mcp().cow_summaries();

    let total_pending: usize = file_changes.iter().map(|f| f.change_count).sum::<usize>()
        + file_proposals.len()
        + cow_branches.len();

    let status_text = if total_pending > 0 {
        crate::i18n::tr_fmt!("agent_center.pending_badge", count => total_pending)
    } else if locked {
        crate::i18n::tr("agent_center.read_only")
    } else {
        crate::i18n::tr("agent_center.status_ready")
    };
    let status_color = if total_pending > 0 {
        theme.accent
    } else if locked {
        theme.warning
    } else {
        theme.muted
    };

    // 1. Compact Header
    let header = row()
        .key("agent-center-header")
        .w_full()
        .min_w(0.0)
        .px(14.0)
        .py(9.0)
        .items_center()
        .gap(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.5))
        .child(
            rune::icon(
                if locked {
                    &rune_kit::glyphs::LOCK
                } else {
                    &ICON_BOT
                },
                14.0,
            )
            .color(if locked { theme.warning } else { theme.ink })
            .shrink_by(0.0),
        )
        .child(
            text(crate::i18n::tr("agent_center.title"))
                .font(theme.ui_strong)
                .color(theme.ink)
                .single_line()
                .shrink_by(0.0),
        )
        .child(
            text(status_text)
                .font(theme.caption.features(crate::theme::TNUM))
                .color(status_color)
                .truncate()
                .min_w(0.0)
                .shrink(),
        )
        .child(rune::spacer())
        .child(
            rune_kit::IconButton::new(&rune_kit::glyphs::CLOSE)
                .variant(rune_kit::IconButtonVariant::GhostMuted)
                .control_size(rune_kit::ControlSize::Small)
                .label(crate::i18n::tr("activity.close"))
                .help(crate::i18n::tr("activity.close"))
                .on_press(wk.on_tx(|s, k, tx| {
                    crate::workbench_host::dispatch_status_action(
                        s,
                        k,
                        StatusAction::CloseAgentCenter,
                        tx,
                    );
                }))
                .build(&kit)
                .key("agent-center-close"),
        );

    // 2. Permission Switcher (`可写 · 审阅` | `🔒 只读锁定`)
    let perm_writable = row()
        .key("agent-perm-writable")
        .role("radio")
        .label(crate::i18n::tr("agent_center.writable"))
        .checked(!locked)
        .focusable(true)
        .preserve_focus_on_press(true)
        .h(24.0)
        .px(8.0)
        .gap(4.0)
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
            text(crate::i18n::tr("agent_center.writable"))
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
        .label(crate::i18n::tr("agent_center.read_only"))
        .checked(locked)
        .focusable(true)
        .preserve_focus_on_press(true)
        .h(24.0)
        .px(8.0)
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
            rune::icon(&rune_kit::glyphs::LOCK, 11.0)
                .color(if locked { theme.warning } else { theme.muted })
                .shrink_by(0.0)
                .a11y_hidden(),
        )
        .child(
            text(crate::i18n::tr("agent_center.read_only"))
                .font(if locked {
                    theme.caption_strong
                } else {
                    theme.caption
                })
                .color(if locked { theme.warning } else { theme.muted })
                .single_line()
                .a11y_hidden(),
        );

    let perm_row = row()
        .key("agent-center-permission")
        .w_full()
        .min_w(0.0)
        .px(14.0)
        .py(8.0)
        .items_center()
        .justify_between()
        .gap(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.45))
        .child(
            text(crate::i18n::tr("agent_center.permission_label"))
                .font(theme.caption)
                .color(theme.muted)
                .single_line()
                .shrink_by(0.0),
        )
        .child(
            row()
                .key("agent-perm-group")
                .role("radiogroup")
                .label(crate::i18n::tr("agent_center.permission_label"))
                .items_center()
                .padding(2.0)
                .gap(2.0)
                .radius(6.0)
                .fill(theme.canvas)
                .shrink_by(0.0)
                .child(perm_writable)
                .child(perm_readonly),
        );

    // 3. Pending Changes List or Calm Empty Status
    let mut panel = col()
        .key(AGENT_POPOVER_KEY)
        .role("dialog")
        .label(crate::i18n::tr("agent_center.title"))
        .w(360.0)
        .max_w(400.0)
        .min_w(0.0)
        .min_h(0.0)
        .max_h(440.0)
        .focus_return(anchor_key)
        .on_press(|_s: &mut WorkbenchState, tx: &mut rune::Tx| tx.live_only())
        .on_escape(wk.on_tx(|s, k, tx| {
            crate::workbench_host::dispatch_status_action(s, k, StatusAction::CloseAgentCenter, tx);
        }))
        .child(header)
        .child(perm_row);

    let open_dock_btn = |key: &'static str| {
        button_base(key, crate::i18n::tr("bottom_dock.open_review"), theme)
            .preserve_focus_on_press(true)
            .h(22.0)
            .px(7.0)
            .radius(5.0)
            .items_center()
            .shrink_by(0.0)
            .fill(Color::TRANSPARENT)
            .hover(theme.hover)
            .on_press(wk.on_tx(|s, k, tx| {
                crate::workbench_host::dispatch_status_action(
                    s,
                    k,
                    StatusAction::OpenReviewDock,
                    tx,
                );
            }))
            .child(
                text(crate::i18n::tr("bottom_dock.open_review"))
                    .font(theme.caption_strong)
                    .color(theme.accent)
                    .single_line()
                    .a11y_hidden(),
            )
    };

    if file_changes.is_empty() && file_proposals.is_empty() && cow_branches.is_empty() {
        panel = panel.child(
            col()
                .key("agent-center-empty")
                .w_full()
                .min_w(0.0)
                .px(14.0)
                .py(12.0)
                .gap(8.0)
                .child(
                    text(crate::i18n::tr(if locked {
                        "agent_center.empty_locked"
                    } else {
                        "agent_center.empty_writable"
                    }))
                    .font(theme.caption)
                    .color(theme.muted)
                    .wrap_anywhere(),
                )
                .child(
                    row()
                        .w_full()
                        .justify_end()
                        .child(open_dock_btn("agent-center-open-dock")),
                ),
        );
    } else {
        let mut list = col()
            .key("agent-center-list")
            .w_full()
            .min_w(0.0)
            .min_h(0.0)
            .max_h(260.0)
            .scroll(ScrollSpec::default())
            .py(6.0)
            .gap(2.0);

        for (idx, entry) in file_changes.into_iter().enumerate() {
            let is_current = active_doc.is_some() && entry.document == active_doc;
            let file_name = entry.path.file_name().to_owned();
            let count_text =
                crate::i18n::tr_fmt!("review.changes_file_count", count => entry.change_count);
            let jump_path = entry.path.clone();
            let jump_doc = entry.document;
            let jump_target = entry.first_target;
            let jump_range = entry.first_range.clone();
            let dec_doc = entry.document;
            let dec_props_rej = entry.proposal_ids.clone();
            let dec_props_acc = entry.proposal_ids;

            let file_btn = row()
                .key(format!("agent-review-change-file-{idx}"))
                .role("button")
                .label(format!("{file_name} ({count_text})"))
                .focusable(true)
                .preserve_focus_on_press(true)
                .grow(1.0)
                .min_w(0.0)
                .items_center()
                .gap(6.0)
                .py(4.0)
                .px(6.0)
                .radius(5.0)
                .cursor(Cursor::Pointer)
                .fill(if is_current {
                    theme.accent.alpha(0.08)
                } else {
                    Color::TRANSPARENT
                })
                .hover(theme.hover)
                .on_press(wk.on_tx(move |s, k, tx| {
                    crate::workbench_host::inline_review_jump_to_file(
                        s,
                        k,
                        jump_path.clone(),
                        jump_doc,
                        jump_target,
                        jump_range.clone(),
                        tx,
                    );
                }))
                .child(
                    text(file_name)
                        .font(if is_current {
                            theme.caption_strong
                        } else {
                            theme.caption
                        })
                        .color(theme.ink)
                        .truncate()
                        .min_w(0.0)
                        .grow(1.0),
                )
                .child(
                    text(count_text)
                        .font(theme.micro.features(crate::theme::TNUM))
                        .color(theme.muted)
                        .shrink_by(0.0),
                );

            let file_row = row()
                .w_full()
                .px(8.0)
                .items_center()
                .gap(4.0)
                .child(file_btn)
                .child(
                    action_chip_tx(
                        format!("agent-review-change-file-discard-{idx}"),
                        crate::i18n::tr("review.inline_undo"),
                        Tone::Danger,
                        false,
                        false,
                        theme,
                        wk.on_tx(move |s, k, tx| {
                            crate::workbench_host::inline_review_decide_file_unified(
                                s,
                                k,
                                dec_doc,
                                &dec_props_rej,
                                false,
                                tx,
                            );
                        }),
                    )
                    .h(22.0)
                    .preserve_focus_on_press(true),
                )
                .child(
                    action_chip_tx(
                        format!("agent-review-change-file-accept-{idx}"),
                        crate::i18n::tr("review.inline_keep"),
                        Tone::Subtle,
                        true,
                        false,
                        theme,
                        wk.on_tx(move |s, k, tx| {
                            crate::workbench_host::inline_review_decide_file_unified(
                                s,
                                k,
                                dec_doc,
                                &dec_props_acc,
                                true,
                                tx,
                            );
                        }),
                    )
                    .h(22.0)
                    .preserve_focus_on_press(true),
                );
            list = list.child(file_row);
        }

        if !file_proposals.is_empty() {
            list = list.child(
                text(crate::i18n::tr("review.changes_struct_section"))
                    .font(theme.micro)
                    .color(theme.muted)
                    .px(14.0)
                    .pt(6.0)
                    .pb(2.0),
            );
            for item in file_proposals {
                let pid = item.proposal_id;
                let prop_row = row()
                    .key(format!("agent-staged-file-proposal-{pid}"))
                    .w_full()
                    .px(12.0)
                    .py(4.0)
                    .items_center()
                    .justify_between()
                    .gap(6.0)
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(1.0)
                            .child(
                                text(item.summary)
                                    .font(theme.caption)
                                    .color(theme.ink)
                                    .truncate()
                                    .min_w(0.0),
                            )
                            .child(
                                text(format!("{} · {}", item.client, item.kind))
                                    .font(theme.micro)
                                    .color(theme.muted)
                                    .truncate()
                                    .min_w(0.0),
                            ),
                    )
                    .child(
                        row()
                            .shrink_by(0.0)
                            .items_center()
                            .gap(4.0)
                            .child(
                                action_chip_tx(
                                    format!("agent-staged-proposal-reject-{pid}"),
                                    crate::i18n::tr("review.inline_undo"),
                                    Tone::Danger,
                                    false,
                                    false,
                                    theme,
                                    wk.on_tx(move |s, k, tx| {
                                        tx.instant();
                                        let _ = crate::workbench_host::inline_review_decide_proposal_and_advance(
                                            s, k, pid, false, tx,
                                        );
                                    }),
                                )
                                .h(22.0)
                                .preserve_focus_on_press(true),
                            )
                            .child(
                                action_chip_tx(
                                    format!("agent-staged-proposal-accept-{pid}"),
                                    crate::i18n::tr("review.inline_keep"),
                                    Tone::Primary,
                                    true,
                                    false,
                                    theme,
                                    wk.on_tx(move |s, k, tx| {
                                        tx.instant();
                                        let _ = crate::workbench_host::inline_review_decide_proposal_and_advance(
                                            s, k, pid, true, tx,
                                        );
                                    }),
                                )
                                .h(22.0)
                                .preserve_focus_on_press(true),
                            ),
                    );
                list = list.child(prop_row);
            }
        }

        if !cow_branches.is_empty() {
            for branch in cow_branches {
                let client =
                    pica_workbench::review_engine::AgentAttribution::from_client(&branch.client)
                        .display_name;
                let summary = branch.label.unwrap_or_else(|| {
                    crate::i18n::tr_fmt!("review.changes_file_count", count => branch.edit_count.max(1))
                });
                list = list.child(
                    row()
                        .key(format!("agent-cow-branch-{}", branch.branch_id))
                        .w_full()
                        .px(12.0)
                        .py(4.0)
                        .items_center()
                        .justify_between()
                        .gap(6.0)
                        .child(
                            col()
                                .grow(1.0)
                                .min_w(0.0)
                                .gap(1.0)
                                .child(
                                    text(client)
                                        .font(theme.caption_strong)
                                        .color(theme.ink)
                                        .truncate()
                                        .min_w(0.0),
                                )
                                .child(
                                    text(summary)
                                        .font(theme.micro)
                                        .color(theme.muted)
                                        .truncate()
                                        .min_w(0.0),
                                ),
                        ),
                );
            }
        }

        let footer = row()
            .key("agent-center-footer")
            .w_full()
            .min_w(0.0)
            .px(12.0)
            .py(8.0)
            .items_center()
            .justify_between()
            .gap(8.0)
            .border_sides([1.0, 0.0, 0.0, 0.0], theme.rule.alpha(0.45))
            .child(open_dock_btn("agent-center-open-dock"))
            .children(
                (total_pending > 1 || host.workspace.mcp().cow_branch_count() > 0).then(|| {
                    row()
                        .shrink_by(0.0)
                        .items_center()
                        .gap(5.0)
                        .child(
                            action_chip_tx(
                                "agent-center-revert-all",
                                crate::i18n::tr("review.inline_revert_all"),
                                Tone::Danger,
                                false,
                                false,
                                theme,
                                wk.on_tx(|s, k, tx| {
                                    crate::workbench_host::inline_review_decide_all_unified(
                                        s, k, false, tx,
                                    );
                                }),
                            )
                            .h(22.0)
                            .preserve_focus_on_press(true),
                        )
                        .child(
                            action_chip_tx(
                                "agent-center-keep-all",
                                crate::i18n::tr("review.inline_keep_all"),
                                Tone::Primary,
                                true,
                                false,
                                theme,
                                wk.on_tx(|s, k, tx| {
                                    crate::workbench_host::inline_review_decide_all_unified(
                                        s, k, true, tx,
                                    );
                                }),
                            )
                            .h(22.0)
                            .preserve_focus_on_press(true),
                        )
                }),
            );

        panel = panel.child(list.scroll_bar(&kit)).child(footer);
    }

    frosted_surface(panel, theme, 10.0)
        .transition(crate::ui_kit::anchored_popover_transition(
            rune::Side::Top,
            align,
        ))
        .anchored_fit(anchor_key, rune::Side::Top, align, 6.0)
        .anchored_margin(8.0)
}
