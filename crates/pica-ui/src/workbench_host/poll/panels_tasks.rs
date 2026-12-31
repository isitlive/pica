//! Caret blink, surface sync, export terminal events, tracked tasks, and panel polling.

#[allow(unused_imports)]
use super::super::{
    commands_nav::*, ipc_save::*, mode_dock::*, session_recovery::*, subsystems_dispatch::*, *,
};
#[allow(unused_imports)]
use super::{saves_recovery::*, system::*, workspace::*, *};

pub(super) fn poll_caret_blink_and_surface_sync(
    ctx: &mut WindowCtx<'_>,
    applied: &Settings,
    now: f64,
    tx: &mut Tx,
    active_id: Option<DocumentId>,
    active_path: Option<&WorkspacePath>,
) -> bool {
    let mut changed = false;
    ctx.window.sub.cached_feishu_status = active_id
        .filter(|&id| ctx.workspace.document(id).is_some())
        .and_then(|id| {
            use crate::feishu_panel::FeishuLinkStatus as S;
            use crate::status_chrome::FeishuSyncBadge as B;
            match ctx.window.sub.feishu.link_status(ctx.workspace, Some(id)) {
                S::Unlinked => None,
                S::Synced => Some(B::Synced),
                S::LocalChanges => Some(B::LocalChanges),
                S::RemoteUpdated => Some(B::RemoteUpdated),
                S::Conflict => Some(B::Conflict),
            }
        });

    if ctx.window.sub.problems.active_document() != active_id {
        ctx.window
            .sub
            .problems
            .set_active_document(active_id, ctx.workspace);
        changed = true;
    }
    if ctx.window.sub.active_surface == ActiveSurface::Document
        && ctx.window.sub.files_panel.active_path() != active_path
    {
        if active_path.is_none()
            || ctx
                .window
                .sub
                .files_panel
                .follow_active(active_path, ctx.workspace)
                .is_none()
        {
            ctx.window
                .sub
                .files_panel
                .set_active_in_session(active_path.cloned(), ctx.workspace);
        }
        changed = true;
    }

    if ctx
        .window
        .input_modality
        .sync_modifiers(tx.key_modifier_state(), tx.mods())
    {
        changed = true;
    }
    if ctx.window.sync_ime_indicator_transient(now, Some(tx)) {
        changed = true;
    }

    // Caret blink cadence via `Live<Color>` so blinking never rebuilds `view()`.
    let theme =
        crate::settings_host::theme_for_settings(applied, ctx.window.last_system_dark.get());
    let modality = ctx.window.caret_modality();
    let caret_color = modality.caret_color(theme);
    let composing = modality.composing;
    const BLINK_PERIOD: f64 = 0.55;
    const BLINK_IDLE_LIMIT_SECS: f64 = 60.0;
    let elapsed = (now - ctx.window.caret_activity_at).max(0.0);
    let caret_active = ctx.window.window_focused
        && ctx.window.editor_focused
        && ctx.window.caret_onscreen.get()
        && !composing
        && !rune::is_headless()
        && ctx.window.sub.active_surface == ActiveSurface::Document
        && active_id.is_some()
        && elapsed < BLINK_IDLE_LIMIT_SECS;
    if caret_active {
        let step = (elapsed / BLINK_PERIOD).floor();
        let visible = (step as u64).is_multiple_of(2);
        ctx.window.caret_blink_visible = visible;
        let target_color = if visible {
            caret_color
        } else {
            rune::Color::TRANSPARENT
        };
        if ctx.window.caret_fill.get() != target_color {
            ctx.window.caret_fill.set(target_color);
        }
        let next_edge = ctx.window.caret_activity_at + (step + 1.0) * BLINK_PERIOD;
        if next_edge - ctx.window.caret_activity_at < BLINK_IDLE_LIMIT_SECS {
            tx.wake_at(next_edge.max(now + 0.05));
        }
    } else {
        ctx.window.caret_blink_visible = true;
        if ctx.window.caret_fill.get() != caret_color {
            ctx.window.caret_fill.set(caret_color);
        }
    }

    if let Some((_, _, _, until)) = ctx.window.copied_code_block {
        if now >= until {
            ctx.window.copied_code_block = None;
            changed = true;
        } else {
            tx.wake_at(until);
        }
    }
    changed
}

pub(super) fn emit_export_terminal(
    deferred_toasts: &mut Vec<ToastItem>,
    toast: crate::ui_kit::RevealToast,
) {
    let action = toast.reveal_path.map(|path| {
        let mut payload = TaskActionPayload::reveal(path);
        if let Some(label) = toast.reveal_label {
            payload.label = Some(label);
        }
        payload
    });
    deferred_toasts.push(ToastItem {
        severity: toast.kind,
        title: toast.message,
        description: None,
        action,
        duration_secs: None,
    });
}

