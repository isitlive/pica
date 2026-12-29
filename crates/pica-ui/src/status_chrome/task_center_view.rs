//! Unified Activity & Notices popover anchored above the bottom-right status trigger.

use pica_workbench::tasks::Phase;
use rune::{Align, El, ScrollSpec, Side, Tx, col, row, spacer, text};
use rune_kit::{ScrollBar as _, glyphs};

use super::notifications::{NotificationCenterHost, notice_row_view};
use super::status_bar::StatusAction;
use super::task_center::{TaskCenterHost, TaskEntry, task_needs_attention};
use super::task_center_rows::task_row_view;
use super::{ACTIVITY_POPOVER_KEY, small_ghost_button, small_icon_button};
use crate::i18n::tr;
use crate::theme::{TNUM, WorkbenchTheme, frosted_surface};
use crate::workbench_editorial::editorial_section_rule;

/// Renders the scrollable Activity & Notices body (Needs Attention / Active / Recent
/// or calm empty state), shared by both the spacious Bottom Workbench Dock tab and
/// the standalone fallback popover.
pub(crate) fn activity_center_body_view<S: 'static>(
    tasks: &TaskCenterHost,
    notices: &NotificationCenterHost,
    in_dock: bool,
    theme: WorkbenchTheme,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + Clone + 'static,
) -> El {
    activity_center_body_view_filtered(
        tasks,
        notices,
        crate::workbench_host::ActivityFilter::All,
        in_dock,
        theme,
        on_action,
    )
}

