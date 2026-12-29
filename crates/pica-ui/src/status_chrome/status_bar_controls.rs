//! Status bar control button & active-target chip renderers.

use pica_media::MediaKind;
use rune::{El, Icon, Tx, el, icon};
use rune_kit::{Badge, BadgeVariant, ControlSize, IconButton, IconButtonVariant, Kit, glyphs};

use super::status_bar::{
    ActiveTargetStatus, FeishuSyncBadge, StatusAction, StatusBarProps, format_badge_count,
};
use super::{
    ICON_BOT, ICON_PENCIL, ICON_REFRESH, STATUS_AGENT_KEY, STATUS_BOTTOM_DOCK_KEY,
    STATUS_FEISHU_KEY, STATUS_MEDIA_KEY, STATUS_PDF_KEY, STATUS_PDF_ZOOM_KEY,
    STATUS_WORD_COUNT_KEY, small_ghost_button, small_icon_button,
};
use crate::i18n::{tr, tr_fmt};
use crate::theme::WorkbenchTheme;

static ICON_BOTTOM_PANEL: Icon = Icon {
    name: "pica-bottom-panel",
    view: 16.0,
    body: r#"<rect x="2" y="2.5" width="12" height="11" rx="2" stroke="currentColor" stroke-width="1.35" fill="none"/><path d="M2.5 9.8H13.5" stroke="currentColor" stroke-width="1.35" stroke-linecap="round"/>"#,
};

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
    theme: WorkbenchTheme,
    kit: &Kit,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + 'static,
) -> El {
    match target {
        ActiveTargetStatus::Editor { word_count, .. } => {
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

/// Standalone-mode status-bar entry for Agent write permission and pending reviews.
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
        let badge = Badge::new(label.clone())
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

/// Calm, lightweight icon-only toggle for the workspace Bottom Workbench Dock
/// (`Problems | Agent Review`). Never displays noisy `99+` problem counters.
pub(super) fn bottom_dock_status_button<S: 'static>(
    props: &StatusBarProps,
    theme: WorkbenchTheme,
    kit: &Kit,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + 'static,
) -> El {
    let open = props.bottom_dock_open;
    let tip = if props.review_pending_count > 0 {
        format!(
            "{} · {}",
            tr("bottom_dock.panel_toggle"),
            tr_fmt!("workbench.pending", count => props.review_pending_count)
        )
    } else if props.agent_read_only {
        format!(
            "{} · {}",
            tr("bottom_dock.panel_toggle"),
            tr("status.agent_ro_locked_short")
        )
    } else if props.problem_count > 0 {
        count_summary(
            &tr("bottom_dock.panel_toggle"),
            props.problem_count,
            "status.workspace_problems_count",
        )
    } else {
        tr("bottom_dock.panel_toggle")
    };

    let dot_color = if props.review_pending_count > 0 {
        Some(theme.accent)
    } else if props.agent_read_only {
        Some(theme.warning)
    } else {
        None
    };

    let glyph = icon(&ICON_BOTTOM_PANEL, 14.0).color(if open { theme.accent } else { theme.muted });

    let glyph_el = if let Some(dot) = dot_color {
        el().key("status-bottom-dock-icon")
            .size(16.0, 16.0)
            .center()
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT)
            .child(glyph)
            .child(
                el().size(5.0, 5.0)
                    .radius(2.5)
                    .fill(dot)
                    .pin(None, Some(0.0), Some(0.0), None)
                    .a11y_hidden(),
            )
    } else {
        el().key("status-bottom-dock-icon")
            .size(16.0, 16.0)
            .center()
            .transition(rune::Transition::none())
            .motion_intent(rune::MotionIntent::CUT)
            .child(glyph)
    };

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
