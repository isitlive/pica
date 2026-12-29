//! Status bar control button & active-target chip renderers extracted from `status_bar.rs`.

use pica_media::MediaKind;
use rune::{El, Icon, Tx, el, icon, row, text};
use rune_kit::{
    Badge, BadgeVariant, ControlSize, IconButton, IconButtonVariant, Kit, Spinner, glyphs,
};

use super::notifications::NotificationCenterHost;
use super::status_bar::{
    ActiveTargetStatus, FeishuSyncBadge, StatusAction, StatusBarProps, format_badge_count,
};
use super::task_center::{TaskCenterHost, task_activity_summary};
use super::{
    ICON_BOT, ICON_PENCIL, ICON_REFRESH, STATUS_AGENT_KEY, STATUS_BOTTOM_DOCK_KEY,
    STATUS_FEISHU_KEY, STATUS_MEDIA_KEY, STATUS_PDF_KEY, STATUS_PDF_ZOOM_KEY, STATUS_POSITION_KEY,
    STATUS_WORD_COUNT_KEY, small_ghost_button, small_icon_button,
};

static ICON_BOTTOM_PANEL: Icon = Icon {
    name: "pica-bottom-panel",
    view: 16.0,
    body: r#"<rect x="2" y="2.5" width="12" height="11" rx="2" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M2.5 9.8H13.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
};
use crate::i18n::{tr, tr_fmt};
use crate::theme::WorkbenchTheme;

pub(super) fn feishu_badge_button<S: 'static>(
    state: FeishuSyncBadge,
    compact: bool,
    kit: &Kit,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + 'static,
) -> El {
    let (key, badge_icon, variant) = match state {
        FeishuSyncBadge::Synced => (
            "feishu_sync.state_synced",
            &glyphs::CHECK,
            BadgeVariant::Success,
        ),
        FeishuSyncBadge::LocalChanges => (
            "feishu_sync.state_local",
            &ICON_PENCIL,
            BadgeVariant::Warning,
        ),
        FeishuSyncBadge::RemoteUpdated => (
            "feishu_sync.state_remote",
            &ICON_REFRESH,
            BadgeVariant::Accent,
        ),
        FeishuSyncBadge::Conflict => (
            "feishu_sync.state_conflict",
            &glyphs::WARNING,
            BadgeVariant::Danger,
        ),
    };
    let label = tr(key);
    let tip = format!("{} · {label}", tr("feishu_sync.sync_title"));
    if compact {
        IconButton::new(badge_icon)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(label)
            .help(tip)
            .on_press(move |s: &mut S, tx: &mut Tx| on_action(s, StatusAction::SyncFeishu, tx))
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_FEISHU_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT)
    } else {
        let badge = Badge::new(label.clone())
            .variant(variant)
            .icon(badge_icon)
            .build(kit);
        small_ghost_button(label)
            .label_with(move |_, _| badge)
            .help(tip)
            .on_press(move |s: &mut S, tx: &mut Tx| on_action(s, StatusAction::SyncFeishu, tx))
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_FEISHU_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT)
    }
}