/// Renders the scrollable Activity & Notices body filtered by [`ActivityFilter`]
/// (`All | Alerts | Tasks`).
pub(crate) fn activity_center_body_view_filtered<S: 'static>(
    tasks: &TaskCenterHost,
    notices: &NotificationCenterHost,
    filter: crate::workbench_host::ActivityFilter,
    in_dock: bool,
    theme: WorkbenchTheme,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + Clone + 'static,
) -> El {
    let kit = theme.kit();
    let active = tasks.active();
    let history = tasks.history();
    let show_alerts = !matches!(filter, crate::workbench_host::ActivityFilter::Tasks);
    let show_tasks = !matches!(filter, crate::workbench_host::ActivityFilter::Alerts);

    let attention_tasks: Vec<&TaskEntry> = active
        .iter()
        .chain(history.iter())
        .filter(|t| task_needs_attention(t))
        .collect();
    let running_tasks: Vec<&TaskEntry> = if show_tasks {
        active.iter().filter(|t| !task_needs_attention(t)).collect()
    } else {
        Vec::new()
    };
    let recent_tasks: Vec<&TaskEntry> = if show_tasks {
        history
            .iter()
            .filter(|t| matches!(t.phase, Phase::Finished(_)) && !task_needs_attention(t))
            .collect()
    } else {
        Vec::new()
    };
    let attention_count = if show_alerts {
        notices.len() + attention_tasks.len()
    } else {
        0
    };
    let total_count = attention_count + running_tasks.len() + recent_tasks.len();

    if total_count == 0 {
        let mut empty = col()
            .key("activity-empty-state")
            .w_full()
            .min_w(0.0)
            .px(16.0)
            .py(18.0)
            .gap(4.0)
            .items_start()
            .child(
                text(tr("activity.empty"))
                    .font(theme.ui)
                    .color(theme.ink)
                    .wrap_anywhere(),
            )
            .child(
                text(tr("activity.empty_hint"))
                    .font(theme.caption)
                    .color(theme.muted)
                    .wrap_anywhere(),
            );
        if in_dock {
            empty = empty.grow(1.0).min_h(0.0);
        }
        return empty;
    }

    let mut list = col()
        .key("activity-center-entries")
        .w_full()
        .min_w(0.0)
        .min_h(0.0)
        .px(if in_dock { 16.0 } else { 12.0 })
        .py(10.0)
        .gap(10.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    if in_dock {
        list = list.grow(1.0);
    } else {
        list = list.max_h(370.0);
    }

    if attention_count > 0 {
        let mut group = col()
            .w_full()
            .min_w(0.0)
            .px(4.0)
            .py(2.0)
            .radius(8.0)
            .fill(theme.sunken);
        let mut row_idx = 0usize;
        for notice in notices.entries().iter().rev() {
            group = group.child(notice_row_view(
                notice,
                row_idx != 0,
                theme,
                &kit,
                on_action.clone(),
            ));
            row_idx += 1;
        }
        for task in attention_tasks {
            group = group.child(task_row_view(
                task,
                tasks,
                tasks.actions_for(task.token.id),
                row_idx != 0,
                theme,
                on_action.clone(),
            ));
            row_idx += 1;
        }
        list = list.child(
            col()
                .key("activity-section-attention")
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .child(editorial_section_rule(
                    tr("tasks.attention"),
                    Some(attention_count),
                    Some(theme.warning),
                    theme,
                ))
                .child(group),
        );
    }

    if !running_tasks.is_empty() {
        let count = running_tasks.len();
        let rows = running_tasks.into_iter().enumerate().map(|(i, t)| {
            task_row_view(
                t,
                tasks,
                tasks.actions_for(t.token.id),
                i != 0,
                theme,
                on_action.clone(),
            )
        });
        list = list.child(
            col()
                .key("activity-section-active")
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .child(editorial_section_rule(
                    tr("tasks.active"),
                    Some(count),
                    Some(theme.accent),
                    theme,
                ))
                .child(col().w_full().min_w(0.0).children(rows)),
        );
    }

    if !recent_tasks.is_empty() {
        let count = recent_tasks.len();
        let rows = recent_tasks.into_iter().enumerate().map(|(i, t)| {
            task_row_view(
                t,
                tasks,
                tasks.actions_for(t.token.id),
                i != 0,
                theme,
                on_action.clone(),
            )
        });
        list = list.child(
            col()
                .key("activity-section-recent")
                .w_full()
                .min_w(0.0)
                .gap(4.0)
                .child(editorial_section_rule(
                    tr("tasks.recent"),
                    Some(count),
                    None,
                    theme,
                ))
                .child(col().w_full().min_w(0.0).children(rows)),
        );
    }

    let scrolled = list.scroll_bar(&kit);
    if in_dock {
        scrolled.grow(1.0).min_h(0.0)
    } else {
        scrolled
    }
}

/// Renders the unified Activity & Notices popover anchored above `anchor_key`.
///
/// Height adapts cleanly to content (compact empty state, bounded scroll when
/// populated) with three dynamic sections:
/// 1. `Needs attention` (persistent I/O notices + failed / waiting / warning tasks)
/// 2. `Active` (running / queued / cancelling tasks)
/// 3. `Recent` (completed tasks; closing only clears unread badges)
pub(crate) fn activity_center_popover_view<S: 'static>(
    tasks: &TaskCenterHost,
    notices: &NotificationCenterHost,
    anchor_key: &str,
    theme: WorkbenchTheme,
    on_action: impl Fn(&mut S, StatusAction, &mut Tx) + Clone + 'static,
) -> El {
    let kit = theme.kit();
    let esc_cb = on_action.clone();
    let close_cb = on_action.clone();

    let active = tasks.active();
    let history = tasks.history();
    let total_count = notices.len() + active.len() + history.len();
    let has_clearable = !notices.is_empty() || !history.is_empty();

    let mut header_left = row().items_center().gap(6.0).min_w(0.0).child(
        text(tr("activity.title"))
            .font(theme.ui_strong)
            .color(theme.ink)
            .truncate()
            .min_w(0.0)
            .shrink(),
    );
    if total_count > 0 {
        header_left = header_left.child(
            text(total_count.to_string())
                .font(theme.mono_xs.features(TNUM))
                .color(theme.muted)
                .single_line()
                .shrink_by(0.0),
        );
    }

    let mut header_actions = row().items_center().gap(4.0).shrink_by(0.0);
    if has_clearable {
        let clear_cb = on_action.clone();
        header_actions = header_actions.child(
            small_ghost_button(tr("activity.clear"))
                .on_press(move |s: &mut S, tx: &mut Tx| {
                    clear_cb(s, StatusAction::ClearAllActivity, tx)
                })
                .build(&kit)
                .key("activity-center-clear"),
        );
    }
    header_actions = header_actions.child(
        small_icon_button(&glyphs::CLOSE, tr("activity.close"))
            .on_press(move |s: &mut S, tx: &mut Tx| {
                close_cb(s, StatusAction::CloseActivityCenter, tx)
            })
            .build(&kit)
            .key("activity-center-close"),
    );

    let header = row()
        .key("activity-center-header")
        .w_full()
        .min_w(0.0)
        .px(14.0)
        .py(9.0)
        .items_center()
        .gap(8.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], theme.rule.alpha(0.5))
        .child(header_left)
        .child(spacer())
        .child(header_actions);

    let body = activity_center_body_view(tasks, notices, false, theme, on_action);

    let panel = col()
        .key(ACTIVITY_POPOVER_KEY)
        .role("dialog")
        .label(tr("activity.title"))
        .w(380.0)
        .max_w(400.0)
        .min_w(0.0)
        .min_h(0.0)
        .max_h(440.0)
        .focus_return(anchor_key)
        .on_press(|_: &mut S, tx: &mut Tx| tx.live_only())
        .on_escape(move |s: &mut S, tx| esc_cb(s, StatusAction::CloseActivityCenter, tx))
        .child(header)
        .child(body);

    frosted_surface(panel, theme, 10.0)
        .transition(crate::ui_kit::anchored_popover_transition(
            Side::Top,
            Align::End,
        ))
        .anchored_fit(anchor_key, Side::Top, Align::End, 6.0)
        .anchored_margin(8.0)
}
