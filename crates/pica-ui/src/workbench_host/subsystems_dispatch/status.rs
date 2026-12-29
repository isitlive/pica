//! Status bar and Agent Center action dispatch.

use rune::Tx;

use super::media_and_startup::open_disk_comparison_for_active;
use super::panels::dispatch_feishu_command;
use crate::commands::CommandEffect;
use crate::feishu_panel::FeishuCommand;
use crate::menus::MenuCommand;
use crate::state::WorkbenchState;
use crate::status_chrome::{ResultAction, StatusAction};
use crate::workbench_host::{
    ActivePopover, dispatch_command_effect, dispatch_menu_command, mark_session_dirty,
    set_agent_read_only,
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
                if pending_reviews > 0 || locked {
                    ctx.window.sub.bottom_dock_tab =
                        crate::workbench_host::BottomDockTab::AgentReview;
                } else {
                    ctx.window.sub.bottom_dock_tab = crate::workbench_host::BottomDockTab::Problems;
                }
                ctx.window.sub.problems_drawer_open = true;
                let h = crate::workbench_chrome::effective_bottom_dock_height(ctx.window);
                ctx.window.bottom_dock_height_live.set(h);
                ctx.window.sub.sync_visibility(ctx.workspace);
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
    }
}

/// Dispatches a follow-up [`ResultAction`] from a toast entry.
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