pub(super) fn append_target_controls<S: 'static>(
    mut bar: El,
    target: ActiveTargetStatus,
    compact: bool,
    show_position: bool,
    theme: WorkbenchTheme,
    kit: &Kit,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + 'static,
) -> El {
    match target {
        ActiveTargetStatus::Editor {
            position,
            word_count,
        } => {
            if let Some(wc) = word_count {
                bar = bar.child(
                    crate::usage_stats::status_word_count_chip(
                        STATUS_WORD_COUNT_KEY,
                        wc,
                        compact,
                        theme,
                        move |s: &mut S, tx| on_action(s, StatusAction::OpenStatistics, tx),
                    )
                    .frame_motion(rune::Anim::INSTANT),
                );
            }
            if !show_position {
                return bar;
            }
            let pos_label =
                tr_fmt!("status.position", line => position.line, column => position.column);
            bar = bar.child(
                text(pos_label)
                    .key(STATUS_POSITION_KEY)
                    .font(theme.caption.features(crate::theme::TNUM))
                    .color(theme.muted)
                    .shrink_by(0.0)
                    .frame_motion(rune::Anim::INSTANT),
            );
        }
        ActiveTargetStatus::Pdf(pdf) => {
            let shared = std::rc::Rc::new(on_action);
            let on_goto = std::rc::Rc::clone(&shared);
            let on_zoom = shared;
            bar = bar
                .child(
                    small_ghost_button(pdf.page_label())
                        .help(tr("pdf.goto_title"))
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            on_goto(s, StatusAction::OpenPdfGoToPage, tx)
                        })
                        .build(kit)
                        .cursor(rune::Cursor::Pointer)
                        .key(STATUS_PDF_KEY)
                        .frame_motion(rune::Anim::INSTANT),
                )
                .child(
                    small_ghost_button(pdf.zoom_label())
                        .help(tr("pdf.zoom_cycle_tip"))
                        .on_press(move |s: &mut S, tx: &mut Tx| {
                            on_zoom(s, StatusAction::CyclePdfZoom, tx)
                        })
                        .build(kit)
                        .cursor(rune::Cursor::Pointer)
                        .key(STATUS_PDF_ZOOM_KEY)
                        .frame_motion(rune::Anim::INSTANT),
                );
        }
        ActiveTargetStatus::Media(kind) => {
            let label = tr(match kind {
                MediaKind::Audio => "resource.audio",
                MediaKind::Video => "resource.video",
                MediaKind::Image => "resource.image",
            });
            bar = bar.child(
                Badge::new(label)
                    .variant(BadgeVariant::Subtle)
                    .build(kit)
                    .key(STATUS_MEDIA_KEY)
                    .frame_motion(rune::Anim::INSTANT),
            );
        }
    }
    bar
}

pub(super) fn count_summary(title: &str, count: usize, count_key: &str) -> String {
    if count == 0 {
        return title.to_owned();
    }
    let detail = tr_fmt!(count_key, count => count);
    format!("{title} · {detail}")
}

#[allow(clippy::too_many_arguments)]
pub(super) fn status_badge_button<S: 'static>(
    key: &'static str,
    glyph: &'static Icon,
    short: String,
    summary: String,
    count: usize,
    variant: BadgeVariant,
    compact: bool,
    kit: &Kit,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    if count == 0 {
        return if compact {
            small_icon_button(glyph, summary)
                .on_press(on_press)
                .build(kit)
                .cursor(rune::Cursor::Pointer)
                .key(key)
                .frame_motion(rune::Anim::INSTANT)
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT)
        } else {
            small_ghost_button(short)
                .icon(glyph)
                .help(summary)
                .on_press(on_press)
                .build(kit)
                .cursor(rune::Cursor::Pointer)
                .key(key)
                .frame_motion(rune::Anim::INSTANT)
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT)
        };
    }
    let capped = format_badge_count(count);
    let a11y_label = format!("{short} {capped}");
    let badge = Badge::new(capped).variant(variant).mono().build(kit);
    let btn = small_ghost_button(a11y_label)
        .icon(glyph)
        .help(summary)
        .on_press(on_press);
    let btn = if compact {
        btn.label_with(move |_, _| badge)
    } else {
        btn.label_with(move |font, ink| {
            row()
                .items_center()
                .gap(4.0)
                .child(text(short).font(font).color(ink))
                .child(badge)
        })
    };
    btn.build(kit)
        .cursor(rune::Cursor::Pointer)
        .key(key)
        .frame_motion(rune::Anim::INSTANT)
        .transition(rune::Transition::none())
        .motion_intent(rune::MotionIntent::CUT)
}

