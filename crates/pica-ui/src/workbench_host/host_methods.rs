//! Split-borrowed [`WindowCtx`] and high-level host methods on [`WorkbenchState`].

use std::sync::Arc;

use pica_settings::Settings;
use pica_workspace::DocumentId;
use rune::Tx;

use super::AppSubsystems;
use crate::ipc_agent_host::LiveWorkspace;
use crate::state::{MAIN_WINDOW_KEY, WindowState, WorkbenchState};

/// Split-borrowed per-window host context allowing simultaneous mutable access
/// to the target window, shared workspace, and app subsystems without repeated
/// `state.windows.get_mut(window_key)` lookups.
pub(crate) struct WindowCtx<'a> {
    pub(crate) window_key: &'a str,
    pub(crate) window: &'a mut WindowState,
    pub(crate) workspace: &'a mut LiveWorkspace,
    pub(crate) app: &'a mut AppSubsystems,
    pub(crate) has_workspace: bool,
    pub(crate) isolated: bool,
}

impl WorkbenchState {
    /// Returns a split-borrowed [`WindowCtx`] for `window_key`, if open.
    pub(crate) fn window_ctx<'a>(&'a mut self, window_key: &'a str) -> Option<WindowCtx<'a>> {
        let window = self.windows.get_mut(window_key)?;
        Some(WindowCtx {
            window_key,
            window,
            workspace: &mut self.workspace,
            app: &mut self.app,
            has_workspace: self.has_workspace,
            isolated: self.isolated,
        })
    }

    /// Runs `f` with a split-borrowed [`WindowCtx`] for `window_key` when present.
    pub(crate) fn with_window_ctx<R>(
        &mut self,
        window_key: &str,
        f: impl FnOnce(&mut WindowCtx<'_>) -> R,
    ) -> Option<R> {
        let mut ctx = self.window_ctx(window_key)?;
        Some(f(&mut ctx))
    }

    /// Returns the active document tab in `window_key`, if any.
    #[must_use]
    pub(crate) fn active_doc_id(&self, window_key: &str) -> Option<DocumentId> {
        self.windows
            .get(window_key)
            .and_then(WindowState::active_document_id)
    }

    /// Returns the unified pending Agent review count for status bar & bottom dock badges
    /// (pending inline hunks + staged file operations).
    #[must_use]
    pub(crate) fn unified_review_pending_count(&self, _window: &WindowState) -> usize {
        self.workspace.agent().proposals().count() + self.app.inline_review.total_count()
    }

    /// Returns the applied [`Settings`] snapshot for `window_key`.
    #[must_use]
    pub(crate) fn applied_settings(&self, window_key: &str) -> Arc<Settings> {
        self.windows
            .get(window_key)
            .map(|w| w.settings_panel.applied_settings())
            .unwrap_or_default()
    }

    /// Pushes an info toast to `window_key`.
    pub(crate) fn toast_info(&mut self, window_key: &str, msg: String, tx: &mut Tx) {
        if let Some(w) = self.windows.get_mut(window_key) {
            let now = tx.clock().max(w.sub.last_clock_secs);
            w.sub.toasts.push_info(msg, now, Some(tx));
        }
    }

    /// Pushes a success toast to `window_key`.
    pub(crate) fn toast_success(&mut self, window_key: &str, msg: String, tx: &mut Tx) {
        if let Some(w) = self.windows.get_mut(window_key) {
            let now = tx.clock().max(w.sub.last_clock_secs);
            w.sub.toasts.push_success(msg, now, Some(tx));
        }
    }

    /// Pushes a warning toast to `window_key` and records it in the session runtime error log.
    pub(crate) fn toast_warning(&mut self, window_key: &str, msg: String, tx: &mut Tx) {
        if let Some(w) = self.windows.get_mut(window_key) {
            let now = tx.clock().max(w.sub.last_clock_secs);
            w.sub.toasts.push_warning(msg, now, Some(tx));
            for (sev, text) in w.sub.toasts.drain_runtime_errors() {
                self.app.record_runtime_error(sev, "workbench", text);
            }
        } else {
            self.app.record_runtime_error(
                pica_workbench::RuntimeErrorSeverity::Warning,
                "workbench",
                msg,
            );
        }
    }

    /// Pushes an error toast to `window_key` and records it in the session runtime error log.
    pub(crate) fn toast_error(&mut self, window_key: &str, msg: String, tx: &mut Tx) {
        if let Some(w) = self.windows.get_mut(window_key) {
            let now = tx.clock().max(w.sub.last_clock_secs);
            w.sub.toasts.push_error(msg, now, Some(tx));
            for (sev, text) in w.sub.toasts.drain_runtime_errors() {
                self.app.record_runtime_error(sev, "workbench", text);
            }
        } else {
            self.app.record_runtime_error(
                pica_workbench::RuntimeErrorSeverity::Error,
                "workbench",
                msg,
            );
        }
    }

    /// Returns `true` when closing the last desktop window should hide the
    /// window & macOS Dock icon and keep the single host alive in the background.
    #[must_use]
    pub(crate) fn should_keep_running_on_close(&self) -> bool {
        if self.app.force_keep_running {
            return true;
        }
        if self.isolated {
            return false;
        }
        let session = self.settings.borrow();
        let general = &session.applied().general;
        general.keep_running_in_background || general.show_tray_icon
    }

    /// Updates macOS Dock icon visibility (no-op on other platforms) and
    /// records the logical state for telemetry and headless lifecycle tests.
    pub(crate) fn set_dock_icon_visible(&mut self, visible: bool) {
        self.app.dock_icon_visible = visible;
        if let Some(handle) = self.app.app_handle.borrow().as_ref() {
            handle.set_dock_icon(visible);
        }
    }

    /// Ensures the primary GUI window is visible, restores the macOS Dock icon
    /// if hidden in background keep-alive mode, and focuses the main window.
    pub(crate) fn ensure_primary_window_visible(&mut self, tx: &mut Tx) {
        self.ensure_primary_window_shown(tx, true);
    }

    /// Shows the primary GUI window, optionally keeping focus on the caller
    /// (`focus == false` calls non-activating `AppHandle::show()` and skips
    /// `tx.focus_window`, so CLI `pica open` never steals terminal focus).
    pub(crate) fn ensure_primary_window_shown(&mut self, tx: &mut Tx, focus: bool) {
        let was_hidden = !self.app.main_window_visible;
        self.app.main_window_visible = true;
        if focus && !self.app.dock_icon_visible {
            self.set_dock_icon_visible(true);
        }
        if was_hidden && let Some(handle) = self.app.app_handle.borrow().as_ref() {
            if focus {
                handle.open();
            } else {
                handle.show();
            }
        }
        if focus {
            tx.focus_window(MAIN_WINDOW_KEY);
        }
    }
}
