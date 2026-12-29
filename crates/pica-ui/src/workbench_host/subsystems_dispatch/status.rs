//! Status bar, Activity & Notices Center, and Agent Center action dispatch.

use pica_workbench::tasks::TaskKind;
use rune::Tx;

use super::media_and_startup::open_disk_comparison_for_active;
use super::panels::dispatch_feishu_command;
use crate::commands::CommandEffect;
use crate::feishu_panel::FeishuCommand;
use crate::menus::MenuCommand;
use crate::state::{WindowHost as _, WorkbenchState};
use crate::status_chrome::{ResultAction, StatusAction};
use crate::workbench_host::mode_dock::take_tracked_task;
use crate::workbench_host::{
    ActivePopover, ActiveSurface, dispatch_command_effect, dispatch_menu_command,
    mark_session_dirty, set_agent_read_only,
};

/// Dispatches an action emitted by [`crate::status_chrome::status_bar_view`].
pub(crate) fn dispatch_status_action(
    state: &mut WorkbenchState,
    window_key: &str,
    action: StatusAction,
    tx: &mut Tx,
) {
    match action {
        StatusAction::SaveActiveDocument => {
            crate::workbench_host::save_active_document_with_feedback(state, window_key, tx);
        }
        StatusAction::CompareConflict => {
            open_disk_comparison_for_active(state, window_key);
        }
        StatusAction::ToggleSidebar => {
            dispatch_command_effect(state, window_key, CommandEffect::ToggleSidebar, tx);
        }
        StatusAction::ToggleBottomDock => {
            let pending_reviews = state
                .windows
                .get(window_key)
                .map_or(0, |w| state.unified_review_pending_count(w));
            state.with_window_ctx(window_key, |ctx| {
                ctx.window.sub.clear_popover();
                if ctx.window.sub.problems_drawer_open {
                    ctx.window.sub.problems_drawer_open = false;
                    ctx.window.sub.bottom_dock_expanded = false;
                    ctx.window.sub.sync_visibility(ctx.workspace);
                    crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                    return;
                }
                let locked = ctx.window.settings_panel.applied_settings().mcp.write_mode
                    == pica_settings::McpWriteMode::ReadOnly;
                let running_or_alert = !ctx.window.sub.tasks.active().is_empty()
                    || !ctx.window.sub.notifications.is_empty()
                    || ctx.window.sub.tasks.attention_task_count() > 0;
                if pending_reviews > 0 || locked {
                    ctx.window.sub.bottom_dock_tab =
                        crate::workbench_host::BottomDockTab::AgentReview;
                } else if ctx.window.sub.problems.badge_count() > 0 {
                    ctx.window.sub.bottom_dock_tab = crate::workbench_host::BottomDockTab::Problems;
                } else if running_or_alert {
                    ctx.window.sub.bottom_dock_tab = crate::workbench_host::BottomDockTab::Activity;
                }
                ctx.window.sub.tasks.mark_all_read();
                ctx.window.sub.problems_drawer_open = true;
                let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                ctx.window.bottom_dock_height_live.set(h);
                ctx.window.sub.sync_visibility(ctx.workspace);
            });
        }
        StatusAction::ShowProblems => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.window.sub.clear_popover();
                let closing = ctx.window.sub.problems_drawer_open
                    && ctx.window.sub.bottom_dock_tab
                        == crate::workbench_host::BottomDockTab::Problems;
                if closing {
                    ctx.window.sub.problems_drawer_open = false;
                    ctx.window.sub.bottom_dock_expanded = false;
                    ctx.window.sub.sync_visibility(ctx.workspace);
                    crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                } else {
                    ctx.window.sub.problems_drawer_open = true;
                    ctx.window.sub.bottom_dock_tab = crate::workbench_host::BottomDockTab::Problems;
                    let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                    ctx.window.bottom_dock_height_live.set(h);
                    ctx.window.sub.sync_visibility(ctx.workspace);
                }
            });
        }
        StatusAction::OpenReviewDock => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.window.sub.clear_popover();
                ctx.window.sub.problems_drawer_open = true;
                ctx.window.sub.bottom_dock_tab = crate::workbench_host::BottomDockTab::AgentReview;
                let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                ctx.window.bottom_dock_height_live.set(h);
                ctx.window.sub.sync_visibility(ctx.workspace);
            });
        }
        StatusAction::ToggleAgentCenter => {
            state.with_window_ctx(window_key, |ctx| {
                if ctx.window.sub.session_mode.is_workspace() {
                    ctx.window.sub.clear_popover();
                    let closing = ctx.window.sub.problems_drawer_open
                        && ctx.window.sub.bottom_dock_tab
                            == crate::workbench_host::BottomDockTab::AgentReview;
                    if closing {
                        ctx.window.sub.problems_drawer_open = false;
                        ctx.window.sub.bottom_dock_expanded = false;
                        ctx.window.sub.sync_visibility(ctx.workspace);
                        crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                    } else {
                        ctx.window.sub.problems_drawer_open = true;
                        ctx.window.sub.bottom_dock_tab =
                            crate::workbench_host::BottomDockTab::AgentReview;
                        let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                        ctx.window.bottom_dock_height_live.set(h);
                        ctx.window.sub.sync_visibility(ctx.workspace);
                    }
                    return;
                }
                let was_open = ctx.window.sub.agent_center_open()
                    && !ctx.window.sub.agent_center_anchor_review_bar();
                if was_open {
                    ctx.window.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                } else {
                    ctx.prepare_overlay_mount(false, Some(tx));
                    ctx.window.sub.set_popover(ActivePopover::AgentCenter {
                        anchor_review_bar: false,
                    });
                }
            });
        }
        StatusAction::CloseAgentCenter => {
            state.with_window_mut(window_key, |w| {
                if w.sub.agent_center_open() {
                    w.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                }
            });
        }
        StatusAction::SetAgentReadOnly(locked) => {
            set_agent_read_only(state, window_key, locked, tx);
        }
        StatusAction::OpenStatistics => {
            state.with_window_ctx(window_key, |ctx| {
                let was_open = ctx.window.sub.stats_popover_open();
                if was_open {
                    ctx.window.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                } else {
                    ctx.prepare_overlay_mount(false, Some(tx));
                    if ctx.window.sub.session_mode.is_workspace() {
                        ctx.window.sub.workspace_stats.ensure_scanned();
                    }
                    ctx.window.sub.set_popover(ActivePopover::Stats);
                }
            });
        }
        StatusAction::SyncFeishu => {
            dispatch_feishu_command(state, window_key, FeishuCommand::Sync, None, tx);
        }
        StatusAction::OpenPdfGoToPage => {
            let goto_key = state
                .with_window_mut(window_key, |window| {
                    let pdf = window.sub.active_pdf_tab_mut()?;
                    pdf.open_goto(Some(tx));
                    Some(pdf.goto_input_key())
                })
                .flatten();
            if let Some(key) = goto_key {
                tx.focus(key, false);
            }
        }
        StatusAction::CyclePdfZoom => {
            let cycled = state
                .with_window_mut(window_key, |window| {
                    let Some(pdf) = window.sub.active_pdf_tab_mut() else {
                        return false;
                    };
                    pdf.cycle_zoom(Some(tx));
                    true
                })
                .unwrap_or(false);
            if cycled {
                mark_session_dirty(state, window_key);
            }
        }
        StatusAction::ToggleActivityCenter => {
            state.with_window_ctx(window_key, |ctx| {
                ctx.window.sub.tasks.mark_all_read();
                if ctx.window.sub.session_mode.is_workspace() {
                    ctx.window.sub.clear_popover();
                    let closing = ctx.window.sub.problems_drawer_open
                        && ctx.window.sub.bottom_dock_tab
                            == crate::workbench_host::BottomDockTab::Activity;
                    if closing {
                        ctx.window.sub.problems_drawer_open = false;
                        ctx.window.sub.bottom_dock_expanded = false;
                        ctx.window.sub.sync_visibility(ctx.workspace);
                        crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                    } else {
                        ctx.window.sub.problems_drawer_open = true;
                        ctx.window.sub.bottom_dock_tab =
                            crate::workbench_host::BottomDockTab::Activity;
                        let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                        ctx.window.bottom_dock_height_live.set(h);
                        ctx.window.sub.sync_visibility(ctx.workspace);
                    }
                    return;
                }
                let was_open = ctx.window.sub.activity_center_open();
                if was_open {
                    ctx.window.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(ctx.window, tx);
                } else {
                    ctx.prepare_overlay_mount(false, Some(tx));
                    ctx.window.sub.set_popover(ActivePopover::ActivityCenter);
                }
            });
        }
        StatusAction::CloseActivityCenter => {
            state.with_window_mut(window_key, |w| {
                w.sub.tasks.mark_all_read();
                if w.sub.activity_center_open() {
                    w.sub.clear_popover();
                    crate::window::shortcuts::restore_surface_focus(w, tx);
                }
            });
        }
        StatusAction::ClearAllActivity => {
            state.with_window_mut(window_key, |w| {
                w.sub.notifications.clear_all();
                w.sub.tasks.clear_completed();
            });
        }
        StatusAction::DismissNotice(id) => {
            state.with_window_mut(window_key, |w| w.sub.notifications.dismiss(id));
        }
        StatusAction::OpenNoticeDocument(doc_id) => {
            state.with_window_mut(window_key, |window| {
                window.sub.clear_popover();
                window.settings_panel.set_open(false);
                window.sub.active_surface = ActiveSurface::Document;
            });
            state.route(window_key, |w| {
                w.activate(doc_id);
            });
        }
        StatusAction::CancelTask(task_id) => {
            state.with_window_mut(window_key, |window| {
                let kind = window.sub.tasks.active_kind(task_id);
                if let Some(gen_id) = window.sub.staged_open.cancel_task(task_id) {
                    window
                        .sub
                        .pending_open
                        .take_if(|open| open.generation == gen_id);
                    window.sub.pending_tab_restores.remove(&gen_id);
                    window.sub.staged_open_tokens.remove(&gen_id);
                }
                match kind {
                    Some(TaskKind::Export) => window.sub.export_panel.cancel_export(),
                    Some(TaskKind::SiteExport) => window.sub.site_export.cancel_and_queue(),
                    Some(TaskKind::Publish) => window.sub.publish_wizard.cancel_work(),
                    Some(TaskKind::Sync) => {
                        window.sub.sync_panel.cancel_running();
                        window.sub.feishu.cancel_active_job();
                    }
                    Some(TaskKind::Check) => window.sub.problems.cancel_workspace_scan(),
                    Some(TaskKind::Search) => window.search_host.cancel_search(),
                    Some(TaskKind::Import) => {
                        window.sub.media_import.cancel_active();
                        window.sub.workspace_stats.cancel_media_collect();
                    }
                    _ => {}
                }
                // Cooperative Export / SiteExport workers retire their own tracked task token
                // when their terminal `Cancelled` event lands, avoiding a duplicate running row.
                if let Some(k) = kind {
                    if !matches!(k, TaskKind::Export | TaskKind::SiteExport) {
                        let _ = take_tracked_task(&mut window.sub.tracked_tasks, k);
                        window.sub.tasks.cancel(task_id);
                    }
                } else {
                    window.sub.tasks.cancel(task_id);
                }
            });
        }
        StatusAction::DismissTask(task_id) => {
            state.with_window_mut(window_key, |w| w.sub.tasks.dismiss_task(task_id));
        }
        StatusAction::ToggleTaskDetails(task_id) => {
            state.with_window_mut(window_key, |w| w.sub.tasks.toggle_expanded(task_id));
        }
        StatusAction::RunResultAction(result_action) => {
            dispatch_result_action(state, window_key, result_action, tx);
        }
    }
}

/// Dispatches a follow-up [`ResultAction`] from a toast or Activity Center entry.
pub(crate) fn dispatch_result_action(
    state: &mut WorkbenchState,
    window_key: &str,
    action: ResultAction,
    tx: &mut Tx,
) {
    match action.execute_platform(tx) {
        Ok(true) => {}
        Ok(false) => {
            if matches!(action, ResultAction::OpenUpdates) {
                dispatch_menu_command(state, window_key, MenuCommand::About, tx);
            }
        }
        Err(err) => state.toast_error(window_key, err, tx),
    }
}