/// Single unified status-bar entry for Agent write permission and pending reviews.
///
/// Never renders a closed padlock when Agent is writable:
/// - Pending review > 0: clear accent/warning pill with count
/// - Read-only locked (0 pending): clear warning badge with lock icon
/// - Writable (0 pending): quiet muted bot icon + readable text
pub(super) fn agent_status_button<S: 'static>(
    pending_count: usize,
    locked: bool,
    open: bool,
    compact: bool,
    kit: &Kit,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + 'static,
) -> El {
    let tip = if pending_count > 0 {
        count_summary(
            &tr("agent_center.title"),
            pending_count,
            "workbench.pending",
        )
    } else if locked {
        tr("status.agent_ro_locked_tip")
    } else {
        tr("status.agent_ro_unlocked_tip")
    };

    if pending_count > 0 {
        let capped = format_badge_count(pending_count);
        let glyph = if locked { &glyphs::LOCK } else { &ICON_BOT };
        let variant = if locked {
            BadgeVariant::Warning
        } else {
            BadgeVariant::Accent
        };
        let label = if locked {
            tr_fmt!("agent_center.status_locked_pending", count => capped.clone())
        } else {
            tr_fmt!("agent_center.status_pending", count => capped.clone())
        };
        let badge_text = if compact { capped } else { label.clone() };
        let badge = Badge::new(badge_text)
            .variant(variant)
            .icon(glyph)
            .mono()
            .build(kit);
        return small_ghost_button(label)
            .expanded(open)
            .label_with(move |_, _| badge)
            .help(tip)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleAgentCenter, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_AGENT_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
    }

    if locked {
        let label = tr("status.agent_ro_locked_short");
        let badge_text = if compact {
            String::new()
        } else {
            label.clone()
        };
        if compact {
            return small_icon_button(&glyphs::LOCK, label)
                .expanded(open)
                .help(tip)
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    on_action(s, StatusAction::ToggleAgentCenter, tx)
                })
                .build(kit)
                .cursor(rune::Cursor::Pointer)
                .key(STATUS_AGENT_KEY)
                .frame_motion(rune::Anim::INSTANT)
                .transition(rune::Transition::none())
                .motion_intent(rune::MotionIntent::CUT);
        }
        let badge = Badge::new(badge_text)
            .variant(BadgeVariant::Warning)
            .icon(&glyphs::LOCK)
            .build(kit);
        return small_ghost_button(label)
            .expanded(open)
            .label_with(move |_, _| badge)
            .help(tip)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleAgentCenter, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_AGENT_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
    }

    // Idle & writable: quiet muted icon only (no permanent text clutter).
    let label = tr("status.agent_ro_unlocked_short");
    small_icon_button(&ICON_BOT, label)
        .expanded(open)
        .help(tip)
        .on_press(move |s: &mut S, tx: &mut Tx| on_action(s, StatusAction::ToggleAgentCenter, tx))
        .build(kit)
        .cursor(rune::Cursor::Pointer)
        .key(STATUS_AGENT_KEY)
        .frame_motion(rune::Anim::INSTANT)
        .transition(rune::Transition::none())
        .motion_intent(rune::MotionIntent::CUT)
}