pub(super) fn poll_panels_exports_and_tasks(
    ctx: &mut WindowCtx<'_>,
    applied: &Settings,
    now: f64,
    tx: &mut Tx,
    deferred: &mut PollDeferred,
) -> bool {
    let mut changed = false;
    changed |= ctx.window.sub.quick_open.poll();
    changed |= ctx.window.sub.folder_browser.poll();
    changed |= ctx.window.sub.problems.poll(ctx.workspace);
    changed |= ctx.window.sub.artifacts.poll();
    changed |= ctx.window.sub.permissions.poll();
    if ctx.window.settings_panel.is_open()
        && ctx.window.settings_panel.effective_section()
            == Some(crate::settings_sections::SettingsSection::Permissions)
        && !ctx.window.sub.permissions.snapshot.probed_once
        && !ctx.window.sub.permissions.checking
    {
        let mut roots = Vec::new();
        if ctx.has_workspace && ctx.window.sub.session_mode.is_workspace() {
            roots.push(ctx.workspace.root().to_path_buf());
        }
        for pinned in ctx.window.sub.session_persistence.pinned_workspaces() {
            if !roots.contains(pinned) {
                roots.push(pinned.clone());
            }
        }
        for recent in ctx
            .window
            .sub
            .session_persistence
            .app_state
            .recent_workspaces()
        {
            if !roots.contains(&recent.path) {
                roots.push(recent.path.clone());
            }
        }
        ctx.window
            .sub
            .permissions
            .refresh_passive(roots, ctx.isolated);
        changed = true;
    }

    let (sync_changed, sync_actions) = ctx.window.sub.sync_panel.poll();
    changed |= sync_changed;
    deferred.sync_actions.extend(sync_actions);
    changed |= ctx.window.sub.publish_sidebar.poll();
    deferred
        .publish_actions
        .extend(ctx.window.sub.publish_sidebar.take_actions());
    changed |= ctx.window.sub.publish_wizard.poll(now, Some(tx));
    deferred
        .publish_actions
        .extend(ctx.window.sub.publish_wizard.take_actions());
    for notice in ctx.window.sub.publish_wizard.take_notices() {
        push_simple_toast(&mut deferred.toasts, notice.kind, notice.message);
    }

    let export_poll = ctx.window.sub.export_panel.poll();
    changed |= export_poll.changed;
    for event in export_poll.events {
        let toast = ctx.window.sub.export_panel.toast_for(&event);
        emit_export_terminal(&mut deferred.toasts, toast);
    }

    let site_poll = ctx.window.sub.site_export.poll();
    changed |= site_poll.changed;
    for event in site_poll.events {
        let toast = crate::site_export::terminal_toast(&event);
        emit_export_terminal(&mut deferred.toasts, toast);
    }

    changed |= ctx.window.sub.comparison.poll();
    changed |= ctx.window.sub.feishu.poll_links(ctx.workspace);
    let (feishu_changed, feishu_actions) = ctx
        .window
        .sub
        .feishu
        .drain(ctx.workspace, &applied.feishu.cli_path);
    changed |= feishu_changed;
    deferred.feishu_actions.extend(feishu_actions);

    for pdf in ctx.window.sub.pdf_tabs.values_mut() {
        changed |= pdf.poll_tx(tx);
    }
    for res in ctx.window.sub.resource_tabs.values_mut() {
        changed |= res.poll(now, tx);
        deferred.res_actions.extend(res.drain_actions());
    }
    changed |= ctx
        .window
        .sub
        .files_panel
        .poll_hover_expand(now, ctx.workspace);

    let active = ctx.window.active_document_id().and_then(|id| {
        let path = ctx.workspace.document_path(id)?;
        ctx.window
            .sub
            .history_ui
            .is_for(id, path.as_str())
            .then_some(id)
    });
    if active.is_none()
        && ctx.window.sub.history_ui.source_tab != crate::local_history::HistorySourceTab::Published
    {
        ctx.window.sub.local_history.dismiss_timeline();
        ctx.window.sub.history_ui.dismiss();
        ctx.window.sub.artifacts.set_visible(false, None);
    }
    let history_updates = ctx.window.sub.local_history.drain_updates();
    if let Some(message) = ctx.window.sub.local_history.take_warning() {
        push_simple_toast(&mut deferred.toasts, ToastSeverity::Warning, message);
        changed = true;
    }
    if !history_updates.is_empty()
        && ctx.window.sub.history_ui.open
        && let Some(active_id) = ctx.window.active_document_id()
        && let Some(active_rel) = ctx.workspace.document_path(active_id)
    {
        let active_rel_str = active_rel.as_str();
        for (rel_path, select_id) in &history_updates {
            if rel_path == active_rel_str {
                if let Some(id) = select_id {
                    ctx.window.sub.history_ui.selected_id = Some(*id);
                } else if ctx.window.sub.history_ui.selected_id.is_none() {
                    ctx.window.sub.history_ui.selected_id =
                        ctx.workspace.document(active_id).and_then(|doc| {
                            ctx.window
                                .sub
                                .local_history
                                .initial_selection(active_rel_str, doc.text())
                        });
                }
            }
        }
        changed = true;
    }
    if let Some(id) = active
        && let Some(doc) = ctx.workspace.document(id)
    {
        let ui = &mut ctx.window.sub.history_ui;
        if ui.refresh(&ctx.window.sub.local_history, id, doc) {
            if ui.focused > 0 {
                ui.reveal_focus(tx);
            }
            changed = true;
        }
    }
    changed
}