/// Single unified status-bar trigger for the workspace Bottom Workbench Dock
/// (`Problems | Agent Review | Activity`).
///
/// Stays a single calm bottom-panel icon when idle, surfacing a contextual pill
/// only when a task is actively running, Agent edits are pending/locked, or
/// diagnostics/alerts require attention.
pub(super) fn bottom_dock_status_button<S: 'static>(
    props: &StatusBarProps,
    tasks: &TaskCenterHost,
    notices: &NotificationCenterHost,
    compact: bool,
    theme: WorkbenchTheme,
    kit: &Kit,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + 'static,
) -> El {
    let active = tasks.active();
    let active_count = active.len();
    let attention_count = notices.len() + tasks.attention_task_count();
    let open = props.bottom_dock_open;

    if active_count > 0 {
        let tip = active.last().map_or_else(
            || tr("bottom_dock.panel_toggle"),
            |task| {
                tr_fmt!(
                    "tasks.active_label",
                    count => active_count,
                    status => task_activity_summary(task)
                )
            },
        );
        let label = if compact {
            format_badge_count(active_count)
        } else if active_count == 1 {
            active[0].title.clone()
        } else {
            tr_fmt!("activity.running_multi", count => format_badge_count(active_count))
        };
        let spinner = Spinner::new()
            .size(12.5)
            .color(theme.accent)
            .build(kit)
            .key("status-dock-spinner")
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
        return small_ghost_button(format!("{} · {label}", tr("bottom_dock.panel_toggle")))
            .expanded(open)
            .leading(spinner)
            .label_with(move |font, ink| {
                text(label)
                    .font(font)
                    .color(ink)
                    .max_w(136.0)
                    .truncate()
                    .min_w(0.0)
            })
            .help(tip)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleBottomDock, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_BOTTOM_DOCK_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
    }

    if props.review_pending_count > 0 {
        let capped = format_badge_count(props.review_pending_count);
        let glyph = if props.agent_read_only {
            &glyphs::LOCK
        } else {
            &ICON_BOT
        };
        let variant = if props.agent_read_only {
            BadgeVariant::Warning
        } else {
            BadgeVariant::Accent
        };
        let label = if props.agent_read_only {
            tr_fmt!("agent_center.status_locked_pending", count => capped.clone())
        } else {
            tr_fmt!("agent_center.status_pending", count => capped.clone())
        };
        let badge = Badge::new(if compact { capped } else { label.clone() })
            .variant(variant)
            .icon(glyph)
            .mono()
            .build(kit);
        return small_ghost_button(label.clone())
            .expanded(open)
            .label_with(move |_, _| badge)
            .help(label)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleBottomDock, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_BOTTOM_DOCK_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
    }

    if props.agent_read_only {
        let label = tr("status.agent_ro_locked_short");
        let badge = Badge::new(if compact {
            String::new()
        } else {
            label.clone()
        })
        .variant(BadgeVariant::Warning)
        .icon(&glyphs::LOCK)
        .build(kit);
        return small_ghost_button(label)
            .expanded(open)
            .label_with(move |_, _| badge)
            .help(tr("status.agent_ro_locked_tip"))
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleBottomDock, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_BOTTOM_DOCK_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
    }

    if props.problem_count > 0 {
        let capped = format_badge_count(props.problem_count);
        let summary = count_summary(
            &tr("status.workspace_problems"),
            props.problem_count,
            "status.workspace_problems_count",
        );
        let badge = Badge::new(capped)
            .variant(BadgeVariant::Danger)
            .icon(&glyphs::CIRCLE_X)
            .mono()
            .build(kit);
        return small_ghost_button(summary.clone())
            .expanded(open)
            .label_with(move |_, _| badge)
            .help(summary)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleBottomDock, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_BOTTOM_DOCK_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
    }

    if attention_count > 0 {
        let capped = format_badge_count(attention_count);
        let label = tr_fmt!("activity.alerts_short", count => capped.clone());
        let badge = Badge::new(if compact { capped } else { label.clone() })
            .variant(BadgeVariant::Warning)
            .icon(&glyphs::WARNING)
            .mono()
            .build(kit);
        return small_ghost_button(label.clone())
            .expanded(open)
            .label_with(move |_, _| badge)
            .help(label)
            .on_press(move |s: &mut S, tx: &mut Tx| {
                on_action(s, StatusAction::ToggleBottomDock, tx)
            })
            .build(kit)
            .cursor(rune::Cursor::Pointer)
            .key(STATUS_BOTTOM_DOCK_KEY)
            .frame_motion(rune::Anim::INSTANT)
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT);
    }

    let tip = tr("bottom_dock.panel_toggle");
    let glyph_el = el()
        .key("status-bottom-dock-icon")
        .size(16.0, 16.0)
        .center()
        .transition(rune::Transition::none())
        .motion_intent(rune::MotionIntent::CUT)
        .child(icon(&ICON_BOTTOM_PANEL, 14.0).color(if open { theme.accent } else { theme.muted }));
    IconButton::from_el(glyph_el)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .expanded(open)
        .label(tip.clone())
        .help(tip)
        .on_press(move |s: &mut S, tx: &mut Tx| on_action(s, StatusAction::ToggleBottomDock, tx))
        .build(kit)
        .cursor(rune::Cursor::Pointer)
        .key(STATUS_BOTTOM_DOCK_KEY)
        .frame_motion(rune::Anim::INSTANT)
        .transition(rune::Transition::none())
        .motion_intent(rune::MotionIntent::CUT)
}
